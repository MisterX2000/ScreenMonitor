use crate::state::{HELP_SHORTCUT_ROWS, Rect, Rgba, ThemePalette};
use crate::ui::UiRenderer;
use crate::ui::draw::{fill_rounded_rect, stroke_rect};

impl UiRenderer {
    pub(super) fn draw_help_card(
        &mut self,
        buf: &mut [u32],
        bw: usize,
        bh: usize,
        area_h: usize,
        s: f32,
        is_dark: bool,
    ) {
        let palette = ThemePalette::for_theme(is_dark);
        let bg = if is_dark {
            Rgba::new(18, 20, 26, 240)
        } else {
            Rgba::new(248, 249, 252, 244)
        };
        let border = if is_dark {
            Rgba::new(255, 255, 255, 42)
        } else {
            Rgba::new(0, 0, 0, 42)
        };
        let pad = 10.0 * s;
        let row_h = 15.5 * s;
        let font_px = 11.5 * s;
        let max_card_w = (bw as f32 - 16.0 * s).max(80.0);
        let card_w = (420.0 * s).min(max_card_w);
        let max_card_h = (area_h as f32 - 12.0 * s).max(48.0);
        let card_h = (pad * 2.0 + 22.0 * s + HELP_SHORTCUT_ROWS.len() as f32 * row_h + 16.0 * s)
            .min(max_card_h);
        let card = Rect::new(
            ((bw as f32 - card_w) * 0.5).max(4.0),
            ((area_h as f32 - card_h) * 0.5).max(4.0 * s),
            card_w,
            card_h,
        );
        fill_rounded_rect(buf, bw, bh, card, 8.0 * s, bg);
        stroke_rect(buf, bw, bh, card, 1, border);

        let clip_right = card.right() - pad;
        let title_px = 13.0 * s;
        self.draw_text_clipped(
            buf,
            bw,
            bh,
            "Shortcuts & Controls",
            card.x + pad,
            card.y + pad + title_px * 0.85,
            title_px,
            palette.text,
            clip_right,
        );

        let mut y = card.y + pad + 21.0 * s;
        let key_col_w = (156.0 * s).min((card_w - pad * 2.0) * 0.46);
        let desc_x = card.x + pad + key_col_w;
        let footer_top = card.bottom() - pad - 12.0 * s;
        for (k, d) in HELP_SHORTCUT_ROWS {
            if y + row_h > footer_top {
                break;
            }
            self.draw_text_clipped(
                buf,
                bw,
                bh,
                k,
                card.x + pad,
                y + font_px * 0.85,
                font_px,
                palette.accent,
                desc_x - 6.0 * s,
            );
            if desc_x + 12.0 * s < clip_right {
                self.draw_text_clipped(
                    buf,
                    bw,
                    bh,
                    d,
                    desc_x,
                    y + font_px * 0.85,
                    font_px,
                    palette.text,
                    clip_right,
                );
            }
            y += row_h;
        }
        if card_h >= 46.0 * s {
            self.draw_text_clipped(
                buf,
                bw,
                bh,
                "Press Esc, H, or ? to close",
                card.x + pad,
                card.bottom() - pad + 1.0 * s,
                10.5 * s,
                palette.muted,
                clip_right,
            );
        }
    }
}
