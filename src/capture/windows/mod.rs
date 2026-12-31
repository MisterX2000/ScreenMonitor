mod dxgi;
mod gdi;
mod wgc;

use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::IDXGIAdapter;
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::core::BOOL;

use self::dxgi::{DxgiDuplicator, DxgiError};
use self::gdi::WinGdiCapturer;
use self::wgc::{WgcCapturer, WgcReadResult};
use crate::capture::{
    CaptureEvent, CapturedFrame, DisplayRotation, FpsTracker, FramePool, WorkerControl, frame_hash,
    map_crop_to_unrotated, pack_bgra_region, pack_bgra_region_rotated,
};
use crate::crop::CropRect;
use crate::state::{MonitorInfo, fit_capture_size, resolve_monitor_index};

#[derive(Clone)]
struct WinMonitorEntry {
    handle: HMONITOR,
    info: MonitorInfo,
}
// SAFETY: `HMONITOR` is an OS display handle safe to pass between threads.
unsafe impl Send for WinMonitorEntry {}
unsafe impl Sync for WinMonitorEntry {}

fn enumerate_monitors() -> Vec<WinMonitorEntry> {
    struct Ctx {
        entries: Vec<WinMonitorEntry>,
    }
    unsafe extern "system" fn cb(hmon: HMONITOR, _hdc: HDC, _r: *mut RECT, data: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(data.0 as *mut Ctx) };
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hmon, &mut mi.monitorInfo) }.as_bool() {
            let rc = mi.monitorInfo.rcMonitor;
            let width = (rc.right - rc.left).max(1) as u32;
            let height = (rc.bottom - rc.top).max(1) as u32;
            let is_primary = (mi.monitorInfo.dwFlags & 1) != 0;
            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            let _ = unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
            let scale_milli = ((dpi_x.max(48) as f32 / 96.0) * 1000.0).round() as u32;
            let len = mi
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(mi.szDevice.len());
            let raw = String::from_utf16_lossy(&mi.szDevice[..len]);
            let name = raw.strip_prefix("\\\\.\\").unwrap_or(&raw).to_string();
            ctx.entries.push(WinMonitorEntry {
                handle: hmon,
                info: MonitorInfo {
                    id: hmon.0 as usize as u32,
                    name: if name.is_empty() {
                        format!("Display {}", ctx.entries.len() + 1)
                    } else {
                        name
                    },
                    width,
                    height,
                    x: rc.left,
                    y: rc.top,
                    scale_factor_milli: scale_milli,
                    is_primary,
                },
            });
        }
        TRUE
    }
    let mut ctx = Ctx {
        entries: Vec::new(),
    };
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(cb),
            LPARAM((&mut ctx as *mut Ctx) as isize),
        );
    }
    ctx.entries
}

fn monitor_geometry_changed(mon: &WinMonitorEntry) -> bool {
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(mon.handle, &mut mi.monitorInfo) }.as_bool() {
        return true;
    }
    let rc = mi.monitorInfo.rcMonitor;
    let width = (rc.right - rc.left).max(1) as u32;
    let height = (rc.bottom - rc.top).max(1) as u32;
    width != mon.info.width
        || height != mon.info.height
        || rc.left != mon.info.x
        || rc.top != mon.info.y
}

pub struct WinCaptureWorker {
    control: Arc<WorkerControl>,
    handle: Option<JoinHandle<()>>,
}

impl WinCaptureWorker {
    pub fn spawn(
        control: Arc<WorkerControl>,
        pool: FramePool,
        on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
    ) -> Self {
        let c_ctrl = Arc::clone(&control);
        let handle = thread::Builder::new()
            .name("win-capture".to_string())
            .spawn(move || {
                let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                win_loop(c_ctrl, pool, on_event);
                if hr.is_ok() {
                    unsafe { CoUninitialize() };
                }
            })
            .expect("failed to spawn Windows capture thread");
        Self {
            control,
            handle: Some(handle),
        }
    }
}

impl Drop for WinCaptureWorker {
    fn drop(&mut self) {
        self.control.request_shutdown();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub(super) fn create_d3d11_device_for_adapter(
    adapter: Option<&IDXGIAdapter>,
) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    if let Some(adp) = adapter {
        // Direct3D 11 requires `D3D_DRIVER_TYPE_UNKNOWN` when a non-null adapter is supplied.
        let ok = unsafe {
            D3D11CreateDevice(
                adp,
                D3D_DRIVER_TYPE_UNKNOWN,
                Default::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        if ok.is_ok() {
            return Some((device?, context?));
        }
        return None;
    }

    let ok = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    };
    if ok.is_err() {
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                Default::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .ok()?;
    }
    Some((device?, context?))
}

pub(super) enum ReadError {
    UnsupportedFormat,
    DimensionsChanged,
    Failed,
}

pub(super) struct StagingReadback {
    tex: Option<ID3D11Texture2D>,
    size: (u32, u32),
    format: DXGI_FORMAT,
}

impl StagingReadback {
    pub(super) fn new() -> Self {
        Self {
            tex: None,
            size: (0, 0),
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn read_cropped(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
        expected_desk_w: u32,
        expected_desk_h: u32,
        rotation: DisplayRotation,
        crop: CropRect,
        preview_size: [u32; 2],
        pool: &FramePool,
    ) -> Result<(u32, u32, Vec<u32>), ReadError> {
        let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { src.GetDesc(&mut tex_desc) };
        if tex_desc.Width == 0 || tex_desc.Height == 0 {
            return Err(ReadError::Failed);
        }
        if tex_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            && tex_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
        {
            return Err(ReadError::UnsupportedFormat);
        }

        let (effective_rot, desk_w, desk_h) = match rotation {
            DisplayRotation::Identity | DisplayRotation::Rotate180 => {
                (rotation, tex_desc.Width, tex_desc.Height)
            }
            DisplayRotation::Rotate90 | DisplayRotation::Rotate270 => {
                if tex_desc.Height == expected_desk_w && tex_desc.Width == expected_desk_h {
                    // Standard DXGI unrotated scanout texture: apply inverse rotation.
                    (rotation, tex_desc.Height, tex_desc.Width)
                } else if tex_desc.Width == expected_desk_w
                    && tex_desc.Height == expected_desk_h
                    && expected_desk_w != expected_desk_h
                {
                    // Some virtual display drivers pre-rotate the acquired texture to desktop
                    // orientation even when `DXGI_OUTDUPL_DESC.Rotation` is non-identity.
                    (DisplayRotation::Identity, tex_desc.Width, tex_desc.Height)
                } else {
                    return Err(ReadError::DimensionsChanged);
                }
            }
        };
        if desk_w != expected_desk_w || desk_h != expected_desk_h {
            return Err(ReadError::DimensionsChanged);
        }

        let (rx, ry, cw, ch) = crop.to_pixel_rect(desk_w, desk_h);
        let (tx, ty, tw, th) =
            map_crop_to_unrotated((rx, ry, cw, ch), desk_w, desk_h, effective_rot);
        let tx = tx.min(tex_desc.Width - 1);
        let ty = ty.min(tex_desc.Height - 1);
        let tw = tw.max(1).min(tex_desc.Width - tx);
        let th = th.max(1).min(tex_desc.Height - ty);

        if self.tex.is_none() || self.size != (tw, th) || self.format != tex_desc.Format {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: tw,
                Height: th,
                MipLevels: 1,
                ArraySize: 1,
                Format: tex_desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut t = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut t)) }
                .map_err(|_| ReadError::Failed)?;
            self.tex = t;
            self.size = (tw, th);
            self.format = tex_desc.Format;
        }
        let dst = self.tex.as_ref().ok_or(ReadError::Failed)?;
        let src_box = D3D11_BOX {
            left: tx,
            top: ty,
            front: 0,
            right: (tx + tw).min(tex_desc.Width),
            bottom: (ty + th).min(tex_desc.Height),
            back: 1,
        };
        // Copy only the cropped monitor region to staging memory.
        unsafe {
            context.CopySubresourceRegion(dst, 0, 0, 0, 0, src, 0, Some(&src_box));
        }
        let mut mapped = Default::default();
        unsafe { context.Map(dst, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }
            .map_err(|_| ReadError::Failed)?;
        let (dw, dh) = fit_capture_size(cw, ch, preview_size[0], preview_size[1]);
        let pitch = mapped.RowPitch as usize;
        let len = pitch.saturating_mul(th as usize);
        let mut pixels = pool.take((dw as usize).saturating_mul(dh as usize));
        if !mapped.pData.is_null() {
            // SAFETY: Valid mapped staging buffer of `pitch * th` bytes.
            let slice = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), len) };
            pack_bgra_region_rotated(
                slice,
                pitch,
                tw as usize,
                th as usize,
                dw,
                dh,
                effective_rot,
                &mut pixels,
            );
        }
        unsafe { context.Unmap(dst, 0) };
        if pixels.is_empty() {
            pool.recycle(pixels);
            Err(ReadError::Failed)
        } else {
            Ok((dw, dh, pixels))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tier {
    Dxgi,
    Wgc,
    Gdi,
}

fn win_loop(
    control: Arc<WorkerControl>,
    pool: FramePool,
    on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
) {
    let wgc_d3d = create_d3d11_device_for_adapter(None);
    let mut wgc_staging = StagingReadback::new();
    let mut monitors: Vec<WinMonitorEntry> = Vec::new();
    let mut monitor_infos: Vec<MonitorInfo> = Vec::new();
    let mut tier = Tier::Dxgi;
    let mut dxgi: Option<DxgiDuplicator> = None;
    let mut wgc: Option<WgcCapturer> = None;
    let mut gdi: Option<WinGdiCapturer> = None;
    let mut last_gdi_hash: Option<(u64, u32, u32, u32, [u32; 4])> = None;
    let mut fps_tracker = FpsTracker::new();
    let mut force_refresh_monitors = false;
    let mut consecutive_dim_mismatches: u32 = 0;
    let mut last_geom_check = Instant::now();

    while let Some(target) = control.wait_until_active() {
        if target.refresh_monitors || force_refresh_monitors || monitors.is_empty() {
            force_refresh_monitors = false;
            monitors = enumerate_monitors();
            monitor_infos = monitors.iter().map(|m| m.info.clone()).collect();
            on_event(CaptureEvent::Monitors(monitor_infos.clone()));
            if monitors.is_empty() {
                on_event(CaptureEvent::Error(Some(
                    "No monitors detected.".to_string(),
                )));
                control.wait_for(Duration::from_millis(750));
                continue;
            }
            tier = Tier::Dxgi;
            dxgi = None;
            wgc = None;
            last_gdi_hash = None;
            last_geom_check = Instant::now();
        }

        let active_idx = resolve_monitor_index(
            &monitor_infos,
            target.monitor_id,
            target.monitor_name.as_deref(),
            target.monitor_index,
        );
        let mon = &monitors[active_idx];
        if last_geom_check.elapsed() >= Duration::from_millis(250) {
            last_geom_check = Instant::now();
            if monitor_geometry_changed(mon) {
                dxgi = None;
                wgc = None;
                force_refresh_monitors = true;
                continue;
            }
        }
        let tick_start = Instant::now();

        match tier {
            Tier::Dxgi => {
                if dxgi.as_ref().is_none_or(|d| d.monitor() != mon.handle) {
                    match DxgiDuplicator::try_create(mon.handle) {
                        Ok(d) => dxgi = Some(d),
                        Err(_) => {
                            dxgi = None;
                            tier = if wgc_d3d.is_some() {
                                Tier::Wgc
                            } else {
                                Tier::Gdi
                            };
                            continue;
                        }
                    }
                }
                if let Some(d) = dxgi.as_mut() {
                    match d.acquire_and_read(
                        mon.info.width,
                        mon.info.height,
                        target.crop,
                        target.preview_phys_size,
                        &pool,
                    ) {
                        Ok(Some((w, h, pixels))) => {
                            consecutive_dim_mismatches = 0;
                            fps_tracker.record_frame(&control);
                            on_event(CaptureEvent::Frame(CapturedFrame {
                                width: w,
                                height: h,
                                source_size: [mon.info.width, mon.info.height],
                                captured_crop: target.crop,
                                pixels,
                                backend: "DXGI",
                            }));
                        }
                        Ok(None) => {}
                        Err(DxgiError::AccessLost) => {
                            dxgi = None;
                            consecutive_dim_mismatches = 0;
                            force_refresh_monitors = true;
                            control.wait_for(Duration::from_millis(100));
                            continue;
                        }
                        Err(DxgiError::DimensionsChanged) => {
                            dxgi = None;
                            consecutive_dim_mismatches =
                                consecutive_dim_mismatches.saturating_add(1);
                            if consecutive_dim_mismatches >= 3 {
                                consecutive_dim_mismatches = 0;
                                tier = if wgc_d3d.is_some() {
                                    Tier::Wgc
                                } else {
                                    Tier::Gdi
                                };
                            } else {
                                force_refresh_monitors = true;
                                control.wait_for(Duration::from_millis(100));
                            }
                            continue;
                        }
                        Err(DxgiError::Unsupported) => {
                            dxgi = None;
                            tier = if wgc_d3d.is_some() {
                                Tier::Wgc
                            } else {
                                Tier::Gdi
                            };
                            continue;
                        }
                    }
                }
            }
            Tier::Wgc => {
                let Some((device, context)) = wgc_d3d.as_ref() else {
                    tier = Tier::Gdi;
                    continue;
                };
                if wgc.as_ref().is_none_or(|w| w.monitor() != mon.handle) {
                    match WgcCapturer::try_create(device, mon.handle) {
                        Ok(w) => wgc = Some(w),
                        Err(_) => {
                            wgc = None;
                            tier = Tier::Gdi;
                            continue;
                        }
                    }
                }
                if let Some(w) = wgc.as_mut() {
                    match w.try_read(
                        device,
                        context,
                        &mut wgc_staging,
                        mon.info.width,
                        mon.info.height,
                        target.crop,
                        target.preview_phys_size,
                        &pool,
                    ) {
                        WgcReadResult::Frame(fw, fh, pixels) => {
                            fps_tracker.record_frame(&control);
                            on_event(CaptureEvent::Frame(CapturedFrame {
                                width: fw,
                                height: fh,
                                source_size: [mon.info.width, mon.info.height],
                                captured_crop: target.crop,
                                pixels,
                                backend: "WGC",
                            }));
                        }
                        WgcReadResult::DimensionsChanged => {
                            force_refresh_monitors = true;
                            control.wait_for(Duration::from_millis(100));
                            continue;
                        }
                        WgcReadResult::NoFrame => {}
                    }
                }
            }
            Tier::Gdi => {
                if gdi.is_none() {
                    match WinGdiCapturer::new() {
                        Ok(g) => gdi = Some(g),
                        Err(err) => {
                            on_event(CaptureEvent::Error(Some(err.to_string())));
                            control.wait_for(Duration::from_millis(500));
                            continue;
                        }
                    }
                }
                if let Some(g) = gdi.as_mut() {
                    let (rx, ry, cw, ch) =
                        target.crop.to_pixel_rect(mon.info.width, mon.info.height);
                    let (dw, dh) = fit_capture_size(
                        cw,
                        ch,
                        target.preview_phys_size[0],
                        target.preview_phys_size[1],
                    );
                    if let Ok(bgra) =
                        g.capture_bgra(mon.info.x + rx, mon.info.y + ry, cw, ch, dw, dh)
                    {
                        fps_tracker.record_frame(&control);
                        let hash = frame_hash(bgra, dw, dh);
                        let ckey = [
                            target.crop.min_x.to_bits(),
                            target.crop.min_y.to_bits(),
                            target.crop.max_x.to_bits(),
                            target.crop.max_y.to_bits(),
                        ];
                        let key = (hash, dw, dh, mon.info.id, ckey);
                        if last_gdi_hash != Some(key) {
                            last_gdi_hash = Some(key);
                            let mut pixels = pool.take((dw as usize).saturating_mul(dh as usize));
                            pack_bgra_region(
                                bgra,
                                dw as usize * 4,
                                0,
                                0,
                                dw as usize,
                                dh as usize,
                                dw,
                                dh,
                                false,
                                &mut pixels,
                            );
                            on_event(CaptureEvent::Frame(CapturedFrame {
                                width: dw,
                                height: dh,
                                source_size: [mon.info.width, mon.info.height],
                                captured_crop: target.crop,
                                pixels,
                                backend: "GDI",
                            }));
                        }
                    }
                }
            }
        }

        let remaining = target.interval.saturating_sub(tick_start.elapsed());
        if !remaining.is_zero() {
            control.wait_for(remaining);
        }
    }
}
