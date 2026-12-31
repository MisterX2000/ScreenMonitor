mod draw;
mod font;
mod help;
mod menu;
mod status_bar;

pub use menu::{ContextMenuState, MenuClickHit, MenuKind, MenuTarget, hit_test_menu_click};
pub use status_bar::{ChipKind, chip_action, chip_popup_kind};

use crate::capture::CapturedFrame;
use crate::state::{CoreState, Point, Rect, Rgba, STATUS_BAR_HEIGHT, ThemePalette, fit_aspect};
use draw::{
    blend_pixel, blit_frame_cropped, fill_rect_alpha, fill_rounded_rect, pack_rgb, stroke_rect,
};
use font::FontCache;

pub struct UiRenderer {
    fonts: FontCache,
    pub chip_hits: Vec<(ChipKind, Rect)>,
    x_map_a: Vec<usize>,
    x_map_b: Vec<usize>,
}

impl UiRenderer {
    pub fn new() -> Self {
        Self {
            fonts: FontCache::new(),
            chip_hits: Vec::new(),
            x_map_a: Vec::new(),
            x_map_b: Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        buf: &mut [u32],
        buf_w: u32,
        buf_h: u32,
        dpi_scale: f32,
        core: &CoreState,
        frame: Option<&CapturedFrame>,
        is_dark: bool,
        hover_near_bottom: bool,
        hovered_chip: Option<ChipKind>,
        menu: Option<&mut ContextMenuState>,
    ) {
        let bw = buf_w as usize;
        let bh = buf_h as usize;
        if bw == 0 || bh == 0 || buf.len() < bw * bh {
            return;
        }
        let s = dpi_scale.max(0.5);
        self.fonts.set_dpi_scale(s);
        let palette = ThemePalette::for_theme(is_dark);

        let bar_h_px = if core.config.borderless {
            0
        } else {
            (STATUS_BAR_HEIGHT * s).round() as usize
        }
        .min(bh);
        let prev_h_px = bh.saturating_sub(bar_h_px).max(1);
        let bg_px = pack_rgb(palette.preview_bg);

        // 1 & 2. Blit captured frame (aspect-fitted + cropped), clearing only uncovered margins.
        let preview_bounds = Rect::new(0.0, 0.0, buf_w as f32, prev_h_px as f32);
        if let Some(f) = frame {
            let crop = core.current_crop();
            let fit = fit_aspect(
                preview_bounds,
                crop.aspect_ratio(f.source_size[0], f.source_size[1]),
            );
            let uv = crop.uv_within(f.captured_crop);
            let (dx0, dy0, dx1, dy1) = blit_frame_cropped(
                buf,
                bw,
                prev_h_px,
                f,
                fit,
                uv,
                &mut self.x_map_a,
                &mut self.x_map_b,
            );
            if dy0 > 0 {
                buf[..dy0 * bw].fill(bg_px);
            }
            if dy1 < prev_h_px {
                buf[dy1 * bw..prev_h_px * bw].fill(bg_px);
            }
            if dx0 > 0 || dx1 < bw {
                for y in dy0..dy1 {
                    let row = y * bw;
                    if dx0 > 0 {
                        buf[row..row + dx0].fill(bg_px);
                    }
                    if dx1 < bw {
                        buf[row + dx1..row + bw].fill(bg_px);
                    }
                }
            }
        } else {
            buf[..prev_h_px * bw].fill(bg_px);
            let msg = core
                .last_error
                .as_deref()
                .unwrap_or("Waiting for screen capture…");
            let font_px = 13.0 * s;
            let tw = self.fonts.measure(msg, font_px);
            self.draw_text(
                buf,
                bw,
                bh,
                msg,
                ((buf_w as f32 - tw) * 0.5).max(8.0 * s),
                (prev_h_px as f32 - font_px) * 0.5 + font_px * 0.8,
                font_px,
                palette.text,
            );
        }

        // 3. Stale-frame error banner.
        if frame.is_some()
            && let Some(err) = &core.last_error
        {
            let pad = 8.0 * s;
            let rect = Rect::new(pad, pad, (buf_w as f32 - pad * 2.0).max(16.0), 42.0 * s);
            fill_rounded_rect(buf, bw, bh, rect, 6.0 * s, palette.error_bg);
            let font_px = 11.5 * s;
            let tw = self.fonts.measure(err, font_px);
            self.draw_text_clipped(
                buf,
                bw,
                bh,
                err,
                rect.x + (rect.w - tw).max(6.0 * s) * 0.5,
                rect.y + rect.h * 0.5 + font_px * 0.35,
                font_px,
                palette.error_fg,
                rect.right() - 6.0 * s,
            );
        }

        // 4. Active crop drag rectangle (coords are logical -> scale to px).
        if let (Some(a), Some(b)) = (core.crop_drag_start, core.crop_drag_current) {
            let sel =
                Rect::from_two_points(Point::new(a.x * s, a.y * s), Point::new(b.x * s, b.y * s));
            fill_rect_alpha(buf, bw, bh, sel, palette.crop_fill);
            stroke_rect(
                buf,
                bw,
                bh,
                sel,
                (1.5 * s).round().max(1.0) as usize,
                palette.crop_stroke,
            );
        }

        // 5. Crop-mode / Paused indicator pill.
        if core.crop_mode && core.crop_drag_start.is_none() {
            self.draw_pill(
                buf,
                bw,
                bh,
                "Crop Mode: Drag to select (Esc to cancel)",
                buf_w as f32 * 0.5,
                20.0 * s,
                11.5 * s,
                s,
                Rgba::new(30, 100, 175, 225),
                Rgba::rgb(255, 255, 255),
            );
        } else if core.paused && !core.show_help && core.last_error.is_none() {
            self.draw_pill(
                buf,
                bw,
                bh,
                "Paused — press Space to resume",
                buf_w as f32 * 0.5,
                20.0 * s,
                11.0 * s,
                s,
                Rgba::new(150, 92, 18, 225),
                Rgba::rgb(255, 248, 235),
            );
        }

        let menu_open = menu.is_some();
        let active_popup_chip = menu.as_ref().and_then(|m| m.active_popup_chip());

        // 6. Borderless PiP bottom hover pill.
        if core.config.borderless && hover_near_bottom && !menu_open && core.toast.is_none() {
            let pill = if core.paused {
                format!(
                    "Screen {} • Paused • B Exit PiP • ?",
                    core.active_monitor_idx + 1
                )
            } else {
                format!(
                    "Screen {} • {} • B Exit PiP • ?",
                    core.active_monitor_idx + 1,
                    core.config.refresh_preset().label
                )
            };
            self.draw_pill(
                buf,
                bw,
                bh,
                &pill,
                buf_w as f32 * 0.5,
                prev_h_px as f32 - 18.0 * s,
                11.0 * s,
                s,
                palette.pill_bg,
                palette.pill_fg,
            );
        }

        // 7. Fading toast pill.
        if let Some((msg, fade)) = core.toast_visual() {
            let mut bg = palette.pill_bg;
            bg.a = (fade * 215.0).round() as u8;
            let mut fg = palette.pill_fg;
            fg.a = (fade * 245.0).round() as u8;
            self.draw_pill(
                buf,
                bw,
                bh,
                msg,
                buf_w as f32 * 0.5,
                prev_h_px as f32 - 22.0 * s,
                11.5 * s,
                s,
                bg,
                fg,
            );
        }

        // 8. 24px bottom status bar.
        self.chip_hits.clear();
        if !core.config.borderless && bar_h_px > 0 {
            let bar_top = prev_h_px as f32;
            if prev_h_px < bh {
                buf[prev_h_px * bw..bh * bw].fill(bg_px);
            }
            self.draw_status_bar(
                buf,
                bw,
                bh,
                bar_top,
                bar_h_px,
                s,
                core,
                is_dark,
                hovered_chip,
                active_popup_chip,
            );
        }

        // 9. Hover tooltip for status bar Rate chip (anchored above the Rate chip).
        if hovered_chip == Some(ChipKind::Rate) && !menu_open && !core.config.borderless {
            let tip = if core.paused {
                "Paused (Space to resume)".to_string()
            } else if core.capture_backend.is_empty() {
                format!("Actual: {:.1} fps", core.actual_fps)
            } else {
                format!(
                    "Actual: {:.1} fps ({})",
                    core.actual_fps, core.capture_backend
                )
            };
            let anchor_cx = self
                .chip_hits
                .iter()
                .find(|(k, _)| *k == ChipKind::Rate)
                .map(|(_, r)| (r.x + r.w * 0.5) * s)
                .unwrap_or(buf_w as f32 * 0.5);
            self.draw_pill_clamped(
                buf,
                bw,
                bh,
                &tip,
                anchor_cx,
                prev_h_px as f32 - 14.0 * s,
                10.5 * s,
                s,
                palette.pill_bg,
                palette.pill_fg,
            );
        }

        // 10. Centered Help card (fit inside preview region, clear of status bar).
        if core.show_help {
            self.draw_help_card(buf, bw, bh, prev_h_px, s, is_dark);
        }

        // 11. In-window context menu or bottom-bar popup menu.
        if let Some(m) = menu {
            self.draw_context_menu(buf, bw, bh, s, core, is_dark, m);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pill(
        &mut self,
        buf: &mut [u32],
        bw: usize,
        bh: usize,
        text: &str,
        cx: f32,
        cy: f32,
        font_px: f32,
        s: f32,
        bg: Rgba,
        fg: Rgba,
    ) {
        self.draw_pill_clamped(buf, bw, bh, text, cx, cy, font_px, s, bg, fg);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pill_clamped(
        &mut self,
        buf: &mut [u32],
        bw: usize,
        bh: usize,
        text: &str,
        cx: f32,
        cy: f32,
        font_px: f32,
        s: f32,
        bg: Rgba,
        fg: Rgba,
    ) {
        let tw = self.fonts.measure(text, font_px);
        let pad_x = 9.0 * s;
        let pad_y = 4.0 * s;
        let w = (tw + pad_x * 2.0).min((bw as f32 - 8.0 * s).max(24.0));
        let h = font_px + pad_y * 2.0;
        let margin = 4.0 * s;
        let x = (cx - w * 0.5).clamp(margin, (bw as f32 - w - margin).max(margin));
        let y = (cy - h * 0.5).clamp(margin, (bh as f32 - h - margin).max(margin));
        let rect = Rect::new(x, y, w, h);
        fill_rounded_rect(buf, bw, bh, rect, 10.0 * s, bg);
        self.draw_text_clipped(
            buf,
            bw,
            bh,
            text,
            rect.x + pad_x,
            rect.y + h * 0.5 + font_px * 0.34,
            font_px,
            fg,
            rect.right() - pad_x * 0.5,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        buf: &mut [u32],
        bw: usize,
        bh: usize,
        text: &str,
        x: f32,
        baseline_y: f32,
        px_size: f32,
        color: Rgba,
    ) {
        self.draw_text_clipped(buf, bw, bh, text, x, baseline_y, px_size, color, bw as f32);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_clipped(
        &mut self,
        buf: &mut [u32],
        bw: usize,
        bh: usize,
        text: &str,
        x: f32,
        baseline_y: f32,
        px_size: f32,
        color: Rgba,
        max_x: f32,
    ) {
        let clip_x1 = max_x.round().clamp(0.0, bw as f32) as i32;
        let mut cursor_x = x;
        for ch in text.chars() {
            if cursor_x >= max_x {
                break;
            }
            let Some(g) = self.fonts.glyph(ch, px_size) else {
                cursor_x += px_size * 0.55;
                continue;
            };
            let gx = (cursor_x + g.xmin as f32).round() as i32;
            let gy = (baseline_y - g.ymin as f32 - g.height as f32).round() as i32;
            for row in 0..g.height {
                let py = gy + row as i32;
                if py < 0 || py >= bh as i32 {
                    continue;
                }
                let row_off = py as usize * bw;
                let g_off = row * g.width;
                for col in 0..g.width {
                    let px = gx + col as i32;
                    if px < 0 || px >= clip_x1 {
                        continue;
                    }
                    let cov = g.bitmap[g_off + col] as u32;
                    if cov == 0 {
                        continue;
                    }
                    let a = (cov * color.a as u32) / 255;
                    blend_pixel(
                        &mut buf[row_off + px as usize],
                        color.r,
                        color.g,
                        color.b,
                        a,
                    );
                }
            }
            cursor_x += g.advance;
        }
    }
}
