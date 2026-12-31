use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{
    CursorIcon, Icon, ResizeDirection, Theme, Window, WindowAttributes, WindowId, WindowLevel,
};

use crate::capture::{CaptureEvent, CaptureTarget, CaptureWorker, CapturedFrame, FramePool};
use crate::config::{AppConfig, SCALE_STEP};
use crate::platform;
use crate::state::{
    AppAction, CoreState, HostCommand, MIN_WINDOW_SIZE, Point, RESIZE_BORDER, Rect, ResizeEdge,
    STATUS_BAR_HEIGHT, Size, clamp_point, fit_aspect, hit_test_resize_edge,
};
use crate::ui::{
    ChipKind, ContextMenuState, MenuClickHit, MenuKind, MenuTarget, UiRenderer, chip_action,
    chip_popup_kind, hit_test_menu_click,
};

const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

enum AppEvent {
    Capture(CaptureEvent),
}

fn load_window_icon() -> Option<Icon> {
    let decoder = png::Decoder::new(std::io::Cursor::new(ICON_PNG));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    Icon::from_rgba(buf, info.width, info.height).ok()
}

fn edge_to_resize_dir(edge: ResizeEdge) -> ResizeDirection {
    match edge {
        ResizeEdge::Left => ResizeDirection::West,
        ResizeEdge::Right => ResizeDirection::East,
        ResizeEdge::Top => ResizeDirection::North,
        ResizeEdge::Bottom => ResizeDirection::South,
        ResizeEdge::TopLeft => ResizeDirection::NorthWest,
        ResizeEdge::TopRight => ResizeDirection::NorthEast,
        ResizeEdge::BottomLeft => ResizeDirection::SouthWest,
        ResizeEdge::BottomRight => ResizeDirection::SouthEast,
    }
}

fn edge_to_cursor(edge: ResizeEdge) -> CursorIcon {
    match edge {
        ResizeEdge::Left => CursorIcon::WResize,
        ResizeEdge::Right => CursorIcon::EResize,
        ResizeEdge::Top => CursorIcon::NResize,
        ResizeEdge::Bottom => CursorIcon::SResize,
        ResizeEdge::TopLeft => CursorIcon::NwResize,
        ResizeEdge::TopRight => CursorIcon::NeResize,
        ResizeEdge::BottomLeft => CursorIcon::SwResize,
        ResizeEdge::BottomRight => CursorIcon::SeResize,
    }
}

/// Maps a keyboard event to an `AppAction`, handling Option/AltGr symbol layouts safely.
fn map_key_to_action(
    logical_key: &Key,
    physical_key: PhysicalKey,
    modifiers: ModifiersState,
) -> Option<AppAction> {
    let super_key = modifiers.super_key();
    let ctrl = modifiers.control_key();
    let alt = modifiers.alt_key();
    let shift = modifiers.shift_key();
    let cmd_or_ctrl = super_key || ctrl;
    // On macOS, Option+5/6 produces `[`/`]` with `alt == true`.
    // On Windows, AltGr+8/9 produces `[`/`]` with `ctrl == true && alt == true`.
    let symbol_safe = !super_key && !(ctrl && !alt);

    let from_logical = match logical_key {
        Key::Named(NamedKey::Escape) => Some(AppAction::Escape),
        Key::Named(NamedKey::ArrowRight) if !cmd_or_ctrl && !alt => Some(AppAction::NextMonitor),
        Key::Named(NamedKey::ArrowLeft) if !cmd_or_ctrl && !alt => Some(AppAction::PrevMonitor),
        Key::Named(NamedKey::ArrowUp | NamedKey::PageUp) if !cmd_or_ctrl && !alt => {
            Some(AppAction::FasterRate)
        }
        Key::Named(NamedKey::ArrowDown | NamedKey::PageDown) if !cmd_or_ctrl && !alt => {
            Some(AppAction::SlowerRate)
        }
        Key::Named(NamedKey::Space) if !cmd_or_ctrl && !alt => Some(AppAction::TogglePause),
        Key::Character(s) => {
            let lower = s.to_ascii_lowercase();
            if cmd_or_ctrl && shift && lower == "r" {
                Some(AppAction::ResetSettings)
            } else if symbol_safe
                && matches!(
                    s.as_str(),
                    "[" | "," | "]" | "." | "+" | "=" | "-" | "_" | "?"
                )
            {
                match s.as_str() {
                    "[" | "," => Some(AppAction::DecreaseOpacity),
                    "]" | "." => Some(AppAction::IncreaseOpacity),
                    "+" | "=" => Some(AppAction::ScaleUp),
                    "-" | "_" => Some(AppAction::ScaleDown),
                    "?" => Some(AppAction::ToggleHelp),
                    _ => None,
                }
            } else if !cmd_or_ctrl && !alt {
                match lower.as_str() {
                    "0" => Some(AppAction::ResetScale),
                    "1" => Some(AppAction::SelectMonitor(0)),
                    "2" => Some(AppAction::SelectMonitor(1)),
                    "3" => Some(AppAction::SelectMonitor(2)),
                    "4" => Some(AppAction::SelectMonitor(3)),
                    "5" => Some(AppAction::SelectMonitor(4)),
                    "6" => Some(AppAction::SelectMonitor(5)),
                    "7" => Some(AppAction::SelectMonitor(6)),
                    "8" => Some(AppAction::SelectMonitor(7)),
                    "9" => Some(AppAction::SelectMonitor(8)),
                    "t" => Some(AppAction::ToggleTopMost),
                    "b" => Some(AppAction::ToggleBorderless),
                    "a" => Some(AppAction::ToggleAspectLock),
                    "x" => Some(AppAction::ToggleClickThrough),
                    "c" => Some(AppAction::ToggleCropMode),
                    "r" if !shift => Some(AppAction::RefreshMonitors),
                    "h" => Some(AppAction::ToggleHelp),
                    _ => None,
                }
            } else {
                None
            }
        }
        _ => None,
    };

    if from_logical.is_some() {
        return from_logical;
    }

    if !cmd_or_ctrl && !alt {
        match physical_key {
            PhysicalKey::Code(KeyCode::NumpadAdd) => Some(AppAction::ScaleUp),
            PhysicalKey::Code(KeyCode::NumpadSubtract) => Some(AppAction::ScaleDown),
            PhysicalKey::Code(KeyCode::Numpad0) => Some(AppAction::ResetScale),
            _ => None,
        }
    } else {
        None
    }
}

struct App {
    core: CoreState,
    proxy: EventLoopProxy<AppEvent>,
    frame_pool: FramePool,
    window: Option<Arc<Window>>,
    context: Option<softbuffer::Context<Arc<Window>>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    surface_size: (u32, u32),
    worker: Option<CaptureWorker>,
    renderer: UiRenderer,
    latest_frame: Option<CapturedFrame>,
    menu: Option<ContextMenuState>,
    modifiers: ModifiersState,
    cursor_pos: Point,
    last_click_time: Option<Instant>,
    pointer_down: bool,
    hover_near_bottom: bool,
    hovered_chip: Option<ChipKind>,
    is_dark: bool,
    minimized: bool,
    last_opacity_key: Option<(u32, bool)>,
}

impl App {
    fn new(
        config: AppConfig,
        session_no_save: bool,
        allow_capture: bool,
        proxy: EventLoopProxy<AppEvent>,
    ) -> Self {
        Self {
            core: CoreState::new(config, session_no_save, allow_capture),
            proxy,
            frame_pool: FramePool::new(),
            window: None,
            context: None,
            surface: None,
            surface_size: (0, 0),
            worker: None,
            renderer: UiRenderer::new(),
            latest_frame: None,
            menu: None,
            modifiers: ModifiersState::empty(),
            cursor_pos: Point::new(0.0, 0.0),
            last_click_time: None,
            pointer_down: false,
            hover_near_bottom: false,
            hovered_chip: None,
            is_dark: true,
            minimized: false,
            last_opacity_key: None,
        }
    }

    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn replace_latest_frame(&mut self, next: Option<CapturedFrame>) {
        if let Some(prev) = std::mem::replace(&mut self.latest_frame, next) {
            self.frame_pool.recycle(prev.pixels);
        }
    }

    fn apply_commands(&mut self, cmds: Vec<HostCommand>) {
        let mut need_capture = false;
        let mut need_redraw = false;

        for cmd in cmds {
            match cmd {
                HostCommand::SetTitle(title) => {
                    if let Some(w) = &self.window {
                        w.set_title(&title);
                    }
                }
                HostCommand::SetInnerSize(size) => {
                    if let Some(w) = &self.window {
                        let _ = w.request_inner_size(LogicalSize::new(
                            size.w.max(MIN_WINDOW_SIZE.w) as f64,
                            size.h.max(MIN_WINDOW_SIZE.h) as f64,
                        ));
                    }
                    need_redraw = true;
                }
                HostCommand::SetWindowLevel { top_most } => {
                    if let Some(w) = &self.window {
                        w.set_window_level(if top_most {
                            WindowLevel::AlwaysOnTop
                        } else {
                            WindowLevel::Normal
                        });
                        // winit can overwrite GWL_EXSTYLE on Windows when toggling topmost.
                        platform::apply_window_opacity(
                            w,
                            self.core.config.opacity,
                            self.core.click_through,
                            true,
                        );
                    }
                }
                HostCommand::SetBorderless(borderless) => {
                    if let Some(w) = &self.window {
                        w.set_decorations(!borderless);
                        platform::apply_window_opacity(
                            w,
                            self.core.config.opacity,
                            self.core.click_through,
                            true,
                        );
                    }
                    need_redraw = true;
                }
                HostCommand::SetOpacity(opacity) => {
                    self.sync_opacity(opacity, self.core.click_through, false);
                }
                HostCommand::SetClickThrough(enabled) => {
                    if let Some(w) = &self.window {
                        let _ = w.set_cursor_hittest(!enabled);
                    }
                    self.sync_opacity(self.core.config.opacity, enabled, true);
                }
                HostCommand::SetShowHelp(_) => {
                    need_redraw = true;
                }
                HostCommand::OpenUrl(url) => platform::open_url(url),
                HostCommand::ClearFrame => {
                    self.replace_latest_frame(None);
                    need_redraw = true;
                }
                HostCommand::ReconfigureCapture => need_capture = true,
                HostCommand::RefreshMonitors => {
                    if let Some(worker) = &self.worker {
                        worker.update(|t| t.refresh_monitors = true);
                    }
                }
                HostCommand::RedrawOverlay
                | HostCommand::RedrawStatusBar
                | HostCommand::ToastChanged => {
                    need_redraw = true;
                }
            }
        }

        if need_capture {
            self.sync_capture_target();
        }
        if need_redraw {
            self.request_redraw();
        }
    }

    fn sync_opacity(&mut self, opacity: f32, click_through: bool, force: bool) {
        let key = (opacity.to_bits(), click_through);
        if !force && self.last_opacity_key == Some(key) {
            return;
        }
        if let Some(w) = &self.window {
            platform::apply_window_opacity(w, opacity, click_through, force);
            self.last_opacity_key = Some(key);
        }
    }

    fn sync_capture_target(&self) {
        let (Some(worker), Some(win)) = (&self.worker, &self.window) else {
            return;
        };
        let phys = win.inner_size();
        let scale = win.scale_factor() as f32;
        let bar_px = if self.core.config.borderless {
            0
        } else {
            (STATUS_BAR_HEIGHT * scale).round() as u32
        };
        let pw = phys.width.max(1);
        let ph = phys.height.saturating_sub(bar_px).max(1);
        let mon = self.core.active_monitor();
        worker.update(|t| {
            t.monitor_id = mon.map(|m| m.id).or(self.core.config.monitor_id);
            t.monitor_name = mon
                .map(|m| m.name.clone())
                .or_else(|| self.core.config.monitor_name.clone());
            t.monitor_index = self.core.active_monitor_idx;
            t.crop = self.core.current_crop();
            t.preview_phys_size = [pw, ph];
            t.interval = self.core.config.refresh_interval();
            t.paused = self.minimized || self.core.paused;
            t.allow_capture = self.core.allow_capture;
        });
    }

    fn preview_fit_logical(&self) -> Rect {
        let Some(win) = &self.window else {
            return Rect::default();
        };
        let scale = win.scale_factor().max(0.5) as f32;
        let phys = win.inner_size();
        let log_w = phys.width as f32 / scale;
        let bar_h = self.core.status_bar_height();
        let prev_h = (phys.height as f32 / scale - bar_h).max(1.0);
        fit_aspect(
            Rect::new(0.0, 0.0, log_w, prev_h),
            self.core.active_aspect_ratio(),
        )
    }

    fn hit_chip_with_rect(&self, pos: Point) -> Option<(ChipKind, Rect)> {
        self.renderer
            .chip_hits
            .iter()
            .find(|(_, r)| r.contains(pos))
            .copied()
    }

    fn hit_chip(&self, pos: Point) -> Option<ChipKind> {
        self.hit_chip_with_rect(pos).map(|(k, _)| k)
    }

    fn update_cursor(&self) {
        let Some(win) = &self.window else {
            return;
        };
        if let Some(menu) = &self.menu {
            let over_clickable = menu.hovered_sub.is_some()
                || menu.hovered_main.is_some()
                || self.hovered_chip.is_some();
            win.set_cursor(if over_clickable {
                CursorIcon::Pointer
            } else {
                CursorIcon::Default
            });
            return;
        }
        let scale = win.scale_factor().max(0.5) as f32;
        let phys = win.inner_size();
        let log_w = phys.width as f32 / scale;
        let log_h = phys.height as f32 / scale;
        let cursor = if self.core.crop_mode || self.modifiers.shift_key() {
            CursorIcon::Crosshair
        } else if self.hovered_chip.is_some() {
            CursorIcon::Pointer
        } else if self.core.config.borderless {
            hit_test_resize_edge(
                self.cursor_pos,
                Rect::new(0.0, 0.0, log_w, log_h),
                RESIZE_BORDER,
            )
            .map(edge_to_cursor)
            .unwrap_or(CursorIcon::Default)
        } else {
            CursorIcon::Default
        };
        win.set_cursor(cursor);
    }

    fn handle_chip_click(&mut self, chip: ChipKind, chip_rect: Rect) {
        if let Some(sub_kind) = chip_popup_kind(chip) {
            let same_open = self
                .menu
                .as_ref()
                .is_some_and(|m| m.kind == MenuKind::Popup(sub_kind));
            self.menu = if same_open {
                None
            } else {
                Some(ContextMenuState::popup(
                    sub_kind,
                    chip_rect.x,
                    chip_rect.y - 2.0,
                ))
            };
            self.update_cursor();
            self.request_redraw();
            return;
        }

        self.menu = None;
        if let Some(action) = chip_action(chip) {
            let mut cmds = Vec::new();
            self.core.handle_action(action, &mut cmds);
            self.apply_commands(cmds);
        }
        self.update_cursor();
    }

    fn handle_menu_target(&mut self, target: MenuTarget) {
        match target {
            MenuTarget::Submenu(kind) => {
                if let Some(m) = &mut self.menu {
                    m.open_submenu = Some(kind);
                    m.hovered_sub = None;
                }
                self.request_redraw();
            }
            MenuTarget::Action(action) => {
                self.menu = None;
                let mut cmds = Vec::new();
                self.core.handle_action(action, &mut cmds);
                self.apply_commands(cmds);
                self.update_cursor();
            }
        }
    }

    fn redraw(&mut self) {
        let (Some(win), Some(surface)) = (&self.window, &mut self.surface) else {
            return;
        };
        let phys = win.inner_size();
        if phys.width == 0 || phys.height == 0 {
            return;
        }
        if (phys.width, phys.height) != self.surface_size {
            let (Some(nw), Some(nh)) = (NonZeroU32::new(phys.width), NonZeroU32::new(phys.height))
            else {
                return;
            };
            if surface.resize(nw, nh).is_err() {
                self.surface_size = (0, 0);
                return;
            }
            self.surface_size = (phys.width, phys.height);
        }
        let Ok(mut buf) = surface.buffer_mut() else {
            return;
        };
        let scale = win.scale_factor().max(0.5) as f32;
        self.renderer.render(
            &mut buf,
            phys.width,
            phys.height,
            scale,
            &self.core,
            self.latest_frame.as_ref(),
            self.is_dark,
            self.hover_near_bottom,
            self.hovered_chip,
            self.menu.as_mut(),
        );
        let _ = buf.present();
    }

    fn next_control_flow(&self) -> ControlFlow {
        if self.core.needs_toast_timer() || self.core.needs_aspect_snap_timer() {
            ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(50))
        } else if self.core.needs_config_save_timer() {
            ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(200))
        } else {
            ControlFlow::Wait
        }
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let init_size = self.core.initial_window_size();
        let mut attrs = WindowAttributes::default()
            .with_title(self.core.window_title())
            .with_decorations(!self.core.config.borderless)
            .with_min_inner_size(LogicalSize::new(
                MIN_WINDOW_SIZE.w as f64,
                MIN_WINDOW_SIZE.h as f64,
            ))
            .with_inner_size(LogicalSize::new(init_size.w as f64, init_size.h as f64));
        if let Some([px, py]) = self.core.config.window_pos {
            attrs = attrs.with_position(LogicalPosition::new(px as f64, py as f64));
        }
        if self.core.config.top_most {
            attrs = attrs.with_window_level(WindowLevel::AlwaysOnTop);
        }
        if let Some(icon) = load_window_icon() {
            attrs = attrs.with_window_icon(Some(icon));
        }

        let win = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create window"),
        );
        self.is_dark = win.theme().is_none_or(|t| t == Theme::Dark);
        platform::set_windows_dark_titlebar(&win, self.is_dark);
        platform::set_windows_exclude_from_capture(&win, !self.core.allow_capture);
        platform::apply_window_opacity(&win, self.core.config.opacity, false, true);
        self.last_opacity_key = Some((self.core.config.opacity.to_bits(), false));

        let context = softbuffer::Context::new(Arc::clone(&win))
            .expect("failed to create softbuffer context");
        let surface = softbuffer::Surface::new(&context, Arc::clone(&win))
            .expect("failed to create softbuffer surface");

        #[cfg(target_os = "macos")]
        let own_win_num = platform::macos_window_number(&win);
        #[cfg(not(target_os = "macos"))]
        let own_win_num = 0;

        let phys = win.inner_size();
        let initial_target = CaptureTarget {
            monitor_id: self.core.config.monitor_id,
            monitor_name: self.core.config.monitor_name.clone(),
            monitor_index: self.core.config.monitor_index,
            crop: self.core.current_crop(),
            preview_phys_size: [phys.width.max(1), phys.height.max(1)],
            interval: self.core.config.refresh_interval(),
            paused: false,
            refresh_monitors: true,
            allow_capture: self.core.allow_capture,
            own_window_number: own_win_num,
        };
        let proxy = self.proxy.clone();
        let worker = CaptureWorker::spawn(
            initial_target,
            self.core.config.wayland_restore_token.clone(),
            self.frame_pool.clone(),
            Arc::new(move |ev| {
                let _ = proxy.send_event(AppEvent::Capture(ev));
            }),
        );

        self.window = Some(win);
        self.context = Some(context);
        self.surface = Some(surface);
        self.surface_size = (0, 0);
        self.worker = Some(worker);
        self.request_redraw();
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        let AppEvent::Capture(ev) = event;
        let mut cmds = Vec::new();
        match ev {
            CaptureEvent::Monitors(mut mons) => {
                platform::macos_enrich_monitors(&mut mons);
                self.core.set_monitors(mons, &mut cmds);
                self.core.set_error(None, &mut cmds);
            }
            CaptureEvent::Frame(frame) => {
                // Drop stale in-flight frames from a previous orientation or monitor.
                if let Some(m) = self.core.active_monitor()
                    && (m.width != frame.source_size[0] || m.height != frame.source_size[1])
                {
                    self.frame_pool.recycle(frame.pixels);
                    return;
                }
                self.core.frame_size = frame.source_size;
                self.core.capture_backend = frame.backend;
                if let Some(w) = &self.worker {
                    self.core.actual_fps = w.actual_fps();
                }
                self.replace_latest_frame(Some(frame));
                self.core.set_error(None, &mut cmds);
                cmds.push(HostCommand::RedrawOverlay);
            }
            CaptureEvent::Error(err) => {
                self.core.set_error(err, &mut cmds);
            }
            CaptureEvent::RestoreToken(tok) => {
                self.core.config.wayland_restore_token = Some(tok);
                self.core.mark_dirty();
            }
        }
        self.apply_commands(cmds);
        event_loop.set_control_flow(self.next_control_flow());
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let mut cmds = Vec::new();
        if self.core.tick_toast() || self.core.needs_toast_timer() {
            cmds.push(HostCommand::RedrawOverlay);
        }
        self.core
            .maybe_snap_aspect_ratio(self.pointer_down, &mut cmds);
        self.core.maybe_save_config();
        if !cmds.is_empty() {
            self.apply_commands(cmds);
        }
        event_loop.set_control_flow(self.next_control_flow());
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.core.save_on_exit();
                event_loop.exit();
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
            }
            WindowEvent::ThemeChanged(theme) => {
                self.is_dark = theme == Theme::Dark;
                if let Some(w) = &self.window {
                    platform::set_windows_dark_titlebar(w, self.is_dark);
                }
                self.request_redraw();
            }
            WindowEvent::Focused(focused) => {
                let mut cmds = Vec::new();
                if !focused {
                    self.pointer_down = false;
                    if self.menu.take().is_some() {
                        cmds.push(HostCommand::RedrawOverlay);
                    }
                }
                self.core.on_focus_changed(focused, &mut cmds);
                self.apply_commands(cmds);
            }
            WindowEvent::CursorLeft { .. } => {
                let mut need_redraw = false;
                if self.hovered_chip.take().is_some() {
                    need_redraw = true;
                }
                if self.hover_near_bottom {
                    self.hover_near_bottom = false;
                    if self.core.config.borderless {
                        need_redraw = true;
                    }
                }
                if let Some(menu) = &mut self.menu
                    && (menu.hovered_main.take().is_some() || menu.hovered_sub.take().is_some())
                {
                    need_redraw = true;
                }
                if need_redraw {
                    self.request_redraw();
                }
            }
            WindowEvent::Resized(phys) => {
                let is_min = self
                    .window
                    .as_ref()
                    .is_some_and(|w| w.is_minimized().unwrap_or(false))
                    || phys.width == 0
                    || phys.height == 0;
                if self.surface_size != (0, 0) && (phys.width, phys.height) != self.surface_size {
                    self.menu = None;
                }
                if is_min != self.minimized {
                    self.minimized = is_min;
                    self.sync_capture_target();
                }
                let geom = self.window.as_ref().map(|w| {
                    let scale = w.scale_factor().max(0.5) as f32;
                    let is_max = w.is_maximized();
                    let pos = w
                        .outer_position()
                        .ok()
                        .map(|p| Point::new(p.x as f32 / scale, p.y as f32 / scale));
                    (scale, is_max, pos)
                });
                if let Some((scale, is_max, pos)) = geom {
                    let mut cmds = Vec::new();
                    self.core.on_window_geometry(
                        pos,
                        Size::new(phys.width as f32 / scale, phys.height as f32 / scale),
                        is_max || is_min,
                        &mut cmds,
                    );
                    self.apply_commands(cmds);
                    self.request_redraw();
                }
            }
            WindowEvent::Moved(pos) => {
                if let Some(w) = &self.window {
                    let scale = w.scale_factor().max(0.5) as f32;
                    let phys = w.inner_size();
                    let mut cmds = Vec::new();
                    self.core.on_window_geometry(
                        Some(Point::new(pos.x as f32 / scale, pos.y as f32 / scale)),
                        Size::new(phys.width as f32 / scale, phys.height as f32 / scale),
                        w.is_maximized() || self.minimized,
                        &mut cmds,
                    );
                    self.apply_commands(cmds);
                }
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.modifiers = mods.state();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if self.menu.is_some() {
                    if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
                        self.menu = None;
                        self.update_cursor();
                        self.request_redraw();
                    }
                    return;
                }

                if let Some(act) =
                    map_key_to_action(&event.logical_key, event.physical_key, self.modifiers)
                {
                    let mut cmds = Vec::new();
                    self.core.handle_action(act, &mut cmds);
                    self.apply_commands(cmds);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.menu.is_some() {
                    return;
                }
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 24.0,
                };
                if dy.abs() > 0.01 {
                    let step = if dy > 0.0 { -SCALE_STEP } else { SCALE_STEP };
                    let mut cmds = Vec::new();
                    self.core.adjust_scale(step, &mut cmds);
                    self.apply_commands(cmds);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (pos, log_h) = {
                    let Some(win) = &self.window else {
                        return;
                    };
                    let scale = win.scale_factor().max(0.5) as f32;
                    let pos = Point::new(position.x as f32 / scale, position.y as f32 / scale);
                    let log_h = win.inner_size().height as f32 / scale;
                    (pos, log_h)
                };
                self.cursor_pos = pos;
                let mut need_redraw = false;

                if let Some(menu) = &mut self.menu {
                    let prev_m = menu.hovered_main;
                    let prev_s = menu.hovered_sub;
                    let prev_open = menu.open_submenu;
                    menu.hovered_main = None;
                    menu.hovered_sub = None;

                    // Check submenu FIRST so overlapping submenus on narrow windows are
                    // never closed by main_hits underneath before the user can click them.
                    let in_sub = menu.sub_rect.is_some_and(|sr| sr.contains(pos));
                    if in_sub {
                        for (idx, (_, r)) in menu.sub_hits.iter().enumerate() {
                            if r.contains(pos) {
                                menu.hovered_sub = Some(idx);
                                break;
                            }
                        }
                        if let Some(open_k) = menu.open_submenu {
                            menu.hovered_main = menu.main_hits.iter().position(
                                |(t, _)| matches!(t, MenuTarget::Submenu(k) if *k == open_k),
                            );
                        }
                    } else {
                        let mut open_sub = menu.open_submenu;
                        for (idx, (target, r)) in menu.main_hits.iter().enumerate() {
                            if r.contains(pos) {
                                menu.hovered_main = Some(idx);
                                if menu.kind == MenuKind::Full {
                                    open_sub = match target {
                                        MenuTarget::Submenu(k) => Some(*k),
                                        MenuTarget::Action(_) => None,
                                    };
                                }
                                break;
                            }
                        }
                        menu.open_submenu = open_sub;
                    }

                    if menu.open_submenu != prev_open
                        || menu.hovered_main != prev_m
                        || menu.hovered_sub != prev_s
                    {
                        need_redraw = true;
                    }
                } else {
                    if self.core.crop_drag_start.is_some() {
                        let fit = self.preview_fit_logical();
                        self.core.crop_drag_current = Some(clamp_point(pos, fit));
                        need_redraw = true;
                    }
                    let near = pos.y > log_h - 44.0;
                    if near != self.hover_near_bottom {
                        self.hover_near_bottom = near;
                        if self.core.config.borderless {
                            need_redraw = true;
                        }
                    }
                }

                let chip = self.hit_chip(pos);
                if chip != self.hovered_chip {
                    self.hovered_chip = chip;
                    need_redraw = true;
                }
                self.update_cursor();
                if need_redraw {
                    self.request_redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pos = self.cursor_pos;
                if button == MouseButton::Right && state == ElementState::Released {
                    // Right-click anywhere (preview or status bar) opens the full context menu.
                    self.menu = Some(ContextMenuState::full(pos.x, pos.y));
                    self.update_cursor();
                    self.request_redraw();
                    return;
                }

                if button == MouseButton::Left && state == ElementState::Pressed {
                    self.pointer_down = true;
                    // Context / popup menu click handling (submenu takes precedence).
                    if let Some(menu) = self.menu.clone() {
                        match hit_test_menu_click(&menu, pos) {
                            MenuClickHit::Target(target) => {
                                self.handle_menu_target(target);
                                return;
                            }
                            MenuClickHit::InsideNonClickable => {
                                // Clicking a separator or disabled item keeps the menu open
                                // and never leaks through to an occluded main-menu row.
                                return;
                            }
                            MenuClickHit::Outside => {}
                        }
                        if let Some((chip, chip_rect)) = self.hit_chip_with_rect(pos) {
                            self.handle_chip_click(chip, chip_rect);
                            return;
                        }
                        self.menu = None;
                        self.update_cursor();
                        self.request_redraw();
                        return;
                    }

                    // Status bar chip clicks.
                    if let Some((chip, chip_rect)) = self.hit_chip_with_rect(pos) {
                        self.handle_chip_click(chip, chip_rect);
                        return;
                    }

                    // Double-click in preview area resets crop.
                    let now = Instant::now();
                    let is_dbl = self
                        .last_click_time
                        .is_some_and(|t| now.duration_since(t) < Duration::from_millis(320));
                    self.last_click_time = Some(now);
                    if is_dbl
                        && self.core.is_cropped()
                        && !self.core.crop_mode
                        && !self.modifiers.shift_key()
                    {
                        let mut cmds = Vec::new();
                        self.core.reset_crop(&mut cmds);
                        self.apply_commands(cmds);
                        return;
                    }

                    // Crop selection start.
                    if self.core.crop_mode || self.modifiers.shift_key() {
                        let fit = self.preview_fit_logical();
                        let p = clamp_point(pos, fit);
                        self.core.crop_drag_start = Some(p);
                        self.core.crop_drag_current = Some(p);
                        self.request_redraw();
                        return;
                    }

                    // Borderless PiP drag / edge resize.
                    // OS modal drag loops swallow MouseButton::Left release, so clear
                    // `pointer_down` immediately to keep aspect snapping and idle sleep working.
                    if self.core.config.borderless
                        && let Some(w) = &self.window
                    {
                        self.pointer_down = false;
                        let scale = w.scale_factor().max(0.5) as f32;
                        let phys = w.inner_size();
                        let bounds = Rect::new(
                            0.0,
                            0.0,
                            phys.width as f32 / scale,
                            phys.height as f32 / scale,
                        );
                        if let Some(edge) = hit_test_resize_edge(pos, bounds, RESIZE_BORDER) {
                            let _ = w.drag_resize_window(edge_to_resize_dir(edge));
                        } else {
                            let _ = w.drag_window();
                        }
                    }
                } else if button == MouseButton::Left && state == ElementState::Released {
                    self.pointer_down = false;
                    if let (Some(a), Some(b)) =
                        (self.core.crop_drag_start, self.core.crop_drag_current)
                    {
                        let fit = self.preview_fit_logical();
                        let mut cmds = Vec::new();
                        self.core.finish_crop_selection(fit, a, b, &mut cmds);
                        self.apply_commands(cmds);
                    }
                }
            }
            _ => {}
        }
        event_loop.set_control_flow(self.next_control_flow());
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.core.save_on_exit();
    }
}

pub fn run(config: AppConfig, session_no_save: bool, allow_capture: bool) -> Result<(), String> {
    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .map_err(|e| format!("EventLoop build failed: {e}"))?;
    let proxy = event_loop.create_proxy();
    let mut app = App::new(config, session_no_save, allow_capture, proxy);
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("EventLoop error: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_handles_fps_size_monitor_opacity_and_altgr() {
        let none = ModifiersState::empty();
        assert_eq!(
            map_key_to_action(
                &Key::Named(NamedKey::ArrowUp),
                PhysicalKey::Code(KeyCode::ArrowUp),
                none
            ),
            Some(AppAction::FasterRate)
        );
        assert_eq!(
            map_key_to_action(
                &Key::Named(NamedKey::ArrowDown),
                PhysicalKey::Code(KeyCode::ArrowDown),
                none
            ),
            Some(AppAction::SlowerRate)
        );
        assert_eq!(
            map_key_to_action(
                &Key::Named(NamedKey::PageUp),
                PhysicalKey::Code(KeyCode::PageUp),
                none
            ),
            Some(AppAction::FasterRate)
        );
        assert_eq!(
            map_key_to_action(
                &Key::Named(NamedKey::PageDown),
                PhysicalKey::Code(KeyCode::PageDown),
                none
            ),
            Some(AppAction::SlowerRate)
        );
        assert_eq!(
            map_key_to_action(
                &Key::Named(NamedKey::Space),
                PhysicalKey::Code(KeyCode::Space),
                none
            ),
            Some(AppAction::TogglePause)
        );
        assert_eq!(
            map_key_to_action(
                &Key::Character("+".into()),
                PhysicalKey::Code(KeyCode::Equal),
                none
            ),
            Some(AppAction::ScaleUp)
        );
        assert_eq!(
            map_key_to_action(
                &Key::Character("=".into()),
                PhysicalKey::Code(KeyCode::Equal),
                none
            ),
            Some(AppAction::ScaleUp)
        );
        assert_eq!(
            map_key_to_action(
                &Key::Character("-".into()),
                PhysicalKey::Code(KeyCode::Minus),
                none
            ),
            Some(AppAction::ScaleDown)
        );
        assert_eq!(
            map_key_to_action(
                &Key::Character("0".into()),
                PhysicalKey::Code(KeyCode::Digit0),
                none
            ),
            Some(AppAction::ResetScale)
        );
        assert_eq!(
            map_key_to_action(
                &Key::Character("3".into()),
                PhysicalKey::Code(KeyCode::Digit3),
                none
            ),
            Some(AppAction::SelectMonitor(2))
        );
        assert_eq!(
            map_key_to_action(
                &Key::Character(",".into()),
                PhysicalKey::Code(KeyCode::Comma),
                none
            ),
            Some(AppAction::DecreaseOpacity)
        );
        assert_eq!(
            map_key_to_action(
                &Key::Character(".".into()),
                PhysicalKey::Code(KeyCode::Period),
                none
            ),
            Some(AppAction::IncreaseOpacity)
        );

        // macOS Option+5 -> `[` (ALT modifier set)
        let mac_opt = ModifiersState::ALT;
        assert_eq!(
            map_key_to_action(
                &Key::Character("[".into()),
                PhysicalKey::Code(KeyCode::Digit5),
                mac_opt
            ),
            Some(AppAction::DecreaseOpacity)
        );
        // Windows AltGr+9 -> `]` (CONTROL + ALT set)
        let win_altgr = ModifiersState::CONTROL | ModifiersState::ALT;
        assert_eq!(
            map_key_to_action(
                &Key::Character("]".into()),
                PhysicalKey::Code(KeyCode::Digit9),
                win_altgr
            ),
            Some(AppAction::IncreaseOpacity)
        );
        // Plain Ctrl+[ must NOT trigger opacity shortcut
        assert_eq!(
            map_key_to_action(
                &Key::Character("[".into()),
                PhysicalKey::Code(KeyCode::BracketLeft),
                ModifiersState::CONTROL
            ),
            None
        );
        // Cmd/Ctrl+Shift+R resets settings
        let reset_mods = ModifiersState::SUPER | ModifiersState::SHIFT;
        assert_eq!(
            map_key_to_action(
                &Key::Character("R".into()),
                PhysicalKey::Code(KeyCode::KeyR),
                reset_mods
            ),
            Some(AppAction::ResetSettings)
        );
        // Modified arrows must not hijack OS/WM shortcuts (e.g. Ctrl+Right Spaces, Alt+Up)
        assert_eq!(
            map_key_to_action(
                &Key::Named(NamedKey::ArrowRight),
                PhysicalKey::Code(KeyCode::ArrowRight),
                ModifiersState::CONTROL
            ),
            None
        );
        assert_eq!(
            map_key_to_action(
                &Key::Named(NamedKey::ArrowUp),
                PhysicalKey::Code(KeyCode::ArrowUp),
                ModifiersState::ALT
            ),
            None
        );
    }
}
