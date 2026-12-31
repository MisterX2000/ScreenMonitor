# ScreenMonitor

A lightweight, cross-platform screen monitor and Picture-in-Picture preview utility written in pure Rust (`winit` + `softbuffer` + `fontdue`, with native event-driven OS capture).

## Features

- **Minimal UI**: Live aspect-preserved display preview with a slim clickable bottom status bar (click picker chips for upward-anchored popup menus, 1-click toggle chips, right-click anywhere for the full context menu) and a clickable version link to GitHub Releases.
- **Automatic Light/Dark mode**: Follows the native OS theme automatically on Windows, macOS, and Linux.
- **Borderless PiP mode**: Press `B` to toggle frameless mode — drag anywhere to move, drag edges/corners to resize, hover near the bottom for a quick status pill. Preserves the current window size across toggles, and `Size` updates dynamically as you resize.
- **Optional aspect ratio lock**: Disabled by default; press `A` (or click `Aspect` / toggle in the context menu) to snap the window to exact zero-border screen proportions after resizing.
- **Region cropping**: `Shift+Drag` (or press `C`) to zoom into any region of a display with hardware/capture-side cropping where supported; `Esc` or double-click to reset.
- **Opacity & click-through**: Adjust true window transparency (`,` / `.` or `[` / `]`, 15%–100%) and toggle mouse pass-through (`X`). Re-focus the window via `Alt+Tab` / `Cmd+Tab` / Taskbar / Dock to automatically exit click-through mode.
- **Self-capture exclusion**: Enabled by default on Windows (`WDA_EXCLUDEFROMCAPTURE`) and macOS (`SCContentFilter` excluding own window) so previews never recurse into themselves.
- **Smart power saving & crisp scaling**: Event-driven native capture backends (DXGI Desktop Duplication → WGC → GDI on Windows; `ScreenCaptureKit` on macOS; X11 `MIT-SHM`/`XDamage` and Wayland `ashpd`/`PipeWire` on Linux), live display rotation handling, `Space` pause/resume, `ControlFlow::Wait` when idle, recycled frame buffers, 2×2 box downscaling for sharper small text, and transient rasterize-and-drop glyph caching.
- **Persistent settings**: Remembers selected monitor, scale, refresh rate, TopMost, borderless mode, opacity, window position/size, and crop region across restarts (stored as TOML in your OS config directory). Click-through is never persisted so the app always launches interactive.

## Hotkeys

| Key | Action |
| --- | --- |
| `→` / `←` | Next / previous screen |
| `1`–`9` | Jump directly to screen 1–9 |
| `↑` / `PageUp` | Faster refresh rate (increase FPS) |
| `↓` / `PageDown` | Slower refresh rate (decrease FPS) |
| `+` / `=` | Larger window (including Numpad `+`) |
| `-` | Smaller window (including Numpad `-`) |
| `0` | Reset window size to default (33%) |
| `Space` | Pause / resume preview |
| `T` | Toggle TopMost |
| `B` | Toggle borderless PiP mode |
| `A` | Toggle aspect ratio lock |
| `X` | Toggle click-through (re-focus window to exit) |
| `,` / `.` or `[` / `]` | Decrease / increase window opacity |
| `C` | Toggle crop selection mode |
| `R` | Refresh monitor list |
| `Cmd/Ctrl+Shift+R` | Reset settings to defaults |
| `Esc` | Close menu/help overlay, cancel crop mode, or reset crop |
| `H` / `?` | Toggle shortcut help overlay |

## Mouse Controls

| Action | Effect |
| --- | --- |
| Scroll wheel | Larger / smaller window |
| `Shift+Drag` | Select region crop |
| Double-click preview | Reset crop to full screen |
| Right-click (preview or status bar) | Open full context menu |
| Click status bar picker chips | Open upward popup menu (`Screen`, `Size`, `Rate`, `Opacity`) |
| Click status bar toggle chips | 1-click toggle for `TopMost`, `Aspect`, `Cropped`, `Paused`, `?` |
| Drag window (PiP mode) | Move frameless window; drag edges/corners to resize |

## Configuration & CLI Options

Settings are persisted as TOML (`config.toml`):
- **macOS**: `~/Library/Application Support/com.ScreenMonitor.ScreenMonitor/config.toml`
- **Linux**: `~/.config/screenmonitor/config.toml`
- **Windows**: `%APPDATA%\ScreenMonitor\ScreenMonitor\config\config.toml`

You can disable saving or reset settings from the right-click context menu (**Save Settings** / **Reset Settings**), with `Cmd/Ctrl+Shift+R`, or via CLI flags:

```bash
screenmonitor --no-save   # Do not load or save changes for this session
screenmonitor --reset     # Delete saved settings and start with defaults
screenmonitor --help      # Print usage and config file location
```

## Build & Run

Requires Rust 1.95 or newer.

```bash
cargo run --release
```

### Platform Notes

- **macOS**: Grant Screen Recording permission on first run under *System Settings → Privacy & Security → Screen & System Audio Recording*, then relaunch the app.
- **Linux**: Install development packages before building (Ubuntu/Debian example):
  ```bash
  sudo apt-get install libpipewire-0.3-dev libxcb1-dev libx11-dev libxkbcommon-dev \
    libwayland-dev libclang-dev pkg-config
  ```
- **Windows**: Builds directly with MSVC; `assets/icon.ico` is embedded automatically.

## Development

Common tasks are wrapped in [`justfile`](justfile) (via [`just`](https://github.com/casey/just)):

```bash
just check     # Format check, Clippy (-D warnings), and tests
just fix       # Auto-fix Clippy lints and format code
just dev       # Run in debug mode (forwards CLI args)
just prod      # Run in release mode (forwards CLI args)
just audit     # Run cargo-audit (optional)
```

Without `just`, run the built-in checks directly:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Packaging

Bundles are configured via [`cargo-packager`](https://docs.crabnebula.dev/packager/) under `[package.metadata.packager]` in `Cargo.toml`:

```bash
cargo install cargo-packager --locked
# macOS (.dmg with .app bundle)
just package-dmg      # or: cargo packager --release --formats dmg
# Linux (.AppImage)
just package-appimage # or: cargo packager --release --formats appimage
```

On Windows, the standalone portable binary is produced directly at `target/release/screenmonitor.exe` (with `assets/icon.ico` embedded).

## Releasing

Changes are tracked in [CHANGELOG.md](CHANGELOG.md) using the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format. Pushing a `v*` tag triggers [`.github/workflows/release.yml`](.github/workflows/release.yml) to build and publish macOS `.dmg`, Linux `.AppImage` + raw binary, and Windows `.exe` release assets with notes extracted from `CHANGELOG.md`.

With [`cargo-release`](https://github.com/crate-ci/cargo-release) (configured in `release.toml`):

```bash
cargo install cargo-release
just bump patch                 # or minor / major
# or: cargo release patch --execute
```
