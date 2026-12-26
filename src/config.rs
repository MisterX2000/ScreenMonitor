use std::fs;
use std::path::PathBuf;

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::crop::CropRect;

/// Supported refresh interval presets in milliseconds (fastest to slowest).
pub const REFRESH_INTERVALS_MS: &[u64] = &[16, 33, 50, 100, 250, 500, 1000, 2500, 5000];
pub const DEFAULT_REFRESH_INDEX: usize = 3; // 100 ms

pub const MIN_SCALE: f32 = 1.0;
pub const MAX_SCALE: f32 = 10.0;
pub const SCALE_STEP: f32 = 0.5;
pub const DEFAULT_SCALE: f32 = 3.0;

pub const MIN_OPACITY: f32 = 0.15;
pub const MAX_OPACITY: f32 = 1.0;
pub const OPACITY_STEP: f32 = 0.1;

/// Formats a refresh interval in milliseconds for compact status-bar display.
pub fn format_rate(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else if ms % 1000 == 0 {
        format!("{}s", ms / 1000)
    } else {
        format!("{:.1}s", ms as f32 / 1000.0)
    }
}

/// Command-line options controlling startup persistence behavior.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CliOptions {
    pub no_save: bool,
    pub reset: bool,
    pub show_help: bool,
}

/// Parses supported CLI flags (`--no-save`, `--reset`, `-h`/`--help`).
pub fn parse_cli_args<I, S>(args: I) -> CliOptions
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut opts = CliOptions::default();
    for arg in args {
        match arg.as_ref() {
            "--no-save" => opts.no_save = true,
            "--reset" => opts.reset = true,
            "-h" | "--help" => opts.show_help = true,
            _ => {}
        }
    }
    opts
}

/// Persistent application settings stored as TOML.
///
/// Click-through state is intentionally excluded so the app always launches interactive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub save_settings: bool,
    pub monitor_id: Option<u32>,
    pub monitor_name: Option<String>,
    pub monitor_index: usize,
    pub scale: f32,
    pub refresh_index: usize,
    pub top_most: bool,
    pub borderless: bool,
    pub opacity: f32,
    pub window_pos: Option<[f32; 2]>,
    pub window_size: Option<[f32; 2]>,
    pub crop: Option<CropRect>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            save_settings: true,
            monitor_id: None,
            monitor_name: None,
            monitor_index: 0,
            scale: DEFAULT_SCALE,
            refresh_index: DEFAULT_REFRESH_INDEX,
            top_most: false,
            borderless: false,
            opacity: MAX_OPACITY,
            window_pos: None,
            window_size: None,
            crop: None,
        }
    }
}

impl AppConfig {
    pub fn refresh_interval_ms(&self) -> u64 {
        let idx = self
            .refresh_index
            .min(REFRESH_INTERVALS_MS.len().saturating_sub(1));
        REFRESH_INTERVALS_MS[idx]
    }

    pub fn sanitized(mut self) -> Self {
        if !self.scale.is_finite() {
            self.scale = DEFAULT_SCALE;
        }
        self.scale = self.scale.clamp(MIN_SCALE, MAX_SCALE);

        if self.refresh_index >= REFRESH_INTERVALS_MS.len() {
            self.refresh_index = DEFAULT_REFRESH_INDEX;
        }

        if !self.opacity.is_finite() {
            self.opacity = MAX_OPACITY;
        }
        self.opacity = self.opacity.clamp(MIN_OPACITY, MAX_OPACITY);

        self.crop = self
            .crop
            .and_then(CropRect::sanitized)
            .filter(|c| !c.is_full());

        if let Some([x, y]) = self.window_pos {
            if !x.is_finite() || !y.is_finite() {
                self.window_pos = None;
            }
        }
        if let Some([w, h]) = self.window_size {
            if !w.is_finite() || !h.is_finite() || w < 120.0 || h < 80.0 {
                self.window_size = None;
            }
        }

        self
    }

    pub fn config_path() -> Option<PathBuf> {
        let proj = ProjectDirs::from("com", "ScreenMonitor", "ScreenMonitor")?;
        Some(proj.config_dir().join("config.toml"))
    }

    pub fn load_with_options(opts: CliOptions) -> Self {
        if opts.reset {
            Self::delete_file();
            return Self::default();
        }
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(cfg) = toml::from_str::<Self>(&raw) else {
            return Self::default();
        };
        if !cfg.save_settings {
            return Self {
                save_settings: false,
                ..Self::default()
            };
        }
        cfg.sanitized()
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(serialized) = toml::to_string_pretty(self) {
            let _ = fs::write(path, serialized);
        }
    }

    pub fn save_disabled_marker() {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, "save_settings = false\n");
    }

    pub fn delete_file() {
        if let Some(path) = Self::config_path() {
            if let Err(err) = fs::remove_file(path) {
                if err.kind() != std::io::ErrorKind::NotFound {
                    // Best-effort cleanup; ignore permission/IO errors.
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_formatting() {
        assert_eq!(format_rate(16), "16ms");
        assert_eq!(format_rate(100), "100ms");
        assert_eq!(format_rate(500), "500ms");
        assert_eq!(format_rate(1000), "1s");
        assert_eq!(format_rate(2500), "2.5s");
        assert_eq!(format_rate(5000), "5s");
    }

    #[test]
    fn toml_roundtrip() {
        let cfg = AppConfig {
            save_settings: true,
            monitor_id: Some(42),
            monitor_name: Some("Built-in Retina Display".to_string()),
            monitor_index: 1,
            scale: 2.5,
            refresh_index: 2,
            top_most: true,
            borderless: true,
            opacity: 0.75,
            window_pos: Some([120.0, 80.0]),
            window_size: Some([640.0, 384.0]),
            crop: Some(CropRect {
                min_x: 0.1,
                min_y: 0.2,
                max_x: 0.8,
                max_y: 0.9,
            }),
        };

        let encoded = toml::to_string_pretty(&cfg).expect("serialize");
        let decoded: AppConfig = toml::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded.sanitized(), cfg);
    }

    #[test]
    fn partial_toml_uses_defaults() {
        let decoded: AppConfig = toml::from_str("scale = 4.0\ntop_most = true\n").expect("parse");
        assert_eq!(decoded.scale, 4.0);
        assert!(decoded.top_most);
        assert_eq!(decoded.refresh_index, DEFAULT_REFRESH_INDEX);
        assert_eq!(decoded.opacity, MAX_OPACITY);
        assert!(!decoded.borderless);
    }

    #[test]
    fn sanitized_clamps_out_of_range_values() {
        let bad = AppConfig {
            scale: 99.0,
            refresh_index: 999,
            opacity: 0.01,
            crop: Some(CropRect::full()),
            window_size: Some([10.0, 10.0]),
            ..Default::default()
        };
        let clean = bad.sanitized();
        assert_eq!(clean.scale, MAX_SCALE);
        assert_eq!(clean.refresh_index, DEFAULT_REFRESH_INDEX);
        assert_eq!(clean.opacity, MIN_OPACITY);
        assert!(clean.crop.is_none());
        assert!(clean.window_size.is_none());
    }

    #[test]
    fn disabled_save_settings_starts_with_defaults() {
        let decoded: AppConfig =
            toml::from_str("save_settings = false\nscale = 5.0\n").expect("parse");
        let effective = if !decoded.save_settings {
            AppConfig {
                save_settings: false,
                ..AppConfig::default()
            }
        } else {
            decoded.sanitized()
        };
        assert!(!effective.save_settings);
        assert_eq!(effective.scale, DEFAULT_SCALE);
    }

    #[test]
    fn cli_arg_parsing() {
        assert_eq!(parse_cli_args::<[&str; 0], _>([]), CliOptions::default());
        assert_eq!(
            parse_cli_args(["--no-save", "--reset"]),
            CliOptions {
                no_save: true,
                reset: true,
                show_help: false,
            }
        );
        assert!(parse_cli_args(["-h"]).show_help);
        assert!(parse_cli_args(["--help"]).show_help);
    }
}
