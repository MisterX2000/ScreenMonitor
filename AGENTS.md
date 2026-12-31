# AGENTS.md

## Project Overview

ScreenMonitor is a lightweight, cross-platform screen monitor and Picture-in-Picture preview utility written in pure Rust (`winit` + `softbuffer` + `fontdue` + native OS capture). It runs as a single native binary on Windows, macOS, and Linux with persistent TOML configuration and event-driven capture threads.

## Technology Stack

- **Language & Toolchain**: Rust (Edition 2024, MSRV 1.95, `Cargo.lock` committed)
- **Windowing, 2D UI & Assets**: `winit`, `softbuffer`, `fontdue`, `png`
- **Core Crates**: `clap`, `serde`, `toml`, `directories`, `parking_lot`
- **Platform Capture Crates**:
  - **Windows**: `windows` (DXGI Desktop Duplication, WGC, GDI), `xxhash-rust`, `winresource` (build-dep)
  - **macOS**: `objc2`, `objc2-app-kit`, `objc2-core-media`, `objc2-core-video`, `objc2-foundation`, `objc2-screen-capture-kit`, `raw-window-handle`
  - **Linux**: `x11rb` (RandR + MIT-SHM + XDamage), `ashpd`, `futures-executor`, `pipewire`, `libc`, `xxhash-rust`
- **Task Runner & Release**: `just` (`justfile`), `cargo-release` (`release.toml`, `publish = false`), `cargo-packager` (`.dmg` / `.AppImage`)

## Commands & Routines

```bash
just dev [args]         # Run locally in debug mode (forwards CLI args)
just prod [args]        # Run locally in release mode (forwards CLI args)
just build              # Build optimized release binary
just check              # Mandatory gate: cargo fmt --all -- --check, clippy -D warnings, test
just fix                # Auto-fix Clippy lints and format code
just test               # Run cargo test
just audit              # Security audit (requires `cargo-audit`)
just outdated           # Check outdated direct deps (requires `cargo-outdated`)
just bump patch         # Bump version, update CHANGELOG.md & Cargo.lock, tag (requires `cargo-release`)
just package-dmg        # Build macOS .dmg bundle (requires `cargo-packager`)
just package-appimage   # Build Linux .AppImage bundle (requires `cargo-packager`)
```

Without `just`, run the built-in quality gate directly:

```bash
cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test
```

## Architecture Map

- `src/main.rs` — CLI bootstrap and `winit` event-loop launch.
- `src/app.rs` — `winit::ApplicationHandler<AppEvent>` integrating `CoreState`, `softbuffer` presentation, `ControlFlow::Wait` idle sleeping, input routing, and platform window hooks.
- `src/state.rs` — Pure-Rust `CoreState`, `HostCommand`, `MonitorInfo`, `ThemePalette`, unified `AppAction` (shared by keyboard shortcuts, menus, and status-bar chips), geometry/hit-testing helpers, debounced config saving, and aspect-ratio snapping.
- `src/ui/` — Shared 2D pixel renderer for `softbuffer`:
  - `src/ui/mod.rs` — `UiRenderer` orchestration, pills, and clipped text rendering.
  - `src/ui/font.rs` — Transient rasterize-and-drop `FontCache` (`fontdue`) backed by embedded `assets/fonts/Inter-Regular.ttf` (SIL OFL 1.1).
  - `src/ui/draw.rs` — Low-level pixel primitives, vector checkmarks/submenu arrows, and cropped frame blit.
  - `src/ui/menu.rs` — In-window context menu, upward-anchored popups, submenu hit-testing, and compaction.
  - `src/ui/status_bar.rs` — Clickable 24 px status bar chips and narrow-window auto-hiding.
  - `src/ui/help.rs` — Centered keyboard shortcut Help overlay.
- `src/capture/mod.rs` — Shared `CaptureWorker`, `WorkerControl`, `FpsTracker`, `FramePool`, `frame_hash()`, `box_sample_pair()`, `pack_bgra_region()`, and display rotation mapping.
- `src/capture/windows/` — Split 3-tier Windows capture backend: `mod.rs` (worker loop, monitor enumeration, `StagingReadback`), `dxgi.rs` (DXGI Desktop Duplication), `wgc.rs` (Windows Graphics Capture), and `gdi.rs` (persistent GDI `DIBSection` fallback).
- `src/capture/macos.rs` — `ScreenCaptureKit` (`SCStream`) with hardware crop/downscale and own-window exclusion.
- `src/capture/linux_x11.rs` — X11 `RandR` + `MIT-SHM` + `XDamage` capture.
- `src/capture/linux_wayland.rs` — Wayland `ashpd` ScreenCast + `PipeWire` capture with `wayland_restore_token`.
- `src/config.rs` — `AppConfig`, `CliOptions` (`clap`, including hidden `--allow-capture`), `RefreshPreset`, `OPACITY_PRESETS`, and OS-native TOML persistence (`directories`).
- `src/crop.rs` — Normalized `CropRect` math and UV projection.
- `src/platform.rs` — Isolated OS-specific window hooks: macOS `NSWindow::setAlphaValue` / window number, Windows layered opacity / `WDA_EXCLUDEFROMCAPTURE` / dark titlebar, and URL opening.
- `build.rs` — Windows `winresource` `.ico` embedding.

## Skills

Follow the cross-project workflow skills (installed globally):

- `conventional-commits` — mandatory for all commit messages (`<type>[scope]: <description>`)
- `changelog-release` — Keep a Changelog v1.1.0 (`## [Unreleased]`), `cargo-release` via `release.toml`, and post-commit release reminders

## Guardrails & Non-Negotiables

- **Mandatory pre-commit check**: Always run `just check` and resolve all errors and warnings before committing.
- **Isolate `unsafe` and OS-specific code**: Keep `unsafe` strictly inside `src/platform.rs` and `src/capture/*.rs` with explicit `// SAFETY:` comments, and gate OS-only imports/symbols with `#[cfg(target_os = "...")]` so Linux, macOS, and Windows Clippy (`-D warnings`) builds stay clean.
- **Keep `Cargo.lock` committed**: Never untrack `Cargo.lock` for this application binary.
- **Keep `CHANGELOG.md` current**: Record user-facing changes under `## [Unreleased]`, and preserve the `<!-- next-header -->` and `<!-- next-url -->` markers used by `cargo-release`.
- **Never persist click-through mode**: Always launch interactive so the user cannot be locked out of the window.
- **Keep this file short**: Aim to keep `AGENTS.md` concise; link out to `docs/architecture/*.md` if a subsystem grows large.
