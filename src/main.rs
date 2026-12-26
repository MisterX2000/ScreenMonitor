#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod capture;
mod config;
mod crop;

use eframe::egui;

use crate::app::ScreenMonitorApp;
use crate::config::{parse_cli_args, AppConfig};

const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn print_help() {
    let config_path = AppConfig::config_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<unavailable>".to_string());
    println!(
        "ScreenMonitor {}\n\
         \n\
         Usage: screenmonitor [OPTIONS]\n\
         \n\
         Options:\n\
           --no-save    Do not load or save setting changes for this session\n\
           --reset      Delete saved settings and launch with defaults\n\
           -h, --help   Print this help message and exit\n\
         \n\
         Config file:\n\
           {}",
        env!("CARGO_PKG_VERSION"),
        config_path
    );
}

fn main() -> eframe::Result<()> {
    let cli = parse_cli_args(std::env::args().skip(1));
    if cli.show_help {
        print_help();
        return Ok(());
    }

    let config = if cli.no_save {
        if cli.reset {
            AppConfig::delete_file();
        }
        AppConfig::default()
    } else {
        AppConfig::load_with_options(cli)
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("ScreenMonitor")
        .with_decorations(!config.borderless)
        .with_min_inner_size([160.0, 100.0])
        .with_inner_size(config.window_size.unwrap_or([640.0, 384.0]));

    // On macOS, `with_transparent(true)` clears the native title bar background and border.
    // We keep an opaque native window and apply opacity via `NSWindow::setAlphaValue` instead.
    #[cfg(not(target_os = "macos"))]
    {
        viewport = viewport.with_transparent(true);
    }

    if let Some(pos) = config.window_pos {
        viewport = viewport.with_position(pos);
    }

    if config.top_most {
        viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnTop);
    }

    if let Ok(icon) = eframe::icon_data::from_png_bytes(ICON_PNG) {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let session_no_save = cli.no_save;
    eframe::run_native(
        "ScreenMonitor",
        options,
        Box::new(move |cc| Ok(Box::new(ScreenMonitorApp::new(cc, config, session_no_save)))),
    )
}
