# AGENTS.md

Guidance for coding agents and contributors working in `spotink` (`SpotInk · 划重点`, a cross-platform Windows 10/11, macOS 12.3+, and Linux X11/Wayland screen annotation, GPU live zoom, spotlight, and live-streaming composite tool built with Tauri v2 + Rust).

## Architecture Boundary

- **Control Plane (WebView / TypeScript)** (`src/`): React 18 + TypeScript + Tailwind + Zustand UI for the floating `toolbar` and `settings` windows only. Communicates with Rust solely via low-frequency typed Tauri commands and `state-changed` events (`src/ipc/bridge.ts`, `src/stores/useMarkerStore.ts`).
- **Native Engine (Rust / Platform GPU)**: Dedicated `"spotink-overlay-engine"` thread owns all mouse hooks/taps, global hotkeys, DPI coordinate mapping, screen/window capture, GPU 4-layer rendering, `RegionFrame`, `LiveOutput`, and screenshots:
  - **Windows** (`src-tauri/src/engine/mod.rs` `win_impl` + `render.rs`, `dxgi_capture.rs`, `window_capture.rs`, `live_output.rs`, `region_frame.rs`): Zero-regression Direct3D11/Direct2D/DirectComposition/DXGI pipeline.
  - **Shared Cross-Platform GPU Compositor** (`src-tauri/src/engine/gpu_compositor/`): `wgpu` (Metal / Vulkan) WGSL 4-layer compositor + `tiny-skia` revision-cached vector layer + `png` + `arboard` clipboard.
  - **macOS** (`src-tauri/src/engine/macos/`): Objective-C ARC bridge (`native_bridge.h`/`.m`) using non-activating `NSPanel`, `CAMetalLayer`, 60fps `ScreenCaptureKit`, `CGEventTap`, and TCC permission probes.
  - **Linux** (`src-tauri/src/engine/linux/`): C11 X11 bridge (`x11_bridge.h`/`.c`) with `XShape`, `XShm`, `XComposite`, `XRandR`, `XGrabKey`, `XInput2` + Wayland adaptation (`wayland.rs`).
- **Rule**: Never route high-frequency mouse move events, frame ticks, zoom transforms, or canvas rendering through WebView IPC.

## Key Modules

- `src-tauri/src/state.rs`: `SharedAppState`, `UiStateSnapshot`, `EngineCommand`, and custom Win32 messages (`WM_APP_CMD`, `WM_APP_WHEEL_ADJUST`, `WM_APP_REGION_CHANGED`, `WM_APP_LIVE_OUTPUT_CLOSED`).
- `src-tauri/src/config/settings.rs`: `AppConfig` persisted atomically to `%APPDATA%\SpotInk\config.json` + HKCU Windows startup registry helpers.
- `src-tauri/src/engine/annotation.rs`: Normalized vector primitives (`0.0..1.0`), Bezier smoothing, `Shift` constraints, object eraser, 100-step undo/redo.
- `src-tauri/src/engine/effects.rs`: Pure `f32` sub-pixel `FloatRect`, `ZoomViewTransform`, frame-rate-independent exponential smoothing (`step_animation`), spotlight/zoom state.
- `src-tauri/src/engine/dxgi_capture.rs`: Zero-copy `IDXGIOutputDuplication` -> `ID3D11Texture2D` -> `ID2D1Bitmap1`.
- `src-tauri/src/engine/render.rs`: Unified 4-layer GPU compositor shared across `OverlayWindow`, `LiveOutputWindow`, and offscreen `render_screenshot_frame`.
- `src-tauri/src/engine/region_frame.rs`: Hollow `UpdateLayeredWindow` draggable/resizable capture frame (`alpha=0` click-through interior, `WDA_EXCLUDEFROMCAPTURE`).
- `src-tauri/src/engine/window_capture.rs`: Top-level window enumeration (`DWMWA_EXTENDED_FRAME_BOUNDS`) + persistent-DIB `PrintWindow(PW_RENDERFULLCONTENT)` cropped to visible bounds.
- `src-tauri/src/engine/live_output.rs`: Opaque `DXGI_SWAP_EFFECT_FLIP_DISCARD` window for OBS/Douyin Window Capture (converts minimize to `HWND_BOTTOM`).
- `src-tauri/src/engine/screenshot.rs`: Win32 Clipboard `CF_DIB` + WIC PNG saver (`%USERPROFILE%\Pictures\SpotInk\`).
- `src-tauri/src/engine/hotkey.rs`: Customizable accelerator parser, internal duplicate check, `RegisterHotKey` OS conflict reporting, and conditional `WH_MOUSE_LL` wheel hook.

## Build, Test & Packaging Commands

Run from repo root:

- Frontend check & bundle: `pnpm run build`
- Rust unit tests: `cargo test --manifest-path src-tauri/Cargo.toml`
- Rust dev compile: `cargo build --manifest-path src-tauri/Cargo.toml`
- Portable release build: `pnpm run package:portable` (`scripts/package-portable.ps1` -> `dist-portable/`)

CI workflows live in `.github/workflows/ci.yml` and `.github/workflows/release.yml`.

## Critical Windows & UI Invariants

1. **Per-Monitor DPI V2**: `OverlayWindow` tracks one selected `HMONITOR` at a time and recreates `OverlayRenderer` on monitor switch so the D3D11 device matches that monitor's GPU adapter.
2. **True Click-Through vs Drawing**: Toggling click-through MUST toggle `WS_EX_LAYERED | WS_EX_TRANSPARENT` + `SetWindowPos(..., SWP_FRAMECHANGED)`.
3. **Never Steal Focus**: `OverlayWindow`, `ToolbarWindow`, and `RegionFrameWindow` must stay `WS_EX_NOACTIVATE` and return `MA_NOACTIVATE` on `WM_MOUSEACTIVATE`.
4. **Z-Order Stacking**: Maintain `Toolbar > visible Settings > visible RegionFrame > Overlay` (`src-tauri/src/engine/windows.rs`).
5. **No Hall-of-Mirrors Self-Capture**:
   - `OverlayWindow` sets `WDA_EXCLUDEFROMCAPTURE` ONLY when `LiveDxgi` zoom or `LiveShareMode` (`Region`/`Window`) is active; keep `WDA_NONE` for OBS Monitor Capture modes.
   - `ToolbarWindow` defaults to `WDA_EXCLUDEFROMCAPTURE`.
   - `RegionFrameWindow` always sets `WDA_EXCLUDEFROMCAPTURE`.
   - `LiveOutputWindow` must NEVER set `WDA_EXCLUDEFROMCAPTURE`, converts minimize requests into `HWND_BOTTOM` (with external-minimize recovery) so live streams never freeze, and adapts its client size to the shared source.
6. **Engine Loop Idle Power**: Use blocking `GetMessageW` when `needs_vsync_loop()` is false (0% idle CPU), and `PeekMessageW` + `DwmFlush()` only while zoom/spotlight animation or live streaming is active.
7. **Frontend Layout Invariants**:
   - `index.html` keeps `body` `overflow-hidden` for the transparent `ToolbarApp`, so `SettingsApp` must use `h-screen w-screen flex flex-col overflow-hidden` with an inner `flex-1 min-h-0 overflow-y-auto` scroll container.
   - `ToolbarApp` sizes its frameless window dynamically via `ResizeObserver` around the `w-max` capsule ref; keep `shrink-0 whitespace-nowrap` on capsule children.
   - Vite binds `127.0.0.1:14210` (HMR `14211`) matching `src-tauri/tauri.conf.json`.
   - `pnpm-workspace.yaml` retains `allowBuilds: { esbuild: true }` for pnpm 12.
