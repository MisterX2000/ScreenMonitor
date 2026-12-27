use std::collections::{HashMap, HashSet};
use std::path::Path;

use fontdue::{Font, FontSettings};

use crate::capture::CapturedFrame;
use crate::config::{MAX_OPACITY, OPACITY_PRESETS, REFRESH_PRESETS};
use crate::state::{
    APP_VERSION, CoreState, HELP_SHORTCUT_ROWS, Rect, Rgba, STATUS_BAR_HEIGHT, ThemePalette,
    fit_aspect,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipKind {
    Screen,
    Scale,
    Rate,
    Cropped,
    TopMost,
    Aspect,
    Opacity,
    Version,
    Help,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmenuKind {
    Monitors,
    Rate,
    Scale,
    Opacity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    Submenu(SubmenuKind),
    SelectMonitor(usize),
    RefreshMonitors,
    SetRate(usize),
    ScaleUp,
    ScaleDown,
    SetScaleTenths(u32),
    ToggleCropMode,
    ResetCrop,
    ToggleTopMost,
    ToggleBorderless,
    ToggleAspectLock,
    ToggleClickThrough,
    SetOpacityPct(u32),
    ToggleSave,
    ResetSettings,
    ShowHelp,
}

#[derive(Debug, Clone)]
pub struct MenuItem {
    pub label: String,
    pub action: Option<MenuAction>,
    pub checked: bool,
    pub enabled: bool,
    pub separator: bool,
}

impl MenuItem {
    fn item(label: impl Into<String>, action: MenuAction, checked: bool, enabled: bool) -> Self {
        Self {
            label: label.into(),
            action: Some(action),
            checked,
            enabled,
            separator: false,
        }
    }

    fn submenu(label: &str, kind: SubmenuKind) -> Self {
        Self {
            label: format!("{label}  ▸"),
            action: Some(MenuAction::Submenu(kind)),
            checked: false,
            enabled: true,
            separator: false,
        }
    }

    fn sep() -> Self {
        Self {
            label: String::new(),
            action: None,
            checked: false,
            enabled: false,
            separator: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ContextMenuState {
    pub x: f32,
    pub y: f32,
    pub open_submenu: Option<SubmenuKind>,
    pub main_rect: Rect,
    pub sub_rect: Option<Rect>,
    pub main_hits: Vec<(MenuAction, Rect)>,
    pub sub_hits: Vec<(MenuAction, Rect)>,
    pub hovered_main: Option<usize>,
    pub hovered_sub: Option<usize>,
}

impl ContextMenuState {
    pub fn new(x: f32, y: f32) -> Self {
        Self {
            x,
            y,
            open_submenu: None,
            main_rect: Rect::default(),
            sub_rect: None,
            main_hits: Vec::new(),
            sub_hits: Vec::new(),
            hovered_main: None,
            hovered_sub: None,
        }
    }
}

struct CachedGlyph {
    width: usize,
    height: usize,
    xmin: i32,
    ymin: i32,
    advance: f32,
    bitmap: Vec<u8>,
}

const UI_EXTRA_CHARS: &[char] = &['•', '▸', '✓', '→', '←', '↑', '↓', '…'];
const SANS_UI_SIZES: &[f32] = &[10.5, 11.0, 11.5, 12.0, 13.0];
const MONO_UI_SIZES: &[f32] = &[11.5];

fn size_key_for(px_size: f32) -> u16 {
    (px_size.max(6.0) * 10.0).round() as u16
}

fn load_font_once(path: &str) -> Option<Font> {
    let bytes = std::fs::read(path).ok()?;
    Font::from_bytes(
        bytes,
        FontSettings {
            collection_index: 0,
            scale: 24.0,
            load_substitutions: false,
        },
    )
    .ok()
}

fn rasterize_glyph(font: &Font, ch: char, px_size: f32) -> CachedGlyph {
    let (metrics, bitmap) = font.rasterize(ch, px_size);
    CachedGlyph {
        width: metrics.width,
        height: metrics.height,
        xmin: metrics.xmin,
        ymin: metrics.ymin,
        advance: metrics.advance_width,
        bitmap,
    }
}

struct FontCache {
    sans_path: Option<&'static str>,
    mono_path: Option<&'static str>,
    glyphs: HashMap<(bool, char, u16), CachedGlyph>,
    primed_sizes: HashSet<(bool, u16)>,
    dpi_milli: u32,
}

impl FontCache {
    fn load() -> Self {
        let sans_paths: &[&str] = if cfg!(target_os = "windows") {
            &[
                r"C:\Windows\Fonts\segoeui.ttf",
                r"C:\Windows\Fonts\arial.ttf",
            ]
        } else if cfg!(target_os = "macos") {
            &[
                "/System/Library/Fonts/SFNS.ttf",
                "/System/Library/Fonts/Helvetica.ttc",
                "/System/Library/Fonts/Supplemental/Arial.ttf",
            ]
        } else {
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
            ]
        };
        let mono_paths: &[&str] = if cfg!(target_os = "windows") {
            &[
                r"C:\Windows\Fonts\consola.ttf",
                r"C:\Windows\Fonts\cour.ttf",
            ]
        } else if cfg!(target_os = "macos") {
            &[
                "/System/Library/Fonts/SFNSMono.ttf",
                "/System/Library/Fonts/Menlo.ttc",
                "/System/Library/Fonts/Monaco.ttf",
            ]
        } else {
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
            ]
        };

        let find_first = |paths: &[&'static str]| -> Option<&'static str> {
            paths.iter().copied().find(|p| Path::new(p).exists())
        };

        let sans_path = find_first(sans_paths);
        let mono_path = find_first(mono_paths).or(sans_path);
        Self {
            sans_path,
            mono_path,
            glyphs: HashMap::new(),
            primed_sizes: HashSet::new(),
            dpi_milli: 0,
        }
    }

    fn set_dpi_scale(&mut self, dpi_scale: f32) {
        let milli = (dpi_scale.max(0.5) * 1000.0).round() as u32;
        if self.dpi_milli == milli {
            return;
        }
        self.dpi_milli = milli;
        self.glyphs.clear();
        self.primed_sizes.clear();
        // Pre-rasterize all standard sans UI sizes in a single transient load,
        // then immediately drop `Font` and its tessellated outline memory.
        let sizes: Vec<u16> = SANS_UI_SIZES
            .iter()
            .map(|sz| size_key_for(sz * dpi_scale))
            .collect();
        self.rasterize_batch(false, &sizes, None);
    }

    fn rasterize_batch(&mut self, mono: bool, size_keys: &[u16], extra_char: Option<char>) {
        let path = if mono { self.mono_path } else { self.sans_path };
        let Some(path) = path else {
            return;
        };
        let Some(font) = load_font_once(path) else {
            return;
        };
        for &size_key in size_keys {
            let px = size_key as f32 / 10.0;
            if self.primed_sizes.insert((mono, size_key)) {
                for ch in ' '..='~' {
                    self.glyphs
                        .entry((mono, ch, size_key))
                        .or_insert_with(|| rasterize_glyph(&font, ch, px));
                }
                for &ch in UI_EXTRA_CHARS {
                    self.glyphs
                        .entry((mono, ch, size_key))
                        .or_insert_with(|| rasterize_glyph(&font, ch, px));
                }
            }
            if let Some(ch) = extra_char {
                self.glyphs
                    .entry((mono, ch, size_key))
                    .or_insert_with(|| rasterize_glyph(&font, ch, px));
            }
        }
        // `font` (and its TTF bytes) drops here immediately.
    }

    fn glyph(&mut self, mono: bool, ch: char, px_size: f32) -> Option<&CachedGlyph> {
        let size_key = size_key_for(px_size);
        let key = (mono, ch, size_key);
        if !self.glyphs.contains_key(&key) {
            if mono && !self.primed_sizes.contains(&(true, size_key)) {
                let s = (self.dpi_milli.max(500) as f32) / 1000.0;
                let mut sizes: Vec<u16> = MONO_UI_SIZES
                    .iter()
                    .map(|sz| size_key_for(sz * s))
                    .collect();
                if !sizes.contains(&size_key) {
                    sizes.push(size_key);
                }
                self.rasterize_batch(true, &sizes, Some(ch));
            } else {
                self.rasterize_batch(mono, &[size_key], Some(ch));
            }
        }
        self.glyphs.get(&key)
    }

    fn measure(&mut self, mono: bool, text: &str, px_size: f32) -> f32 {
        let mut w = 0.0_f32;
        for ch in text.chars() {
            if let Some(g) = self.glyph(mono, ch, px_size) {
                w += g.advance;
            } else {
                w += px_size * 0.55;
            }
        }
        w
    }
}

pub struct UiRenderer {
    fonts: FontCache,
    pub chip_hits: Vec<(ChipKind, Rect)>,
}

impl UiRenderer {
    pub fn new() -> Self {
        Self {
            fonts: FontCache::load(),
            chip_hits: Vec::new(),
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

        // 1. Clear preview background.
        let bg_px = pack_rgb(palette.preview_bg);
        buf[..bw * bh].fill(bg_px);

        // 2. Blit captured frame (aspect-fitted + cropped).
        let preview_bounds = Rect::new(0.0, 0.0, buf_w as f32, prev_h_px as f32);
        if let Some(f) = frame {
            let crop = core.current_crop();
            let fit = fit_aspect(
                preview_bounds,
                crop.aspect_ratio(f.source_size[0], f.source_size[1]),
            );
            let uv = crop.uv_within(f.captured_crop);
            blit_frame_cropped(buf, bw, bh, f, fit, uv);
        } else {
            let msg = core
                .last_error
                .as_deref()
                .unwrap_or("Waiting for screen capture…");
            let font_px = 13.0 * s;
            let tw = self.fonts.measure(false, msg, font_px);
            self.draw_text(
                buf,
                bw,
                bh,
                false,
                msg,
                (buf_w as f32 - tw) * 0.5,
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
            let tw = self.fonts.measure(false, err, font_px);
            self.draw_text(
                buf,
                bw,
                bh,
                false,
                err,
                rect.x + (rect.w - tw).max(6.0) * 0.5,
                rect.y + rect.h * 0.5 + font_px * 0.35,
                font_px,
                palette.error_fg,
            );
        }

        // 4. Active crop drag rectangle (coords are logical -> scale to px).
        if let (Some(a), Some(b)) = (core.crop_drag_start, core.crop_drag_current) {
            let sel = Rect::from_two_points(
                crate::state::Point::new(a.x * s, a.y * s),
                crate::state::Point::new(b.x * s, b.y * s),
            );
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

        // 5. Crop-mode indicator pill.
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
        }

        // 6. Borderless PiP bottom hover pill.
        if core.config.borderless && hover_near_bottom && menu.is_none() && core.toast.is_none() {
            let pill = format!(
                "Screen {} • {} • B Exit PiP • ?",
                core.active_monitor_idx + 1,
                core.config.refresh_preset().label
            );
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
            fill_rect_alpha(
                buf,
                bw,
                bh,
                Rect::new(0.0, bar_top, buf_w as f32, bar_h_px as f32),
                palette.bar_bg,
            );
            fill_rect_alpha(
                buf,
                bw,
                bh,
                Rect::new(0.0, bar_top, buf_w as f32, 1.0_f32.max(s * 0.75)),
                palette.bar_border,
            );

            let font_px = 12.0 * s;
            let small_px = 11.0 * s;
            let baseline = bar_top + bar_h_px as f32 * 0.5 + font_px * 0.34;
            let mut x = 8.0 * s;
            let gap = 10.0 * s;
            let total = core.monitors.len().max(1);

            let mut draw_left = |kind: ChipKind, text: &str, color: Rgba| {
                let w = self.fonts.measure(false, text, font_px);
                let col = if hovered_chip == Some(kind) {
                    palette.accent
                } else {
                    color
                };
                self.draw_text(buf, bw, bh, false, text, x, baseline, font_px, col);
                // Store hit rect in logical coordinates.
                self.chip_hits.push((
                    kind,
                    Rect::new(x / s, bar_top / s, w.max(8.0) / s, STATUS_BAR_HEIGHT),
                ));
                x += w + gap;
            };

            draw_left(
                ChipKind::Screen,
                &format!("Screen: {}/{}", core.active_monitor_idx + 1, total),
                palette.text,
            );
            draw_left(
                ChipKind::Scale,
                &format!("Scale: {:.1}", core.config.scale),
                palette.text,
            );
            draw_left(
                ChipKind::Rate,
                &format!("Rate: {}", core.config.refresh_preset().label),
                palette.text,
            );
            if core.is_cropped() {
                draw_left(ChipKind::Cropped, "Cropped", palette.accent);
            }
            if core.config.top_most {
                draw_left(ChipKind::TopMost, "TopMost", palette.accent);
            }
            if core.config.lock_aspect_ratio {
                draw_left(ChipKind::Aspect, "Aspect", palette.accent);
            }
            if core.config.opacity < MAX_OPACITY - 0.005 {
                draw_left(
                    ChipKind::Opacity,
                    &format!("{}%", (core.config.opacity * 100.0).round() as u32),
                    palette.accent,
                );
            }

            let qw = self.fonts.measure(false, "?", font_px);
            let qx = (buf_w as f32 - 8.0 * s - qw).max(x);
            let qcol = if core.show_help || hovered_chip == Some(ChipKind::Help) {
                palette.accent
            } else {
                palette.text
            };
            self.draw_text(buf, bw, bh, false, "?", qx, baseline, font_px, qcol);
            self.chip_hits.push((
                ChipKind::Help,
                Rect::new(qx / s, bar_top / s, qw.max(10.0) / s, STATUS_BAR_HEIGHT),
            ));

            let ver = format!("v{APP_VERSION}");
            let vw = self.fonts.measure(false, &ver, small_px);
            let vx = (qx - gap - vw).max(x);
            let vcol = if hovered_chip == Some(ChipKind::Version) {
                palette.accent
            } else {
                palette.muted
            };
            self.draw_text(
                buf,
                bw,
                bh,
                false,
                &ver,
                vx,
                baseline - 0.5 * s,
                small_px,
                vcol,
            );
            self.chip_hits.push((
                ChipKind::Version,
                Rect::new(vx / s, bar_top / s, vw.max(16.0) / s, STATUS_BAR_HEIGHT),
            ));
        }

        // 9. Hover tooltip for status bar Rate chip (shows actual FPS + capture backend).
        if hovered_chip == Some(ChipKind::Rate) && menu.is_none() && !core.config.borderless {
            let tip = if core.capture_backend.is_empty() {
                format!("Actual: {:.1} fps", core.actual_fps)
            } else {
                format!(
                    "Actual: {:.1} fps ({})",
                    core.actual_fps, core.capture_backend
                )
            };
            self.draw_pill(
                buf,
                bw,
                bh,
                &tip,
                (90.0 * s).min(buf_w as f32 * 0.5),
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

        // 10. In-window right-click context menu.
        if let Some(m) = menu {
            self.draw_context_menu(buf, bw, bh, s, core, is_dark, m);
        }
    }

    fn draw_help_card(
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
        let card_w = (390.0 * s).min(bw as f32 - 16.0 * s).max(160.0);
        let card_h = (pad * 2.0 + 20.0 * s + HELP_SHORTCUT_ROWS.len() as f32 * row_h + 14.0 * s)
            .min(area_h as f32 - 12.0 * s);
        let card = Rect::new(
            (bw as f32 - card_w) * 0.5,
            ((area_h as f32 - card_h) * 0.5).max(4.0 * s),
            card_w,
            card_h,
        );
        fill_rounded_rect(buf, bw, bh, card, 8.0 * s, bg);
        stroke_rect(buf, bw, bh, card, 1, border);

        let title_px = 13.0 * s;
        self.draw_text(
            buf,
            bw,
            bh,
            false,
            "Shortcuts & Controls",
            card.x + pad,
            card.y + pad + title_px * 0.85,
            title_px,
            palette.text,
        );

        let mut y = card.y + pad + 21.0 * s;
        let desc_x = card.x + pad + 148.0 * s;
        for (k, d) in HELP_SHORTCUT_ROWS {
            if y + row_h > card.bottom() - pad - 11.0 * s {
                break;
            }
            self.draw_text(
                buf,
                bw,
                bh,
                true,
                k,
                card.x + pad,
                y + font_px * 0.85,
                font_px,
                palette.accent,
            );
            self.draw_text(
                buf,
                bw,
                bh,
                false,
                d,
                desc_x,
                y + font_px * 0.85,
                font_px,
                palette.text,
            );
            y += row_h;
        }
        self.draw_text(
            buf,
            bw,
            bh,
            false,
            "Press Esc, H, or ? to close",
            card.x + pad,
            card.bottom() - pad + 1.0 * s,
            10.5 * s,
            palette.muted,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_context_menu(
        &mut self,
        buf: &mut [u32],
        bw: usize,
        bh: usize,
        s: f32,
        core: &CoreState,
        is_dark: bool,
        menu: &mut ContextMenuState,
    ) {
        let items = build_main_menu(core);
        let (rect, hits) = self.draw_menu_box(
            buf,
            bw,
            bh,
            s,
            menu.x * s,
            menu.y * s,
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
            let anchor_y = menu
                .main_hits
                .iter()
                .find(|(a, _)| matches!(a, MenuAction::Submenu(k) if *k == sub_kind))
                .map(|(_, r)| r.y * s)
                .unwrap_or(rect.y);
            let sub_w_est = 190.0 * s;
            let sx = if rect.right() + sub_w_est <= bw as f32 {
                rect.right() - 2.0 * s
            } else {
                (rect.x - sub_w_est + 2.0 * s).max(2.0)
            };
            let (sr, shits) = self.draw_menu_box(
                buf,
                bw,
                bh,
                s,
                sx,
                anchor_y,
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

    #[allow(clippy::too_many_arguments)]
    fn draw_menu_box(
        &mut self,
        buf: &mut [u32],
        bw: usize,
        bh: usize,
        s: f32,
        x: f32,
        y: f32,
        items: &[MenuItem],
        hovered: Option<usize>,
        is_dark: bool,
    ) -> (Rect, Vec<(MenuAction, Rect)>) {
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
        let font_px = 11.5 * s;
        let row_h = 21.0 * s;
        let sep_h = 7.0 * s;
        let pad_x = 12.0 * s;
        let check_w = 14.0 * s;

        let mut max_w = 155.0 * s;
        let mut total_h = 8.0 * s;
        for it in items {
            if it.separator {
                total_h += sep_h;
            } else {
                let w = self.fonts.measure(false, &it.label, font_px) + pad_x * 2.0 + check_w;
                if w > max_w {
                    max_w = w;
                }
                total_h += row_h;
            }
        }
        let w = max_w.min(bw as f32 - 8.0);
        let h = total_h.min(bh as f32 - 8.0);
        let rx = x.clamp(4.0, (bw as f32 - w - 4.0).max(4.0));
        let ry = y.clamp(4.0, (bh as f32 - h - 4.0).max(4.0));
        let box_rect = Rect::new(rx, ry, w, h);

        fill_rounded_rect(buf, bw, bh, box_rect, 6.0 * s, bg);
        stroke_rect(buf, bw, bh, box_rect, 1, border);

        let mut cy = ry + 4.0 * s;
        let mut hits = Vec::new();
        for (idx, it) in items.iter().enumerate() {
            if it.separator {
                let sy = cy + sep_h * 0.5;
                fill_rect_alpha(
                    buf,
                    bw,
                    bh,
                    Rect::new(rx + 8.0 * s, sy, w - 16.0 * s, 1.0),
                    border,
                );
                cy += sep_h;
                continue;
            }
            let r = Rect::new(rx + 3.0 * s, cy, w - 6.0 * s, row_h);
            let is_hov = hovered == Some(idx) && it.enabled;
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
            let base = cy + row_h * 0.5 + font_px * 0.34;
            if it.checked {
                self.draw_text(
                    buf,
                    bw,
                    bh,
                    false,
                    "✓",
                    rx + pad_x * 0.65,
                    base,
                    font_px,
                    fg,
                );
            }
            self.draw_text(
                buf,
                bw,
                bh,
                false,
                &it.label,
                rx + pad_x * 0.65 + check_w,
                base,
                font_px,
                fg,
            );
            if it.enabled
                && let Some(act) = &it.action
            {
                hits.push((act.clone(), r));
            }
            cy += row_h;
        }
        (box_rect, hits)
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
        let tw = self.fonts.measure(false, text, font_px);
        let pad_x = 9.0 * s;
        let pad_y = 4.0 * s;
        let w = tw + pad_x * 2.0;
        let h = font_px + pad_y * 2.0;
        let rect = Rect::new(cx - w * 0.5, cy - h * 0.5, w, h);
        fill_rounded_rect(buf, bw, bh, rect, 10.0 * s, bg);
        self.draw_text(
            buf,
            bw,
            bh,
            false,
            text,
            rect.x + pad_x,
            rect.y + h * 0.5 + font_px * 0.34,
            font_px,
            fg,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        buf: &mut [u32],
        bw: usize,
        bh: usize,
        mono: bool,
        text: &str,
        x: f32,
        baseline_y: f32,
        px_size: f32,
        color: Rgba,
    ) {
        let mut cursor_x = x;
        for ch in text.chars() {
            let Some(g) = self.fonts.glyph(mono, ch, px_size) else {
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
                    if px < 0 || px >= bw as i32 {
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

pub fn build_main_menu(core: &CoreState) -> Vec<MenuItem> {
    vec![
        MenuItem::submenu("Monitors", SubmenuKind::Monitors),
        MenuItem::submenu("Refresh Rate", SubmenuKind::Rate),
        MenuItem::submenu("Window Scale", SubmenuKind::Scale),
        MenuItem::sep(),
        MenuItem::item(
            if core.crop_mode {
                "Cancel Crop Mode (Esc)"
            } else {
                "Crop Region… (C / Shift+Drag)"
            },
            MenuAction::ToggleCropMode,
            false,
            true,
        ),
        MenuItem::item(
            "Reset Crop (Esc)",
            MenuAction::ResetCrop,
            false,
            core.is_cropped(),
        ),
        MenuItem::sep(),
        MenuItem::item(
            "TopMost (T)",
            MenuAction::ToggleTopMost,
            core.config.top_most,
            true,
        ),
        MenuItem::item(
            "Borderless PiP (B)",
            MenuAction::ToggleBorderless,
            core.config.borderless,
            true,
        ),
        MenuItem::item(
            "Lock Aspect Ratio (A)",
            MenuAction::ToggleAspectLock,
            core.config.lock_aspect_ratio,
            true,
        ),
        MenuItem::item(
            "Click-through (X)",
            MenuAction::ToggleClickThrough,
            core.click_through,
            true,
        ),
        MenuItem::submenu("Opacity", SubmenuKind::Opacity),
        MenuItem::sep(),
        MenuItem::item(
            "Save Settings",
            MenuAction::ToggleSave,
            core.can_save(),
            true,
        ),
        MenuItem::item(
            if cfg!(target_os = "macos") {
                "Reset Settings (⌘⇧R)"
            } else {
                "Reset Settings (Ctrl+Shift+R)"
            },
            MenuAction::ResetSettings,
            false,
            true,
        ),
        MenuItem::sep(),
        MenuItem::item("Keyboard Shortcuts (?)", MenuAction::ShowHelp, false, true),
    ]
}

pub fn build_submenu(core: &CoreState, kind: SubmenuKind) -> Vec<MenuItem> {
    match kind {
        SubmenuKind::Monitors => {
            let mut items = Vec::new();
            if core.monitors.is_empty() {
                items.push(MenuItem::item(
                    "No monitors detected",
                    MenuAction::RefreshMonitors,
                    false,
                    false,
                ));
            } else {
                for (idx, m) in core.monitors.iter().enumerate() {
                    items.push(MenuItem::item(
                        m.display_label(idx),
                        MenuAction::SelectMonitor(idx),
                        idx == core.active_monitor_idx,
                        true,
                    ));
                }
            }
            items.push(MenuItem::sep());
            items.push(MenuItem::item(
                "Refresh Monitors (R)",
                MenuAction::RefreshMonitors,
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
                    MenuAction::SetRate(idx),
                    idx == core.config.refresh_index,
                    true,
                )
            })
            .collect(),
        SubmenuKind::Scale => {
            let mut items = vec![
                MenuItem::item("Scale Up (↑)", MenuAction::ScaleUp, false, true),
                MenuItem::item("Scale Down (↓)", MenuAction::ScaleDown, false, true),
                MenuItem::sep(),
            ];
            for preset in [1.0_f32, 2.0, 3.0, 4.0, 5.0] {
                items.push(MenuItem::item(
                    format!("Scale {:.1}", preset),
                    MenuAction::SetScaleTenths((preset * 10.0).round() as u32),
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
                        MenuAction::SetOpacityPct(pct),
                        cur_pct.abs_diff(pct) <= 2,
                        true,
                    )
                })
                .collect()
        }
    }
}

fn pack_rgb(c: Rgba) -> u32 {
    ((c.r as u32) << 16) | ((c.g as u32) << 8) | (c.b as u32)
}

#[inline]
fn blend_pixel(dst: &mut u32, r: u8, g: u8, b: u8, alpha: u32) {
    if alpha == 0 {
        return;
    }
    if alpha >= 255 {
        *dst = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
        return;
    }
    let inv = 255 - alpha;
    let dr = (*dst >> 16) & 0xFF;
    let dg = (*dst >> 8) & 0xFF;
    let db = *dst & 0xFF;
    let nr = (r as u32 * alpha + dr * inv) / 255;
    let ng = (g as u32 * alpha + dg * inv) / 255;
    let nb = (b as u32 * alpha + db * inv) / 255;
    *dst = (nr << 16) | (ng << 8) | nb;
}

fn fill_rect_alpha(buf: &mut [u32], bw: usize, bh: usize, rect: Rect, color: Rgba) {
    let x0 = rect.x.round().max(0.0) as usize;
    let y0 = rect.y.round().max(0.0) as usize;
    let x1 = rect.right().round().clamp(0.0, bw as f32) as usize;
    let y1 = rect.bottom().round().clamp(0.0, bh as f32) as usize;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    if color.a == 255 {
        let px = pack_rgb(color);
        for y in y0..y1 {
            buf[y * bw + x0..y * bw + x1].fill(px);
        }
    } else {
        for y in y0..y1 {
            let row = &mut buf[y * bw + x0..y * bw + x1];
            for p in row {
                blend_pixel(p, color.r, color.g, color.b, color.a as u32);
            }
        }
    }
}

fn fill_rounded_rect(buf: &mut [u32], bw: usize, bh: usize, rect: Rect, radius: f32, color: Rgba) {
    let x0 = rect.x.floor().max(0.0) as usize;
    let y0 = rect.y.floor().max(0.0) as usize;
    let x1 = rect.right().ceil().clamp(0.0, bw as f32) as usize;
    let y1 = rect.bottom().ceil().clamp(0.0, bh as f32) as usize;
    let r = radius.min(rect.w * 0.5).min(rect.h * 0.5).max(0.0);
    let r2 = r * r;
    for y in y0..y1 {
        let fy = y as f32 + 0.5;
        let dy = if fy < rect.y + r {
            (rect.y + r) - fy
        } else if fy > rect.bottom() - r {
            fy - (rect.bottom() - r)
        } else {
            0.0
        };
        let row_off = y * bw;
        for x in x0..x1 {
            let fx = x as f32 + 0.5;
            let dx = if fx < rect.x + r {
                (rect.x + r) - fx
            } else if fx > rect.right() - r {
                fx - (rect.right() - r)
            } else {
                0.0
            };
            if dx * dx + dy * dy <= r2 {
                blend_pixel(
                    &mut buf[row_off + x],
                    color.r,
                    color.g,
                    color.b,
                    color.a as u32,
                );
            }
        }
    }
}

fn stroke_rect(buf: &mut [u32], bw: usize, bh: usize, rect: Rect, thickness: usize, color: Rgba) {
    let t = thickness.max(1) as f32;
    fill_rect_alpha(buf, bw, bh, Rect::new(rect.x, rect.y, rect.w, t), color);
    fill_rect_alpha(
        buf,
        bw,
        bh,
        Rect::new(rect.x, rect.bottom() - t, rect.w, t),
        color,
    );
    fill_rect_alpha(buf, bw, bh, Rect::new(rect.x, rect.y, t, rect.h), color);
    fill_rect_alpha(
        buf,
        bw,
        bh,
        Rect::new(rect.right() - t, rect.y, t, rect.h),
        color,
    );
}

fn blit_frame_cropped(
    buf: &mut [u32],
    bw: usize,
    bh: usize,
    frame: &CapturedFrame,
    dst: Rect,
    uv: crate::crop::UvRect,
) {
    let fw = frame.width as usize;
    let fh = frame.height as usize;
    if fw == 0 || fh == 0 || frame.pixels.len() < fw * fh {
        return;
    }
    let dx0 = dst.x.round().max(0.0) as usize;
    let dy0 = dst.y.round().max(0.0) as usize;
    let dx1 = dst.right().round().clamp(0.0, bw as f32) as usize;
    let dy1 = dst.bottom().round().clamp(0.0, bh as f32) as usize;
    let dw = dx1.saturating_sub(dx0);
    let dh = dy1.saturating_sub(dy0);
    if dw == 0 || dh == 0 {
        return;
    }

    let sx0 = ((uv.min_x.clamp(0.0, 1.0) * fw as f32).floor() as usize).min(fw - 1);
    let sy0 = ((uv.min_y.clamp(0.0, 1.0) * fh as f32).floor() as usize).min(fh - 1);
    let sx1 = ((uv.max_x.clamp(0.0, 1.0) * fw as f32).ceil() as usize).clamp(sx0 + 1, fw);
    let sy1 = ((uv.max_y.clamp(0.0, 1.0) * fh as f32).ceil() as usize).clamp(sy0 + 1, fh);
    let sw = sx1 - sx0;
    let sh = sy1 - sy0;

    if dw == sw && dh == sh {
        for row in 0..dh {
            let s_off = (sy0 + row) * fw + sx0;
            let d_off = (dy0 + row) * bw + dx0;
            buf[d_off..d_off + dw].copy_from_slice(&frame.pixels[s_off..s_off + dw]);
        }
        return;
    }

    // Precompute X lookup table once per frame blit for ultra-fast inner loop.
    let x_map: Vec<usize> = (0..dw).map(|dx| sx0 + (dx * sw) / dw).collect();
    for row in 0..dh {
        let sy = sy0 + (row * sh) / dh;
        let s_row = &frame.pixels[sy * fw..sy * fw + fw];
        let d_row = &mut buf[(dy0 + row) * bw + dx0..(dy0 + row) * bw + dx1];
        for (dst_px, &sx) in d_row.iter_mut().zip(&x_map) {
            *dst_px = s_row[sx];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crop::CropRect;

    #[test]
    fn blit_frame_cropped_stays_in_bounds() {
        let frame = CapturedFrame {
            width: 4,
            height: 4,
            source_size: [4, 4],
            captured_crop: CropRect::full(),
            pixels: vec![0x0011_2233; 16],
            backend: "test",
        };
        let mut buf = vec![0u32; 8 * 8];
        let uv = CropRect::full().uv_within(CropRect::full());
        blit_frame_cropped(
            &mut buf,
            8,
            8,
            &frame,
            Rect::new(-2.0, -2.0, 12.0, 12.0),
            uv,
        );
        assert_eq!(buf[0], 0x0011_2233);
        assert_eq!(buf[63], 0x0011_2233);
    }

    #[test]
    fn context_menu_contains_expected_sections() {
        let core = CoreState::new(crate::config::AppConfig::default(), true, false);
        let items = build_main_menu(&core);
        assert!(items.iter().any(|i| i.label.starts_with("Monitors")));
        assert!(items.iter().any(|i| i.label.starts_with("Opacity")));
        let op = build_submenu(&core, SubmenuKind::Opacity);
        assert_eq!(op.len(), OPACITY_PRESETS.len());
    }
}
