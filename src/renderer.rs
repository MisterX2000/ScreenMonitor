use std::collections::{HashMap, HashSet};
use std::path::Path;

use fontdue::{Font, FontSettings};

use crate::capture::{CapturedFrame, avg4_rgb};
use crate::config::{MAX_OPACITY, OPACITY_PRESETS, REFRESH_PRESETS};
use crate::state::{
    APP_VERSION, CoreState, HELP_SHORTCUT_ROWS, Rect, Rgba, STATUS_BAR_HEIGHT, ThemePalette,
    fit_aspect, scale_to_percent,
};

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    Submenu(SubmenuKind),
    SelectMonitor(usize),
    RefreshMonitors,
    SetRate(usize),
    ScaleUp,
    ScaleDown,
    ResetScale,
    SetScaleTenths(u32),
    TogglePause,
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
    pub has_submenu: bool,
}

impl MenuItem {
    fn item(label: impl Into<String>, action: MenuAction, checked: bool, enabled: bool) -> Self {
        Self {
            label: label.into(),
            action: Some(action),
            checked,
            enabled,
            separator: false,
            has_submenu: false,
        }
    }

    fn submenu(label: &str, kind: SubmenuKind) -> Self {
        Self {
            label: label.to_string(),
            action: Some(MenuAction::Submenu(kind)),
            checked: false,
            enabled: true,
            separator: false,
            has_submenu: true,
        }
    }

    fn sep() -> Self {
        Self {
            label: String::new(),
            action: None,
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
    pub main_hits: Vec<(MenuAction, Rect)>,
    pub sub_hits: Vec<(MenuAction, Rect)>,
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

struct CachedGlyph {
    width: usize,
    height: usize,
    xmin: i32,
    ymin: i32,
    advance: f32,
    bitmap: Vec<u8>,
}

const UI_EXTRA_CHARS: &[char] = &[
    '•', '▸', '✓', '→', '←', '↑', '↓', '…', '⌘', '⇧', '×', '—', '–',
];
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

fn rasterize_with_fallback(
    primary: &Font,
    sym_font: &mut Option<Option<Font>>,
    symbol_path: Option<&'static str>,
    ch: char,
    px_size: f32,
) -> CachedGlyph {
    if primary.lookup_glyph_index(ch) != 0 {
        return rasterize_glyph(primary, ch, px_size);
    }
    if let Some(path) = symbol_path {
        let loaded = sym_font.get_or_insert_with(|| load_font_once(path));
        if let Some(sym) = loaded.as_ref()
            && sym.lookup_glyph_index(ch) != 0
        {
            return rasterize_glyph(sym, ch, px_size);
        }
    }
    rasterize_glyph(primary, ch, px_size)
}

struct FontCache {
    sans_path: Option<&'static str>,
    mono_path: Option<&'static str>,
    symbol_path: Option<&'static str>,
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
        let symbol_paths: &[&str] = if cfg!(target_os = "windows") {
            &[
                r"C:\Windows\Fonts\seguisym.ttf",
                r"C:\Windows\Fonts\segmdl2.ttf",
            ]
        } else if cfg!(target_os = "macos") {
            &[
                "/System/Library/Fonts/Apple Symbols.ttf",
                "/System/Library/Fonts/Menlo.ttc",
            ]
        } else {
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
                "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
            ]
        };

        let find_first = |paths: &[&'static str]| -> Option<&'static str> {
            paths.iter().copied().find(|p| Path::new(p).exists())
        };

        let sans_path = find_first(sans_paths);
        let mono_path = find_first(mono_paths).or(sans_path);
        let symbol_path = find_first(symbol_paths);
        Self {
            sans_path,
            mono_path,
            symbol_path,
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
        let mut sym_font: Option<Option<Font>> = None;
        let sym_path = self.symbol_path;

        for &size_key in size_keys {
            let px = size_key as f32 / 10.0;
            if self.primed_sizes.insert((mono, size_key)) {
                for ch in ' '..='~' {
                    self.glyphs.entry((mono, ch, size_key)).or_insert_with(|| {
                        rasterize_with_fallback(&font, &mut sym_font, sym_path, ch, px)
                    });
                }
                for &ch in UI_EXTRA_CHARS {
                    self.glyphs.entry((mono, ch, size_key)).or_insert_with(|| {
                        rasterize_with_fallback(&font, &mut sym_font, sym_path, ch, px)
                    });
                }
            }
            if let Some(ch) = extra_char {
                self.glyphs.entry((mono, ch, size_key)).or_insert_with(|| {
                    rasterize_with_fallback(&font, &mut sym_font, sym_path, ch, px)
                });
            }
        }
        // `font` and `sym_font` (and their TTF bytes) drop here immediately.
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

struct BarChipSpec {
    kind: ChipKind,
    label: String,
    text_color: Rgba,
    active_badge: bool,
    secondary: bool,
}

pub struct UiRenderer {
    fonts: FontCache,
    pub chip_hits: Vec<(ChipKind, Rect)>,
    x_map_a: Vec<usize>,
    x_map_b: Vec<usize>,
}

impl UiRenderer {
    pub fn new() -> Self {
        Self {
            fonts: FontCache::load(),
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
            // Only fill letterbox / pillarbox strips outside the blitted frame.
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
            let tw = self.fonts.measure(false, msg, font_px);
            self.draw_text(
                buf,
                bw,
                bh,
                false,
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
            let tw = self.fonts.measure(false, err, font_px);
            self.draw_text_clipped(
                buf,
                bw,
                bh,
                false,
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
            // Clear only the 24px bar strip before compositing bar_bg.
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
    fn draw_status_bar(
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
        let q_text_w = self.fonts.measure(false, "?", font_px);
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
            false,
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
                let tw = self.fonts.measure(false, &spec.label, font_px);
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
                false,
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
        let vw = self.fonts.measure(false, &ver, small_px);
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
                false,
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
            false,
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
                true,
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
                    false,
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
                false,
                "Press Esc, H, or ? to close",
                card.x + pad,
                card.bottom() - pad + 1.0 * s,
                10.5 * s,
                palette.muted,
                clip_right,
            );
        }
    }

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
                let w = self.fonts.measure(false, &it.label, font_px)
                    + pad_x * 1.5
                    + check_w
                    + extra_right;
                if w > max_w {
                    max_w = w;
                }
                total_h += row_h;
            }
        }
        (max_w, total_h)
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
                        .find(|(a, _)| matches!(a, MenuAction::Submenu(k) if *k == sub_kind))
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
            let is_clickable = it.enabled && it.action.is_some();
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
                false,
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
            if let Some(act) = &it.action
                && it.enabled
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
        let tw = self.fonts.measure(false, text, font_px);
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
            false,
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
        mono: bool,
        text: &str,
        x: f32,
        baseline_y: f32,
        px_size: f32,
        color: Rgba,
    ) {
        self.draw_text_clipped(
            buf, bw, bh, mono, text, x, baseline_y, px_size, color, bw as f32,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_clipped(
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
        max_x: f32,
    ) {
        let clip_x1 = max_x.round().clamp(0.0, bw as f32) as i32;
        let mut cursor_x = x;
        for ch in text.chars() {
            if cursor_x >= max_x {
                break;
            }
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
            MenuAction::TogglePause,
            core.paused,
            true,
        ),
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
                MenuItem::item("Larger (+)", MenuAction::ScaleUp, false, true),
                MenuItem::item("Smaller (-)", MenuAction::ScaleDown, false, true),
                MenuItem::item("Reset Size (0)", MenuAction::ResetScale, false, true),
                MenuItem::sep(),
            ];
            for preset in [1.0_f32, 2.0, 3.0, 4.0, 5.0] {
                items.push(MenuItem::item(
                    format!("{}%", scale_to_percent(preset)),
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

fn dist_point_to_segment(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-6 {
        return ((px - x0).powi(2) + (py - y0).powi(2)).sqrt();
    }
    let t = (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0);
    let cx = x0 + t * dx;
    let cy = y0 + t * dy;
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

/// Draws a crisp anti-aliased vector checkmark (`✓`) without relying on font glyph availability.
#[allow(clippy::too_many_arguments)]
fn draw_checkmark(
    buf: &mut [u32],
    bw: usize,
    bh: usize,
    x: f32,
    cy: f32,
    size: f32,
    s: f32,
    color: Rgba,
) {
    let x0 = x + size * 0.12;
    let y0 = cy + size * 0.04;
    let x1 = x + size * 0.40;
    let y1 = cy + size * 0.34;
    let x2 = x + size * 0.90;
    let y2 = cy - size * 0.30;
    let half_thick = (0.72 * s).max(0.65);

    let min_x = (x0.min(x1).min(x2) - half_thick - 1.5).floor().max(0.0) as usize;
    let max_x = (x0.max(x1).max(x2) + half_thick + 1.5)
        .ceil()
        .clamp(0.0, bw as f32) as usize;
    let min_y = (y0.min(y1).min(y2) - half_thick - 1.5).floor().max(0.0) as usize;
    let max_y = (y0.max(y1).max(y2) + half_thick + 1.5)
        .ceil()
        .clamp(0.0, bh as f32) as usize;

    for py in min_y..max_y {
        let fy = py as f32 + 0.5;
        let row = py * bw;
        for px in min_x..max_x {
            let fx = px as f32 + 0.5;
            let d1 = dist_point_to_segment(fx, fy, x0, y0, x1, y1);
            let d2 = dist_point_to_segment(fx, fy, x1, y1, x2, y2);
            let d = d1.min(d2);
            let cov = (half_thick + 0.7 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                let a = (cov * color.a as f32).round() as u32;
                blend_pixel(&mut buf[row + px], color.r, color.g, color.b, a);
            }
        }
    }
}

/// Draws a crisp filled right-pointing submenu triangle (`▸`) aligned to `right_x`.
fn draw_submenu_arrow(
    buf: &mut [u32],
    bw: usize,
    bh: usize,
    right_x: f32,
    cy: f32,
    size: f32,
    color: Rgba,
) {
    let tip_x = right_x;
    let base_x = right_x - size * 0.55;
    let half_h = size * 0.45;
    let min_x = (base_x - 1.0).floor().max(0.0) as usize;
    let max_x = (tip_x + 1.0).ceil().clamp(0.0, bw as f32) as usize;
    let min_y = (cy - half_h - 1.0).floor().max(0.0) as usize;
    let max_y = (cy + half_h + 1.0).ceil().clamp(0.0, bh as f32) as usize;
    let span_x = (tip_x - base_x).max(1.0);

    for py in min_y..max_y {
        let fy = py as f32 + 0.5;
        let dy = (fy - cy).abs();
        if dy > half_h + 0.6 {
            continue;
        }
        let max_fx = tip_x - (dy / half_h) * span_x;
        let row = py * bw;
        for px in min_x..max_x {
            let fx = px as f32 + 0.5;
            if fx < base_x - 0.5 || fx > max_fx + 0.5 {
                continue;
            }
            let left_cov = (fx - (base_x - 0.5)).clamp(0.0, 1.0);
            let right_cov = ((max_fx + 0.5) - fx).clamp(0.0, 1.0);
            let cov = left_cov.min(right_cov);
            if cov > 0.0 {
                let a = (cov * color.a as f32).round() as u32;
                blend_pixel(&mut buf[row + px], color.r, color.g, color.b, a);
            }
        }
    }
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

#[allow(clippy::too_many_arguments)]
fn blit_frame_cropped(
    buf: &mut [u32],
    bw: usize,
    bh: usize,
    frame: &CapturedFrame,
    dst: Rect,
    uv: crate::crop::UvRect,
    x_map_a: &mut Vec<usize>,
    x_map_b: &mut Vec<usize>,
) -> (usize, usize, usize, usize) {
    let fw = frame.width as usize;
    let fh = frame.height as usize;
    if fw == 0 || fh == 0 || frame.pixels.len() < fw * fh {
        return (0, 0, 0, 0);
    }
    let dx0 = dst.x.round().max(0.0) as usize;
    let dy0 = dst.y.round().max(0.0) as usize;
    let dx1 = dst.right().round().clamp(0.0, bw as f32) as usize;
    let dy1 = dst.bottom().round().clamp(0.0, bh as f32) as usize;
    let dw = dx1.saturating_sub(dx0);
    let dh = dy1.saturating_sub(dy0);
    if dw == 0 || dh == 0 {
        return (0, 0, 0, 0);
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
        return (dx0, dy0, dx1, dy1);
    }

    if sw > dw || sh > dh {
        let max_sx = sx1 - 1;
        let max_sy = sy1 - 1;
        x_map_a.clear();
        x_map_b.clear();
        x_map_a.reserve(dw);
        x_map_b.reserve(dw);
        for dx in 0..dw {
            x_map_a.push((sx0 + ((dx * 4 + 1) * sw) / (dw * 4)).min(max_sx));
            x_map_b.push((sx0 + ((dx * 4 + 3) * sw) / (dw * 4)).min(max_sx));
        }
        for row in 0..dh {
            let sy_a = (sy0 + ((row * 4 + 1) * sh) / (dh * 4)).min(max_sy);
            let sy_b = (sy0 + ((row * 4 + 3) * sh) / (dh * 4)).min(max_sy);
            let s_row_a = &frame.pixels[sy_a * fw..sy_a * fw + fw];
            let s_row_b = &frame.pixels[sy_b * fw..sy_b * fw + fw];
            let d_row = &mut buf[(dy0 + row) * bw + dx0..(dy0 + row) * bw + dx1];
            for (dx, dst_px) in d_row.iter_mut().enumerate() {
                let sxa = x_map_a[dx];
                let sxb = x_map_b[dx];
                *dst_px = avg4_rgb(s_row_a[sxa], s_row_a[sxb], s_row_b[sxa], s_row_b[sxb]);
            }
        }
        return (dx0, dy0, dx1, dy1);
    }

    // Reuse X lookup table across frames for fast nearest-neighbor upscaling.
    x_map_a.clear();
    x_map_a.reserve(dw);
    for dx in 0..dw {
        x_map_a.push(sx0 + (dx * sw) / dw);
    }
    for row in 0..dh {
        let sy = sy0 + (row * sh) / dh;
        let s_row = &frame.pixels[sy * fw..sy * fw + fw];
        let d_row = &mut buf[(dy0 + row) * bw + dx0..(dy0 + row) * bw + dx1];
        for (dst_px, &sx) in d_row.iter_mut().zip(x_map_a.iter()) {
            *dst_px = s_row[sx];
        }
    }
    (dx0, dy0, dx1, dy1)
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
        let mut x_a = Vec::new();
        let mut x_b = Vec::new();
        let uv = CropRect::full().uv_within(CropRect::full());
        blit_frame_cropped(
            &mut buf,
            8,
            8,
            &frame,
            Rect::new(-2.0, -2.0, 12.0, 12.0),
            uv,
            &mut x_a,
            &mut x_b,
        );
        assert_eq!(buf[0], 0x0011_2233);
        assert_eq!(buf[63], 0x0011_2233);
    }

    #[test]
    fn context_menu_contains_expected_sections() {
        let core = CoreState::new(crate::config::AppConfig::default(), true, false);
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
        let core = CoreState::new(crate::config::AppConfig::default(), true, false);
        // Not cropped -> "Reset Crop (Esc)" is disabled, preceded by a separator.
        let mut renderer = UiRenderer::new();
        let mut buf = vec![0u32; 480 * 480];
        let mut menu = ContextMenuState::full(10.0, 10.0);
        // First render to populate hit rects.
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
        // Find "TopMost (T)" hit index (comes after separator + disabled Reset Crop + separator).
        let topmost_idx = menu
            .main_hits
            .iter()
            .position(|(a, _)| *a == MenuAction::ToggleTopMost)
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
        // Sample pixel inside TopMost row's left margin (inside highlight rect, before text).
        let px_x = (topmost_rect.x + 6.0).round() as usize;
        let px_y = (topmost_rect.y + 4.0).round() as usize;
        let color = buf[px_y * 480 + px_x];
        // Hover highlight in dark mode is blue-ish (B > R + 40).
        let r = (color >> 16) & 0xFF;
        let b = color & 0xFF;
        assert!(
            b > r + 40,
            "expected blue hover highlight on TopMost row, got RGB=({r},{},{b})",
            (color >> 8) & 0xFF
        );
    }

    #[test]
    fn narrow_status_bar_never_overlaps_help_chip() {
        let core = CoreState::new(crate::config::AppConfig::default(), true, false);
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
                    "chip {kind:?} ({:?}) overlapped Help ({:?})",
                    r,
                    help_rect
                );
            }
        }
    }

    #[test]
    fn popup_menu_anchors_upward_above_status_bar() {
        let core = CoreState::new(crate::config::AppConfig::default(), true, false);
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
    fn system_fonts_and_symbol_fallback_cover_all_ui_glyphs() {
        let fc = FontCache::load();
        let Some(sans_path) = fc.sans_path else {
            return; // Headless CI without system fonts installed.
        };
        let sans = load_font_once(sans_path).expect("load sans font");
        let mono = fc.mono_path.and_then(load_font_once);
        let sym = fc.symbol_path.and_then(load_font_once);
        let has_glyph = |primary: &Font, ch: char| -> bool {
            primary.lookup_glyph_index(ch) != 0
                || sym.as_ref().is_some_and(|s| s.lookup_glyph_index(ch) != 0)
        };

        for &ch in UI_EXTRA_CHARS {
            assert!(
                has_glyph(&sans, ch),
                "missing sans+symbol glyph for U+{:04X} ('{ch}')",
                ch as u32
            );
        }
        let core = CoreState::new(crate::config::AppConfig::default(), true, false);
        for item in build_main_menu(&core) {
            for ch in item.label.chars().filter(|c| !c.is_whitespace()) {
                assert!(
                    has_glyph(&sans, ch),
                    "missing menu glyph U+{:04X} ('{ch}') in {:?}",
                    ch as u32,
                    item.label
                );
            }
        }
        if let Some(mono_font) = mono.as_ref() {
            for (k, d) in HELP_SHORTCUT_ROWS {
                for ch in k.chars().filter(|c| !c.is_whitespace()) {
                    assert!(
                        has_glyph(mono_font, ch),
                        "missing mono help glyph U+{:04X} ('{ch}') in {k:?}",
                        ch as u32
                    );
                }
                for ch in d.chars().filter(|c| !c.is_whitespace()) {
                    assert!(
                        has_glyph(&sans, ch),
                        "missing sans help glyph U+{:04X} ('{ch}') in {d:?}",
                        ch as u32
                    );
                }
            }
        }
    }

    #[test]
    fn menu_clips_overflow_on_tiny_window_without_out_of_bounds_hits() {
        let core = CoreState::new(crate::config::AppConfig::default(), true, false);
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
        let core = CoreState::new(crate::config::AppConfig::default(), true, false);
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
                .any(|(a, _)| *a == MenuAction::ResetSettings),
            "ResetSettings should remain reachable on a 294px tall window"
        );
        assert!(
            menu.main_hits
                .iter()
                .any(|(a, _)| *a == MenuAction::ShowHelp),
            "ShowHelp should remain reachable on a 294px tall window"
        );
    }

    #[test]
    fn upward_popup_never_overlaps_status_bar_on_short_window() {
        let core = CoreState::new(crate::config::AppConfig::default(), true, false);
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
}
