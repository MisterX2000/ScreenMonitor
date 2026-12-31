use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

use crate::crop::CropRect;
use crate::state::{MonitorInfo, update_fps_ema};

#[cfg(target_os = "linux")]
mod linux_wayland;
#[cfg(target_os = "linux")]
mod linux_x11;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// Shared pool for recycling `Vec<u32>` frame pixel buffers between the UI and capture worker.
#[derive(Clone, Default)]
pub struct FramePool {
    buffers: Arc<Mutex<Vec<Vec<u32>>>>,
}

impl FramePool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn take(&self, min_cap: usize) -> Vec<u32> {
        let mut guard = self.buffers.lock();
        if let Some(mut v) = guard.pop() {
            v.clear();
            if v.capacity() < min_cap {
                v.reserve(min_cap - v.capacity());
            }
            v
        } else {
            Vec::with_capacity(min_cap)
        }
    }

    pub fn recycle(&self, mut buf: Vec<u32>) {
        // Cap retained buffer size (~64 MB) to avoid holding huge transient buffers forever.
        if buf.capacity() == 0 || buf.capacity() > 16 * 1024 * 1024 {
            return;
        }
        buf.clear();
        let mut guard = self.buffers.lock();
        if guard.len() < 3 {
            guard.push(buf);
        }
    }
}

/// Captured preview image packed as `0x00RRGGBB` pixels for direct `softbuffer` blitting.
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub source_size: [u32; 2],
    pub captured_crop: CropRect,
    pub pixels: Vec<u32>,
    pub backend: &'static str,
}

pub enum CaptureEvent {
    Monitors(Vec<MonitorInfo>),
    Frame(CapturedFrame),
    Error(Option<String>),
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    RestoreToken(String),
}

#[derive(Debug, Clone)]
pub struct CaptureTarget {
    pub monitor_id: Option<u32>,
    pub monitor_name: Option<String>,
    pub monitor_index: usize,
    pub crop: CropRect,
    pub preview_phys_size: [u32; 2],
    pub interval: Duration,
    pub paused: bool,
    pub refresh_monitors: bool,
    pub allow_capture: bool,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub own_window_number: isize,
}

/// Shared synchronization, shutdown flag, and lock-free FPS readout for all capture workers.
pub struct WorkerControl {
    pub(crate) target: Mutex<CaptureTarget>,
    pub(crate) cvar: Condvar,
    shutdown: AtomicBool,
    fps_bits: AtomicU32,
}

impl WorkerControl {
    pub fn new(initial: CaptureTarget) -> Arc<Self> {
        Arc::new(Self {
            target: Mutex::new(initial),
            cvar: Condvar::new(),
            shutdown: AtomicBool::new(false),
            fps_bits: AtomicU32::new(0.0_f32.to_bits()),
        })
    }

    pub fn update(&self, f: impl FnOnce(&mut CaptureTarget)) {
        let mut t = self.target.lock();
        f(&mut t);
        self.cvar.notify_all();
    }

    pub fn request_shutdown(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.cvar.notify_all();
    }

    pub fn is_shutdown(&self) -> bool {
        self.shutdown.load(Ordering::Relaxed)
    }

    pub fn actual_fps(&self) -> f32 {
        f32::from_bits(self.fps_bits.load(Ordering::Relaxed))
    }

    pub fn store_fps(&self, fps: f32) {
        self.fps_bits.store(fps.to_bits(), Ordering::Relaxed);
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn snapshot_target(&self) -> CaptureTarget {
        self.target.lock().clone()
    }

    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub fn wait_until_active_with(&self, mut on_pause: impl FnMut()) -> Option<CaptureTarget> {
        let mut t = self.target.lock();
        while t.paused && !self.is_shutdown() {
            on_pause();
            self.cvar.wait(&mut t);
        }
        if self.is_shutdown() {
            return None;
        }
        let copy = t.clone();
        t.refresh_monitors = false;
        Some(copy)
    }

    #[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
    pub fn wait_until_active(&self) -> Option<CaptureTarget> {
        self.wait_until_active_with(|| {})
    }

    pub fn wait_for(&self, dur: Duration) {
        let mut t = self.target.lock();
        if self.is_shutdown() || t.refresh_monitors {
            return;
        }
        let _ = self.cvar.wait_for(&mut t, dur);
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn wait_until_changed(&self) {
        let mut t = self.target.lock();
        if !self.is_shutdown() && !t.refresh_monitors {
            self.cvar.wait(&mut t);
        }
    }
}

/// Tracks instantaneous capture cadence with an EMA and publishes it atomically.
pub struct FpsTracker {
    last_frame: Option<Instant>,
    ema: f32,
}

impl FpsTracker {
    pub const fn new() -> Self {
        Self {
            last_frame: None,
            ema: 0.0,
        }
    }

    pub fn record_frame(&mut self, control: &WorkerControl) -> Instant {
        let now = Instant::now();
        if let Some(prev) = self.last_frame {
            self.ema = update_fps_ema(self.ema, now.duration_since(prev).as_secs_f32());
            control.store_fps(self.ema);
        }
        self.last_frame = Some(now);
        now
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn last_frame(&self) -> Option<Instant> {
        self.last_frame
    }
}

/// Computes an XXH3 content hash including frame dimensions for unchanged-frame skipping.
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub fn frame_hash(bytes: &[u8], w: u32, h: u32) -> u64 {
    use xxhash_rust::xxh3::Xxh3;
    let mut hsh = Xxh3::new();
    hsh.update(&w.to_le_bytes());
    hsh.update(&h.to_le_bytes());
    hsh.update(bytes);
    hsh.digest()
}

/// Display scanout rotation relative to upright desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub enum DisplayRotation {
    Identity,
    Rotate90,
    Rotate180,
    Rotate270,
}

/// Computes the pair of source indices for a 2×2 box-average sample along one axis.
#[inline]
pub fn box_sample_pair(
    dst_idx: usize,
    src_start: usize,
    src_len: usize,
    dst_len: usize,
) -> (usize, usize) {
    let max_idx = src_start + src_len - 1;
    let denom = dst_len * 4;
    let a = (src_start + ((dst_idx * 4 + 1) * src_len) / denom).min(max_idx);
    let b = (src_start + ((dst_idx * 4 + 3) * src_len) / denom).min(max_idx);
    (a, b)
}

/// Fast SWAR 4-pixel average for packed `0x00RRGGBB` pixels with round-to-nearest.
#[inline]
pub fn avg4_rgb(a: u32, b: u32, c: u32, d: u32) -> u32 {
    let rb = ((a & 0x00FF_00FF)
        + (b & 0x00FF_00FF)
        + (c & 0x00FF_00FF)
        + (d & 0x00FF_00FF)
        + 0x0002_0002)
        >> 2;
    let g = ((a & 0x0000_FF00)
        + (b & 0x0000_FF00)
        + (c & 0x0000_FF00)
        + (d & 0x0000_FF00)
        + 0x0000_0200)
        >> 2;
    (rb & 0x00FF_00FF) | (g & 0x0000_FF00)
}

#[inline]
fn read_pixel_rgb(src: &[u8], off: usize, is_rgba: bool) -> u32 {
    if off + 3 < src.len() {
        let (r, g, b) = if is_rgba {
            (src[off] as u32, src[off + 1] as u32, src[off + 2] as u32)
        } else {
            (src[off + 2] as u32, src[off + 1] as u32, src[off] as u32)
        };
        (r << 16) | (g << 8) | b
    } else {
        0
    }
}

/// Maps an oriented desktop crop rectangle `(rx, ry, cw, ch)` on an oriented desktop of
/// `(desk_w, desk_h)` into unrotated physical scanout texture coordinates `(tx, ty, tw, th)`.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub fn map_crop_to_unrotated(
    crop_rect: (i32, i32, u32, u32),
    desk_w: u32,
    desk_h: u32,
    rot: DisplayRotation,
) -> (u32, u32, u32, u32) {
    let rx = crop_rect.0.max(0) as u32;
    let ry = crop_rect.1.max(0) as u32;
    let cw = crop_rect.2.max(1).min(desk_w.saturating_sub(rx).max(1));
    let ch = crop_rect.3.max(1).min(desk_h.saturating_sub(ry).max(1));
    match rot {
        DisplayRotation::Identity => (rx, ry, cw, ch),
        DisplayRotation::Rotate90 => {
            // DXGI_MODE_ROTATION_ROTATE90: scanout (sw=desk_h, sh=desk_w) rotates 90° CW to upright desktop.
            // Upright desktop (dx, dy) -> scanout (dy, desk_w - 1 - dx).
            let tx = ry;
            let ty = desk_w.saturating_sub(rx + cw);
            (tx, ty, ch, cw)
        }
        DisplayRotation::Rotate180 => {
            let tx = desk_w.saturating_sub(rx + cw);
            let ty = desk_h.saturating_sub(ry + ch);
            (tx, ty, cw, ch)
        }
        DisplayRotation::Rotate270 => {
            // DXGI_MODE_ROTATION_ROTATE270: scanout (sw=desk_h, sh=desk_w) rotates 90° CCW to upright desktop.
            // Upright desktop (dx, dy) -> scanout (desk_h - 1 - dy, dx).
            let tx = desk_h.saturating_sub(ry + ch);
            let ty = rx;
            (tx, ty, ch, cw)
        }
    }
}

/// Converts a strided BGRA/RGBA buffer region `(src_x, src_y, src_w, src_h)` directly into a
/// `0x00RRGGBB` buffer sized `(dst_w, dst_h)`. Uses fast 2×2 box downscaling when shrinking
/// so small UI text remains crisp.
#[cfg_attr(
    not(any(target_os = "windows", target_os = "macos", target_os = "linux", test)),
    allow(dead_code)
)]
#[allow(clippy::too_many_arguments)]
pub fn pack_bgra_region(
    src: &[u8],
    src_stride: usize,
    src_x: usize,
    src_y: usize,
    src_w: usize,
    src_h: usize,
    dst_w: u32,
    dst_h: u32,
    is_rgba: bool,
    out: &mut Vec<u32>,
) {
    let dw = dst_w.max(1) as usize;
    let dh = dst_h.max(1) as usize;
    let sw = src_w.max(1);
    let sh = src_h.max(1);
    out.clear();
    out.reserve(dw * dh);

    if dw == sw && dh == sh && !is_rgba && src_x == 0 && src_stride == sw * 4 {
        let start = src_y.saturating_mul(src_stride);
        let len = dh * dw * 4;
        if start + len <= src.len() {
            for px in src[start..start + len].as_chunks::<4>().0 {
                out.push(((px[2] as u32) << 16) | ((px[1] as u32) << 8) | (px[0] as u32));
            }
            return;
        }
    }

    if sw > dw || sh > dh {
        for dy in 0..dh {
            let (sy0, sy1) = box_sample_pair(dy, src_y, sh, dh);
            let row0 = sy0.saturating_mul(src_stride);
            let row1 = sy1.saturating_mul(src_stride);
            for dx in 0..dw {
                let (x0, x1) = box_sample_pair(dx, src_x, sw, dw);
                let p00 = read_pixel_rgb(src, row0 + x0 * 4, is_rgba);
                let p10 = read_pixel_rgb(src, row0 + x1 * 4, is_rgba);
                let p01 = read_pixel_rgb(src, row1 + x0 * 4, is_rgba);
                let p11 = read_pixel_rgb(src, row1 + x1 * 4, is_rgba);
                out.push(avg4_rgb(p00, p10, p01, p11));
            }
        }
        return;
    }

    for dy in 0..dh {
        let sy = src_y + (dy * sh) / dh;
        let row_base = sy.saturating_mul(src_stride);
        for dx in 0..dw {
            let sx = src_x + (dx * sw) / dw;
            out.push(read_pixel_rgb(src, row_base + sx * 4, is_rgba));
        }
    }
}

/// Converts a cropped unrotated BGRA staging buffer `(src_w × src_h)` into an upright
/// `0x00RRGGBB` buffer `(dst_w × dst_h)` according to `rot`, with 2×2 box downscaling.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
#[allow(clippy::too_many_arguments)]
pub fn pack_bgra_region_rotated(
    src: &[u8],
    src_stride: usize,
    src_w: usize,
    src_h: usize,
    dst_w: u32,
    dst_h: u32,
    rot: DisplayRotation,
    out: &mut Vec<u32>,
) {
    if rot == DisplayRotation::Identity {
        pack_bgra_region(
            src, src_stride, 0, 0, src_w, src_h, dst_w, dst_h, false, out,
        );
        return;
    }

    let dw = dst_w.max(1) as usize;
    let dh = dst_h.max(1) as usize;
    let sw = src_w.max(1);
    let sh = src_h.max(1);
    // Oriented dimensions of this cropped staging buffer.
    let (ow, oh) = match rot {
        DisplayRotation::Identity | DisplayRotation::Rotate180 => (sw, sh),
        DisplayRotation::Rotate90 | DisplayRotation::Rotate270 => (sh, sw),
    };
    out.clear();
    out.reserve(dw * dh);

    let sample_oriented = |ox: usize, oy: usize| -> u32 {
        let (tx, ty) = match rot {
            DisplayRotation::Identity => (ox, oy),
            // 90° CW: scanout (tx, ty) -> upright (sh - 1 - ty, tx)
            DisplayRotation::Rotate90 => (oy, sh - 1 - ox),
            DisplayRotation::Rotate180 => (sw - 1 - ox, sh - 1 - oy),
            // 90° CCW (270° CW): scanout (tx, ty) -> upright (ty, sw - 1 - tx)
            DisplayRotation::Rotate270 => (sw - 1 - oy, ox),
        };
        read_pixel_rgb(src, ty.saturating_mul(src_stride) + tx * 4, false)
    };

    if ow > dw || oh > dh {
        for dy in 0..dh {
            let (oy0, oy1) = box_sample_pair(dy, 0, oh, dh);
            for dx in 0..dw {
                let (ox0, ox1) = box_sample_pair(dx, 0, ow, dw);
                let p00 = sample_oriented(ox0, oy0);
                let p10 = sample_oriented(ox1, oy0);
                let p01 = sample_oriented(ox0, oy1);
                let p11 = sample_oriented(ox1, oy1);
                out.push(avg4_rgb(p00, p10, p01, p11));
            }
        }
    } else {
        for dy in 0..dh {
            let oy = (dy * oh) / dh;
            for dx in 0..dw {
                let ox = (dx * ow) / dw;
                out.push(sample_oriented(ox, oy));
            }
        }
    }
}

#[cfg(target_os = "macos")]
type PlatformWorker = macos::MacCaptureWorker;
#[cfg(target_os = "windows")]
type PlatformWorker = windows::WinCaptureWorker;
#[cfg(target_os = "linux")]
#[allow(dead_code)]
enum PlatformWorker {
    X11(linux_x11::X11CaptureWorker),
    Wayland(linux_wayland::WaylandCaptureWorker),
}

pub struct CaptureWorker {
    control: Arc<WorkerControl>,
    _inner: PlatformWorker,
}

impl CaptureWorker {
    pub fn spawn(
        initial: CaptureTarget,
        #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
        wayland_restore_token: Option<String>,
        pool: FramePool,
        on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
    ) -> Self {
        let control = WorkerControl::new(initial);
        #[cfg(target_os = "macos")]
        let inner = macos::MacCaptureWorker::spawn(Arc::clone(&control), pool, on_event);
        #[cfg(target_os = "windows")]
        let inner = windows::WinCaptureWorker::spawn(Arc::clone(&control), pool, on_event);
        #[cfg(target_os = "linux")]
        let inner = {
            let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
                || std::env::var("XDG_SESSION_TYPE")
                    .is_ok_and(|s| s.eq_ignore_ascii_case("wayland"));
            if is_wayland {
                PlatformWorker::Wayland(linux_wayland::WaylandCaptureWorker::spawn(
                    wayland_restore_token,
                    Arc::clone(&control),
                    pool,
                    on_event,
                ))
            } else {
                PlatformWorker::X11(linux_x11::X11CaptureWorker::spawn(
                    Arc::clone(&control),
                    pool,
                    on_event,
                ))
            }
        };
        Self {
            control,
            _inner: inner,
        }
    }

    pub fn update(&self, f: impl FnOnce(&mut CaptureTarget)) {
        self.control.update(f);
    }

    pub fn actual_fps(&self) -> f32 {
        self.control.actual_fps()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_bgra_region_handles_bgra_and_rgba() {
        let bgra = [
            10, 20, 30, 255, // (0,0) -> RGB(30,20,10)
            40, 50, 60, 255, // (1,0) -> RGB(60,50,40)
            70, 80, 90, 255, // (0,1)
            100, 110, 120, 255, // (1,1)
        ];
        let mut out = Vec::new();
        pack_bgra_region(&bgra, 8, 0, 0, 2, 2, 2, 2, false, &mut out);
        assert_eq!(out[0], 0x001E_140A);
        assert_eq!(out[1], 0x003C_3228);

        pack_bgra_region(&bgra, 8, 1, 0, 1, 1, 1, 1, true, &mut out);
        assert_eq!(out, vec![0x0028_323C]);
    }

    #[test]
    fn pack_bgra_region_downscales_with_box_average() {
        let bgra = [
            0, 0, 0, 255, // (0,0)
            255, 255, 255, 255, // (1,0)
            255, 255, 255, 255, // (0,1)
            0, 0, 0, 255, // (1,1)
        ];
        let mut out = Vec::new();
        pack_bgra_region(&bgra, 8, 0, 0, 2, 2, 1, 1, false, &mut out);
        assert_eq!(out, vec![0x0080_8080]);
    }

    #[test]
    fn rotation_mapping_and_packing_all_orientations() {
        let mk = |r: u8| [0u8, 0, r, 255];
        let mut tex = Vec::new();
        for r in 1u8..=6 {
            tex.extend_from_slice(&mk(r));
        }
        let stride = 3 * 4;
        let mut out = Vec::new();

        pack_bgra_region_rotated(
            &tex,
            stride,
            3,
            2,
            3,
            2,
            DisplayRotation::Identity,
            &mut out,
        );
        assert_eq!(
            out,
            vec![
                0x0001_0000,
                0x0002_0000,
                0x0003_0000,
                0x0004_0000,
                0x0005_0000,
                0x0006_0000,
            ]
        );

        pack_bgra_region_rotated(
            &tex,
            stride,
            3,
            2,
            2,
            3,
            DisplayRotation::Rotate90,
            &mut out,
        );
        assert_eq!(
            out,
            vec![
                0x0004_0000,
                0x0001_0000,
                0x0005_0000,
                0x0002_0000,
                0x0006_0000,
                0x0003_0000,
            ]
        );

        pack_bgra_region_rotated(
            &tex,
            stride,
            3,
            2,
            3,
            2,
            DisplayRotation::Rotate180,
            &mut out,
        );
        assert_eq!(
            out,
            vec![
                0x0006_0000,
                0x0005_0000,
                0x0004_0000,
                0x0003_0000,
                0x0002_0000,
                0x0001_0000,
            ]
        );

        pack_bgra_region_rotated(
            &tex,
            stride,
            3,
            2,
            2,
            3,
            DisplayRotation::Rotate270,
            &mut out,
        );
        assert_eq!(
            out,
            vec![
                0x0003_0000,
                0x0006_0000,
                0x0002_0000,
                0x0005_0000,
                0x0001_0000,
                0x0004_0000,
            ]
        );

        let (tx, ty, tw, th) = map_crop_to_unrotated((1, 1, 1, 2), 2, 3, DisplayRotation::Rotate90);
        assert_eq!((tx, ty, tw, th), (1, 0, 2, 1));
        let crop_start = ty as usize * stride + tx as usize * 4;
        pack_bgra_region_rotated(
            &tex[crop_start..],
            stride,
            tw as usize,
            th as usize,
            1,
            2,
            DisplayRotation::Rotate90,
            &mut out,
        );
        assert_eq!(out, vec![0x0002_0000, 0x0003_0000]);

        let (tx, ty, tw, th) =
            map_crop_to_unrotated((1, 1, 1, 2), 2, 3, DisplayRotation::Rotate270);
        assert_eq!((tx, ty, tw, th), (0, 1, 2, 1));
        let crop_start = ty as usize * stride + tx as usize * 4;
        pack_bgra_region_rotated(
            &tex[crop_start..],
            stride,
            tw as usize,
            th as usize,
            1,
            2,
            DisplayRotation::Rotate270,
            &mut out,
        );
        assert_eq!(out, vec![0x0005_0000, 0x0004_0000]);

        let (tx, ty, tw, th) =
            map_crop_to_unrotated((1, 0, 2, 1), 3, 2, DisplayRotation::Rotate180);
        assert_eq!((tx, ty, tw, th), (0, 1, 2, 1));
        let crop_start = ty as usize * stride + tx as usize * 4;
        pack_bgra_region_rotated(
            &tex[crop_start..],
            stride,
            tw as usize,
            th as usize,
            2,
            1,
            DisplayRotation::Rotate180,
            &mut out,
        );
        assert_eq!(out, vec![0x0005_0000, 0x0004_0000]);
    }

    #[test]
    fn frame_pool_recycles_capacity() {
        let pool = FramePool::new();
        let mut buf = pool.take(1024);
        buf.resize(512, 0x00FF_00FF);
        let cap = buf.capacity();
        pool.recycle(buf);
        let reused = pool.take(512);
        assert!(reused.is_empty());
        assert_eq!(reused.capacity(), cap);
    }
}
