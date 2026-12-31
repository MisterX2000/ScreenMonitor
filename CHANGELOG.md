# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

<!-- next-header -->

## [Unreleased]

## [2.0.0] - 2026-12-31

### Added
- Cross-platform pure-Rust rewrite for Windows (x64 & ARM64), macOS (Apple Silicon), and Linux (X11 & Wayland) as a lightweight single binary (~2 MB on Windows/macOS).
- Event-driven native capture backends: DXGI Desktop Duplication → WGC → GDI fallback (Windows), `ScreenCaptureKit` (`SCStream`) with hardware crop/downscaling (macOS), X11 `RandR` + `MIT-SHM` + `XDamage` and Wayland `ashpd` ScreenCast + `PipeWire` with persistent `restore_token` (Linux).
- Live display rotation and resolution-change handling across all platforms.
- Borderless Picture-in-Picture mode (`B`) with drag-to-move, edge/corner resize, hover status pill, and optional aspect-ratio lock (`A`).
- Region cropping (`C` or `Shift+Drag`, `Esc` / double-click to reset) and `Space` pause/resume.
- True window opacity (`,` / `.` or `[` / `]`, 15%–100%), click-through mode (`X`, auto-exits on re-focus), and native self-capture exclusion (`WDA_EXCLUDEFROMCAPTURE` / `SCContentFilter`, overridable via `--allow-capture`).
- Automatic OS Light/Dark mode, clickable bottom status bar with upward popup pickers (`Screen`, `Size`, `Rate`, `Opacity`), right-click context menu, `H` / `?` shortcut overlay, fading toasts, and embedded `Inter` UI font (SIL OFL 1.1).
- Direct monitor switching (`1`–`9`, `→`/`←`), hybrid FPS/seconds refresh rate (`↑`/`↓`, `PgUp`/`PgDn`, 60 fps to 5s), percentage-based window sizing (`+`/`-`/`0`/scroll wheel), TOML config persistence (`Save Settings` / `Cmd/Ctrl+Shift+R`), and `clap` CLI (`--no-save`, `--reset`, `--help`, `--version`).
- Automated GitHub Actions CI, security audit, and release packaging (`.dmg`, `.AppImage`, Linux binary, Windows x64 & ARM64 `.exe`).

### Changed
- Replaced the legacy .NET Framework WinForms app with a lightweight pure-Rust `winit` + `softbuffer` + `fontdue` binary featuring recycled frame buffers, 2×2 box downscaling, and idle `ControlFlow::Wait`.

### Removed
- Removed the legacy C# WinForms project and Azure Pipelines configuration.

<!-- next-url -->
[Unreleased]: https://github.com/MisterX2000/ScreenMonitor/compare/v2.0.0...HEAD
[2.0.0]: https://github.com/MisterX2000/ScreenMonitor/compare/v0.4...v2.0.0
