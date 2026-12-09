use crate::engine::hotkey::{default_hotkey_map, HOTKEY_ACTIONS};
use crate::state::{
    LensShape, RegionAspectPreset, RegionRect, SpotlightShape, ZoomCaptureMode,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
#[cfg(target_os = "windows")]
use windows::core::{w, HSTRING};
#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
#[cfg(target_os = "windows")]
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
fn default_lens_width() -> f32 {
    480.0
}
fn default_lens_height() -> f32 {
    320.0
}
fn default_lens_shape() -> LensShape {
    LensShape::RoundedRect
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
    #[serde(default = "default_lens_width")]
    pub lens_width: f32,
    #[serde(default = "default_lens_height")]
    pub lens_height: f32,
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
            lens_width: default_lens_width(),
            lens_height: default_lens_height(),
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
        self.lens_width = self.lens_width.clamp(160.0, 1200.0);
        self.lens_height = self.lens_height.clamp(140.0, 900.0);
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
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(&tmp, json)?;
        if std::fs::rename(&tmp, &path).is_err() {
            std::fs::copy(&tmp, &path)?;
            let _ = std::fs::remove_file(&tmp);
        }
        Ok(())
    }
}

struct ConfigSaverState {
    pending: Option<AppConfig>,
    deadline: Option<Instant>,
    target_seq: u64,
    written_seq: u64,
    shutdown: bool,
}

struct ConfigSaverInner {
    state: Mutex<ConfigSaverState>,
    cv: Condvar,
    debounce: Duration,
}

type ConfigWriter = Arc<dyn Fn(&AppConfig) -> std::io::Result<()> + Send + Sync>;

/// Debounced background configuration writer (~400ms) so UI sliders, wheel adjustments,
/// and region-frame drags never block the render/UI threads on synchronous disk I/O, while
/// guaranteeing a synchronous flush on application shutdown.
pub struct ConfigSaver {
    inner: Arc<ConfigSaverInner>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl ConfigSaver {
    pub fn new() -> Self {
        Self::with_writer(
            Duration::from_millis(400),
            Arc::new(|cfg: &AppConfig| cfg.save()),
        )
    }

    fn with_writer(debounce: Duration, writer: ConfigWriter) -> Self {
        let inner = Arc::new(ConfigSaverInner {
            state: Mutex::new(ConfigSaverState {
                pending: None,
                deadline: None,
                target_seq: 0,
                written_seq: 0,
                shutdown: false,
            }),
            cv: Condvar::new(),
            debounce,
        });

        let worker_inner = inner.clone();
        let worker = std::thread::Builder::new()
            .name("spotink-config-saver".to_string())
            .spawn(move || {
                loop {
                    let item = {
                        let mut st = worker_inner
                            .state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());

                        loop {
                            if st.pending.is_some() {
                                if st.shutdown {
                                    let cfg = st.pending.take();
                                    st.deadline = None;
                                    break cfg.map(|c| (c, st.target_seq));
                                }
                                let now = Instant::now();
                                let deadline = st.deadline.unwrap_or(now);
                                if now >= deadline {
                                    let cfg = st.pending.take();
                                    st.deadline = None;
                                    break cfg.map(|c| (c, st.target_seq));
                                }
                                let (guard, _) = worker_inner
                                    .cv
                                    .wait_timeout(st, deadline.saturating_duration_since(now))
                                    .unwrap_or_else(|e| e.into_inner());
                                st = guard;
                                continue;
                            }

                            if st.shutdown {
                                break None;
                            }

                            st = worker_inner
                                .cv
                                .wait(st)
                                .unwrap_or_else(|e| e.into_inner());
                        }
                    };

                    let Some((cfg, seq)) = item else {
                        break;
                    };

                    let _ = writer(&cfg);

                    let mut st = worker_inner
                        .state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    st.written_seq = st.written_seq.max(seq);
                    worker_inner.cv.notify_all();
                }
            })
            .ok();

        Self { inner, worker }
    }

    pub fn schedule(&self, cfg: AppConfig) {
        let mut st = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.shutdown {
            return;
        }
        st.pending = Some(cfg);
        st.deadline = Some(Instant::now() + self.inner.debounce);
        st.target_seq = st.target_seq.wrapping_add(1);
        self.inner.cv.notify_one();
    }

    pub fn flush_sync(&self, latest: Option<AppConfig>) {
        let target = {
            let mut st = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cfg) = latest {
                st.pending = Some(cfg);
                st.target_seq = st.target_seq.wrapping_add(1);
                st.deadline = Some(Instant::now());
                self.inner.cv.notify_all();
            } else if st.pending.is_some() {
                st.deadline = Some(Instant::now());
                self.inner.cv.notify_all();
            }
            st.target_seq
        };

        let mut st = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        let timeout = Duration::from_secs(2);
        let (guard, _) = self
            .inner
            .cv
            .wait_timeout_while(st, timeout, |s| s.written_seq < target && !s.shutdown)
            .unwrap_or_else(|e| e.into_inner());
        st = guard;
        drop(st);
    }
}

impl Default for ConfigSaver {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ConfigSaver {
    fn drop(&mut self) {
        if let Ok(mut st) = self.inner.state.lock() {
            st.shutdown = true;
            if st.pending.is_some() {
                st.deadline = Some(Instant::now());
            }
            self.inner.cv.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

pub fn config_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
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

    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("SpotInk");
            }
        }
        std::env::temp_dir().join("SpotInk")
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("spotink");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home).join(".config").join("spotink");
            }
        }
        std::env::temp_dir().join("spotink")
    }
}

pub fn config_file_path() -> PathBuf {
    config_dir().join("config.json")
}

/// Returns the user's screenshot output directory across Windows, macOS, and Linux.
pub fn screenshot_output_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            if !profile.trim().is_empty() {
                return PathBuf::from(profile).join("Pictures").join("SpotInk");
            }
        }
        std::env::temp_dir().join("SpotInk")
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home).join("Pictures").join("SpotInk");
            }
        }
        std::env::temp_dir().join("SpotInk")
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(pics) = std::env::var("XDG_PICTURES_DIR") {
            if !pics.trim().is_empty() {
                return PathBuf::from(pics).join("SpotInk");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home).join("Pictures").join("SpotInk");
            }
        }
        std::env::temp_dir().join("SpotInk")
    }
}

/// Opens a directory in the platform's default file manager (`explorer.exe`, `open`, or `xdg-open`).
pub fn open_folder_in_file_manager(dir: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(dir).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}

#[allow(dead_code)]
pub fn build_macos_launch_agent_plist(exe_path: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.bytemvp.spotink</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
"#,
        exe_path
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    )
}

#[allow(dead_code)]
pub fn build_linux_autostart_desktop(exe_path: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=SpotInk\nComment=Screen annotation, GPU zoom, and live-streaming overlay\nExec=\"{}\"\nIcon=spotink\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        exe_path.replace('"', "\\\"")
    )
}

#[cfg(target_os = "macos")]
fn macos_launch_agent_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join("com.bytemvp.spotink.plist")
}

#[cfg(all(unix, not(target_os = "macos")))]
fn linux_autostart_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("autostart").join("spotink.desktop");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home)
        .join(".config")
        .join("autostart")
        .join("spotink.desktop")
}

/// Enables or disables launch-at-startup across Windows, macOS, and Linux.
pub fn apply_launch_at_startup(enabled: bool) -> bool {
    #[cfg(target_os = "windows")]
    {
        apply_windows_startup(enabled)
    }
    #[cfg(target_os = "macos")]
    {
        let path = macos_launch_agent_path();
        if enabled {
            let Some(exe) = std::env::current_exe()
                .ok()
                .map(|p| p.to_string_lossy().to_string())
            else {
                return false;
            };
            if let Some(parent) = path.parent() {
                if std::fs::create_dir_all(parent).is_err() {
                    return false;
                }
            }
            std::fs::write(&path, build_macos_launch_agent_plist(&exe)).is_ok()
        } else if path.exists() {
            std::fs::remove_file(&path).is_ok()
        } else {
            true
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let path = linux_autostart_path();
        if enabled {
            let Some(exe) = std::env::current_exe()
                .ok()
                .map(|p| p.to_string_lossy().to_string())
            else {
                return false;
            };
            if let Some(parent) = path.parent() {
                if std::fs::create_dir_all(parent).is_err() {
                    return false;
                }
            }
            std::fs::write(&path, build_linux_autostart_desktop(&exe)).is_ok()
        } else if path.exists() {
            std::fs::remove_file(&path).is_ok()
        } else {
            true
        }
    }
}

/// Queries whether launch-at-startup is currently enabled on the current OS.
pub fn query_launch_at_startup() -> bool {
    #[cfg(target_os = "windows")]
    {
        query_windows_startup()
    }
    #[cfg(target_os = "macos")]
    {
        macos_launch_agent_path().exists()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux_autostart_path().exists()
    }
}

#[cfg(target_os = "windows")]
const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
#[cfg(target_os = "windows")]
const STARTUP_VALUE_NAME: &str = "SpotInk";

/// Enables or disables launch-at-startup under HKCU\...\Run for the current user.
#[cfg(target_os = "windows")]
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

#[cfg(target_os = "windows")]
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
        let mut cfg = AppConfig {
            color_hex: "#38BDF8".to_string(),
            stroke_width: 6.0,
            ..Default::default()
        };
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

    #[test]
    fn builds_macos_and_linux_autostart_manifests() {
        let plist = build_macos_launch_agent_plist("/Applications/SpotInk.app/Contents/MacOS/SpotInk");
        assert!(plist.contains("<string>com.bytemvp.spotink</string>"));
        assert!(plist.contains("<string>/Applications/SpotInk.app/Contents/MacOS/SpotInk</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>"));

        let desktop = build_linux_autostart_desktop("/usr/bin/spotink");
        assert!(desktop.contains("[Desktop Entry]"));
        assert!(desktop.contains("Exec=\"/usr/bin/spotink\""));
        assert!(desktop.contains("X-GNOME-Autostart-enabled=true"));
    }

    #[test]
    fn config_saver_coalesces_bursts_and_flushes_latest_state() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let writes = Arc::new(AtomicUsize::new(0));
        let last_width = Arc::new(Mutex::new(0.0f32));
        let writes_cb = writes.clone();
        let last_width_cb = last_width.clone();

        let saver = ConfigSaver::with_writer(
            Duration::from_millis(60),
            Arc::new(move |cfg: &AppConfig| {
                writes_cb.fetch_add(1, Ordering::SeqCst);
                *last_width_cb.lock().unwrap() = cfg.stroke_width;
                Ok(())
            }),
        );

        for i in 1..=20 {
            let cfg = AppConfig {
                stroke_width: i as f32,
                ..Default::default()
            };
            saver.schedule(cfg);
        }

        // Wait until debounced write lands.
        let deadline = Instant::now() + Duration::from_secs(2);
        while writes.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }

        assert_eq!(writes.load(Ordering::SeqCst), 1);
        assert!((*last_width.lock().unwrap() - 20.0).abs() < 1e-4);

        let final_cfg = AppConfig {
            stroke_width: 28.0,
            ..Default::default()
        };
        saver.flush_sync(Some(final_cfg));
        assert_eq!(writes.load(Ordering::SeqCst), 2);
        assert!((*last_width.lock().unwrap() - 28.0).abs() < 1e-4);
    }
}
