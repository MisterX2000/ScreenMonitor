use std::time::{Duration, Instant};

use crate::config::{
    AppConfig, DEFAULT_SCALE, MAX_OPACITY, MAX_SCALE, MIN_OPACITY, MIN_SCALE, OPACITY_STEP,
    REFRESH_PRESETS, SCALE_STEP,
};
use crate::crop::{CropRect, MIN_CROP_SPAN};

pub const STATUS_BAR_HEIGHT: f32 = 24.0;
pub const RESIZE_BORDER: f32 = 6.0;
pub const CONFIG_DEBOUNCE: Duration = Duration::from_millis(500);
pub const ASPECT_SNAP_DEBOUNCE: Duration = Duration::from_millis(150);
pub const TOAST_DURATION: Duration = Duration::from_secs(3);
pub const MIN_WINDOW_SIZE: Size = Size { w: 160.0, h: 100.0 };
pub const DEFAULT_WINDOW_SIZE: Size = Size { w: 640.0, h: 384.0 };
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_URL: &str = "https://github.com/MisterX2000/ScreenMonitor/releases";

pub const HELP_SHORTCUT_ROWS: &[(&str, &str)] = &[
    ("→ / ← or 1-9", "Switch screen (next/prev or direct)"),
    ("↑ / ↓ or PgUp/Dn", "Faster / slower refresh rate"),
    ("+ / - or Scroll", "Larger / smaller window (0 = reset)"),
    ("Space", "Pause / resume preview"),
    ("T", "Toggle TopMost"),
    ("B", "Toggle borderless PiP"),
    ("A", "Toggle aspect ratio lock"),
    ("X", "Toggle click-through (re-focus to exit)"),
    (", / . or [ / ]", "Decrease / increase opacity"),
    ("C / Shift+Drag", "Select crop region"),
    ("Esc / Double-click", "Reset crop (or close overlay)"),
    ("R", "Refresh monitor list"),
    ("Cmd/Ctrl+Shift+R", "Reset settings to defaults"),
    ("Right-click", "Open context menu"),
    ("H / ?", "Toggle this help dialog"),
];

/// Converts internal scale divisor (`1.0`..=`10.0`) to a user-facing percentage (`100`..=`10`).
pub fn scale_to_percent(scale: f32) -> u32 {
    (100.0 / scale.clamp(MIN_SCALE, MAX_SCALE)).round() as u32
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

impl Size {
    pub const fn new(w: f32, h: f32) -> Self {
        Self { w, h }
    }

    pub fn from_array(a: [f32; 2]) -> Self {
        Self { w: a[0], h: a[1] }
    }

    pub fn to_array(self) -> [f32; 2] {
        [self.w, self.h]
    }

    pub fn dist_sq(self, other: Self) -> f32 {
        let dx = self.w - other.w;
        let dy = self.h - other.h;
        dx * dx + dy * dy
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn center(self) -> Point {
        Point::new(self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    #[allow(dead_code)]
    pub fn contains(self, p: Point) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }

    pub fn from_two_points(a: Point, b: Point) -> Self {
        let min_x = a.x.min(b.x);
        let min_y = a.y.min(b.y);
        let max_x = a.x.max(b.x);
        let max_y = a.y.max(b.y);
        Self::new(min_x, min_y, max_x - min_x, max_y - min_y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    #[allow(dead_code)]
    pub fn as_f32(self) -> [f32; 4] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            self.a as f32 / 255.0,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub bar_bg: Rgba,
    pub bar_border: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub preview_bg: Rgba,
    pub pill_bg: Rgba,
    pub pill_fg: Rgba,
    pub crop_fill: Rgba,
    pub crop_stroke: Rgba,
    pub error_bg: Rgba,
    pub error_fg: Rgba,
}

impl ThemePalette {
    pub const fn for_theme(is_dark: bool) -> Self {
        if is_dark {
            Self {
                bar_bg: Rgba::new(20, 20, 26, 240),
                bar_border: Rgba::new(255, 255, 255, 28),
                text: Rgba::rgb(225, 228, 235),
                muted: Rgba::rgb(150, 158, 172),
                accent: Rgba::rgb(110, 190, 255),
                preview_bg: Rgba::rgb(10, 10, 14),
                pill_bg: Rgba::new(15, 15, 20, 210),
                pill_fg: Rgba::rgb(240, 242, 246),
                crop_fill: Rgba::new(110, 190, 255, 45),
                crop_stroke: Rgba::rgb(110, 190, 255),
                error_bg: Rgba::new(120, 28, 28, 220),
                error_fg: Rgba::rgb(255, 255, 255),
            }
        } else {
            Self {
                bar_bg: Rgba::new(242, 243, 247, 246),
                bar_border: Rgba::new(0, 0, 0, 28),
                text: Rgba::rgb(32, 36, 44),
                muted: Rgba::rgb(108, 116, 130),
                accent: Rgba::rgb(10, 102, 210),
                preview_bg: Rgba::rgb(232, 234, 240),
                pill_bg: Rgba::new(18, 20, 26, 210),
                pill_fg: Rgba::rgb(245, 247, 250),
                crop_fill: Rgba::new(10, 102, 210, 45),
                crop_stroke: Rgba::rgb(110, 190, 255),
                error_bg: Rgba::new(140, 32, 32, 225),
                error_fg: Rgba::rgb(255, 255, 255),
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeEdge {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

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
    #[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppAction {
    ResetSettings,
    Escape,
    NextMonitor,
    PrevMonitor,
    SelectMonitor(usize),
    ScaleUp,
    ScaleDown,
    ResetScale,
    SetScaleTenths(u32),
    SlowerRate,
    FasterRate,
    SetRate(usize),
    TogglePause,
    ToggleTopMost,
    ToggleBorderless,
    ToggleAspectLock,
    ToggleClickThrough,
    ToggleCropMode,
    ResetCrop,
    RefreshMonitors,
    ToggleHelp,
    ShowHelp,
    DecreaseOpacity,
    IncreaseOpacity,
    SetOpacityPct(u32),
    ToggleSave,
    OpenReleases,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HostCommand {
    SetTitle(String),
    SetInnerSize(Size),
    SetWindowLevel { top_most: bool },
    SetBorderless(bool),
    SetOpacity(f32),
    SetClickThrough(bool),
    SetShowHelp(bool),
    OpenUrl(&'static str),
    ClearFrame,
    ReconfigureCapture,
    RefreshMonitors,
    RedrawOverlay,
    RedrawStatusBar,
    ToastChanged,
}

/// Core platform-agnostic application state shared by Windows, macOS, and Linux backends.
pub struct CoreState {
    pub config: AppConfig,
    pub session_no_save: bool,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub allow_capture: bool,
    config_dirty_since: Option<Instant>,
    suppress_geometry_dirty: bool,
    pub monitors: Vec<MonitorInfo>,
    pub active_monitor_idx: usize,
    pub frame_size: [u32; 2],
    pub actual_fps: f32,
    pub capture_backend: &'static str,
    pub last_error: Option<String>,
    pub toast: Option<(String, Instant)>,
    pub show_help: bool,
    pub paused: bool,
    pub click_through: bool,
    click_through_armed: bool,
    pub crop_mode: bool,
    pub crop_drag_start: Option<Point>,
    pub crop_drag_current: Option<Point>,
    last_window_rect: Option<(Option<Point>, Size)>,
    expected_inner_size: Option<Size>,
    pending_aspect_snap: Option<(Instant, Size, Option<Size>)>,
    needs_initial_scale_resize: bool,
}

impl CoreState {
    pub fn new(config: AppConfig, session_no_save: bool, allow_capture: bool) -> Self {
        let active_monitor_idx = config.monitor_index;
        let needs_initial_scale_resize = config.window_size.is_none();
        Self {
            config,
            session_no_save,
            allow_capture,
            config_dirty_since: None,
            suppress_geometry_dirty: true,
            monitors: Vec::new(),
            active_monitor_idx,
            frame_size: [1920, 1080],
            actual_fps: 0.0,
            capture_backend: "",
            last_error: None,
            toast: None,
            show_help: false,
            paused: false,
            click_through: false,
            click_through_armed: false,
            crop_mode: false,
            crop_drag_start: None,
            crop_drag_current: None,
            last_window_rect: None,
            expected_inner_size: None,
            pending_aspect_snap: None,
            needs_initial_scale_resize,
        }
    }

    pub fn can_save(&self) -> bool {
        self.config.save_settings && !self.session_no_save
    }

    pub fn current_crop(&self) -> CropRect {
        self.config.crop.unwrap_or_else(CropRect::full)
    }

    pub fn is_cropped(&self) -> bool {
        self.config.crop.is_some_and(|c| !c.is_full())
    }

    pub fn status_bar_height(&self) -> f32 {
        if self.config.borderless {
            0.0
        } else {
            STATUS_BAR_HEIGHT
        }
    }

    pub fn active_monitor(&self) -> Option<&MonitorInfo> {
        self.monitors.get(self.active_monitor_idx)
    }

    pub fn active_dimensions(&self) -> (u32, u32) {
        if let Some(m) = self.active_monitor()
            && m.width > 0
            && m.height > 0
        {
            return (m.width, m.height);
        }
        (self.frame_size[0].max(1), self.frame_size[1].max(1))
    }

    pub fn active_logical_dimensions(&self) -> (f32, f32) {
        if let Some(m) = self.active_monitor()
            && m.width > 0
            && m.height > 0
        {
            // Windows and macOS report physical pixels here while window sizing uses logical
            // pixels; on Linux, X11/Wayland logical window sizing matches reported monitor dimensions.
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            {
                let scale = m.scale_factor();
                return (m.width as f32 / scale, m.height as f32 / scale);
            }
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            {
                return (m.width as f32, m.height as f32);
            }
        }
        let (w, h) = self.active_dimensions();
        (w as f32, h as f32)
    }

    pub fn has_real_dimensions(&self) -> bool {
        !self.monitors.is_empty()
    }

    pub fn active_crop_logical_size(&self) -> (f32, f32) {
        let (raw_w, raw_h) = self.active_logical_dimensions();
        let crop = self.current_crop();
        (
            raw_w * crop.width().max(MIN_CROP_SPAN),
            raw_h * crop.height().max(MIN_CROP_SPAN),
        )
    }

    pub fn active_aspect_ratio(&self) -> f32 {
        let (raw_w, raw_h) = self.active_dimensions();
        self.current_crop().aspect_ratio(raw_w, raw_h)
    }

    pub fn window_title(&self) -> String {
        let idx = self.active_monitor_idx + 1;
        let crop_suffix = if self.is_cropped() { " (Cropped)" } else { "" };
        let pause_suffix = if self.paused { " [Paused]" } else { "" };
        format!("ScreenMonitor - {idx}{crop_suffix}{pause_suffix}")
    }

    pub fn initial_window_size(&self) -> Size {
        self.config
            .window_size
            .map(Size::from_array)
            .unwrap_or(DEFAULT_WINDOW_SIZE)
    }

    pub fn toast_visual(&self) -> Option<(&str, f32)> {
        let (msg, created) = self.toast.as_ref()?;
        let elapsed = created.elapsed();
        if elapsed >= TOAST_DURATION {
            return None;
        }
        let remain = (TOAST_DURATION - elapsed).as_secs_f32();
        let fade = (remain / 0.5).clamp(0.0, 1.0);
        Some((msg.as_str(), fade))
    }

    pub fn tick_toast(&mut self) -> bool {
        if let Some((_, created)) = &self.toast
            && created.elapsed() >= TOAST_DURATION
        {
            self.toast = None;
            return true;
        }
        false
    }

    pub fn mark_dirty(&mut self) {
        if self.can_save() {
            self.config_dirty_since = Some(Instant::now());
        }
    }

    pub fn maybe_save_config(&mut self) -> bool {
        if !self.can_save() {
            self.config_dirty_since = None;
            return false;
        }
        if let Some(since) = self.config_dirty_since
            && since.elapsed() >= CONFIG_DEBOUNCE
        {
            self.config.save();
            self.config_dirty_since = None;
            return true;
        }
        false
    }

    pub fn save_on_exit(&self) {
        if self.can_save() {
            self.config.save();
        }
    }

    pub fn show_toast(&mut self, msg: impl Into<String>, cmds: &mut Vec<HostCommand>) {
        self.toast = Some((msg.into(), Instant::now()));
        cmds.push(HostCommand::ToastChanged);
        cmds.push(HostCommand::RedrawOverlay);
    }

    pub fn set_monitors(&mut self, monitors: Vec<MonitorInfo>, cmds: &mut Vec<HostCommand>) {
        if monitors.is_empty() {
            self.monitors = monitors;
            cmds.push(HostCommand::SetTitle(self.window_title()));
            cmds.push(HostCommand::RedrawStatusBar);
            return;
        }

        let prev_active = self
            .active_monitor()
            .map(|m| (m.id, m.width, m.height, m.scale_factor_milli));
        let new_idx = resolve_monitor_index(
            &monitors,
            self.config.monitor_id,
            self.config.monitor_name.as_deref(),
            self.config.monitor_index,
        );
        let new_mon = monitors[new_idx].clone();
        let switched_by_disconnect = prev_active.is_some_and(|(pid, _, _, _)| new_mon.id != pid);
        let same_mon_changed = prev_active.is_some_and(|(pid, pw, ph, psf)| {
            new_mon.id == pid
                && (new_mon.width != pw
                    || new_mon.height != ph
                    || new_mon.scale_factor_milli != psf)
        });
        let orientation_changed = prev_active.is_some_and(|(pid, pw, ph, _)| {
            new_mon.id == pid && ((pw > ph) != (new_mon.width > new_mon.height))
        });

        self.monitors = monitors;
        self.active_monitor_idx = new_idx;
        self.frame_size = [new_mon.width.max(1), new_mon.height.max(1)];

        if switched_by_disconnect {
            self.config.monitor_index = new_idx;
            self.config.monitor_id = Some(new_mon.id);
            self.config.monitor_name = Some(new_mon.name.clone());
            self.config.crop = None;
            self.crop_mode = false;
            self.crop_drag_start = None;
            self.crop_drag_current = None;
            self.needs_initial_scale_resize = false;
            self.apply_scale_resize(cmds);
            cmds.push(HostCommand::ClearFrame);
            self.mark_dirty();
            self.show_toast(
                format!("Monitor disconnected — switched to Screen {}", new_idx + 1),
                cmds,
            );
        } else if same_mon_changed {
            self.config.crop = None;
            self.crop_mode = false;
            self.crop_drag_start = None;
            self.crop_drag_current = None;
            self.needs_initial_scale_resize = false;
            self.apply_scale_resize(cmds);
            cmds.push(HostCommand::ClearFrame);
            self.mark_dirty();
            let msg = if orientation_changed {
                format!("Display rotated ({}×{})", new_mon.width, new_mon.height)
            } else {
                format!("Display resized ({}×{})", new_mon.width, new_mon.height)
            };
            self.show_toast(msg, cmds);
        } else if self.needs_initial_scale_resize {
            self.needs_initial_scale_resize = false;
            self.apply_scale_resize(cmds);
        }
        cmds.push(HostCommand::SetTitle(self.window_title()));
        cmds.push(HostCommand::RedrawStatusBar);
        cmds.push(HostCommand::ReconfigureCapture);
    }

    pub fn set_error(&mut self, err: Option<String>, cmds: &mut Vec<HostCommand>) {
        if self.last_error != err {
            self.last_error = err;
            cmds.push(HostCommand::RedrawOverlay);
        }
    }

    pub fn current_inner_size(&self) -> Size {
        self.last_window_rect
            .map(|(_, s)| s)
            .unwrap_or_else(|| self.initial_window_size())
    }

    fn sync_scale_from_size(&mut self, inner_size: Size) {
        if !self.has_real_dimensions() {
            return;
        }
        let (eff_w, eff_h) = self.active_crop_logical_size();
        self.config.scale =
            compute_effective_scale(eff_w, eff_h, inner_size, self.status_bar_height());
    }

    fn send_inner_size(&mut self, size: Size, cmds: &mut Vec<HostCommand>) {
        self.expected_inner_size = Some(size);
        self.pending_aspect_snap = None;
        cmds.push(HostCommand::SetInnerSize(size));
    }

    pub fn apply_scale_resize(&mut self, cmds: &mut Vec<HostCommand>) {
        let (eff_w, eff_h) = self.active_crop_logical_size();
        let bar_h = self.status_bar_height();
        let raw_target = Size::new(eff_w / self.config.scale, eff_h / self.config.scale + bar_h);
        let target = snap_window_size_to_aspect(
            raw_target,
            None,
            eff_w / eff_h.max(1.0),
            bar_h,
            MIN_WINDOW_SIZE,
        );
        self.send_inner_size(target, cmds);
    }

    pub fn select_monitor(&mut self, new_idx: usize, cmds: &mut Vec<HostCommand>) {
        if self.monitors.is_empty() {
            return;
        }
        let idx = new_idx % self.monitors.len();
        let info = self.monitors[idx].clone();
        self.active_monitor_idx = idx;
        self.frame_size = [info.width.max(1), info.height.max(1)];
        self.config.monitor_index = idx;
        self.config.monitor_id = Some(info.id);
        self.config.monitor_name = Some(info.name.clone());
        self.config.crop = None;
        self.crop_mode = false;
        self.crop_drag_start = None;
        self.crop_drag_current = None;
        self.apply_scale_resize(cmds);
        cmds.push(HostCommand::ClearFrame);
        cmds.push(HostCommand::SetTitle(self.window_title()));
        cmds.push(HostCommand::ReconfigureCapture);
        cmds.push(HostCommand::RedrawStatusBar);
        cmds.push(HostCommand::RedrawOverlay);
        self.mark_dirty();
        self.show_toast(
            format!("Screen {}/{}: {}", idx + 1, self.monitors.len(), info.name),
            cmds,
        );
    }

    pub fn select_monitor_direct(&mut self, idx: usize, cmds: &mut Vec<HostCommand>) {
        if idx < self.monitors.len() && idx != self.active_monitor_idx {
            self.select_monitor(idx, cmds);
        }
    }

    pub fn cycle_monitor(&mut self, delta: isize, cmds: &mut Vec<HostCommand>) {
        let len = self.monitors.len();
        if len <= 1 {
            return;
        }
        let next = (self.active_monitor_idx as isize + delta).rem_euclid(len as isize) as usize;
        self.select_monitor(next, cmds);
    }

    pub fn set_scale(&mut self, scale: f32, cmds: &mut Vec<HostCommand>) {
        let clamped = scale.clamp(MIN_SCALE, MAX_SCALE);
        self.config.scale = clamped;
        self.apply_scale_resize(cmds);
        cmds.push(HostCommand::RedrawStatusBar);
        self.mark_dirty();
        self.show_toast(format!("Size: {}%", scale_to_percent(clamped)), cmds);
    }

    pub fn reset_scale(&mut self, cmds: &mut Vec<HostCommand>) {
        self.set_scale(DEFAULT_SCALE, cmds);
    }

    pub fn toggle_pause(&mut self, cmds: &mut Vec<HostCommand>) {
        self.paused = !self.paused;
        cmds.push(HostCommand::SetTitle(self.window_title()));
        cmds.push(HostCommand::ReconfigureCapture);
        cmds.push(HostCommand::RedrawStatusBar);
        cmds.push(HostCommand::RedrawOverlay);
        self.show_toast(
            if self.paused {
                "Preview paused (Space to resume)"
            } else {
                "Preview resumed"
            },
            cmds,
        );
    }

    pub fn adjust_scale(&mut self, delta: f32, cmds: &mut Vec<HostCommand>) {
        let next = step_scale(self.config.scale, delta);
        if (next - self.config.scale).abs() > 1e-3 {
            self.set_scale(next, cmds);
        }
    }

    pub fn set_refresh_index(&mut self, index: usize, cmds: &mut Vec<HostCommand>) {
        let clamped = index.min(REFRESH_PRESETS.len().saturating_sub(1));
        if clamped != self.config.refresh_index {
            self.config.refresh_index = clamped;
            let preset = self.config.refresh_preset();
            cmds.push(HostCommand::ReconfigureCapture);
            cmds.push(HostCommand::RedrawStatusBar);
            self.mark_dirty();
            self.show_toast(format!("Rate: {}", preset.label), cmds);
        }
    }

    pub fn cycle_refresh_rate(&mut self, delta: isize, cmds: &mut Vec<HostCommand>) {
        let max_idx = REFRESH_PRESETS.len().saturating_sub(1) as isize;
        let next = (self.config.refresh_index as isize + delta).clamp(0, max_idx) as usize;
        self.set_refresh_index(next, cmds);
    }

    pub fn toggle_top_most(&mut self, cmds: &mut Vec<HostCommand>) {
        let enabled = !self.config.top_most;
        self.config.top_most = enabled;
        cmds.push(HostCommand::SetWindowLevel { top_most: enabled });
        cmds.push(HostCommand::RedrawStatusBar);
        self.mark_dirty();
        self.show_toast(if enabled { "TopMost ON" } else { "TopMost OFF" }, cmds);
    }

    pub fn toggle_borderless(&mut self, cmds: &mut Vec<HostCommand>) {
        let cur = self.current_inner_size();
        self.config.borderless = !self.config.borderless;
        cmds.push(HostCommand::SetBorderless(self.config.borderless));

        let target_h = if self.config.borderless {
            (cur.h - STATUS_BAR_HEIGHT).max(MIN_WINDOW_SIZE.h)
        } else {
            cur.h + STATUS_BAR_HEIGHT
        };
        let mut target = Size::new(cur.w.max(MIN_WINDOW_SIZE.w), target_h);
        if self.config.lock_aspect_ratio && self.has_real_dimensions() {
            target = snap_window_size_to_aspect(
                target,
                None,
                self.active_aspect_ratio(),
                self.status_bar_height(),
                MIN_WINDOW_SIZE,
            );
        }
        self.send_inner_size(target, cmds);
        self.sync_scale_from_size(target);
        cmds.push(HostCommand::RedrawStatusBar);
        cmds.push(HostCommand::RedrawOverlay);
        cmds.push(HostCommand::ReconfigureCapture);
        self.mark_dirty();
        self.show_toast(
            if self.config.borderless {
                "Borderless PiP ON (drag to move, B to exit)"
            } else {
                "Borderless PiP OFF"
            },
            cmds,
        );
    }

    pub fn toggle_aspect_lock(&mut self, cmds: &mut Vec<HostCommand>) {
        self.config.lock_aspect_ratio = !self.config.lock_aspect_ratio;
        if self.config.lock_aspect_ratio {
            if self.has_real_dimensions() {
                let cur = self.current_inner_size();
                let snapped = snap_window_size_to_aspect(
                    cur,
                    None,
                    self.active_aspect_ratio(),
                    self.status_bar_height(),
                    MIN_WINDOW_SIZE,
                );
                if snapped.dist_sq(cur) > 2.0 {
                    self.send_inner_size(snapped, cmds);
                    self.sync_scale_from_size(snapped);
                }
            }
        } else {
            self.pending_aspect_snap = None;
        }
        cmds.push(HostCommand::RedrawStatusBar);
        self.mark_dirty();
        self.show_toast(
            if self.config.lock_aspect_ratio {
                "Aspect ratio lock ON"
            } else {
                "Aspect ratio lock OFF"
            },
            cmds,
        );
    }

    pub fn set_click_through(&mut self, enabled: bool, cmds: &mut Vec<HostCommand>) {
        self.click_through = enabled;
        self.click_through_armed = false;
        if enabled && !self.config.top_most {
            self.config.top_most = true;
            cmds.push(HostCommand::SetWindowLevel { top_most: true });
            self.mark_dirty();
        }
        cmds.push(HostCommand::SetClickThrough(enabled));
        cmds.push(HostCommand::SetOpacity(self.config.opacity));
        cmds.push(HostCommand::RedrawStatusBar);
        self.show_toast(
            if enabled {
                "Click-through ON — Alt/Cmd+Tab or click taskbar icon to exit"
            } else {
                "Click-through OFF"
            },
            cmds,
        );
    }

    pub fn on_focus_changed(&mut self, focused: bool, cmds: &mut Vec<HostCommand>) {
        if !self.click_through {
            return;
        }
        if !focused {
            self.click_through_armed = true;
        } else if self.click_through_armed {
            self.set_click_through(false, cmds);
        }
    }

    pub fn set_opacity(&mut self, opacity: f32, cmds: &mut Vec<HostCommand>) {
        let clamped = opacity.clamp(MIN_OPACITY, MAX_OPACITY);
        if (clamped - self.config.opacity).abs() > 0.001 {
            self.config.opacity = clamped;
            cmds.push(HostCommand::SetOpacity(clamped));
            cmds.push(HostCommand::RedrawStatusBar);
            self.mark_dirty();
            self.show_toast(
                format!("Opacity: {}%", (clamped * 100.0).round() as u32),
                cmds,
            );
        }
    }

    pub fn toggle_crop_mode(&mut self, cmds: &mut Vec<HostCommand>) {
        self.crop_mode = !self.crop_mode;
        self.crop_drag_start = None;
        self.crop_drag_current = None;
        cmds.push(HostCommand::RedrawOverlay);
        self.show_toast(
            if self.crop_mode {
                "Crop mode — drag to select region (Esc to cancel)"
            } else {
                "Crop mode cancelled"
            },
            cmds,
        );
    }

    pub fn finish_crop_selection(
        &mut self,
        fit: Rect,
        a: Point,
        b: Point,
        cmds: &mut Vec<HostCommand>,
    ) {
        self.crop_drag_start = None;
        self.crop_drag_current = None;
        let rel = CropRect {
            min_x: (a.x - fit.x) / fit.w.max(1.0),
            min_y: (a.y - fit.y) / fit.h.max(1.0),
            max_x: (b.x - fit.x) / fit.w.max(1.0),
            max_y: (b.y - fit.y) / fit.h.max(1.0),
        };
        if let Some(new_crop) = self.current_crop().sub_crop(rel) {
            self.config.crop = Some(new_crop);
            self.crop_mode = false;
            self.apply_scale_resize(cmds);
            cmds.push(HostCommand::SetTitle(self.window_title()));
            cmds.push(HostCommand::ReconfigureCapture);
            cmds.push(HostCommand::RedrawStatusBar);
            cmds.push(HostCommand::RedrawOverlay);
            self.mark_dirty();
            self.show_toast("Region cropped (Esc or double-click to reset)", cmds);
        } else {
            cmds.push(HostCommand::RedrawOverlay);
        }
    }

    pub fn reset_crop(&mut self, cmds: &mut Vec<HostCommand>) {
        if self.is_cropped() || self.crop_mode {
            self.config.crop = None;
            self.crop_mode = false;
            self.crop_drag_start = None;
            self.crop_drag_current = None;
            self.apply_scale_resize(cmds);
            cmds.push(HostCommand::SetTitle(self.window_title()));
            cmds.push(HostCommand::ReconfigureCapture);
            cmds.push(HostCommand::RedrawStatusBar);
            cmds.push(HostCommand::RedrawOverlay);
            self.mark_dirty();
            self.show_toast("Crop reset", cmds);
        }
    }

    pub fn toggle_help(&mut self, cmds: &mut Vec<HostCommand>) {
        self.show_help = !self.show_help;
        cmds.push(HostCommand::SetShowHelp(self.show_help));
        cmds.push(HostCommand::RedrawStatusBar);
    }

    pub fn set_show_help(&mut self, show: bool, cmds: &mut Vec<HostCommand>) {
        if self.show_help != show {
            self.show_help = show;
            cmds.push(HostCommand::SetShowHelp(show));
            cmds.push(HostCommand::RedrawStatusBar);
        }
    }

    pub fn set_save_settings(&mut self, enabled: bool, cmds: &mut Vec<HostCommand>) {
        self.config.save_settings = enabled;
        if enabled {
            self.session_no_save = false;
            self.config.save();
            self.config_dirty_since = None;
            self.show_toast("Settings saving enabled", cmds);
        } else {
            self.config_dirty_since = None;
            if !self.session_no_save {
                AppConfig::save_disabled_marker();
            }
            self.show_toast(
                "Settings saving disabled (future launches start fresh)",
                cmds,
            );
        }
    }

    pub fn reset_settings(&mut self, cmds: &mut Vec<HostCommand>) {
        AppConfig::delete_file();
        let keep_restore_token = self.config.wayland_restore_token.clone();
        self.config = AppConfig {
            wayland_restore_token: keep_restore_token,
            ..AppConfig::default()
        };
        self.config_dirty_since = None;
        self.suppress_geometry_dirty = true;
        self.last_window_rect = None;
        self.expected_inner_size = None;
        self.pending_aspect_snap = None;
        self.crop_mode = false;
        self.crop_drag_start = None;
        self.crop_drag_current = None;
        self.paused = false;

        if self.click_through {
            self.click_through = false;
            self.click_through_armed = false;
            cmds.push(HostCommand::SetClickThrough(false));
        }

        cmds.push(HostCommand::SetWindowLevel { top_most: false });
        cmds.push(HostCommand::SetBorderless(false));
        cmds.push(HostCommand::SetOpacity(self.config.opacity));

        if !self.monitors.is_empty() {
            self.active_monitor_idx = 0;
            self.frame_size = [
                self.monitors[0].width.max(1),
                self.monitors[0].height.max(1),
            ];
        } else {
            self.active_monitor_idx = 0;
        }
        cmds.push(HostCommand::ClearFrame);
        cmds.push(HostCommand::ReconfigureCapture);
        self.apply_scale_resize(cmds);
        cmds.push(HostCommand::SetTitle(self.window_title()));
        cmds.push(HostCommand::RedrawStatusBar);
        cmds.push(HostCommand::RedrawOverlay);
        self.show_toast("Settings reset to defaults", cmds);
    }

    pub fn handle_action(&mut self, action: AppAction, cmds: &mut Vec<HostCommand>) {
        match action {
            AppAction::ResetSettings => self.reset_settings(cmds),
            AppAction::Escape => {
                if self.show_help {
                    self.set_show_help(false, cmds);
                } else if self.crop_mode || self.crop_drag_start.is_some() {
                    self.crop_mode = false;
                    self.crop_drag_start = None;
                    self.crop_drag_current = None;
                    cmds.push(HostCommand::RedrawOverlay);
                } else if self.is_cropped() {
                    self.reset_crop(cmds);
                }
            }
            AppAction::NextMonitor => self.cycle_monitor(1, cmds),
            AppAction::PrevMonitor => self.cycle_monitor(-1, cmds),
            AppAction::SelectMonitor(idx) => self.select_monitor_direct(idx, cmds),
            AppAction::ScaleUp => self.adjust_scale(-SCALE_STEP, cmds),
            AppAction::ScaleDown => self.adjust_scale(SCALE_STEP, cmds),
            AppAction::ResetScale => self.reset_scale(cmds),
            AppAction::SetScaleTenths(t) => self.set_scale(t as f32 / 10.0, cmds),
            AppAction::SlowerRate => self.cycle_refresh_rate(1, cmds),
            AppAction::FasterRate => self.cycle_refresh_rate(-1, cmds),
            AppAction::SetRate(idx) => self.set_refresh_index(idx, cmds),
            AppAction::TogglePause => self.toggle_pause(cmds),
            AppAction::ToggleTopMost => self.toggle_top_most(cmds),
            AppAction::ToggleBorderless => self.toggle_borderless(cmds),
            AppAction::ToggleAspectLock => self.toggle_aspect_lock(cmds),
            AppAction::ToggleClickThrough => {
                self.set_click_through(!self.click_through, cmds);
            }
            AppAction::ToggleCropMode => self.toggle_crop_mode(cmds),
            AppAction::ResetCrop => self.reset_crop(cmds),
            AppAction::RefreshMonitors => {
                cmds.push(HostCommand::RefreshMonitors);
                self.show_toast("Refreshing monitors…", cmds);
            }
            AppAction::ToggleHelp => self.toggle_help(cmds),
            AppAction::ShowHelp => self.set_show_help(true, cmds),
            AppAction::DecreaseOpacity => {
                self.set_opacity(self.config.opacity - OPACITY_STEP, cmds);
            }
            AppAction::IncreaseOpacity => {
                self.set_opacity(self.config.opacity + OPACITY_STEP, cmds);
            }
            AppAction::SetOpacityPct(pct) => {
                self.set_opacity(pct as f32 / 100.0, cmds);
            }
            AppAction::ToggleSave => self.set_save_settings(!self.can_save(), cmds),
            AppAction::OpenReleases => cmds.push(HostCommand::OpenUrl(RELEASES_URL)),
        }
    }

    pub fn on_window_geometry(
        &mut self,
        pos: Option<Point>,
        size: Size,
        maximized_or_minimized: bool,
        cmds: &mut Vec<HostCommand>,
    ) {
        if maximized_or_minimized || size.w < MIN_WINDOW_SIZE.w || size.h < MIN_WINDOW_SIZE.h {
            return;
        }
        let prev_size = self.last_window_rect.map(|(_, s)| s);
        let size_changed = prev_size.is_some_and(|ps| size.dist_sq(ps) > 1.0);
        let changed = match self.last_window_rect {
            None => true,
            Some((prev_pos, prev_s)) => {
                size.dist_sq(prev_s) > 1.0
                    || match (pos, prev_pos) {
                        (Some(a), Some(b)) => {
                            let dx = a.x - b.x;
                            let dy = a.y - b.y;
                            dx * dx + dy * dy > 1.0
                        }
                        _ => false,
                    }
            }
        };
        if !changed {
            return;
        }

        self.last_window_rect = Some((pos, size));
        if let Some(p) = pos {
            self.config.window_pos = Some([p.x, p.y]);
        }
        self.config.window_size = Some(size.to_array());

        let matched_expected = self
            .expected_inner_size
            .is_some_and(|exp| size.dist_sq(exp) <= 4.0);
        if matched_expected {
            self.expected_inner_size = None;
        } else if size_changed && !self.suppress_geometry_dirty {
            self.sync_scale_from_size(size);
            cmds.push(HostCommand::RedrawStatusBar);
            if self.config.lock_aspect_ratio && self.has_real_dimensions() {
                let anchor = self
                    .pending_aspect_snap
                    .map(|(_, _, a)| a)
                    .unwrap_or(prev_size);
                self.pending_aspect_snap = Some((Instant::now(), size, anchor));
            }
        }

        if size_changed {
            cmds.push(HostCommand::ReconfigureCapture);
        }

        if self.suppress_geometry_dirty {
            self.suppress_geometry_dirty = false;
        } else {
            self.mark_dirty();
        }
    }

    pub fn maybe_snap_aspect_ratio(&mut self, pointer_down: bool, cmds: &mut Vec<HostCommand>) {
        if !self.config.lock_aspect_ratio {
            self.pending_aspect_snap = None;
            return;
        }
        let Some((since, cur_size, anchor)) = self.pending_aspect_snap else {
            return;
        };
        if pointer_down || since.elapsed() < ASPECT_SNAP_DEBOUNCE {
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
            if snapped.dist_sq(cur_size) > 2.0 {
                self.send_inner_size(snapped, cmds);
                self.sync_scale_from_size(snapped);
                cmds.push(HostCommand::RedrawStatusBar);
                self.mark_dirty();
            }
        }
    }

    pub fn needs_aspect_snap_timer(&self) -> bool {
        self.pending_aspect_snap.is_some()
    }

    pub fn needs_config_save_timer(&self) -> bool {
        self.can_save() && self.config_dirty_since.is_some()
    }

    pub fn needs_toast_timer(&self) -> bool {
        self.toast.is_some()
    }
}

pub fn fit_aspect(bounds: Rect, aspect: f32) -> Rect {
    if bounds.w <= 0.0 || bounds.h <= 0.0 || aspect <= 0.0 || !aspect.is_finite() {
        return bounds;
    }
    let bounds_aspect = bounds.w / bounds.h;
    let (w, h) = if bounds_aspect > aspect {
        (bounds.h * aspect, bounds.h)
    } else {
        (bounds.w, bounds.w / aspect)
    };
    let c = bounds.center();
    Rect::new(c.x - w * 0.5, c.y - h * 0.5, w, h)
}

pub fn clamp_point(pos: Point, rect: Rect) -> Point {
    Point::new(
        pos.x.clamp(rect.x, rect.right()),
        pos.y.clamp(rect.y, rect.bottom()),
    )
}

pub fn hit_test_resize_edge(pos: Point, bounds: Rect, border: f32) -> Option<ResizeEdge> {
    let left = (pos.x - bounds.x) < border;
    let right = (bounds.right() - pos.x) < border;
    let top = (pos.y - bounds.y) < border;
    let bottom = (bounds.bottom() - pos.y) < border;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(ResizeEdge::TopLeft),
        (_, true, true, _) => Some(ResizeEdge::TopRight),
        (true, _, _, true) => Some(ResizeEdge::BottomLeft),
        (_, true, _, true) => Some(ResizeEdge::BottomRight),
        (true, _, _, _) => Some(ResizeEdge::Left),
        (_, true, _, _) => Some(ResizeEdge::Right),
        (_, _, true, _) => Some(ResizeEdge::Top),
        (_, _, _, true) => Some(ResizeEdge::Bottom),
        _ => None,
    }
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
pub fn fit_capture_size(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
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

pub fn update_fps_ema(current_ema: f32, dt_secs: f32) -> f32 {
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

pub fn compute_effective_scale(eff_w: f32, eff_h: f32, inner_size: Size, bar_h: f32) -> f32 {
    let avail_w = inner_size.w.max(1.0);
    let avail_h = (inner_size.h - bar_h).max(1.0);
    (eff_w / avail_w)
        .max(eff_h / avail_h)
        .clamp(MIN_SCALE, MAX_SCALE)
}

pub fn step_scale(current: f32, delta: f32) -> f32 {
    let next = if delta < 0.0 {
        (current / SCALE_STEP - 1e-3).floor() * SCALE_STEP
    } else if delta > 0.0 {
        (current / SCALE_STEP + 1e-3).ceil() * SCALE_STEP
    } else {
        current
    };
    next.clamp(MIN_SCALE, MAX_SCALE)
}

pub fn snap_window_size_to_aspect(
    size: Size,
    anchor_size: Option<Size>,
    aspect: f32,
    bar_h: f32,
    min_size: Size,
) -> Size {
    if !aspect.is_finite() || aspect <= 0.0 {
        return size;
    }
    let drive_from_height = anchor_size
        .is_some_and(|anchor| (size.h - anchor.h).abs() > (size.w - anchor.w).abs() + 0.5);

    let (mut w, mut h) = if drive_from_height {
        let preview_h = (size.h - bar_h).max(1.0);
        (preview_h * aspect, preview_h + bar_h)
    } else {
        (size.w, size.w / aspect + bar_h)
    };

    let min_w = min_size.w.max((min_size.h - bar_h).max(1.0) * aspect);
    if w < min_w {
        w = min_w;
        h = w / aspect + bar_h;
    }
    Size::new(w.round(), h.round())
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
    fn fit_aspect_letterboxes_and_pillarboxes() {
        let bounds = Rect::new(0.0, 0.0, 800.0, 600.0);
        let wide = fit_aspect(bounds, 2.0);
        assert!((wide.w - 800.0).abs() < 1e-3);
        assert!((wide.h - 400.0).abs() < 1e-3);
        assert!((wide.center().x - bounds.center().x).abs() < 1e-3);
        assert!((wide.center().y - bounds.center().y).abs() < 1e-3);

        let tall = fit_aspect(bounds, 1.0);
        assert!((tall.w - 600.0).abs() < 1e-3);
        assert!((tall.h - 600.0).abs() < 1e-3);
        assert!((tall.center().x - bounds.center().x).abs() < 1e-3);
    }

    #[test]
    fn clamp_point_keeps_point_inside_rect() {
        let rect = Rect::new(10.0, 20.0, 100.0, 200.0);
        assert_eq!(
            clamp_point(Point::new(-5.0, 300.0), rect),
            Point::new(10.0, 220.0)
        );
        assert_eq!(
            clamp_point(Point::new(50.0, 80.0), rect),
            Point::new(50.0, 80.0)
        );
    }

    #[test]
    fn hit_test_resize_detects_edges_and_corners() {
        let bounds = Rect::new(0.0, 0.0, 200.0, 100.0);
        assert_eq!(
            hit_test_resize_edge(Point::new(2.0, 2.0), bounds, 6.0),
            Some(ResizeEdge::TopLeft)
        );
        assert_eq!(
            hit_test_resize_edge(Point::new(198.0, 98.0), bounds, 6.0),
            Some(ResizeEdge::BottomRight)
        );
        assert_eq!(
            hit_test_resize_edge(Point::new(100.0, 2.0), bounds, 6.0),
            Some(ResizeEdge::Top)
        );
        assert_eq!(
            hit_test_resize_edge(Point::new(100.0, 50.0), bounds, 6.0),
            None
        );
    }

    #[test]
    fn effective_scale_matches_fitted_preview() {
        let s = compute_effective_scale(1920.0, 1080.0, Size::new(640.0, 384.0), 24.0);
        assert!((s - 3.0).abs() < 1e-4);

        let s_wide = compute_effective_scale(1920.0, 1080.0, Size::new(960.0, 384.0), 24.0);
        assert!((s_wide - 3.0).abs() < 1e-4);

        assert_eq!(
            compute_effective_scale(1920.0, 1080.0, Size::new(3000.0, 2000.0), 0.0),
            MIN_SCALE
        );
        assert_eq!(
            compute_effective_scale(1920.0, 1080.0, Size::new(100.0, 50.0), 0.0),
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
        let horiz = snap_window_size_to_aspect(
            Size::new(800.0, 384.0),
            Some(Size::new(640.0, 384.0)),
            aspect,
            24.0,
            MIN_WINDOW_SIZE,
        );
        assert_eq!(horiz, Size::new(800.0, 474.0));

        let vert = snap_window_size_to_aspect(
            Size::new(640.0, 540.0),
            Some(Size::new(640.0, 360.0)),
            aspect,
            0.0,
            MIN_WINDOW_SIZE,
        );
        assert_eq!(vert, Size::new(960.0, 540.0));

        let tiny =
            snap_window_size_to_aspect(Size::new(80.0, 80.0), None, aspect, 24.0, MIN_WINDOW_SIZE);
        assert_eq!(tiny, Size::new(160.0, 114.0));
    }

    #[test]
    fn fit_capture_size_never_upscales() {
        assert_eq!(fit_capture_size(1920, 1080, 640, 360), (640, 360));
        assert_eq!(fit_capture_size(640, 360, 1920, 1080), (640, 360));
        assert_eq!(fit_capture_size(1920, 1080, 400, 400), (400, 225));
    }

    #[test]
    fn click_through_enables_topmost_and_disarms_on_refocus() {
        let mut core = CoreState::new(AppConfig::default(), true, false);
        let mut cmds = Vec::new();
        core.handle_action(AppAction::ToggleClickThrough, &mut cmds);
        assert!(core.click_through);
        assert!(core.config.top_most);
        assert!(cmds.contains(&HostCommand::SetClickThrough(true)));

        cmds.clear();
        core.on_focus_changed(false, &mut cmds);
        assert!(core.click_through);

        core.on_focus_changed(true, &mut cmds);
        assert!(!core.click_through);
        assert!(cmds.contains(&HostCommand::SetClickThrough(false)));
    }

    #[test]
    fn escape_precedence_closes_help_then_crop_mode_then_crop() {
        let mut core = CoreState::new(AppConfig::default(), true, false);
        core.show_help = true;
        core.crop_mode = true;
        core.config.crop = Some(CropRect {
            min_x: 0.1,
            min_y: 0.1,
            max_x: 0.8,
            max_y: 0.8,
        });
        let mut cmds = Vec::new();
        core.handle_action(AppAction::Escape, &mut cmds);
        assert!(!core.show_help);
        assert!(core.crop_mode);
        assert!(core.is_cropped());

        core.handle_action(AppAction::Escape, &mut cmds);
        assert!(!core.crop_mode);
        assert!(core.is_cropped());

        core.handle_action(AppAction::Escape, &mut cmds);
        assert!(!core.is_cropped());
    }

    #[test]
    fn scale_to_percent_matches_expected_presets() {
        assert_eq!(scale_to_percent(1.0), 100);
        assert_eq!(scale_to_percent(2.0), 50);
        assert_eq!(scale_to_percent(3.0), 33);
        assert_eq!(scale_to_percent(4.0), 25);
        assert_eq!(scale_to_percent(5.0), 20);
        assert_eq!(scale_to_percent(10.0), 10);
    }

    #[test]
    fn monitor_rotation_resizes_window_clears_frame_and_resets_crop() {
        let mut core = CoreState::new(AppConfig::default(), true, false);
        let mut cmds = Vec::new();
        core.set_monitors(sample_monitors(), &mut cmds);
        core.config.crop = Some(CropRect {
            min_x: 0.1,
            min_y: 0.1,
            max_x: 0.6,
            max_y: 0.6,
        });
        cmds.clear();

        // Rotate primary monitor 1920x1080 -> 1080x1920 (same id=10).
        let mut rotated = sample_monitors();
        rotated[0].width = 1080;
        rotated[0].height = 1920;
        core.set_monitors(rotated, &mut cmds);

        assert!(!core.is_cropped(), "crop should reset on display rotation");
        assert!(cmds.contains(&HostCommand::ClearFrame));
        let resized = cmds.iter().find_map(|c| match c {
            HostCommand::SetInnerSize(s) => Some(*s),
            _ => None,
        });
        let sz = resized.expect("window should resize on rotation");
        assert!(
            sz.h > sz.w,
            "expected portrait window size after rotation, got {sz:?}"
        );
    }

    #[test]
    fn direct_monitor_select_and_pause_and_reset_scale() {
        let mut core = CoreState::new(AppConfig::default(), true, false);
        let mut cmds = Vec::new();
        core.set_monitors(sample_monitors(), &mut cmds);

        // Out-of-range direct select (e.g. pressing '5' with 2 monitors) does nothing.
        cmds.clear();
        core.handle_action(AppAction::SelectMonitor(4), &mut cmds);
        assert_eq!(core.active_monitor_idx, 0);
        assert!(cmds.is_empty());

        // In-range direct select switches directly.
        core.handle_action(AppAction::SelectMonitor(1), &mut cmds);
        assert_eq!(core.active_monitor_idx, 1);
        assert!(cmds.contains(&HostCommand::ClearFrame));

        // Space toggles pause and updates title.
        cmds.clear();
        core.handle_action(AppAction::TogglePause, &mut cmds);
        assert!(core.paused);
        assert!(core.window_title().contains("[Paused]"));
        assert!(cmds.contains(&HostCommand::ReconfigureCapture));

        // ResetScale restores DEFAULT_SCALE.
        core.config.scale = 5.0;
        cmds.clear();
        core.handle_action(AppAction::ResetScale, &mut cmds);
        assert!((core.config.scale - DEFAULT_SCALE).abs() < 1e-4);
    }
}
