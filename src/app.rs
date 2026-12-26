use std::time::{Duration, Instant};

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, Pos2, Vec2};

use crate::capture::{CaptureWorker, MonitorInfo};
use crate::config::{
    AppConfig, MAX_OPACITY, MAX_SCALE, MIN_OPACITY, MIN_SCALE, OPACITY_STEP, REFRESH_PRESETS,
    SCALE_STEP,
};
use crate::crop::CropRect;
use crate::ui;

const CONFIG_DEBOUNCE: Duration = Duration::from_millis(500);
const MIN_WINDOW_SIZE: Vec2 = Vec2::new(160.0, 100.0);
const RESET_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::R);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShortcutAction {
    ResetSettings,
    Escape,
    NextMonitor,
    PrevMonitor,
    ScaleUp,
    ScaleDown,
    SlowerRate,
    FasterRate,
    ToggleTopMost,
    ToggleBorderless,
    ToggleClickThrough,
    ToggleCropMode,
    RefreshMonitors,
    ToggleHelp,
    DecreaseOpacity,
    IncreaseOpacity,
}

fn read_shortcut_actions(ctx: &egui::Context) -> Vec<ShortcutAction> {
    if ctx.egui_wants_keyboard_input() {
        return Vec::new();
    }

    ctx.input_mut(|i| {
        if i.consume_shortcut(&RESET_SHORTCUT) {
            return vec![ShortcutAction::ResetSettings];
        }

        if i.key_pressed(Key::Escape) {
            return vec![ShortcutAction::Escape];
        }

        let no_cmd_mods = !i.modifiers.command && !i.modifiers.ctrl && !i.modifiers.alt;
        let has_key_or_text = |ch: &str, key: Key| {
            i.events.iter().any(|ev| {
                matches!(ev, egui::Event::Text(t) if t == ch)
                    || matches!(
                        ev,
                        egui::Event::Key {
                            key: ev_key,
                            pressed: true,
                            ..
                        } if *ev_key == key
                    )
            })
        };

        let mut actions = Vec::new();
        if i.key_pressed(Key::ArrowRight) {
            actions.push(ShortcutAction::NextMonitor);
        }
        if i.key_pressed(Key::ArrowLeft) {
            actions.push(ShortcutAction::PrevMonitor);
        }
        if i.key_pressed(Key::ArrowUp) {
            actions.push(ShortcutAction::ScaleUp);
        }
        if i.key_pressed(Key::ArrowDown) {
            actions.push(ShortcutAction::ScaleDown);
        }
        if i.key_pressed(Key::PageUp) {
            actions.push(ShortcutAction::SlowerRate);
        }
        if i.key_pressed(Key::PageDown) {
            actions.push(ShortcutAction::FasterRate);
        }
        if no_cmd_mods && i.key_pressed(Key::T) {
            actions.push(ShortcutAction::ToggleTopMost);
        }
        if no_cmd_mods && i.key_pressed(Key::B) {
            actions.push(ShortcutAction::ToggleBorderless);
        }
        if no_cmd_mods && i.key_pressed(Key::X) {
            actions.push(ShortcutAction::ToggleClickThrough);
        }
        if no_cmd_mods && i.key_pressed(Key::C) {
            actions.push(ShortcutAction::ToggleCropMode);
        }
        if no_cmd_mods && !i.modifiers.shift && i.key_pressed(Key::R) {
            actions.push(ShortcutAction::RefreshMonitors);
        }
        if (no_cmd_mods && i.key_pressed(Key::H)) || has_key_or_text("?", Key::Questionmark) {
            actions.push(ShortcutAction::ToggleHelp);
        }
        if no_cmd_mods && has_key_or_text("[", Key::OpenBracket) {
            actions.push(ShortcutAction::DecreaseOpacity);
        }
        if no_cmd_mods && has_key_or_text("]", Key::CloseBracket) {
            actions.push(ShortcutAction::IncreaseOpacity);
        }
        actions
    })
}

pub struct ScreenMonitorApp {
    pub(crate) config: AppConfig,
    pub(crate) session_no_save: bool,
    config_dirty_since: Option<Instant>,
    suppress_geometry_dirty: bool,
    pub(crate) worker: CaptureWorker,
    pub(crate) monitors: Vec<MonitorInfo>,
    pub(crate) active_monitor_idx: usize,
    pub(crate) texture: Option<egui::TextureHandle>,
    pub(crate) frame_size: [u32; 2],
    pub(crate) last_error: Option<String>,
    pub(crate) actual_fps: f32,
    pub(crate) toast: Option<(String, Instant)>,
    pub(crate) show_help: bool,
    pub(crate) click_through: bool,
    click_through_armed: bool,
    pub(crate) crop_mode: bool,
    pub(crate) crop_drag_start: Option<Pos2>,
    pub(crate) crop_drag_current: Option<Pos2>,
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
            config.refresh_interval(),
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

    pub(crate) fn can_save(&self) -> bool {
        self.config.save_settings && !self.session_no_save
    }

    /// Alpha applied to egui content. On macOS, native `NSWindow::setAlphaValue` fades the
    /// entire window cleanly while keeping the standard title bar and border intact.
    pub(crate) fn render_opacity(&self) -> f32 {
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
        if crate::platform::set_macos_window_opacity(frame, self.config.opacity) {
            self.last_applied_macos_opacity = Some(self.config.opacity);
        }
    }

    pub(crate) fn set_save_settings(&mut self, ctx: &egui::Context, enabled: bool) {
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

    pub(crate) fn reset_settings(&mut self, ctx: &egui::Context) {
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
        self.worker.set_interval(self.config.refresh_interval());

        #[cfg(target_os = "macos")]
        {
            self.last_applied_macos_opacity = None;
        }

        self.apply_scale_resize(ctx);
        self.update_title(ctx);
        self.show_toast(ctx, "Settings reset to defaults");
    }

    pub(crate) fn current_crop(&self) -> CropRect {
        self.config.crop.unwrap_or_else(CropRect::full)
    }

    pub(crate) fn is_cropped(&self) -> bool {
        self.config.crop.is_some_and(|c| !c.is_full())
    }

    pub(crate) fn mark_dirty(&mut self) {
        if self.can_save() {
            self.config_dirty_since = Some(Instant::now());
        }
    }

    fn maybe_save_config(&mut self) {
        if !self.can_save() {
            self.config_dirty_since = None;
            return;
        }
        if let Some(since) = self.config_dirty_since
            && since.elapsed() >= CONFIG_DEBOUNCE
        {
            self.config.save();
            self.config_dirty_since = None;
        }
    }

    pub(crate) fn show_toast(&mut self, ctx: &egui::Context, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now()));
        ctx.request_repaint();
    }

    pub(crate) fn update_title(&mut self, ctx: &egui::Context) {
        let idx = self.active_monitor_idx + 1;
        let suffix = if self.is_cropped() { " (Cropped)" } else { "" };
        let title = format!("ScreenMonitor - {idx}{suffix}");
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        self.did_initial_title = true;
    }

    fn active_dimensions(&self) -> (u32, u32) {
        if let Some(m) = self.monitors.get(self.active_monitor_idx)
            && m.width > 0
            && m.height > 0
        {
            return (m.width, m.height);
        }
        (self.frame_size[0].max(1), self.frame_size[1].max(1))
    }

    pub(crate) fn apply_scale_resize(&mut self, ctx: &egui::Context) {
        let (raw_w, raw_h) = self.active_dimensions();
        let crop = self.current_crop();
        let (eff_w, eff_h) = crop.pixel_size(raw_w, raw_h);
        let bar_h = if self.config.borderless {
            0.0
        } else {
            ui::STATUS_BAR_HEIGHT
        };
        let target_w = (eff_w / self.config.scale).max(MIN_WINDOW_SIZE.x);
        let target_h = (eff_h / self.config.scale + bar_h).max(MIN_WINDOW_SIZE.y);
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
            target_w, target_h,
        )));
    }

    pub(crate) fn select_monitor(&mut self, ctx: &egui::Context, new_idx: usize) {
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

    pub(crate) fn cycle_monitor(&mut self, ctx: &egui::Context, delta: isize) {
        let len = self.monitors.len();
        if len <= 1 {
            return;
        }
        let next = (self.active_monitor_idx as isize + delta).rem_euclid(len as isize) as usize;
        self.select_monitor(ctx, next);
    }

    pub(crate) fn adjust_scale(&mut self, ctx: &egui::Context, delta: f32) {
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

    pub(crate) fn set_refresh_index(&mut self, ctx: &egui::Context, index: usize) {
        let clamped = index.min(REFRESH_PRESETS.len().saturating_sub(1));
        if clamped != self.config.refresh_index {
            self.config.refresh_index = clamped;
            let preset = self.config.refresh_preset();
            self.worker.set_interval(preset.interval);
            self.mark_dirty();
            self.show_toast(ctx, format!("Rate: {}", preset.label));
        }
    }

    pub(crate) fn cycle_refresh_rate(&mut self, ctx: &egui::Context, delta: isize) {
        let max_idx = REFRESH_PRESETS.len().saturating_sub(1) as isize;
        let next = (self.config.refresh_index as isize + delta).clamp(0, max_idx) as usize;
        self.set_refresh_index(ctx, next);
    }

    pub(crate) fn toggle_top_most(&mut self, ctx: &egui::Context) {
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

    pub(crate) fn toggle_borderless(&mut self, ctx: &egui::Context) {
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

    pub(crate) fn set_click_through(&mut self, ctx: &egui::Context, enabled: bool) {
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

    pub(crate) fn set_opacity(&mut self, ctx: &egui::Context, opacity: f32) {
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

    pub(crate) fn reset_crop(&mut self, ctx: &egui::Context) {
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
        let Some(update) = self.worker.take_update() else {
            return;
        };

        let mut monitors_changed = false;
        if let Some(monitors) = update.monitors {
            monitors_changed = monitors != self.monitors;
            if !monitors.is_empty() {
                self.monitors = monitors;
            }
        }

        if update.active_index != self.active_monitor_idx && !self.monitors.is_empty() {
            self.active_monitor_idx = update.active_index.min(self.monitors.len() - 1);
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

        if let Some(notice) = update.status_notice {
            self.show_toast(ctx, notice);
        }
        if let Some(err) = update.last_error {
            self.last_error = err;
        }
        self.actual_fps = update.actual_fps;

        if let Some(frame) = update.latest_frame {
            self.frame_size = frame.size;
            if let Some(tex) = &mut self.texture {
                tex.set(frame.image, egui::TextureOptions::LINEAR);
            } else {
                self.texture = Some(ctx.load_texture(
                    "screen_preview",
                    frame.image,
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
        for action in read_shortcut_actions(ctx) {
            match action {
                ShortcutAction::ResetSettings => self.reset_settings(ctx),
                ShortcutAction::Escape => {
                    if self.show_help {
                        self.show_help = false;
                    } else if self.crop_mode || self.crop_drag_start.is_some() {
                        self.crop_mode = false;
                        self.crop_drag_start = None;
                        self.crop_drag_current = None;
                    } else if self.is_cropped() {
                        self.reset_crop(ctx);
                    }
                }
                ShortcutAction::NextMonitor => self.cycle_monitor(ctx, 1),
                ShortcutAction::PrevMonitor => self.cycle_monitor(ctx, -1),
                ShortcutAction::ScaleUp => self.adjust_scale(ctx, -SCALE_STEP),
                ShortcutAction::ScaleDown => self.adjust_scale(ctx, SCALE_STEP),
                ShortcutAction::SlowerRate => self.cycle_refresh_rate(ctx, 1),
                ShortcutAction::FasterRate => self.cycle_refresh_rate(ctx, -1),
                ShortcutAction::ToggleTopMost => self.toggle_top_most(ctx),
                ShortcutAction::ToggleBorderless => self.toggle_borderless(ctx),
                ShortcutAction::ToggleClickThrough => {
                    self.set_click_through(ctx, !self.click_through);
                }
                ShortcutAction::ToggleCropMode => {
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
                ShortcutAction::RefreshMonitors => {
                    self.worker.refresh_monitors();
                    self.show_toast(ctx, "Refreshing monitors…");
                }
                ShortcutAction::ToggleHelp => self.show_help = !self.show_help,
                ShortcutAction::DecreaseOpacity => {
                    self.set_opacity(ctx, self.config.opacity - OPACITY_STEP);
                }
                ShortcutAction::IncreaseOpacity => {
                    self.set_opacity(ctx, self.config.opacity + OPACITY_STEP);
                }
            }
        }
    }
}

impl eframe::App for ScreenMonitorApp {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        self.worker.set_paused(minimized);
        self.refresh_capture_snapshot(ctx);
        self.handle_keyboard(ctx);
        self.track_window_geometry(ctx);
        self.handle_click_through_focus(ctx);
        self.maybe_save_config();

        #[cfg(target_os = "macos")]
        self.sync_macos_opacity(frame);
        #[cfg(not(target_os = "macos"))]
        let _ = frame;
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let palette =
            ui::ThemePalette::from_theme(ctx.theme() == egui::Theme::Dark, self.render_opacity());

        if !self.config.borderless {
            ui::render_status_bar(self, ui, &palette);
        }
        ui::render_preview(self, ui, &palette);
        ui::render_help_overlay(self, &ctx, &palette);

        #[cfg(target_os = "macos")]
        self.sync_macos_opacity(frame);
        #[cfg(not(target_os = "macos"))]
        let _ = frame;
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        #[cfg(target_os = "macos")]
        {
            if visuals.dark_mode {
                egui::Color32::from_rgb(10, 10, 14).to_normalized_gamma_f32()
            } else {
                egui::Color32::from_rgb(232, 234, 240).to_normalized_gamma_f32()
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
