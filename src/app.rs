use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{
    CursorIcon, Icon, ResizeDirection, Theme, Window, WindowAttributes, WindowId, WindowLevel,
};

use crate::capture::{CaptureEvent, CaptureTarget, CaptureWorker, CapturedFrame};
use crate::config::{AppConfig, MAX_OPACITY, SCALE_STEP};
use crate::platform;
use crate::renderer::{ChipKind, ContextMenuState, MenuAction, UiRenderer};
use crate::state::{
    CoreState, HostCommand, MIN_WINDOW_SIZE, Point, RELEASES_URL, RESIZE_BORDER, Rect, ResizeEdge,
    STATUS_BAR_HEIGHT, ShortcutAction, Size, clamp_point, fit_aspect, hit_test_resize_edge,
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

struct App {
    core: CoreState,
    proxy: EventLoopProxy<AppEvent>,
    window: Option<Arc<Window>>,
    context: Option<softbuffer::Context<Arc<Window>>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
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
    dirty: bool,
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
            window: None,
            context: None,
            surface: None,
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
            dirty: true,
            last_opacity_key: None,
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
            self.dirty = true;
            if let Some(w) = &self.window {
                w.request_redraw();
            }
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
            t.paused = self.minimized;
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

    fn hit_chip(&self, pos: Point) -> Option<ChipKind> {
        self.renderer
            .chip_hits
            .iter()
            .find(|(_, r)| r.contains(pos))
            .map(|(k, _)| *k)
    }

    fn handle_menu_action(&mut self, action: MenuAction) {
        let mut cmds = Vec::new();
        match action {
            MenuAction::Submenu(kind) => {
                if let Some(m) = &mut self.menu {
                    m.open_submenu = Some(kind);
                    m.hovered_sub = None;
                }
                self.dirty = true;
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
                return;
            }
            MenuAction::SelectMonitor(idx) => self.core.select_monitor(idx, &mut cmds),
            MenuAction::RefreshMonitors => {
                self.core
                    .handle_action(ShortcutAction::RefreshMonitors, &mut cmds);
            }
            MenuAction::SetRate(idx) => self.core.set_refresh_index(idx, &mut cmds),
            MenuAction::ScaleUp => self.core.adjust_scale(-SCALE_STEP, &mut cmds),
            MenuAction::ScaleDown => self.core.adjust_scale(SCALE_STEP, &mut cmds),
            MenuAction::SetScaleTenths(t) => self.core.set_scale(t as f32 / 10.0, &mut cmds),
            MenuAction::ToggleCropMode => self.core.toggle_crop_mode(&mut cmds),
            MenuAction::ResetCrop => self.core.reset_crop(&mut cmds),
            MenuAction::ToggleTopMost => self.core.toggle_top_most(&mut cmds),
            MenuAction::ToggleBorderless => self.core.toggle_borderless(&mut cmds),
            MenuAction::ToggleAspectLock => self.core.toggle_aspect_lock(&mut cmds),
            MenuAction::ToggleClickThrough => {
                self.core
                    .set_click_through(!self.core.click_through, &mut cmds);
            }
            MenuAction::SetOpacityPct(pct) => {
                self.core.set_opacity(pct as f32 / 100.0, &mut cmds);
            }
            MenuAction::ToggleSave => {
                self.core
                    .set_save_settings(!self.core.can_save(), &mut cmds);
            }
            MenuAction::ResetSettings => self.core.reset_settings(&mut cmds),
            MenuAction::ShowHelp => self.core.set_show_help(true, &mut cmds),
        }
        self.menu = None;
        self.apply_commands(cmds);
    }

    fn redraw(&mut self) {
        let (Some(win), Some(surface)) = (&self.window, &mut self.surface) else {
            return;
        };
        let phys = win.inner_size();
        if phys.width == 0 || phys.height == 0 {
            return;
        }
        if let (Some(nw), Some(nh)) = (NonZeroU32::new(phys.width), NonZeroU32::new(phys.height))
            && surface.resize(nw, nh).is_err()
        {
            return;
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
        self.dirty = false;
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
            Arc::new(move |ev| {
                let _ = proxy.send_event(AppEvent::Capture(ev));
            }),
        );

        self.window = Some(win);
        self.context = Some(context);
        self.surface = Some(surface);
        self.worker = Some(worker);
        self.dirty = true;
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        let AppEvent::Capture(ev) = event;
        let mut cmds = Vec::new();
        match ev {
            CaptureEvent::Monitors(mons) => {
                self.core.set_monitors(mons, &mut cmds);
                self.core.set_error(None, &mut cmds);
            }
            CaptureEvent::Frame(frame) => {
                self.core.frame_size = frame.source_size;
                self.core.capture_backend = frame.backend;
                if let Some(w) = &self.worker {
                    self.core.actual_fps = w.actual_fps();
                }
                self.latest_frame = Some(frame);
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
                self.dirty = true;
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::Focused(focused) => {
                let mut cmds = Vec::new();
                self.core.on_focus_changed(focused, &mut cmds);
                self.apply_commands(cmds);
            }
            WindowEvent::Resized(phys) => {
                let is_min = self
                    .window
                    .as_ref()
                    .is_some_and(|w| w.is_minimized().unwrap_or(false))
                    || phys.width == 0
                    || phys.height == 0;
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
                    self.dirty = true;
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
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
                let cmd_or_ctrl = self.modifiers.super_key() || self.modifiers.control_key();
                let alt = self.modifiers.alt_key();
                let shift = self.modifiers.shift_key();
                let action = match &event.logical_key {
                    Key::Named(NamedKey::Escape) => {
                        if self.menu.is_some() {
                            self.menu = None;
                            self.dirty = true;
                            if let Some(w) = &self.window {
                                w.request_redraw();
                            }
                            return;
                        }
                        Some(ShortcutAction::Escape)
                    }
                    Key::Named(NamedKey::ArrowRight) => Some(ShortcutAction::NextMonitor),
                    Key::Named(NamedKey::ArrowLeft) => Some(ShortcutAction::PrevMonitor),
                    Key::Named(NamedKey::ArrowUp) => Some(ShortcutAction::ScaleUp),
                    Key::Named(NamedKey::ArrowDown) => Some(ShortcutAction::ScaleDown),
                    Key::Named(NamedKey::PageUp) => Some(ShortcutAction::SlowerRate),
                    Key::Named(NamedKey::PageDown) => Some(ShortcutAction::FasterRate),
                    Key::Character(s) => {
                        let lower = s.to_ascii_lowercase();
                        if cmd_or_ctrl && shift && lower == "r" {
                            Some(ShortcutAction::ResetSettings)
                        } else if !cmd_or_ctrl && !alt {
                            match lower.as_str() {
                                "t" => Some(ShortcutAction::ToggleTopMost),
                                "b" => Some(ShortcutAction::ToggleBorderless),
                                "a" => Some(ShortcutAction::ToggleAspectLock),
                                "x" => Some(ShortcutAction::ToggleClickThrough),
                                "c" => Some(ShortcutAction::ToggleCropMode),
                                "r" if !shift => Some(ShortcutAction::RefreshMonitors),
                                "h" | "?" => Some(ShortcutAction::ToggleHelp),
                                "[" => Some(ShortcutAction::DecreaseOpacity),
                                "]" => Some(ShortcutAction::IncreaseOpacity),
                                _ => None,
                            }
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(act) = action {
                    let mut cmds = Vec::new();
                    self.core.handle_action(act, &mut cmds);
                    self.apply_commands(cmds);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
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
                let Some(win) = &self.window else {
                    return;
                };
                let scale = win.scale_factor().max(0.5) as f32;
                let pos = Point::new(position.x as f32 / scale, position.y as f32 / scale);
                self.cursor_pos = pos;
                let phys = win.inner_size();
                let log_w = phys.width as f32 / scale;
                let log_h = phys.height as f32 / scale;
                let mut need_redraw = false;

                if let Some(menu) = &mut self.menu {
                    let prev_m = menu.hovered_main;
                    let prev_s = menu.hovered_sub;
                    menu.hovered_main = None;
                    menu.hovered_sub = None;
                    let mut open_sub = menu.open_submenu;
                    for (idx, (act, r)) in menu.main_hits.iter().enumerate() {
                        if r.contains(pos) {
                            menu.hovered_main = Some(idx);
                            if let MenuAction::Submenu(k) = act {
                                open_sub = Some(*k);
                            } else {
                                open_sub = None;
                            }
                            break;
                        }
                    }
                    if let Some(sr) = menu.sub_rect
                        && sr.contains(pos)
                    {
                        for (idx, (_, r)) in menu.sub_hits.iter().enumerate() {
                            if r.contains(pos) {
                                menu.hovered_sub = Some(idx);
                                break;
                            }
                        }
                    }
                    if menu.open_submenu != open_sub {
                        menu.open_submenu = open_sub;
                        need_redraw = true;
                    }
                    if menu.hovered_main != prev_m || menu.hovered_sub != prev_s {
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
                    let chip = self.hit_chip(pos);
                    if chip != self.hovered_chip {
                        self.hovered_chip = chip;
                        need_redraw = true;
                    }
                    // Cursor icon
                    let cursor = if self.core.crop_mode || self.modifiers.shift_key() {
                        CursorIcon::Crosshair
                    } else if chip.is_some() {
                        CursorIcon::Pointer
                    } else if self.core.config.borderless {
                        hit_test_resize_edge(pos, Rect::new(0.0, 0.0, log_w, log_h), RESIZE_BORDER)
                            .map(edge_to_cursor)
                            .unwrap_or(CursorIcon::Default)
                    } else {
                        CursorIcon::Default
                    };
                    win.set_cursor(cursor);
                }

                if need_redraw {
                    self.dirty = true;
                    win.request_redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let pos = self.cursor_pos;
                if button == MouseButton::Right && state == ElementState::Released {
                    if self.menu.is_none()
                        && let Some(chip) = self.hit_chip(pos)
                    {
                        let mut cmds = Vec::new();
                        match chip {
                            ChipKind::Screen => self.core.cycle_monitor(-1, &mut cmds),
                            ChipKind::Scale => self.core.adjust_scale(SCALE_STEP, &mut cmds),
                            ChipKind::Rate => self.core.cycle_refresh_rate(1, &mut cmds),
                            _ => return,
                        }
                        self.apply_commands(cmds);
                        return;
                    }
                    self.menu = Some(ContextMenuState::new(pos.x, pos.y));
                    self.dirty = true;
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                    return;
                }

                if button == MouseButton::Left && state == ElementState::Pressed {
                    self.pointer_down = true;
                    // Context menu click handling.
                    if let Some(menu) = self.menu.clone() {
                        if let Some((act, _)) = menu.sub_hits.iter().find(|(_, r)| r.contains(pos))
                        {
                            self.handle_menu_action(act.clone());
                            return;
                        }
                        if let Some((act, _)) = menu.main_hits.iter().find(|(_, r)| r.contains(pos))
                        {
                            self.handle_menu_action(act.clone());
                            return;
                        }
                        self.menu = None;
                        self.dirty = true;
                        if let Some(w) = &self.window {
                            w.request_redraw();
                        }
                        return;
                    }

                    // Status bar chip clicks.
                    if let Some(chip) = self.hit_chip(pos) {
                        let mut cmds = Vec::new();
                        match chip {
                            ChipKind::Screen => self.core.cycle_monitor(1, &mut cmds),
                            ChipKind::Scale => self.core.adjust_scale(-SCALE_STEP, &mut cmds),
                            ChipKind::Rate => self.core.cycle_refresh_rate(-1, &mut cmds),
                            ChipKind::Cropped => self.core.reset_crop(&mut cmds),
                            ChipKind::TopMost => self.core.toggle_top_most(&mut cmds),
                            ChipKind::Aspect => self.core.toggle_aspect_lock(&mut cmds),
                            ChipKind::Opacity => self.core.set_opacity(MAX_OPACITY, &mut cmds),
                            ChipKind::Version => cmds.push(HostCommand::OpenUrl(RELEASES_URL)),
                            ChipKind::Help => self.core.toggle_help(&mut cmds),
                        }
                        self.apply_commands(cmds);
                        return;
                    }

                    // Double-click resets crop.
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
                        self.dirty = true;
                        if let Some(w) = &self.window {
                            w.request_redraw();
                        }
                        return;
                    }

                    // Borderless PiP drag / edge resize.
                    if self.core.config.borderless
                        && let Some(w) = &self.window
                    {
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
