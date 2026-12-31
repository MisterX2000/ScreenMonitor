use crate::config::MAX_OPACITY;
use crate::state::{
    APP_VERSION, AppAction, CoreState, Rect, Rgba, STATUS_BAR_HEIGHT, ThemePalette,
    scale_to_percent,
};
use crate::ui::UiRenderer;
use crate::ui::draw::{fill_rect_alpha, fill_rounded_rect};
use crate::ui::menu::SubmenuKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipKind {
    Screen,
    Scale,
    Rate,
    Opacity,
    Paused,
    Cropped,
    TopMost,
    Aspect,
    Version,
    Help,
}

pub fn chip_popup_kind(chip: ChipKind) -> Option<SubmenuKind> {
    match chip {
        ChipKind::Screen => Some(SubmenuKind::Monitors),
        ChipKind::Scale => Some(SubmenuKind::Scale),
        ChipKind::Rate => Some(SubmenuKind::Rate),
        ChipKind::Opacity => Some(SubmenuKind::Opacity),
        _ => None,
    }
}

pub fn chip_action(chip: ChipKind) -> Option<AppAction> {
    match chip {
        ChipKind::Paused => Some(AppAction::TogglePause),
        ChipKind::Cropped => Some(AppAction::ResetCrop),
        ChipKind::TopMost => Some(AppAction::ToggleTopMost),
        ChipKind::Aspect => Some(AppAction::ToggleAspectLock),
        ChipKind::Version => Some(AppAction::OpenReleases),
        ChipKind::Help => Some(AppAction::ToggleHelp),
        ChipKind::Screen | ChipKind::Scale | ChipKind::Rate | ChipKind::Opacity => None,
    }
}

struct BarChipSpec {
    kind: ChipKind,
    label: String,
    text_color: Rgba,
    active_badge: bool,
    secondary: bool,
}

impl UiRenderer {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_status_bar(
        &mut self,
        buf: &mut [u32],
        bw: usize,
        bh: usize,
        bar_top: f32,
        bar_h_px: usize,
        s: f32,
        core: &CoreState,
        is_dark: bool,
        hovered_chip: Option<ChipKind>,
        active_popup_chip: Option<ChipKind>,
    ) {
        let palette = ThemePalette::for_theme(is_dark);
        let bar_w = bw as f32;
        fill_rect_alpha(
            buf,
            bw,
            bh,
            Rect::new(0.0, bar_top, bar_w, bar_h_px as f32),
            palette.bar_bg,
        );
        fill_rect_alpha(
            buf,
            bw,
            bh,
            Rect::new(0.0, bar_top, bar_w, 1.0_f32.max(s * 0.75)),
            palette.bar_border,
        );

        let hover_pill = if is_dark {
            Rgba::new(255, 255, 255, 26)
        } else {
            Rgba::new(0, 0, 0, 18)
        };
        let active_pill = if is_dark {
            Rgba::new(110, 190, 255, 42)
        } else {
            Rgba::new(10, 102, 210, 32)
        };
        let amber_fg = if is_dark {
            Rgba::rgb(255, 196, 92)
        } else {
            Rgba::rgb(180, 98, 0)
        };
        let amber_pill = if is_dark {
            Rgba::new(255, 180, 64, 42)
        } else {
            Rgba::new(210, 120, 0, 32)
        };

        let font_px = 11.5 * s;
        let small_px = 10.5 * s;
        let baseline = bar_top + bar_h_px as f32 * 0.5 + font_px * 0.34;
        let pill_pad_x = 5.0 * s;
        let pill_y = bar_top + 2.5 * s;
        let pill_h = (bar_h_px as f32 - 5.0 * s).max(12.0 * s);
        let gap = 3.0 * s;

        // Always reserve `?` on the far right so nothing can ever overlap it.
        let q_text_w = self.fonts.measure("?", font_px);
        let q_pill_w = (q_text_w + pill_pad_x * 2.0).max(18.0 * s);
        let q_x = (bar_w - 5.0 * s - q_pill_w).max(4.0 * s);
        let q_rect = Rect::new(q_x, pill_y, q_pill_w, pill_h);
        if core.show_help {
            fill_rounded_rect(buf, bw, bh, q_rect, 4.0 * s, active_pill);
        } else if hovered_chip == Some(ChipKind::Help) {
            fill_rounded_rect(buf, bw, bh, q_rect, 4.0 * s, hover_pill);
        }
        let qcol = if core.show_help || hovered_chip == Some(ChipKind::Help) {
            palette.accent
        } else {
            palette.text
        };
        self.draw_text(
            buf,
            bw,
            bh,
            "?",
            q_x + (q_pill_w - q_text_w) * 0.5,
            baseline,
            font_px,
            qcol,
        );
        self.chip_hits.push((
            ChipKind::Help,
            Rect::new(q_x / s, bar_top / s, q_pill_w / s, STATUS_BAR_HEIGHT),
        ));

        let hard_right = q_x - gap;
        let total = core.monitors.len().max(1);
        let opacity_pct = (core.config.opacity * 100.0).round() as u32;
        let opacity_active = core.config.opacity < MAX_OPACITY - 0.005;

        let mut specs = vec![
            BarChipSpec {
                kind: ChipKind::Screen,
                label: format!("Screen: {}/{}", core.active_monitor_idx + 1, total),
                text_color: palette.text,
                active_badge: false,
                secondary: false,
            },
            BarChipSpec {
                kind: ChipKind::Scale,
                label: format!("Size: {}%", scale_to_percent(core.config.scale)),
                text_color: palette.text,
                active_badge: false,
                secondary: false,
            },
            BarChipSpec {
                kind: ChipKind::Rate,
                label: format!("Rate: {}", core.config.refresh_preset().label),
                text_color: palette.text,
                active_badge: false,
                secondary: false,
            },
            BarChipSpec {
                kind: ChipKind::Opacity,
                label: format!("Opacity: {opacity_pct}%"),
                text_color: if opacity_active {
                    palette.accent
                } else {
                    palette.text
                },
                active_badge: opacity_active,
                secondary: !opacity_active,
            },
        ];

        if core.paused {
            specs.push(BarChipSpec {
                kind: ChipKind::Paused,
                label: "Paused".to_string(),
                text_color: amber_fg,
                active_badge: true,
                secondary: false,
            });
        }
        if core.is_cropped() {
            specs.push(BarChipSpec {
                kind: ChipKind::Cropped,
                label: "Cropped".to_string(),
                text_color: palette.accent,
                active_badge: true,
                secondary: false,
            });
        }
        specs.push(BarChipSpec {
            kind: ChipKind::TopMost,
            label: "TopMost".to_string(),
            text_color: if core.config.top_most {
                palette.accent
            } else {
                palette.muted
            },
            active_badge: core.config.top_most,
            secondary: !core.config.top_most,
        });
        specs.push(BarChipSpec {
            kind: ChipKind::Aspect,
            label: "Aspect".to_string(),
            text_color: if core.config.lock_aspect_ratio {
                palette.accent
            } else {
                palette.muted
            },
            active_badge: core.config.lock_aspect_ratio,
            secondary: !core.config.lock_aspect_ratio,
        });

        let mut measured: Vec<(BarChipSpec, f32, f32)> = specs
            .into_iter()
            .map(|spec| {
                let tw = self.fonts.measure(&spec.label, font_px);
                let pw = tw + pill_pad_x * 2.0;
                (spec, tw, pw)
            })
            .collect();

        // Auto-hide non-active secondary chips from right to left when narrow so active
        // chips and `?` never overlap.
        let avail_left = (hard_right - 5.0 * s).max(0.0);
        loop {
            let total_w: f32 = measured.iter().map(|(_, _, pw)| *pw).sum::<f32>()
                + gap * measured.len().saturating_sub(1) as f32;
            if total_w <= avail_left {
                break;
            }
            if let Some(pos) = measured.iter().rposition(|(spec, _, _)| spec.secondary) {
                measured.remove(pos);
            } else {
                break;
            }
        }

        let mut x = 5.0 * s;
        for (spec, _tw, pw) in measured {
            if x + pw > hard_right {
                break;
            }
            let chip_rect = Rect::new(x, pill_y, pw, pill_h);
            let is_popup_open = active_popup_chip == Some(spec.kind);
            let is_hovered = hovered_chip == Some(spec.kind);
            if is_popup_open || spec.active_badge {
                let pill_col = if spec.kind == ChipKind::Paused {
                    amber_pill
                } else {
                    active_pill
                };
                fill_rounded_rect(buf, bw, bh, chip_rect, 4.0 * s, pill_col);
            } else if is_hovered {
                fill_rounded_rect(buf, bw, bh, chip_rect, 4.0 * s, hover_pill);
            }
            let col = if is_popup_open || (is_hovered && spec.kind != ChipKind::Paused) {
                palette.accent
            } else {
                spec.text_color
            };
            self.draw_text(
                buf,
                bw,
                bh,
                &spec.label,
                x + pill_pad_x,
                baseline,
                font_px,
                col,
            );
            self.chip_hits.push((
                spec.kind,
                Rect::new(x / s, bar_top / s, pw / s, STATUS_BAR_HEIGHT),
            ));
            x += pw + gap;
        }

        // Only show version chip if it fits cleanly between left chips and `?`.
        let ver = format!("v{APP_VERSION}");
        let vw = self.fonts.measure(&ver, small_px);
        let v_pill_w = vw + pill_pad_x * 2.0;
        let vx = q_x - gap - v_pill_w;
        if vx >= x + 2.0 * s {
            let v_rect = Rect::new(vx, pill_y, v_pill_w, pill_h);
            if hovered_chip == Some(ChipKind::Version) {
                fill_rounded_rect(buf, bw, bh, v_rect, 4.0 * s, hover_pill);
            }
            let vcol = if hovered_chip == Some(ChipKind::Version) {
                palette.accent
            } else {
                palette.muted
            };
            self.draw_text(
                buf,
                bw,
                bh,
                &ver,
                vx + pill_pad_x,
                baseline - 0.5 * s,
                small_px,
                vcol,
            );
            self.chip_hits.push((
                ChipKind::Version,
                Rect::new(vx / s, bar_top / s, v_pill_w / s, STATUS_BAR_HEIGHT),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;

    #[test]
    fn narrow_status_bar_never_overlaps_help_chip() {
        let core = CoreState::new(AppConfig::default(), true, false);
        let mut renderer = UiRenderer::new();
        let mut buf = vec![0u32; 220 * 140];
        renderer.render(
            &mut buf, 220, 140, 1.0, &core, None, true, false, None, None,
        );
        let help_rect = renderer
            .chip_hits
            .iter()
            .find(|(k, _)| *k == ChipKind::Help)
            .map(|(_, r)| *r)
            .expect("Help chip always present");
        for (kind, r) in &renderer.chip_hits {
            if *kind != ChipKind::Help {
                assert!(
                    r.right() <= help_rect.x + 0.5,
                    "chip {kind:?} ({r:?}) overlapped Help ({help_rect:?})"
                );
            }
        }
    }
}
