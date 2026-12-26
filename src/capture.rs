use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use eframe::egui;
use xcap::Monitor;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    pub id: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub is_primary: bool,
}

impl MonitorInfo {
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
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Default)]
pub struct CaptureSnapshot {
    pub monitors: Vec<MonitorInfo>,
    pub active_index: usize,
    pub latest_frame: Option<CapturedFrame>,
    pub last_error: Option<String>,
    pub status_notice: Option<String>,
    pub actual_fps: f32,
    pub frame_unchanged: bool,
}

struct WorkerControl {
    target_index: usize,
    target_id: Option<u32>,
    target_name: Option<String>,
    interval_ms: u64,
    paused: bool,
    force_refresh_monitors: bool,
    force_capture: bool,
    shutdown: bool,
}

/// Fast deterministic 64-bit hash over an RGBA buffer to skip unchanged GPU uploads.
///
/// Samples 8-byte words on a 16-byte stride (alternating half-stride per block) plus
/// the trailing bytes so even tiny UI/cursor/text updates are detected in sub-millisecond time.
pub fn fast_frame_hash(bytes: &[u8], width: u32, height: u32) -> u64 {
    const MUL: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut hash = 0xCBF2_9CE4_8422_2325_u64;
    hash = (hash ^ (width as u64)).wrapping_mul(MUL);
    hash = (hash ^ (height as u64)).wrapping_mul(MUL);
    hash = (hash ^ (bytes.len() as u64)).wrapping_mul(MUL);

    let len = bytes.len();
    let mut offset = 0usize;
    while offset + 8 <= len {
        let word = u64::from_ne_bytes(bytes[offset..offset + 8].try_into().unwrap());
        hash = (hash ^ word).wrapping_mul(MUL);
        offset += 16;
    }

    if len >= 8 {
        let tail = u64::from_ne_bytes(bytes[len - 8..len].try_into().unwrap());
        hash = (hash ^ tail).wrapping_mul(MUL);
    } else {
        for &b in bytes {
            hash = (hash ^ (b as u64)).wrapping_mul(MUL);
        }
    }

    hash ^ (hash >> 32)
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
    if let Some(id) = preferred_id {
        if let Some(idx) = monitors.iter().position(|m| m.id == id) {
            return idx;
        }
    }
    if let Some(name) = preferred_name {
        if let Some(idx) = monitors.iter().position(|m| m.name == name) {
            return idx;
        }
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
        let is_primary = m.is_primary().unwrap_or(idx == 0);
        infos.push(MonitorInfo {
            id,
            name,
            width,
            height,
            x,
            y,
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
    handle: Option<JoinHandle<()>>,
}

impl CaptureWorker {
    pub fn spawn(
        repaint_ctx: egui::Context,
        preferred_id: Option<u32>,
        preferred_name: Option<String>,
        fallback_index: usize,
        interval_ms: u64,
    ) -> Self {
        let control = Arc::new((
            Mutex::new(WorkerControl {
                target_index: fallback_index,
                target_id: preferred_id,
                target_name: preferred_name,
                interval_ms: interval_ms.max(10),
                paused: false,
                force_refresh_monitors: true,
                force_capture: true,
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let snapshot = Arc::new(Mutex::new(CaptureSnapshot::default()));

        let worker_control = Arc::clone(&control);
        let worker_snapshot = Arc::clone(&snapshot);

        let handle = thread::Builder::new()
            .name("screen-capture".to_string())
            .spawn(move || {
                capture_loop(worker_control, worker_snapshot, repaint_ctx);
            })
            .expect("failed to spawn capture thread");

        Self {
            control,
            snapshot,
            handle: Some(handle),
        }
    }

    pub fn set_monitor(&self, index: usize, id: Option<u32>, name: Option<String>) {
        let (lock, cvar) = &*self.control;
        if let Ok(mut ctrl) = lock.lock() {
            ctrl.target_index = index;
            ctrl.target_id = id;
            ctrl.target_name = name;
            ctrl.force_capture = true;
            cvar.notify_all();
        }
    }

    pub fn set_interval_ms(&self, interval_ms: u64) {
        let (lock, cvar) = &*self.control;
        if let Ok(mut ctrl) = lock.lock() {
            ctrl.interval_ms = interval_ms.max(10);
            cvar.notify_all();
        }
    }

    pub fn set_paused(&self, paused: bool) {
        let (lock, cvar) = &*self.control;
        if let Ok(mut ctrl) = lock.lock() {
            if ctrl.paused != paused {
                ctrl.paused = paused;
                if !paused {
                    ctrl.force_capture = true;
                }
                cvar.notify_all();
            }
        }
    }

    pub fn refresh_monitors(&self) {
        let (lock, cvar) = &*self.control;
        if let Ok(mut ctrl) = lock.lock() {
            ctrl.force_refresh_monitors = true;
            ctrl.force_capture = true;
            cvar.notify_all();
        }
    }

    pub fn take_snapshot(&self) -> CaptureSnapshot {
        let Ok(mut snap) = self.snapshot.lock() else {
            return CaptureSnapshot::default();
        };
        CaptureSnapshot {
            monitors: snap.monitors.clone(),
            active_index: snap.active_index,
            latest_frame: snap.latest_frame.take(),
            last_error: snap.last_error.clone(),
            status_notice: snap.status_notice.take(),
            actual_fps: snap.actual_fps,
            frame_unchanged: snap.frame_unchanged,
        }
    }
}

impl Drop for CaptureWorker {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.control;
        if let Ok(mut ctrl) = lock.lock() {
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
    repaint_ctx: egui::Context,
) {
    let mut monitors: Vec<Monitor> = Vec::new();
    let mut monitor_infos: Vec<MonitorInfo> = Vec::new();
    let mut last_hash: Option<(u64, u32, u32, u32)> = None;
    let mut last_frame_time: Option<Instant> = None;
    let mut fps_ema: f32 = 0.0;

    loop {
        let (target_index, target_id, target_name, interval_ms, need_refresh, force_capture) = {
            let (lock, cvar) = &*control;
            let mut ctrl = match lock.lock() {
                Ok(guard) => guard,
                Err(_) => break,
            };

            while ctrl.paused && !ctrl.shutdown {
                ctrl = match cvar.wait(ctrl) {
                    Ok(guard) => guard,
                    Err(_) => return,
                };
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
                ctrl.interval_ms,
                need_refresh,
                force_capture,
            )
        };

        let tick_start = Instant::now();

        if need_refresh {
            match read_monitors() {
                Ok((raw, infos)) => {
                    monitors = raw;
                    monitor_infos = infos;
                    if let Ok(mut snap) = snapshot.lock() {
                        snap.monitors = monitor_infos.clone();
                        if !monitor_infos.is_empty() {
                            snap.last_error = None;
                        }
                    }
                    repaint_ctx.request_repaint();
                }
                Err(err) => {
                    if let Ok(mut snap) = snapshot.lock() {
                        snap.last_error = Some(err);
                    }
                    repaint_ctx.request_repaint();
                    wait_for_next(&control, Duration::from_millis(500));
                    continue;
                }
            }
        }

        if monitor_infos.is_empty() {
            if let Ok(mut snap) = snapshot.lock() {
                snap.last_error = Some("No monitors detected.".to_string());
            }
            repaint_ctx.request_repaint();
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
                        if let Ok(mut snap) = snapshot.lock() {
                            snap.monitors = monitor_infos.clone();
                            snap.active_index = active_idx;
                            if switched {
                                snap.status_notice = Some(format!(
                                    "Monitor disconnected — switched to Screen {}",
                                    active_idx + 1
                                ));
                            }
                        }

                        if switched {
                            let (lock, _) = &*control;
                            if let Ok(mut ctrl) = lock.lock() {
                                ctrl.target_index = active_idx;
                                ctrl.target_id = Some(active_info.id);
                                ctrl.target_name = Some(active_info.name.clone());
                            }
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
                let width = rgba_img.width();
                let height = rgba_img.height();
                let rgba = rgba_img.into_raw();
                let hash = fast_frame_hash(&rgba, width, height);
                let key = (hash, width, height, active_info.id);

                let unchanged = !force_capture && last_hash == Some(key);
                if unchanged {
                    if let Ok(mut snap) = snapshot.lock() {
                        snap.active_index = active_idx;
                        snap.last_error = None;
                        snap.frame_unchanged = true;
                    }
                } else {
                    last_hash = Some(key);

                    let now = Instant::now();
                    if let Some(prev) = last_frame_time {
                        let dt = now.duration_since(prev).as_secs_f32();
                        if dt > 0.0005 {
                            let inst_fps = 1.0 / dt;
                            fps_ema = if fps_ema == 0.0 {
                                inst_fps
                            } else {
                                fps_ema * 0.8 + inst_fps * 0.2
                            };
                        }
                    }
                    last_frame_time = Some(now);

                    if let Ok(mut snap) = snapshot.lock() {
                        snap.active_index = active_idx;
                        snap.last_error = None;
                        snap.frame_unchanged = false;
                        snap.actual_fps = fps_ema;
                        snap.latest_frame = Some(CapturedFrame {
                            width,
                            height,
                            rgba,
                        });
                    }
                    repaint_ctx.request_repaint();
                }
            }
            Err(err) => {
                if let Ok(mut snap) = snapshot.lock() {
                    snap.active_index = active_idx;
                    snap.last_error = Some(err);
                }
                repaint_ctx.request_repaint();
                wait_for_next(&control, Duration::from_millis(500));
                continue;
            }
        }

        let elapsed = tick_start.elapsed();
        let target = Duration::from_millis(interval_ms);
        let remaining = target.saturating_sub(elapsed);
        if !remaining.is_zero() {
            wait_for_next(&control, remaining);
        }
    }
}

fn wait_for_next(control: &Arc<(Mutex<WorkerControl>, Condvar)>, duration: Duration) {
    let (lock, cvar) = &**control;
    if let Ok(ctrl) = lock.lock() {
        if ctrl.shutdown || ctrl.force_capture || ctrl.force_refresh_monitors {
            return;
        }
        let _ = cvar.wait_timeout(ctrl, duration);
    }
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
                is_primary: true,
            },
            MonitorInfo {
                id: 20,
                name: "Secondary".to_string(),
                width: 2560,
                height: 1440,
                x: 1920,
                y: 0,
                is_primary: false,
            },
        ]
    }

    #[test]
    fn hash_is_deterministic_and_sensitive() {
        let a = vec![42u8; 64 * 4];
        let mut b = a.clone();
        assert_eq!(fast_frame_hash(&a, 8, 8), fast_frame_hash(&b, 8, 8));

        // Flip a byte inside a sampled word
        b[16] = 99;
        assert_ne!(fast_frame_hash(&a, 8, 8), fast_frame_hash(&b, 8, 8));

        // Different dimensions yield a different hash
        assert_ne!(fast_frame_hash(&a, 8, 8), fast_frame_hash(&a, 16, 4));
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
}
