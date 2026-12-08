<p align="center">
  <img src="./src-tauri/icons/icon.svg" alt="SpotInk Logo" width="84" height="84" />
</p>

# SpotInk

[![CI](https://github.com/bytemvp/spot-ink/actions/workflows/ci.yml/badge.svg)](https://github.com/bytemvp/spot-ink/actions/workflows/ci.yml)
[![Release](https://github.com/bytemvp/spot-ink/actions/workflows/release.yml/badge.svg)](https://github.com/bytemvp/spot-ink/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](./LICENSE)

**English** | [简体中文](./README.zh-CN.md)

A lightweight **real-time screen annotation, single-window GPU sub-pixel zoom, spotlight focus, and live-streaming composite tool** for **Windows 10/11**, **macOS 12.3+**, and **Linux (X11 / Wayland)** presenters, instructors, and technical streamers. Built with Tauri v2, Rust, Direct3D11/DXGI (Windows), Metal/ScreenCaptureKit (macOS), and Vulkan/X11 (`wgpu`, Linux), it integrates seamlessly with **OBS Studio** and live streaming workflows.

## Cross-Platform Packages & Support

| Platform | Package Formats | Native Engine Backend | Notes |
| :--- | :--- | :--- | :--- |
| **Windows 10/11 (x64)** | NSIS Installer (`.exe`), Portable `.zip` | Direct3D11 + Direct2D + DirectComposition + DXGI + Win32 | 100% native feature parity |
| **macOS 12.3+ (arm64 / x64)** | Apple Silicon (`_aarch64.dmg`) & Intel (`_x64.dmg`) | Metal (`wgpu`) + ScreenCaptureKit + AppKit `NSPanel` + `CGEventTap` | Pure Menu Bar (`LSUIElement`), overlays fullscreen apps; see Gatekeeper note below |
| **Linux (x86_64)** | `.AppImage`, `.deb`, `.rpm` | Vulkan/GLES (`wgpu`) + `XShape`/`XShm`/`XComposite`/`XGrabKey` (X11) + Wayland adaptation | Full parity on X11; Wayland (GNOME/KDE/Hyprland) displays compositor capability notes |

### macOS First Launch & Permissions
- Release `.dmg` builds are currently **ad-hoc signed** (no Apple Developer ID notarization). After dragging `SpotInk.app` into `/Applications`, if macOS reports the app cannot be opened or is damaged, run once in Terminal:
  ```bash
  xattr -cr /Applications/SpotInk.app
  ```
- Open **SpotInk Settings** (via menu bar icon) to grant **Screen Recording** (for 60fps zoom, freeze frame, window capture, and screenshots) and **Accessibility** (for global hotkeys and `Ctrl + Wheel` in click-through mode).

## Core Features

- **High-Performance Screen Annotation**:
  - Freehand pen (quadratic Bezier smoothing), non-darkening translucent highlighter, line, arrow, rectangle, and ellipse/circle tools, with `Shift` constraint for squares, circles, and 45° angles.
  - Object-level eraser, 100-step undo/redo, and one-click clear.
  - **Click-Through vs. Drawing Mode**: Toggle pointer pass-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT` on Windows, `ignoresMouseEvents` on macOS, `XShape` `ShapeInput` on Linux X11) to interact freely with underlying slides, IDEs, or browsers while keeping annotations visible (optional auto-clear on exit).
  - **Non-Activating, Anti-Capture Floating Toolbar**: Keeps underlying apps in fullscreen focus and avoids capture leakage on Windows/macOS (`WDA_EXCLUDEFROMCAPTURE` / `NSWindowSharingNone`); supports horizontal/vertical layouts, compact collapse pill, and Light/Dark theme switching.
- **Single-Window Silky GPU Zoom & Freeze**:
  - Unified GPU sub-pixel floating-point pipeline (Direct3D11/Direct2D on Windows; shared `wgpu` Metal/Vulkan 4-layer compositor + `tiny-skia` vector cache on macOS/Linux); annotate directly over zoomed content with automatic coordinate mapping.
  - **Local Follow Lens** (circle or rounded-rect, `160–900px` adjustable) and **Fullscreen Smooth Zoom** (`1.25x–6.0x`), with right-click/`Esc` quick exit back to click-through without closing zoom.
  - 60fps GPU capture (`DXGI Desktop Duplication` / `ScreenCaptureKit` / `XShm`), compatible snapshot mode, plus one-click **Screen Freeze**.
- **Spotlight Focus**:
  - Supports both cursor-following and custom box-selected fixed regions with circle/rectangle shapes, adjustable dim opacity, and edge feathering.
- **Live Share Output (OBS / Douyin Window Capture)**:
  - **Custom Region Capture Frame**: Hollow, draggable/resizable capture frame with **16:9 landscape, 9:16 portrait, and Free** aspect presets plus common resolution presets.
  - **Single-Window Binding**: Filters and binds a specific top-level application window (`PrintWindow`) to keep desktop notifications and private windows isolated even when occluded.
  - **Opaque Composite Output Window**: Dedicated `DXGI_SWAP_EFFECT_FLIP_DISCARD` window that prevents minimization freeze (`SC_MINIMIZE` -> `HWND_BOTTOM`) and supports one-click send-to-bottom.
- **One-Click Annotated Screenshot**:
  - GPU offscreen compositor merges the desktop/region background, zoom/spotlight effects, and vector annotations to both the system clipboard and PNG files under `Pictures/SpotInk/`.
- **Persistence, Themes & Customization**:
  - Automatically persists appearance settings (Light/Dark theme synced with native window chrome), 6 customizable palette swatches, monitor selection, region frame geometry, and 14 global hotkeys (with `Cmd` modifier support on macOS and OS conflict detection) plus native autostart toggles (Windows Registry, macOS LaunchAgents, Linux XDG autostart).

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
| Undo / Redo / Wheel Adjust | `Ctrl + Z` / `Ctrl + Y` / `Ctrl + Wheel` | macOS drawing undo/redo supports `Cmd + Z` / `Cmd + Shift + Z`; `Alt/Option + Wheel` resizes local lens |

## Changelog

See [CHANGELOG.md](./CHANGELOG.md) for the full release history in English and Chinese.

## License

Released under the [MIT License](./LICENSE).
