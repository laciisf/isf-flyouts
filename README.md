# isf-flyouts

A lightweight, native Windows 11 glassmorphic Media & Volume Flyout written in Rust and Slint.

**Maximum 35 MB RAM usage** (typically ~15–25 MB), **0% idle CPU**, zero Electron or WebView2 overhead, compiled into a single portable `.exe`.

## Download & Install

Grab the latest release from [GitHub Releases](https://github.com/laciisf/isf-flyouts/releases/latest):

- **`isf-flyouts-setup.exe`** *(Recommended)* — 1-click per-user installer (no UAC admin prompt, optional autostart, clean uninstaller).
- **`isf-flyouts-portable.exe`** — Standalone portable executable, no installation required.

## Highlights

- **Ultra-lightweight**: Max 35 MB RAM, 0% CPU when idle, LTO-optimized single binary (`isf-flyouts.exe`).
- **Native Windows 11 DWM Blur & 3 Glass Themes**: *Dynamic Glass* (adaptive album-art accent tint), *Pure Frosted*, and *Midnight*.
- **Dark Glass Settings Window & Native Dark Tray Menu**: Live flyout scaling (`75%–135%`), theme switching, and behavior toggles in a sleek dark UI.
- **System-Wide SMTC Media Control**: Displays track title, artist, album, album art, seekable progress bar, Pin toggle, and a compact multi-source Session Switcher (`1/2`) when multiple media players are active.
- **Native Volume OSD Replacement**: Intercepts hardware volume/mute keys via `WH_KEYBOARD_LL` and Core Audio (`IAudioEndpointVolume`) to replace the default Windows 11 volume bar, with optional auto-show on media keys and independent auto-hide when media is pinned.
- **Drag-to-Reposition & Persistent Config**: Drag either flyout by its background; position, theme, multi-monitor mode, and OSD preference persist across restarts.
- **Multi-Monitor Support**: Use your saved coordinates (automatically clamped to available displays) or enable **Follow Active Monitor** to open on whichever monitor holds your cursor.
- **One-Click System Tray & Autostart**: Left-click the tray icon to toggle the flyout; right-click for instant theme switching, monitor mode, position reset, and *Start with Windows*.
- **Synced Slide + Fade Animations**: Smooth 60 FPS cubic ease-out appear and synchronized ease-in disappear animations.
- **Zero Focus-Stealing & Capture Compatible**: Uses `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST` so games and fullscreen apps never lose focus, while remaining visible in screenshots and Discord screen shares.

## Controls & Interactions

| Interaction | Action |
|---|---|
| Left-click tray icon | Show / Hide flyouts |
| Right-click tray icon | Open native dark menu (`Show / Hide`, `Settings`, `Quit`) |
| Right-click any flyout | Dismiss immediately (unless pinned) |
| Drag flyout background | Reposition flyouts and save coordinates |
| Mouse wheel over flyout | Adjust system volume by ±2% |
| Pin button | Keep `MediaFlyout` visible until unpinned |
| Session switcher (`1/2`) | Cycle active SMTC media session |
| Hardware Volume / Mute keys | Adjust / mute volume and show flyout |
| Hardware Media keys | Control playback and reveal `MediaFlyout` |

## Build from Source

Requires the Rust toolchain (`cargo`) on Windows 10/11:

```powershell
cargo build --release
```

The standalone executable will be generated at:

```text
target\release\isf-flyouts.exe
```

## Configuration

Settings are automatically saved to:

```text
%APPDATA%\isf-flyouts\config.ini
```

## License

Licensed under the [GNU General Public License v3.0](LICENSE).
