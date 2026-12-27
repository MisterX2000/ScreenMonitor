use std::sync::Arc;
use std::time::Duration;

use crate::crop::CropRect;
use crate::state::MonitorInfo;

#[cfg(target_os = "linux")]
mod linux_wayland;
#[cfg(target_os = "linux")]
mod linux_x11;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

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

/// Converts a strided BGRA buffer region `(src_x, src_y, src_w, src_h)` directly into a
/// `0x00RRGGBB` buffer sized `(dst_w, dst_h)` (nearest-neighbor fixed-point downscale).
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

    for dy in 0..dh {
        let sy = src_y + (dy * sh) / dh;
        let row_base = sy.saturating_mul(src_stride);
        for dx in 0..dw {
            let sx = src_x + (dx * sw) / dw;
            let off = row_base + sx * 4;
            if off + 3 < src.len() {
                let (r, g, b) = if is_rgba {
                    (src[off] as u32, src[off + 1] as u32, src[off + 2] as u32)
                } else {
                    (src[off + 2] as u32, src[off + 1] as u32, src[off] as u32)
                };
                out.push((r << 16) | (g << 8) | b);
            } else {
                out.push(0);
            }
        }
    }
}

pub struct CaptureWorker {
    #[cfg(target_os = "macos")]
    inner: macos::MacCaptureWorker,
    #[cfg(target_os = "windows")]
    inner: windows::WinCaptureWorker,
    #[cfg(target_os = "linux")]
    inner: LinuxInner,
}

#[cfg(target_os = "linux")]
enum LinuxInner {
    X11(linux_x11::X11CaptureWorker),
    Wayland(linux_wayland::WaylandCaptureWorker),
}

impl CaptureWorker {
    pub fn spawn(
        initial: CaptureTarget,
        #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
        wayland_restore_token: Option<String>,
        on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
    ) -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                inner: macos::MacCaptureWorker::spawn(initial, on_event),
            }
        }
        #[cfg(target_os = "windows")]
        {
            Self {
                inner: windows::WinCaptureWorker::spawn(initial, on_event),
            }
        }
        #[cfg(target_os = "linux")]
        {
            let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
                || std::env::var("XDG_SESSION_TYPE")
                    .is_ok_and(|s| s.eq_ignore_ascii_case("wayland"));
            let inner = if is_wayland {
                LinuxInner::Wayland(linux_wayland::WaylandCaptureWorker::spawn(
                    wayland_restore_token,
                    initial,
                    on_event,
                ))
            } else {
                LinuxInner::X11(linux_x11::X11CaptureWorker::spawn(initial, on_event))
            };
            Self { inner }
        }
    }

    pub fn update(&self, f: impl FnOnce(&mut CaptureTarget)) {
        #[cfg(target_os = "macos")]
        self.inner.update(f);
        #[cfg(target_os = "windows")]
        self.inner.update(f);
        #[cfg(target_os = "linux")]
        match &self.inner {
            LinuxInner::X11(w) => w.update(f),
            LinuxInner::Wayland(w) => w.update(f),
        }
    }

    pub fn actual_fps(&self) -> f32 {
        #[cfg(target_os = "macos")]
        {
            self.inner.actual_fps()
        }
        #[cfg(target_os = "windows")]
        {
            self.inner.actual_fps()
        }
        #[cfg(target_os = "linux")]
        match &self.inner {
            LinuxInner::X11(w) => w.actual_fps(),
            LinuxInner::Wayland(w) => w.actual_fps(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_bgra_region_handles_bgra_and_rgba() {
        // 2x2 BGRA image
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
}
