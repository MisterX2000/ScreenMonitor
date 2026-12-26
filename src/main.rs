#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod capture;
mod config;
mod crop;
mod platform;
mod ui;

use eframe::egui;

use crate::app::ScreenMonitorApp;
use crate::config::{AppConfig, CliOptions};

const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn main() -> eframe::Result {
    let cli = CliOptions::parse_with_config_help();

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

    // On macOS and Windows, `with_transparent(true)` either clears native title bar chrome or
    // enables `DwmEnableBlurBehindWindow`, which can leave the window invisible if the GL backend
    // stalls in borderless mode. Keep an opaque native window and apply opacity via native OS APIs.
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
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

    let mut wgpu_options = eframe::WgpuConfiguration::default()
        .with_surface_config(eframe::SurfaceConfig::LOW_LATENCY);
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(ref mut create_new) = wgpu_options.wgpu_setup {
        create_new.power_preference = eframe::wgpu::PowerPreference::from_env()
            .unwrap_or(eframe::wgpu::PowerPreference::LowPower);
        #[cfg(target_os = "windows")]
        {
            // Prefer native DX12 / Vulkan on Windows so wgpu does not fall back to Mesa SVGA3D
            // OpenGL, which can stall frame presentation in borderless PiP mode.
            create_new.instance_descriptor.backends = eframe::wgpu::Backends::from_env()
                .unwrap_or(eframe::wgpu::Backends::DX12 | eframe::wgpu::Backends::VULKAN);
        }
    }

    let options = eframe::NativeOptions {
        viewport,
        wgpu_options,
        ..Default::default()
    };

    let session_no_save = cli.no_save;
    eframe::run_native(
        "ScreenMonitor",
        options,
        Box::new(move |cc| Ok(Box::new(ScreenMonitorApp::new(cc, config, session_no_save)))),
    )
}
