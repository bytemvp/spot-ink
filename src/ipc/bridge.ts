import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";

export type ToolKind =
  | "pointer"
  | "pen"
  | "highlighter"
  | "line"
  | "arrow"
  | "rect"
  | "ellipse"
  | "eraser"
  | "laser"
  | "number";

export type ZoomMode = "off" | "local_lens";
export type ZoomCaptureMode = "live_dxgi" | "obs_snapshot";
export type LensShape = "circle" | "rounded_rect";
export type SpotlightShape = "circle" | "rect";
export type LiveShareMode = "off" | "region" | "window";
export type RegionAspectPreset = "free" | "landscape16x9" | "portrait9x16";
export type ThemeMode = "dark" | "light";

export interface RegionRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface BindableWindowInfo {
  hwnd_raw: number;
  title: string;
  process_name: string;
  width: number;
  height: number;
}

export interface MonitorInfo {
  id: number;
  handle_raw: number;
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
  dpi_scale: number;
  is_primary: boolean;
}

export interface UiStateSnapshot {
  drawing_mode: boolean;
  active_tool: ToolKind;
  color_hex: string;
  stroke_width: number;
  highlighter_width: number;
  hide_toolbar_from_capture: boolean;
  auto_clear_on_click_through: boolean;
  can_undo: boolean;
  can_redo: boolean;
  annotation_count: number;
  monitors: MonitorInfo[];
  active_monitor_id: number;
  toolbar_visible: boolean;
  toolbar_collapsed: boolean;
  settings_always_on_top: boolean;
  orientation: "horizontal" | "vertical";
  theme: ThemeMode;
  // M2: Zoom / Freeze / Spotlight
  zoom_mode: ZoomMode;
  zoom_capture_mode: ZoomCaptureMode;
  zoom_factor: number;
  zoom_locked: boolean;
  lens_size: number;
  lens_width: number;
  lens_height: number;
  lens_shape: LensShape;
  freeze_enabled: boolean;
  spotlight_enabled: boolean;
  spotlight_shape: SpotlightShape;
  spotlight_locked: boolean;
  spotlight_selecting: boolean;
  spotlight_radius: number;
  spotlight_opacity: number;
  spotlight_feather: number;
  // M3: Live Share Output & Screenshot
  live_share_mode: LiveShareMode;
  region_aspect: RegionAspectPreset;
  region_rect: RegionRect;
  bound_window_hwnd: number;
  bound_window_title: string;
  available_windows: BindableWindowInfo[];
  last_screenshot_path: string | null;
  last_screenshot_at: number;
  // M4: Palette, Startup & Custom Hotkeys
  palette: string[];
  launch_at_startup: boolean;
  hotkeys: Record<string, string>;
  hotkey_conflicts: Record<string, string>;
  hotkey_error: string | null;
  // Cross-platform metadata & permissions
  platform: "windows" | "macos";
  display_server: string;
  screen_recording_granted: boolean;
  accessibility_granted: boolean;
  platform_notice: string | null;
}

export const api = {
  getState: () => invoke<UiStateSnapshot>("get_state"),
  setDrawingMode: (enabled: boolean) => invoke<void>("set_drawing_mode", { enabled }),
  setTool: (tool: ToolKind) => invoke<void>("set_tool", { tool }),
  setColor: (colorHex: string) => invoke<void>("set_color", { colorHex }),
  setStrokeWidth: (width: number) => invoke<void>("set_stroke_width", { width }),
  setHighlighterWidth: (width: number) => invoke<void>("set_highlighter_width", { width }),
  setPaletteColor: (index: number, colorHex: string) =>
    invoke<void>("set_palette_color", { index, colorHex }),
  resetPalette: () => invoke<void>("reset_palette"),
  setAutoClearOnClickThrough: (enabled: boolean) =>
    invoke<void>("set_auto_clear_on_click_through", { enabled }),
  setHideToolbarFromCapture: (exclude: boolean) =>
    invoke<void>("set_hide_toolbar_from_capture", { exclude }),
  setSettingsAlwaysOnTop: (pinned: boolean) =>
    invoke<void>("set_settings_always_on_top", { pinned }),
  setToolbarCollapsed: (collapsed: boolean) =>
    invoke<void>("set_toolbar_collapsed", { collapsed }),
  setToolbarOrientation: (orientation: "horizontal" | "vertical") =>
    invoke<void>("set_toolbar_orientation", { orientation }),
  setTheme: (theme: ThemeMode) => invoke<void>("set_theme", { theme }),
  undo: () => invoke<void>("undo"),
  redo: () => invoke<void>("redo"),
  clearAnnotations: () => invoke<void>("clear_annotations"),
  selectMonitor: (monitorId: number) => invoke<void>("select_monitor", { monitorId }),
  refreshMonitors: () => invoke<void>("refresh_monitors"),
  // M2 Commands
  setZoomMode: (mode: ZoomMode) => invoke<void>("set_zoom_mode", { mode }),
  setZoomCaptureMode: (mode: ZoomCaptureMode) =>
    invoke<void>("set_zoom_capture_mode", { mode }),
  refreshZoomSnapshot: () => invoke<void>("refresh_zoom_snapshot"),
  setZoomFactor: (factor: number) => invoke<void>("set_zoom_factor", { factor }),
  stepZoomFactor: (delta: number) => invoke<void>("step_zoom_factor", { delta }),
  setZoomLocked: (locked: boolean) => invoke<void>("set_zoom_locked", { locked }),
  setLensSize: (size: number) => invoke<void>("set_lens_size", { size }),
  stepLensSize: (delta: number) => invoke<void>("step_lens_size", { delta }),
  setLensDimensions: (width: number, height: number) =>
    invoke<void>("set_lens_dimensions", { width, height }),
  setLensShape: (shape: LensShape) => invoke<void>("set_lens_shape", { shape }),
  resizeToolbarAnchored: (width: number, height: number, shiftX: number, shiftY: number) =>
    invoke<{ flip_vertical: boolean; flip_horizontal: boolean }>("resize_toolbar_anchored", {
      width,
      height,
      shiftX,
      shiftY,
    }),
  setFreeze: (enabled: boolean) => invoke<void>("set_freeze", { enabled }),
  setSpotlightEnabled: (enabled: boolean) => invoke<void>("set_spotlight_enabled", { enabled }),
  setSpotlightShape: (shape: SpotlightShape) => invoke<void>("set_spotlight_shape", { shape }),
  startSpotlightBoxSelect: () => invoke<void>("start_spotlight_box_select"),
  unlockSpotlight: () => invoke<void>("unlock_spotlight"),
  setSpotlightRadius: (radius: number) => invoke<void>("set_spotlight_radius", { radius }),
  setSpotlightOpacity: (opacity: number) => invoke<void>("set_spotlight_opacity", { opacity }),
  setSpotlightFeather: (feather: number) => invoke<void>("set_spotlight_feather", { feather }),
  // M3 Commands
  setLiveShareMode: (mode: LiveShareMode) => invoke<void>("set_live_share_mode", { mode }),
  setRegionAspect: (aspect: RegionAspectPreset) => invoke<void>("set_region_aspect", { aspect }),
  setRegionPresetSize: (width: number, height: number) =>
    invoke<void>("set_region_preset_size", { width, height }),
  refreshWindowList: () => invoke<void>("refresh_window_list"),
  bindWindow: (hwndRaw: number) => invoke<void>("bind_window", { hwndRaw }),
  sendLiveOutputToBottom: () => invoke<void>("send_live_output_to_bottom"),
  resetLiveOutputPosition: () => invoke<void>("reset_live_output_position"),
  takeScreenshot: () => invoke<void>("take_screenshot"),
  openScreenshotFolder: () => invoke<void>("open_screenshot_folder"),
  // M4 Commands
  setHotkey: (action: string, combo: string) => invoke<void>("set_hotkey", { action, combo }),
  resetHotkeys: () => invoke<void>("reset_hotkeys"),
  setLaunchAtStartup: (enabled: boolean) => invoke<void>("set_launch_at_startup", { enabled }),
  resetAllConfig: () => invoke<void>("reset_all_config"),
  resetToolbarPosition: () => invoke<void>("reset_toolbar_position"),
  openConfigFolder: () => invoke<void>("open_config_folder"),
  checkPlatformPermissions: () => invoke<void>("check_platform_permissions"),
  openPermissionSettings: (kind: "screen_recording" | "accessibility") =>
    invoke<void>("open_permission_settings", { kind }),
  openSettingsWindow: () => invoke<void>("open_settings_window"),
  closeSettingsWindow: () => invoke<void>("close_settings_window"),
  macSetToolbarCursor: (kind: number) => invoke<void>("mac_set_toolbar_cursor", { kind }),
  macShowToolbarTooltip: (
    text: string,
    x: number,
    y: number,
    w: number,
    h: number,
    isDark: boolean,
  ) => invoke<void>("mac_show_toolbar_tooltip", { text, x, y, w, h, isDark }),
  macHideToolbarTooltip: () => invoke<void>("mac_hide_toolbar_tooltip"),
  onStateChanged: (cb: (state: UiStateSnapshot) => void): Promise<UnlistenFn> =>
    listen<UiStateSnapshot>("state-changed", (event) => cb(event.payload)),
};
