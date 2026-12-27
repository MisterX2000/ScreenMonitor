#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod capture;
mod config;
mod crop;
mod platform;
mod renderer;
mod state;

use crate::config::{AppConfig, CliOptions};

fn main() {
    let cli = CliOptions::parse_with_config_help();

    let config = if cli.no_save {
        if cli.reset {
            AppConfig::delete_file();
        }
        AppConfig::default()
    } else {
        AppConfig::load_with_options(cli)
    };

    if let Err(err) = app::run(config, cli.no_save, cli.allow_capture) {
        eprintln!("ScreenMonitor error: {err}");
        std::process::exit(1);
    }
}
