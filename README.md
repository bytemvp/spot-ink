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
| **Windows 10/11 (x64)** | NSIS Installer (`.exe`), Portable `.zip` | Direct3D11 + Direct2D + DirectComposition + WGC / DXGI + Win32 | 100% native feature parity; zero-copy 60fps WGC for single-window & cursor-free zoom with automatic fallbacks |
| **macOS 12.3+ (arm64 / x64)** | Apple Silicon (`_aarch64.dmg`) & Intel (`_x64.dmg`) | Metal (`wgpu`) + ScreenCaptureKit + AppKit `NSPanel` + `CGEventTap` | Pure Menu Bar (`LSUIElement`), overlays fullscreen apps, adaptive live output & minimize-to-bottom; see Gatekeeper note below |
| **Linux (x86_64)** | `.AppImage`, `.deb`, `.rpm` | Vulkan/GLES (`wgpu`) + `XShape`/`XShm`/`XComposite`/`XGrabKey` (X11) + Wayland adaptation | Full parity on X11 (including adaptive live output & minimize recovery); Wayland displays compositor capability notes |

### macOS First Launch & Permissions
- Release `.dmg` builds are currently **ad-hoc signed** (no Apple Developer ID notarization). After dragging `SpotInk.app` into `/Applications`, if macOS reports the app cannot be opened or is damaged, run once in Terminal:
  ```bash
  xattr -cr /Applications/SpotInk.app
  ```
- Open **SpotInk Settings** (via menu bar icon) to grant **Screen Recording** (for 60fps zoom, freeze frame, window capture, and screenshots) and **Accessibility** (for global hotkeys and `Ctrl + Wheel` in click-through mode).

## Core Features

- **High-Performance Screen Annotation**:
  - Freehand pen (quadratic Bezier smoothing), non-darkening translucent highlighter, line, arrow, rectangle, and ellipse/circle tools with `Shift` constraint for squares, circles, and 45° angles, plus a **Laser Pointer (glowing auto-fading trail)** and **Numbered Badges (click-to-place ①②③ auto-incrementing counters)**.
  - Object-level eraser, 100-step undo/redo, and one-click clear; Windows renderer reuses a shared D2D solid brush and caches completed freehand path geometries by revision.
  - **Click-Through vs. Drawing Mode**: Toggle pointer pass-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT` on Windows, `ignoresMouseEvents` on macOS, `XShape` `ShapeInput` on Linux X11) to interact freely with underlying slides, IDEs, or browsers while keeping annotations visible (optional auto-clear on exit).
  - **Non-Activating, Anti-Capture Floating Toolbar**: Keeps underlying apps in fullscreen focus and avoids capture leakage on Windows/macOS (`WDA_EXCLUDEFROMCAPTURE` / `NSWindowSharingNone`); supports horizontal/vertical layouts, compact collapse pill, and Light/Dark theme switching.
- **Local Magnifier & Screen Freeze**:
  - Unified GPU sub-pixel floating-point pipeline (Direct3D11/Direct2D on Windows; shared `wgpu` Metal/Vulkan 4-layer compositor + `tiny-skia` vector cache on macOS/Linux); annotate directly over magnified content with automatic coordinate mapping.
  - Defaults to **cursor-follow**, supporting circle (`160–900px`) and edge-resizable rounded-rect (`160–1200 × 140–900px`) shapes, `1.25x–6.0x` zoom, and fixed-viewport drag, with right-click/`Esc` quick exit back to click-through without closing the lens.
  - Two capture modes selectable right from the toolbar magnifier drawer or Settings: **Real-time Dynamic (Recommended)** (Windows uses cursor-free 60fps zero-copy `WGC` with `DXGI Desktop Duplication` fallback; `ScreenCaptureKit` on macOS; `XShm` on Linux X11) and **Recording-Compatible (Static Snapshot)** (compatible with monitor-level screen recording/live streaming without self-capture), plus one-click **Screen Freeze**.
- **Spotlight Focus**:
  - Supports both cursor-following and custom box-selected fixed regions with circle/rectangle shapes, adjustable dim opacity, and edge feathering.
- **Live Share Output (OBS / Douyin Window Capture)**:
  - **Custom Region Capture Frame**: Hollow, draggable/resizable capture frame with **16:9 landscape, 9:16 portrait, and Free** aspect presets plus common resolution presets.
  - **Single-Window Binding**: Filters and binds a specific top-level application window — Windows uses zero-copy 60fps **WGC `CreateForWindow`** with automatic background `PrintWindow` fallback (preventing UI hangs), `ScreenCaptureKit` on macOS, and `XComposite` on Linux — keeping notifications and private windows isolated even when occluded.
  - **Adaptive & Non-Freezing Output Window**: Automatically adapts its size to bound window/region changes and intercepts/recovers minimization into send-to-bottom across **Windows, macOS, and Linux X11** so live capture streams never freeze.
- **One-Click Annotated Screenshot**:
  - GPU offscreen compositor merges the desktop/region background, zoom/spotlight effects, and vector annotations to both the system clipboard and PNG files under `Pictures/SpotInk/`.
- **Persistence, Themes & Single-Instance Guard**:
  - Debounced asynchronous background config persistence (with synchronous flush on exit) automatically saves appearance settings, 6 customizable palette swatches, monitor selection, region frame geometry, and 13 global hotkeys (with `Cmd` modifier support on macOS and OS conflict detection), plus native autostart toggles and strict single-instance enforcement (re-launching wakes the existing toolbar).

## Default Shortcuts

| Action | Default Shortcut | Notes |
| :--- | :--- | :--- |
| Toggle Drawing / Click-Through | `Ctrl + Shift + D` | Customizable in Settings |
| Clear All Annotations | `Ctrl + Shift + C` | Clears the active canvas |
| Show / Hide Floating Toolbar | `Ctrl + Shift + H` | Quickly hide or restore toolbar |
| Toggle Local Magnifier | `Ctrl + Shift + Z` | Cursor-following magnifying lens |
| Zoom In / Out | `Ctrl + Shift + =` / `-` | Range `1.25x–6.0x` |
| Lock / Unlock Magnifier Viewport | `Ctrl + Alt + P` | Auto-locks on stroke start; right-click or press again to unlock |
| Refresh Background (Static Snapshot Mode) | `Ctrl + Shift + R` | Refreshes static snapshot background |
| Toggle Screen Freeze | `Ctrl + Shift + F` | Freezes desktop frame for annotation |
| Toggle / Box-Select Spotlight | `Ctrl + Shift + L` / `Ctrl + Alt + L` | Adjust radius with `Ctrl + Wheel` |
| Toggle Live Share Output Window | `Ctrl + Shift + O` | Launches region frame & composite output |
| Annotated Screenshot | `Ctrl + Shift + S` | Copies to clipboard & saves PNG |
| Direct Tool Switch (Drawing Mode) | `1` – `9` | 1 Pen, 2 Highlighter, 3 Line, 4 Arrow, 5 Rect, 6 Ellipse, 7 Eraser, 8 Laser, 9 Number Badge |
| Undo / Redo / Wheel Adjust | `Ctrl + Z` / `Ctrl + Y` / `Ctrl + Wheel` | macOS drawing undo/redo supports `Cmd + Z` / `Cmd + Shift + Z`; `Alt/Option + Wheel` resizes local lens |

## Changelog

See [CHANGELOG.md](./CHANGELOG.md) for the full release history in English and Chinese.

## License

Released under the [MIT License](./LICENSE).
