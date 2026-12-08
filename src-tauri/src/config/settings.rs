use crate::engine::hotkey::{default_hotkey_map, HOTKEY_ACTIONS};
use crate::state::{
    LensShape, RegionAspectPreset, RegionRect, SpotlightShape, ZoomCaptureMode,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};

pub const DEFAULT_PALETTE: [&str; 6] = [
    "#EF4444", "#F59E0B", "#22C55E", "#38BDF8", "#A855F7", "#FFFFFF",
];

fn default_color_hex() -> String {
    "#EF4444".to_string()
}
fn default_stroke_width() -> f32 {
    4.0
}
fn default_highlighter_width() -> f32 {
    18.0
}
pub fn default_palette() -> Vec<String> {
    DEFAULT_PALETTE.iter().map(|s| (*s).to_string()).collect()
}
fn default_true() -> bool {
    true
}
fn default_orientation() -> String {
    "horizontal".to_string()
}
fn default_theme() -> String {
    "dark".to_string()
}
fn default_zoom_capture_mode() -> ZoomCaptureMode {
    ZoomCaptureMode::LiveDxgi
}
fn default_zoom_factor() -> f32 {
    2.5
}
fn default_lens_size() -> f32 {
    380.0
}
fn default_lens_shape() -> LensShape {
    LensShape::Circle
}
fn default_spotlight_shape() -> SpotlightShape {
    SpotlightShape::Circle
}
fn default_spotlight_radius() -> f32 {
    160.0
}
fn default_spotlight_opacity() -> f32 {
    0.68
}
fn default_spotlight_feather() -> f32 {
    48.0
}
fn default_region_aspect() -> RegionAspectPreset {
    RegionAspectPreset::Landscape16x9
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default = "default_color_hex")]
    pub color_hex: String,
    #[serde(default = "default_stroke_width")]
    pub stroke_width: f32,
    #[serde(default = "default_highlighter_width")]
    pub highlighter_width: f32,
    #[serde(default = "default_palette")]
    pub palette: Vec<String>,
    pub auto_clear_on_click_through: bool,
    #[serde(default = "default_true")]
    pub hide_toolbar_from_capture: bool,
    #[serde(default = "default_orientation")]
    pub orientation: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    pub toolbar_collapsed: bool,
    pub toolbar_position: Option<(i32, i32)>,
    pub preferred_monitor_name: Option<String>,
    #[serde(default = "default_zoom_capture_mode")]
    pub zoom_capture_mode: ZoomCaptureMode,
    #[serde(default = "default_zoom_factor")]
    pub zoom_factor: f32,
    #[serde(default = "default_lens_size")]
    pub lens_size: f32,
    #[serde(default = "default_lens_shape")]
    pub lens_shape: LensShape,
    #[serde(default = "default_spotlight_shape")]
    pub spotlight_shape: SpotlightShape,
    #[serde(default = "default_spotlight_radius")]
    pub spotlight_radius: f32,
    #[serde(default = "default_spotlight_opacity")]
    pub spotlight_opacity: f32,
    #[serde(default = "default_spotlight_feather")]
    pub spotlight_feather: f32,
    #[serde(default = "default_region_aspect")]
    pub region_aspect: RegionAspectPreset,
    pub last_region_rect: Option<RegionRect>,
    pub launch_at_startup: bool,
    #[serde(default = "default_hotkey_map")]
    pub hotkeys: BTreeMap<String, String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            color_hex: default_color_hex(),
            stroke_width: default_stroke_width(),
            highlighter_width: default_highlighter_width(),
            palette: default_palette(),
            auto_clear_on_click_through: false,
            hide_toolbar_from_capture: true,
            orientation: default_orientation(),
            theme: default_theme(),
            toolbar_collapsed: false,
            toolbar_position: None,
            preferred_monitor_name: None,
            zoom_capture_mode: default_zoom_capture_mode(),
            zoom_factor: default_zoom_factor(),
            lens_size: default_lens_size(),
            lens_shape: default_lens_shape(),
            spotlight_shape: default_spotlight_shape(),
            spotlight_radius: default_spotlight_radius(),
            spotlight_opacity: default_spotlight_opacity(),
            spotlight_feather: default_spotlight_feather(),
            region_aspect: default_region_aspect(),
            last_region_rect: None,
            launch_at_startup: false,
            hotkeys: default_hotkey_map(),
        }
    }
}

impl AppConfig {
    pub fn normalize(&mut self) {
        self.stroke_width = self.stroke_width.clamp(1.0, 32.0);
        self.highlighter_width = self.highlighter_width.clamp(8.0, 48.0);
        self.zoom_factor = self.zoom_factor.clamp(1.25, 6.0);
        self.lens_size = self.lens_size.clamp(160.0, 900.0);
        self.spotlight_radius = self.spotlight_radius.clamp(50.0, 520.0);
        self.spotlight_opacity = self.spotlight_opacity.clamp(0.15, 0.95);
        self.spotlight_feather = self.spotlight_feather.clamp(0.0, 120.0);
        if self.orientation != "vertical" {
            self.orientation = "horizontal".to_string();
        }
        if self.theme != "light" {
            self.theme = "dark".to_string();
        }
        if self.palette.len() != 6 {
            let mut next = default_palette();
            for (i, slot) in next.iter_mut().enumerate() {
                if let Some(c) = self.palette.get(i) {
                    if !c.trim().is_empty() {
                        *slot = c.clone();
                    }
                }
            }
            self.palette = next;
        }
        for meta in HOTKEY_ACTIONS {
            self.hotkeys
                .entry(meta.action.to_string())
                .or_insert_with(|| meta.default_combo.to_string());
        }
    }

    pub fn load_or_default() -> Self {
        let path = config_file_path();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&raw) {
                cfg.normalize();
                return cfg;
            }
        }
        let mut cfg = Self::default();
        cfg.normalize();
        cfg
    }

    pub fn save(&self) -> std::io::Result<()> {
        let dir = config_dir();
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("config.json");
        let tmp = dir.join("config.json.tmp");
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        std::fs::write(&tmp, json)?;
        if std::fs::rename(&tmp, &path).is_err() {
            std::fs::copy(&tmp, &path)?;
            let _ = std::fs::remove_file(&tmp);
        }
        Ok(())
    }
}

pub fn config_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            return PathBuf::from(appdata).join("SpotInk");
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        if !profile.trim().is_empty() {
            return PathBuf::from(profile).join(".spotink");
        }
    }
    std::env::temp_dir().join("SpotInk")
}

pub fn config_file_path() -> PathBuf {
    config_dir().join("config.json")
}

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const STARTUP_VALUE_NAME: &str = "SpotInk";

/// Enables or disables launch-at-startup under HKCU\...\Run for the current user.
pub fn apply_windows_startup(enabled: bool) -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_SUBKEY),
            0,
            KEY_WRITE,
            &mut hkey,
        );
        if status != ERROR_SUCCESS {
            return false;
        }

        let ok = if enabled {
            let exe_path = std::env::current_exe()
                .ok()
                .map(|p| format!("\"{}\"", p.to_string_lossy()))
                .unwrap_or_default();
            if exe_path.is_empty() {
                false
            } else {
                let mut wide: Vec<u16> = HSTRING::from(&exe_path).as_wide().to_vec();
                wide.push(0);
                let bytes =
                    std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2);
                RegSetValueExW(
                    hkey,
                    &HSTRING::from(STARTUP_VALUE_NAME),
                    0,
                    REG_SZ,
                    Some(bytes),
                ) == ERROR_SUCCESS
            }
        } else {
            let del = RegDeleteValueW(hkey, w!("SpotInk"));
            del == ERROR_SUCCESS || del == ERROR_FILE_NOT_FOUND
        };

        let _ = RegCloseKey(hkey);
        ok
    }
}

pub fn query_windows_startup() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_SUBKEY),
            0,
            KEY_READ,
            &mut hkey,
        );
        if status != ERROR_SUCCESS {
            return false;
        }
        let exists = RegQueryValueExW(
            hkey,
            w!("SpotInk"),
            None,
            None,
            None,
            None,
        ) == ERROR_SUCCESS;
        let _ = RegCloseKey(hkey);
        exists
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trip_and_partial_deserialization_preserve_defaults() {
        let mut cfg = AppConfig::default();
        cfg.color_hex = "#38BDF8".to_string();
        cfg.stroke_width = 6.0;
        cfg.palette[0] = "#FF00AA".to_string();
        cfg.hotkeys
            .insert("screenshot".to_string(), "Ctrl+Alt+S".to_string());

        let json = serde_json::to_string(&cfg).expect("serialize");
        let parsed: AppConfig = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed, cfg);

        // Partial legacy JSON with missing fields falls back cleanly to defaults
        let partial = r##"{"color_hex":"#22C55E","zoom_factor":3.5}"##;
        let mut partial_cfg: AppConfig = serde_json::from_str(partial).expect("partial json");
        partial_cfg.normalize();
        assert_eq!(partial_cfg.color_hex, "#22C55E");
        assert!((partial_cfg.zoom_factor - 3.5).abs() < 1e-4);
        assert_eq!(partial_cfg.palette.len(), 6);
        assert_eq!(partial_cfg.theme, "dark");
        assert_eq!(partial_cfg.hotkeys.get("toggle_draw").map(String::as_str), Some("Ctrl+Shift+D"));

        partial_cfg.theme = "light".to_string();
        partial_cfg.normalize();
        assert_eq!(partial_cfg.theme, "light");

        partial_cfg.theme = "unknown".to_string();
        partial_cfg.normalize();
        assert_eq!(partial_cfg.theme, "dark");
    }
}
