use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, define_class, msg_send, sel};
use objc2_core_foundation::{CFDictionary, CFNumber, CFNumberType, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGDirectDisplayID, CGDisplayChangeSummaryFlags, CGDisplayCopyDisplayMode, CGDisplayMode,
    CGDisplayRegisterReconfigurationCallback, CGDisplayRemoveReconfigurationCallback,
    CGMainDisplayID,
};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol, NSString};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCFrameStatus, SCShareableContent, SCStream, SCStreamConfiguration,
    SCStreamDelegate, SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType, SCWindow,
};
use parking_lot::{Condvar, Mutex};

use crate::capture::{CaptureEvent, CaptureTarget, CapturedFrame, FramePool, pack_bgra_region};
use crate::crop::CropRect;
use crate::state::{MonitorInfo, fit_capture_size, resolve_monitor_index, update_fps_ema};

struct OutputIvars {
    on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
    pool: FramePool,
    fps_bits: Arc<AtomicU32>,
    last_time: Mutex<Option<Instant>>,
    fps_ema: Mutex<f32>,
    paused: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    source_size: Mutex<[u32; 2]>,
    captured_crop: Mutex<CropRect>,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[name = "ScreenMonitorWinitSCOutput"]
    #[ivars = OutputIvars]
    struct StreamOutput;

    unsafe impl NSObjectProtocol for StreamOutput {}

    unsafe impl SCStreamOutput for StreamOutput {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        unsafe fn stream_did_output_sample_buffer_of_type(
            &self,
            _stream: &SCStream,
            sample_buffer: &CMSampleBuffer,
            output_type: SCStreamOutputType,
        ) {
            if output_type != SCStreamOutputType::Screen {
                return;
            }
            let ivars = self.ivars();
            if ivars.paused.load(Ordering::Relaxed) || !ivars.active.load(Ordering::Relaxed) {
                return;
            }
            if !unsafe { is_sample_frame_complete(sample_buffer) } {
                return;
            }
            let Some(img_buf) = (unsafe { sample_buffer.image_buffer() }) else {
                return;
            };
            let lock_flags = CVPixelBufferLockFlags::ReadOnly;
            // SAFETY: Locking the pixel buffer read-only for the scope of copying into `Vec<u32>`.
            if unsafe { CVPixelBufferLockBaseAddress(&img_buf, lock_flags) } != 0 {
                return;
            }
            let base = CVPixelBufferGetBaseAddress(&img_buf);
            let w = CVPixelBufferGetWidth(&img_buf);
            let h = CVPixelBufferGetHeight(&img_buf);
            let bpr = CVPixelBufferGetBytesPerRow(&img_buf);
            let mut pixels = ivars.pool.take(w.saturating_mul(h));
            if !base.is_null() && w > 0 && h > 0 && bpr >= w * 4 {
                // SAFETY: Valid locked read-only BGRA buffer of `h * bpr` bytes.
                let slice = unsafe { std::slice::from_raw_parts(base.cast::<u8>(), h * bpr) };
                pack_bgra_region(
                    slice,
                    bpr,
                    0,
                    0,
                    w,
                    h,
                    w as u32,
                    h as u32,
                    false,
                    &mut pixels,
                );
            }
            // SAFETY: Pairs with our successful read-only lock above.
            unsafe { CVPixelBufferUnlockBaseAddress(&img_buf, lock_flags) };
            if pixels.is_empty() {
                ivars.pool.recycle(pixels);
                return;
            }

            let now = Instant::now();
            let mut last = ivars.last_time.lock();
            if let Some(prev) = *last {
                let mut ema = ivars.fps_ema.lock();
                *ema = update_fps_ema(*ema, now.duration_since(prev).as_secs_f32());
                ivars.fps_bits.store(ema.to_bits(), Ordering::Relaxed);
            }
            *last = Some(now);
            drop(last);

            let source_size = *ivars.source_size.lock();
            let captured_crop = *ivars.captured_crop.lock();
            (ivars.on_event)(CaptureEvent::Frame(CapturedFrame {
                width: w as u32,
                height: h as u32,
                source_size,
                captured_crop,
                pixels,
                backend: "SCStream",
            }));
        }
    }

    unsafe impl SCStreamDelegate for StreamOutput {
        #[unsafe(method(stream:didStopWithError:))]
        unsafe fn stream_did_stop_with_error(&self, _stream: &SCStream, error: &NSError) {
            let msg = error.localizedDescription().to_string();
            (self.ivars().on_event)(CaptureEvent::Error(Some(format_capture_error(&msg))));
        }
    }
);

impl StreamOutput {
    fn new(
        on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
        pool: FramePool,
        fps_bits: Arc<AtomicU32>,
        paused: Arc<AtomicBool>,
        active: Arc<AtomicBool>,
        source_size: [u32; 2],
        captured_crop: CropRect,
    ) -> Retained<Self> {
        let this = Self::alloc().set_ivars(OutputIvars {
            on_event,
            pool,
            fps_bits,
            last_time: Mutex::new(None),
            fps_ema: Mutex::new(0.0),
            paused,
            active,
            source_size: Mutex::new(source_size),
            captured_crop: Mutex::new(captured_crop),
        });
        // SAFETY: Standard NSObject init on freshly allocated subclass.
        unsafe { msg_send![super(this), init] }
    }
}

unsafe fn is_sample_frame_complete(sample_buffer: &CMSampleBuffer) -> bool {
    let Some(attachments) = (unsafe { sample_buffer.sample_attachments_array(false) }) else {
        return false;
    };
    if attachments.is_empty() {
        return false;
    }
    let first_ptr = unsafe { attachments.value_at_index(0) };
    if first_ptr.is_null() {
        return false;
    }
    let dict = unsafe { &*(first_ptr as *const CFDictionary) };
    let key: &NSString = unsafe { SCStreamFrameInfoStatus };
    let key_ptr = (key as *const NSString).cast::<c_void>();
    let mut val_ptr: *const c_void = std::ptr::null();
    if !unsafe { dict.value_if_present(key_ptr, &mut val_ptr) } || val_ptr.is_null() {
        return false;
    }
    let num = unsafe { &*(val_ptr as *const CFNumber) };
    let mut status: i64 = -1;
    let ok = unsafe {
        num.value(
            CFNumberType::SInt64Type,
            (&mut status as *mut i64).cast::<c_void>(),
        )
    };
    ok && status == SCFrameStatus::Complete.0 as i64
}

fn format_capture_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("permission")
        || lower.contains("denied")
        || lower.contains("not authorized")
        || lower.contains("declined")
        || lower.contains("tcc")
        || lower.contains("could not create image")
    {
        return format!(
            "{raw} — Grant Screen Recording permission in System Settings → Privacy & Security."
        );
    }
    raw.to_string()
}

fn display_pixel_metrics(id: CGDirectDisplayID, w_pt: u32, h_pt: u32) -> (u32, u32, u32) {
    let w_pt = w_pt.max(1);
    let h_pt = h_pt.max(1);
    if let Some(mode) = CGDisplayCopyDisplayMode(id) {
        let mw = CGDisplayMode::width(Some(&mode)) as u32;
        let mh = CGDisplayMode::height(Some(&mode)) as u32;
        let mpw = CGDisplayMode::pixel_width(Some(&mode)) as u32;
        let mph = CGDisplayMode::pixel_height(Some(&mode)) as u32;
        if mw > 0 && mh > 0 && mpw > 0 && mph > 0 {
            let scale_x = mpw as f32 / mw as f32;
            let scale_y = mph as f32 / mh as f32;
            let scale = ((scale_x + scale_y) * 0.5).clamp(1.0, 4.0);
            let phys_w = (w_pt as f32 * scale).round().max(1.0) as u32;
            let phys_h = (h_pt as f32 * scale).round().max(1.0) as u32;
            let scale_milli = (scale * 1000.0).round() as u32;
            return (phys_w, phys_h, scale_milli);
        }
    }
    (w_pt, h_pt, 1000)
}

struct ReconfigState {
    control: Arc<(Mutex<CaptureTarget>, Condvar)>,
    reconfig_pending: Arc<AtomicBool>,
}

unsafe extern "C-unwind" fn display_reconfig_cb(
    _display: CGDirectDisplayID,
    flags: CGDisplayChangeSummaryFlags,
    user_info: *mut c_void,
) {
    if user_info.is_null() || flags.contains(CGDisplayChangeSummaryFlags::BeginConfigurationFlag) {
        return;
    }
    // SAFETY: `user_info` stays allocated until `CGDisplayRemoveReconfigurationCallback` returns.
    let state = unsafe { &*(user_info as *const ReconfigState) };
    state.reconfig_pending.store(true, Ordering::Relaxed);
    let (lock, cvar) = &*state.control;
    let mut t = lock.lock();
    t.refresh_monitors = true;
    cvar.notify_all();
}

pub struct MacCaptureWorker {
    control: Arc<(Mutex<CaptureTarget>, Condvar)>,
    shutdown: Arc<AtomicBool>,
    fps_bits: Arc<AtomicU32>,
    reconfig_ctx: *mut ReconfigState,
    handle: Option<JoinHandle<()>>,
}

impl MacCaptureWorker {
    pub fn spawn(
        initial: CaptureTarget,
        pool: FramePool,
        on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
    ) -> Self {
        let control = Arc::new((Mutex::new(initial), Condvar::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let fps_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));
        let reconfig_pending = Arc::new(AtomicBool::new(false));

        // Register on the caller's (AppKit main) thread so CoreGraphics delivers display
        // reconfiguration events via the active main CFRunLoop, and remove in `Drop` on
        // the same thread to eliminate drop-time races.
        let reconfig_ctx = Box::into_raw(Box::new(ReconfigState {
            control: Arc::clone(&control),
            reconfig_pending: Arc::clone(&reconfig_pending),
        }));
        // SAFETY: `reconfig_ctx` stays valid until `CGDisplayRemoveReconfigurationCallback` in `Drop`.
        unsafe {
            CGDisplayRegisterReconfigurationCallback(
                Some(display_reconfig_cb),
                reconfig_ctx.cast(),
            );
        }

        let c_ctrl = Arc::clone(&control);
        let c_shut = Arc::clone(&shutdown);
        let c_fps = Arc::clone(&fps_bits);
        let handle = thread::Builder::new()
            .name("mac-capture".to_string())
            .spawn(move || mac_loop(c_ctrl, c_shut, c_fps, reconfig_pending, pool, on_event))
            .expect("failed to spawn macOS capture thread");

        Self {
            control,
            shutdown,
            fps_bits,
            reconfig_ctx,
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

impl Drop for MacCaptureWorker {
    fn drop(&mut self) {
        if !self.reconfig_ctx.is_null() {
            // SAFETY: Unregister on the AppKit main thread before freeing `reconfig_ctx`.
            unsafe {
                CGDisplayRemoveReconfigurationCallback(
                    Some(display_reconfig_cb),
                    self.reconfig_ctx.cast(),
                );
                drop(Box::from_raw(self.reconfig_ctx));
            }
            self.reconfig_ctx = std::ptr::null_mut();
        }
        self.shutdown.store(true, Ordering::Relaxed);
        self.control.1.notify_all();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct ShareableSnapshot {
    monitors: Vec<MonitorInfo>,
    displays: Vec<Retained<SCDisplay>>,
    windows: Vec<Retained<SCWindow>>,
}
// SAFETY: SCDisplay/SCWindow are immutable ObjC objects passed from ScreenCaptureKit callback.
unsafe impl Send for ShareableSnapshot {}

fn fetch_shareable_content() -> Result<ShareableSnapshot, String> {
    let pair = Arc::new((
        Mutex::new(None::<Result<ShareableSnapshot, String>>),
        Condvar::new(),
    ));
    let p_cb = Arc::clone(&pair);
    let handler = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            let res = if !error.is_null() {
                let msg = unsafe { &*error }.localizedDescription().to_string();
                Err(format_capture_error(&msg))
            } else if content.is_null() {
                Err("No shareable content returned.".to_string())
            } else {
                let c = unsafe { &*content };
                let sc_displays = unsafe { c.displays() };
                let sc_windows = unsafe { c.windows() };
                let main_id = CGMainDisplayID();
                let mut monitors = Vec::with_capacity(sc_displays.count());
                let mut displays = Vec::with_capacity(sc_displays.count());
                for idx in 0..sc_displays.count() {
                    let disp = sc_displays.objectAtIndex(idx);
                    let id = unsafe { disp.displayID() };
                    let frame = unsafe { disp.frame() };
                    let w_pt = unsafe { disp.width() } as u32;
                    let h_pt = unsafe { disp.height() } as u32;
                    let (phys_w, phys_h, scale_milli) = display_pixel_metrics(id, w_pt, h_pt);
                    monitors.push(MonitorInfo {
                        id,
                        name: format!("Display {}", idx + 1),
                        width: phys_w,
                        height: phys_h,
                        x: frame.origin.x.round() as i32,
                        y: frame.origin.y.round() as i32,
                        scale_factor_milli: scale_milli,
                        is_primary: id == main_id,
                    });
                    displays.push(disp);
                }
                let mut windows = Vec::with_capacity(sc_windows.count());
                for idx in 0..sc_windows.count() {
                    windows.push(sc_windows.objectAtIndex(idx));
                }
                Ok(ShareableSnapshot {
                    monitors,
                    displays,
                    windows,
                })
            };
            let (lock, cvar) = &*p_cb;
            *lock.lock() = Some(res);
            cvar.notify_all();
        },
    );
    // SAFETY: Async ScreenCaptureKit query signaled via Condvar.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true,
            false,
            &handler,
        );
    }
    let (lock, cvar) = &*pair;
    let mut guard = lock.lock();
    if guard.is_none() {
        let _ = cvar.wait_for(&mut guard, Duration::from_secs(5));
    }
    guard
        .take()
        .unwrap_or_else(|| Err("Timed out querying displays.".to_string()))
}

fn stop_stream(stream: Option<Retained<SCStream>>) {
    if let Some(s) = stream {
        let noop = RcBlock::new(|_err: *mut NSError| {});
        unsafe { s.stopCaptureWithCompletionHandler(Some(&noop)) };
    }
}

// (mon.id, mon.width, mon.height, mon.scale_factor_milli, crop_bits, preview_phys_size, interval_us, allow_capture)
type StreamKey = (u32, u32, u32, u32, [u32; 4], [u32; 2], u64, bool);

fn mac_loop(
    control: Arc<(Mutex<CaptureTarget>, Condvar)>,
    shutdown: Arc<AtomicBool>,
    fps_bits: Arc<AtomicU32>,
    reconfig_pending: Arc<AtomicBool>,
    pool: FramePool,
    on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
) {
    let queue = DispatchQueue::new(
        "com.screenmonitor.capture",
        dispatch2::DispatchQueueAttr::SERIAL,
    );
    let paused_flag = Arc::new(AtomicBool::new(false));
    let mut monitors: Vec<MonitorInfo> = Vec::new();
    let mut displays: Vec<Retained<SCDisplay>> = Vec::new();
    let mut windows: Vec<Retained<SCWindow>> = Vec::new();
    let mut active_stream: Option<Retained<SCStream>> = None;
    let mut active_output: Option<Retained<StreamOutput>> = None;
    let mut active_stream_flag: Option<Arc<AtomicBool>> = None;
    let mut active_key: Option<StreamKey> = None;

    while !shutdown.load(Ordering::Relaxed) {
        let target = {
            let (lock, cvar) = &*control;
            let mut t = lock.lock();
            while t.paused && !shutdown.load(Ordering::Relaxed) {
                paused_flag.store(true, Ordering::Relaxed);
                if let Some(flag) = active_stream_flag.take() {
                    flag.store(false, Ordering::Relaxed);
                }
                stop_stream(active_stream.take());
                active_output = None;
                active_key = None;
                cvar.wait(&mut t);
            }
            paused_flag.store(false, Ordering::Relaxed);
            let copy = t.clone();
            t.refresh_monitors = false;
            copy
        };
        if shutdown.load(Ordering::Relaxed) {
            break;
        }

        if target.refresh_monitors || monitors.is_empty() {
            // Coalesce rapid CoreGraphics reconfiguration notifications with a real
            // deadline loop (immune to spurious/secondary cvar wakeups) so WindowServer
            // and ScreenCaptureKit finish updating rotated display geometry.
            if reconfig_pending.swap(false, Ordering::Relaxed) && !monitors.is_empty() {
                let start = Instant::now();
                let hard_cap = start + Duration::from_millis(400);
                let mut deadline = start + Duration::from_millis(150);
                let (lock, cvar) = &*control;
                let mut t = lock.lock();
                while !shutdown.load(Ordering::Relaxed) {
                    if reconfig_pending.swap(false, Ordering::Relaxed) {
                        deadline = (Instant::now() + Duration::from_millis(120)).min(hard_cap);
                    }
                    let rem = deadline.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        break;
                    }
                    let _ = cvar.wait_for(&mut t, rem);
                }
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }
                t.refresh_monitors = false;
            }
            match fetch_shareable_content() {
                Ok(snap) => {
                    monitors = snap.monitors;
                    displays = snap.displays;
                    windows = snap.windows;
                    on_event(CaptureEvent::Monitors(monitors.clone()));
                    if !monitors.is_empty() {
                        on_event(CaptureEvent::Error(None));
                    }
                }
                Err(err) => {
                    on_event(CaptureEvent::Error(Some(err)));
                    let (lock, cvar) = &*control;
                    let mut t = lock.lock();
                    if !shutdown.load(Ordering::Relaxed) && !t.refresh_monitors {
                        let _ = cvar.wait_for(&mut t, Duration::from_millis(1000));
                    }
                    continue;
                }
            }
        }

        if monitors.is_empty() {
            let (lock, cvar) = &*control;
            let mut t = lock.lock();
            let _ = cvar.wait_for(&mut t, Duration::from_millis(750));
            continue;
        }

        let idx = resolve_monitor_index(
            &monitors,
            target.monitor_id,
            target.monitor_name.as_deref(),
            target.monitor_index,
        );
        let mon = &monitors[idx];
        let disp = &displays[idx];
        let crop_bits = [
            target.crop.min_x.to_bits(),
            target.crop.min_y.to_bits(),
            target.crop.max_x.to_bits(),
            target.crop.max_y.to_bits(),
        ];
        let interval_us = target.interval.as_micros() as u64;
        let key: StreamKey = (
            mon.id,
            mon.width,
            mon.height,
            mon.scale_factor_milli,
            crop_bits,
            target.preview_phys_size,
            interval_us,
            target.allow_capture,
        );
        let need_recreate = active_stream.is_none()
            || active_key.is_none_or(|p| {
                p.0 != key.0 || p.1 != key.1 || p.2 != key.2 || p.3 != key.3 || p.7 != key.7
            });
        let need_reconfig = need_recreate
            || active_key.is_none_or(|p| {
                p.4 != key.4
                    || p.6 != key.6
                    || p.5[0].abs_diff(key.5[0]) >= 8
                    || p.5[1].abs_diff(key.5[1]) >= 8
            });

        if need_reconfig {
            let disp_w_pt = (unsafe { disp.width() } as f64).max(1.0);
            let disp_h_pt = (unsafe { disp.height() } as f64).max(1.0);
            let scale = mon.scale_factor() as f64;
            let is_full_crop = target.crop.is_full();
            let (src_x, src_y, src_w, src_h) = if is_full_crop {
                (0.0, 0.0, disp_w_pt, disp_h_pt)
            } else {
                let sx = (target.crop.min_x.clamp(0.0, 1.0) as f64 * disp_w_pt)
                    .clamp(0.0, (disp_w_pt - 1.0).max(0.0));
                let sy = (target.crop.min_y.clamp(0.0, 1.0) as f64 * disp_h_pt)
                    .clamp(0.0, (disp_h_pt - 1.0).max(0.0));
                let sw = (target.crop.width().max(0.02) as f64 * disp_w_pt)
                    .clamp(1.0, (disp_w_pt - sx).max(1.0));
                let sh = (target.crop.height().max(0.02) as f64 * disp_h_pt)
                    .clamp(1.0, (disp_h_pt - sy).max(1.0));
                (sx, sy, sw, sh)
            };
            let (dst_w, dst_h) = fit_capture_size(
                (src_w * scale).round().max(1.0) as u32,
                (src_h * scale).round().max(1.0) as u32,
                target.preview_phys_size[0].max(1),
                target.preview_phys_size[1].max(1),
            );
            let dst_w = (dst_w.max(2) & !1) as usize;
            let dst_h = (dst_h.max(2) & !1) as usize;

            let sc_cfg = unsafe { SCStreamConfiguration::new() };
            unsafe {
                if !is_full_crop {
                    sc_cfg.setSourceRect(CGRect::new(
                        CGPoint::new(src_x, src_y),
                        CGSize::new(src_w, src_h),
                    ));
                }
                sc_cfg.setWidth(dst_w);
                sc_cfg.setHeight(dst_h);
                sc_cfg.setScalesToFit(true);
                // `setPreservesAspectRatio:` was introduced in macOS 14.0.
                let has_preserve: bool =
                    msg_send![&*sc_cfg, respondsToSelector: sel!(setPreservesAspectRatio:)];
                if has_preserve {
                    sc_cfg.setPreservesAspectRatio(true);
                }
                sc_cfg.setShowsCursor(true);
                sc_cfg.setPixelFormat(kCVPixelFormatType_32BGRA);
                sc_cfg.setQueueDepth(2);
                sc_cfg.setMinimumFrameInterval(CMTime::with_seconds(
                    target.interval.as_secs_f64().max(1.0 / 60.0),
                    1000,
                ));
            }

            if !need_recreate
                && let Some(s) = &active_stream
                && let Some(o) = &active_output
            {
                *o.ivars().captured_crop.lock() = target.crop;
                *o.ivars().source_size.lock() = [mon.width, mon.height];
                let noop = RcBlock::new(|_err: *mut NSError| {});
                unsafe { s.updateConfiguration_completionHandler(&sc_cfg, Some(&noop)) };
                active_key = Some(key);
            } else {
                if let Some(flag) = active_stream_flag.take() {
                    flag.store(false, Ordering::Relaxed);
                }
                stop_stream(active_stream.take());
                let mut excluded: Vec<Retained<SCWindow>> = Vec::new();
                if !target.allow_capture && target.own_window_number > 0 {
                    for w in &windows {
                        if unsafe { w.windowID() } as isize == target.own_window_number {
                            excluded.push(w.clone());
                        }
                    }
                }
                let ex_refs: Vec<&SCWindow> = excluded.iter().map(|w| &**w).collect();
                let ex_arr = NSArray::from_slice(&ex_refs);
                let filter = unsafe {
                    SCContentFilter::initWithDisplay_excludingWindows(
                        SCContentFilter::alloc(),
                        disp,
                        &ex_arr,
                    )
                };
                let stream_active = Arc::new(AtomicBool::new(true));
                let output = StreamOutput::new(
                    Arc::clone(&on_event),
                    pool.clone(),
                    Arc::clone(&fps_bits),
                    Arc::clone(&paused_flag),
                    Arc::clone(&stream_active),
                    [mon.width, mon.height],
                    target.crop,
                );
                let stream = unsafe {
                    SCStream::initWithFilter_configuration_delegate(
                        SCStream::alloc(),
                        &filter,
                        &sc_cfg,
                        Some(ProtocolObject::from_ref(&*output)),
                    )
                };
                let add_res = unsafe {
                    stream.addStreamOutput_type_sampleHandlerQueue_error(
                        ProtocolObject::from_ref(&*output),
                        SCStreamOutputType::Screen,
                        Some(&queue),
                    )
                };
                if let Err(err) = add_res {
                    let msg = err.localizedDescription().to_string();
                    on_event(CaptureEvent::Error(Some(format_capture_error(&msg))));
                } else {
                    let cb_err = Arc::clone(&on_event);
                    let start_cb = RcBlock::new(move |err: *mut NSError| {
                        if !err.is_null() {
                            let msg = unsafe { &*err }.localizedDescription().to_string();
                            cb_err(CaptureEvent::Error(Some(format_capture_error(&msg))));
                        }
                    });
                    unsafe { stream.startCaptureWithCompletionHandler(Some(&start_cb)) };
                    active_stream = Some(stream);
                    active_output = Some(output);
                    active_stream_flag = Some(stream_active);
                    active_key = Some(key);
                }
            }
        }

        // Sleep until configuration changes or shutdown (~0% CPU while stream runs!).
        let (lock, cvar) = &*control;
        let mut t = lock.lock();
        if !shutdown.load(Ordering::Relaxed) && !t.refresh_monitors {
            cvar.wait(&mut t);
        }
    }

    if let Some(flag) = active_stream_flag.take() {
        flag.store(false, Ordering::Relaxed);
    }
    stop_stream(active_stream.take());
}
