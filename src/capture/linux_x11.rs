use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event;
use x11rb::protocol::damage::{self, ConnectionExt as DamageExt, ReportLevel};
use x11rb::protocol::randr::{ConnectionExt as RandrExt, NotifyMask, Output};
use x11rb::protocol::shm::{self, ConnectionExt as ShmExt, Seg};
use x11rb::protocol::xproto::{ConnectionExt as XprotoExt, ImageFormat, Window};
use x11rb::rust_connection::RustConnection;
use xxhash_rust::xxh3::Xxh3;

use crate::capture::{CaptureEvent, CaptureTarget, CapturedFrame, FramePool, pack_bgra_region};
use crate::state::{MonitorInfo, fit_capture_size, resolve_monitor_index, update_fps_ema};

struct ShmBuffer {
    shmid: libc::c_int,
    addr: *mut u8,
    size: usize,
    seg: Seg,
}

impl ShmBuffer {
    fn new(conn: &RustConnection, seg: Seg, size: usize) -> Result<Self, String> {
        let size = size.max(4096);
        // SAFETY: Allocating an anonymous System V shared-memory segment for X11 MIT-SHM capture.
        let shmid = unsafe { libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600) };
        if shmid < 0 {
            return Err("shmget failed".to_string());
        }
        // SAFETY: Attaching the newly created shared-memory segment.
        let addr = unsafe { libc::shmat(shmid, std::ptr::null(), 0) };
        if addr == (-1isize) as *mut libc::c_void {
            unsafe { libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut()) };
            return Err("shmat failed".to_string());
        }
        if let Err(err) = conn
            .shm_attach(seg, shmid as u32, false)
            .map_err(|e| e.to_string())
            .and_then(|c| c.check().map_err(|e| e.to_string()))
        {
            unsafe {
                libc::shmdt(addr);
                libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
            }
            return Err(format!("shm_attach failed: {err}"));
        }
        unsafe { libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut()) };
        Ok(Self {
            shmid,
            addr: addr.cast::<u8>(),
            size,
            seg,
        })
    }

    fn as_slice(&self, len: usize) -> &[u8] {
        // SAFETY: `self.addr` points to a valid attached shm segment of `self.size` bytes.
        unsafe { std::slice::from_raw_parts(self.addr, len.min(self.size)) }
    }

    fn detach(self, conn: &RustConnection) {
        let _ = conn.shm_detach(self.seg);
        let _ = conn.flush();
    }
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        let _ = self.shmid;
        if !self.addr.is_null() {
            unsafe { libc::shmdt(self.addr.cast::<libc::c_void>()) };
            self.addr = std::ptr::null_mut();
        }
    }
}

pub struct X11CaptureWorker {
    control: Arc<(Mutex<CaptureTarget>, Condvar)>,
    shutdown: Arc<AtomicBool>,
    fps_bits: Arc<AtomicU32>,
    handle: Option<JoinHandle<()>>,
}

impl X11CaptureWorker {
    pub fn spawn(
        initial: CaptureTarget,
        pool: FramePool,
        on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
    ) -> Self {
        let control = Arc::new((Mutex::new(initial), Condvar::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let fps_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));
        let c_ctrl = Arc::clone(&control);
        let c_shut = Arc::clone(&shutdown);
        let c_fps = Arc::clone(&fps_bits);
        let handle = thread::Builder::new()
            .name("x11-capture".to_string())
            .spawn(move || x11_loop(c_ctrl, c_shut, c_fps, pool, on_event))
            .expect("failed to spawn X11 capture thread");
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

impl Drop for X11CaptureWorker {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.control.1.notify_all();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn read_x11_monitors(conn: &RustConnection, root: Window) -> Result<Vec<MonitorInfo>, String> {
    let res = conn
        .randr_get_screen_resources_current(root)
        .map_err(|e| format!("RandR resources failed: {e}"))?
        .reply()
        .map_err(|e| format!("RandR reply failed: {e}"))?;
    let primary: Output = conn
        .randr_get_output_primary(root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.output)
        .unwrap_or(0);
    let mut monitors = Vec::new();
    for &output in &res.outputs {
        let Some(info) = conn
            .randr_get_output_info(output, res.config_timestamp)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            continue;
        };
        if info.crtc == 0 {
            continue;
        }
        let Some(crtc) = conn
            .randr_get_crtc_info(info.crtc, res.config_timestamp)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            continue;
        };
        if crtc.width == 0 || crtc.height == 0 {
            continue;
        }
        let name = String::from_utf8_lossy(&info.name).to_string();
        monitors.push(MonitorInfo {
            id: output,
            name: if name.is_empty() {
                format!("Display {}", monitors.len() + 1)
            } else {
                name
            },
            width: crtc.width as u32,
            height: crtc.height as u32,
            x: crtc.x as i32,
            y: crtc.y as i32,
            scale_factor_milli: 1000,
            is_primary: output == primary,
        });
    }
    if !monitors.is_empty() && !monitors.iter().any(|m| m.is_primary) {
        monitors[0].is_primary = true;
    }
    Ok(monitors)
}

fn frame_hash(bytes: &[u8], w: u32, h: u32) -> u64 {
    let mut hsh = Xxh3::new();
    hsh.update(&w.to_le_bytes());
    hsh.update(&h.to_le_bytes());
    hsh.update(bytes);
    hsh.digest()
}

fn x11_loop(
    control: Arc<(Mutex<CaptureTarget>, Condvar)>,
    shutdown: Arc<AtomicBool>,
    fps_bits: Arc<AtomicU32>,
    pool: FramePool,
    on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
) {
    let (conn, screen_num) = match x11rb::connect(None) {
        Ok(c) => c,
        Err(err) => {
            on_event(CaptureEvent::Error(Some(format!(
                "X11 connect failed: {err}"
            ))));
            return;
        }
    };
    let root = conn.setup().roots[screen_num].root;
    let _ = conn.randr_select_input(
        root,
        NotifyMask::SCREEN_CHANGE | NotifyMask::CRTC_CHANGE | NotifyMask::OUTPUT_CHANGE,
    );
    let _ = conn.flush();
    let has_shm = conn
        .extension_information(shm::X11_EXTENSION_NAME)
        .ok()
        .flatten()
        .is_some();
    let dmg = conn
        .extension_information(damage::X11_EXTENSION_NAME)
        .ok()
        .flatten()
        .and_then(|_| {
            conn.generate_id().ok().and_then(|id| {
                conn.damage_create(id, root, ReportLevel::NON_EMPTY)
                    .ok()
                    .and_then(|c| c.check().ok().map(|_| id))
            })
        });
    let backend = if has_shm && dmg.is_some() {
        "X11-SHM+Damage"
    } else if has_shm {
        "X11-SHM"
    } else {
        "X11"
    };

    let mut monitors: Vec<MonitorInfo> = Vec::new();
    let mut shm_buf: Option<ShmBuffer> = None;
    let mut last_hash: Option<(u64, u32, u32, u32)> = None;
    let mut last_frame_at: Option<Instant> = None;
    let mut fps_ema = 0.0_f32;
    let mut damaged = true;
    let mut randr_changed = false;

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
        while let Ok(Some(ev)) = conn.poll_for_event() {
            match ev {
                Event::DamageNotify(_) => damaged = true,
                Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => {
                    randr_changed = true;
                    damaged = true;
                    last_hash = None;
                }
                _ => {}
            }
        }
        if target.refresh_monitors || randr_changed || monitors.is_empty() {
            randr_changed = false;
            match read_x11_monitors(&conn, root) {
                Ok(m) if !m.is_empty() => {
                    monitors = m;
                    on_event(CaptureEvent::Monitors(monitors.clone()));
                    on_event(CaptureEvent::Error(None));
                    damaged = true;
                    last_hash = None;
                }
                Ok(_) => {
                    on_event(CaptureEvent::Error(Some(
                        "No X11 monitors detected.".to_string(),
                    )));
                    wait_cond(&control, &shutdown, Duration::from_millis(750));
                    continue;
                }
                Err(err) => {
                    on_event(CaptureEvent::Error(Some(err)));
                    wait_cond(&control, &shutdown, Duration::from_millis(750));
                    continue;
                }
            }
        }
        if let Some(dmg_id) = dmg {
            let _ = conn.damage_subtract(dmg_id, x11rb::NONE, x11rb::NONE);
        }
        if dmg.is_some() && !damaged {
            wait_cond(
                &control,
                &shutdown,
                target.interval.min(Duration::from_millis(33)),
            );
            continue;
        }
        damaged = false;

        let tick_start = Instant::now();
        let active_idx = resolve_monitor_index(
            &monitors,
            target.monitor_id,
            target.monitor_name.as_deref(),
            target.monitor_index,
        );
        let mon = &monitors[active_idx];
        let (rx, ry, cw, ch) = target.crop.to_pixel_rect(mon.width, mon.height);
        let sx = (mon.x + rx).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        let sy = (mon.y + ry).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        let needed = (cw as usize) * (ch as usize) * 4;

        let raw_opt = if has_shm {
            if shm_buf.as_ref().is_none_or(|b| b.size < needed) {
                if let Some(old) = shm_buf.take() {
                    old.detach(&conn);
                }
                if let Ok(seg) = conn.generate_id() {
                    shm_buf = ShmBuffer::new(&conn, seg, needed).ok();
                }
            }
            if let Some(buf) = &shm_buf {
                conn.shm_get_image(
                    root,
                    sx,
                    sy,
                    cw as u16,
                    ch as u16,
                    !0,
                    ImageFormat::Z_PIXMAP.into(),
                    buf.seg,
                    0,
                )
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|_| buf.as_slice(needed).to_vec())
            } else {
                conn.get_image(
                    ImageFormat::Z_PIXMAP,
                    root,
                    sx,
                    sy,
                    cw as u16,
                    ch as u16,
                    !0,
                )
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.data)
            }
        } else {
            conn.get_image(
                ImageFormat::Z_PIXMAP,
                root,
                sx,
                sy,
                cw as u16,
                ch as u16,
                !0,
            )
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.data)
        };

        if let Some(bytes) = raw_opt
            && bytes.len() == needed
        {
            let now = Instant::now();
            if let Some(prev) = last_frame_at {
                fps_ema = update_fps_ema(fps_ema, now.duration_since(prev).as_secs_f32());
                fps_bits.store(fps_ema.to_bits(), Ordering::Relaxed);
            }
            last_frame_at = Some(now);
            let hash = frame_hash(&bytes, cw, ch);
            let key = (hash, cw, ch, mon.id);
            if last_hash != Some(key) {
                last_hash = Some(key);
                let (dw, dh) = fit_capture_size(
                    cw,
                    ch,
                    target.preview_phys_size[0],
                    target.preview_phys_size[1],
                );
                let mut pixels = pool.take((dw as usize).saturating_mul(dh as usize));
                pack_bgra_region(
                    &bytes,
                    cw as usize * 4,
                    0,
                    0,
                    cw as usize,
                    ch as usize,
                    dw,
                    dh,
                    false,
                    &mut pixels,
                );
                on_event(CaptureEvent::Frame(CapturedFrame {
                    width: dw,
                    height: dh,
                    source_size: [mon.width, mon.height],
                    captured_crop: target.crop,
                    pixels,
                    backend,
                }));
            }
        }

        let remaining = target.interval.saturating_sub(tick_start.elapsed());
        if !remaining.is_zero() {
            wait_cond(&control, &shutdown, remaining);
        }
    }

    if let Some(buf) = shm_buf {
        buf.detach(&conn);
    }
    if let Some(dmg_id) = dmg {
        let _ = conn.damage_destroy(dmg_id);
        let _ = conn.flush();
    }
}

fn wait_cond(control: &Arc<(Mutex<CaptureTarget>, Condvar)>, shutdown: &AtomicBool, dur: Duration) {
    let (lock, cvar) = &**control;
    let mut t = lock.lock();
    if shutdown.load(Ordering::Relaxed) || t.refresh_monitors {
        return;
    }
    let _ = cvar.wait_for(&mut t, dur);
}
