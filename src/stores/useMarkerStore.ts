import { create } from "zustand";
import {
  api,
  LensShape,
  LiveShareMode,
  RegionAspectPreset,
  SpotlightShape,
  ThemeMode,
  ToolKind,
  UiStateSnapshot,
  ZoomCaptureMode,
  ZoomMode,
} from "../ipc/bridge";

interface MarkerStore extends UiStateSnapshot {
  initialized: boolean;
  init: () => Promise<() => void>;
  setDrawingMode: (enabled: boolean) => Promise<void>;
  setTool: (tool: ToolKind) => Promise<void>;
  setColor: (colorHex: string) => Promise<void>;
  setStrokeWidth: (width: number) => Promise<void>;
  setHighlighterWidth: (width: number) => Promise<void>;
  setPaletteColor: (index: number, colorHex: string) => Promise<void>;
  resetPalette: () => Promise<void>;
  setAutoClear: (enabled: boolean) => Promise<void>;
  setHideFromCapture: (exclude: boolean) => Promise<void>;
  setSettingsAlwaysOnTop: (pinned: boolean) => Promise<void>;
  setCollapsed: (collapsed: boolean) => Promise<void>;
  setOrientation: (orientation: "horizontal" | "vertical") => Promise<void>;
  setTheme: (theme: ThemeMode) => Promise<void>;
  undo: () => Promise<void>;
  redo: () => Promise<void>;
  clear: () => Promise<void>;
  selectMonitor: (id: number) => Promise<void>;
  refreshMonitors: () => Promise<void>;
  setZoomMode: (mode: ZoomMode) => Promise<void>;
  setZoomCaptureMode: (mode: ZoomCaptureMode) => Promise<void>;
  refreshZoomSnapshot: () => Promise<void>;
  setZoomFactor: (factor: number) => Promise<void>;
  stepZoomFactor: (delta: number) => Promise<void>;
  setZoomLocked: (locked: boolean) => Promise<void>;
  setLensSize: (size: number) => Promise<void>;
  stepLensSize: (delta: number) => Promise<void>;
  setLensDimensions: (width: number, height: number) => Promise<void>;
  setLensShape: (shape: LensShape) => Promise<void>;
  setFreeze: (enabled: boolean) => Promise<void>;
  setSpotlightEnabled: (enabled: boolean) => Promise<void>;
  setSpotlightShape: (shape: SpotlightShape) => Promise<void>;
  startSpotlightBoxSelect: () => Promise<void>;
  unlockSpotlight: () => Promise<void>;
  setSpotlightRadius: (radius: number) => Promise<void>;
  setSpotlightOpacity: (opacity: number) => Promise<void>;
  setSpotlightFeather: (feather: number) => Promise<void>;
  setLiveShareMode: (mode: LiveShareMode) => Promise<void>;
  setRegionAspect: (aspect: RegionAspectPreset) => Promise<void>;
  setRegionPresetSize: (width: number, height: number) => Promise<void>;
  refreshWindowList: () => Promise<void>;
  bindWindow: (hwndRaw: number) => Promise<void>;
  sendLiveOutputToBottom: () => Promise<void>;
  resetLiveOutputPosition: () => Promise<void>;
  takeScreenshot: () => Promise<void>;
  openScreenshotFolder: () => Promise<void>;
  setHotkey: (action: string, combo: string) => Promise<void>;
  resetHotkeys: () => Promise<void>;
  setLaunchAtStartup: (enabled: boolean) => Promise<void>;
  resetAllConfig: () => Promise<void>;
  resetToolbarPosition: () => Promise<void>;
  openConfigFolder: () => Promise<void>;
  checkPlatformPermissions: () => Promise<void>;
  openPermissionSettings: (kind: "screen_recording" | "accessibility") => Promise<void>;
  openSettings: () => Promise<void>;
  closeSettings: () => Promise<void>;
}

const DEFAULT_STATE: UiStateSnapshot = {
  drawing_mode: false,
  active_tool: "pen",
  color_hex: "#EF4444",
  stroke_width: 4,
  highlighter_width: 18,
  hide_toolbar_from_capture: true,
  auto_clear_on_click_through: false,
  can_undo: false,
  can_redo: false,
  annotation_count: 0,
  monitors: [],
  active_monitor_id: 0,
  toolbar_visible: true,
  toolbar_collapsed: false,
  settings_always_on_top: false,
  orientation: "horizontal",
  theme: "dark",
  zoom_mode: "off",
  zoom_capture_mode: "live_dxgi",
  zoom_factor: 2.5,
  zoom_locked: false,
  lens_size: 380,
  lens_width: 480,
  lens_height: 320,
  lens_shape: "rounded_rect",
  freeze_enabled: false,
  spotlight_enabled: false,
  spotlight_shape: "circle",
  spotlight_locked: false,
  spotlight_selecting: false,
  spotlight_radius: 160,
  spotlight_opacity: 0.68,
  spotlight_feather: 48,
  live_share_mode: "off",
  region_aspect: "landscape16x9",
  region_rect: { x: 0, y: 0, width: 1280, height: 720 },
  bound_window_hwnd: 0,
  bound_window_title: "",
  available_windows: [],
  last_screenshot_path: null,
  last_screenshot_at: 0,
  palette: ["#EF4444", "#F59E0B", "#22C55E", "#38BDF8", "#A855F7", "#FFFFFF"],
  launch_at_startup: false,
  hotkeys: {
    toggle_draw: "Ctrl+Shift+D",
    clear: "Ctrl+Shift+C",
    toggle_toolbar: "Ctrl+Shift+H",
    toggle_local_zoom: "Ctrl+Shift+Z",
    zoom_in: "Ctrl+Shift+=",
    zoom_out: "Ctrl+Shift+-",
    toggle_zoom_lock: "Ctrl+Alt+P",
    refresh_zoom_snapshot: "Ctrl+Shift+R",
    toggle_freeze: "Ctrl+Shift+F",
    toggle_spotlight: "Ctrl+Shift+L",
    spotlight_box: "Ctrl+Alt+L",
    toggle_live_output: "Ctrl+Shift+O",
    screenshot: "Ctrl+Shift+S",
  },
  hotkey_conflicts: {},
  hotkey_error: null,
  platform: "windows",
  display_server: "win32",
  screen_recording_granted: true,
  accessibility_granted: true,
  platform_notice: null,
};

export const useMarkerStore = create<MarkerStore>((set) => ({
  ...DEFAULT_STATE,
  initialized: false,

  init: async () => {
    const initial = await api.getState();
    set({ ...initial, initialized: true });
    const unlisten = await api.onStateChanged((next) => {
      set({ ...next, initialized: true });
    });
    return unlisten;
  },

  setDrawingMode: (enabled) => api.setDrawingMode(enabled),
  setTool: (tool) => api.setTool(tool),
  setColor: (colorHex) => api.setColor(colorHex),
  setStrokeWidth: (width) => api.setStrokeWidth(width),
  setHighlighterWidth: (width) => api.setHighlighterWidth(width),
  setPaletteColor: (index, colorHex) => api.setPaletteColor(index, colorHex),
  resetPalette: () => api.resetPalette(),
  setAutoClear: (enabled) => api.setAutoClearOnClickThrough(enabled),
  setHideFromCapture: (exclude) => api.setHideToolbarFromCapture(exclude),
  setSettingsAlwaysOnTop: (pinned) => api.setSettingsAlwaysOnTop(pinned),
  setCollapsed: (collapsed) => api.setToolbarCollapsed(collapsed),
  setOrientation: (orientation) => api.setToolbarOrientation(orientation),
  setTheme: (theme) => api.setTheme(theme),
  undo: () => api.undo(),
  redo: () => api.redo(),
  clear: () => api.clearAnnotations(),
  selectMonitor: (id) => api.selectMonitor(id),
  refreshMonitors: () => api.refreshMonitors(),
  setZoomMode: (mode) => api.setZoomMode(mode),
  setZoomCaptureMode: (mode) => api.setZoomCaptureMode(mode),
  refreshZoomSnapshot: () => api.refreshZoomSnapshot(),
  setZoomFactor: (factor) => api.setZoomFactor(factor),
  stepZoomFactor: (delta) => api.stepZoomFactor(delta),
  setZoomLocked: (locked) => api.setZoomLocked(locked),
  setLensSize: (size) => api.setLensSize(size),
  stepLensSize: (delta) => api.stepLensSize(delta),
  setLensDimensions: (width, height) => api.setLensDimensions(width, height),
  setLensShape: (shape) => api.setLensShape(shape),
  setFreeze: (enabled) => api.setFreeze(enabled),
  setSpotlightEnabled: (enabled) => api.setSpotlightEnabled(enabled),
  setSpotlightShape: (shape) => api.setSpotlightShape(shape),
  startSpotlightBoxSelect: () => api.startSpotlightBoxSelect(),
  unlockSpotlight: () => api.unlockSpotlight(),
  setSpotlightRadius: (radius) => api.setSpotlightRadius(radius),
  setSpotlightOpacity: (opacity) => api.setSpotlightOpacity(opacity),
  setSpotlightFeather: (feather) => api.setSpotlightFeather(feather),
  setLiveShareMode: (mode) => api.setLiveShareMode(mode),
  setRegionAspect: (aspect) => api.setRegionAspect(aspect),
  setRegionPresetSize: (width, height) => api.setRegionPresetSize(width, height),
  refreshWindowList: () => api.refreshWindowList(),
  bindWindow: (hwndRaw) => api.bindWindow(hwndRaw),
  sendLiveOutputToBottom: () => api.sendLiveOutputToBottom(),
  resetLiveOutputPosition: () => api.resetLiveOutputPosition(),
  takeScreenshot: () => api.takeScreenshot(),
  openScreenshotFolder: () => api.openScreenshotFolder(),
  setHotkey: (action, combo) => api.setHotkey(action, combo),
  resetHotkeys: () => api.resetHotkeys(),
  setLaunchAtStartup: (enabled) => api.setLaunchAtStartup(enabled),
  resetAllConfig: () => api.resetAllConfig(),
  resetToolbarPosition: () => api.resetToolbarPosition(),
  openConfigFolder: () => api.openConfigFolder(),
  checkPlatformPermissions: () => api.checkPlatformPermissions(),
  openPermissionSettings: (kind) => api.openPermissionSettings(kind),
  openSettings: () => api.openSettingsWindow(),
  closeSettings: () => api.closeSettingsWindow(),
}));
