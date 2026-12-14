mod config;
mod engine;
mod single_instance;
mod state;

use crate::config::settings::{config_dir, open_folder_in_file_manager, screenshot_output_dir};
#[cfg(target_os = "windows")]
use crate::engine::windows::{
    apply_native_window_icon, apply_toolbar_no_activate, apply_window_titlebar_theme,
    set_window_exclude_from_capture,
};
use crate::state::{
    EngineCommand, LensShape, LiveShareMode, MonitorInfo, RegionAspectPreset, SharedAppState,
    SpotlightShape, ToolKind, UiStateSnapshot, ZoomCaptureMode, ZoomMode,
};
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewWindow, WindowEvent};
#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{HWND, RECT};
#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, SetWindowPos, HWND_NOTOPMOST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER,
};

fn apply_toolbar_capture_exclusion(win: &WebviewWindow, exclude: bool) {
    #[cfg(target_os = "windows")]
    {
        if let Ok(hwnd) = win.hwnd() {
            set_window_exclude_from_capture(HWND(hwnd.0 as *mut _), exclude);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = win.set_content_protected(exclude);
    }
}

#[cfg_attr(not(target_os = "windows"), allow(unused_variables))]
fn apply_toolbar_native_setup(win: &WebviewWindow, shared: &Arc<SharedAppState>, exclude: bool) {
    #[cfg(target_os = "windows")]
    {
        if let Ok(hwnd) = win.hwnd() {
            let raw = HWND(hwnd.0 as *mut _);
            shared.set_toolbar_hwnd(hwnd.0 as isize);
            apply_native_window_icon(raw);
            apply_toolbar_no_activate(raw);
            set_window_exclude_from_capture(raw, exclude);
        }
    }
    #[cfg(target_os = "macos")]
    {
        crate::engine::macos::configure_toolbar_window(win);
        let _ = win.set_content_protected(exclude);
    }
}

fn apply_settings_native_theme(win: &WebviewWindow, is_dark: bool) {
    #[cfg(target_os = "windows")]
    {
        if let Ok(hwnd) = win.hwnd() {
            apply_window_titlebar_theme(HWND(hwnd.0 as *mut _), is_dark);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = win.set_theme(Some(if is_dark {
            tauri::Theme::Dark
        } else {
            tauri::Theme::Light
        }));
    }
}

/// Applies the settings window's always-on-top state. On Windows a `false`
/// value also forces `HWND_NOTOPMOST` so the window reliably leaves the
/// topmost band (Tauri's setter is not always enough after a topmost enforce).
fn apply_settings_always_on_top(win: &WebviewWindow, pinned: bool) {
    let _ = win.set_always_on_top(pinned);
    #[cfg(target_os = "windows")]
    if !pinned {
        if let Ok(hwnd) = win.hwnd() {
            unsafe {
                let _ = SetWindowPos(
                    HWND(hwnd.0 as *mut _),
                    HWND_NOTOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn register_settings_hwnd(win: &WebviewWindow, shared: &Arc<SharedAppState>) {
    if let Ok(hwnd) = win.hwnd() {
        shared.set_settings_hwnd(hwnd.0 as isize);
        apply_native_window_icon(HWND(hwnd.0 as *mut _));
    }
}

#[tauri::command]
fn get_state(state: State<'_, Arc<SharedAppState>>) -> UiStateSnapshot {
    state.ui.read().clone()
}

#[tauri::command]
fn set_drawing_mode(state: State<'_, Arc<SharedAppState>>, enabled: bool) {
    state.send_cmd(EngineCommand::SetDrawingMode(enabled));
}

#[tauri::command]
fn set_tool(state: State<'_, Arc<SharedAppState>>, tool: ToolKind) {
    state.send_cmd(EngineCommand::SetTool(tool));
}

#[tauri::command]
fn set_color(state: State<'_, Arc<SharedAppState>>, color_hex: String) {
    state.send_cmd(EngineCommand::SetColor(color_hex));
}

#[tauri::command]
fn set_stroke_width(state: State<'_, Arc<SharedAppState>>, width: f32) {
    state.send_cmd(EngineCommand::SetStrokeWidth(width));
}

#[tauri::command]
fn set_highlighter_width(state: State<'_, Arc<SharedAppState>>, width: f32) {
    state.send_cmd(EngineCommand::SetHighlighterWidth(width));
}

#[tauri::command]
fn set_palette_color(state: State<'_, Arc<SharedAppState>>, index: usize, color_hex: String) {
    state.send_cmd(EngineCommand::SetPaletteColor(index, color_hex));
}

#[tauri::command]
fn reset_palette(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::ResetPalette);
}

#[tauri::command]
fn set_auto_clear_on_click_through(state: State<'_, Arc<SharedAppState>>, enabled: bool) {
    state.send_cmd(EngineCommand::SetAutoClear(enabled));
}

#[tauri::command]
fn set_hide_toolbar_from_capture(
    app: AppHandle,
    state: State<'_, Arc<SharedAppState>>,
    exclude: bool,
) {
    if let Some(win) = app.get_webview_window("toolbar") {
        apply_toolbar_capture_exclusion(&win, exclude);
    }
    state.ui.write().hide_toolbar_from_capture = exclude;
    state.config.write().hide_toolbar_from_capture = exclude;
    state.schedule_config_save();
    let snapshot = state.ui.read().clone();
    let _ = app.emit("state-changed", snapshot);
}

#[tauri::command]
fn set_settings_always_on_top(
    app: AppHandle,
    state: State<'_, Arc<SharedAppState>>,
    pinned: bool,
) {
    state.ui.write().settings_always_on_top = pinned;
    state.config.write().settings_always_on_top = pinned;
    state.schedule_config_save();
    if let Some(win) = app.get_webview_window("settings") {
        apply_settings_always_on_top(&win, pinned);
    }
    let snapshot = state.ui.read().clone();
    let _ = app.emit("state-changed", snapshot);
}

#[tauri::command]
fn set_toolbar_collapsed(app: AppHandle, state: State<'_, Arc<SharedAppState>>, collapsed: bool) {
    state.ui.write().toolbar_collapsed = collapsed;
    state.config.write().toolbar_collapsed = collapsed;
    state.schedule_config_save();
    let snapshot = state.ui.read().clone();
    let _ = app.emit("state-changed", snapshot);
}

#[tauri::command]
fn set_toolbar_orientation(
    app: AppHandle,
    state: State<'_, Arc<SharedAppState>>,
    orientation: String,
) {
    let next = if orientation == "vertical" {
        "vertical".to_string()
    } else {
        "horizontal".to_string()
    };
    state.ui.write().orientation = next.clone();
    state.config.write().orientation = next;
    state.schedule_config_save();
    let snapshot = state.ui.read().clone();
    let _ = app.emit("state-changed", snapshot);
}

#[tauri::command]
fn set_theme(app: AppHandle, state: State<'_, Arc<SharedAppState>>, theme: String) {
    let next = if theme == "light" {
        "light".to_string()
    } else {
        "dark".to_string()
    };
    let is_dark = next != "light";
    state.ui.write().theme = next.clone();
    state.config.write().theme = next;
    state.schedule_config_save();
    if let Some(win) = app.get_webview_window("settings") {
        apply_settings_native_theme(&win, is_dark);
    }
    let snapshot = state.ui.read().clone();
    let _ = app.emit("state-changed", snapshot);
}

#[tauri::command]
fn undo(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::Undo);
}

#[tauri::command]
fn redo(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::Redo);
}

#[tauri::command]
fn clear_annotations(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::Clear);
}

#[tauri::command]
fn select_monitor(state: State<'_, Arc<SharedAppState>>, monitor_id: usize) {
    state.send_cmd(EngineCommand::SelectMonitor(monitor_id));
}

#[tauri::command]
fn refresh_monitors(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::RefreshMonitors);
}

#[tauri::command]
fn set_zoom_mode(state: State<'_, Arc<SharedAppState>>, mode: ZoomMode) {
    state.send_cmd(EngineCommand::SetZoomMode(mode));
}

#[tauri::command]
fn set_zoom_capture_mode(state: State<'_, Arc<SharedAppState>>, mode: ZoomCaptureMode) {
    state.send_cmd(EngineCommand::SetZoomCaptureMode(mode));
}

#[tauri::command]
fn refresh_zoom_snapshot(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::RefreshZoomSnapshot);
}

#[tauri::command]
fn set_zoom_factor(state: State<'_, Arc<SharedAppState>>, factor: f32) {
    state.send_cmd(EngineCommand::SetZoomFactor(factor));
}

#[tauri::command]
fn step_zoom_factor(state: State<'_, Arc<SharedAppState>>, delta: f32) {
    state.send_cmd(EngineCommand::StepZoomFactor(delta));
}

#[tauri::command]
fn set_zoom_locked(state: State<'_, Arc<SharedAppState>>, locked: bool) {
    state.send_cmd(EngineCommand::SetZoomLocked(locked));
}

#[tauri::command]
fn set_lens_size(state: State<'_, Arc<SharedAppState>>, size: f32) {
    state.send_cmd(EngineCommand::SetLensSize(size));
}

#[tauri::command]
fn step_lens_size(state: State<'_, Arc<SharedAppState>>, delta: f32) {
    state.send_cmd(EngineCommand::StepLensSize(delta));
}

#[tauri::command]
fn set_lens_dimensions(state: State<'_, Arc<SharedAppState>>, width: f32, height: f32) {
    state.send_cmd(EngineCommand::SetLensDimensions(width, height));
}

#[derive(serde::Serialize)]
struct ToolbarBoundsResult {
    flip_vertical: bool,
    flip_horizontal: bool,
}

#[tauri::command]
fn resize_toolbar_anchored(
    app: AppHandle,
    state: State<'_, Arc<SharedAppState>>,
    width: f64,
    height: f64,
    shift_x: f64,
    shift_y: f64,
) -> ToolbarBoundsResult {
    let mut result = ToolbarBoundsResult {
        flip_vertical: false,
        flip_horizontal: false,
    };
    let Some(win) = app.get_webview_window("toolbar") else {
        return result;
    };
    let scale = win.scale_factor().unwrap_or(1.0).max(0.5);
    let phys_w = (width * scale).round().max(36.0) as i32;
    let phys_h = (height * scale).round().max(32.0) as i32;

    #[cfg(target_os = "windows")]
    let (cur_x, cur_y, cur_w, cur_h) = {
        let mut got = None;
        if let Ok(hwnd) = win.hwnd() {
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(HWND(hwnd.0 as *mut _), &mut rc) }.is_ok() {
                got = Some((rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top));
            }
        }
        got.unwrap_or_else(|| {
            let p = win.outer_position().unwrap_or(PhysicalPosition::new(180, 18));
            let s = win.outer_size().unwrap_or(PhysicalSize::new(460, 56));
            (p.x, p.y, s.width as i32, s.height as i32)
        })
    };

    #[cfg(not(target_os = "windows"))]
    let (cur_x, cur_y, cur_w, cur_h) = {
        let p = win.outer_position().unwrap_or(PhysicalPosition::new(180, 18));
        let s = win.outer_size().unwrap_or(PhysicalSize::new(460, 56));
        (p.x, p.y, s.width as i32, s.height as i32)
    };

    let mut target_x = cur_x + (shift_x * scale).round() as i32;
    let mut target_y = cur_y + (shift_y * scale).round() as i32;

    let monitors = state.ui.read().monitors.clone();
    let probe_x = cur_x + 24;
    let probe_y = cur_y + 24;
    let mon = monitors
        .iter()
        .find(|m| {
            probe_x >= m.x
                && probe_x <= m.x + m.width
                && probe_y >= m.y
                && probe_y <= m.y + m.height
        })
        .or_else(|| monitors.iter().find(|m| m.is_primary))
        .or_else(|| monitors.first());

    if let Some(m) = mon {
        let min_x = m.x + 6;
        let min_y = m.y + 6;
        let max_x = (m.x + m.width - phys_w - 6).max(min_x);
        let max_y = (m.y + m.height - phys_h - 6).max(min_y);
        target_x = target_x.clamp(min_x, max_x);
        target_y = target_y.clamp(min_y, max_y);

        let center_y = target_y + phys_h / 2;
        let center_x = target_x + phys_w / 2;
        result.flip_vertical = center_y > m.y + (m.height * 3) / 4;
        result.flip_horizontal = center_x > m.x + (m.width * 3) / 4;
    }

    let moved = target_x != cur_x || target_y != cur_y;
    let resized = phys_w != cur_w || phys_h != cur_h;
    if !moved && !resized {
        return result;
    }

    if moved {
        state.suppress_pos_save_for_ms(180);
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(hwnd) = win.hwnd() {
            let mut flags = SWP_NOACTIVATE | SWP_NOZORDER;
            if !moved {
                flags |= SWP_NOMOVE;
            }
            unsafe {
                let _ = SetWindowPos(
                    HWND(hwnd.0 as *mut _),
                    HWND::default(),
                    target_x,
                    target_y,
                    phys_w,
                    phys_h,
                    flags,
                );
            }
            return result;
        }
    }

    if moved {
        let _ = win.set_position(PhysicalPosition::new(target_x, target_y));
    }
    if resized {
        let _ = win.set_size(PhysicalSize::new(phys_w as u32, phys_h as u32));
    }
    result
}

#[tauri::command]
fn set_lens_shape(state: State<'_, Arc<SharedAppState>>, shape: LensShape) {
    state.send_cmd(EngineCommand::SetLensShape(shape));
}

#[tauri::command]
fn set_freeze(state: State<'_, Arc<SharedAppState>>, enabled: bool) {
    state.send_cmd(EngineCommand::SetFreeze(enabled));
}

#[tauri::command]
fn set_spotlight_enabled(state: State<'_, Arc<SharedAppState>>, enabled: bool) {
    state.send_cmd(EngineCommand::SetSpotlightEnabled(enabled));
}

#[tauri::command]
fn set_spotlight_shape(state: State<'_, Arc<SharedAppState>>, shape: SpotlightShape) {
    state.send_cmd(EngineCommand::SetSpotlightShape(shape));
}

#[tauri::command]
fn start_spotlight_box_select(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::StartSpotlightBoxSelect);
}

#[tauri::command]
fn unlock_spotlight(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::UnlockSpotlight);
}

#[tauri::command]
fn set_spotlight_radius(state: State<'_, Arc<SharedAppState>>, radius: f32) {
    state.send_cmd(EngineCommand::SetSpotlightRadius(radius));
}

#[tauri::command]
fn set_spotlight_opacity(state: State<'_, Arc<SharedAppState>>, opacity: f32) {
    state.send_cmd(EngineCommand::SetSpotlightOpacity(opacity));
}

#[tauri::command]
fn set_spotlight_feather(state: State<'_, Arc<SharedAppState>>, feather: f32) {
    state.send_cmd(EngineCommand::SetSpotlightFeather(feather));
}

#[tauri::command]
fn set_live_share_mode(state: State<'_, Arc<SharedAppState>>, mode: LiveShareMode) {
    state.send_cmd(EngineCommand::SetLiveShareMode(mode));
}

#[tauri::command]
fn set_region_aspect(state: State<'_, Arc<SharedAppState>>, aspect: RegionAspectPreset) {
    state.send_cmd(EngineCommand::SetRegionAspect(aspect));
}

#[tauri::command]
fn set_region_preset_size(state: State<'_, Arc<SharedAppState>>, width: i32, height: i32) {
    state.send_cmd(EngineCommand::SetRegionPresetSize(width, height));
}

#[tauri::command]
fn refresh_window_list(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::RefreshWindowList);
}

#[tauri::command]
fn bind_window(state: State<'_, Arc<SharedAppState>>, hwnd_raw: isize) {
    state.send_cmd(EngineCommand::BindWindow(hwnd_raw));
}

#[tauri::command]
fn send_live_output_to_bottom(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::SendLiveOutputToBottom);
}

#[tauri::command]
fn reset_live_output_position(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::ResetLiveOutputPosition);
}

#[tauri::command]
fn take_screenshot(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::TakeScreenshot);
}

#[tauri::command]
fn open_screenshot_folder() {
    let dir = screenshot_output_dir();
    let _ = std::fs::create_dir_all(&dir);
    open_folder_in_file_manager(&dir);
}

#[tauri::command]
fn set_hotkey(state: State<'_, Arc<SharedAppState>>, action: String, combo: String) {
    state.send_cmd(EngineCommand::SetHotkey(action, combo));
}

#[tauri::command]
fn reset_hotkeys(state: State<'_, Arc<SharedAppState>>) {
    state.send_cmd(EngineCommand::ResetHotkeys);
}

#[tauri::command]
fn set_launch_at_startup(state: State<'_, Arc<SharedAppState>>, enabled: bool) {
    state.send_cmd(EngineCommand::SetLaunchAtStartup(enabled));
}

#[tauri::command]
fn reset_all_config(app: AppHandle, state: State<'_, Arc<SharedAppState>>) {
    if let Some(win) = app.get_webview_window("toolbar") {
        apply_toolbar_capture_exclusion(&win, true);
    }
    if let Some(win) = app.get_webview_window("settings") {
        apply_settings_native_theme(&win, true);
        apply_settings_always_on_top(&win, false);
    }
    state.send_cmd(EngineCommand::ResetAllConfig);
}

#[tauri::command]
fn reset_toolbar_position(app: AppHandle, state: State<'_, Arc<SharedAppState>>) {
    apply_reset_toolbar_position(&app, &state);
}

#[tauri::command]
fn open_config_folder() {
    let dir = config_dir();
    let _ = std::fs::create_dir_all(&dir);
    open_folder_in_file_manager(&dir);
}

#[tauri::command]
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn check_platform_permissions(app: AppHandle, state: State<'_, Arc<SharedAppState>>) {
    #[cfg(target_os = "macos")]
    {
        state.send_cmd(EngineCommand::RefreshPermissions);
        let (sr, ax) = crate::engine::macos::permissions::check_permissions();
        let snapshot = {
            let mut ui = state.ui.write();
            ui.screen_recording_granted = sr;
            ui.accessibility_granted = ax;
            ui.clone()
        };
        let _ = app.emit("state-changed", snapshot);
    }
}

#[tauri::command]
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn open_permission_settings(kind: String) {
    #[cfg(target_os = "macos")]
    {
        crate::engine::macos::permissions::open_permission_settings(&kind);
    }
}

#[tauri::command]
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn mac_set_toolbar_cursor(app: AppHandle, kind: i32) {
    #[cfg(target_os = "macos")]
    if let Some(win) = app.get_webview_window("toolbar") {
        crate::engine::macos::set_toolbar_cursor(&win, kind);
    }
}

#[tauri::command]
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn mac_show_toolbar_tooltip(
    app: AppHandle,
    text: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    is_dark: bool,
) {
    #[cfg(target_os = "macos")]
    if let Some(win) = app.get_webview_window("toolbar") {
        crate::engine::macos::show_toolbar_tooltip(&win, &text, x, y, w, h, is_dark);
    }
}

#[tauri::command]
fn mac_hide_toolbar_tooltip() {
    #[cfg(target_os = "macos")]
    crate::engine::macos::hide_toolbar_tooltip();
}

fn is_position_on_monitors(monitors: &[MonitorInfo], x: i32, y: i32) -> bool {
    if x < -10000 || y < -10000 {
        return false;
    }
    if monitors.is_empty() {
        return x >= 0 && y >= 0 && x < 1800 && y < 1000;
    }
    monitors.iter().any(|m| {
        x >= m.x - 100 && x <= m.x + m.width - 40 && y >= m.y - 20 && y <= m.y + m.height - 40
    })
}

fn apply_reset_toolbar_position(app: &AppHandle, shared: &Arc<SharedAppState>) {
    if let Some(win) = app.get_webview_window("toolbar") {
        let mon = {
            let ui = shared.ui.read();
            ui.monitors
                .iter()
                .find(|m| m.is_primary)
                .or_else(|| ui.monitors.first())
                .cloned()
        };
        let (x, y) = if let Some(m) = mon {
            (m.x + ((m.width - 460) / 2).max(16), m.y + 18)
        } else {
            (180, 18)
        };
        let _ = win.set_position(PhysicalPosition::new(x, y));
        let _ = win.show();
        shared.ui.write().toolbar_visible = true;
        shared.config.write().toolbar_position = Some((x, y));
        shared.schedule_config_save();
        let snapshot = shared.ui.read().clone();
        let _ = app.emit("state-changed", snapshot);
    }
}

#[tauri::command]
fn open_settings_window(app: AppHandle, state: State<'_, Arc<SharedAppState>>) {
    if let Some(win) = app.get_webview_window("settings") {
        if win.is_visible().unwrap_or(false) {
            let _ = win.hide();
            return;
        }
        state.send_cmd(EngineCommand::PrepareForSettings);
        let is_dark = state.ui.read().theme != "light";
        apply_settings_native_theme(&win, is_dark);
        let pinned = state.config.read().settings_always_on_top;
        apply_settings_always_on_top(&win, pinned);
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

#[tauri::command]
fn close_settings_window(app: AppHandle) {
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.hide();
    }
}

#[tauri::command]
fn toggle_toolbar_visibility(app: AppHandle, state: State<'_, Arc<SharedAppState>>) {
    if let Some(win) = app.get_webview_window("toolbar") {
        let visible = win.is_visible().unwrap_or(true);
        if visible {
            #[cfg(target_os = "macos")]
            crate::engine::macos::hide_toolbar_tooltip();
            let _ = win.hide();
        } else {
            let _ = win.show();
        }
        state.ui.write().toolbar_visible = !visible;
        let snapshot = state.ui.read().clone();
        let _ = app.emit("state-changed", snapshot);
    }
}

fn setup_tray(app: &AppHandle, shared: Arc<SharedAppState>) -> tauri::Result<()> {
    let toggle_toolbar_item =
        MenuItem::with_id(app, "toggle_toolbar", "显示 / 隐藏工具条", true, None::<&str>)?;
    let reset_toolbar_item =
        MenuItem::with_id(app, "reset_toolbar", "重置工具条位置", true, None::<&str>)?;
    let toggle_draw_item =
        MenuItem::with_id(app, "toggle_draw", "切换 标注 / 穿透", true, None::<&str>)?;
    let toggle_spotlight_item =
        MenuItem::with_id(app, "toggle_spotlight", "开启 / 关闭聚光灯", true, None::<&str>)?;
    let toggle_freeze_item =
        MenuItem::with_id(app, "toggle_freeze", "画面定格 / 恢复", true, None::<&str>)?;
    let toggle_live_output_item =
        MenuItem::with_id(app, "toggle_live_output", "开启 / 关闭直播输出窗", true, None::<&str>)?;
    let screenshot_item =
        MenuItem::with_id(app, "screenshot", "一键带标注截图", true, None::<&str>)?;
    let clear_item = MenuItem::with_id(app, "clear", "一键清屏", true, None::<&str>)?;
    let settings_item =
        MenuItem::with_id(app, "settings", "打开设置中心", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出程序", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &toggle_toolbar_item,
            &reset_toolbar_item,
            &toggle_draw_item,
            &toggle_spotlight_item,
            &toggle_freeze_item,
            &toggle_live_output_item,
            &screenshot_item,
            &clear_item,
            &settings_item,
            &quit_item,
        ],
    )?;

    #[cfg(not(target_os = "windows"))]
    let icon = app.default_window_icon().cloned();
    #[cfg(target_os = "windows")]
    let native_tray_icon = engine::windows::build_native_windows_tray_icon();
    #[cfg(target_os = "windows")]
    let icon = if native_tray_icon.is_none() {
        app.default_window_icon().cloned()
    } else {
        None
    };
    let shared_for_click = shared.clone();
    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("SpotInk · 划重点 - 屏幕标注与直播共享")
        .on_tray_icon_event(move |tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(win) = app.get_webview_window("toolbar") {
                    let _ = win.show();
                    shared_for_click.ui.write().toolbar_visible = true;
                    let snapshot = shared_for_click.ui.read().clone();
                    let _ = app.emit("state-changed", snapshot);
                }
            }
        })
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "toggle_toolbar" => {
                if let Some(win) = app.get_webview_window("toolbar") {
                    let visible = win.is_visible().unwrap_or(true);
                    if visible {
                        #[cfg(target_os = "macos")]
                        crate::engine::macos::hide_toolbar_tooltip();
                        let _ = win.hide();
                    } else {
                        let _ = win.show();
                    }
                    shared.ui.write().toolbar_visible = !visible;
                    let snapshot = shared.ui.read().clone();
                    let _ = app.emit("state-changed", snapshot);
                }
            }
            "reset_toolbar" => {
                apply_reset_toolbar_position(app, &shared);
            }
            "toggle_draw" => {
                let next = !shared.ui.read().drawing_mode;
                shared.send_cmd(EngineCommand::SetDrawingMode(next));
            }
            "toggle_spotlight" => {
                let next = !shared.ui.read().spotlight_enabled;
                shared.send_cmd(EngineCommand::SetSpotlightEnabled(next));
            }
            "toggle_freeze" => {
                let next = !shared.ui.read().freeze_enabled;
                shared.send_cmd(EngineCommand::SetFreeze(next));
            }
            "toggle_live_output" => {
                let cur = shared.ui.read().live_share_mode;
                let next = if cur == LiveShareMode::Off {
                    LiveShareMode::Region
                } else {
                    LiveShareMode::Off
                };
                shared.send_cmd(EngineCommand::SetLiveShareMode(next));
            }
            "screenshot" => {
                shared.send_cmd(EngineCommand::TakeScreenshot);
            }
            "clear" => {
                shared.send_cmd(EngineCommand::Clear);
            }
            "settings" => {
                shared.send_cmd(EngineCommand::PrepareForSettings);
                if let Some(win) = app.get_webview_window("settings") {
                    let is_dark = shared.ui.read().theme != "light";
                    apply_settings_native_theme(&win, is_dark);
                    let pinned = shared.config.read().settings_always_on_top;
                    apply_settings_always_on_top(&win, pinned);
                    let _ = win.show();
                    let _ = win.unminimize();
                    let _ = win.set_focus();
                }
            }
            "quit" => {
                shared.flush_config_sync();
                shared.send_cmd(EngineCommand::Shutdown);
                app.exit(0);
            }
            _ => {}
        });

    if let Some(ic) = icon {
        builder = builder.icon(ic);
    }
    let tray = builder.build(app)?;
    #[cfg(target_os = "windows")]
    if let Some(native_icon) = native_tray_icon {
        let _ = tray.with_inner_tray_icon(move |inner| {
            let _ = inner.set_icon(Some(native_icon));
        });
    }
    #[cfg(not(target_os = "windows"))]
    let _ = tray;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let Some(instance_guard) = single_instance::acquire_primary_instance() else {
        return;
    };

    let shared = Arc::new(SharedAppState::new());
    let shared_for_setup = shared.clone();
    let shared_for_exit = shared.clone();

    tauri::Builder::default()
        .manage(instance_guard)
        .manage(shared)
        .invoke_handler(tauri::generate_handler![
            get_state,
            set_drawing_mode,
            set_tool,
            set_color,
            set_stroke_width,
            set_highlighter_width,
            set_palette_color,
            reset_palette,
            set_auto_clear_on_click_through,
            set_hide_toolbar_from_capture,
            set_settings_always_on_top,
            set_toolbar_collapsed,
            set_toolbar_orientation,
            set_theme,
            undo,
            redo,
            clear_annotations,
            select_monitor,
            refresh_monitors,
            set_zoom_mode,
            set_zoom_capture_mode,
            refresh_zoom_snapshot,
            set_zoom_factor,
            step_zoom_factor,
            set_zoom_locked,
            set_lens_size,
            step_lens_size,
            set_lens_dimensions,
            set_lens_shape,
            resize_toolbar_anchored,
            set_freeze,
            set_spotlight_enabled,
            set_spotlight_shape,
            start_spotlight_box_select,
            unlock_spotlight,
            set_spotlight_radius,
            set_spotlight_opacity,
            set_spotlight_feather,
            set_live_share_mode,
            set_region_aspect,
            set_region_preset_size,
            refresh_window_list,
            bind_window,
            send_live_output_to_bottom,
            reset_live_output_position,
            take_screenshot,
            open_screenshot_folder,
            set_hotkey,
            reset_hotkeys,
            set_launch_at_startup,
            reset_all_config,
            reset_toolbar_position,
            open_config_folder,
            check_platform_permissions,
            open_permission_settings,
            open_settings_window,
            close_settings_window,
            toggle_toolbar_visibility,
            mac_set_toolbar_cursor,
            mac_show_toolbar_tooltip,
            mac_hide_toolbar_tooltip,
        ])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            setup_tray(app.handle(), shared_for_setup.clone())?;
            engine::start_overlay_engine(app.handle().clone(), shared_for_setup.clone());

            let wake_app = app.handle().clone();
            let wake_shared = shared_for_setup.clone();
            app.state::<single_instance::SingleInstanceGuard>()
                .start_wake_listener(move || {
                    if let Some(win) = wake_app.get_webview_window("toolbar") {
                        let _ = win.show();
                        let _ = win.unminimize();
                    }
                    wake_shared.ui.write().toolbar_visible = true;
                    if let Some(settings) = wake_app.get_webview_window("settings") {
                        if settings.is_visible().unwrap_or(false) {
                            let _ = settings.unminimize();
                            let _ = settings.set_focus();
                        }
                    }
                    let snapshot = wake_shared.ui.read().clone();
                    let _ = wake_app.emit("state-changed", snapshot);
                });

            if let Some(toolbar) = app.get_webview_window("toolbar") {
                let _ = toolbar.set_focusable(false);
                let hide_from_cap = shared_for_setup.config.read().hide_toolbar_from_capture;
                apply_toolbar_native_setup(&toolbar, &shared_for_setup, hide_from_cap);

                let saved_pos = shared_for_setup.config.read().toolbar_position;
                let mons = shared_for_setup.ui.read().monitors.clone();
                if let Some((px, py)) = saved_pos {
                    if is_position_on_monitors(&mons, px, py) {
                        let _ = toolbar.set_position(PhysicalPosition::new(px, py));
                    }
                }

                let shared_move = shared_for_setup.clone();
                toolbar.on_window_event(move |event| {
                    if let WindowEvent::Moved(pos) = event {
                        if pos.x > -10000 && pos.y > -10000 && !shared_move.is_pos_save_suppressed() {
                            shared_move.config.write().toolbar_position = Some((pos.x, pos.y));
                            shared_move.schedule_config_save();
                        }
                    }
                });
            }

            if let Some(settings) = app.get_webview_window("settings") {
                #[cfg(target_os = "windows")]
                register_settings_hwnd(&settings, &shared_for_setup);
                let is_dark = shared_for_setup.config.read().theme != "light";
                apply_settings_native_theme(&settings, is_dark);
                let settings_clone = settings.clone();
                settings.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = settings_clone.hide();
                    }
                });
            }

            Ok(())
        })
        .on_window_event(move |_window, event| {
            if let WindowEvent::Destroyed = event {
                shared_for_exit.flush_config_sync();
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
