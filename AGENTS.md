# AGENTS.md

## Project Overview

ScreenMonitor is a lightweight, cross-platform screen monitor and Picture-in-Picture preview utility written in pure Rust (`egui`/`eframe` + `wgpu` + `xcap`). It runs as a single native binary on Windows, macOS, and Linux with persistent TOML configuration and a background capture thread.

## Technology Stack

- **Language & Toolchain**: Rust (Edition 2024, MSRV 1.95, `Cargo.lock` committed)
- **GUI & Capture**: `eframe` / `egui` (`wgpu`), `xcap`
- **Core Crates**: `clap`, `serde`, `toml`, `directories`, `xxhash-rust`, `parking_lot`
- **Platform Crates**: `eframe` (`x11`/`wayland`) on Linux; `raw-window-handle` + `objc2-app-kit` on macOS; `winresource` build-dependency on Windows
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

- `src/main.rs` — CLI bootstrap, embedded PNG icon, and `eframe` native window setup.
- `src/app.rs` — `ScreenMonitorApp` state, `eframe::App::logic()` / `ui()` loop, typed keyboard shortcuts (`ShortcutAction`), debounced config saving, and aspect-ratio snapping.
- `src/capture.rs` — Background `CaptureWorker` thread (`xcap`), `Condvar` pause/resume when minimized, XXH3 unchanged-frame deduplication, RGBA-to-`ColorImage` conversion, and lock-free capture FPS atomics.
- `src/ui.rs` — Preview rendering, GPU texture reuse, clickable status bar / PiP hover pill, context menu, help overlay, toasts, and Light/Dark `ThemePalette`.
- `src/config.rs` — `AppConfig`, `CliOptions` (`clap`), `RefreshPreset`, and OS-native TOML persistence (`directories`).
- `src/crop.rs` — Normalized `CropRect` math and UV projection.
- `src/platform.rs` — Isolated OS-specific helpers: borderless resize hit-testing and macOS `unsafe` `NSWindow::setAlphaValue` opacity via `objc2-app-kit`.
- `build.rs` — Windows `winresource` `.ico` embedding.

## Skills

Follow the cross-project workflow skills (installed globally):

- `conventional-commits` — mandatory for all commit messages (`<type>[scope]: <description>`)
- `changelog-release` — Keep a Changelog v1.1.0 (`## [Unreleased]`), `cargo-release` via `release.toml`, and post-commit release reminders

## Guardrails & Non-Negotiables

- **Mandatory pre-commit check**: Always run `just check` and resolve all errors and warnings before committing.
- **Isolate `unsafe` and OS-specific code**: Keep `unsafe` strictly inside `src/platform.rs` with explicit `// SAFETY:` comments, and gate OS-only imports/symbols with `#[cfg(target_os = "...")]` so Linux, macOS, and Windows Clippy (`-D warnings`) builds stay clean.
- **Keep `Cargo.lock` committed**: Never untrack `Cargo.lock` for this application binary.
- **Keep `CHANGELOG.md` current**: Record user-facing changes under `## [Unreleased]`, and preserve the `<!-- next-header -->` and `<!-- next-url -->` markers used by `cargo-release`.
- **Never persist click-through mode**: Always launch interactive so the user cannot be locked out of the window.
- **Keep this file short**: Aim to keep `AGENTS.md` concise; link out to `docs/architecture/*.md` if a subsystem grows large.
