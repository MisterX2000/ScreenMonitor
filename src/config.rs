use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use clap::{CommandFactory, FromArgMatches, Parser};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::crop::CropRect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefreshPreset {
    pub interval: Duration,
    /// Compact label for the status bar, PiP hover pill, and toasts.
    pub label: &'static str,
    /// Detailed label for the right-click context menu.
    pub menu_label: &'static str,
}

/// Supported refresh rate presets (fastest to slowest).
pub const REFRESH_PRESETS: &[RefreshPreset] = &[
    RefreshPreset {
        interval: Duration::from_micros(16_667),
        label: "60 fps",
        menu_label: "60 fps (16.7ms)",
    },
    RefreshPreset {
        interval: Duration::from_micros(33_333),
        label: "30 fps",
        menu_label: "30 fps (33.3ms)",
    },
    RefreshPreset {
        interval: Duration::from_millis(50),
        label: "20 fps",
        menu_label: "20 fps (50ms)",
    },
    RefreshPreset {
        interval: Duration::from_millis(100),
        label: "10 fps",
        menu_label: "10 fps (100ms)",
    },
    RefreshPreset {
        interval: Duration::from_millis(250),
        label: "4 fps",
        menu_label: "4 fps (250ms)",
    },
    RefreshPreset {
        interval: Duration::from_millis(500),
        label: "2 fps",
        menu_label: "2 fps (500ms)",
    },
    RefreshPreset {
        interval: Duration::from_secs(1),
        label: "1 fps",
        menu_label: "1 fps (1s)",
    },
    RefreshPreset {
        interval: Duration::from_millis(2500),
        label: "2.5s",
        menu_label: "Every 2.5s",
    },
    RefreshPreset {
        interval: Duration::from_secs(5),
        label: "5s",
        menu_label: "Every 5s",
    },
];
pub const DEFAULT_REFRESH_INDEX: usize = 3; // 10 fps (100 ms)

pub const MIN_SCALE: f32 = 1.0;
pub const MAX_SCALE: f32 = 10.0;
pub const SCALE_STEP: f32 = 0.5;
pub const DEFAULT_SCALE: f32 = 3.0;

pub const MIN_OPACITY: f32 = 0.15;
pub const MAX_OPACITY: f32 = 1.0;
pub const OPACITY_STEP: f32 = 0.1;
pub const OPACITY_PRESETS: &[u32] = &[100, 85, 75, 60, 50, 30, 15];

/// Command-line options controlling startup persistence behavior.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Parser)]
#[command(name = "screenmonitor", version, about)]
pub struct CliOptions {
    /// Do not load or save setting changes for this session
    #[arg(long)]
    pub no_save: bool,

    /// Delete saved settings and launch with defaults
    #[arg(long)]
    pub reset: bool,

    /// Allow ScreenMonitor to appear in its own screen captures (testing/diagnostics)
    #[arg(long, hide = true)]
    pub allow_capture: bool,
}

impl CliOptions {
    pub fn command_with_config_help() -> clap::Command {
        let config_path = AppConfig::config_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<unavailable>".to_string());
        Self::command().after_help(format!("Config file:\n  {config_path}"))
    }

    pub fn parse_with_config_help() -> Self {
        let matches = Self::command_with_config_help().get_matches();
        Self::from_arg_matches(&matches).unwrap_or_else(|e| e.exit())
    }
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
    pub lock_aspect_ratio: bool,
    pub opacity: f32,
    pub window_pos: Option<[f32; 2]>,
    pub window_size: Option<[f32; 2]>,
    pub crop: Option<CropRect>,
    pub wayland_restore_token: Option<String>,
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
            lock_aspect_ratio: false,
            opacity: MAX_OPACITY,
            window_pos: None,
            window_size: None,
            crop: None,
            wayland_restore_token: None,
        }
    }
}

impl AppConfig {
    pub fn refresh_preset(&self) -> RefreshPreset {
        let idx = self
            .refresh_index
            .min(REFRESH_PRESETS.len().saturating_sub(1));
        REFRESH_PRESETS[idx]
    }

    pub fn refresh_interval(&self) -> Duration {
        self.refresh_preset().interval
    }

    pub fn sanitized(mut self) -> Self {
        if !self.scale.is_finite() {
            self.scale = DEFAULT_SCALE;
        }
        self.scale = self.scale.clamp(MIN_SCALE, MAX_SCALE);

        if self.refresh_index >= REFRESH_PRESETS.len() {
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

        if let Some([x, y]) = self.window_pos
            && (!x.is_finite() || !y.is_finite())
        {
            self.window_pos = None;
        }
        if let Some([w, h]) = self.window_size
            && (!w.is_finite() || !h.is_finite() || w < 120.0 || h < 80.0)
        {
            self.window_size = None;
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
            // Best-effort cleanup; ignore NotFound and permission/IO errors.
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_presets_cover_fps_and_seconds() {
        assert_eq!(REFRESH_PRESETS[0].label, "60 fps");
        assert_eq!(REFRESH_PRESETS[0].interval, Duration::from_micros(16_667));
        assert_eq!(REFRESH_PRESETS[1].label, "30 fps");
        assert_eq!(REFRESH_PRESETS[1].interval, Duration::from_micros(33_333));
        assert_eq!(REFRESH_PRESETS[DEFAULT_REFRESH_INDEX].label, "10 fps");
        assert_eq!(REFRESH_PRESETS[6].label, "1 fps");
        assert_eq!(REFRESH_PRESETS[7].label, "2.5s");
        assert_eq!(REFRESH_PRESETS[8].label, "5s");
        for pair in REFRESH_PRESETS.windows(2) {
            assert!(pair[0].interval < pair[1].interval);
        }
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
            lock_aspect_ratio: true,
            opacity: 0.75,
            window_pos: Some([120.0, 80.0]),
            window_size: Some([640.0, 384.0]),
            crop: Some(CropRect {
                min_x: 0.1,
                min_y: 0.2,
                max_x: 0.8,
                max_y: 0.9,
            }),
            wayland_restore_token: Some("tok-123".to_string()),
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
        assert!(!decoded.lock_aspect_ratio);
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
        assert_eq!(
            CliOptions::try_parse_from(["screenmonitor"]).expect("default args"),
            CliOptions::default()
        );
        assert_eq!(
            CliOptions::try_parse_from(["screenmonitor", "--no-save", "--reset"])
                .expect("valid flags"),
            CliOptions {
                no_save: true,
                reset: true,
                allow_capture: false,
            }
        );
        assert_eq!(
            CliOptions::try_parse_from(["screenmonitor", "--allow-capture"])
                .expect("allow-capture flag"),
            CliOptions {
                no_save: false,
                reset: false,
                allow_capture: true,
            }
        );

        let help_err = CliOptions::try_parse_from(["screenmonitor", "--help"])
            .expect_err("help should exit via DisplayHelp");
        assert_eq!(help_err.kind(), clap::error::ErrorKind::DisplayHelp);

        let version_err = CliOptions::try_parse_from(["screenmonitor", "--version"])
            .expect_err("version should exit via DisplayVersion");
        assert_eq!(version_err.kind(), clap::error::ErrorKind::DisplayVersion);

        let unknown_err = CliOptions::try_parse_from(["screenmonitor", "--unknown-flag"])
            .expect_err("unknown flag should fail");
        assert_eq!(unknown_err.kind(), clap::error::ErrorKind::UnknownArgument);

        let rendered_help = CliOptions::command_with_config_help()
            .render_help()
            .to_string();
        assert!(rendered_help.contains("Config file:"));
    }
}
