<p align="center">
  <img src="./src-tauri/icons/icon.svg" alt="SpotInk Logo" width="84" height="84" />
</p>

# SpotInk

[![CI](https://github.com/bytemvp/spot-ink/actions/workflows/ci.yml/badge.svg)](https://github.com/bytemvp/spot-ink/actions/workflows/ci.yml)
[![Release](https://github.com/bytemvp/spot-ink/actions/workflows/release.yml/badge.svg)](https://github.com/bytemvp/spot-ink/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](./LICENSE)

**English** | [简体中文](./README.zh-CN.md)

A lightweight **real-time screen annotation, single-window GPU sub-pixel zoom, spotlight focus, and live-streaming composite tool** for Windows 10/11 presenters, instructors, and technical streamers. Built with Tauri v2, Rust, and Direct2D/DXGI, it integrates seamlessly with **OBS Studio** and **Douyin Live Companion**.

## Core Features

- **High-Performance Screen Annotation**:
  - Freehand pen (quadratic Bezier smoothing), non-darkening translucent highlighter, line, arrow, rectangle, and ellipse/circle tools, with `Shift` constraint for squares, circles, and 45° angles.
  - Object-level eraser, 100-step undo/redo, and one-click clear.
  - **Click-Through vs. Drawing Mode**: Toggle pointer pass-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT`) to interact freely with underlying slides, IDEs, or browsers while keeping annotations visible (optional auto-clear on exit).
  - **Non-Activating, Anti-Capture Floating Toolbar**: Uses `WS_EX_NOACTIVATE` + `WDA_EXCLUDEFROMCAPTURE` so clicking tools never steals focus or leaks into your stream; supports horizontal/vertical layouts, compact collapse pill, and Light/Dark theme switching.
- **Single-Window Silky GPU Zoom & Freeze**:
  - Unified Direct3D11 + Direct2D + DirectComposition sub-pixel floating-point pipeline driven by `DwmFlush()` VSync; annotate directly over zoomed content with automatic coordinate mapping.
  - **Local Follow Lens** (circle or rounded-rect, `160–900px` adjustable) and **Fullscreen Smooth Zoom** (`1.25x–6.0x`), with right-click unlock to pan freely.
  - Dual capture backends: **60fps GPU Live (`IDXGIOutputDuplication`)** and **OBS Monitor-Capture Compatible Snapshot Mode**, plus one-click **Screen Freeze**.
- **Spotlight Focus**:
  - Supports both cursor-following and custom box-selected fixed regions with circle/rectangle shapes, adjustable dim opacity, and edge feathering.
- **Live Share Output (OBS / Douyin Window Capture)**:
  - **Custom Region Capture Frame**: Hollow, draggable/resizable capture frame with **16:9 landscape, 9:16 portrait, and Free** aspect presets plus common resolution presets.
  - **Single-Window Binding**: Filters and binds a specific top-level application window (`PrintWindow`) to keep desktop notifications and private windows isolated even when occluded.
  - **Opaque Composite Output Window**: Dedicated `DXGI_SWAP_EFFECT_FLIP_DISCARD` window that prevents minimization freeze (`SC_MINIMIZE` -> `HWND_BOTTOM`) and supports one-click send-to-bottom.
- **One-Click Annotated Screenshot**:
  - GPU offscreen compositor merges the desktop/region background, zoom/spotlight effects, and vector annotations to both the Windows clipboard (`CF_DIB`) and PNG files under `%USERPROFILE%\Pictures\SpotInk\`.
- **Persistence, Themes & Customization**:
  - Automatically persists appearance settings (including Light/Dark theme synced with the native Win32 titlebar), 6 customizable palette swatches, monitor selection, region frame geometry, and 14 global hotkeys with conflict detection to `%APPDATA%\SpotInk\config.json`, plus Windows startup toggle.

## Default Shortcuts

| Action | Default Shortcut | Notes |
| :--- | :--- | :--- |
| Toggle Drawing / Click-Through | `Ctrl + Shift + D` | Customizable in Settings |
| Clear All Annotations | `Ctrl + Shift + C` | Clears the active canvas |
| Show / Hide Floating Toolbar | `Ctrl + Shift + H` | Quickly hide or restore toolbar |
| Toggle Local Lens Zoom | `Ctrl + Shift + Z` | Cursor-following magnifying lens |
| Toggle Fullscreen Smooth Zoom | `Ctrl + Alt + Z` | Whole-monitor GPU zoom |
| Zoom In / Out | `Ctrl + Shift + =` / `-` | Range `1.25x–6.0x` |
| Lock / Unlock Zoom Viewport | `Ctrl + Alt + P` | Auto-locks on stroke start; right-click unlocks |
| Refresh Background (OBS Mode) | `Ctrl + Shift + R` | Refreshes static snapshot background |
| Toggle Screen Freeze | `Ctrl + Shift + F` | Freezes desktop frame for annotation |
| Toggle / Box-Select Spotlight | `Ctrl + Shift + L` / `Ctrl + Alt + L` | Adjust radius with `Ctrl + Wheel` |
| Toggle Live Share Output Window | `Ctrl + Shift + O` | Launches region frame & composite output |
| Annotated Screenshot | `Ctrl + Shift + S` | Copies to clipboard & saves PNG |
| Direct Tool Switch (Drawing Mode) | `1` – `7` | 1 Pen, 2 Highlighter, 3 Line, 4 Arrow, 5 Rect, 6 Ellipse, 7 Eraser |
| Undo / Redo / Wheel Adjust | `Ctrl + Z` / `Ctrl + Y` / `Ctrl + Wheel` | `Alt + Wheel` resizes local lens |

## Local Development & Build

### Prerequisites
- Windows 10 / 11 (x64) + Edge WebView2 Runtime
- Node.js 22+ & pnpm 12 (`corepack enable`)
- Rust `stable-x86_64-pc-windows-msvc` & MSVC Build Tools

### Common Commands

```bash
# Install frontend dependencies
pnpm install

# Start development server (Vite 127.0.0.1:14210 + Tauri native host)
pnpm tauri dev

# Type-check and build frontend production bundle
pnpm run build

# Run Rust unit tests
cargo test --manifest-path src-tauri/Cargo.toml

# Build Release binary and portable ZIP package (dist-portable/SpotInk-v*-win64/)
pnpm run package:portable
```

### Publishing a GitHub Release

The repository includes `.github/workflows/ci.yml` and `.github/workflows/release.yml`:
- Pushes to `main` and pull requests automatically run frontend checks, Rust unit tests, and compilation checks.
- Pushing a `v*` tag triggers `windows-latest` to build the Windows NSIS installer, portable ZIP package, and `SHA256SUMS.txt` and publish a GitHub Release:

```bash
git tag v0.1.0
git push origin v0.1.0
```

## Architecture & Directory Layout

See [docs/architecture-and-roadmap.md](./docs/architecture-and-roadmap.md) for detailed design documentation and milestones.

```text
spotink/
├── .github/workflows/       # CI checks & automated Windows Release workflows
├── docs/                    # Architecture specs and milestone roadmap
├── scripts/                 # Portable ZIP packaging & high-DPI icon generation scripts
├── src/                     # Tauri v2 control plane (React + TypeScript + Tailwind + Zustand)
└── src-tauri/src/           # Native Windows GPU & Win32 engine (D3D11 / Direct2D / DXGI / Win32)
    ├── config/              # JSON settings persistence & Windows startup registry
    └── engine/              # Overlay, DXGI/window capture, region frame, live output, hotkeys, screenshot
```

## Changelog

See [CHANGELOG.md](./CHANGELOG.md) for the full release history in English and Chinese.

## License

Released under the [MIT License](./LICENSE).
