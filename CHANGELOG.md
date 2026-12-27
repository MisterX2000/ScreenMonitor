# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

<!-- next-header -->

## [Unreleased]

## [2.0.0-rc.8] - 2026-12-27

### Security
- Upgraded `ashpd` to `0.14` (`zbus 6.9.0`), fixing `RUSTSEC-2026-0724` and eliminating the unmaintained `zbus_names`, `zvariant`, and `zvariant_derive` transitive warnings.

### Changed
- Upgraded `pipewire` (`0.9` → `0.10`), `parking_lot` (`0.12` → `0.13`), and `windows` (`0.61` → `0.101`).

## [2.0.0-rc.7] - 2026-12-27

### Added
- Native self-capture exclusion enabled by default (`WDA_EXCLUDEFROMCAPTURE` on Windows and `SCContentFilter` window exclusion on macOS), with a hidden `--allow-capture` CLI flag for testing/screenshots.
- Persistent Wayland ScreenCast `restore_token` (`wayland_restore_token` in `config.toml`) to avoid repeated portal prompts across restarts.
- Windows ARM64 (`windows-11-arm`) release binary in GitHub Actions release workflow.

### Changed
- Replaced `eframe`/`egui`/`wgpu`/`xcap` with a single lightweight pure-Rust UI built on `winit` + `softbuffer` + `fontdue` (transient rasterize-and-drop glyph caching) and event-driven OS capture backends:
  - **Windows**: DXGI Desktop Duplication (non-blocking `AcquireNextFrame(0)` with kernel `Condvar` idle sleep and cursor/no-op frame skipping) → Windows Graphics Capture (`IsBorderRequired = false`) → persistent GDI `DIBSection` fallback with XXH3 deduplication.
  - **macOS**: `ScreenCaptureKit` (`SCStream`) with hardware `sourceRect` crop, downscaling, cursor capture, and `SCFrameStatus::Complete` filtering.
  - **Linux**: X11 (`RandR` + `MIT-SHM` + `XDamage`) and Wayland (`ashpd` ScreenCast + `PipeWire`).
- Dramatically reduced binary size, startup latency, CPU usage, and memory footprint across platforms (Windows ARM64: ~1.47 MB binary, ~52 ms warm startup, ~29.5 MB WS / ~26.5 MB Private, 1.5%–5.5% 1-core CPU; macOS ARM64: ~1.54 MB binary, ~159 ms warm startup, 46 MB Physical Footprint, 0.19% 1-core idle CPU).
- Updated Linux CI and release build dependencies to remove GTK4 (`libpipewire-0.3-dev`, `libxcb1-dev`, `libx11-dev`, `libxkbcommon-dev`, `libwayland-dev`, `libclang-dev`, `pkg-config`).

### Fixed
- Centered the Help overlay (`H` / `?`) within the preview region so it never overlaps the bottom status bar at `Scale 3.0`.
- Eliminated per-tick `Vec<MonitorInfo>` allocations inside the Windows capture loop.

### Removed
- Removed `eframe`, `egui`, `wgpu`, and `xcap` dependencies and their GPU shader/runtime overhead.

## [2.0.0-rc.6] - 2026-12-26

### Changed
- Optimized Windows screen capture with a persistent reusable GDI `DIBSection` and preview-sized crop/downscale before hashing and GPU texture upload, eliminating per-frame full-resolution allocations.
- Eliminated `egui`'s double-repaint on newly captured frames by using a single immediate repaint trigger, halving GPU rendering overhead across all platforms.
- Preferred `DX12` / `Vulkan` `wgpu` backends on Windows (with `LowPower` adapter preference) and switched Windows to an opaque viewport with native Win32 `SetLayeredWindowAttributes` window opacity.

### Fixed
- Fixed Windows borderless PiP (`B`) rendering invisible (drop shadow only) when `wgpu` fell back to OpenGL on VMware SVGA3D.
- Fixed HiDPI window sizing on Windows so `Scale` uses logical display dimensions matching macOS instead of physical pixels.

## [2.0.0-rc.5] - 2026-12-26

### Changed
- Accelerated opaque RGBA-to-`egui::ColorImage` conversion in the capture worker using `as_chunks::<4>()` bulk copy while preserving XXH3 unchanged-frame deduplication.
- Reused the existing GPU preview texture via `TextureHandle::set_partial` when frame dimensions are unchanged instead of reallocating the texture every frame.

### Fixed
- Measured `Actual: X.X fps` from capture-loop cadence via lock-free atomics so the Rate tooltip stays accurate on static screens without waking the UI thread.

## [2.0.0-rc.4] - 2026-12-26

### Added
- Optional aspect ratio lock (`A`, right-click menu, clickable `Aspect` status bar badge when active, disabled by default) that snaps the window to exact zero-border proportions after resizing.

### Fixed
- Dynamically sync `scale` from manual window resizing and preserve the current preview size when toggling Borderless PiP (`B`).

## [2.0.0-rc.3] - 2026-12-26

### Fixed
- Scoped `egui::Color32` to the macOS `clear_color` branch so Linux and Windows Clippy (`-D warnings`) builds pass cleanly.

## [2.0.0-rc.2] - 2026-12-26

### Added
- Declarative CLI argument parsing via `clap` with `--version` / `-V`, unknown-flag errors, and config path in `--help`.
- Full-frame SIMD XXH3 frame hashing (`xxhash-rust`) to reliably detect even single-pixel changes without skipping bytes.

### Changed
- Switched refresh rate display to a hybrid FPS / seconds format (`60 fps`–`1 fps`, `2.5s`, `5s`) with microsecond pacing for accurate 60/30 fps.
- Upgraded crate to Rust Edition 2024 (`rust-version = "1.95"`) and scoped `eframe` `x11`/`wayland` features to Linux targets.
- Optimized capture pipeline: worker-side `egui::ColorImage` conversion, dirty-tracked updates to eliminate per-frame metadata cloning, and `parking_lot` synchronization.
- Modularized `app.rs` by extracting `platform.rs` (isolated macOS `unsafe` opacity & borderless resize) and `ui.rs`, using typed keyboard actions and clean `eframe 0.38` `App::logic()` / `App::ui()` separation.

### Removed
- Removed redundant direct `image` dependency from `Cargo.toml`.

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
[Unreleased]: https://github.com/MisterX2000/ScreenMonitor/compare/v2.0.0-rc.8...HEAD
[2.0.0-rc.8]: https://github.com/MisterX2000/ScreenMonitor/compare/v2.0.0-rc.7...v2.0.0-rc.8
[2.0.0-rc.7]: https://github.com/MisterX2000/ScreenMonitor/compare/v2.0.0-rc.6...v2.0.0-rc.7
[2.0.0-rc.6]: https://github.com/MisterX2000/ScreenMonitor/compare/v2.0.0-rc.5...v2.0.0-rc.6
[2.0.0-rc.5]: https://github.com/MisterX2000/ScreenMonitor/compare/v2.0.0-rc.4...v2.0.0-rc.5
[2.0.0-rc.4]: https://github.com/MisterX2000/ScreenMonitor/compare/v2.0.0-rc.3...v2.0.0-rc.4
[2.0.0-rc.3]: https://github.com/MisterX2000/ScreenMonitor/compare/v2.0.0-rc.2...v2.0.0-rc.3
[2.0.0-rc.2]: https://github.com/MisterX2000/ScreenMonitor/compare/v2.0.0-rc.1...v2.0.0-rc.2
[2.0.0-rc.1]: https://github.com/MisterX2000/ScreenMonitor/compare/v0.4...v2.0.0-rc.1
