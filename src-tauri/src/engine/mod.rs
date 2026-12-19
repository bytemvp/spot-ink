pub mod annotation;
#[cfg(target_os = "windows")]
pub mod capture;
#[cfg(target_os = "windows")]
pub mod dxgi_capture;
pub mod effects;
#[cfg(any(target_os = "macos", test))]
pub mod gpu_compositor;
pub mod hotkey;
#[cfg(target_os = "windows")]
pub mod lens_frame;
#[cfg(target_os = "windows")]
pub mod live_output;
#[cfg(any(target_os = "macos", test))]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod monitor;
#[cfg(target_os = "windows")]
pub mod region_frame;
#[cfg(target_os = "windows")]
pub mod render;
#[cfg(target_os = "windows")]
pub mod screenshot;
#[cfg(target_os = "windows")]
pub mod window_capture;
#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(target_os = "windows")]
pub use win_impl::start_overlay_engine;
#[cfg(target_os = "macos")]
pub use macos::start_overlay_engine;
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
compile_error!("SpotInk only supports Windows and macOS.");

#[cfg(target_os = "windows")]
mod win_impl {
use super::annotation::{AnnotationEngine, NormPoint};
use super::capture::capture_monitor_snapshot;
use super::effects::{
    apply_lens_drag, hit_test_lens, is_visual_point_in_lens, lens_base_rect, lens_transform,
    normalize_cursor_pixel, EffectState, LensHitZone, NormRect,
};
use super::hotkey::{
    default_hotkey_map, install_wheel_hook, register_drawing_hotkeys, register_escape_hotkey,
    register_global_hotkeys, uninstall_wheel_hook, unregister_drawing_hotkeys,
    unregister_escape_hotkey, unregister_global_hotkeys, update_lens_direct_wheel_bounds,
    validate_hotkey_change, HK_CLEAR, HK_ESC, HK_REDO, HK_REFRESH_ZOOM_SNAPSHOT, HK_SCREENSHOT,
    HK_SPOTLIGHT_BOX, HK_TOGGLE_DRAW, HK_TOGGLE_FREEZE, HK_TOGGLE_LIVE_OUTPUT,
    HK_TOGGLE_LOCAL_ZOOM, HK_TOGGLE_SPOTLIGHT, HK_TOGGLE_TOOLBAR, HK_TOGGLE_ZOOM_LOCK, HK_TOOL_1,
    HK_TOOL_2, HK_TOOL_3, HK_TOOL_4, HK_TOOL_5, HK_TOOL_6, HK_TOOL_7, HK_TOOL_8, HK_TOOL_9,
    HK_UNDO, HK_ZOOM_IN, HK_ZOOM_OUT,
};
use super::lens_frame::{cursor_for_lens_zone, LensInteractionWindow};
use super::live_output::LiveOutputWindow;
use super::monitor::enumerate_monitors;
use super::region_frame::{
    apply_aspect_to_region, clamp_region_to_monitor, default_region_for_monitor, RegionFrameWindow,
};
use super::render::{DxgiPollResult, OverlayRenderer};
use super::screenshot::save_and_copy_screenshot;
use super::window_capture::{
    enumerate_bindable_windows, get_window_bounds, AsyncWindowCapturer,
};
use super::windows::{
    enforce_z_order, is_cursor_over_hwnd, load_native_app_icon, set_overlay_click_through,
    set_window_exclude_from_capture,
};
use crate::config::settings::{
    apply_launch_at_startup, default_palette, query_launch_at_startup, AppConfig,
};
use crate::state::{
    parse_hex_color, BindableWindowInfo, EngineCommand, LensShape, LiveShareMode, MonitorInfo,
    RegionAspectPreset, RegionRect, SharedAppState, ToolKind, ZoomCaptureMode, ZoomMode,
    WM_APP_CMD, WM_APP_LENS_INTERACT, WM_APP_LIVE_OUTPUT_CLOSED, WM_APP_REGION_CHANGED,
    WM_APP_SHOW_EXISTING, WM_APP_WHEEL_ADJUST,
};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use ::windows::core::w;
use ::windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use ::windows::Win32::Graphics::Dwm::DwmFlush;
use ::windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetCursorPos, GetMessageW, GetWindowLongPtrW, IsWindow, LoadCursorW, PeekMessageW,
    PostQuitMessage, RegisterClassExW, SetCursor, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, CREATESTRUCTW, GWLP_USERDATA, HCURSOR, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST,
    IDC_ARROW, IDC_CROSS, MA_NOACTIVATE, MSG, MSGFLT_ALLOW, PM_REMOVE, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, WM_CREATE, WM_DESTROY, WM_DISPLAYCHANGE, WM_HOTKEY,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST,
    WM_QUIT, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StrokeCoordSpace {
    Screen1x,
    LocalLensZoom,
}

#[derive(Debug, Clone, Copy)]
struct LensDrawDragState {
    zone: LensHitZone,
    start_px: (f32, f32),
    start_norm: (f32, f32),
    start_w: f32,
    start_h: f32,
    start_size: f32,
}

struct EngineRuntime {
    app: AppHandle,
    shared: Arc<SharedAppState>,
    cmd_rx: Receiver<EngineCommand>,
    hinstance: HMODULE,
    hwnd: HWND,
    renderer: Option<OverlayRenderer>,
    annotations: AnnotationEngine,
    effects: EffectState,
    drawing_mode: bool,
    active_tool: ToolKind,
    color_hex: String,
    stroke_width: f32,
    highlighter_width: f32,
    auto_clear_on_click_through: bool,
    monitors: Vec<MonitorInfo>,
    active_monitor_id: usize,
    is_dragging: bool,
    lens_drag_in_draw: Option<LensDrawDragState>,
    lens_frame: Option<LensInteractionWindow>,
    box_select_start: Option<(f32, f32)>,
    stroke_space: StrokeCoordSpace,
    d2d_draw_cursor_px: Option<(f32, f32)>,
    last_render_at: std::time::Instant,
    last_tick_at: std::time::Instant,
    render_pending: bool,
    overlay_excluded_from_capture: bool,
    dxgi_fallback_active: bool,
    quit_requested: bool,
    // M3: Live Share & Screenshot
    live_share_mode: LiveShareMode,
    region_aspect: RegionAspectPreset,
    region_rect: RegionRect,
    region_frame: Option<RegionFrameWindow>,
    live_output: Option<LiveOutputWindow>,
    bound_window_hwnd: isize,
    bound_window_title: String,
    last_bound_window_bounds: Option<RegionRect>,
    wgc_window_fallback_hwnd: isize,
    window_capturer: AsyncWindowCapturer,
    available_windows: Vec<BindableWindowInfo>,
    last_screenshot_path: Option<String>,
    last_screenshot_at: u64,
    live_output_dirty: bool,
    last_region_ui_sync: std::time::Instant,
    // M4: Palette, Startup & Custom Hotkeys
    palette: Vec<String>,
    launch_at_startup: bool,
    hotkeys: BTreeMap<String, String>,
    hotkey_conflicts: BTreeMap<String, String>,
    hotkey_error: Option<String>,
}

impl EngineRuntime {
    fn current_monitor(&self) -> MonitorInfo {
        self.monitors
            .get(self.active_monitor_id)
            .cloned()
            .or_else(|| self.monitors.first().cloned())
            .unwrap_or(MonitorInfo {
                id: 0,
                handle_raw: 0,
                name: "主显示器".to_string(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                dpi_scale: 1.0,
                is_primary: true,
            })
    }

    fn sync_ui(&self) {
        {
            let mut ui = self.shared.ui.write();
            ui.drawing_mode = self.drawing_mode;
            ui.active_tool = self.active_tool;
            ui.color_hex = self.color_hex.clone();
            ui.stroke_width = self.stroke_width;
            ui.highlighter_width = self.highlighter_width;
            ui.auto_clear_on_click_through = self.auto_clear_on_click_through;
            ui.can_undo = self.annotations.can_undo();
            ui.can_redo = self.annotations.can_redo();
            ui.annotation_count = self.annotations.len();
            ui.monitors = self.monitors.clone();
            ui.active_monitor_id = self.active_monitor_id;

            ui.zoom_mode = if self.effects.zoom_closing {
                ZoomMode::Off
            } else {
                self.effects.zoom_mode
            };
            ui.zoom_capture_mode = self.effects.zoom_capture_mode;
            ui.zoom_factor = self.effects.target_zoom_factor;
            ui.zoom_locked = self.effects.zoom_locked;
            ui.lens_size = self.effects.lens_size;
            ui.lens_width = self.effects.lens_width;
            ui.lens_height = self.effects.lens_height;
            ui.lens_shape = self.effects.lens_shape;
            ui.freeze_enabled = self.effects.freeze_enabled;
            ui.spotlight_enabled = self.effects.spotlight_enabled;
            ui.spotlight_shape = self.effects.spotlight_shape;
            ui.spotlight_locked = self.effects.spotlight_locked;
            ui.spotlight_selecting = self.effects.spotlight_selecting;
            ui.spotlight_radius = self.effects.spotlight_radius;
            ui.spotlight_opacity = self.effects.spotlight_opacity;
            ui.spotlight_feather = self.effects.spotlight_feather;

            ui.live_share_mode = self.live_share_mode;
            ui.region_aspect = self.region_aspect;
            ui.region_rect = self.region_rect;
            ui.bound_window_hwnd = self.bound_window_hwnd;
            ui.bound_window_title = self.bound_window_title.clone();
            ui.available_windows = self.available_windows.clone();
            ui.last_screenshot_path = self.last_screenshot_path.clone();
            ui.last_screenshot_at = self.last_screenshot_at;

            ui.palette = self.palette.clone();
            ui.launch_at_startup = self.launch_at_startup;
            ui.hotkeys = self.hotkeys.clone();
            ui.hotkey_conflicts = self.hotkey_conflicts.clone();
            ui.hotkey_error = self.hotkey_error.clone();
        }
        let snapshot = self.shared.ui.read().clone();
        let _ = self.app.emit("state-changed", snapshot);
    }

    fn persist_config(&self) {
        let mon_name = self
            .monitors
            .get(self.active_monitor_id)
            .map(|m| m.name.clone());
        {
            let mut cfg = self.shared.config.write();
            cfg.color_hex = self.color_hex.clone();
            cfg.stroke_width = self.stroke_width;
            cfg.highlighter_width = self.highlighter_width;
            cfg.palette = self.palette.clone();
            cfg.auto_clear_on_click_through = self.auto_clear_on_click_through;
            cfg.preferred_monitor_name = mon_name;
            cfg.zoom_capture_mode = self.effects.zoom_capture_mode;
            cfg.zoom_factor = self.effects.target_zoom_factor;
            cfg.lens_size = self.effects.lens_size;
            cfg.lens_width = self.effects.lens_width;
            cfg.lens_height = self.effects.lens_height;
            cfg.lens_shape = self.effects.lens_shape;
            cfg.spotlight_shape = self.effects.spotlight_shape;
            cfg.spotlight_radius = self.effects.spotlight_radius;
            cfg.spotlight_opacity = self.effects.spotlight_opacity;
            cfg.spotlight_feather = self.effects.spotlight_feather;
            cfg.region_aspect = self.region_aspect;
            cfg.last_region_rect = Some(self.region_rect);
            cfg.launch_at_startup = self.launch_at_startup;
            cfg.hotkeys = self.hotkeys.clone();
        }
        self.shared.schedule_config_save();
    }

    fn ensure_toolbar_on_top(&self) {
        let toolbar = HWND(self.shared.toolbar_hwnd() as *mut _);
        let settings = HWND(self.shared.settings_hwnd() as *mut _);
        let frame_hwnd = self.region_frame.as_ref().map(|f| f.hwnd());
        let lens_hwnd = self.lens_frame.as_ref().map(|f| f.hwnd());
        let settings_pinned = self.shared.config.read().settings_always_on_top;
        enforce_z_order(
            toolbar,
            settings,
            frame_hwnd,
            lens_hwnd,
            self.hwnd,
            settings_pinned,
        );
    }

    fn reveal_from_second_instance(&mut self) {
        if let Some(win) = self.app.get_webview_window("toolbar") {
            let _ = win.show();
            let _ = win.unminimize();
        }
        self.shared.ui.write().toolbar_visible = true;
        self.ensure_toolbar_on_top();
        if let Some(settings) = self.app.get_webview_window("settings") {
            if settings.is_visible().unwrap_or(false) {
                let _ = settings.unminimize();
                let _ = settings.set_focus();
            }
        }
        self.sync_ui();
    }

    fn sync_lens_interaction_window(&mut self) {
        let mon = self.current_monitor();
        let active_fixed = self.effects.zoom_mode == ZoomMode::LocalLens
            && !self.effects.zoom_closing
            && self.effects.zoom_locked;
        let show_proxy = !self.drawing_mode && !self.effects.spotlight_selecting && active_fixed;
        let base_dest = lens_base_rect(&mon, &self.effects);

        update_lens_direct_wheel_bounds(
            show_proxy,
            self.effects.lens_shape == LensShape::Circle,
            mon.x + base_dest.left.round() as i32,
            mon.y + base_dest.top.round() as i32,
            mon.x + base_dest.right.round() as i32,
            mon.y + base_dest.bottom.round() as i32,
        );

        if show_proxy {
            if self.lens_frame.is_none() {
                self.lens_frame = LensInteractionWindow::new(self.hinstance, self.hwnd, &mon);
            }
            let shape = self.effects.lens_shape;
            let lens_norm = self.effects.lens_norm;
            let lens_w = self.effects.lens_width;
            let lens_h = self.effects.lens_height;
            let lens_s = self.effects.lens_size;
            if let Some(lf) = self.lens_frame.as_mut() {
                lf.sync_state(&mon, base_dest, shape, lens_norm, lens_w, lens_h, lens_s);
                let was_visible = lf.is_visible();
                lf.show();
                if !was_visible {
                    self.ensure_toolbar_on_top();
                }
            }
        } else if let Some(lf) = self.lens_frame.as_mut() {
            lf.hide();
        }
    }

    fn sync_hooks(&self) {
        if self.effects.needs_wheel_hook() {
            install_wheel_hook(self.hwnd);
        } else {
            uninstall_wheel_hook();
        }
    }

    fn set_overlay_capture_excluded(&mut self, exclude: bool) {
        if self.overlay_excluded_from_capture != exclude {
            set_window_exclude_from_capture(self.hwnd, exclude);
            self.overlay_excluded_from_capture = exclude;
            if exclude {
                unsafe {
                    let _ = DwmFlush();
                }
            }
        }
    }

    fn wants_dxgi_desktop_stream(&self) -> bool {
        if self.effects.freeze_enabled || self.dxgi_fallback_active {
            return false;
        }
        let zoom_wants_dxgi = self.effects.zoom_mode != ZoomMode::Off
            && self.effects.zoom_capture_mode == ZoomCaptureMode::LiveDxgi;
        let live_wants_dxgi = self.live_share_mode == LiveShareMode::Region;
        zoom_wants_dxgi || live_wants_dxgi
    }

    fn wants_snapshot_fallback(&self) -> bool {
        if self.effects.freeze_enabled {
            return false;
        }
        let zoom_wants_snap = self.effects.zoom_mode != ZoomMode::Off
            && (self.effects.zoom_capture_mode == ZoomCaptureMode::ObsSnapshot
                || self.dxgi_fallback_active);
        let live_wants_snap =
            self.live_share_mode == LiveShareMode::Region && self.dxgi_fallback_active;
        zoom_wants_snap || live_wants_snap
    }

    fn should_exclude_overlay(&self) -> bool {
        self.live_share_mode != LiveShareMode::Off || self.wants_dxgi_desktop_stream()
    }

    fn needs_vsync_loop(&self) -> bool {
        self.effects.needs_follow_loop()
            || self.annotations.has_active_laser()
            || self.wants_dxgi_desktop_stream()
            || self.live_share_mode != LiveShareMode::Off
            || self.render_pending
            || self.live_output_dirty
    }

    fn cursor_norm_on_monitor(&self, mon: &MonitorInfo) -> (f32, f32) {
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                let nx = normalize_cursor_pixel(pt.x as f32, mon.x as f32, mon.width as f32);
                let ny = normalize_cursor_pixel(pt.y as f32, mon.y as f32, mon.height as f32);
                return (nx, ny);
            }
        }
        self.effects.cursor_norm
    }

    fn is_cursor_over_ui(&self, pt: POINT) -> bool {
        let toolbar = HWND(self.shared.toolbar_hwnd() as *mut _);
        let settings = HWND(self.shared.settings_hwnd() as *mut _);
        is_cursor_over_hwnd(toolbar, pt, 14) || is_cursor_over_hwnd(settings, pt, 8)
    }

    fn should_use_d2d_draw_cursor(&self, pt: POINT) -> bool {
        if self
            .renderer
            .as_ref()
            .is_some_and(|r| r.is_using_cursor_free_capture())
        {
            return false;
        }
        if !(self.drawing_mode || self.effects.spotlight_selecting)
            || !self.wants_dxgi_desktop_stream()
            || self.effects.zoom_mode == ZoomMode::Off
            || self.is_cursor_over_ui(pt)
        {
            return false;
        }
        if self.drawing_mode
            && self.effects.zoom_mode == ZoomMode::LocalLens
            && !self.effects.zoom_closing
        {
            if self.lens_drag_in_draw.is_some() {
                return false;
            }
            let mon = self.current_monitor();
            let lx = (pt.x - mon.x) as f32;
            let ly = (pt.y - mon.y) as f32;
            let (dest, _, _) = lens_transform(&mon, &self.effects);
            if hit_test_lens(dest, self.effects.lens_shape, mon.dpi_scale, lx, ly).is_border_or_grip() {
                return false;
            }
        }
        true
    }

    fn refresh_d2d_draw_cursor_from_pos(&mut self, apply_os_cursor: bool) -> bool {
        let mut pt = POINT::default();
        let next = unsafe {
            if GetCursorPos(&mut pt).is_ok() && self.should_use_d2d_draw_cursor(pt) {
                let mon = self.current_monitor();
                if apply_os_cursor {
                    SetCursor(HCURSOR::default());
                }
                Some(((pt.x - mon.x) as f32, (pt.y - mon.y) as f32))
            } else {
                None
            }
        };
        let changed = next != self.d2d_draw_cursor_px;
        self.d2d_draw_cursor_px = next;
        changed
    }

    /// Captures a clean monitor frame without the overlay window, uploading it into `snapshot_bitmap`.
    fn capture_clean_zoom_snapshot(&mut self) {
        let mon = self.current_monitor();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            let _ = DwmFlush();
        }
        let captured = capture_monitor_snapshot(&mon);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.ensure_toolbar_on_top();

        if let Some(frame) = captured {
            if let Some(renderer) = self.renderer.as_mut() {
                let _ = renderer.set_snapshot_frame(Some(&frame));
            }
        }
    }

    /// Synchronizes desktop/window capture pipelines (`LiveDxgi`, `ObsSnapshot`, `Window`) with active modes.
    fn sync_capture_pipeline(&mut self, force_refresh_snapshot: bool) {
        self.sync_window_capturer_target();
        let want_dxgi = self.wants_dxgi_desktop_stream();
        let want_snap = self.wants_snapshot_fallback();

        if !want_dxgi && !want_snap {
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.release_dxgi_capturer();
                let _ = renderer.set_snapshot_frame(None);
            }
            if self.live_share_mode != LiveShareMode::Window {
                self.window_capturer.release();
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.release_window_capturer();
                    renderer.release_window_bitmap();
                }
            }
            self.set_overlay_capture_excluded(self.should_exclude_overlay());
            self.dxgi_fallback_active = false;
            if let Some(renderer) = self.renderer.as_ref() {
                renderer.trim_gpu_memory();
            }
            return;
        }

        let mon = self.current_monitor();
        if want_dxgi {
            let need_seed = self
                .renderer
                .as_ref()
                .map(|r| !r.has_dxgi_frame() && !r.has_snapshot_frame())
                .unwrap_or(false);
            if need_seed {
                self.capture_clean_zoom_snapshot();
            }

            self.set_overlay_capture_excluded(true);

            let prefer_cursor_free = self.effects.zoom_mode != ZoomMode::Off
                && self.effects.zoom_capture_mode == ZoomCaptureMode::LiveDxgi;
            let dxgi_ok = self
                .renderer
                .as_mut()
                .map(|r| {
                    if !r.ensure_dxgi_capturer(&mon, prefer_cursor_free) {
                        return false;
                    }
                    !matches!(r.poll_dxgi_frame(&mon, 50, None), DxgiPollResult::Unavailable)
                })
                .unwrap_or(false);

            if dxgi_ok {
                return;
            }

            self.dxgi_fallback_active = true;
        }

        if let Some(renderer) = self.renderer.as_mut() {
            renderer.release_dxgi_capturer();
        }
        self.set_overlay_capture_excluded(self.should_exclude_overlay());

        let need_snapshot = force_refresh_snapshot
            || self
                .renderer
                .as_ref()
                .map(|r| !r.has_snapshot_frame())
                .unwrap_or(false);
        if need_snapshot {
            self.capture_clean_zoom_snapshot();
        }
    }

    /// Live output window rect in monitor-local coordinates, used to ignore self-induced DXGI updates.
    fn live_output_ignore_rect(&self, mon: &MonitorInfo) -> Option<::windows::Win32::Foundation::RECT> {
        let out = self.live_output.as_ref()?;
        if out.is_fully_occluded() {
            return None;
        }
        let rc = out.screen_rect()?;
        Some(::windows::Win32::Foundation::RECT {
            left: rc.left - mon.x - 2,
            top: rc.top - mon.y - 2,
            right: rc.right - mon.x + 2,
            bottom: rc.bottom - mon.y + 2,
        })
    }

    fn active_live_source_rect(&self) -> RegionRect {
        if self.live_share_mode == LiveShareMode::Window && self.bound_window_hwnd != 0 {
            if let Some(bounds) = get_window_bounds(HWND(self.bound_window_hwnd as *mut _))
                .or(self.last_bound_window_bounds)
            {
                return bounds;
            }
        }
        self.region_rect
    }

    fn monitor_id_for_rect(&self, rect: RegionRect, fallback_id: usize) -> usize {
        let cx = rect.x + rect.width / 2;
        let cy = rect.y + rect.height / 2;
        self.monitors
            .iter()
            .find(|m| cx >= m.x && cx < m.x + m.width && cy >= m.y && cy < m.y + m.height)
            .map(|m| m.id)
            .unwrap_or(fallback_id)
    }

    fn compute_live_output_source(&self, mon: &MonitorInfo) -> ((f32, f32, f32, f32), bool) {
        let mon_w = mon.width.max(1) as f32;
        let mon_h = mon.height.max(1) as f32;

        if self.live_share_mode == LiveShareMode::Window && self.bound_window_hwnd != 0 {
            if let Some(bounds) = get_window_bounds(HWND(self.bound_window_hwnd as *mut _))
                .or(self.last_bound_window_bounds)
            {
                let lx = (bounds.x - mon.x) as f32;
                let ly = (bounds.y - mon.y) as f32;
                return ((lx, ly, bounds.width as f32, bounds.height as f32), true);
            }
        }

        let lx = (self.region_rect.x - mon.x).clamp(0, mon.width.saturating_sub(1)) as f32;
        let ly = (self.region_rect.y - mon.y).clamp(0, mon.height.saturating_sub(1)) as f32;
        let lw = (self.region_rect.width as f32).clamp(16.0, (mon_w - lx).max(16.0));
        let lh = (self.region_rect.height as f32).clamp(16.0, (mon_h - ly).max(16.0));
        ((lx, ly, lw, lh), false)
    }

    fn render_live_output_now(&mut self) {
        if self.live_share_mode == LiveShareMode::Off {
            self.live_output_dirty = false;
            return;
        }
        let mon = self.current_monitor();
        let (src_rect, use_win) = self.compute_live_output_source(&mon);
        let source_mon_id = self.monitor_id_for_rect(self.active_live_source_rect(), mon.id);
        if let (Some(out), Some(renderer)) = (self.live_output.as_mut(), self.renderer.as_ref()) {
            out.adapt_to_source_size(
                src_rect.2.round().max(1.0) as u32,
                src_rect.3.round().max(1.0) as u32,
                &self.monitors,
                source_mon_id,
            );
            let _ = out.present_frame(
                renderer,
                src_rect,
                use_win && !self.effects.freeze_enabled,
                &self.annotations,
                &self.effects,
                &mon,
            );
        }
        self.live_output_dirty = false;
    }

    fn render_now(&mut self) {
        let mon = self.current_monitor();
        if let Some(renderer) = self.renderer.as_mut() {
            if let Err(_err) = renderer.render(
                &self.annotations,
                &self.effects,
                &mon,
                self.drawing_mode,
                self.d2d_draw_cursor_px,
            ) {
                self.live_output = None;
                if let Ok(new_renderer) = OverlayRenderer::new(self.hwnd, &mon) {
                    self.renderer = Some(new_renderer);
                    self.wgc_window_fallback_hwnd = 0;
                    self.sync_capture_pipeline(true);
                    if let Some(r) = self.renderer.as_mut() {
                        let _ = r.render(
                            &self.annotations,
                            &self.effects,
                            &mon,
                            self.drawing_mode,
                            self.d2d_draw_cursor_px,
                        );
                    }
                }
            }
        }
        self.last_render_at = std::time::Instant::now();
        self.render_pending = false;
        if self.live_share_mode != LiveShareMode::Off {
            self.live_output_dirty = true;
            self.render_live_output_now();
        }
    }

    fn render_throttled(&mut self) {
        if self.last_render_at.elapsed() >= std::time::Duration::from_millis(8) {
            self.render_now();
        } else {
            self.render_pending = true;
            if self.live_share_mode != LiveShareMode::Off {
                self.live_output_dirty = true;
            }
        }
    }

    fn refresh_input_capture_state(&self) {
        let capture_mouse = self.drawing_mode || self.effects.spotlight_selecting;
        set_overlay_click_through(self.hwnd, !capture_mouse);
    }

    fn sync_drawing_hotkeys(&self) {
        if self.drawing_mode {
            register_drawing_hotkeys(self.hwnd);
        } else {
            unregister_drawing_hotkeys(self.hwnd);
        }
        if self.effects.spotlight_selecting {
            register_escape_hotkey(self.hwnd);
        } else {
            unregister_escape_hotkey(self.hwnd);
        }
    }

    fn set_drawing_mode(&mut self, enabled: bool) {
        if self.drawing_mode == enabled {
            return;
        }
        self.drawing_mode = enabled;
        self.is_dragging = false;
        self.lens_drag_in_draw = None;
        self.annotations.cancel_draft();

        if enabled {
            if !self.active_tool.is_drawing_tool() {
                self.active_tool = ToolKind::Pen;
            }
            // Entering Drawing while magnifier is in Follow mode locks it automatically
            if self.effects.zoom_mode == ZoomMode::LocalLens
                && !self.effects.zoom_closing
                && !self.effects.zoom_locked
            {
                self.effects.zoom_locked = true;
            }
            self.effects.lens_hovered = false;
            self.sync_lens_interaction_window();
            self.refresh_input_capture_state();
            self.ensure_toolbar_on_top();
            self.sync_drawing_hotkeys();
        } else {
            self.sync_drawing_hotkeys();
            self.refresh_input_capture_state();
            self.sync_lens_interaction_window();
            if self.auto_clear_on_click_through {
                self.annotations.clear();
            }
        }
        self.refresh_d2d_draw_cursor_from_pos(true);
        self.render_now();
        self.sync_ui();
    }

    fn set_tool(&mut self, tool: ToolKind) {
        self.active_tool = tool;
        if tool == ToolKind::Pointer {
            self.set_drawing_mode(false);
        } else if !self.drawing_mode {
            self.set_drawing_mode(true);
        } else {
            self.sync_ui();
        }
    }

    fn set_zoom_mode(&mut self, mode: ZoomMode) {
        match mode {
            ZoomMode::LocalLens => {
                if self.effects.zoom_mode == ZoomMode::LocalLens && !self.effects.zoom_closing {
                    return;
                }
                let mon = self.current_monitor();
                let (cx, cy) = self.cursor_norm_on_monitor(&mon);
                self.effects.open_zoom((cx, cy));
                self.refresh_input_capture_state();
                self.sync_drawing_hotkeys();
                self.sync_hooks();
                self.sync_capture_pipeline(true);
                self.sync_lens_interaction_window();
                self.ensure_toolbar_on_top();
                self.refresh_d2d_draw_cursor_from_pos(true);
                self.render_now();
                self.sync_ui();
            }
            ZoomMode::Off => {
                if self.effects.zoom_mode == ZoomMode::Off || self.effects.zoom_closing {
                    return;
                }
                self.lens_drag_in_draw = None;
                self.effects.request_close_zoom();
                self.sync_lens_interaction_window();
                self.sync_drawing_hotkeys();
                self.refresh_d2d_draw_cursor_from_pos(true);
                self.render_now();
                self.sync_ui();
            }
        }
    }

    fn set_freeze(&mut self, enabled: bool) {
        if self.effects.freeze_enabled == enabled {
            return;
        }
        if enabled {
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.release_dxgi_capturer();
            }
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                let _ = DwmFlush();
            }
            let mon = self.current_monitor();
            let captured = capture_monitor_snapshot(&mon);
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            self.ensure_toolbar_on_top();

            if let Some(frame) = captured {
                if let Some(renderer) = self.renderer.as_mut() {
                    let _ = renderer.set_frozen_frame(Some(&frame));
                }
                self.effects.freeze_enabled = true;
            } else {
                self.effects.freeze_enabled = false;
            }
            self.sync_capture_pipeline(false);
        } else {
            self.effects.freeze_enabled = false;
            if let Some(renderer) = self.renderer.as_mut() {
                let _ = renderer.set_frozen_frame(None);
            }
            self.sync_capture_pipeline(true);
        }
        self.sync_hooks();
        self.refresh_d2d_draw_cursor_from_pos(true);
        self.render_now();
        self.sync_ui();
    }

    fn set_spotlight_enabled(&mut self, enabled: bool) {
        if self.effects.spotlight_enabled == enabled && !self.effects.spotlight_selecting {
            return;
        }
        self.effects.spotlight_enabled = enabled;
        if enabled {
            let mon = self.current_monitor();
            self.effects.cursor_norm = self.cursor_norm_on_monitor(&mon);
        } else {
            self.effects.spotlight_selecting = false;
            self.effects.draft_spotlight = None;
            self.box_select_start = None;
            if !self.drawing_mode {
                unregister_escape_hotkey(self.hwnd);
            }
            self.refresh_input_capture_state();
        }
        self.sync_hooks();
        self.refresh_d2d_draw_cursor_from_pos(true);
        self.render_now();
        self.sync_ui();
    }

    fn start_spotlight_box_select(&mut self) {
        self.effects.spotlight_selecting = true;
        self.effects.spotlight_enabled = true;
        self.effects.draft_spotlight = None;
        self.box_select_start = None;
        self.is_dragging = false;
        self.sync_lens_interaction_window();
        self.refresh_input_capture_state();
        self.ensure_toolbar_on_top();
        if !self.drawing_mode {
            register_escape_hotkey(self.hwnd);
        }
        self.sync_hooks();
        self.refresh_d2d_draw_cursor_from_pos(true);
        self.render_now();
        self.sync_ui();
    }

    fn cancel_spotlight_box_select(&mut self) {
        if !self.effects.spotlight_selecting {
            return;
        }
        self.effects.spotlight_selecting = false;
        self.effects.draft_spotlight = None;
        self.box_select_start = None;
        self.is_dragging = false;
        self.sync_drawing_hotkeys();
        self.refresh_input_capture_state();
        self.sync_lens_interaction_window();
        self.sync_hooks();
        self.refresh_d2d_draw_cursor_from_pos(true);
        self.render_now();
        self.sync_ui();
    }

    fn refresh_window_list_internal(&mut self) {
        self.available_windows = enumerate_bindable_windows();
        if self.bound_window_hwnd != 0
            && !self
                .available_windows
                .iter()
                .any(|w| w.hwnd_raw == self.bound_window_hwnd)
            && get_window_bounds(HWND(self.bound_window_hwnd as *mut _)).is_none()
        {
            self.bound_window_hwnd = 0;
            self.bound_window_title.clear();
            self.last_bound_window_bounds = None;
            self.wgc_window_fallback_hwnd = 0;
            self.sync_window_capturer_target();
        }
    }

    fn sync_window_capturer_target(&mut self) {
        let active = self.live_share_mode == LiveShareMode::Window
            && !self.effects.freeze_enabled
            && self.bound_window_hwnd != 0;
        if active {
            let allow_wgc = self.wgc_window_fallback_hwnd != self.bound_window_hwnd;
            let wgc_ok = allow_wgc
                && self
                    .renderer
                    .as_mut()
                    .is_some_and(|r| r.ensure_window_capturer(self.bound_window_hwnd));
            if wgc_ok {
                self.window_capturer.set_target(0);
            } else {
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.release_window_capturer();
                }
                self.window_capturer.set_target(self.bound_window_hwnd);
            }
        } else {
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.release_window_capturer();
            }
            self.window_capturer.set_target(0);
        }
    }

    fn ensure_live_output_window(&mut self) -> bool {
        if self.live_output.is_some() {
            return true;
        }
        let Some(renderer) = self.renderer.as_ref() else {
            return false;
        };
        let mon = self.current_monitor();
        let initial_source = self.active_live_source_rect();
        match LiveOutputWindow::new(
            self.hinstance,
            self.hwnd,
            renderer,
            &self.monitors,
            &mon,
            initial_source,
        ) {
            Ok(win) => {
                self.live_output = Some(win);
                true
            }
            Err(_) => false,
        }
    }

    fn drain_captured_window_frame(&mut self) -> bool {
        if self.bound_window_hwnd == 0 {
            return false;
        }
        let hwnd = HWND(self.bound_window_hwnd as *mut _);
        let has_wgc = self
            .renderer
            .as_ref()
            .is_some_and(|r| r.has_wgc_window_capturer(self.bound_window_hwnd));
        if has_wgc {
            let poll = self
                .renderer
                .as_mut()
                .map(|r| r.poll_window_frame(0))
                .unwrap_or(DxgiPollResult::Unavailable);
            let next_bounds = get_window_bounds(hwnd);
            let bounds_changed = next_bounds != self.last_bound_window_bounds && next_bounds.is_some();
            if let Some(bounds) = next_bounds {
                self.last_bound_window_bounds = Some(bounds);
            }
            match poll {
                DxgiPollResult::Updated => return true,
                DxgiPollResult::NoChange => return bounds_changed,
                DxgiPollResult::Unavailable => {
                    if unsafe { IsWindow(hwnd).as_bool() } {
                        self.wgc_window_fallback_hwnd = self.bound_window_hwnd;
                        self.window_capturer.set_target(self.bound_window_hwnd);
                    }
                    return false;
                }
            }
        }

        let Some(frame) = self.window_capturer.take_latest_frame(self.bound_window_hwnd) else {
            return false;
        };
        self.last_bound_window_bounds = Some(frame.bounds);
        let ok = if let Some(renderer) = self.renderer.as_mut() {
            renderer
                .update_window_bitmap(frame.width, frame.height, &frame.bgra)
                .is_ok()
        } else {
            false
        };
        self.window_capturer.recycle_buffer(frame.bgra);
        ok
    }

    fn set_live_share_mode(&mut self, mode: LiveShareMode) {
        let mon = self.current_monitor();
        self.live_share_mode = mode;

        if mode != LiveShareMode::Window {
            self.last_bound_window_bounds = None;
            self.wgc_window_fallback_hwnd = 0;
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.release_window_capturer();
            }
        }

        if mode == LiveShareMode::Window {
            self.refresh_window_list_internal();
            if self.bound_window_hwnd == 0 {
                if let Some(first) = self.available_windows.first() {
                    self.bound_window_hwnd = first.hwnd_raw;
                    self.bound_window_title = first.title.clone();
                }
            }
        }

        if mode == LiveShareMode::Region {
            if self.region_rect.width < 180 || self.region_rect.height < 180 {
                self.region_rect = default_region_for_monitor(&mon, self.region_aspect);
            } else {
                self.region_rect = clamp_region_to_monitor(self.region_rect, &mon);
            }
            if self.region_frame.is_none() {
                self.region_frame = RegionFrameWindow::new(self.hinstance, self.hwnd, &mon);
            }
            if let Some(rf) = self.region_frame.as_mut() {
                rf.set_region_and_aspect(self.region_rect, self.region_aspect, &mon);
                rf.show();
            }
        } else if let Some(rf) = self.region_frame.as_mut() {
            rf.hide();
        }

        if mode == LiveShareMode::Off {
            if let Some(out) = self.live_output.as_mut() {
                out.hide();
            }
            self.window_capturer.release();
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.release_window_capturer();
                renderer.release_window_bitmap();
            }
            self.live_output_dirty = false;
        } else {
            self.dxgi_fallback_active = false;
            if mode == LiveShareMode::Window {
                self.wgc_window_fallback_hwnd = 0;
            }
            self.sync_window_capturer_target();
            if mode == LiveShareMode::Window {
                if self
                    .renderer
                    .as_ref()
                    .is_some_and(|r| r.has_wgc_window_capturer(self.bound_window_hwnd))
                {
                    if let Some(renderer) = self.renderer.as_mut() {
                        let _ = renderer.poll_window_frame(50);
                    }
                    self.last_bound_window_bounds =
                        get_window_bounds(HWND(self.bound_window_hwnd as *mut _));
                }
                let _ = self.drain_captured_window_frame();
            }
            if self.ensure_live_output_window() {
                if let Some(out) = self.live_output.as_mut() {
                    out.reset_source_size_tracking();
                    out.show();
                }
            }
            self.live_output_dirty = true;
        }

        self.sync_capture_pipeline(true);
        self.ensure_toolbar_on_top();
        self.render_now();
        self.sync_ui();
    }

    fn set_region_aspect(&mut self, aspect: RegionAspectPreset) {
        let mon = self.current_monitor();
        self.region_aspect = aspect;
        self.region_rect = apply_aspect_to_region(self.region_rect, aspect, &mon);
        if let Some(rf) = self.region_frame.as_mut() {
            rf.set_region_and_aspect(self.region_rect, aspect, &mon);
        }
        self.live_output_dirty = true;
        if self.live_share_mode == LiveShareMode::Region {
            self.render_live_output_now();
        }
        self.persist_config();
        self.sync_ui();
    }

    fn set_region_preset_size(&mut self, w: i32, h: i32) {
        let mon = self.current_monitor();
        let next_aspect = if w * 9 == h * 16 {
            RegionAspectPreset::Landscape16x9
        } else if w * 16 == h * 9 {
            RegionAspectPreset::Portrait9x16
        } else {
            RegionAspectPreset::Free
        };
        let cx = self.region_rect.x + self.region_rect.width / 2;
        let cy = self.region_rect.y + self.region_rect.height / 2;
        self.region_aspect = next_aspect;
        self.region_rect = clamp_region_to_monitor(
            RegionRect {
                x: cx - w / 2,
                y: cy - h / 2,
                width: w,
                height: h,
            },
            &mon,
        );
        if let Some(rf) = self.region_frame.as_mut() {
            rf.set_region_and_aspect(self.region_rect, self.region_aspect, &mon);
        }
        self.live_output_dirty = true;
        if self.live_share_mode == LiveShareMode::Region {
            self.render_live_output_now();
        }
        self.persist_config();
        self.sync_ui();
    }

    fn take_screenshot(&mut self) {
        let mon = self.current_monitor();
        let mut temp_snapshot = false;

        let (source_rect, use_window) = match self.live_share_mode {
            LiveShareMode::Region => {
                let (src, _) = self.compute_live_output_source(&mon);
                (Some(src), false)
            }
            LiveShareMode::Window if self.bound_window_hwnd != 0 => {
                let _ = self.drain_captured_window_frame();
                let (src, use_w) = self.compute_live_output_source(&mon);
                (Some(src), use_w)
            }
            _ => (
                Some((0.0, 0.0, mon.width.max(1) as f32, mon.height.max(1) as f32)),
                false,
            ),
        };

        if !use_window && !self.effects.freeze_enabled {
            let need_temp = self
                .renderer
                .as_ref()
                .map(|r| !r.has_dxgi_frame() && !r.has_snapshot_frame())
                .unwrap_or(false);
            if need_temp {
                self.capture_clean_zoom_snapshot();
                temp_snapshot = true;
            }
        }

        let rendered = if let Some(renderer) = self.renderer.as_mut() {
            renderer
                .render_screenshot_frame(
                    source_rect,
                    use_window && !self.effects.freeze_enabled,
                    &self.annotations,
                    &self.effects,
                    &mon,
                )
                .ok()
        } else {
            None
        };

        if temp_snapshot && self.effects.zoom_mode == ZoomMode::Off && self.live_share_mode == LiveShareMode::Off {
            if let Some(renderer) = self.renderer.as_mut() {
                let _ = renderer.set_snapshot_frame(None);
            }
        }

        if let Some(frame) = rendered {
            if let Some(saved_path) = save_and_copy_screenshot(&frame) {
                self.last_screenshot_path = Some(saved_path);
            }
            self.last_screenshot_at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or_else(|_| self.last_screenshot_at.saturating_add(1));
            self.sync_ui();
        }
    }

    fn select_monitor(&mut self, monitor_id: usize) {
        if monitor_id >= self.monitors.len() {
            return;
        }
        if self.effects.freeze_enabled {
            self.set_freeze(false);
        }
        self.active_monitor_id = monitor_id;
        let mon = self.current_monitor();
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                mon.x,
                mon.y,
                mon.width,
                mon.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }

        // Destroy old LiveOutputWindow before replacing OverlayRenderer (its D2D context belongs to the old D2D device)
        let was_live = self.live_share_mode != LiveShareMode::Off;
        self.live_output = None;
        self.lens_frame = None;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.release_dxgi_capturer();
        }
        if let Ok(new_renderer) = OverlayRenderer::new(self.hwnd, &mon) {
            self.renderer = Some(new_renderer);
        } else if let Some(renderer) = self.renderer.as_mut() {
            let _ = renderer.resize(mon.width as u32, mon.height as u32);
        }

        self.region_rect = default_region_for_monitor(&mon, self.region_aspect);
        if let Some(rf) = self.region_frame.as_mut() {
            rf.set_region_and_aspect(self.region_rect, self.region_aspect, &mon);
        }
        if was_live && self.ensure_live_output_window() {
            if let Some(out) = self.live_output.as_mut() {
                out.show();
            }
        }

        self.dxgi_fallback_active = false;
        self.sync_capture_pipeline(true);
        self.sync_lens_interaction_window();
        self.ensure_toolbar_on_top();
        self.render_now();
        self.persist_config();
        self.sync_ui();
    }

    fn refresh_monitors(&mut self) {
        self.monitors = enumerate_monitors();
        if self.active_monitor_id >= self.monitors.len() {
            self.active_monitor_id = 0;
        }
        self.select_monitor(self.active_monitor_id);
    }

    fn drain_commands(&mut self) {
        let cmds: Vec<EngineCommand> = self.cmd_rx.try_iter().collect();
        for cmd in cmds {
            match cmd {
                EngineCommand::SetDrawingMode(enabled) => self.set_drawing_mode(enabled),
                EngineCommand::SetTool(tool) => self.set_tool(tool),
                EngineCommand::SetColor(hex) => {
                    self.color_hex = hex;
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetStrokeWidth(w) => {
                    let clamped = w.clamp(1.0, 32.0);
                    if self.active_tool == ToolKind::Highlighter {
                        self.highlighter_width = (clamped * 3.0).clamp(8.0, 48.0);
                    } else {
                        self.stroke_width = clamped;
                    }
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetHighlighterWidth(w) => {
                    self.highlighter_width = w.clamp(8.0, 48.0);
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetPaletteColor(idx, hex) => {
                    if idx < self.palette.len() && hex.trim().starts_with('#') && hex.trim().len() >= 7 {
                        let normalized = hex.trim().to_uppercase();
                        self.palette[idx] = normalized.clone();
                        self.color_hex = normalized;
                        self.persist_config();
                        self.sync_ui();
                    }
                }
                EngineCommand::ResetPalette => {
                    self.palette = default_palette();
                    if !self.palette.is_empty() {
                        self.color_hex = self.palette[0].clone();
                    }
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetAutoClear(enabled) => {
                    self.auto_clear_on_click_through = enabled;
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::Undo => {
                    if self.annotations.undo() {
                        self.render_now();
                        self.sync_ui();
                    }
                }
                EngineCommand::Redo => {
                    if self.annotations.redo() {
                        self.render_now();
                        self.sync_ui();
                    }
                }
                EngineCommand::Clear => {
                    if self.annotations.clear() {
                        self.render_now();
                        self.sync_ui();
                    }
                }
                EngineCommand::SelectMonitor(id) => self.select_monitor(id),
                EngineCommand::RefreshMonitors => self.refresh_monitors(),
                EngineCommand::SetZoomMode(mode) => self.set_zoom_mode(mode),
                EngineCommand::SetZoomCaptureMode(mode) => {
                    self.effects.zoom_capture_mode = mode;
                    self.dxgi_fallback_active = false;
                    self.sync_capture_pipeline(true);
                    self.refresh_d2d_draw_cursor_from_pos(true);
                    self.render_now();
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::RefreshZoomSnapshot => {
                    if self.effects.zoom_mode != ZoomMode::Off && !self.effects.freeze_enabled {
                        self.capture_clean_zoom_snapshot();
                        self.render_now();
                    }
                }
                EngineCommand::SetZoomFactor(factor) => {
                    self.effects.target_zoom_factor = factor.clamp(1.25, 6.0);
                    self.effects.current_zoom_factor = self.effects.target_zoom_factor;
                    self.effects.pulse_zoom_badge();
                    self.render_now();
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::StepZoomFactor(delta) => {
                    if self.effects.step_zoom(delta) {
                        self.render_now();
                        self.persist_config();
                        self.sync_ui();
                    }
                }
                EngineCommand::SetZoomLocked(locked) => {
                    self.effects.zoom_locked = locked;
                    if !locked {
                        let mon = self.current_monitor();
                        self.effects.cursor_norm = self.cursor_norm_on_monitor(&mon);
                    }
                    self.effects.pulse_zoom_badge();
                    self.sync_hooks();
                    self.sync_lens_interaction_window();
                    self.render_now();
                    self.sync_ui();
                }
                EngineCommand::SetLensSize(size) => {
                    self.effects.lens_size = size.clamp(160.0, 900.0);
                    self.sync_lens_interaction_window();
                    self.render_now();
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::StepLensSize(delta) => {
                    if self.effects.step_lens_size(delta) {
                        self.sync_lens_interaction_window();
                        self.render_now();
                        self.persist_config();
                        self.sync_ui();
                    }
                }
                EngineCommand::SetLensDimensions(w, h) => {
                    self.effects.lens_width = w.clamp(160.0, 1200.0);
                    self.effects.lens_height = h.clamp(140.0, 900.0);
                    self.sync_lens_interaction_window();
                    self.render_now();
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetLensShape(shape) => {
                    self.effects.lens_shape = shape;
                    self.sync_lens_interaction_window();
                    self.render_now();
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetFreeze(enabled) => self.set_freeze(enabled),
                EngineCommand::SetSpotlightEnabled(enabled) => self.set_spotlight_enabled(enabled),
                EngineCommand::SetSpotlightShape(shape) => {
                    self.effects.spotlight_shape = shape;
                    self.render_now();
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::StartSpotlightBoxSelect => self.start_spotlight_box_select(),
                EngineCommand::UnlockSpotlight => {
                    self.effects.spotlight_locked = false;
                    self.effects.fixed_spotlight = None;
                    self.effects.spotlight_selecting = false;
                    self.effects.draft_spotlight = None;
                    self.refresh_input_capture_state();
                    self.sync_hooks();
                    self.render_now();
                    self.sync_ui();
                }
                EngineCommand::SetSpotlightRadius(r) => {
                    self.effects.spotlight_radius = r.clamp(50.0, 520.0);
                    self.render_now();
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetSpotlightOpacity(op) => {
                    self.effects.spotlight_opacity = op.clamp(0.15, 0.95);
                    self.render_now();
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetSpotlightFeather(f) => {
                    self.effects.spotlight_feather = f.clamp(0.0, 120.0);
                    self.render_now();
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetLiveShareMode(mode) => self.set_live_share_mode(mode),
                EngineCommand::SetRegionAspect(aspect) => self.set_region_aspect(aspect),
                EngineCommand::SetRegionPresetSize(w, h) => self.set_region_preset_size(w, h),
                EngineCommand::RefreshWindowList => {
                    self.refresh_window_list_internal();
                    self.sync_ui();
                }
                EngineCommand::BindWindow(hwnd_raw) => {
                    self.bound_window_hwnd = hwnd_raw;
                    self.last_bound_window_bounds = None;
                    self.wgc_window_fallback_hwnd = 0;
                    if let Some(out) = self.live_output.as_mut() {
                        out.reset_source_size_tracking();
                    }
                    if let Some(info) = self
                        .available_windows
                        .iter()
                        .find(|w| w.hwnd_raw == hwnd_raw)
                    {
                        self.bound_window_title = info.title.clone();
                    }
                    if self.live_share_mode != LiveShareMode::Window {
                        self.set_live_share_mode(LiveShareMode::Window);
                    } else {
                        self.sync_window_capturer_target();
                        if self
                            .renderer
                            .as_ref()
                            .is_some_and(|r| r.has_wgc_window_capturer(self.bound_window_hwnd))
                        {
                            if let Some(renderer) = self.renderer.as_mut() {
                                let _ = renderer.poll_window_frame(50);
                            }
                            self.last_bound_window_bounds =
                                get_window_bounds(HWND(self.bound_window_hwnd as *mut _));
                        }
                        let _ = self.drain_captured_window_frame();
                        self.live_output_dirty = true;
                        self.render_live_output_now();
                        self.sync_ui();
                    }
                }
                EngineCommand::SendLiveOutputToBottom => {
                    if let Some(out) = self.live_output.as_ref() {
                        out.send_to_bottom();
                    }
                }
                EngineCommand::ResetLiveOutputPosition => {
                    let mon = self.current_monitor();
                    let src = self.active_live_source_rect();
                    if let Some(out) = self.live_output.as_mut() {
                        out.reset_position(&self.monitors, &mon, src);
                    }
                }
                EngineCommand::TakeScreenshot => self.take_screenshot(),
                EngineCommand::SetHotkey(action, combo) => {
                    match validate_hotkey_change(&self.hotkeys, &action, &combo) {
                        Ok(canonical) => {
                            self.hotkeys.insert(action, canonical);
                            self.hotkey_error = None;
                            self.hotkey_conflicts = register_global_hotkeys(self.hwnd, &self.hotkeys);
                            self.persist_config();
                        }
                        Err(msg) => {
                            self.hotkey_error = Some(msg);
                        }
                    }
                    self.sync_ui();
                }
                EngineCommand::ResetHotkeys => {
                    self.hotkeys = default_hotkey_map();
                    self.hotkey_error = None;
                    self.hotkey_conflicts = register_global_hotkeys(self.hwnd, &self.hotkeys);
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetLaunchAtStartup(enabled) => {
                    let ok = apply_launch_at_startup(enabled);
                    self.launch_at_startup = if ok { enabled } else { query_launch_at_startup() };
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::ResetAllConfig => {
                    let _ = apply_launch_at_startup(false);
                    let cfg = AppConfig::default();

                    self.color_hex = cfg.color_hex.clone();
                    self.stroke_width = cfg.stroke_width;
                    self.highlighter_width = cfg.highlighter_width;
                    self.palette = cfg.palette.clone();
                    self.auto_clear_on_click_through = cfg.auto_clear_on_click_through;
                    self.launch_at_startup = false;
                    self.hotkeys = cfg.hotkeys.clone();
                    self.hotkey_error = None;

                    self.effects.zoom_capture_mode = cfg.zoom_capture_mode;
                    self.effects.target_zoom_factor = cfg.zoom_factor;
                    self.effects.current_zoom_factor = cfg.zoom_factor;
                    self.effects.lens_size = cfg.lens_size;
                    self.effects.lens_width = cfg.lens_width;
                    self.effects.lens_height = cfg.lens_height;
                    self.effects.lens_shape = cfg.lens_shape;
                    self.effects.spotlight_shape = cfg.spotlight_shape;
                    self.effects.spotlight_radius = cfg.spotlight_radius;
                    self.effects.spotlight_opacity = cfg.spotlight_opacity;
                    self.effects.spotlight_feather = cfg.spotlight_feather;

                    let mon = self.current_monitor();
                    self.region_aspect = cfg.region_aspect;
                    self.region_rect = default_region_for_monitor(&mon, self.region_aspect);
                    if let Some(rf) = self.region_frame.as_mut() {
                        rf.set_region_and_aspect(self.region_rect, self.region_aspect, &mon);
                    }

                    {
                        let mut ui = self.shared.ui.write();
                        ui.hide_toolbar_from_capture = cfg.hide_toolbar_from_capture;
                        ui.toolbar_collapsed = cfg.toolbar_collapsed;
                        ui.settings_always_on_top = cfg.settings_always_on_top;
                        ui.orientation = cfg.orientation.clone();
                        ui.theme = cfg.theme.clone();
                    }
                    *self.shared.config.write() = cfg;
                    self.hotkey_conflicts = register_global_hotkeys(self.hwnd, &self.hotkeys);
                    self.persist_config();
                    self.sync_capture_pipeline(true);
                    self.sync_lens_interaction_window();
                    self.render_now();
                    self.sync_ui();
                }
                EngineCommand::PrepareForSettings => {
                    if self.effects.spotlight_selecting {
                        self.cancel_spotlight_box_select();
                    }
                    self.set_drawing_mode(false);
                    self.refresh_window_list_internal();
                    self.ensure_toolbar_on_top();
                    self.sync_ui();
                }
                EngineCommand::RefreshPermissions => {}
                EngineCommand::Shutdown => {
                    self.persist_config();
                    self.shared.flush_config_sync();
                    self.quit_requested = true;
                    unsafe {
                        let _ = DestroyWindow(self.hwnd);
                    }
                }
            }
        }
    }

    fn handle_hotkey(&mut self, id: i32) {
        match id {
            HK_TOGGLE_DRAW => self.set_drawing_mode(!self.drawing_mode),
            HK_CLEAR => {
                if self.annotations.clear() {
                    self.render_now();
                    self.sync_ui();
                }
            }
            HK_TOGGLE_TOOLBAR => {
                if let Some(win) = self.app.get_webview_window("toolbar") {
                    let visible = win.is_visible().unwrap_or(true);
                    if visible {
                        let _ = win.hide();
                    } else {
                        let _ = win.show();
                    }
                    self.shared.ui.write().toolbar_visible = !visible;
                    self.sync_ui();
                }
            }
            HK_TOGGLE_LOCAL_ZOOM => {
                let next = if self.effects.zoom_mode == ZoomMode::LocalLens && !self.effects.zoom_closing {
                    ZoomMode::Off
                } else {
                    ZoomMode::LocalLens
                };
                self.set_zoom_mode(next);
            }
            HK_TOGGLE_FREEZE => self.set_freeze(!self.effects.freeze_enabled),
            HK_TOGGLE_SPOTLIGHT => self.set_spotlight_enabled(!self.effects.spotlight_enabled),
            HK_SPOTLIGHT_BOX => {
                if self.effects.spotlight_locked {
                    self.effects.spotlight_locked = false;
                    self.effects.fixed_spotlight = None;
                    self.sync_hooks();
                    self.render_now();
                    self.sync_ui();
                } else {
                    self.start_spotlight_box_select();
                }
            }
            HK_ZOOM_IN => {
                if self.effects.zoom_mode == ZoomMode::LocalLens
                    && !self.effects.zoom_closing
                    && self.effects.step_zoom(0.25)
                {
                    self.render_now();
                    self.persist_config();
                    self.sync_ui();
                }
            }
            HK_ZOOM_OUT => {
                if self.effects.zoom_mode == ZoomMode::LocalLens
                    && !self.effects.zoom_closing
                    && self.effects.step_zoom(-0.25)
                {
                    self.render_now();
                    self.persist_config();
                    self.sync_ui();
                }
            }
            HK_TOGGLE_ZOOM_LOCK => {
                if self.effects.zoom_mode == ZoomMode::LocalLens && !self.effects.zoom_closing {
                    self.effects.zoom_locked = !self.effects.zoom_locked;
                    if !self.effects.zoom_locked {
                        let mon = self.current_monitor();
                        self.effects.cursor_norm = self.cursor_norm_on_monitor(&mon);
                    }
                    self.effects.pulse_zoom_badge();
                    self.sync_hooks();
                    self.sync_lens_interaction_window();
                    self.render_now();
                    self.sync_ui();
                }
            }
            HK_REFRESH_ZOOM_SNAPSHOT => {
                if (self.effects.zoom_mode != ZoomMode::Off
                    || self.live_share_mode == LiveShareMode::Region)
                    && !self.effects.freeze_enabled
                {
                    self.capture_clean_zoom_snapshot();
                    self.render_now();
                }
            }
            HK_TOGGLE_LIVE_OUTPUT => {
                let next = if self.live_share_mode == LiveShareMode::Off {
                    LiveShareMode::Region
                } else {
                    LiveShareMode::Off
                };
                self.set_live_share_mode(next);
            }
            HK_SCREENSHOT => self.take_screenshot(),
            HK_UNDO => {
                if self.annotations.undo() {
                    self.render_now();
                    self.sync_ui();
                }
            }
            HK_REDO => {
                if self.annotations.redo() {
                    self.render_now();
                    self.sync_ui();
                }
            }
            HK_ESC => {
                if self.effects.spotlight_selecting {
                    self.cancel_spotlight_box_select();
                }
            }
            HK_TOOL_1 => self.set_tool(ToolKind::Pen),
            HK_TOOL_2 => self.set_tool(ToolKind::Highlighter),
            HK_TOOL_3 => self.set_tool(ToolKind::Line),
            HK_TOOL_4 => self.set_tool(ToolKind::Arrow),
            HK_TOOL_5 => self.set_tool(ToolKind::Rect),
            HK_TOOL_6 => self.set_tool(ToolKind::Ellipse),
            HK_TOOL_7 => self.set_tool(ToolKind::Eraser),
            HK_TOOL_8 => self.set_tool(ToolKind::Laser),
            HK_TOOL_9 => self.set_tool(ToolKind::Number),
            _ => {}
        }
    }

    fn pointer_visual_px(&self, lparam: LPARAM) -> (f32, f32) {
        let x = (lparam.0 & 0xFFFF) as i16 as f32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        (x, y)
    }

    fn pointer_screen_norm(&self, lparam: LPARAM) -> NormPoint {
        let mon = self.current_monitor();
        let (vx, vy) = self.pointer_visual_px(lparam);
        NormPoint::from_px(vx, vy, mon.width as f32, mon.height as f32)
    }

    fn map_visual_to_desktop_norm(
        &self,
        vx: f32,
        vy: f32,
        space: StrokeCoordSpace,
    ) -> NormPoint {
        let mon = self.current_monitor();
        let w = mon.width as f32;
        let h = mon.height as f32;
        match space {
            StrokeCoordSpace::Screen1x => NormPoint::from_px(vx, vy, w, h),
            StrokeCoordSpace::LocalLensZoom => {
                let (_dest, _src, t) = lens_transform(&mon, &self.effects);
                let (dx, dy) = t.visual_to_desktop(vx, vy);
                NormPoint::from_px(dx, dy, w, h)
            }
        }
    }

    fn choose_stroke_space(&self, vx: f32, vy: f32) -> StrokeCoordSpace {
        match self.effects.zoom_mode {
            ZoomMode::Off => StrokeCoordSpace::Screen1x,
            ZoomMode::LocalLens => {
                if self.effects.zoom_closing {
                    return StrokeCoordSpace::Screen1x;
                }
                let mon = self.current_monitor();
                let (dest, _, _) = lens_transform(&mon, &self.effects);
                if is_visual_point_in_lens(dest, self.effects.lens_shape, vx, vy) {
                    StrokeCoordSpace::LocalLensZoom
                } else {
                    StrokeCoordSpace::Screen1x
                }
            }
        }
    }

    fn on_lbutton_down(&mut self, lparam: LPARAM) {
        if self.effects.spotlight_selecting {
            unsafe {
                SetCapture(self.hwnd);
            }
            let pt = self.pointer_screen_norm(lparam);
            self.is_dragging = true;
            self.box_select_start = Some((pt.x, pt.y));
            self.effects.draft_spotlight = Some(NormRect::new(pt.x, pt.y, pt.x, pt.y));
            self.render_now();
            return;
        }

        if !self.drawing_mode {
            return;
        }

        let (vx, vy) = self.pointer_visual_px(lparam);
        let mon = self.current_monitor();

        // In Drawing mode with magnifier active, border/corner/top-grip (or Alt+drag inside) resizes/moves the viewport
        if self.effects.zoom_mode == ZoomMode::LocalLens && !self.effects.zoom_closing {
            let (dest, _, _) = lens_transform(&mon, &self.effects);
            let zone = hit_test_lens(dest, self.effects.lens_shape, mon.dpi_scale, vx, vy);
            let alt_held = unsafe { GetKeyState(VK_MENU.0 as i32) < 0 };
            if zone.is_border_or_grip() || (zone == LensHitZone::Interior && alt_held) {
                let drag_zone = if zone == LensHitZone::Interior {
                    LensHitZone::MoveGrip
                } else {
                    zone
                };
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.lens_drag_in_draw = Some(LensDrawDragState {
                    zone: drag_zone,
                    start_px: (vx, vy),
                    start_norm: self.effects.lens_norm,
                    start_w: self.effects.lens_width,
                    start_h: self.effects.lens_height,
                    start_size: self.effects.lens_size,
                });
                return;
            }
            if !self.effects.zoom_locked {
                self.effects.zoom_locked = true;
                self.effects.current_zoom_factor = self.effects.target_zoom_factor;
            }
        }

        unsafe {
            SetCapture(self.hwnd);
        }
        self.is_dragging = true;
        self.stroke_space = self.choose_stroke_space(vx, vy);
        let pt = self.map_visual_to_desktop_norm(vx, vy, self.stroke_space);
        let zoom_div = match self.stroke_space {
            StrokeCoordSpace::Screen1x => 1.0,
            StrokeCoordSpace::LocalLensZoom => self.effects.current_zoom_factor.max(1.0),
        };

        if self.active_tool == ToolKind::Eraser {
            let hit_r = (14.0 * mon.dpi_scale) / zoom_div;
            if self
                .annotations
                .erase_at(pt, hit_r, mon.width as f32, mon.height as f32)
            {
                self.render_now();
            }
            self.sync_ui();
            return;
        }

        let color = parse_hex_color(&self.color_hex);
        if self.active_tool == ToolKind::Laser {
            let effective_width = (self.stroke_width / zoom_div).max(2.0);
            self.annotations.begin_laser(pt, color, effective_width);
            self.render_now();
            return;
        }
        let base_width = if self.active_tool == ToolKind::Highlighter {
            self.highlighter_width
        } else {
            self.stroke_width
        };
        let effective_width = (base_width / zoom_div).max(0.8);
        self.annotations
            .begin_stroke(self.active_tool, pt, color, effective_width);
        self.render_now();
        self.sync_ui();
    }

    fn on_mouse_move(&mut self, lparam: LPARAM) {
        if let Some(drag) = self.lens_drag_in_draw {
            let (vx, vy) = self.pointer_visual_px(lparam);
            let mon = self.current_monitor();
            let (next_norm, next_w, next_h, next_size) = apply_lens_drag(
                drag.start_norm,
                drag.start_w,
                drag.start_h,
                drag.start_size,
                self.effects.lens_shape,
                drag.zone,
                drag.start_px,
                (vx, vy),
                &mon,
            );
            self.effects.lens_norm = next_norm;
            self.effects.lens_width = next_w;
            self.effects.lens_height = next_h;
            self.effects.lens_size = next_size;
            self.render_throttled();
            return;
        }

        if self.effects.spotlight_selecting && self.is_dragging {
            let _ = self.refresh_d2d_draw_cursor_from_pos(false);
            if let Some((sx, sy)) = self.box_select_start {
                let pt = self.pointer_screen_norm(lparam);
                self.effects.draft_spotlight = Some(NormRect::new(sx, sy, pt.x, pt.y));
                self.render_throttled();
            }
            return;
        }

        if !self.drawing_mode || !self.is_dragging {
            if (self.drawing_mode || self.effects.spotlight_selecting)
                && self.refresh_d2d_draw_cursor_from_pos(false)
            {
                self.render_throttled();
            }
            return;
        }
        let _ = self.refresh_d2d_draw_cursor_from_pos(false);
        let (vx, vy) = self.pointer_visual_px(lparam);
        let pt = self.map_visual_to_desktop_norm(vx, vy, self.stroke_space);
        let mon = self.current_monitor();
        let w = mon.width as f32;
        let h = mon.height as f32;

        if self.active_tool == ToolKind::Eraser {
            let zoom_div = match self.stroke_space {
                StrokeCoordSpace::Screen1x => 1.0,
                StrokeCoordSpace::LocalLensZoom => self.effects.current_zoom_factor.max(1.0),
            };
            let hit_r = (14.0 * mon.dpi_scale) / zoom_div;
            if self.annotations.erase_at(pt, hit_r, w, h) {
                self.render_throttled();
                self.sync_ui();
            }
            return;
        }

        if self.active_tool == ToolKind::Laser {
            if self.annotations.update_laser(pt, w, h) {
                self.render_throttled();
            }
            return;
        }

        let shift_held = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
        if self.annotations.update_stroke(pt, shift_held, w, h) {
            self.render_throttled();
        }
    }

    fn on_lbutton_up(&mut self, lparam: LPARAM) {
        if self.lens_drag_in_draw.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
            self.sync_lens_interaction_window();
            self.persist_config();
            self.refresh_d2d_draw_cursor_from_pos(true);
            self.render_now();
            self.sync_ui();
            return;
        }

        if !self.is_dragging {
            return;
        }
        self.is_dragging = false;
        unsafe {
            let _ = ReleaseCapture();
        }

        if self.effects.spotlight_selecting {
            let mon = self.current_monitor();
            if let Some((sx, sy)) = self.box_select_start.take() {
                let pt = self.pointer_screen_norm(lparam);
                let dx_px = (pt.x - sx).abs() * mon.width as f32;
                let dy_px = (pt.y - sy).abs() * mon.height as f32;
                if dx_px >= 24.0 && dy_px >= 24.0 {
                    self.effects.fixed_spotlight = Some(NormRect::new(sx, sy, pt.x, pt.y));
                    self.effects.spotlight_locked = true;
                    self.effects.spotlight_enabled = true;
                }
            }
            self.effects.draft_spotlight = None;
            self.effects.spotlight_selecting = false;
            self.sync_drawing_hotkeys();
            self.refresh_input_capture_state();
            self.sync_lens_interaction_window();
            self.sync_hooks();
            self.render_now();
            self.sync_ui();
            return;
        }

        if self.active_tool == ToolKind::Laser {
            self.annotations.end_laser();
            self.render_now();
            return;
        }

        if self.active_tool != ToolKind::Eraser {
            let mon = self.current_monitor();
            self.annotations
                .end_stroke(mon.width as f32, mon.height as f32);
            self.render_now();
            self.sync_ui();
        }
    }

    fn on_rbutton_up(&mut self) {
        if self.effects.spotlight_selecting {
            if self.is_dragging {
                self.is_dragging = false;
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            self.cancel_spotlight_box_select();
            return;
        }

        if self.lens_drag_in_draw.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
            self.sync_lens_interaction_window();
            self.render_now();
            return;
        }

        if self.is_dragging {
            self.is_dragging = false;
            unsafe {
                let _ = ReleaseCapture();
            }
            self.annotations.cancel_draft();
            self.annotations.end_laser();
            self.render_now();
        }
    }

    fn on_mouse_wheel(&mut self, wparam: WPARAM) {
        let ctrl_held = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
        if !ctrl_held {
            return;
        }
        let raw_delta = (wparam.0 >> 16) as u16 as i16;
        let delta = if raw_delta > 0 {
            (raw_delta / 120).max(1)
        } else if raw_delta < 0 {
            (raw_delta / 120).min(-1)
        } else {
            0
        };
        if delta == 0 {
            return;
        }
        if self.effects.adjust_by_wheel(delta as i32) {
            self.render_now();
            self.persist_config();
            self.sync_ui();
            return;
        }
        if !self.drawing_mode {
            return;
        }
        if self.active_tool == ToolKind::Highlighter {
            self.highlighter_width = (self.highlighter_width + delta as f32 * 2.0).clamp(8.0, 48.0);
        } else {
            self.stroke_width = (self.stroke_width + delta as f32).clamp(1.0, 32.0);
        }
        self.sync_ui();
    }

    fn on_wheel_hook_adjust(&mut self, wparam: WPARAM, lparam: LPARAM) {
        let delta_steps = wparam.0 as isize as i32;
        if lparam.0 == 1
            && self.effects.zoom_mode == ZoomMode::LocalLens
            && !self.effects.zoom_closing
        {
            if self.effects.step_lens_size(delta_steps as f32 * 30.0) {
                self.sync_lens_interaction_window();
                self.render_now();
                self.persist_config();
                self.sync_ui();
            }
            return;
        }
        if self.effects.adjust_by_wheel(delta_steps) {
            self.render_now();
            self.persist_config();
            self.sync_ui();
        }
    }

    fn on_lens_interact(&mut self) {
        let Some(snap) = self.lens_frame.as_ref().map(|lf| lf.take_proxy_update()) else {
            return;
        };
        let hover_changed = self.effects.lens_hovered != snap.hovered;
        self.effects.lens_hovered = snap.hovered;

        if snap.geom_dirty {
            self.effects.lens_norm = snap.lens_norm;
            self.effects.lens_width = snap.lens_width;
            self.effects.lens_height = snap.lens_height;
            self.effects.lens_size = snap.lens_size;
            self.sync_lens_interaction_window();
        }
        if snap.commit_persist {
            self.persist_config();
            self.sync_ui();
            self.render_now();
        } else if snap.geom_dirty {
            self.render_throttled();
        } else if hover_changed {
            self.render_now();
        }
    }

    /// Runs once per DWM VSync frame when zoom follow, DXGI stream, spotlight follow, or live share is active.
    fn on_vsync_tick(&mut self) {
        let now = std::time::Instant::now();
        let dt_secs = now
            .saturating_duration_since(self.last_tick_at)
            .as_secs_f32()
            .clamp(0.001, 0.05);
        self.last_tick_at = now;

        let mon = self.current_monitor();
        let mut desktop_updated = false;
        if self.wants_dxgi_desktop_stream() {
            let ignore = self.live_output_ignore_rect(&mon);
            let poll = self
                .renderer
                .as_mut()
                .map(|r| r.poll_dxgi_frame(&mon, 0, ignore))
                .unwrap_or(DxgiPollResult::Unavailable);
            match poll {
                DxgiPollResult::Updated => {
                    desktop_updated = true;
                }
                DxgiPollResult::NoChange => {}
                DxgiPollResult::Unavailable => {
                    self.dxgi_fallback_active = true;
                    self.set_overlay_capture_excluded(self.should_exclude_overlay());
                    let need_snap = self
                        .renderer
                        .as_ref()
                        .map(|r| !r.has_snapshot_frame())
                        .unwrap_or(false);
                    if need_snap {
                        self.capture_clean_zoom_snapshot();
                    }
                    desktop_updated = true;
                }
            }
        }

        let mut window_updated = false;
        if self.live_share_mode == LiveShareMode::Window && !self.effects.freeze_enabled {
            window_updated = self.drain_captured_window_frame();
        }

        let mut pt = POINT::default();
        let (cx, cy) = unsafe {
            if GetCursorPos(&mut pt).is_ok() {
                (
                    normalize_cursor_pixel(pt.x as f32, mon.x as f32, mon.width as f32),
                    normalize_cursor_pixel(pt.y as f32, mon.y as f32, mon.height as f32),
                )
            } else {
                self.effects.cursor_norm
            }
        };
        let over_ui = self.is_cursor_over_ui(pt);
        let pause_zoom_follow = over_ui
            || self.is_dragging
            || self.lens_drag_in_draw.is_some()
            || self.effects.zoom_locked
            || self.effects.spotlight_selecting;

        let anim_step = self
            .effects
            .step_animation(cx, cy, dt_secs, pause_zoom_follow);
        if anim_step.zoom_closed {
            self.sync_hooks();
            self.sync_capture_pipeline(false);
            self.sync_lens_interaction_window();
            self.sync_drawing_hotkeys();
            self.sync_ui();
        }

        let next_cursor = if self.should_use_d2d_draw_cursor(pt) {
            Some(((pt.x - mon.x) as f32, (pt.y - mon.y) as f32))
        } else {
            None
        };
        let cursor_changed = next_cursor != self.d2d_draw_cursor_px;
        if cursor_changed {
            self.d2d_draw_cursor_px = next_cursor;
        }

        let laser_dirty = self.annotations.tick_laser(dt_secs);

        let overlay_needs_render = self.render_pending
            || laser_dirty
            || anim_step.dirty
            || anim_step.zoom_closed
            || cursor_changed
            || (desktop_updated && self.effects.zoom_mode != ZoomMode::Off);

        if overlay_needs_render {
            self.render_now();
        } else if (desktop_updated && self.live_share_mode == LiveShareMode::Region)
            || window_updated
            || self.live_output_dirty
        {
            self.render_live_output_now();
        }
    }
}

pub fn start_overlay_engine(app: AppHandle, shared: Arc<SharedAppState>) {
    let (tx, rx) = mpsc::channel();
    shared.attach_engine(tx);

    let cfg = shared.config.read().clone();
    let monitors = enumerate_monitors();
    let initial_monitor_id = cfg
        .preferred_monitor_name
        .as_ref()
        .and_then(|name| monitors.iter().position(|m| &m.name == name))
        .unwrap_or(0);
    {
        let mut ui = shared.ui.write();
        ui.monitors = monitors.clone();
        ui.active_monitor_id = initial_monitor_id;
    }

    std::thread::Builder::new()
        .name("spotink-overlay-engine".to_string())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

            let hinstance = GetModuleHandleW(None).unwrap_or_default();
            let class_name = w!("SpotInkOverlayWindowClass");

            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(overlay_wnd_proc),
                hInstance: hinstance.into(),
                hIcon: load_native_app_icon(false).unwrap_or_default(),
                hIconSm: load_native_app_icon(true).unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let initial_mon = monitors
                .get(initial_monitor_id)
                .cloned()
                .or_else(|| monitors.first().cloned())
                .unwrap_or(MonitorInfo {
                    id: 0,
                    handle_raw: 0,
                    name: "主显示器".to_string(),
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                    dpi_scale: 1.0,
                    is_primary: true,
                });
            let initial_region = match cfg.last_region_rect {
                Some(saved) => clamp_region_to_monitor(saved, &initial_mon),
                None => default_region_for_monitor(&initial_mon, cfg.region_aspect),
            };

            let mut effects = EffectState::new();
            effects.zoom_capture_mode = cfg.zoom_capture_mode;
            effects.target_zoom_factor = cfg.zoom_factor;
            effects.current_zoom_factor = cfg.zoom_factor;
            effects.lens_size = cfg.lens_size;
            effects.lens_width = cfg.lens_width;
            effects.lens_height = cfg.lens_height;
            effects.lens_shape = cfg.lens_shape;
            effects.spotlight_shape = cfg.spotlight_shape;
            effects.spotlight_radius = cfg.spotlight_radius;
            effects.spotlight_opacity = cfg.spotlight_opacity;
            effects.spotlight_feather = cfg.spotlight_feather;

            let now = std::time::Instant::now();
            let mut runtime = Box::new(EngineRuntime {
                app,
                shared: shared.clone(),
                cmd_rx: rx,
                hinstance,
                hwnd: HWND::default(),
                renderer: None,
                annotations: AnnotationEngine::new(),
                effects,
                drawing_mode: false,
                active_tool: ToolKind::Pen,
                color_hex: cfg.color_hex,
                stroke_width: cfg.stroke_width,
                highlighter_width: cfg.highlighter_width,
                auto_clear_on_click_through: cfg.auto_clear_on_click_through,
                monitors,
                active_monitor_id: initial_monitor_id,
                is_dragging: false,
                lens_drag_in_draw: None,
                lens_frame: None,
                box_select_start: None,
                stroke_space: StrokeCoordSpace::Screen1x,
                d2d_draw_cursor_px: None,
                last_render_at: now,
                last_tick_at: now,
                render_pending: false,
                overlay_excluded_from_capture: false,
                dxgi_fallback_active: false,
                quit_requested: false,
                live_share_mode: LiveShareMode::Off,
                region_aspect: cfg.region_aspect,
                region_rect: initial_region,
                region_frame: None,
                live_output: None,
                bound_window_hwnd: 0,
                bound_window_title: String::new(),
                last_bound_window_bounds: None,
                wgc_window_fallback_hwnd: 0,
                window_capturer: AsyncWindowCapturer::new(),
                available_windows: enumerate_bindable_windows(),
                last_screenshot_path: None,
                last_screenshot_at: 0,
                live_output_dirty: false,
                last_region_ui_sync: now,
                palette: cfg.palette,
                launch_at_startup: cfg.launch_at_startup,
                hotkeys: cfg.hotkeys,
                hotkey_conflicts: BTreeMap::new(),
                hotkey_error: None,
            });

            let runtime_ptr: *mut EngineRuntime = &mut *runtime;

            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE,
                class_name,
                w!("SpotInk Overlay"),
                WS_POPUP,
                initial_mon.x,
                initial_mon.y,
                initial_mon.width,
                initial_mon.height,
                None,
                None,
                hinstance,
                Some(runtime_ptr as *const _),
            )
            .expect("create overlay window");

            runtime.hwnd = hwnd;
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_APP_SHOW_EXISTING, MSGFLT_ALLOW, None);
            shared.set_overlay_hwnd(hwnd.0 as isize);

            match OverlayRenderer::new(hwnd, &initial_mon) {
                Ok(renderer) => {
                    runtime.renderer = Some(renderer);
                }
                Err(e) => {
                    eprintln!("OverlayRenderer init failed: {:?}", e);
                }
            }

            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            runtime.ensure_toolbar_on_top();
            runtime.hotkey_conflicts = register_global_hotkeys(hwnd, &runtime.hotkeys);
            runtime.render_now();
            runtime.sync_ui();

            let mut msg = MSG::default();
            'msg_loop: loop {
                if runtime.quit_requested {
                    break;
                }

                if runtime.needs_vsync_loop() {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).into() {
                        if msg.message == WM_QUIT {
                            break 'msg_loop;
                        }
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                        if runtime.quit_requested {
                            break 'msg_loop;
                        }
                    }
                    if !runtime.needs_vsync_loop() {
                        continue;
                    }

                    let _ = DwmFlush();

                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).into() {
                        if msg.message == WM_QUIT {
                            break 'msg_loop;
                        }
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                        if runtime.quit_requested {
                            break 'msg_loop;
                        }
                    }

                    if runtime.needs_vsync_loop() {
                        runtime.on_vsync_tick();
                    }
                } else {
                    let res = GetMessageW(&mut msg, None, 0, 0);
                    if res.0 <= 0 {
                        break;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                    if runtime.needs_vsync_loop() {
                        runtime.last_tick_at = std::time::Instant::now();
                    }
                }
            }

            shared.set_overlay_hwnd(0);
            CoUninitialize();
        })
        .expect("spawn overlay thread");
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        if !cs.lpCreateParams.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return LRESULT(0);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut EngineRuntime;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let runtime = &mut *ptr;

    match msg {
        WM_APP_CMD => {
            runtime.drain_commands();
            LRESULT(0)
        }
        WM_APP_WHEEL_ADJUST => {
            runtime.on_wheel_hook_adjust(wparam, lparam);
            LRESULT(0)
        }
        WM_APP_REGION_CHANGED => {
            if let Some(rf) = runtime.region_frame.as_ref() {
                runtime.region_rect = rf.region();
                runtime.live_output_dirty = true;
                if runtime.last_region_ui_sync.elapsed() >= std::time::Duration::from_millis(80) {
                    runtime.last_region_ui_sync = std::time::Instant::now();
                    runtime.persist_config();
                    runtime.sync_ui();
                }
            }
            LRESULT(0)
        }
        WM_APP_LIVE_OUTPUT_CLOSED => {
            runtime.set_live_share_mode(LiveShareMode::Off);
            LRESULT(0)
        }
        WM_APP_LENS_INTERACT => {
            runtime.on_lens_interact();
            LRESULT(0)
        }
        WM_APP_SHOW_EXISTING => {
            runtime.reveal_from_second_instance();
            LRESULT(0)
        }
        WM_NCHITTEST => {
            if runtime.drawing_mode || runtime.effects.spotlight_selecting {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            if runtime.drawing_mode
                && runtime.effects.zoom_mode == ZoomMode::LocalLens
                && !runtime.effects.zoom_closing
            {
                let mon = runtime.current_monitor();
                let zone = if let Some(drag) = runtime.lens_drag_in_draw {
                    drag.zone
                } else {
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let lx = (pt.x - mon.x) as f32;
                    let ly = (pt.y - mon.y) as f32;
                    let (dest, _, _) = lens_transform(&mon, &runtime.effects);
                    hit_test_lens(dest, runtime.effects.lens_shape, mon.dpi_scale, lx, ly)
                };
                if zone.is_border_or_grip() {
                    if let Ok(cur) = LoadCursorW(None, cursor_for_lens_zone(zone)) {
                        SetCursor(cur);
                    }
                    return LRESULT(1);
                }
            }
            if runtime.drawing_mode || runtime.effects.spotlight_selecting {
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() && runtime.should_use_d2d_draw_cursor(pt) {
                    SetCursor(HCURSOR::default());
                } else if let Ok(cur) = LoadCursorW(None, IDC_CROSS) {
                    SetCursor(cur);
                }
            } else if let Ok(cur) = LoadCursorW(None, IDC_ARROW) {
                SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            runtime.on_lbutton_down(lparam);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            runtime.on_mouse_move(lparam);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            runtime.on_lbutton_up(lparam);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            runtime.on_rbutton_up();
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            runtime.on_mouse_wheel(wparam);
            LRESULT(0)
        }
        WM_HOTKEY => {
            runtime.handle_hotkey(wparam.0 as i32);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            runtime.refresh_monitors();
            LRESULT(0)
        }
        WM_DESTROY => {
            runtime.quit_requested = true;
            runtime.window_capturer.shutdown();
            runtime.live_output = None;
            runtime.region_frame = None;
            runtime.lens_frame = None;
            update_lens_direct_wheel_bounds(false, false, 0, 0, 0, 0);
            uninstall_wheel_hook();
            unregister_escape_hotkey(hwnd);
            unregister_drawing_hotkeys(hwnd);
            unregister_global_hotkeys(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
}
