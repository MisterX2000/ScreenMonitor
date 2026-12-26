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
const ASPECT_SNAP_DEBOUNCE: Duration = Duration::from_millis(150);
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
    ToggleAspectLock,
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
        if no_cmd_mods && i.key_pressed(Key::A) {
            actions.push(ShortcutAction::ToggleAspectLock);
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
    pub(crate) texture_crop: CropRect,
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
    expected_inner_size: Option<Vec2>,
    pending_aspect_snap: Option<(Instant, Vec2, Option<Vec2>)>,
    did_initial_title: bool,
    needs_initial_scale_resize: bool,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    last_applied_native_opacity: Option<(u32, bool)>,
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
        let needs_initial_scale_resize = config.window_size.is_none();
        Self {
            config,
            session_no_save,
            config_dirty_since: None,
            suppress_geometry_dirty: true,
            worker,
            monitors: Vec::new(),
            active_monitor_idx,
            texture: None,
            texture_crop: CropRect::full(),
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
            expected_inner_size: None,
            pending_aspect_snap: None,
            did_initial_title: false,
            needs_initial_scale_resize,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            last_applied_native_opacity: None,
        }
    }

    pub(crate) fn can_save(&self) -> bool {
        self.config.save_settings && !self.session_no_save
    }

    /// Alpha applied to egui content. On macOS and Windows, native window opacity APIs fade the
    /// entire window cleanly while keeping standard title bars and borders intact.
    pub(crate) fn render_opacity(&self) -> f32 {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            1.0
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            self.config.opacity
        }
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn sync_native_opacity(&mut self, frame: &eframe::Frame) {
        let key = (self.config.opacity.to_bits(), self.click_through);
        #[cfg(target_os = "macos")]
        {
            if self.last_applied_native_opacity == Some(key) {
                return;
            }
            if crate::platform::set_macos_window_opacity(frame, self.config.opacity) {
                self.last_applied_native_opacity = Some(key);
            }
        }
        #[cfg(target_os = "windows")]
        {
            let force = self.last_applied_native_opacity != Some(key);
            if crate::platform::set_windows_window_opacity(
                frame,
                self.config.opacity,
                self.click_through,
                force,
            ) {
                self.last_applied_native_opacity = Some(key);
            }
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
        self.expected_inner_size = None;
        self.pending_aspect_snap = None;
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

        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.last_applied_native_opacity = None;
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

    fn active_logical_dimensions(&self) -> (f32, f32) {
        let (w, h) = self.active_dimensions();
        #[cfg(target_os = "windows")]
        {
            let scale = self
                .monitors
                .get(self.active_monitor_idx)
                .map_or(1.0, MonitorInfo::scale_factor);
            (w as f32 / scale, h as f32 / scale)
        }
        #[cfg(not(target_os = "windows"))]
        {
            (w as f32, h as f32)
        }
    }

    fn has_real_dimensions(&self) -> bool {
        !self.monitors.is_empty() || self.texture.is_some()
    }

    fn status_bar_height(&self) -> f32 {
        if self.config.borderless {
            0.0
        } else {
            ui::STATUS_BAR_HEIGHT
        }
    }

    fn active_crop_logical_size(&self) -> (f32, f32) {
        let (raw_w, raw_h) = self.active_logical_dimensions();
        let crop = self.current_crop();
        (
            raw_w * crop.width().max(crate::crop::MIN_CROP_SPAN),
            raw_h * crop.height().max(crate::crop::MIN_CROP_SPAN),
        )
    }

    fn active_aspect_ratio(&self) -> f32 {
        let (raw_w, raw_h) = self.active_dimensions();
        self.current_crop().aspect_ratio(raw_w, raw_h)
    }

    fn sync_scale_from_size(&mut self, inner_size: Vec2) {
        if !self.has_real_dimensions() {
            return;
        }
        let (eff_w, eff_h) = self.active_crop_logical_size();
        self.config.scale =
            compute_effective_scale(eff_w, eff_h, inner_size, self.status_bar_height());
    }

    fn send_inner_size(&mut self, ctx: &egui::Context, size: Vec2) {
        self.expected_inner_size = Some(size);
        self.pending_aspect_snap = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
    }

    fn current_inner_size(&self, ctx: &egui::Context) -> Option<Vec2> {
        ctx.input(|i| i.viewport().inner_rect)
            .map(|r| r.size())
            .or_else(|| self.last_window_rect.map(|(_, s)| s))
            .or_else(|| self.config.window_size.map(Vec2::from))
    }

    pub(crate) fn apply_scale_resize(&mut self, ctx: &egui::Context) {
        let (eff_w, eff_h) = self.active_crop_logical_size();
        let bar_h = self.status_bar_height();
        let raw_target = Vec2::new(eff_w / self.config.scale, eff_h / self.config.scale + bar_h);
        let target = snap_window_size_to_aspect(
            raw_target,
            None,
            eff_w / eff_h.max(1.0),
            bar_h,
            MIN_WINDOW_SIZE,
        );
        self.send_inner_size(ctx, target);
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

    pub(crate) fn set_scale(&mut self, ctx: &egui::Context, scale: f32) {
        let clamped = scale.clamp(MIN_SCALE, MAX_SCALE);
        self.config.scale = clamped;
        self.apply_scale_resize(ctx);
        self.mark_dirty();
        self.show_toast(ctx, format!("Scale: {:.1}", clamped));
    }

    pub(crate) fn adjust_scale(&mut self, ctx: &egui::Context, delta: f32) {
        // Note: smaller scale divisor = larger window (matching original app semantics).
        let next = step_scale(self.config.scale, delta);
        if (next - self.config.scale).abs() > 1e-3 {
            self.set_scale(ctx, next);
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
        let current_size = self.current_inner_size(ctx);
        self.config.borderless = !self.config.borderless;
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!self.config.borderless));

        if let Some(cur) = current_size {
            let target_h = if self.config.borderless {
                (cur.y - ui::STATUS_BAR_HEIGHT).max(MIN_WINDOW_SIZE.y)
            } else {
                cur.y + ui::STATUS_BAR_HEIGHT
            };
            let mut target = Vec2::new(cur.x.max(MIN_WINDOW_SIZE.x), target_h);
            if self.config.lock_aspect_ratio && self.has_real_dimensions() {
                target = snap_window_size_to_aspect(
                    target,
                    None,
                    self.active_aspect_ratio(),
                    self.status_bar_height(),
                    MIN_WINDOW_SIZE,
                );
            }
            self.send_inner_size(ctx, target);
            self.sync_scale_from_size(target);
        } else {
            self.apply_scale_resize(ctx);
        }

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

    pub(crate) fn toggle_aspect_lock(&mut self, ctx: &egui::Context) {
        self.config.lock_aspect_ratio = !self.config.lock_aspect_ratio;
        if self.config.lock_aspect_ratio {
            if self.has_real_dimensions()
                && let Some(cur) = self.current_inner_size(ctx)
            {
                let snapped = snap_window_size_to_aspect(
                    cur,
                    None,
                    self.active_aspect_ratio(),
                    self.status_bar_height(),
                    MIN_WINDOW_SIZE,
                );
                if (snapped - cur).length_sq() > 2.0 {
                    self.send_inner_size(ctx, snapped);
                    self.sync_scale_from_size(snapped);
                }
            }
        } else {
            self.pending_aspect_snap = None;
        }
        self.mark_dirty();
        self.show_toast(
            ctx,
            if self.config.lock_aspect_ratio {
                "Aspect ratio lock ON"
            } else {
                "Aspect ratio lock OFF"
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
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.last_applied_native_opacity = None;
        }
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

        if self.needs_initial_scale_resize && !self.monitors.is_empty() {
            self.needs_initial_scale_resize = false;
            self.apply_scale_resize(ctx);
        }

        if let Some(notice) = update.status_notice {
            self.show_toast(ctx, notice);
        }
        if let Some(err) = update.last_error {
            self.last_error = err;
        }

        if let Some(frame) = update.latest_frame {
            self.frame_size = frame.source_size;
            self.texture_crop = frame.captured_crop;
            let expected_res = frame.image.resolution();
            if let Some(tex) = &mut self.texture {
                if tex.resolution() == expected_res {
                    tex.set_partial([0, 0], frame.image, egui::TextureOptions::LINEAR);
                } else {
                    tex.set(frame.image, egui::TextureOptions::LINEAR);
                }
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
        let prev_size = self.last_window_rect.map(|(_, s)| s);
        let size_changed = prev_size.is_some_and(|ps| (size - ps).length_sq() > 1.0);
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

            let matched_expected = self
                .expected_inner_size
                .is_some_and(|exp| (size - exp).length_sq() <= 4.0);
            if matched_expected {
                self.expected_inner_size = None;
            } else if size_changed && !self.suppress_geometry_dirty {
                self.sync_scale_from_size(size);
                if self.config.lock_aspect_ratio && self.has_real_dimensions() {
                    let anchor = self
                        .pending_aspect_snap
                        .map(|(_, _, a)| a)
                        .unwrap_or(prev_size);
                    self.pending_aspect_snap = Some((Instant::now(), size, anchor));
                    ctx.request_repaint_after(ASPECT_SNAP_DEBOUNCE);
                }
            }

            if self.suppress_geometry_dirty {
                self.suppress_geometry_dirty = false;
            } else {
                self.mark_dirty();
            }
        }
    }

    fn maybe_snap_aspect_ratio(&mut self, ctx: &egui::Context) {
        if !self.config.lock_aspect_ratio {
            self.pending_aspect_snap = None;
            return;
        }
        let Some((since, cur_size, anchor)) = self.pending_aspect_snap else {
            return;
        };
        if ctx.input(|i| i.pointer.any_down()) {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        let elapsed = since.elapsed();
        if elapsed < ASPECT_SNAP_DEBOUNCE {
            ctx.request_repaint_after(ASPECT_SNAP_DEBOUNCE - elapsed);
            return;
        }
        self.pending_aspect_snap = None;
        if self.has_real_dimensions() {
            let snapped = snap_window_size_to_aspect(
                cur_size,
                anchor,
                self.active_aspect_ratio(),
                self.status_bar_height(),
                MIN_WINDOW_SIZE,
            );
            if (snapped - cur_size).length_sq() > 2.0 {
                self.send_inner_size(ctx, snapped);
                self.sync_scale_from_size(snapped);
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
                ShortcutAction::ToggleAspectLock => self.toggle_aspect_lock(ctx),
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
        self.actual_fps = self.worker.actual_fps();
        self.handle_keyboard(ctx);
        self.track_window_geometry(ctx);
        self.maybe_snap_aspect_ratio(ctx);
        self.handle_click_through_focus(ctx);
        self.maybe_save_config();

        #[cfg(any(target_os = "macos", target_os = "windows"))]
        self.sync_native_opacity(frame);
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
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

        #[cfg(any(target_os = "macos", target_os = "windows"))]
        self.sync_native_opacity(frame);
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let _ = frame;
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            if visuals.dark_mode {
                egui::Color32::from_rgb(10, 10, 14).to_normalized_gamma_f32()
            } else {
                egui::Color32::from_rgb(232, 234, 240).to_normalized_gamma_f32()
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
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

fn compute_effective_scale(eff_w: f32, eff_h: f32, inner_size: Vec2, bar_h: f32) -> f32 {
    let avail_w = inner_size.x.max(1.0);
    let avail_h = (inner_size.y - bar_h).max(1.0);
    (eff_w / avail_w)
        .max(eff_h / avail_h)
        .clamp(MIN_SCALE, MAX_SCALE)
}

fn step_scale(current: f32, delta: f32) -> f32 {
    let next = if delta < 0.0 {
        (current / SCALE_STEP - 1e-3).floor() * SCALE_STEP
    } else if delta > 0.0 {
        (current / SCALE_STEP + 1e-3).ceil() * SCALE_STEP
    } else {
        current
    };
    next.clamp(MIN_SCALE, MAX_SCALE)
}

fn snap_window_size_to_aspect(
    size: Vec2,
    anchor_size: Option<Vec2>,
    aspect: f32,
    bar_h: f32,
    min_size: Vec2,
) -> Vec2 {
    if !aspect.is_finite() || aspect <= 0.0 {
        return size;
    }
    let drive_from_height = anchor_size
        .is_some_and(|anchor| (size.y - anchor.y).abs() > (size.x - anchor.x).abs() + 0.5);

    let (mut w, mut h) = if drive_from_height {
        let preview_h = (size.y - bar_h).max(1.0);
        (preview_h * aspect, preview_h + bar_h)
    } else {
        (size.x, size.x / aspect + bar_h)
    };

    let min_w = min_size.x.max((min_size.y - bar_h).max(1.0) * aspect);
    if w < min_w {
        w = min_w;
        h = w / aspect + bar_h;
    }
    Vec2::new(w.round(), h.round())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_scale_matches_fitted_preview() {
        // Exact 1920x1080 at scale 3.0 with 24px status bar -> 640x384.
        let s = compute_effective_scale(1920.0, 1080.0, Vec2::new(640.0, 384.0), 24.0);
        assert!((s - 3.0).abs() < 1e-4);

        // Wider window than 16:9 stays limited by height (1080 / 360 = 3.0).
        let s_wide = compute_effective_scale(1920.0, 1080.0, Vec2::new(960.0, 384.0), 24.0);
        assert!((s_wide - 3.0).abs() < 1e-4);

        // Clamped within [MIN_SCALE, MAX_SCALE].
        assert_eq!(
            compute_effective_scale(1920.0, 1080.0, Vec2::new(3000.0, 2000.0), 0.0),
            MIN_SCALE
        );
        assert_eq!(
            compute_effective_scale(1920.0, 1080.0, Vec2::new(100.0, 50.0), 0.0),
            MAX_SCALE
        );
    }

    #[test]
    fn step_scale_snaps_to_half_steps() {
        assert!((step_scale(3.0, -SCALE_STEP) - 2.5).abs() < 1e-4);
        assert!((step_scale(3.0, SCALE_STEP) - 3.5).abs() < 1e-4);
        assert!((step_scale(3.2, -SCALE_STEP) - 3.0).abs() < 1e-4);
        assert!((step_scale(3.2, SCALE_STEP) - 3.5).abs() < 1e-4);
        assert_eq!(step_scale(MIN_SCALE, -SCALE_STEP), MIN_SCALE);
        assert_eq!(step_scale(MAX_SCALE, SCALE_STEP), MAX_SCALE);
    }

    #[test]
    fn snap_window_size_respects_dominant_axis_and_bar() {
        let aspect = 16.0 / 9.0;
        let min_size = Vec2::new(160.0, 100.0);

        // Dragged wider -> width drives height.
        let horiz = snap_window_size_to_aspect(
            Vec2::new(800.0, 384.0),
            Some(Vec2::new(640.0, 384.0)),
            aspect,
            24.0,
            min_size,
        );
        assert_eq!(horiz, Vec2::new(800.0, 474.0));

        // Dragged taller -> height drives width (borderless bar_h = 0).
        let vert = snap_window_size_to_aspect(
            Vec2::new(640.0, 540.0),
            Some(Vec2::new(640.0, 360.0)),
            aspect,
            0.0,
            min_size,
        );
        assert_eq!(vert, Vec2::new(960.0, 540.0));

        // Below minimum size -> clamps while keeping exact aspect.
        let tiny = snap_window_size_to_aspect(Vec2::new(80.0, 80.0), None, aspect, 24.0, min_size);
        assert_eq!(tiny, Vec2::new(160.0, 114.0));
    }
}
