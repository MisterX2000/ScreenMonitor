use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, IDXGIDevice,
    IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, COLORONCOLOR, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GdiFlush, GetDC,
    GetMonitorInfoW, HDC, HGDIOBJ, HMONITOR, MONITORINFOEXW, ReleaseDC, SRCCOPY, SelectObject,
    SetStretchBltMode, StretchBlt,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::core::{BOOL, Interface};
use xxhash_rust::xxh3::Xxh3;

use crate::capture::{CaptureEvent, CaptureTarget, CapturedFrame, pack_bgra_region};
use crate::crop::CropRect;
use crate::state::{MonitorInfo, fit_capture_size, resolve_monitor_index, update_fps_ema};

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

pub struct WinCaptureWorker {
    control: Arc<(Mutex<CaptureTarget>, Condvar)>,
    shutdown: Arc<AtomicBool>,
    fps_bits: Arc<AtomicU32>,
    handle: Option<JoinHandle<()>>,
}

impl WinCaptureWorker {
    pub fn spawn(
        initial: CaptureTarget,
        on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
    ) -> Self {
        let control = Arc::new((Mutex::new(initial), Condvar::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let fps_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));
        let c_ctrl = Arc::clone(&control);
        let c_shut = Arc::clone(&shutdown);
        let c_fps = Arc::clone(&fps_bits);
        let handle = thread::Builder::new()
            .name("win-capture".to_string())
            .spawn(move || {
                let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                win_loop(c_ctrl, c_shut, c_fps, on_event);
                if hr.is_ok() {
                    unsafe { CoUninitialize() };
                }
            })
            .expect("failed to spawn Windows capture thread");
        Self {
            control,
            shutdown,
            fps_bits,
            handle: Some(handle),
        }
    }

    pub fn update(&self, f: impl FnOnce(&mut CaptureTarget)) {
        let (lock, cvar) = &*self.control;
        let mut t = lock.lock();
        f(&mut t);
        cvar.notify_all();
    }

    pub fn actual_fps(&self) -> f32 {
        f32::from_bits(self.fps_bits.load(Ordering::Relaxed))
    }
}

impl Drop for WinCaptureWorker {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.control.1.notify_all();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn create_d3d11_device() -> Option<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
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

struct StagingReadback {
    tex: Option<ID3D11Texture2D>,
    size: (u32, u32),
}

impl StagingReadback {
    fn new() -> Self {
        Self {
            tex: None,
            size: (0, 0),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn read_cropped(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
        src_full_w: u32,
        src_full_h: u32,
        crop: CropRect,
        preview_size: [u32; 2],
    ) -> Option<(u32, u32, Vec<u32>)> {
        let (rx, ry, cw, ch) = crop.to_pixel_rect(src_full_w, src_full_h);
        if self.tex.is_none() || self.size != (cw, ch) {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: cw,
                Height: ch,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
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
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut t)) }.ok()?;
            self.tex = t;
            self.size = (cw, ch);
        }
        let dst = self.tex.as_ref()?;
        let src_box = D3D11_BOX {
            left: rx as u32,
            top: ry as u32,
            front: 0,
            right: (rx as u32 + cw).min(src_full_w),
            bottom: (ry as u32 + ch).min(src_full_h),
            back: 1,
        };
        // Copy only the cropped monitor region to staging memory.
        unsafe {
            context.CopySubresourceRegion(dst, 0, 0, 0, 0, src, 0, Some(&src_box));
        }
        let mut mapped = Default::default();
        unsafe { context.Map(dst, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.ok()?;
        let (dw, dh) = fit_capture_size(cw, ch, preview_size[0], preview_size[1]);
        let pitch = mapped.RowPitch as usize;
        let len = pitch * ch as usize;
        let mut pixels = Vec::new();
        if !mapped.pData.is_null() {
            // SAFETY: Valid mapped staging buffer of `pitch * ch` bytes.
            let slice = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), len) };
            pack_bgra_region(
                slice,
                pitch,
                0,
                0,
                cw as usize,
                ch as usize,
                dw,
                dh,
                false,
                &mut pixels,
            );
        }
        unsafe { context.Unmap(dst, 0) };
        if pixels.is_empty() {
            None
        } else {
            Some((dw, dh, pixels))
        }
    }
}

struct DxgiDuplicator {
    duplication: IDXGIOutputDuplication,
    monitor: HMONITOR,
    has_first_frame: bool,
}

impl DxgiDuplicator {
    fn try_create(device: &ID3D11Device, target: HMONITOR) -> Result<Self, &'static str> {
        let factory: IDXGIFactory1 =
            unsafe { CreateDXGIFactory1() }.map_err(|_| "CreateDXGIFactory1 failed")?;
        let mut ai = 0;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(ai) } {
            ai += 1;
            let mut oi = 0;
            while let Ok(output) = unsafe { adapter.EnumOutputs(oi) } {
                oi += 1;
                let Ok(desc) = (unsafe { output.GetDesc() }) else {
                    continue;
                };
                if desc.Monitor == target {
                    let out1: IDXGIOutput1 =
                        output.cast().map_err(|_| "IDXGIOutput1 cast failed")?;
                    let dup = unsafe { out1.DuplicateOutput(device) }
                        .map_err(|_| "DuplicateOutput unsupported")?;
                    return Ok(Self {
                        duplication: dup,
                        monitor: target,
                        has_first_frame: false,
                    });
                }
            }
        }
        Err("Monitor output not found")
    }

    #[allow(clippy::too_many_arguments)]
    fn acquire_and_read(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        staging: &mut StagingReadback,
        mon_w: u32,
        mon_h: u32,
        crop: CropRect,
        preview_size: [u32; 2],
    ) -> Result<Option<(u32, u32, Vec<u32>)>, bool> {
        let mut info = Default::default();
        let mut res = None;
        // Non-blocking poll so the capture thread sleeps in kernel Condvar rather
        // than spinning inside the GPU driver's timeout wait.
        let r = unsafe { self.duplication.AcquireNextFrame(0, &mut info, &mut res) };
        if let Err(err) = r {
            let code = err.code();
            if code == DXGI_ERROR_WAIT_TIMEOUT {
                return Ok(None);
            }
            if code == DXGI_ERROR_ACCESS_LOST {
                return Err(true);
            }
            return Err(false);
        }
        // Skip metadata/cursor-only notifications once we have an initial frame.
        if self.has_first_frame && info.LastPresentTime == 0 && info.AccumulatedFrames == 0 {
            unsafe {
                let _ = self.duplication.ReleaseFrame();
            }
            return Ok(None);
        }
        let out = res.and_then(|r| {
            let tex: ID3D11Texture2D = r.cast().ok()?;
            staging.read_cropped(device, context, &tex, mon_w, mon_h, crop, preview_size)
        });
        if out.is_some() {
            self.has_first_frame = true;
        }
        unsafe {
            let _ = self.duplication.ReleaseFrame();
        }
        Ok(out)
    }
}

struct WgcCapturer {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    monitor: HMONITOR,
}

impl WgcCapturer {
    fn try_create(device: &ID3D11Device, target: HMONITOR) -> Result<Self, &'static str> {
        let interop: IGraphicsCaptureItemInterop =
            windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(|_| "WGC interop unavailable")?;
        let item: GraphicsCaptureItem =
            unsafe { interop.CreateForMonitor(target) }.map_err(|_| "CreateForMonitor failed")?;
        let size = item.Size().map_err(|_| "item.Size failed")?;
        let dxgi_dev: IDXGIDevice = device.cast().map_err(|_| "IDXGIDevice cast failed")?;
        let insp = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_dev) }
            .map_err(|_| "WinRT D3D device failed")?;
        let winrt_dev = insp
            .cast::<windows::Graphics::DirectX::Direct3D11::IDirect3DDevice>()
            .map_err(|_| "IDirect3DDevice cast failed")?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_dev,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .map_err(|_| "CreateFreeThreaded failed")?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(|_| "CreateCaptureSession failed")?;
        let _ = session.SetIsCursorCaptureEnabled(true);
        let _ = session.SetIsBorderRequired(false);
        session.StartCapture().map_err(|_| "StartCapture failed")?;
        Ok(Self {
            pool,
            session,
            monitor: target,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn try_read(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        staging: &mut StagingReadback,
        mon_w: u32,
        mon_h: u32,
        crop: CropRect,
        preview_size: [u32; 2],
    ) -> Option<(u32, u32, Vec<u32>)> {
        let frame = self.pool.TryGetNextFrame().ok()?;
        let surf = frame.Surface().ok()?;
        let access: windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess =
            surf.cast().ok()?;
        let tex: ID3D11Texture2D = unsafe { access.GetInterface() }.ok()?;
        let out = staging.read_cropped(device, context, &tex, mon_w, mon_h, crop, preview_size);
        let _ = frame.Close();
        out
    }
}

impl Drop for WgcCapturer {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

struct WinGdiCapturer {
    hdc_mem: HDC,
    hbitmap: HGDIOBJ,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    width: u32,
    height: u32,
}

impl WinGdiCapturer {
    fn new() -> Result<Self, &'static str> {
        let hdc_mem = unsafe { CreateCompatibleDC(None) };
        if hdc_mem.is_invalid() {
            return Err("CreateCompatibleDC failed");
        }
        unsafe { SetStretchBltMode(hdc_mem, COLORONCOLOR) };
        Ok(Self {
            hdc_mem,
            hbitmap: HGDIOBJ::default(),
            old_obj: HGDIOBJ::default(),
            bits: std::ptr::null_mut(),
            width: 0,
            height: 0,
        })
    }

    fn ensure_surface(&mut self, w: u32, h: u32) -> Result<(), &'static str> {
        if self.width == w && self.height == h && !self.hbitmap.is_invalid() {
            return Ok(());
        }
        if !self.hbitmap.is_invalid() {
            unsafe {
                if !self.old_obj.is_invalid() {
                    SelectObject(self.hdc_mem, self.old_obj);
                    self.old_obj = HGDIOBJ::default();
                }
                let _ = DeleteObject(self.hbitmap);
            }
            self.hbitmap = HGDIOBJ::default();
            self.bits = std::ptr::null_mut();
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut raw_bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbm = unsafe {
            CreateDIBSection(
                Some(self.hdc_mem),
                &bmi,
                DIB_RGB_COLORS,
                &mut raw_bits,
                None,
                0,
            )
        }
        .map_err(|_| "CreateDIBSection failed")?;
        if raw_bits.is_null() {
            unsafe {
                let _ = DeleteObject(hbm.into());
            }
            return Err("DIBSection bits null");
        }
        let old = unsafe { SelectObject(self.hdc_mem, hbm.into()) };
        self.hbitmap = hbm.into();
        self.old_obj = old;
        self.bits = raw_bits.cast::<u8>();
        self.width = w;
        self.height = h;
        Ok(())
    }

    fn capture_bgra(
        &mut self,
        src_x: i32,
        src_y: i32,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
    ) -> Result<&[u8], &'static str> {
        let src_w = src_w.max(1);
        let src_h = src_h.max(1);
        let dst_w = dst_w.max(1).min(src_w);
        let dst_h = dst_h.max(1).min(src_h);
        self.ensure_surface(dst_w, dst_h)?;
        let screen_dc = unsafe { GetDC(None) };
        if screen_dc.is_invalid() {
            return Err("GetDC failed");
        }
        let ok = unsafe {
            let r = if dst_w == src_w && dst_h == src_h {
                BitBlt(
                    self.hdc_mem,
                    0,
                    0,
                    dst_w as i32,
                    dst_h as i32,
                    Some(screen_dc),
                    src_x,
                    src_y,
                    SRCCOPY,
                )
                .is_ok()
            } else {
                StretchBlt(
                    self.hdc_mem,
                    0,
                    0,
                    dst_w as i32,
                    dst_h as i32,
                    Some(screen_dc),
                    src_x,
                    src_y,
                    src_w as i32,
                    src_h as i32,
                    SRCCOPY,
                )
                .as_bool()
            };
            let _ = ReleaseDC(None, screen_dc);
            let _ = GdiFlush();
            r
        };
        if !ok {
            return Err("GDI blit failed");
        }
        let len = (dst_w as usize) * (dst_h as usize) * 4;
        Ok(unsafe { std::slice::from_raw_parts(self.bits, len) })
    }
}

impl Drop for WinGdiCapturer {
    fn drop(&mut self) {
        unsafe {
            if !self.hbitmap.is_invalid() {
                if !self.old_obj.is_invalid() {
                    SelectObject(self.hdc_mem, self.old_obj);
                }
                let _ = DeleteObject(self.hbitmap);
            }
            if !self.hdc_mem.is_invalid() {
                let _ = DeleteDC(self.hdc_mem);
            }
        }
    }
}

fn frame_hash(bytes: &[u8], w: u32, h: u32) -> u64 {
    let mut hsh = Xxh3::new();
    hsh.update(&w.to_le_bytes());
    hsh.update(&h.to_le_bytes());
    hsh.update(bytes);
    hsh.digest()
}

fn wait_cond(control: &Arc<(Mutex<CaptureTarget>, Condvar)>, shutdown: &AtomicBool, dur: Duration) {
    let (lock, cvar) = &**control;
    let mut t = lock.lock();
    if shutdown.load(Ordering::Relaxed) || t.refresh_monitors {
        return;
    }
    let _ = cvar.wait_for(&mut t, dur);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tier {
    Dxgi,
    Wgc,
    Gdi,
}

fn win_loop(
    control: Arc<(Mutex<CaptureTarget>, Condvar)>,
    shutdown: Arc<AtomicBool>,
    fps_bits: Arc<AtomicU32>,
    on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
) {
    let d3d = create_d3d11_device();
    let mut staging = StagingReadback::new();
    let mut monitors: Vec<WinMonitorEntry> = Vec::new();
    let mut monitor_infos: Vec<MonitorInfo> = Vec::new();
    let mut tier = if d3d.is_some() { Tier::Dxgi } else { Tier::Gdi };
    let mut dxgi: Option<DxgiDuplicator> = None;
    let mut wgc: Option<WgcCapturer> = None;
    let mut gdi: Option<WinGdiCapturer> = None;
    let mut last_gdi_hash: Option<(u64, u32, u32, u32, [u32; 4])> = None;
    let mut last_frame_at: Option<Instant> = None;
    let mut fps_ema = 0.0_f32;

    while !shutdown.load(Ordering::Relaxed) {
        let target = {
            let (lock, cvar) = &*control;
            let mut t = lock.lock();
            while t.paused && !shutdown.load(Ordering::Relaxed) {
                cvar.wait(&mut t);
            }
            let copy = t.clone();
            t.refresh_monitors = false;
            copy
        };
        if shutdown.load(Ordering::Relaxed) {
            break;
        }

        if target.refresh_monitors || monitors.is_empty() {
            monitors = enumerate_monitors();
            monitor_infos = monitors.iter().map(|m| m.info.clone()).collect();
            on_event(CaptureEvent::Monitors(monitor_infos.clone()));
            if monitors.is_empty() {
                on_event(CaptureEvent::Error(Some(
                    "No monitors detected.".to_string(),
                )));
                wait_cond(&control, &shutdown, Duration::from_millis(750));
                continue;
            }
            tier = if d3d.is_some() { Tier::Dxgi } else { Tier::Gdi };
            dxgi = None;
            wgc = None;
        }

        let active_idx = resolve_monitor_index(
            &monitor_infos,
            target.monitor_id,
            target.monitor_name.as_deref(),
            target.monitor_index,
        );
        let mon = &monitors[active_idx];
        let tick_start = Instant::now();

        match tier {
            Tier::Dxgi => {
                let (device, context) = d3d.as_ref().unwrap();
                if dxgi.as_ref().is_none_or(|d| d.monitor != mon.handle) {
                    match DxgiDuplicator::try_create(device, mon.handle) {
                        Ok(d) => dxgi = Some(d),
                        Err(_) => {
                            dxgi = None;
                            tier = Tier::Wgc;
                            continue;
                        }
                    }
                }
                if let Some(d) = dxgi.as_mut() {
                    match d.acquire_and_read(
                        device,
                        context,
                        &mut staging,
                        mon.info.width,
                        mon.info.height,
                        target.crop,
                        target.preview_phys_size,
                    ) {
                        Ok(Some((w, h, pixels))) => {
                            let now = Instant::now();
                            if let Some(prev) = last_frame_at {
                                fps_ema =
                                    update_fps_ema(fps_ema, now.duration_since(prev).as_secs_f32());
                                fps_bits.store(fps_ema.to_bits(), Ordering::Relaxed);
                            }
                            last_frame_at = Some(now);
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
                        Err(true) => {
                            dxgi = None;
                            wait_cond(&control, &shutdown, Duration::from_millis(100));
                            continue;
                        }
                        Err(false) => {
                            dxgi = None;
                            tier = Tier::Wgc;
                            continue;
                        }
                    }
                }
            }
            Tier::Wgc => {
                let (device, context) = d3d.as_ref().unwrap();
                if wgc.as_ref().is_none_or(|w| w.monitor != mon.handle) {
                    match WgcCapturer::try_create(device, mon.handle) {
                        Ok(w) => wgc = Some(w),
                        Err(_) => {
                            wgc = None;
                            tier = Tier::Gdi;
                            continue;
                        }
                    }
                }
                if let Some(w) = wgc.as_mut()
                    && let Some((fw, fh, pixels)) = w.try_read(
                        device,
                        context,
                        &mut staging,
                        mon.info.width,
                        mon.info.height,
                        target.crop,
                        target.preview_phys_size,
                    )
                {
                    let now = Instant::now();
                    if let Some(prev) = last_frame_at {
                        fps_ema = update_fps_ema(fps_ema, now.duration_since(prev).as_secs_f32());
                        fps_bits.store(fps_ema.to_bits(), Ordering::Relaxed);
                    }
                    last_frame_at = Some(now);
                    on_event(CaptureEvent::Frame(CapturedFrame {
                        width: fw,
                        height: fh,
                        source_size: [mon.info.width, mon.info.height],
                        captured_crop: target.crop,
                        pixels,
                        backend: "WGC",
                    }));
                }
            }
            Tier::Gdi => {
                if gdi.is_none() {
                    match WinGdiCapturer::new() {
                        Ok(g) => gdi = Some(g),
                        Err(err) => {
                            on_event(CaptureEvent::Error(Some(err.to_string())));
                            wait_cond(&control, &shutdown, Duration::from_millis(500));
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
                        let now = Instant::now();
                        if let Some(prev) = last_frame_at {
                            fps_ema =
                                update_fps_ema(fps_ema, now.duration_since(prev).as_secs_f32());
                            fps_bits.store(fps_ema.to_bits(), Ordering::Relaxed);
                        }
                        last_frame_at = Some(now);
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
                            let mut pixels = Vec::new();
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
            wait_cond(&control, &shutdown, remaining);
        }
    }
}
