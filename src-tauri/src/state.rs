use crate::config::settings::{query_launch_at_startup, AppConfig, ConfigSaver};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Custom Win32 message posted to the overlay window to drain pending commands.
#[cfg(target_os = "windows")]
pub const WM_APP_CMD: u32 = WM_APP + 1;
/// Custom Win32 message posted from the conditional mouse wheel hook when Ctrl+Wheel adjusts zoom/spotlight.
#[cfg(target_os = "windows")]
pub const WM_APP_WHEEL_ADJUST: u32 = WM_APP + 2;
/// Custom Win32 message posted when the capture region frame is dragged or resized.
#[cfg(target_os = "windows")]
pub const WM_APP_REGION_CHANGED: u32 = WM_APP + 3;
/// Custom Win32 message posted when the user closes the LiveOutputWindow directly.
#[cfg(target_os = "windows")]
pub const WM_APP_LIVE_OUTPUT_CLOSED: u32 = WM_APP + 4;
/// Custom Win32 message posted when the fixed magnifier interaction proxy updates hover/drag state.
#[cfg(target_os = "windows")]
pub const WM_APP_LENS_INTERACT: u32 = WM_APP + 5;
/// Custom Win32 message posted by a second launched instance to reveal the existing instance's UI.
#[cfg(target_os = "windows")]
pub const WM_APP_SHOW_EXISTING: u32 = WM_APP + 6;

pub fn current_platform() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "windows"
    }
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        "linux"
    }
}

pub fn current_display_server() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "win32"
    }
    #[cfg(target_os = "macos")]
    {
        "quartz"
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if std::env::var("WAYLAND_DISPLAY")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
            || std::env::var("XDG_SESSION_TYPE")
                .map(|v| v.eq_ignore_ascii_case("wayland"))
                .unwrap_or(false)
        {
            "wayland"
        } else if std::env::var("DISPLAY")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
        {
            "x11"
        } else {
            "unknown"
        }
    }
}

pub fn default_platform_permissions() -> (bool, bool, Option<String>) {
    #[cfg(target_os = "windows")]
    {
        (true, true, None)
    }
    #[cfg(target_os = "macos")]
    {
        (false, false, None)
    }
    #[cfg(target_os = "linux")]
    {
        if current_display_server() == "wayland" {
            let info = crate::engine::linux::wayland::current_wayland_info();
            (true, true, Some(info.notice))
        } else {
            (true, true, None)
        }
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "linux")))]
    {
        (true, true, None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoomMode {
    Off,
    LocalLens,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoomCaptureMode {
    LiveDxgi,
    ObsSnapshot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveShareMode {
    Off,
    Region,
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionAspectPreset {
    Free,
    Landscape16x9,
    Portrait9x16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BindableWindowInfo {
    pub hwnd_raw: isize,
    pub title: String,
    pub process_name: String,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LensShape {
    Circle,
    RoundedRect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpotlightShape {
    Circle,
    Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Pointer,
    Pen,
    Highlighter,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Eraser,
    Laser,
    Number,
}

impl ToolKind {
    /// Returns true if selecting this tool should enter drawing mode.
    pub fn is_drawing_tool(self) -> bool {
        !matches!(self, ToolKind::Pointer)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorRgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Default for ColorRgba {
    fn default() -> Self {
        Self {
            r: 0.937,
            g: 0.267,
            b: 0.267,
            a: 1.0,
        }
    }
}

/// Parses `#RRGGBB` or `#RRGGBBAA` hex color string into normalized RGBA floats.
pub fn parse_hex_color(hex: &str) -> ColorRgba {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() == 6 || trimmed.len() == 8 {
        let r = u8::from_str_radix(&trimmed[0..2], 16);
        let g = u8::from_str_radix(&trimmed[2..4], 16);
        let b = u8::from_str_radix(&trimmed[4..6], 16);
        let a = if trimmed.len() == 8 {
            u8::from_str_radix(&trimmed[6..8], 16)
        } else {
            Ok(255)
        };
        if let (Ok(r), Ok(g), Ok(b), Ok(a)) = (r, g, b, a) {
            return ColorRgba {
                r: r as f32 / 255.0,
                g: g as f32 / 255.0,
                b: b as f32 / 255.0,
                a: a as f32 / 255.0,
            };
        }
    }
    ColorRgba::default()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: usize,
    pub handle_raw: isize,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub dpi_scale: f32,
    pub is_primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiStateSnapshot {
    pub drawing_mode: bool,
    pub active_tool: ToolKind,
    pub color_hex: String,
    pub stroke_width: f32,
    pub highlighter_width: f32,
    pub hide_toolbar_from_capture: bool,
    pub auto_clear_on_click_through: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub annotation_count: usize,
    pub monitors: Vec<MonitorInfo>,
    pub active_monitor_id: usize,
    pub toolbar_visible: bool,
    pub toolbar_collapsed: bool,
    pub orientation: String,
    pub theme: String,
    // M2: Zoom / Freeze / Spotlight state
    pub zoom_mode: ZoomMode,
    pub zoom_capture_mode: ZoomCaptureMode,
    pub zoom_factor: f32,
    pub zoom_locked: bool,
    pub lens_size: f32,
    pub lens_width: f32,
    pub lens_height: f32,
    pub lens_shape: LensShape,
    pub freeze_enabled: bool,
    pub spotlight_enabled: bool,
    pub spotlight_shape: SpotlightShape,
    pub spotlight_locked: bool,
    pub spotlight_selecting: bool,
    pub spotlight_radius: f32,
    pub spotlight_opacity: f32,
    pub spotlight_feather: f32,
    // M3: Live Share Output (Region / Window) & Screenshot
    pub live_share_mode: LiveShareMode,
    pub region_aspect: RegionAspectPreset,
    pub region_rect: RegionRect,
    pub bound_window_hwnd: isize,
    pub bound_window_title: String,
    pub available_windows: Vec<BindableWindowInfo>,
    pub last_screenshot_path: Option<String>,
    pub last_screenshot_at: u64,
    // M4: Palette, Startup & Custom Hotkeys
    pub palette: Vec<String>,
    pub launch_at_startup: bool,
    pub hotkeys: BTreeMap<String, String>,
    pub hotkey_conflicts: BTreeMap<String, String>,
    pub hotkey_error: Option<String>,
    // Cross-platform metadata & permission states
    pub platform: String,
    pub display_server: String,
    pub screen_recording_granted: bool,
    pub accessibility_granted: bool,
    pub platform_notice: Option<String>,
}

impl Default for UiStateSnapshot {
    fn default() -> Self {
        let (screen_recording_granted, accessibility_granted, platform_notice) =
            default_platform_permissions();
        Self {
            drawing_mode: false,
            active_tool: ToolKind::Pen,
            color_hex: "#EF4444".to_string(),
            stroke_width: 4.0,
            highlighter_width: 18.0,
            hide_toolbar_from_capture: true,
            auto_clear_on_click_through: false,
            can_undo: false,
            can_redo: false,
            annotation_count: 0,
            monitors: Vec::new(),
            active_monitor_id: 0,
            toolbar_visible: true,
            toolbar_collapsed: false,
            orientation: "horizontal".to_string(),
            theme: "dark".to_string(),
            zoom_mode: ZoomMode::Off,
            zoom_capture_mode: ZoomCaptureMode::LiveDxgi,
            zoom_factor: 2.5,
            zoom_locked: false,
            lens_size: 380.0,
            lens_width: 480.0,
            lens_height: 320.0,
            lens_shape: LensShape::RoundedRect,
            freeze_enabled: false,
            spotlight_enabled: false,
            spotlight_shape: SpotlightShape::Circle,
            spotlight_locked: false,
            spotlight_selecting: false,
            spotlight_radius: 160.0,
            spotlight_opacity: 0.68,
            spotlight_feather: 48.0,
            live_share_mode: LiveShareMode::Off,
            region_aspect: RegionAspectPreset::Landscape16x9,
            region_rect: RegionRect {
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
            },
            bound_window_hwnd: 0,
            bound_window_title: String::new(),
            available_windows: Vec::new(),
            last_screenshot_path: None,
            last_screenshot_at: 0,
            palette: crate::config::settings::default_palette(),
            launch_at_startup: false,
            hotkeys: crate::engine::hotkey::default_hotkey_map(),
            hotkey_conflicts: BTreeMap::new(),
            hotkey_error: None,
            platform: current_platform().to_string(),
            display_server: current_display_server().to_string(),
            screen_recording_granted,
            accessibility_granted,
            platform_notice,
        }
    }
}

#[derive(Debug, Clone)]
pub enum EngineCommand {
    SetDrawingMode(bool),
    SetTool(ToolKind),
    SetColor(String),
    SetStrokeWidth(f32),
    SetHighlighterWidth(f32),
    SetPaletteColor(usize, String),
    ResetPalette,
    SetAutoClear(bool),
    Undo,
    Redo,
    Clear,
    SelectMonitor(usize),
    RefreshMonitors,
    SetZoomMode(ZoomMode),
    SetZoomCaptureMode(ZoomCaptureMode),
    RefreshZoomSnapshot,
    SetZoomFactor(f32),
    StepZoomFactor(f32),
    SetZoomLocked(bool),
    SetLensSize(f32),
    StepLensSize(f32),
    SetLensDimensions(f32, f32),
    SetLensShape(LensShape),
    SetFreeze(bool),
    SetSpotlightEnabled(bool),
    SetSpotlightShape(SpotlightShape),
    StartSpotlightBoxSelect,
    UnlockSpotlight,
    SetSpotlightRadius(f32),
    SetSpotlightOpacity(f32),
    SetSpotlightFeather(f32),
    SetLiveShareMode(LiveShareMode),
    SetRegionAspect(RegionAspectPreset),
    SetRegionPresetSize(i32, i32),
    RefreshWindowList,
    BindWindow(isize),
    SendLiveOutputToBottom,
    ResetLiveOutputPosition,
    TakeScreenshot,
    SetHotkey(String, String),
    ResetHotkeys,
    SetLaunchAtStartup(bool),
    ResetAllConfig,
    PrepareForSettings,
    Shutdown,
}

pub struct SharedAppState {
    pub ui: RwLock<UiStateSnapshot>,
    pub config: RwLock<AppConfig>,
    config_saver: ConfigSaver,
    cmd_tx: RwLock<Option<Sender<EngineCommand>>>,
    waker: RwLock<Option<Arc<dyn Fn() + Send + Sync>>>,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    overlay_hwnd: AtomicIsize,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    toolbar_hwnd: AtomicIsize,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    settings_hwnd: AtomicIsize,
    suppress_pos_until_ms: AtomicU64,
}

impl SharedAppState {
    pub fn new() -> Self {
        let mut cfg = AppConfig::load_or_default();
        cfg.launch_at_startup = query_launch_at_startup();

        let mut ui = UiStateSnapshot {
            color_hex: cfg.color_hex.clone(),
            stroke_width: cfg.stroke_width,
            highlighter_width: cfg.highlighter_width,
            palette: cfg.palette.clone(),
            hide_toolbar_from_capture: cfg.hide_toolbar_from_capture,
            auto_clear_on_click_through: cfg.auto_clear_on_click_through,
            toolbar_collapsed: cfg.toolbar_collapsed,
            orientation: cfg.orientation.clone(),
            theme: cfg.theme.clone(),
            zoom_capture_mode: cfg.zoom_capture_mode,
            zoom_factor: cfg.zoom_factor,
            lens_size: cfg.lens_size,
            lens_width: cfg.lens_width,
            lens_height: cfg.lens_height,
            lens_shape: cfg.lens_shape,
            spotlight_shape: cfg.spotlight_shape,
            spotlight_radius: cfg.spotlight_radius,
            spotlight_opacity: cfg.spotlight_opacity,
            spotlight_feather: cfg.spotlight_feather,
            region_aspect: cfg.region_aspect,
            launch_at_startup: cfg.launch_at_startup,
            hotkeys: cfg.hotkeys.clone(),
            ..Default::default()
        };
        if let Some(rect) = cfg.last_region_rect {
            ui.region_rect = rect;
        }

        Self {
            ui: RwLock::new(ui),
            config: RwLock::new(cfg),
            config_saver: ConfigSaver::new(),
            cmd_tx: RwLock::new(None),
            waker: RwLock::new(None),
            overlay_hwnd: AtomicIsize::new(0),
            toolbar_hwnd: AtomicIsize::new(0),
            settings_hwnd: AtomicIsize::new(0),
            suppress_pos_until_ms: AtomicU64::new(0),
        }
    }

    pub fn attach_engine(&self, tx: Sender<EngineCommand>) {
        *self.cmd_tx.write() = Some(tx);
    }

    pub fn schedule_config_save(&self) {
        let snapshot = self.config.read().clone();
        self.config_saver.schedule(snapshot);
    }

    pub fn flush_config_sync(&self) {
        let snapshot = self.config.read().clone();
        self.config_saver.flush_sync(Some(snapshot));
    }

    #[allow(dead_code)]
    pub fn attach_waker(&self, waker: Arc<dyn Fn() + Send + Sync>) {
        *self.waker.write() = Some(waker);
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn set_overlay_hwnd(&self, hwnd: isize) {
        self.overlay_hwnd.store(hwnd, Ordering::SeqCst);
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn set_toolbar_hwnd(&self, hwnd: isize) {
        self.toolbar_hwnd.store(hwnd, Ordering::SeqCst);
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn toolbar_hwnd(&self) -> isize {
        self.toolbar_hwnd.load(Ordering::SeqCst)
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn set_settings_hwnd(&self, hwnd: isize) {
        self.settings_hwnd.store(hwnd, Ordering::SeqCst);
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn settings_hwnd(&self) -> isize {
        self.settings_hwnd.load(Ordering::SeqCst)
    }

    pub fn suppress_pos_save_for_ms(&self, duration_ms: u64) {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        self.suppress_pos_until_ms
            .store(now_ms.saturating_add(duration_ms), Ordering::SeqCst);
    }

    pub fn is_pos_save_suppressed(&self) -> bool {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        now_ms < self.suppress_pos_until_ms.load(Ordering::SeqCst)
    }

    pub fn send_cmd(&self, cmd: EngineCommand) {
        if let Some(tx) = self.cmd_tx.read().as_ref() {
            let _ = tx.send(cmd);
        }
        #[cfg(target_os = "windows")]
        {
            let raw = self.overlay_hwnd.load(Ordering::SeqCst);
            if raw != 0 {
                unsafe {
                    let _ = PostMessageW(HWND(raw as *mut _), WM_APP_CMD, WPARAM(0), LPARAM(0));
                }
            }
        }
        if let Some(waker) = self.waker.read().as_ref() {
            waker();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_colors_and_fallback() {
        let c = parse_hex_color("#3B82F6");
        assert!((c.r - 59.0 / 255.0).abs() < 1e-4);
        assert!((c.g - 130.0 / 255.0).abs() < 1e-4);
        assert!((c.b - 246.0 / 255.0).abs() < 1e-4);
        assert!((c.a - 1.0).abs() < 1e-4);

        let fallback = parse_hex_color("invalid");
        assert_eq!(fallback, ColorRgba::default());
    }
}
