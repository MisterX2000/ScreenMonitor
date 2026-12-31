# ScreenMonitor

A lightweight, cross-platform screen monitor and Picture-in-Picture preview utility written in pure Rust (`winit` + `softbuffer` + `fontdue`, with native event-driven OS capture).

## Download

<a href="https://apps.microsoft.com/detail/9P18RMBMX3FC">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://get.microsoft.com/images/en-us%20light.svg" />
    <source media="(prefers-color-scheme: light)" srcset="https://get.microsoft.com/images/en-us%20dark.svg" />
    <img src="https://get.microsoft.com/images/en-us%20dark.svg" alt="Download from Microsoft Store" width="180" />
  </picture>
</a>

Grab the latest build from [GitHub Releases](https://github.com/MisterX2000/ScreenMonitor/releases/latest):

- **macOS (Apple Silicon)**: `.dmg`
- **Windows (x64 & ARM64)**: portable `.exe`
- **Linux (x64)**: `.AppImage` or standalone binary

## Features

- **Minimal UI**: Live aspect-preserved preview with a clickable bottom status bar (upward popup menus for pickers, 1-click toggles), right-click context menu, automatic Light/Dark mode, and embedded `Inter` UI typography (SIL OFL 1.1).
- **Borderless PiP**: Press `B` for frameless mode — drag to move, drag edges/corners to resize, hover near the bottom for a quick status pill, and optionally lock aspect ratio (`A`).
- **Region cropping**: `Shift+Drag` (or press `C`) to zoom into any region; `Esc` or double-click to reset.
- **Opacity & click-through**: True window transparency (`,` / `.` or `[` / `]`, 15%–100%) and mouse pass-through (`X`), auto-exiting when re-focused via `Alt+Tab` / `Cmd+Tab` / Taskbar / Dock.
- **Self-capture exclusion**: Enabled by default on Windows (`WDA_EXCLUDEFROMCAPTURE`) and macOS (`SCContentFilter` excluding own window).
- **Low overhead**: Event-driven native capture (DXGI → WGC → GDI on Windows; `ScreenCaptureKit` on macOS; X11 `MIT-SHM`/`XDamage` and Wayland `ashpd`/`PipeWire` on Linux), live rotation handling, `Space` pause/resume, recycled frame buffers, 2×2 box downscaling, and idle `ControlFlow::Wait`.
- **Persistent settings**: Saves monitor, scale, refresh rate, TopMost, borderless mode, opacity, window geometry, and crop as TOML (click-through is never persisted).

## Hotkeys

| Key | Action |
| --- | --- |
| `→` / `←` or `1`–`9` | Next/previous screen, or jump directly to screen 1–9 |
| `↑` / `PageUp` | Faster refresh rate |
| `↓` / `PageDown` | Slower refresh rate |
| `+` / `=` / `-` / `0` | Larger / smaller window (including Numpad), `0` = reset (33%) |
| `Space` | Pause / resume preview |
| `T` / `B` / `A` | Toggle TopMost / borderless PiP / aspect ratio lock |
| `X` | Toggle click-through (re-focus window to exit) |
| `,` / `.` or `[` / `]` | Decrease / increase window opacity |
| `C` | Toggle crop selection mode |
| `R` / `Cmd/Ctrl+Shift+R` | Refresh monitor list / reset settings to defaults |
| `Esc` | Close overlay, cancel crop mode, or reset crop |
| `H` / `?` | Toggle shortcut help overlay |

## Mouse Controls

| Action | Effect |
| --- | --- |
| Scroll wheel | Larger / smaller window |
| `Shift+Drag` / Double-click | Select crop region / reset crop |
| Right-click | Open full context menu (preview or status bar) |
| Click status bar chips | Open picker popup (`Screen`, `Size`, `Rate`, `Opacity`) or toggle (`TopMost`, `Aspect`, `Cropped`, `Paused`, `?`) |
| Drag window (PiP mode) | Move frameless window; drag edges/corners to resize |

## Configuration & CLI

Settings are stored as TOML:
- **macOS**: `~/Library/Application Support/com.ScreenMonitor.ScreenMonitor/config.toml`
- **Linux**: `~/.config/screenmonitor/config.toml`
- **Windows**: `%APPDATA%\ScreenMonitor\ScreenMonitor\config\config.toml`

```bash
screenmonitor --no-save   # Do not load or save changes for this session
screenmonitor --reset     # Delete saved settings and start with defaults
screenmonitor --help      # Print usage and config file location
```

## Build & Development

Requires Rust 1.95 or newer.

```bash
cargo run --release
```

- **macOS**: Grant Screen Recording permission under *System Settings → Privacy & Security → Screen & System Audio Recording* on first run, then relaunch.
- **Linux** (Ubuntu/Debian build deps):
  ```bash
  sudo apt-get install libpipewire-0.3-dev libxcb1-dev libx11-dev libxkbcommon-dev \
    libwayland-dev libclang-dev pkg-config
  ```
- **Windows**: Builds directly with MSVC; `assets/icon.ico` is embedded automatically.

Common tasks via [`justfile`](justfile):

```bash
just check              # fmt --check, clippy -D warnings, and tests
just package-dmg        # macOS .dmg (requires cargo-packager)
just package-appimage   # Linux .AppImage (requires cargo-packager)
just bump patch         # Bump version, CHANGELOG.md, Cargo.lock, and tag (cargo-release)
```

Pushing a `v*` tag triggers [`.github/workflows/release.yml`](.github/workflows/release.yml) to build and publish all release assets with notes extracted from [CHANGELOG.md](CHANGELOG.md).

## License

ScreenMonitor is licensed under the [MIT License](LICENSE.md).
The bundled `Inter` font is licensed under the [SIL Open Font License 1.1](assets/fonts/Inter-OFL-LICENSE.txt).
