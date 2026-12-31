use std::collections::{HashMap, HashSet};

use fontdue::{Font, FontSettings};

const INTER_REGULAR_TTF: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");

const UI_EXTRA_CHARS: &[char] = &['•', '→', '←', '↑', '↓', '…', '⌘', '⇧', '×', '—', '–'];
const UI_SIZES: &[f32] = &[10.5, 11.0, 11.5, 12.0, 13.0];

pub struct CachedGlyph {
    pub width: usize,
    pub height: usize,
    pub xmin: i32,
    pub ymin: i32,
    pub advance: f32,
    pub bitmap: Vec<u8>,
}

fn size_key_for(px_size: f32) -> u16 {
    (px_size.max(6.0) * 10.0).round() as u16
}

fn load_embedded_font() -> Option<Font> {
    Font::from_bytes(
        INTER_REGULAR_TTF,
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

/// Transient rasterize-and-drop glyph cache backed by the embedded Inter Regular TTF.
pub struct FontCache {
    glyphs: HashMap<(char, u16), CachedGlyph>,
    primed_sizes: HashSet<u16>,
    dpi_milli: u32,
}

impl FontCache {
    pub fn new() -> Self {
        Self {
            glyphs: HashMap::new(),
            primed_sizes: HashSet::new(),
            dpi_milli: 0,
        }
    }

    pub fn set_dpi_scale(&mut self, dpi_scale: f32) {
        let milli = (dpi_scale.max(0.5) * 1000.0).round() as u32;
        if self.dpi_milli == milli {
            return;
        }
        self.dpi_milli = milli;
        self.glyphs.clear();
        self.primed_sizes.clear();
        // Pre-rasterize all standard UI sizes in a single transient load,
        // then immediately drop `Font` and its tessellated outline memory.
        let sizes: Vec<u16> = UI_SIZES
            .iter()
            .map(|sz| size_key_for(sz * dpi_scale))
            .collect();
        self.rasterize_batch(&sizes, None);
    }

    fn rasterize_batch(&mut self, size_keys: &[u16], extra_char: Option<char>) {
        let Some(font) = load_embedded_font() else {
            return;
        };

        for &size_key in size_keys {
            let px = size_key as f32 / 10.0;
            if self.primed_sizes.insert(size_key) {
                for ch in ' '..='~' {
                    self.glyphs
                        .entry((ch, size_key))
                        .or_insert_with(|| rasterize_glyph(&font, ch, px));
                }
                for &ch in UI_EXTRA_CHARS {
                    self.glyphs
                        .entry((ch, size_key))
                        .or_insert_with(|| rasterize_glyph(&font, ch, px));
                }
            }
            if let Some(ch) = extra_char {
                self.glyphs
                    .entry((ch, size_key))
                    .or_insert_with(|| rasterize_glyph(&font, ch, px));
            }
        }
        // `font` drops here immediately, freeing outline memory.
    }

    pub fn glyph(&mut self, ch: char, px_size: f32) -> Option<&CachedGlyph> {
        let size_key = size_key_for(px_size);
        let key = (ch, size_key);
        if !self.glyphs.contains_key(&key) {
            self.rasterize_batch(&[size_key], Some(ch));
        }
        self.glyphs.get(&key)
    }

    pub fn measure(&mut self, text: &str, px_size: f32) -> f32 {
        let mut w = 0.0_f32;
        for ch in text.chars() {
            if let Some(g) = self.glyph(ch, px_size) {
                w += g.advance;
            } else {
                w += px_size * 0.55;
            }
        }
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::state::{CoreState, HELP_SHORTCUT_ROWS};
    use crate::ui::menu::build_main_menu;

    #[test]
    fn embedded_font_covers_all_ui_glyphs() {
        let font = load_embedded_font().expect("embedded Inter-Regular.ttf should load");
        for &ch in UI_EXTRA_CHARS {
            assert_ne!(
                font.lookup_glyph_index(ch),
                0,
                "missing glyph for U+{:04X} ('{ch}')",
                ch as u32
            );
        }
        let core = CoreState::new(AppConfig::default(), true, false);
        for item in build_main_menu(&core) {
            for ch in item.label.chars().filter(|c| !c.is_whitespace()) {
                assert_ne!(
                    font.lookup_glyph_index(ch),
                    0,
                    "missing menu glyph U+{:04X} ('{ch}') in {:?}",
                    ch as u32,
                    item.label
                );
            }
        }
        for (k, d) in HELP_SHORTCUT_ROWS {
            for ch in k.chars().chain(d.chars()).filter(|c| !c.is_whitespace()) {
                assert_ne!(
                    font.lookup_glyph_index(ch),
                    0,
                    "missing help glyph U+{:04X} ('{ch}') in ({k:?}, {d:?})",
                    ch as u32
                );
            }
        }
    }
}
