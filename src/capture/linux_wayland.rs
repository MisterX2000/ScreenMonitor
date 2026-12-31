use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use ashpd::desktop::screencast::{
    CursorMode, OpenPipeWireRemoteOptions, Screencast, SelectSourcesOptions, SourceType,
    StartCastOptions,
};
use ashpd::desktop::{CreateSessionOptions, PersistMode};
use pipewire as pw;
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};
use pw::spa::pod::Pod;
use pw::spa::utils::Direction;

use crate::capture::{
    CaptureEvent, CapturedFrame, FpsTracker, FramePool, WorkerControl, pack_bgra_region,
};
use crate::state::{MonitorInfo, fit_capture_size};

pub struct WaylandCaptureWorker {
    control: Arc<WorkerControl>,
    pw_tx: Option<pw::channel::Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl WaylandCaptureWorker {
    pub fn spawn(
        restore_token: Option<String>,
        control: Arc<WorkerControl>,
        pool: FramePool,
        on_event: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
    ) -> Self {
        let (pw_tx, pw_rx) = pw::channel::channel::<()>();
        let c_ctrl = Arc::clone(&control);
        let handle = thread::Builder::new()
            .name("wayland-capture".to_string())
            .spawn(move || {
                if let Err(err) = run_portal_and_pipewire(
                    restore_token,
                    c_ctrl,
                    pw_rx,
                    pool,
                    Arc::clone(&on_event),
                ) {
                    on_event(CaptureEvent::Error(Some(err)));
                }
            })
            .expect("failed to spawn Wayland capture thread");
        Self {
            control,
            pw_tx: Some(pw_tx),
            handle: Some(handle),
        }
    }
}

impl Drop for WaylandCaptureWorker {
    fn drop(&mut self) {
        self.control.request_shutdown();
        if let Some(tx) = self.pw_tx.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run_portal_and_pipewire(
    restore_token: Option<String>,
    control: Arc<WorkerControl>,
    pw_rx: pw::channel::Receiver<()>,
    pool: FramePool,
    cb: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
) -> Result<(), String> {
    let (fd, node_id, new_token, size) =
        futures_executor::block_on(open_portal_stream(restore_token))?;
    if let Some(tok) = new_token {
        cb(CaptureEvent::RestoreToken(tok));
    }
    if let Some((w, h)) = size {
        cb(CaptureEvent::Monitors(vec![MonitorInfo {
            id: node_id,
            name: "Wayland Display".to_string(),
            width: w,
            height: h,
            x: 0,
            y: 0,
            scale_factor_milli: 1000,
            is_primary: true,
        }]));
    }
    if control.is_shutdown() {
        return Ok(());
    }
    run_pipewire_loop(fd, node_id, control, pw_rx, pool, cb)
}

async fn open_portal_stream(
    restore_token: Option<String>,
) -> Result<(OwnedFd, u32, Option<String>, Option<(u32, u32)>), String> {
    let proxy = Screencast::new()
        .await
        .map_err(|e| format!("ScreenCast portal unavailable: {e}"))?;
    let session = proxy
        .create_session(CreateSessionOptions::default())
        .await
        .map_err(|e| format!("CreateSession failed: {e}"))?;
    let options = SelectSourcesOptions::default()
        .set_cursor_mode(CursorMode::EMBEDDED)
        .set_sources(SourceType::MONITOR)
        .set_multiple(false)
        .set_restore_token(restore_token.as_deref())
        .set_persist_mode(PersistMode::ExplicitlyRevoked);
    proxy
        .select_sources(&session, options)
        .await
        .map_err(|e| format!("SelectSources failed: {e}"))?;
    let response = proxy
        .start(&session, None, StartCastOptions::default())
        .await
        .map_err(|e| format!("ScreenCast start failed: {e}"))?
        .response()
        .map_err(|e| format!("ScreenCast denied or cancelled: {e}"))?;
    let new_token = response.restore_token().map(str::to_string);
    let stream = response
        .streams()
        .first()
        .ok_or_else(|| "No monitor stream returned by portal.".to_string())?;
    let node_id = stream.pipe_wire_node_id();
    let size = stream
        .size()
        .map(|(w, h)| (w.max(1) as u32, h.max(1) as u32));
    let fd = proxy
        .open_pipe_wire_remote(&session, OpenPipeWireRemoteOptions::default())
        .await
        .map_err(|e| format!("OpenPipeWireRemote failed: {e}"))?;
    Ok((fd, node_id, new_token, size))
}

struct StreamState {
    format: VideoInfoRaw,
    fps_tracker: FpsTracker,
    last_size: Option<(u32, u32)>,
}

fn run_pipewire_loop(
    fd: OwnedFd,
    node_id: u32,
    control: Arc<WorkerControl>,
    pw_rx: pw::channel::Receiver<()>,
    pool: FramePool,
    cb: Arc<dyn Fn(CaptureEvent) + Send + Sync>,
) -> Result<(), String> {
    pw::init();
    let mainloop =
        pw::main_loop::MainLoopRc::new(None).map_err(|e| format!("PipeWire MainLoop: {e}"))?;
    let _shutdown_src = pw_rx.attach(mainloop.loop_(), {
        let loop_weak = mainloop.downgrade();
        move |_| {
            if let Some(l) = loop_weak.upgrade() {
                l.quit();
            }
        }
    });
    if control.is_shutdown() {
        return Ok(());
    }

    let context = pw::context::ContextRc::new(&mainloop, None)
        .map_err(|e| format!("PipeWire Context: {e}"))?;
    let core = context
        .connect_fd(fd, None)
        .map_err(|e| format!("PipeWire connect_fd: {e}"))?;
    let props = pw::properties::properties! {
        *pw::keys::MEDIA_TYPE => "Video",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Screen",
    };
    let stream = pw::stream::StreamBox::new(&core, "screenmonitor", props)
        .map_err(|e| format!("PipeWire Stream: {e}"))?;

    let cb_param = Arc::clone(&cb);
    let cb_frame = Arc::clone(&cb);
    let ctrl_frame = Arc::clone(&control);
    let loop_weak = mainloop.downgrade();

    let state = StreamState {
        format: VideoInfoRaw::default(),
        fps_tracker: FpsTracker::new(),
        last_size: None,
    };

    let _listener = stream
        .add_local_listener_with_user_data(state)
        .param_changed(move |_stream, user_data, id, param| {
            let Some(param) = param else {
                return;
            };
            if id != pw::spa::param::ParamType::Format.as_raw() {
                return;
            }
            if user_data.format.parse(param).is_ok() {
                let sz = user_data.format.size();
                if sz.width > 0
                    && sz.height > 0
                    && user_data.last_size != Some((sz.width, sz.height))
                {
                    user_data.last_size = Some((sz.width, sz.height));
                    cb_param(CaptureEvent::Monitors(vec![MonitorInfo {
                        id: node_id,
                        name: "Wayland Display".to_string(),
                        width: sz.width,
                        height: sz.height,
                        x: 0,
                        y: 0,
                        scale_factor_milli: 1000,
                        is_primary: true,
                    }]));
                }
            }
        })
        .process(move |stream, user_data| {
            if ctrl_frame.is_shutdown() {
                if let Some(l) = loop_weak.upgrade() {
                    l.quit();
                }
                return;
            }
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let target = ctrl_frame.snapshot_target();
            if target.paused {
                return;
            }
            let now = Instant::now();
            if let Some(last) = user_data.fps_tracker.last_frame()
                && now.duration_since(last) < target.interval
            {
                return;
            }
            let sz = user_data.format.size();
            if sz.width == 0 || sz.height == 0 {
                return;
            }
            let is_rgba = matches!(
                user_data.format.format(),
                VideoFormat::RGBA | VideoFormat::RGBx
            );
            let datas = buffer.datas_mut();
            let Some(data) = datas.first_mut() else {
                return;
            };
            let chunk = data.chunk();
            let offset = chunk.offset() as usize;
            let chunk_size = chunk.size() as usize;
            let stride = chunk.stride().max(0) as usize;
            let Some(raw) = data.data() else {
                return;
            };
            let end = offset.saturating_add(chunk_size).min(raw.len());
            if end <= offset || stride < sz.width as usize * 4 {
                return;
            }
            let slice = &raw[offset..end];
            let (rx, ry, cw, ch) = target.crop.to_pixel_rect(sz.width, sz.height);
            let (dw, dh) = fit_capture_size(
                cw,
                ch,
                target.preview_phys_size[0],
                target.preview_phys_size[1],
            );
            let mut pixels = pool.take((dw as usize).saturating_mul(dh as usize));
            pack_bgra_region(
                slice,
                stride,
                rx as usize,
                ry as usize,
                cw as usize,
                ch as usize,
                dw,
                dh,
                is_rgba,
                &mut pixels,
            );
            user_data.fps_tracker.record_frame(&ctrl_frame);
            cb_frame(CaptureEvent::Frame(CapturedFrame {
                width: dw,
                height: dh,
                source_size: [sz.width, sz.height],
                captured_crop: target.crop,
                pixels,
                backend: "PipeWire",
            }));
        })
        .register()
        .map_err(|e| format!("PipeWire listener: {e}"))?;

    let obj = pw::spa::pod::Object {
        type_: pw::spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: pw::spa::param::ParamType::EnumFormat.as_raw(),
        properties: vec![
            pw::spa::pod::Property::new(
                pw::spa::param::format::FormatProperties::MediaType.as_raw(),
                pw::spa::pod::Value::Id(pw::spa::utils::Id(
                    pw::spa::param::format::MediaType::Video.as_raw(),
                )),
            ),
            pw::spa::pod::Property::new(
                pw::spa::param::format::FormatProperties::MediaSubtype.as_raw(),
                pw::spa::pod::Value::Id(pw::spa::utils::Id(
                    pw::spa::param::format::MediaSubtype::Raw.as_raw(),
                )),
            ),
            pw::spa::pod::Property::new(
                pw::spa::param::format::FormatProperties::VideoFormat.as_raw(),
                pw::spa::pod::Value::Choice(pw::spa::pod::ChoiceValue::Id(pw::spa::utils::Choice(
                    pw::spa::utils::ChoiceFlags::empty(),
                    pw::spa::utils::ChoiceEnum::Enum {
                        default: pw::spa::utils::Id(VideoFormat::BGRx.as_raw()),
                        alternatives: vec![
                            pw::spa::utils::Id(VideoFormat::BGRA.as_raw()),
                            pw::spa::utils::Id(VideoFormat::BGRx.as_raw()),
                            pw::spa::utils::Id(VideoFormat::RGBA.as_raw()),
                            pw::spa::utils::Id(VideoFormat::RGBx.as_raw()),
                        ],
                    },
                ))),
            ),
        ],
    };
    let values: Vec<u8> = pw::spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &pw::spa::pod::Value::Object(obj),
    )
    .map_err(|e| format!("Pod serialize: {e:?}"))?
    .0
    .into_inner();
    let mut params = [Pod::from_bytes(&values).ok_or_else(|| "Invalid SPA pod".to_string())?];
    stream
        .connect(
            Direction::Input,
            Some(node_id),
            pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(|e| format!("PipeWire connect: {e}"))?;
    mainloop.run();
    Ok(())
}
