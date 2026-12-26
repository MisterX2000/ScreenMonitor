use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use eframe::egui;
use parking_lot::{Condvar, Mutex};
use xcap::Monitor;
use xxhash_rust::xxh3::Xxh3;

use crate::crop::CropRect;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    pub id: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub scale_factor_milli: u32,
    pub is_primary: bool,
}

impl MonitorInfo {
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn scale_factor(&self) -> f32 {
        (self.scale_factor_milli as f32 / 1000.0).max(0.5)
    }

    pub fn display_label(&self, index: usize) -> String {
        let primary_tag = if self.is_primary { " [Primary]" } else { "" };
        format!(
            "{}: {} ({}×{}){}",
            index + 1,
            self.name,
            self.width,
            self.height,
            primary_tag
        )
    }
}

pub struct CapturedFrame {
    /// Full source monitor dimensions in pixels (used for aspect ratio and scale math).
    pub source_size: [u32; 2],
    /// Normalized region covered by `image`.
    pub captured_crop: CropRect,
    pub image: egui::ColorImage,
}

pub struct CaptureUpdate {
    pub monitors: Option<Vec<MonitorInfo>>,
    pub active_index: usize,
    pub latest_frame: Option<CapturedFrame>,
    pub last_error: Option<Option<String>>,
    pub status_notice: Option<String>,
}

#[derive(Default)]
struct CaptureSnapshot {
    monitors: Vec<MonitorInfo>,
    active_index: usize,
    latest_frame: Option<CapturedFrame>,
    last_error: Option<String>,
    status_notice: Option<String>,
    dirty: bool,
    monitors_dirty: bool,
    error_dirty: bool,
}

impl CaptureSnapshot {
    fn set_monitors(&mut self, monitors: Vec<MonitorInfo>) {
        if self.monitors != monitors {
            self.monitors = monitors;
            self.monitors_dirty = true;
            self.dirty = true;
        }
    }

    fn set_error(&mut self, err: Option<String>) {
        if self.last_error != err {
            self.last_error = err;
            self.error_dirty = true;
            self.dirty = true;
        }
    }

    fn set_active_index(&mut self, idx: usize) {
        if self.active_index != idx {
            self.active_index = idx;
            self.dirty = true;
        }
    }

    fn set_notice(&mut self, notice: String) {
        self.status_notice = Some(notice);
        self.dirty = true;
    }

    fn set_frame(&mut self, frame: CapturedFrame) {
        self.latest_frame = Some(frame);
        self.dirty = true;
    }
}

struct WorkerControl {
    target_index: usize,
    target_id: Option<u32>,
    target_name: Option<String>,
    target_preview_size: [u32; 2],
    target_crop: CropRect,
    interval: Duration,
    paused: bool,
    force_refresh_monitors: bool,
    force_capture: bool,
    shutdown: bool,
}

/// Full-frame SIMD 64-bit hash (XXH3) over an RGBA buffer plus its dimensions
/// to skip unchanged GPU uploads without missing small UI/cursor/text updates.
pub fn frame_hash(bytes: &[u8], width: u32, height: u32) -> u64 {
    let mut hasher = Xxh3::new();
    hasher.update(&width.to_le_bytes());
    hasher.update(&height.to_le_bytes());
    hasher.update(bytes);
    hasher.digest()
}

/// Converts tightly packed opaque RGBA monitor capture bytes into an `egui::ColorImage`.
///
/// Screen captures from `xcap` are opaque (`a == 255`), so premultiplied and straight RGBA
/// are identical; using `as_chunks::<4>()` lets LLVM lower this to a bulk copy instead of
/// per-pixel alpha premultiplication.
pub(crate) fn rgba_to_color_image(size: [usize; 2], rgba: &[u8]) -> egui::ColorImage {
    let expected_len = size[0]
        .checked_mul(size[1])
        .and_then(|pixels| pixels.checked_mul(4))
        .expect("frame dimensions overflow");
    assert_eq!(
        expected_len,
        rgba.len(),
        "size: {size:?}, rgba.len(): {}",
        rgba.len()
    );
    let (chunks, remainder) = rgba.as_chunks::<4>();
    debug_assert!(remainder.is_empty());
    let pixels = chunks
        .iter()
        .map(|&[r, g, b, a]| egui::Color32::from_rgba_premultiplied(r, g, b, a))
        .collect();
    egui::ColorImage::new(size, pixels)
}

/// Converts tightly packed top-down 32-bit BGRA GDI capture bytes into an opaque `egui::ColorImage`.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) fn bgra_to_color_image(size: [usize; 2], bgra: &[u8]) -> egui::ColorImage {
    let expected_len = size[0]
        .checked_mul(size[1])
        .and_then(|pixels| pixels.checked_mul(4))
        .expect("frame dimensions overflow");
    assert_eq!(
        expected_len,
        bgra.len(),
        "size: {size:?}, bgra.len(): {}",
        bgra.len()
    );
    let (chunks, remainder) = bgra.as_chunks::<4>();
    debug_assert!(remainder.is_empty());
    let pixels = chunks
        .iter()
        .map(|&[b, g, r, _]| egui::Color32::from_rgba_premultiplied(r, g, b, 255))
        .collect();
    egui::ColorImage::new(size, pixels)
}

/// Fits `(src_w, src_h)` into `(max_w, max_h)` while preserving aspect ratio and never upscaling.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) fn fit_capture_size(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let sw = src_w.max(1);
    let sh = src_h.max(1);
    let mw = max_w.max(1);
    let mh = max_h.max(1);
    if sw <= mw && sh <= mh {
        return (sw, sh);
    }
    let scale = (mw as f32 / sw as f32).min(mh as f32 / sh as f32);
    let dw = (sw as f32 * scale).round().max(1.0).min(sw as f32) as u32;
    let dh = (sh as f32 * scale).round().max(1.0).min(sh as f32) as u32;
    (dw, dh)
}

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn crop_key(crop: CropRect) -> [u32; 4] {
    [
        crop.min_x.to_bits(),
        crop.min_y.to_bits(),
        crop.max_x.to_bits(),
        crop.max_y.to_bits(),
    ]
}

fn update_fps_ema(current_ema: f32, dt_secs: f32) -> f32 {
    if dt_secs <= 0.0005 {
        return current_ema;
    }
    let inst_fps = 1.0 / dt_secs;
    if current_ema == 0.0 {
        inst_fps
    } else {
        current_ema * 0.8 + inst_fps * 0.2
    }
}

/// Resolves the best matching monitor index by ID first, then name, then fallback index, else `0`.
pub fn resolve_monitor_index(
    monitors: &[MonitorInfo],
    preferred_id: Option<u32>,
    preferred_name: Option<&str>,
    fallback_idx: usize,
) -> usize {
    if monitors.is_empty() {
        return 0;
    }
    if let Some(id) = preferred_id
        && let Some(idx) = monitors.iter().position(|m| m.id == id)
    {
        return idx;
    }
    if let Some(name) = preferred_name
        && let Some(idx) = monitors.iter().position(|m| m.name == name)
    {
        return idx;
    }
    if fallback_idx < monitors.len() {
        return fallback_idx;
    }
    0
}

fn read_monitors() -> Result<(Vec<Monitor>, Vec<MonitorInfo>), String> {
    let raw = Monitor::all().map_err(|err| format_capture_error(&err.to_string()))?;
    let mut infos = Vec::with_capacity(raw.len());
    for (idx, m) in raw.iter().enumerate() {
        let id = m.id().unwrap_or(idx as u32);
        let name = m
            .friendly_name()
            .or_else(|_| m.name())
            .unwrap_or_else(|_| format!("Display {}", idx + 1));
        let width = m.width().unwrap_or(0);
        let height = m.height().unwrap_or(0);
        let x = m.x().unwrap_or(0);
        let y = m.y().unwrap_or(0);
        let scale_factor_milli = (m.scale_factor().unwrap_or(1.0).max(0.5) * 1000.0).round() as u32;
        let is_primary = m.is_primary().unwrap_or(idx == 0);
        infos.push(MonitorInfo {
            id,
            name,
            width,
            height,
            x,
            y,
            scale_factor_milli,
            is_primary,
        });
    }
    Ok((raw, infos))
}

fn format_capture_error(raw: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        let lower = raw.to_ascii_lowercase();
        if lower.contains("permission")
            || lower.contains("denied")
            || lower.contains("not authorized")
            || lower.contains("could not create image")
        {
            return format!(
                "{raw}\n\nGrant Screen Recording permission in:\nSystem Settings → Privacy & Security → Screen & System Audio Recording"
            );
        }
    }
    raw.to_string()
}

pub struct CaptureWorker {
    control: Arc<(Mutex<WorkerControl>, Condvar)>,
    snapshot: Arc<Mutex<CaptureSnapshot>>,
    actual_fps_bits: Arc<AtomicU32>,
    handle: Option<JoinHandle<()>>,
}

impl CaptureWorker {
    pub fn spawn(
        repaint_ctx: egui::Context,
        preferred_id: Option<u32>,
        preferred_name: Option<String>,
        fallback_index: usize,
        interval: Duration,
    ) -> Self {
        let control = Arc::new((
            Mutex::new(WorkerControl {
                target_index: fallback_index,
                target_id: preferred_id,
                target_name: preferred_name,
                target_preview_size: [1280, 720],
                target_crop: CropRect::full(),
                interval: interval.max(Duration::from_millis(10)),
                paused: false,
                force_refresh_monitors: true,
                force_capture: true,
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let snapshot = Arc::new(Mutex::new(CaptureSnapshot::default()));
        let actual_fps_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));

        let worker_control = Arc::clone(&control);
        let worker_snapshot = Arc::clone(&snapshot);
        let worker_fps_bits = Arc::clone(&actual_fps_bits);

        let handle = thread::Builder::new()
            .name("screen-capture".to_string())
            .spawn(move || {
                capture_loop(
                    worker_control,
                    worker_snapshot,
                    worker_fps_bits,
                    repaint_ctx,
                );
            })
            .expect("failed to spawn capture thread");

        Self {
            control,
            snapshot,
            actual_fps_bits,
            handle: Some(handle),
        }
    }

    pub fn actual_fps(&self) -> f32 {
        f32::from_bits(self.actual_fps_bits.load(Ordering::Relaxed))
    }

    pub fn set_monitor(&self, index: usize, id: Option<u32>, name: Option<String>) {
        let (lock, cvar) = &*self.control;
        let mut ctrl = lock.lock();
        ctrl.target_index = index;
        ctrl.target_id = id;
        ctrl.target_name = name;
        ctrl.force_capture = true;
        cvar.notify_all();
    }

    pub fn set_interval(&self, interval: Duration) {
        let (lock, cvar) = &*self.control;
        let mut ctrl = lock.lock();
        ctrl.interval = interval.max(Duration::from_millis(10));
        cvar.notify_all();
    }

    pub fn set_capture_target(&self, preview_phys_size: [u32; 2], crop: CropRect) {
        let (lock, cvar) = &*self.control;
        let mut ctrl = lock.lock();
        let crop_changed = ctrl.target_crop != crop;
        let size_changed = preview_phys_size[0].abs_diff(ctrl.target_preview_size[0]) >= 8
            || preview_phys_size[1].abs_diff(ctrl.target_preview_size[1]) >= 8;
        if crop_changed || size_changed {
            ctrl.target_crop = crop;
            ctrl.target_preview_size = [preview_phys_size[0].max(1), preview_phys_size[1].max(1)];
            if crop_changed {
                ctrl.force_capture = true;
            }
            cvar.notify_all();
        }
    }

    pub fn set_paused(&self, paused: bool) {
        let (lock, cvar) = &*self.control;
        let mut ctrl = lock.lock();
        if ctrl.paused != paused {
            ctrl.paused = paused;
            if !paused {
                ctrl.force_capture = true;
            }
            cvar.notify_all();
        }
    }

    pub fn refresh_monitors(&self) {
        let (lock, cvar) = &*self.control;
        let mut ctrl = lock.lock();
        ctrl.force_refresh_monitors = true;
        ctrl.force_capture = true;
        cvar.notify_all();
    }

    /// Takes pending changes from the worker thread without cloning unchanged metadata.
    pub fn take_update(&self) -> Option<CaptureUpdate> {
        let mut snap = self.snapshot.lock();
        if !snap.dirty {
            return None;
        }
        snap.dirty = false;

        let monitors = if snap.monitors_dirty {
            snap.monitors_dirty = false;
            Some(snap.monitors.clone())
        } else {
            None
        };
        let last_error = if snap.error_dirty {
            snap.error_dirty = false;
            Some(snap.last_error.clone())
        } else {
            None
        };

        Some(CaptureUpdate {
            monitors,
            active_index: snap.active_index,
            latest_frame: snap.latest_frame.take(),
            last_error,
            status_notice: snap.status_notice.take(),
        })
    }
}

impl Drop for CaptureWorker {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.control;
        {
            let mut ctrl = lock.lock();
            ctrl.shutdown = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn capture_loop(
    control: Arc<(Mutex<WorkerControl>, Condvar)>,
    snapshot: Arc<Mutex<CaptureSnapshot>>,
    actual_fps_bits: Arc<AtomicU32>,
    repaint_ctx: egui::Context,
) {
    let mut monitors: Vec<Monitor> = Vec::new();
    let mut monitor_infos: Vec<MonitorInfo> = Vec::new();
    let mut last_hash: Option<(u64, u32, u32, u32, [u32; 4])> = None;
    let mut last_capture_time: Option<Instant> = None;
    let mut fps_ema: f32 = 0.0;
    #[cfg(target_os = "windows")]
    let mut gdi_capturer = crate::platform::WinGdiCapturer::new().ok();

    loop {
        let (
            target_index,
            target_id,
            target_name,
            target_preview_size,
            target_crop,
            interval,
            need_refresh,
            force_capture,
            was_paused,
        ) = {
            let (lock, cvar) = &*control;
            let mut ctrl = lock.lock();
            let mut was_paused = false;

            while ctrl.paused && !ctrl.shutdown {
                was_paused = true;
                cvar.wait(&mut ctrl);
            }
            if ctrl.shutdown {
                break;
            }

            let need_refresh = ctrl.force_refresh_monitors || monitors.is_empty();
            let force_capture = ctrl.force_capture;
            ctrl.force_refresh_monitors = false;
            ctrl.force_capture = false;

            (
                ctrl.target_index,
                ctrl.target_id,
                ctrl.target_name.clone(),
                ctrl.target_preview_size,
                ctrl.target_crop,
                ctrl.interval,
                need_refresh,
                force_capture,
                was_paused,
            )
        };
        if was_paused {
            last_capture_time = None;
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (target_preview_size, target_crop);

        let tick_start = Instant::now();

        if need_refresh {
            match read_monitors() {
                Ok((raw, infos)) => {
                    monitors = raw;
                    monitor_infos = infos;
                    let has_monitors = !monitor_infos.is_empty();
                    {
                        let mut snap = snapshot.lock();
                        snap.set_monitors(monitor_infos.clone());
                        if has_monitors {
                            snap.set_error(None);
                        }
                    }
                    repaint_ctx.request_repaint();
                }
                Err(err) => {
                    snapshot.lock().set_error(Some(err));
                    repaint_ctx.request_repaint();
                    last_capture_time = None;
                    wait_for_next(&control, Duration::from_millis(500));
                    continue;
                }
            }
        }

        if monitor_infos.is_empty() {
            snapshot
                .lock()
                .set_error(Some("No monitors detected.".to_string()));
            repaint_ctx.request_repaint();
            last_capture_time = None;
            wait_for_next(&control, Duration::from_millis(750));
            continue;
        }

        let mut active_idx = resolve_monitor_index(
            &monitor_infos,
            target_id,
            target_name.as_deref(),
            target_index,
        );
        let mut active_info = monitor_infos[active_idx].clone();

        #[cfg(target_os = "windows")]
        let handled_fast_path = if active_info.width > 0
            && active_info.height > 0
            && let Some(capturer) = gdi_capturer.as_mut()
        {
            let (rel_x, rel_y, crop_w, crop_h) =
                target_crop.to_pixel_rect(active_info.width, active_info.height);
            let (dst_w, dst_h) = fit_capture_size(
                crop_w,
                crop_h,
                target_preview_size[0],
                target_preview_size[1],
            );
            match capturer.capture_region(
                active_info.x + rel_x,
                active_info.y + rel_y,
                crop_w,
                crop_h,
                dst_w,
                dst_h,
            ) {
                Ok(bgra) => {
                    let now = Instant::now();
                    if let Some(prev) = last_capture_time {
                        fps_ema = update_fps_ema(fps_ema, now.duration_since(prev).as_secs_f32());
                    }
                    last_capture_time = Some(now);
                    actual_fps_bits.store(fps_ema.to_bits(), Ordering::Relaxed);

                    let hash = frame_hash(bgra, dst_w, dst_h);
                    let key = (hash, dst_w, dst_h, active_info.id, crop_key(target_crop));
                    let unchanged = !force_capture && last_hash == Some(key);
                    if unchanged {
                        let mut snap = snapshot.lock();
                        snap.set_active_index(active_idx);
                        snap.set_error(None);
                    } else {
                        last_hash = Some(key);
                        let color_image =
                            bgra_to_color_image([dst_w as usize, dst_h as usize], bgra);
                        {
                            let mut snap = snapshot.lock();
                            snap.set_active_index(active_idx);
                            snap.set_error(None);
                            snap.set_frame(CapturedFrame {
                                source_size: [active_info.width, active_info.height],
                                captured_crop: target_crop,
                                image: color_image,
                            });
                        }
                        // Non-zero delay triggers a single immediate repaint instead of egui's
                        // 2-frame double-repaint on `Duration::ZERO`, halving GPU/WARP work.
                        repaint_ctx.request_repaint_after(Duration::from_nanos(1));
                    }
                    true
                }
                Err(_) => false,
            }
        } else {
            false
        };
        #[cfg(not(target_os = "windows"))]
        let handled_fast_path = false;

        if !handled_fast_path {
            let capture_result = monitors[active_idx].capture_image();
            let image = match capture_result {
                Ok(img) => Ok(img),
                Err(first_err) => {
                    // Monitor may have been unplugged or re-indexed; re-enumerate once.
                    match read_monitors() {
                        Ok((new_raw, new_infos)) if !new_infos.is_empty() => {
                            let prev_id = active_info.id;
                            monitors = new_raw;
                            monitor_infos = new_infos;
                            active_idx = resolve_monitor_index(
                                &monitor_infos,
                                Some(prev_id),
                                target_name.as_deref(),
                                0,
                            );
                            active_info = monitor_infos[active_idx].clone();

                            let switched = active_info.id != prev_id;
                            {
                                let mut snap = snapshot.lock();
                                snap.set_monitors(monitor_infos.clone());
                                snap.set_active_index(active_idx);
                                if switched {
                                    snap.set_notice(format!(
                                        "Monitor disconnected — switched to Screen {}",
                                        active_idx + 1
                                    ));
                                }
                            }

                            if switched {
                                let (lock, _) = &*control;
                                let mut ctrl = lock.lock();
                                ctrl.target_index = active_idx;
                                ctrl.target_id = Some(active_info.id);
                                ctrl.target_name = Some(active_info.name.clone());
                            }

                            monitors[active_idx]
                                .capture_image()
                                .map_err(|e| format_capture_error(&e.to_string()))
                        }
                        Ok(_) => Err("No monitors detected.".to_string()),
                        Err(_) => Err(format_capture_error(&first_err.to_string())),
                    }
                }
            };

            match image {
                Ok(rgba_img) => {
                    let now = Instant::now();
                    if let Some(prev) = last_capture_time {
                        fps_ema = update_fps_ema(fps_ema, now.duration_since(prev).as_secs_f32());
                    }
                    last_capture_time = Some(now);
                    actual_fps_bits.store(fps_ema.to_bits(), Ordering::Relaxed);

                    let width = rgba_img.width();
                    let height = rgba_img.height();
                    let rgba = rgba_img.into_raw();
                    let hash = frame_hash(&rgba, width, height);
                    let key = (
                        hash,
                        width,
                        height,
                        active_info.id,
                        crop_key(CropRect::full()),
                    );

                    let unchanged = !force_capture && last_hash == Some(key);
                    if unchanged {
                        let mut snap = snapshot.lock();
                        snap.set_active_index(active_idx);
                        snap.set_error(None);
                    } else {
                        last_hash = Some(key);

                        let color_image =
                            rgba_to_color_image([width as usize, height as usize], &rgba);
                        {
                            let mut snap = snapshot.lock();
                            snap.set_active_index(active_idx);
                            snap.set_error(None);
                            snap.set_frame(CapturedFrame {
                                source_size: [width, height],
                                captured_crop: CropRect::full(),
                                image: color_image,
                            });
                        }
                        // Non-zero delay triggers a single immediate repaint instead of egui's
                        // 2-frame double-repaint on `Duration::ZERO`, halving GPU/WARP work.
                        repaint_ctx.request_repaint_after(Duration::from_nanos(1));
                    }
                }
                Err(err) => {
                    {
                        let mut snap = snapshot.lock();
                        snap.set_active_index(active_idx);
                        snap.set_error(Some(err));
                    }
                    repaint_ctx.request_repaint();
                    last_capture_time = None;
                    wait_for_next(&control, Duration::from_millis(500));
                    continue;
                }
            }
        }

        let elapsed = tick_start.elapsed();
        let remaining = interval.saturating_sub(elapsed);
        if !remaining.is_zero() {
            wait_for_next(&control, remaining);
        }
    }
}

fn wait_for_next(control: &Arc<(Mutex<WorkerControl>, Condvar)>, duration: Duration) {
    let (lock, cvar) = &**control;
    let mut ctrl = lock.lock();
    if ctrl.shutdown || ctrl.force_capture || ctrl.force_refresh_monitors {
        return;
    }
    let _ = cvar.wait_for(&mut ctrl, duration);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_monitors() -> Vec<MonitorInfo> {
        vec![
            MonitorInfo {
                id: 10,
                name: "Primary".to_string(),
                width: 1920,
                height: 1080,
                x: 0,
                y: 0,
                scale_factor_milli: 1000,
                is_primary: true,
            },
            MonitorInfo {
                id: 20,
                name: "Secondary".to_string(),
                width: 2560,
                height: 1440,
                x: 1920,
                y: 0,
                scale_factor_milli: 1000,
                is_primary: false,
            },
        ]
    }

    #[test]
    fn hash_is_deterministic_and_sensitive() {
        let a = vec![42u8; 64 * 4];
        let mut b = a.clone();
        assert_eq!(frame_hash(&a, 8, 8), frame_hash(&b, 8, 8));

        // Flip a single byte at an odd offset to verify full-frame coverage.
        b[9] = 99;
        assert_ne!(frame_hash(&a, 8, 8), frame_hash(&b, 8, 8));

        // Different dimensions yield a different hash.
        assert_ne!(frame_hash(&a, 8, 8), frame_hash(&a, 16, 4));
    }

    #[test]
    fn resolve_monitor_prefers_id_then_name_then_index() {
        let monitors = sample_monitors();
        assert_eq!(
            resolve_monitor_index(&monitors, Some(20), Some("Primary"), 0),
            1
        );
        assert_eq!(
            resolve_monitor_index(&monitors, Some(99), Some("Secondary"), 0),
            1
        );
        assert_eq!(resolve_monitor_index(&monitors, Some(99), None, 1), 1);
        assert_eq!(resolve_monitor_index(&monitors, Some(99), None, 9), 0);
        assert_eq!(resolve_monitor_index(&[], Some(10), None, 0), 0);
    }

    #[test]
    fn rgba_to_color_image_preserves_dimensions_and_pixels() {
        let rgba = [10, 20, 30, 255, 200, 150, 100, 255];
        let image = rgba_to_color_image([2, 1], &rgba);
        assert_eq!(image.resolution(), [2, 1]);
        assert_eq!(image.pixels().len(), 2);
        assert_eq!(image.pixels()[0].to_array(), [10, 20, 30, 255]);
        assert_eq!(image.pixels()[1].to_array(), [200, 150, 100, 255]);
    }

    #[test]
    #[should_panic]
    fn rgba_to_color_image_panics_on_length_mismatch() {
        let _ = rgba_to_color_image([2, 2], &[0u8; 12]);
    }

    #[test]
    fn fps_ema_initializes_smooths_and_ignores_tiny_dt() {
        let first = update_fps_ema(0.0, 0.1);
        assert!((first - 10.0).abs() < 1e-4);

        let smoothed = update_fps_ema(first, 0.05);
        assert!((smoothed - 12.0).abs() < 1e-4);

        let ignored = update_fps_ema(smoothed, 0.0005);
        assert_eq!(ignored, smoothed);
    }

    #[test]
    fn bgra_to_color_image_swaps_channels_and_sets_opaque_alpha() {
        let bgra = [30, 20, 10, 0, 100, 150, 200, 128];
        let image = bgra_to_color_image([2, 1], &bgra);
        assert_eq!(image.resolution(), [2, 1]);
        assert_eq!(image.pixels()[0].to_array(), [10, 20, 30, 255]);
        assert_eq!(image.pixels()[1].to_array(), [200, 150, 100, 255]);
    }

    #[test]
    fn fit_capture_size_downscales_preserving_aspect_and_never_upscales() {
        // 3486x2184 into 1162x728 -> exact 3x downscale.
        assert_eq!(fit_capture_size(3486, 2184, 1162, 728), (1162, 728));
        // Wider target box is constrained by height.
        assert_eq!(fit_capture_size(1920, 1080, 1200, 360), (640, 360));
        // Larger target box never upscales source.
        assert_eq!(fit_capture_size(800, 600, 1600, 1200), (800, 600));
    }
}
