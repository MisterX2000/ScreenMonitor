# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

<!-- next-header -->

## [Unreleased]

## [2.0.0-rc.1] - 2026-12-26

### Added
- Native cross-platform Rust rewrite using `egui`/`eframe` (`wgpu`) and `xcap` for Windows, macOS, and Linux.
- Automatic system Light/Dark mode support across Windows, macOS, and Linux.
- Borderless Picture-in-Picture mode (`B`) with drag-to-move, edge/corner resize, and hover status pill.
- GPU UV region cropping (`C` or `Shift+Drag`) with double-click / `Esc` reset.
- Window opacity control (`[` / `]`, 15%–100%) using native `NSWindow::setAlphaValue` on macOS so the standard macOS title bar and border remain intact.
- Click-through mode (`X`) that automatically disables when the window is re-focused via `Alt+Tab` / `Cmd+Tab` / Taskbar / Dock.
- Smart power saving: background capture thread with `Condvar` pausing when minimized and strided frame hashing to skip unchanged GPU uploads.
- Persistent TOML settings with `Save Settings` toggle, `Reset Settings` (`Cmd/Ctrl+Shift+R`), and `--no-save` / `--reset` / `--help` CLI flags.
- Interactive clickable bottom status bar, scroll-wheel scaling, right-click context menu, fading toasts, and `H` / `?` shortcut overlay.
- Clickable version indicator in the status bar linking to GitHub Releases.
- Cross-platform GitHub Actions CI and tag-triggered release workflow (`cargo-packager` for macOS `.dmg` and Linux `.AppImage`, plus raw Linux binary and portable Windows `.exe`).

### Changed
- Replaced the legacy .NET Framework WinForms app with a single native Rust binary.
- Fixed swapped `Left`/`Right` monitor-cycling documentation to match actual key behavior.

### Removed
- Removed legacy C# WinForms project and Azure Pipelines configuration.

<!-- next-url -->
[Unreleased]: https://github.com/MisterX2000/ScreenMonitor/compare/v2.0.0-rc.1...HEAD
[2.0.0-rc.1]: https://github.com/MisterX2000/ScreenMonitor/compare/v0.4...v2.0.0-rc.1
