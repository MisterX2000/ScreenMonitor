use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Stroke, StrokeKind, Vec2};

use crate::capture::{CaptureWorker, MonitorInfo};
use crate::config::{
    format_rate, AppConfig, MAX_OPACITY, MAX_SCALE, MIN_OPACITY, MIN_SCALE, OPACITY_STEP,
    REFRESH_INTERVALS_MS, SCALE_STEP,
};
use crate::crop::CropRect;

const STATUS_BAR_HEIGHT: f32 = 24.0;
const RESIZE_BORDER: f32 = 6.0;
const TOAST_DURATION: Duration = Duration::from_secs(3);
const CONFIG_DEBOUNCE: Duration = Duration::from_millis(500);
const MIN_WINDOW_SIZE: Vec2 = Vec2::new(160.0, 100.0);
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_URL: &str = "https://github.com/MisterX2000/ScreenMonitor/releases";

struct ThemePalette {
    bar_bg: Color32,
    bar_border: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
    preview_bg: Color32,
    help_bg: Color32,
    help_key: Color32,
    help_hint: Color32,
}

impl ThemePalette {
    fn from_theme(is_dark: bool, opacity: f32) -> Self {
        let text_alpha = (opacity.max(0.35) * 255.0).round() as u8;
        let bg_alpha = (opacity * 255.0).round() as u8;
        if is_dark {
            Self {
                bar_bg: Color32::from_rgba_unmultiplied(
                    20,
                    20,
                    26,
                    (opacity * 235.0).round() as u8,
                ),
                bar_border: Color32::from_rgba_unmultiplied(
                    255,
                    255,
                    255,
                    (opacity * 28.0).round() as u8,
                ),
                text: Color32::from_rgba_unmultiplied(225, 228, 235, text_alpha),
                muted: Color32::from_rgba_unmultiplied(150, 158, 172, text_alpha),
                accent: Color32::from_rgba_unmultiplied(110, 190, 255, text_alpha),
                preview_bg: Color32::from_rgba_unmultiplied(10, 10, 14, bg_alpha),
                help_bg: Color32::from_rgba_unmultiplied(18, 20, 26, 238),
                help_key: Color32::from_rgb(130, 200, 255),
                help_hint: Color32::from_gray(165),
            }
        } else {
            Self {
                bar_bg: Color32::from_rgba_unmultiplied(
                    242,
                    243,
                    247,
                    (opacity * 242.0).round() as u8,
                ),
                bar_border: Color32::from_rgba_unmultiplied(
                    0,
                    0,
                    0,
                    (opacity * 28.0).round() as u8,
                ),
                text: Color32::from_rgba_unmultiplied(32, 36, 44, text_alpha),
                muted: Color32::from_rgba_unmultiplied(108, 116, 130, text_alpha),
                accent: Color32::from_rgba_unmultiplied(10, 102, 210, text_alpha),
                preview_bg: Color32::from_rgba_unmultiplied(232, 234, 240, bg_alpha),
                help_bg: Color32::from_rgba_unmultiplied(248, 249, 252, 244),
                help_key: Color32::from_rgb(10, 102, 210),
                help_hint: Color32::from_gray(110),
            }
        }
    }
}

pub struct ScreenMonitorApp {
    config: AppConfig,
    session_no_save: bool,
    config_dirty_since: Option<Instant>,
    suppress_geometry_dirty: bool,
    worker: CaptureWorker,
    monitors: Vec<MonitorInfo>,
    active_monitor_idx: usize,
    texture: Option<egui::TextureHandle>,
    frame_size: [u32; 2],
    last_error: Option<String>,
    actual_fps: f32,
    toast: Option<(String, Instant)>,
    show_help: bool,
    click_through: bool,
    click_through_armed: bool,
    crop_mode: bool,
    crop_drag_start: Option<Pos2>,
    crop_drag_current: Option<Pos2>,
    last_window_rect: Option<(Option<Pos2>, Vec2)>,
    did_initial_title: bool,
    #[cfg(target_os = "macos")]
    last_applied_macos_opacity: Option<f32>,
}

impl ScreenMonitorApp {
    pub fn new(cc: &eframe::CreationContext<'_>, config: AppConfig, session_no_save: bool) -> Self {
        let worker = CaptureWorker::spawn(
            cc.egui_ctx.clone(),
            config.monitor_id,
            config.monitor_name.clone(),
            config.monitor_index,
            config.refresh_interval_ms(),
        );

        let active_monitor_idx = config.monitor_index;
        Self {
            config,
            session_no_save,
            config_dirty_since: None,
            suppress_geometry_dirty: true,
            worker,
            monitors: Vec::new(),
            active_monitor_idx,
            texture: None,
            frame_size: [1920, 1080],
            last_error: None,
            actual_fps: 0.0,
            toast: None,
            show_help: false,
            click_through: false,
            click_through_armed: false,
            crop_mode: false,
            crop_drag_start: None,
            crop_drag_current: None,
            last_window_rect: None,
            did_initial_title: false,
            #[cfg(target_os = "macos")]
            last_applied_macos_opacity: None,
        }
    }

    fn can_save(&self) -> bool {
        self.config.save_settings && !self.session_no_save
    }

    /// Alpha applied to egui content. On macOS, native `NSWindow::setAlphaValue` fades the
    /// entire window cleanly while keeping the standard title bar and border intact.
    fn render_opacity(&self) -> f32 {
        #[cfg(target_os = "macos")]
        {
            1.0
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.config.opacity
        }
    }

    #[cfg(target_os = "macos")]
    fn sync_macos_opacity(&mut self, frame: &eframe::Frame) {
        if self.last_applied_macos_opacity == Some(self.config.opacity) {
            return;
        }
        use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
        if let Ok(handle) = frame.window_handle() {
            if let RawWindowHandle::AppKit(appkit) = handle.as_raw() {
                let ns_view_ptr = appkit.ns_view.as_ptr().cast::<objc2_app_kit::NSView>();
                if !ns_view_ptr.is_null() {
                    // SAFETY: We run on the AppKit main thread and the view pointer is owned
                    // by the active winit window for the duration of the frame.
                    let ns_window = unsafe { ns_view_ptr.as_ref() }.and_then(|v| v.window());
                    if let Some(window) = ns_window {
                        window.setAlphaValue(self.config.opacity as f64);
                        self.last_applied_macos_opacity = Some(self.config.opacity);
                    }
                }
            }
        }
    }

    fn set_save_settings(&mut self, ctx: &egui::Context, enabled: bool) {
        self.config.save_settings = enabled;
        if enabled {
            self.session_no_save = false;
            self.config.save();
            self.config_dirty_since = None;
            self.show_toast(ctx, "Settings saving enabled");
        } else {
            self.config_dirty_since = None;
            if !self.session_no_save {
                AppConfig::save_disabled_marker();
            }
            self.show_toast(
                ctx,
                "Settings saving disabled (future launches start fresh)",
            );
        }
    }

    fn reset_settings(&mut self, ctx: &egui::Context) {
        AppConfig::delete_file();
        self.config = AppConfig::default();
        self.config_dirty_since = None;
        self.suppress_geometry_dirty = true;
        self.last_window_rect = None;
        self.crop_mode = false;
        self.crop_drag_start = None;
        self.crop_drag_current = None;

        if self.click_through {
            self.click_through = false;
            self.click_through_armed = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(false));
        }

        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
            egui::WindowLevel::Normal,
        ));
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));

        if let Some(first) = self.monitors.first() {
            self.active_monitor_idx = 0;
            self.worker
                .set_monitor(0, Some(first.id), Some(first.name.clone()));
        } else {
            self.active_monitor_idx = 0;
        }
        self.worker
            .set_interval_ms(self.config.refresh_interval_ms());

        #[cfg(target_os = "macos")]
        {
            self.last_applied_macos_opacity = None;
        }

        self.apply_scale_resize(ctx);
        self.update_title(ctx);
        self.show_toast(ctx, "Settings reset to defaults");
    }

    fn current_crop(&self) -> CropRect {
        self.config.crop.unwrap_or_else(CropRect::full)
    }

    fn is_cropped(&self) -> bool {
        self.config.crop.is_some_and(|c| !c.is_full())
    }

    fn mark_dirty(&mut self) {
        if self.can_save() {
            self.config_dirty_since = Some(Instant::now());
        }
    }

    fn maybe_save_config(&mut self) {
        if !self.can_save() {
            self.config_dirty_since = None;
            return;
        }
        if let Some(since) = self.config_dirty_since {
            if since.elapsed() >= CONFIG_DEBOUNCE {
                self.config.save();
                self.config_dirty_since = None;
            }
        }
    }

    fn show_toast(&mut self, ctx: &egui::Context, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now()));
        ctx.request_repaint();
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let idx = self.active_monitor_idx + 1;
        let suffix = if self.is_cropped() { " (Cropped)" } else { "" };
        let title = format!("ScreenMonitor - {idx}{suffix}");
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        self.did_initial_title = true;
    }

    fn active_dimensions(&self) -> (u32, u32) {
        if let Some(m) = self.monitors.get(self.active_monitor_idx) {
            if m.width > 0 && m.height > 0 {
                return (m.width, m.height);
            }
        }
        (self.frame_size[0].max(1), self.frame_size[1].max(1))
    }

    fn apply_scale_resize(&mut self, ctx: &egui::Context) {
        let (raw_w, raw_h) = self.active_dimensions();
        let crop = self.current_crop();
        let (eff_w, eff_h) = crop.pixel_size(raw_w, raw_h);
        let bar_h = if self.config.borderless {
            0.0
        } else {
            STATUS_BAR_HEIGHT
        };
        let target_w = (eff_w / self.config.scale).max(MIN_WINDOW_SIZE.x);
        let target_h = (eff_h / self.config.scale + bar_h).max(MIN_WINDOW_SIZE.y);
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
            target_w, target_h,
        )));
    }

    fn select_monitor(&mut self, ctx: &egui::Context, new_idx: usize) {
        if self.monitors.is_empty() {
            return;
        }
        let idx = new_idx % self.monitors.len();
        let info = self.monitors[idx].clone();
        self.active_monitor_idx = idx;
        self.config.monitor_index = idx;
        self.config.monitor_id = Some(info.id);
        self.config.monitor_name = Some(info.name.clone());
        self.config.crop = None;
        self.crop_mode = false;
        self.crop_drag_start = None;
        self.crop_drag_current = None;
        self.worker
            .set_monitor(idx, Some(info.id), Some(info.name.clone()));
        self.apply_scale_resize(ctx);
        self.update_title(ctx);
        self.mark_dirty();
        self.show_toast(
            ctx,
            format!("Screen {}/{}: {}", idx + 1, self.monitors.len(), info.name),
        );
    }

    fn cycle_monitor(&mut self, ctx: &egui::Context, delta: isize) {
        let len = self.monitors.len();
        if len <= 1 {
            return;
        }
        let next = (self.active_monitor_idx as isize + delta).rem_euclid(len as isize) as usize;
        self.select_monitor(ctx, next);
    }

    fn adjust_scale(&mut self, ctx: &egui::Context, delta: f32) {
        // Note: smaller scale divisor = larger window (matching original app semantics).
        let next = ((self.config.scale + delta) * 2.0).round() / 2.0;
        let clamped = next.clamp(MIN_SCALE, MAX_SCALE);
        if (clamped - self.config.scale).abs() > f32::EPSILON {
            self.config.scale = clamped;
            self.apply_scale_resize(ctx);
            self.mark_dirty();
            self.show_toast(ctx, format!("Scale: {:.1}", clamped));
        }
    }

    fn set_refresh_index(&mut self, ctx: &egui::Context, index: usize) {
        let clamped = index.min(REFRESH_INTERVALS_MS.len().saturating_sub(1));
        if clamped != self.config.refresh_index {
            self.config.refresh_index = clamped;
            let ms = self.config.refresh_interval_ms();
            self.worker.set_interval_ms(ms);
            self.mark_dirty();
            self.show_toast(ctx, format!("Rate: {}", format_rate(ms)));
        }
    }

    fn cycle_refresh_rate(&mut self, ctx: &egui::Context, delta: isize) {
        let max_idx = REFRESH_INTERVALS_MS.len().saturating_sub(1) as isize;
        let next = (self.config.refresh_index as isize + delta).clamp(0, max_idx) as usize;
        self.set_refresh_index(ctx, next);
    }

    fn toggle_top_most(&mut self, ctx: &egui::Context) {
        self.set_top_most(ctx, !self.config.top_most);
    }

    fn set_top_most(&mut self, ctx: &egui::Context, enabled: bool) {
        self.config.top_most = enabled;
        let level = if enabled {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
        self.mark_dirty();
        self.show_toast(ctx, if enabled { "TopMost ON" } else { "TopMost OFF" });
    }

    fn toggle_borderless(&mut self, ctx: &egui::Context) {
        self.config.borderless = !self.config.borderless;
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!self.config.borderless));
        self.apply_scale_resize(ctx);
        self.mark_dirty();
        self.show_toast(
            ctx,
            if self.config.borderless {
                "Borderless PiP ON (drag to move, B to exit)"
            } else {
                "Borderless PiP OFF"
            },
        );
    }

    fn set_click_through(&mut self, ctx: &egui::Context, enabled: bool) {
        self.click_through = enabled;
        self.click_through_armed = false;
        if enabled && !self.config.top_most {
            self.config.top_most = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::AlwaysOnTop,
            ));
            self.mark_dirty();
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(enabled));
        self.show_toast(
            ctx,
            if enabled {
                "Click-through ON — Alt/Cmd+Tab or click taskbar icon to exit"
            } else {
                "Click-through OFF"
            },
        );
    }

    fn set_opacity(&mut self, ctx: &egui::Context, opacity: f32) {
        let clamped = opacity.clamp(MIN_OPACITY, MAX_OPACITY);
        if (clamped - self.config.opacity).abs() > 0.001 {
            self.config.opacity = clamped;
            self.mark_dirty();
            self.show_toast(
                ctx,
                format!("Opacity: {}%", (clamped * 100.0).round() as u32),
            );
        }
    }

    fn reset_crop(&mut self, ctx: &egui::Context) {
        if self.is_cropped() || self.crop_mode {
            self.config.crop = None;
            self.crop_mode = false;
            self.crop_drag_start = None;
            self.crop_drag_current = None;
            self.apply_scale_resize(ctx);
            self.update_title(ctx);
            self.mark_dirty();
            self.show_toast(ctx, "Crop reset");
        }
    }

    fn refresh_capture_snapshot(&mut self, ctx: &egui::Context) {
        let snap = self.worker.take_snapshot();
        let monitors_changed = snap.monitors != self.monitors;
        if !snap.monitors.is_empty() {
            self.monitors = snap.monitors;
        }
        if snap.active_index != self.active_monitor_idx && !self.monitors.is_empty() {
            self.active_monitor_idx = snap.active_index.min(self.monitors.len() - 1);
            if let Some(m) = self.monitors.get(self.active_monitor_idx) {
                self.config.monitor_index = self.active_monitor_idx;
                self.config.monitor_id = Some(m.id);
                self.config.monitor_name = Some(m.name.clone());
                self.mark_dirty();
            }
            self.update_title(ctx);
        } else if !self.did_initial_title || monitors_changed {
            self.update_title(ctx);
        }

        if let Some(notice) = snap.status_notice {
            self.show_toast(ctx, notice);
        }
        self.last_error = snap.last_error;
        self.actual_fps = snap.actual_fps;

        if let Some(frame) = snap.latest_frame {
            self.frame_size = [frame.width, frame.height];
            let color_image = egui::ColorImage::from_rgba_unmultiplied(
                [frame.width as usize, frame.height as usize],
                &frame.rgba,
            );
            if let Some(tex) = &mut self.texture {
                tex.set(color_image, egui::TextureOptions::LINEAR);
            } else {
                self.texture = Some(ctx.load_texture(
                    "screen_preview",
                    color_image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
    }

    fn track_window_geometry(&mut self, ctx: &egui::Context) {
        let (outer, inner, maximized, minimized) = ctx.input(|i| {
            let vp = i.viewport();
            (
                vp.outer_rect,
                vp.inner_rect,
                vp.maximized.unwrap_or(false),
                vp.minimized.unwrap_or(false),
            )
        });
        if maximized || minimized {
            return;
        }
        let Some(inner_rect) = inner else {
            return;
        };
        let pos = outer.map(|r| r.min);
        let size = inner_rect.size();
        if size.x < MIN_WINDOW_SIZE.x || size.y < MIN_WINDOW_SIZE.y {
            return;
        }
        let current = (pos, size);
        let changed = match self.last_window_rect {
            None => true,
            Some((prev_pos, prev_size)) => {
                (size - prev_size).length_sq() > 1.0
                    || match (pos, prev_pos) {
                        (Some(a), Some(b)) => (a - b).length_sq() > 1.0,
                        _ => false,
                    }
            }
        };
        if changed {
            self.last_window_rect = Some(current);
            if let Some(p) = pos {
                self.config.window_pos = Some([p.x, p.y]);
            }
            self.config.window_size = Some([size.x, size.y]);
            if self.suppress_geometry_dirty {
                self.suppress_geometry_dirty = false;
            } else {
                self.mark_dirty();
            }
        }
    }

    fn handle_click_through_focus(&mut self, ctx: &egui::Context) {
        if !self.click_through {
            return;
        }
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        if !focused {
            self.click_through_armed = true;
        } else if self.click_through_armed {
            self.set_click_through(ctx, false);
        }
    }

    fn handle_keyboard(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }

        let events = ctx.input(|i| {
            let pressed = |k| i.key_pressed(k);
            let no_cmd_mods = !i.modifiers.command && !i.modifiers.ctrl && !i.modifiers.alt;
            let reset_shortcut = i.modifiers.command && i.modifiers.shift && pressed(egui::Key::R);
            let question_mark = i.events.iter().any(|ev| {
                matches!(ev, egui::Event::Text(t) if t == "?")
                    || matches!(
                        ev,
                        egui::Event::Key {
                            key: egui::Key::Questionmark,
                            pressed: true,
                            ..
                        }
                    )
            });
            let left_bracket = no_cmd_mods
                && i.events.iter().any(|ev| {
                    matches!(ev, egui::Event::Text(t) if t == "[")
                        || matches!(
                            ev,
                            egui::Event::Key {
                                key: egui::Key::OpenBracket,
                                pressed: true,
                                ..
                            }
                        )
                });
            let right_bracket = no_cmd_mods
                && i.events.iter().any(|ev| {
                    matches!(ev, egui::Event::Text(t) if t == "]")
                        || matches!(
                            ev,
                            egui::Event::Key {
                                key: egui::Key::CloseBracket,
                                pressed: true,
                                ..
                            }
                        )
                });

            (
                pressed(egui::Key::ArrowRight),
                pressed(egui::Key::ArrowLeft),
                pressed(egui::Key::ArrowUp),
                pressed(egui::Key::ArrowDown),
                pressed(egui::Key::PageUp),
                pressed(egui::Key::PageDown),
                no_cmd_mods && pressed(egui::Key::T),
                no_cmd_mods && pressed(egui::Key::B),
                no_cmd_mods && pressed(egui::Key::X),
                no_cmd_mods && pressed(egui::Key::C),
                no_cmd_mods && !i.modifiers.shift && pressed(egui::Key::R),
                (no_cmd_mods && pressed(egui::Key::H)) || question_mark,
                pressed(egui::Key::Escape),
                left_bracket,
                right_bracket,
                reset_shortcut,
            )
        });

        let (
            right,
            left,
            up,
            down,
            pg_up,
            pg_down,
            t,
            b,
            x,
            c,
            r,
            help,
            esc,
            dec_opacity,
            inc_opacity,
            reset_shortcut,
        ) = events;

        if reset_shortcut {
            self.reset_settings(ctx);
            return;
        }

        if esc {
            if self.show_help {
                self.show_help = false;
            } else if self.crop_mode || self.crop_drag_start.is_some() {
                self.crop_mode = false;
                self.crop_drag_start = None;
                self.crop_drag_current = None;
            } else if self.is_cropped() {
                self.reset_crop(ctx);
            }
            return;
        }

        if right {
            self.cycle_monitor(ctx, 1);
        }
        if left {
            self.cycle_monitor(ctx, -1);
        }
        if up {
            self.adjust_scale(ctx, -SCALE_STEP);
        }
        if down {
            self.adjust_scale(ctx, SCALE_STEP);
        }
        if pg_up {
            self.cycle_refresh_rate(ctx, 1);
        }
        if pg_down {
            self.cycle_refresh_rate(ctx, -1);
        }
        if t {
            self.toggle_top_most(ctx);
        }
        if b {
            self.toggle_borderless(ctx);
        }
        if x {
            self.set_click_through(ctx, !self.click_through);
        }
        if c {
            self.crop_mode = !self.crop_mode;
            self.crop_drag_start = None;
            self.crop_drag_current = None;
            self.show_toast(
                ctx,
                if self.crop_mode {
                    "Crop mode — drag to select region (Esc to cancel)"
                } else {
                    "Crop mode cancelled"
                },
            );
        }
        if r {
            self.worker.refresh_monitors();
            self.show_toast(ctx, "Refreshing monitors…");
        }
        if help {
            self.show_help = !self.show_help;
        }
        if dec_opacity {
            self.set_opacity(ctx, self.config.opacity - OPACITY_STEP);
        }
        if inc_opacity {
            self.set_opacity(ctx, self.config.opacity + OPACITY_STEP);
        }
    }

    fn handle_borderless_resize(&self, ctx: &egui::Context, pos: Pos2, viewport: Rect) -> bool {
        let left = (pos.x - viewport.min.x) < RESIZE_BORDER;
        let right = (viewport.max.x - pos.x) < RESIZE_BORDER;
        let top = (pos.y - viewport.min.y) < RESIZE_BORDER;
        let bottom = (viewport.max.y - pos.y) < RESIZE_BORDER;

        let dir = match (left, right, top, bottom) {
            (true, _, true, _) => Some((
                egui::ResizeDirection::NorthWest,
                CursorIcon::ResizeNorthWest,
            )),
            (_, true, true, _) => Some((
                egui::ResizeDirection::NorthEast,
                CursorIcon::ResizeNorthEast,
            )),
            (true, _, _, true) => Some((
                egui::ResizeDirection::SouthWest,
                CursorIcon::ResizeSouthWest,
            )),
            (_, true, _, true) => Some((
                egui::ResizeDirection::SouthEast,
                CursorIcon::ResizeSouthEast,
            )),
            (true, _, _, _) => Some((egui::ResizeDirection::West, CursorIcon::ResizeWest)),
            (_, true, _, _) => Some((egui::ResizeDirection::East, CursorIcon::ResizeEast)),
            (_, _, true, _) => Some((egui::ResizeDirection::North, CursorIcon::ResizeNorth)),
            (_, _, _, true) => Some((egui::ResizeDirection::South, CursorIcon::ResizeSouth)),
            _ => None,
        };

        if let Some((resize_dir, cursor)) = dir {
            ctx.set_cursor_icon(cursor);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(resize_dir));
            }
            return true;
        }
        false
    }

    fn render_status_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let opacity = self.render_opacity();
        let palette = ThemePalette::from_theme(ctx.theme() == egui::Theme::Dark, opacity);

        egui::Panel::bottom("status_bar")
            .exact_size(STATUS_BAR_HEIGHT)
            .frame(
                egui::Frame::NONE
                    .fill(palette.bar_bg)
                    .inner_margin(egui::Margin::symmetric(8, 2))
                    .stroke(Stroke::new(1.0, palette.bar_border)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let normal = palette.text;
                    let accent = palette.accent;
                    let muted = palette.muted;

                    // Screen chip
                    let total = self.monitors.len().max(1);
                    let screen_label = format!("Screen: {}/{total}", self.active_monitor_idx + 1);
                    let screen_resp = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(screen_label).size(12.0).color(normal),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Left-click: Next screen (→)\nRight-click: Previous screen (←)");
                    if screen_resp.clicked() {
                        self.cycle_monitor(&ctx, 1);
                    } else if screen_resp.secondary_clicked() {
                        self.cycle_monitor(&ctx, -1);
                    }

                    // Scale chip
                    let scale_resp = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(format!("Scale: {:.1}", self.config.scale))
                                    .size(12.0)
                                    .color(normal),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Left-click: Larger (↑ / Scroll Up)\nRight-click: Smaller (↓ / Scroll Down)");
                    if scale_resp.clicked() {
                        self.adjust_scale(&ctx, -SCALE_STEP);
                    } else if scale_resp.secondary_clicked() {
                        self.adjust_scale(&ctx, SCALE_STEP);
                    }

                    // Rate chip
                    let rate_str = format_rate(self.config.refresh_interval_ms());
                    let rate_resp = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(format!("Rate: {rate_str}"))
                                    .size(12.0)
                                    .color(normal),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text(format!(
                            "Left-click: Faster (PgDn)\nRight-click: Slower (PgUp)\nActual: {:.1} fps",
                            self.actual_fps
                        ));
                    if rate_resp.clicked() {
                        self.cycle_refresh_rate(&ctx, -1);
                    } else if rate_resp.secondary_clicked() {
                        self.cycle_refresh_rate(&ctx, 1);
                    }

                    if self.is_cropped() {
                        let crop_resp = ui
                            .add(
                                egui::Label::new(
                                    egui::RichText::new("Cropped").size(12.0).color(accent),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_text("Click or press Esc / double-click preview to reset crop");
                        if crop_resp.clicked() {
                            self.reset_crop(&ctx);
                        }
                    }

                    if self.config.top_most {
                        let top_resp = ui
                            .add(
                                egui::Label::new(
                                    egui::RichText::new("TopMost").size(12.0).color(accent),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_text("Click or press T to toggle TopMost");
                        if top_resp.clicked() {
                            self.toggle_top_most(&ctx);
                        }
                    }

                    if self.config.opacity < MAX_OPACITY - 0.005 {
                        let op_resp = ui
                            .add(
                                egui::Label::new(
                                    egui::RichText::new(format!(
                                        "{}%",
                                        (self.config.opacity * 100.0).round() as u32
                                    ))
                                    .size(12.0)
                                    .color(accent),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_text("Click to reset opacity to 100% ([ / ] to adjust)");
                        if op_resp.clicked() {
                            self.set_opacity(&ctx, MAX_OPACITY);
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let help_btn = ui
                            .add(
                                egui::Label::new(
                                    egui::RichText::new("?").size(12.0).strong().color(
                                        if self.show_help { accent } else { normal },
                                    ),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_text("Keyboard & mouse shortcuts (H / ?)");
                        if help_btn.clicked() {
                            self.show_help = !self.show_help;
                        }

                        let version_label = format!("v{APP_VERSION}");
                        let version_btn = ui
                            .add(
                                egui::Label::new(
                                    egui::RichText::new(version_label).size(11.0).color(muted),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "ScreenMonitor v{APP_VERSION}\nClick to open GitHub Releases"
                            ));
                        if version_btn.clicked() {
                            ctx.open_url(egui::OpenUrl::new_tab(RELEASES_URL));
                        }
                    });
                });
            });
    }

    fn render_context_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.set_min_width(190.0);

        ui.menu_button("Monitors", |ui| {
            if self.monitors.is_empty() {
                ui.label("No monitors detected");
            } else {
                let monitors = self.monitors.clone();
                for (idx, m) in monitors.iter().enumerate() {
                    let selected = idx == self.active_monitor_idx;
                    if ui
                        .selectable_label(selected, m.display_label(idx))
                        .clicked()
                    {
                        self.select_monitor(ctx, idx);
                        ui.close();
                    }
                }
            }
            ui.separator();
            if ui.button("Refresh Monitors (R)").clicked() {
                self.worker.refresh_monitors();
                ui.close();
            }
        });

        ui.menu_button("Refresh Rate", |ui| {
            for (idx, &ms) in REFRESH_INTERVALS_MS.iter().enumerate() {
                let selected = idx == self.config.refresh_index;
                if ui.selectable_label(selected, format_rate(ms)).clicked() {
                    self.set_refresh_index(ctx, idx);
                    ui.close();
                }
            }
        });

        ui.menu_button("Window Scale", |ui| {
            if ui.button("Scale Up (↑)").clicked() {
                self.adjust_scale(ctx, -SCALE_STEP);
            }
            if ui.button("Scale Down (↓)").clicked() {
                self.adjust_scale(ctx, SCALE_STEP);
            }
            ui.separator();
            for preset in [1.0, 2.0, 3.0, 4.0, 5.0] {
                let selected = (self.config.scale - preset).abs() < 0.05;
                if ui
                    .selectable_label(selected, format!("Scale {:.1}", preset))
                    .clicked()
                {
                    let delta = preset - self.config.scale;
                    self.adjust_scale(ctx, delta);
                    ui.close();
                }
            }
        });

        ui.separator();

        if ui
            .button(if self.crop_mode {
                "Cancel Crop Mode (Esc)"
            } else {
                "Crop Region… (C / Shift+Drag)"
            })
            .clicked()
        {
            self.crop_mode = !self.crop_mode;
            self.crop_drag_start = None;
            self.crop_drag_current = None;
            ui.close();
        }
        if ui
            .add_enabled(self.is_cropped(), egui::Button::new("Reset Crop (Esc)"))
            .clicked()
        {
            self.reset_crop(ctx);
            ui.close();
        }

        ui.separator();

        if ui
            .checkbox(&mut self.config.top_most.clone(), "TopMost (T)")
            .clicked()
        {
            self.toggle_top_most(ctx);
            ui.close();
        }
        if ui
            .checkbox(&mut self.config.borderless.clone(), "Borderless PiP (B)")
            .clicked()
        {
            self.toggle_borderless(ctx);
            ui.close();
        }
        if ui
            .checkbox(&mut self.click_through.clone(), "Click-through (X)")
            .clicked()
        {
            self.set_click_through(ctx, !self.click_through);
            ui.close();
        }

        ui.separator();

        let mut opacity_pct = (self.config.opacity * 100.0).round() as u32;
        if ui
            .add(
                egui::Slider::new(&mut opacity_pct, 15..=100)
                    .text("Opacity")
                    .suffix("%"),
            )
            .changed()
        {
            self.set_opacity(ctx, opacity_pct as f32 / 100.0);
        }

        ui.separator();

        let mut save_enabled = self.can_save();
        let config_hint = AppConfig::config_path()
            .map(|p| {
                if self.session_no_save {
                    format!(
                        "Disabled via --no-save for this session\nConfig file: {}",
                        p.display()
                    )
                } else {
                    format!("Config file: {}", p.display())
                }
            })
            .unwrap_or_else(|| "Persist settings between launches".to_string());
        if ui
            .checkbox(&mut save_enabled, "Save Settings")
            .on_hover_text(config_hint)
            .clicked()
        {
            self.set_save_settings(ctx, save_enabled);
            ui.close();
        }
        let reset_label = if cfg!(target_os = "macos") {
            "Reset Settings (⌘⇧R)"
        } else {
            "Reset Settings (Ctrl+Shift+R)"
        };
        if ui.button(reset_label).clicked() {
            self.reset_settings(ctx);
            ui.close();
        }

        ui.separator();

        if ui.button("Keyboard Shortcuts (?)").clicked() {
            self.show_help = true;
            ui.close();
        }
    }

    fn render_preview(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let opacity = self.render_opacity();
        let bg_alpha = (opacity * 255.0).round() as u8;
        let palette = ThemePalette::from_theme(ctx.theme() == egui::Theme::Dark, opacity);

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(palette.preview_bg))
            .show(ui, |ui| {
                let avail = ui.available_rect_before_wrap();
                let resp = ui.allocate_rect(avail, egui::Sense::click_and_drag());

                // Right-click context menu
                let mut action_menu = false;
                resp.context_menu(|ui| {
                    action_menu = true;
                    self.render_context_menu(ui, &ctx);
                });

                // Scroll-wheel scaling
                let scroll_y = ctx.input(|i| i.smooth_scroll_delta.y);
                if resp.hovered() && !action_menu && scroll_y.abs() > 1.0 {
                    if scroll_y > 0.0 {
                        self.adjust_scale(&ctx, -SCALE_STEP);
                    } else {
                        self.adjust_scale(&ctx, SCALE_STEP);
                    }
                }

                let crop = self.current_crop();
                let fit_rect = if let Some(tex) = &self.texture {
                    let [fw, fh] = self.frame_size;
                    let aspect = crop.aspect_ratio(fw, fh);
                    let fit = fit_aspect(avail, aspect);
                    let tint = Color32::from_rgba_unmultiplied(255, 255, 255, bg_alpha);
                    ui.painter().image(tex.id(), fit, crop.to_uv(), tint);
                    Some(fit)
                } else {
                    let msg = self
                        .last_error
                        .as_deref()
                        .unwrap_or("Waiting for screen capture…");
                    ui.painter().text(
                        avail.center(),
                        egui::Align2::CENTER_CENTER,
                        msg,
                        egui::FontId::proportional(13.0),
                        palette.text,
                    );
                    None
                };

                // Handle inline error banner when texture is stale/failing
                if self.texture.is_some() {
                    if let Some(err) = &self.last_error {
                        let banner_rect = Rect::from_min_max(
                            avail.left_top() + Vec2::new(8.0, 8.0),
                            Pos2::new(avail.right() - 8.0, avail.top() + 56.0),
                        );
                        ui.painter().rect_filled(
                            banner_rect,
                            6.0,
                            Color32::from_rgba_unmultiplied(120, 28, 28, 220),
                        );
                        ui.painter().text(
                            banner_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            err,
                            egui::FontId::proportional(11.5),
                            Color32::WHITE,
                        );
                    }
                }

                // Crop mode / Shift+Drag interaction
                let shift_held = ctx.input(|i| i.modifiers.shift);
                let wants_crop = self.crop_mode || shift_held;

                if wants_crop && fit_rect.is_some() {
                    ctx.set_cursor_icon(CursorIcon::Crosshair);
                }

                if let Some(fit) = fit_rect {
                    let pointer_pos = ctx.input(|i| i.pointer.interact_pos());
                    let pressed = ctx.input(|i| i.pointer.primary_pressed());
                    let down = ctx.input(|i| i.pointer.primary_down());
                    let released = ctx.input(|i| i.pointer.primary_released());

                    if wants_crop && pressed && resp.hovered() {
                        if let Some(pos) = pointer_pos {
                            let clamped = clamp_pos_to_rect(pos, fit);
                            self.crop_drag_start = Some(clamped);
                            self.crop_drag_current = Some(clamped);
                        }
                    } else if self.crop_drag_start.is_some() && down {
                        if let Some(pos) = pointer_pos {
                            self.crop_drag_current = Some(clamp_pos_to_rect(pos, fit));
                        }
                    } else if self.crop_drag_start.is_some() && released {
                        if let (Some(a), Some(b)) =
                            (self.crop_drag_start.take(), self.crop_drag_current.take())
                        {
                            let rel = CropRect {
                                min_x: (a.x - fit.min.x) / fit.width().max(1.0),
                                min_y: (a.y - fit.min.y) / fit.height().max(1.0),
                                max_x: (b.x - fit.min.x) / fit.width().max(1.0),
                                max_y: (b.y - fit.min.y) / fit.height().max(1.0),
                            };
                            if let Some(new_crop) = crop.sub_crop(rel) {
                                self.config.crop = Some(new_crop);
                                self.crop_mode = false;
                                self.apply_scale_resize(&ctx);
                                self.update_title(&ctx);
                                self.mark_dirty();
                                self.show_toast(
                                    &ctx,
                                    "Region cropped (Esc or double-click to reset)",
                                );
                            }
                        }
                    }

                    // Draw active crop selection rectangle
                    if let (Some(a), Some(b)) = (self.crop_drag_start, self.crop_drag_current) {
                        let sel = Rect::from_two_pos(a, b);
                        ui.painter().rect_filled(
                            sel,
                            0.0,
                            Color32::from_rgba_unmultiplied(110, 190, 255, 45),
                        );
                        ui.painter().rect_stroke(
                            sel,
                            0.0,
                            Stroke::new(1.5, Color32::from_rgb(110, 190, 255)),
                            StrokeKind::Inside,
                        );
                    }
                }

                // Double-click resets crop
                if resp.double_clicked() && self.is_cropped() && !wants_crop {
                    self.reset_crop(&ctx);
                }

                // Borderless PiP drag & edge resize
                if self.config.borderless && !wants_crop && self.crop_drag_start.is_none() {
                    let vp_rect = ctx.content_rect();
                    let hovered_pos = ctx.input(|i| i.pointer.hover_pos());
                    let resizing = hovered_pos
                        .is_some_and(|p| self.handle_borderless_resize(&ctx, p, vp_rect));
                    if !resizing && resp.drag_started_by(egui::PointerButton::Primary) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }

                    // Subtle hover pill near bottom edge of frameless PiP window
                    if let Some(p) = hovered_pos {
                        if p.y > vp_rect.max.y - 44.0 {
                            let pill_text = format!(
                                "Screen {} • {} • B Exit PiP • ?",
                                self.active_monitor_idx + 1,
                                format_rate(self.config.refresh_interval_ms())
                            );
                            let galley = ui.painter().layout_no_wrap(
                                pill_text,
                                egui::FontId::proportional(11.0),
                                Color32::from_gray(235),
                            );
                            let pill_size = galley.size() + Vec2::new(16.0, 8.0);
                            let pill_rect = Rect::from_center_size(
                                Pos2::new(avail.center().x, avail.max.y - 18.0),
                                pill_size,
                            );
                            ui.painter().rect_filled(
                                pill_rect,
                                10.0,
                                Color32::from_rgba_unmultiplied(15, 15, 20, 205),
                            );
                            ui.painter().galley(
                                pill_rect.min + Vec2::new(8.0, 4.0),
                                galley,
                                Color32::WHITE,
                            );
                        }
                    }
                }

                // Crop-mode indicator pill
                if self.crop_mode && self.crop_drag_start.is_none() {
                    let label = "Crop Mode: Drag to select (Esc to cancel)";
                    let galley = ui.painter().layout_no_wrap(
                        label.to_string(),
                        egui::FontId::proportional(11.5),
                        Color32::WHITE,
                    );
                    let pill_size = galley.size() + Vec2::new(18.0, 8.0);
                    let pill_rect = Rect::from_center_size(
                        Pos2::new(avail.center().x, avail.min.y + 20.0),
                        pill_size,
                    );
                    ui.painter().rect_filled(
                        pill_rect,
                        10.0,
                        Color32::from_rgba_unmultiplied(30, 100, 175, 225),
                    );
                    ui.painter().galley(
                        pill_rect.min + Vec2::new(9.0, 4.0),
                        galley,
                        Color32::WHITE,
                    );
                }

                // Fading toast notification
                if let Some((msg, created)) = &self.toast {
                    let elapsed = created.elapsed();
                    if elapsed < TOAST_DURATION {
                        let remain = (TOAST_DURATION - elapsed).as_secs_f32();
                        let fade = (remain / 0.5).clamp(0.0, 1.0);
                        let bg_a = (fade * 210.0) as u8;
                        let fg_a = (fade * 245.0) as u8;
                        let galley = ui.painter().layout_no_wrap(
                            msg.clone(),
                            egui::FontId::proportional(11.5),
                            Color32::from_rgba_unmultiplied(245, 247, 250, fg_a),
                        );
                        let pill_size = galley.size() + Vec2::new(18.0, 8.0);
                        let pill_rect = Rect::from_center_size(
                            Pos2::new(avail.center().x, avail.max.y - 24.0),
                            pill_size,
                        );
                        ui.painter().rect_filled(
                            pill_rect,
                            10.0,
                            Color32::from_rgba_unmultiplied(18, 20, 26, bg_a),
                        );
                        ui.painter().galley(
                            pill_rect.min + Vec2::new(9.0, 4.0),
                            galley,
                            Color32::WHITE,
                        );
                        ctx.request_repaint_after(Duration::from_millis(50));
                    } else {
                        self.toast = None;
                    }
                }
            });
    }

    fn render_help_overlay(&mut self, ctx: &egui::Context) {
        if !self.show_help {
            return;
        }
        let palette = ThemePalette::from_theme(ctx.theme() == egui::Theme::Dark, 1.0);
        egui::Window::new("Shortcuts & Controls")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(
                egui::Frame::window(&ctx.global_style())
                    .fill(palette.help_bg)
                    .inner_margin(egui::Margin::same(14)),
            )
            .show(ctx, |ui| {
                egui::Grid::new("help_grid")
                    .num_columns(2)
                    .spacing([18.0, 4.0])
                    .show(ui, |ui| {
                        let rows = [
                            ("→ / ←", "Next / previous screen"),
                            ("↑ / ↓", "Scale window up / down"),
                            ("PgUp / PgDn", "Slower / faster refresh rate"),
                            ("T", "Toggle TopMost"),
                            ("B", "Toggle borderless PiP"),
                            ("X", "Toggle click-through (re-focus to exit)"),
                            ("[ / ]", "Decrease / increase opacity"),
                            ("C / Shift+Drag", "Select crop region"),
                            ("Esc / Double-click", "Reset crop (or close overlay)"),
                            ("R", "Refresh monitor list"),
                            ("Cmd/Ctrl+Shift+R", "Reset settings to defaults"),
                            ("Scroll wheel", "Scale window up / down"),
                            ("Right-click", "Open context menu"),
                            ("H / ?", "Toggle this help overlay"),
                        ];
                        for (key, desc) in rows {
                            ui.label(
                                egui::RichText::new(key)
                                    .monospace()
                                    .size(12.0)
                                    .color(palette.help_key),
                            );
                            ui.label(egui::RichText::new(desc).size(12.0));
                            ui.end_row();
                        }
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Press Esc, H, or ? to close")
                            .size(11.0)
                            .color(palette.help_hint),
                    );
                });
            });
    }
}

impl eframe::App for ScreenMonitorApp {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        self.sync_macos_opacity(frame);
        #[cfg(not(target_os = "macos"))]
        let _ = frame;

        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        self.worker.set_paused(minimized);
        self.handle_click_through_focus(ctx);
        self.maybe_save_config();
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        self.sync_macos_opacity(frame);
        #[cfg(not(target_os = "macos"))]
        let _ = frame;

        let ctx = ui.ctx().clone();
        self.refresh_capture_snapshot(&ctx);
        self.handle_keyboard(&ctx);
        self.track_window_geometry(&ctx);

        if !self.config.borderless {
            self.render_status_bar(ui);
        }
        self.render_preview(ui);
        self.render_help_overlay(&ctx);
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        #[cfg(target_os = "macos")]
        {
            if visuals.dark_mode {
                Color32::from_rgb(10, 10, 14).to_normalized_gamma_f32()
            } else {
                Color32::from_rgb(232, 234, 240).to_normalized_gamma_f32()
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = visuals;
            [0.0, 0.0, 0.0, 0.0]
        }
    }

    fn on_exit(&mut self) {
        if self.can_save() {
            self.config.save();
        }
    }
}

fn fit_aspect(bounds: Rect, aspect: f32) -> Rect {
    if bounds.width() <= 0.0 || bounds.height() <= 0.0 || aspect <= 0.0 {
        return bounds;
    }
    let bounds_aspect = bounds.width() / bounds.height();
    let (w, h) = if bounds_aspect > aspect {
        (bounds.height() * aspect, bounds.height())
    } else {
        (bounds.width(), bounds.width() / aspect)
    };
    Rect::from_center_size(bounds.center(), Vec2::new(w, h))
}

fn clamp_pos_to_rect(pos: Pos2, rect: Rect) -> Pos2 {
    Pos2::new(
        pos.x.clamp(rect.min.x, rect.max.x),
        pos.y.clamp(rect.min.y, rect.max.y),
    )
}
