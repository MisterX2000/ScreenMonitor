use crate::config::{OPACITY_PRESETS, REFRESH_PRESETS};
use crate::state::{AppAction, CoreState, Point, Rect, Rgba, ThemePalette, scale_to_percent};
use crate::ui::UiRenderer;
use crate::ui::draw::{
    draw_checkmark, draw_submenu_arrow, fill_rect_alpha, fill_rounded_rect, stroke_rect,
};
use crate::ui::status_bar::ChipKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmenuKind {
    Monitors,
    Rate,
    Scale,
    Opacity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKind {
    Full,
    Popup(SubmenuKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuTarget {
    Submenu(SubmenuKind),
    Action(AppAction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuClickHit {
    Target(MenuTarget),
    InsideNonClickable,
    Outside,
}

#[derive(Debug, Clone)]
pub struct MenuItem {
    pub label: String,
    pub target: Option<MenuTarget>,
    pub checked: bool,
    pub enabled: bool,
    pub separator: bool,
    pub has_submenu: bool,
}

impl MenuItem {
    fn item(label: impl Into<String>, action: AppAction, checked: bool, enabled: bool) -> Self {
        Self {
            label: label.into(),
            target: Some(MenuTarget::Action(action)),
            checked,
            enabled,
            separator: false,
            has_submenu: false,
        }
    }

    fn submenu(label: &str, kind: SubmenuKind) -> Self {
        Self {
            label: label.to_string(),
            target: Some(MenuTarget::Submenu(kind)),
            checked: false,
            enabled: true,
            separator: false,
            has_submenu: true,
        }
    }

    fn sep() -> Self {
        Self {
            label: String::new(),
            target: None,
            checked: false,
            enabled: false,
            separator: true,
            has_submenu: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ContextMenuState {
    pub kind: MenuKind,
    pub x: f32,
    pub y: f32,
    pub anchor_upward: bool,
    pub open_submenu: Option<SubmenuKind>,
    pub main_rect: Rect,
    pub sub_rect: Option<Rect>,
    pub main_hits: Vec<(MenuTarget, Rect)>,
    pub sub_hits: Vec<(MenuTarget, Rect)>,
    pub hovered_main: Option<usize>,
    pub hovered_sub: Option<usize>,
}

impl ContextMenuState {
    pub fn full(x: f32, y: f32) -> Self {
        Self {
            kind: MenuKind::Full,
            x,
            y,
            anchor_upward: false,
            open_submenu: None,
            main_rect: Rect::default(),
            sub_rect: None,
            main_hits: Vec::new(),
            sub_hits: Vec::new(),
            hovered_main: None,
            hovered_sub: None,
        }
    }

    pub fn popup(sub_kind: SubmenuKind, x: f32, y: f32) -> Self {
        Self {
            kind: MenuKind::Popup(sub_kind),
            x,
            y,
            anchor_upward: true,
            open_submenu: None,
            main_rect: Rect::default(),
            sub_rect: None,
            main_hits: Vec::new(),
            sub_hits: Vec::new(),
            hovered_main: None,
            hovered_sub: None,
        }
    }

    pub fn active_popup_chip(&self) -> Option<ChipKind> {
        match self.kind {
            MenuKind::Full => None,
            MenuKind::Popup(SubmenuKind::Monitors) => Some(ChipKind::Screen),
            MenuKind::Popup(SubmenuKind::Scale) => Some(ChipKind::Scale),
            MenuKind::Popup(SubmenuKind::Rate) => Some(ChipKind::Rate),
            MenuKind::Popup(SubmenuKind::Opacity) => Some(ChipKind::Opacity),
        }
    }
}

/// Hit-tests a click against an open menu/submenu.
/// Submenu bounds take precedence over the main menu so clicking a separator or
/// disabled row in an overlapping submenu never triggers a hidden main-menu item,
/// and clicking non-clickable menu space keeps the menu open.
pub fn hit_test_menu_click(menu: &ContextMenuState, pos: Point) -> MenuClickHit {
    if menu.sub_rect.is_some_and(|sr| sr.contains(pos)) {
        if let Some((target, _)) = menu.sub_hits.iter().find(|(_, r)| r.contains(pos)) {
            return MenuClickHit::Target(*target);
        }
        return MenuClickHit::InsideNonClickable;
    }
    if menu.main_rect.contains(pos) {
        if let Some((target, _)) = menu.main_hits.iter().find(|(_, r)| r.contains(pos)) {
            return MenuClickHit::Target(*target);
        }
        return MenuClickHit::InsideNonClickable;
    }
    MenuClickHit::Outside
}

pub fn build_main_menu(core: &CoreState) -> Vec<MenuItem> {
    vec![
        MenuItem::submenu("Monitors", SubmenuKind::Monitors),
        MenuItem::submenu("Refresh Rate", SubmenuKind::Rate),
        MenuItem::submenu("Window Size", SubmenuKind::Scale),
        MenuItem::sep(),
        MenuItem::item(
            if core.paused {
                "Resume Preview (Space)"
            } else {
                "Pause Preview (Space)"
            },
            AppAction::TogglePause,
            core.paused,
            true,
        ),
        MenuItem::item(
            if core.crop_mode {
                "Cancel Crop Mode (Esc)"
            } else {
                "Crop Region… (C / Shift+Drag)"
            },
            AppAction::ToggleCropMode,
            false,
            true,
        ),
        MenuItem::item(
            "Reset Crop (Esc)",
            AppAction::ResetCrop,
            false,
            core.is_cropped(),
        ),
        MenuItem::sep(),
        MenuItem::item(
            "TopMost (T)",
            AppAction::ToggleTopMost,
            core.config.top_most,
            true,
        ),
        MenuItem::item(
            "Borderless PiP (B)",
            AppAction::ToggleBorderless,
            core.config.borderless,
            true,
        ),
        MenuItem::item(
            "Lock Aspect Ratio (A)",
            AppAction::ToggleAspectLock,
            core.config.lock_aspect_ratio,
            true,
        ),
        MenuItem::item(
            "Click-through (X)",
            AppAction::ToggleClickThrough,
            core.click_through,
            true,
        ),
        MenuItem::submenu("Opacity", SubmenuKind::Opacity),
        MenuItem::sep(),
        MenuItem::item(
            "Save Settings",
            AppAction::ToggleSave,
            core.can_save(),
            true,
        ),
        MenuItem::item(
            if cfg!(target_os = "macos") {
                "Reset Settings (⌘⇧R)"
            } else {
                "Reset Settings (Ctrl+Shift+R)"
            },
            AppAction::ResetSettings,
            false,
            true,
        ),
        MenuItem::sep(),
        MenuItem::item("Keyboard Shortcuts (?)", AppAction::ShowHelp, false, true),
    ]
}

pub fn build_submenu(core: &CoreState, kind: SubmenuKind) -> Vec<MenuItem> {
    match kind {
        SubmenuKind::Monitors => {
            let mut items = Vec::new();
            if core.monitors.is_empty() {
                items.push(MenuItem::item(
                    "No monitors detected",
                    AppAction::RefreshMonitors,
                    false,
                    false,
                ));
            } else {
                for (idx, m) in core.monitors.iter().enumerate() {
                    items.push(MenuItem::item(
                        m.display_label(idx),
                        AppAction::SelectMonitor(idx),
                        idx == core.active_monitor_idx,
                        true,
                    ));
                }
            }
            items.push(MenuItem::sep());
            items.push(MenuItem::item(
                "Refresh Monitors (R)",
                AppAction::RefreshMonitors,
                false,
                true,
            ));
            items
        }
        SubmenuKind::Rate => REFRESH_PRESETS
            .iter()
            .enumerate()
            .map(|(idx, p)| {
                MenuItem::item(
                    p.menu_label,
                    AppAction::SetRate(idx),
                    idx == core.config.refresh_index,
                    true,
                )
            })
            .collect(),
        SubmenuKind::Scale => {
            let mut items = vec![
                MenuItem::item("Larger (+)", AppAction::ScaleUp, false, true),
                MenuItem::item("Smaller (-)", AppAction::ScaleDown, false, true),
                MenuItem::item("Reset Size (0)", AppAction::ResetScale, false, true),
                MenuItem::sep(),
            ];
            for preset in [1.0_f32, 2.0, 3.0, 4.0, 5.0] {
                items.push(MenuItem::item(
                    format!("{}%", scale_to_percent(preset)),
                    AppAction::SetScaleTenths((preset * 10.0).round() as u32),
                    (core.config.scale - preset).abs() < 0.05,
                    true,
                ));
            }
            items
        }
        SubmenuKind::Opacity => {
            let cur_pct = (core.config.opacity * 100.0).round() as u32;
            OPACITY_PRESETS
                .iter()
                .map(|&pct| {
                    MenuItem::item(
                        format!("{pct}%"),
                        AppAction::SetOpacityPct(pct),
                        cur_pct.abs_diff(pct) <= 2,
                        true,
                    )
                })
                .collect()
        }
    }
}

impl UiRenderer {
    fn measure_menu_box(&mut self, items: &[MenuItem], s: f32) -> (f32, f32) {
        let font_px = 11.5 * s;
        let row_h = 21.0 * s;
        let sep_h = 7.0 * s;
        let pad_x = 12.0 * s;
        let check_w = 15.0 * s;
        let arrow_w = 14.0 * s;

        let mut max_w = 140.0 * s;
        let mut total_h = 8.0 * s;
        for it in items {
            if it.separator {
                total_h += sep_h;
            } else {
                let extra_right = if it.has_submenu { arrow_w } else { 0.0 };
                let w =
                    self.fonts.measure(&it.label, font_px) + pad_x * 1.5 + check_w + extra_right;
                if w > max_w {
                    max_w = w;
                }
                total_h += row_h;
            }
        }
        (max_w, total_h)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_context_menu(
        &mut self,
        buf: &mut [u32],
        bw: usize,
        bh: usize,
        s: f32,
        core: &CoreState,
        is_dark: bool,
        menu: &mut ContextMenuState,
    ) {
        match menu.kind {
            MenuKind::Popup(sub_kind) => {
                let items = build_submenu(core, sub_kind);
                let (rect, hits) = self.draw_menu_box(
                    buf,
                    bw,
                    bh,
                    s,
                    menu.x * s,
                    menu.y * s,
                    menu.anchor_upward,
                    &items,
                    menu.hovered_main,
                    is_dark,
                );
                menu.main_rect = Rect::new(rect.x / s, rect.y / s, rect.w / s, rect.h / s);
                menu.main_hits = hits
                    .into_iter()
                    .map(|(a, r)| (a, Rect::new(r.x / s, r.y / s, r.w / s, r.h / s)))
                    .collect();
                menu.sub_rect = None;
                menu.sub_hits.clear();
            }
            MenuKind::Full => {
                let items = build_main_menu(core);
                let (rect, hits) = self.draw_menu_box(
                    buf,
                    bw,
                    bh,
                    s,
                    menu.x * s,
                    menu.y * s,
                    menu.anchor_upward,
                    &items,
                    menu.hovered_main,
                    is_dark,
                );
                menu.main_rect = Rect::new(rect.x / s, rect.y / s, rect.w / s, rect.h / s);
                menu.main_hits = hits
                    .into_iter()
                    .map(|(a, r)| (a, Rect::new(r.x / s, r.y / s, r.w / s, r.h / s)))
                    .collect();

                if let Some(sub_kind) = menu.open_submenu {
                    let sub_items = build_submenu(core, sub_kind);
                    let margin = 4.0 * s;
                    let (sub_w_raw, _) = self.measure_menu_box(&sub_items, s);
                    let sub_w = sub_w_raw.min((bw as f32 - margin * 2.0).max(40.0 * s));
                    let anchor_y = menu
                        .main_hits
                        .iter()
                        .find(|(t, _)| matches!(t, MenuTarget::Submenu(k) if *k == sub_kind))
                        .map(|(_, r)| r.y * s)
                        .unwrap_or(rect.y);
                    let sx = if rect.right() + sub_w <= bw as f32 - margin {
                        rect.right() - 2.0 * s
                    } else if rect.x - sub_w >= margin {
                        rect.x - sub_w + 2.0 * s
                    } else {
                        (bw as f32 - sub_w - margin).max(margin)
                    };
                    let (sr, shits) = self.draw_menu_box(
                        buf,
                        bw,
                        bh,
                        s,
                        sx,
                        anchor_y,
                        false,
                        &sub_items,
                        menu.hovered_sub,
                        is_dark,
                    );
                    menu.sub_rect = Some(Rect::new(sr.x / s, sr.y / s, sr.w / s, sr.h / s));
                    menu.sub_hits = shits
                        .into_iter()
                        .map(|(a, r)| (a, Rect::new(r.x / s, r.y / s, r.w / s, r.h / s)))
                        .collect();
                } else {
                    menu.sub_rect = None;
                    menu.sub_hits.clear();
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_menu_box(
        &mut self,
        buf: &mut [u32],
        bw: usize,
        bh: usize,
        s: f32,
        x: f32,
        y: f32,
        anchor_upward: bool,
        items: &[MenuItem],
        hovered: Option<usize>,
        is_dark: bool,
    ) -> (Rect, Vec<(MenuTarget, Rect)>) {
        let palette = ThemePalette::for_theme(is_dark);
        let bg = if is_dark {
            Rgba::new(26, 28, 36, 248)
        } else {
            Rgba::new(250, 251, 253, 250)
        };
        let border = if is_dark {
            Rgba::new(255, 255, 255, 45)
        } else {
            Rgba::new(0, 0, 0, 45)
        };
        let hover_bg = if is_dark {
            Rgba::new(56, 110, 175, 220)
        } else {
            Rgba::new(10, 102, 210, 220)
        };
        let margin = 4.0 * s;
        let pad_x = 12.0 * s;
        let check_w = 15.0 * s;
        let arrow_w = 14.0 * s;

        let (raw_w, raw_h) = self.measure_menu_box(items, s);
        let max_h = if anchor_upward && y > 48.0 * s {
            (y - margin).min((bh as f32 - margin * 2.0).max(24.0 * s))
        } else {
            (bh as f32 - margin * 2.0).max(24.0 * s)
        };
        let (font_px, row_h, sep_h, pad_v) = if raw_h > max_h {
            // Compact vertical rhythm on shorter windows (e.g., 25%/20% scale) so all items
            // remain reachable without loading new font sizes.
            let num_rows = items.iter().filter(|i| !i.separator).count() as f32;
            let num_seps = items.iter().filter(|i| i.separator).count() as f32;
            let sep_compact = 5.0 * s;
            let pad_compact = 3.0 * s;
            let avail_for_rows = (max_h - pad_compact * 2.0 - num_seps * sep_compact).max(16.0 * s);
            let fit_row = if num_rows > 0.0 {
                (avail_for_rows / num_rows).clamp(15.5 * s, 21.0 * s)
            } else {
                21.0 * s
            };
            let f_px = if fit_row < 18.5 * s {
                10.5 * s
            } else {
                11.5 * s
            };
            (f_px, fit_row, sep_compact, pad_compact)
        } else {
            (11.5 * s, 21.0 * s, 7.0 * s, 4.0 * s)
        };

        let content_h = items.iter().fold(pad_v * 2.0, |acc, it| {
            acc + if it.separator { sep_h } else { row_h }
        });
        let w = raw_w.min((bw as f32 - margin * 2.0).max(40.0 * s));
        let h = content_h.min(max_h);
        let rx = x.clamp(margin, (bw as f32 - w - margin).max(margin));
        let ry_target = if anchor_upward { y - h } else { y };
        let ry_max = if anchor_upward && y > 48.0 * s {
            (y - h).max(margin)
        } else {
            (bh as f32 - h - margin).max(margin)
        };
        let ry = ry_target.clamp(margin, ry_max);
        let box_rect = Rect::new(rx, ry, w, h);

        fill_rounded_rect(buf, bw, bh, box_rect, 6.0 * s, bg);
        stroke_rect(buf, bw, bh, box_rect, 1, border);

        let mut cy = ry + pad_v;
        let max_bottom = box_rect.bottom() - (pad_v * 0.5).max(1.0);
        let mut hits = Vec::new();
        for it in items {
            if it.separator {
                if cy + sep_h > max_bottom {
                    break;
                }
                let sy = cy + sep_h * 0.5;
                fill_rect_alpha(
                    buf,
                    bw,
                    bh,
                    Rect::new(rx + 8.0 * s, sy, (w - 16.0 * s).max(0.0), 1.0),
                    border,
                );
                cy += sep_h;
                continue;
            }
            if cy + row_h > max_bottom {
                break;
            }
            let r = Rect::new(rx + 3.0 * s, cy, (w - 6.0 * s).max(0.0), row_h);
            let is_clickable = it.enabled && it.target.is_some();
            let hit_idx = hits.len();
            let is_hov = is_clickable && hovered == Some(hit_idx);
            if is_hov {
                fill_rounded_rect(buf, bw, bh, r, 4.0 * s, hover_bg);
            }
            let fg = if !it.enabled {
                palette.muted
            } else if is_hov {
                Rgba::rgb(255, 255, 255)
            } else {
                palette.text
            };
            let row_cy = cy + row_h * 0.5;
            let base = row_cy + font_px * 0.34;
            if it.checked {
                draw_checkmark(buf, bw, bh, rx + pad_x * 0.65, row_cy, 9.5 * s, s, fg);
            }
            let text_max_x = if it.has_submenu {
                rx + w - pad_x * 0.75 - arrow_w
            } else {
                rx + w - pad_x * 0.65
            };
            self.draw_text_clipped(
                buf,
                bw,
                bh,
                &it.label,
                rx + pad_x * 0.65 + check_w,
                base,
                font_px,
                fg,
                text_max_x,
            );
            if it.has_submenu {
                draw_submenu_arrow(buf, bw, bh, rx + w - pad_x * 0.75, row_cy, 7.5 * s, fg);
            }
            if let Some(target) = it.target
                && it.enabled
            {
                hits.push((target, r));
            }
            cy += row_h;
        }
        (box_rect, hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::state::STATUS_BAR_HEIGHT;

    #[test]
    fn context_menu_contains_expected_sections() {
        let core = CoreState::new(AppConfig::default(), true, false);
        let items = build_main_menu(&core);
        assert!(items.iter().any(|i| i.label == "Monitors" && i.has_submenu));
        assert!(items.iter().any(|i| i.label == "Opacity" && i.has_submenu));
        assert!(
            items
                .iter()
                .any(|i| i.label == "Window Size" && i.has_submenu)
        );
        let op = build_submenu(&core, SubmenuKind::Opacity);
        assert_eq!(op.len(), OPACITY_PRESETS.len());
        let scale = build_submenu(&core, SubmenuKind::Scale);
        assert!(scale.iter().any(|i| i.label == "100%"));
        assert!(scale.iter().any(|i| i.label == "33%"));
        assert!(scale.iter().any(|i| i.label == "20%"));
    }

    #[test]
    fn menu_hover_index_aligns_across_separators_and_disabled_items() {
        let core = CoreState::new(AppConfig::default(), true, false);
        let mut renderer = UiRenderer::new();
        let mut buf = vec![0u32; 480 * 480];
        let mut menu = ContextMenuState::full(10.0, 10.0);
        renderer.render(
            &mut buf,
            480,
            480,
            1.0,
            &core,
            None,
            true,
            false,
            None,
            Some(&mut menu),
        );
        let topmost_idx = menu
            .main_hits
            .iter()
            .position(|(t, _)| *t == MenuTarget::Action(AppAction::ToggleTopMost))
            .expect("TopMost action present");
        let topmost_rect = menu.main_hits[topmost_idx].1;
        menu.hovered_main = Some(topmost_idx);
        renderer.render(
            &mut buf,
            480,
            480,
            1.0,
            &core,
            None,
            true,
            false,
            None,
            Some(&mut menu),
        );
        let px_x = (topmost_rect.x + 6.0).round() as usize;
        let px_y = (topmost_rect.y + 4.0).round() as usize;
        let color = buf[px_y * 480 + px_x];
        let r = (color >> 16) & 0xFF;
        let b = color & 0xFF;
        assert!(
            b > r + 40,
            "expected blue hover highlight on TopMost row, got RGB=({r},{},{b})",
            (color >> 8) & 0xFF
        );
    }

    #[test]
    fn popup_menu_anchors_upward_above_status_bar() {
        let core = CoreState::new(AppConfig::default(), true, false);
        let mut renderer = UiRenderer::new();
        let mut buf = vec![0u32; 640 * 384];
        let bar_top = 384.0 - STATUS_BAR_HEIGHT;
        let mut menu = ContextMenuState::popup(SubmenuKind::Opacity, 200.0, bar_top);
        renderer.render(
            &mut buf,
            640,
            384,
            1.0,
            &core,
            None,
            true,
            false,
            None,
            Some(&mut menu),
        );
        assert!(
            menu.main_rect.bottom() <= bar_top + 1.0,
            "expected popup above status bar ({bar_top}), got bottom {}",
            menu.main_rect.bottom()
        );
        assert_eq!(menu.main_hits.len(), OPACITY_PRESETS.len());
    }

    #[test]
    fn menu_clips_overflow_on_tiny_window_without_out_of_bounds_hits() {
        let core = CoreState::new(AppConfig::default(), true, false);
        let mut renderer = UiRenderer::new();
        let mut buf = vec![0u32; 160 * 100];
        let mut menu = ContextMenuState::full(10.0, 10.0);
        renderer.render(
            &mut buf,
            160,
            100,
            1.0,
            &core,
            None,
            true,
            false,
            None,
            Some(&mut menu),
        );
        assert!(menu.main_rect.bottom() <= 96.5);
        assert!(menu.main_rect.right() <= 156.5);
        for (_, r) in &menu.main_hits {
            assert!(
                r.bottom() <= menu.main_rect.bottom() + 0.5,
                "hit rect {r:?} overflowed menu box {:?}",
                menu.main_rect
            );
        }
    }

    #[test]
    fn full_menu_compacts_to_fit_medium_short_window_without_dropping_bottom_items() {
        let core = CoreState::new(AppConfig::default(), true, false);
        let mut renderer = UiRenderer::new();
        // 1080p at 25% scale (Scale 4.0): 480x294 window.
        let mut buf = vec![0u32; 480 * 294];
        let mut menu = ContextMenuState::full(10.0, 10.0);
        renderer.render(
            &mut buf,
            480,
            294,
            1.0,
            &core,
            None,
            true,
            false,
            None,
            Some(&mut menu),
        );
        assert!(
            menu.main_hits
                .iter()
                .any(|(t, _)| *t == MenuTarget::Action(AppAction::ResetSettings)),
            "ResetSettings should remain reachable on a 294px tall window"
        );
        assert!(
            menu.main_hits
                .iter()
                .any(|(t, _)| *t == MenuTarget::Action(AppAction::ShowHelp)),
            "ShowHelp should remain reachable on a 294px tall window"
        );
    }

    #[test]
    fn upward_popup_never_overlaps_status_bar_on_short_window() {
        let core = CoreState::new(AppConfig::default(), true, false);
        let mut renderer = UiRenderer::new();
        let mut buf = vec![0u32; 320 * 180];
        let bar_top = 180.0 - STATUS_BAR_HEIGHT;
        let mut menu = ContextMenuState::popup(SubmenuKind::Rate, 120.0, bar_top - 2.0);
        renderer.render(
            &mut buf,
            320,
            180,
            1.0,
            &core,
            None,
            true,
            false,
            None,
            Some(&mut menu),
        );
        assert!(
            menu.main_rect.bottom() <= bar_top,
            "upward popup ({:?}) must not overlap status bar (bar_top={bar_top})",
            menu.main_rect
        );
        assert!(
            menu.main_hits.len() == REFRESH_PRESETS.len(),
            "all 9 rate presets should compact to fit above status bar (got {})",
            menu.main_hits.len()
        );
    }

    #[test]
    fn hit_test_menu_click_occludes_main_menu_and_ignores_disabled_rows() {
        let mut menu = ContextMenuState::full(10.0, 10.0);
        menu.main_rect = Rect::new(10.0, 10.0, 180.0, 200.0);
        menu.main_hits = vec![(
            MenuTarget::Action(AppAction::ToggleTopMost),
            Rect::new(13.0, 50.0, 174.0, 21.0),
        )];
        menu.sub_rect = Some(Rect::new(100.0, 40.0, 120.0, 60.0));
        menu.sub_hits = vec![(
            MenuTarget::Action(AppAction::SetRate(0)),
            Rect::new(103.0, 75.0, 114.0, 21.0),
        )];

        assert_eq!(
            hit_test_menu_click(&menu, Point::new(120.0, 60.0)),
            MenuClickHit::InsideNonClickable
        );
        assert_eq!(
            hit_test_menu_click(&menu, Point::new(120.0, 82.0)),
            MenuClickHit::Target(MenuTarget::Action(AppAction::SetRate(0)))
        );
        assert_eq!(
            hit_test_menu_click(&menu, Point::new(40.0, 120.0)),
            MenuClickHit::InsideNonClickable
        );
        assert_eq!(
            hit_test_menu_click(&menu, Point::new(260.0, 180.0)),
            MenuClickHit::Outside
        );
    }
}
