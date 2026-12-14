#[cfg(target_os = "macos")]
mod ffi;
pub mod keycode;
#[cfg(target_os = "macos")]
pub mod permissions;

#[cfg(target_os = "macos")]
pub use runtime::{
    configure_toolbar_window, hide_toolbar_tooltip, set_toolbar_cursor, show_toolbar_tooltip,
    start_overlay_engine,
};

#[cfg(target_os = "macos")]
mod runtime {
    use super::ffi::*;
    use super::keycode::{macos_keycode_to_vk, vk_to_macos_keycode};
    use super::permissions::check_permissions;
    use crate::config::settings::{
        apply_launch_at_startup, default_palette, query_launch_at_startup, AppConfig,
    };
    use crate::engine::annotation::{AnnotationEngine, NormPoint};
    use crate::engine::effects::{
        compute_adapted_live_output_size, is_visual_point_in_lens, lens_transform, EffectState,
        NormRect,
    };
    use crate::engine::gpu_compositor::{
        render_screenshot_cpu_fallback, save_and_copy_screenshot, CompositorSceneInput,
        CompositorSurface, FramePixelFormat, GpuCompositor, GpuFrame,
    };
    use crate::engine::hotkey::{
        default_hotkey_map, parse_hotkey_combo, validate_hotkey_change, HotkeyModifiers,
        HOTKEY_ACTIONS,
    };
    use crate::state::{
        parse_hex_color, BindableWindowInfo, EngineCommand, LiveShareMode, MonitorInfo,
        RegionAspectPreset, RegionRect, SharedAppState, ToolKind, ZoomCaptureMode, ZoomMode,
    };
    use parking_lot::{Mutex, RwLock};
    use std::collections::BTreeMap;
    use std::os::raw::c_void;
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

    pub fn configure_toolbar_window(win: &WebviewWindow) {
        if let Ok(ns_win) = win.ns_window() {
            unsafe {
                spotink_mac_configure_toolbar_window(ns_win);
            }
        }
    }

    pub fn set_toolbar_cursor(win: &WebviewWindow, kind: i32) {
        if let Ok(ns_win) = win.ns_window() {
            unsafe {
                spotink_mac_set_toolbar_cursor(ns_win, kind);
            }
        }
    }

    pub fn show_toolbar_tooltip(
        win: &WebviewWindow,
        text: &str,
        x_pt: f64,
        y_pt: f64,
        w_pt: f64,
        h_pt: f64,
        is_dark: bool,
    ) {
        if let Ok(ns_win) = win.ns_window() {
            let clean = text.replace('\0', "");
            if let Ok(cstr) = std::ffi::CString::new(clean) {
                unsafe {
                    spotink_mac_show_toolbar_tooltip(
                        ns_win,
                        cstr.as_ptr(),
                        x_pt,
                        y_pt,
                        w_pt,
                        h_pt,
                        u8::from(is_dark),
                    );
                }
            }
        }
    }

    pub fn hide_toolbar_tooltip() {
        unsafe {
            spotink_mac_hide_toolbar_tooltip();
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum StrokeCoordSpace {
        Screen1x,
        LocalLensZoom,
    }

    #[derive(Debug, Clone)]
    struct HotkeyBindingEntry {
        action: String,
        keycode: u16,
        modifiers: HotkeyModifiers,
        carbon_registered: bool,
    }

    enum MacEvent {
        WakeCmd,
        Mouse(SpotInkMacMouseEvent),
        RegionChanged(i32, i32, i32, i32),
        LiveOutputClosed,
        HotkeyAction(String),
        DrawingEditHotkey(DrawingHotkey),
        WheelAdjust { delta_steps: i32, adjust_lens_size: bool },
        PermissionsChanged,
        NewFrame,
    }

    #[derive(Debug, Clone, Copy)]
    enum DrawingHotkey {
        Undo,
        Redo,
        Escape,
        Tool(u8),
    }

    struct CallbackHub {
        tx: Sender<MacEvent>,
        latest_display_frame: Mutex<Option<GpuFrame>>,
        latest_window_frame: Mutex<Option<GpuFrame>>,
        bindings: RwLock<Vec<HotkeyBindingEntry>>,
        drawing_or_selecting: std::sync::atomic::AtomicBool,
        selecting_spotlight: std::sync::atomic::AtomicBool,
        wheel_hook_active: std::sync::atomic::AtomicBool,
    }

    fn mods_match(raw_mods: u32, target: HotkeyModifiers) -> bool {
        let shift = (raw_mods & 1) != 0;
        let ctrl = (raw_mods & 2) != 0;
        let alt = (raw_mods & 4) != 0;
        let cmd = (raw_mods & 8) != 0;
        shift == target.shift && ctrl == target.ctrl && alt == target.alt && cmd == target.cmd
    }

    extern "C" fn on_mouse_cb(ctx: *mut c_void, ev: SpotInkMacMouseEvent) {
        if ctx.is_null() {
            return;
        }
        let hub = unsafe { &*(ctx as *const CallbackHub) };
        let _ = hub.tx.send(MacEvent::Mouse(ev));
    }

    extern "C" fn on_region_cb(ctx: *mut c_void, x: i32, y: i32, w: i32, h: i32) {
        if ctx.is_null() {
            return;
        }
        let hub = unsafe { &*(ctx as *const CallbackHub) };
        let _ = hub.tx.send(MacEvent::RegionChanged(x, y, w, h));
    }

    extern "C" fn on_live_closed_cb(ctx: *mut c_void) {
        if ctx.is_null() {
            return;
        }
        let hub = unsafe { &*(ctx as *const CallbackHub) };
        let _ = hub.tx.send(MacEvent::LiveOutputClosed);
    }

    extern "C" fn on_frame_cb(
        ctx: *mut c_void,
        width: u32,
        height: u32,
        bgra: *const u8,
        stride: u32,
        is_window: u8,
    ) {
        if ctx.is_null() || bgra.is_null() || width == 0 || height == 0 {
            return;
        }
        let hub = unsafe { &*(ctx as *const CallbackHub) };
        let row_bytes = (width as usize) * 4;
        let stride_usize = (stride as usize).max(row_bytes);
        let mut pixels = vec![0u8; row_bytes * (height as usize)];
        unsafe {
            for y in 0..height as usize {
                let src = std::slice::from_raw_parts(bgra.add(y * stride_usize), row_bytes);
                pixels[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(src);
            }
        }
        let frame = GpuFrame {
            width,
            height,
            pixels,
            format: FramePixelFormat::Bgra8,
        };
        let is_win = is_window != 0;
        if is_win {
            *hub.latest_window_frame.lock() = Some(frame);
        } else {
            *hub.latest_display_frame.lock() = Some(frame);
        }
        let _ = hub.tx.send(MacEvent::NewFrame);
    }

    extern "C" fn on_carbon_hotkey_cb(ctx: *mut c_void, index: u32) {
        if ctx.is_null() {
            return;
        }
        let hub = unsafe { &*(ctx as *const CallbackHub) };
        let action = {
            let guard = hub.bindings.read();
            guard.get(index as usize).map(|b| b.action.clone())
        };
        if let Some(action) = action {
            let _ = hub.tx.send(MacEvent::HotkeyAction(action));
        }
    }

    extern "C" fn on_perm_cb(ctx: *mut c_void) {
        if ctx.is_null() {
            return;
        }
        let hub = unsafe { &*(ctx as *const CallbackHub) };
        let _ = hub.tx.send(MacEvent::PermissionsChanged);
    }

    extern "C" fn on_hotkey_cb(ctx: *mut c_void, keycode: u16, modifiers: u32) -> u8 {
        if ctx.is_null() {
            return 0;
        }
        let hub = unsafe { &*(ctx as *const CallbackHub) };

        {
            let guard = hub.bindings.read();
            for b in guard.iter() {
                if !b.carbon_registered && b.keycode == keycode && mods_match(modifiers, b.modifiers)
                {
                    let _ = hub.tx.send(MacEvent::HotkeyAction(b.action.clone()));
                    return 1;
                }
            }
        }

        if hub
            .drawing_or_selecting
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            let shift = (modifiers & 1) != 0;
            let ctrl = (modifiers & 2) != 0;
            let alt = (modifiers & 4) != 0;
            let cmd = (modifiers & 8) != 0;

            if keycode == 0x35
                && !shift
                && !ctrl
                && !alt
                && !cmd
                && hub
                    .selecting_spotlight
                    .load(std::sync::atomic::Ordering::SeqCst)
            {
                let _ = hub.tx.send(MacEvent::DrawingEditHotkey(DrawingHotkey::Escape));
                return 1;
            }
            if !alt {
                if let Some(vk) = macos_keycode_to_vk(keycode) {
                    // Undo: Cmd+Z or Ctrl+Z
                    if vk == b'Z' as u32 && ((cmd && !ctrl && !shift) || (ctrl && !cmd && !shift))
                    {
                        let _ = hub.tx.send(MacEvent::DrawingEditHotkey(DrawingHotkey::Undo));
                        return 1;
                    }
                    // Redo: Cmd+Shift+Z or Ctrl+Y
                    if (vk == b'Z' as u32 && cmd && shift && !ctrl)
                        || (vk == b'Y' as u32 && ctrl && !cmd && !shift)
                    {
                        let _ = hub.tx.send(MacEvent::DrawingEditHotkey(DrawingHotkey::Redo));
                        return 1;
                    }
                    // Tool keys 1..9 without modifiers
                    if (b'1' as u32..=b'9' as u32).contains(&vk)
                        && !shift
                        && !ctrl
                        && !cmd
                    {
                        let _ = hub.tx.send(MacEvent::DrawingEditHotkey(DrawingHotkey::Tool(
                            (vk - b'1' as u32) as u8,
                        )));
                        return 1;
                    }
                }
            }
        }

        0
    }

    extern "C" fn on_wheel_hook_cb(ctx: *mut c_void, delta_steps: i32, modifiers: u32) -> u8 {
        if ctx.is_null() {
            return 0;
        }
        let hub = unsafe { &*(ctx as *const CallbackHub) };
        if !hub
            .wheel_hook_active
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return 0;
        }
        let ctrl = (modifiers & 2) != 0;
        let alt = (modifiers & 4) != 0;
        if ctrl || alt {
            let _ = hub.tx.send(MacEvent::WheelAdjust {
                delta_steps,
                adjust_lens_size: !ctrl && alt,
            });
            return 1;
        }
        0
    }

    fn enumerate_monitors_mac() -> Vec<MonitorInfo> {
        let mut raw = vec![SpotInkMacMonitor::default(); 16];
        let count = unsafe { spotink_mac_enumerate_monitors(raw.as_mut_ptr(), raw.len() as u32) } as usize;
        let mut out = Vec::with_capacity(count);
        for (idx, item) in raw.into_iter().take(count).enumerate() {
            let name = cstr_to_string(&item.name);
            out.push(MonitorInfo {
                id: idx,
                handle_raw: item.display_id as isize,
                name: if name.is_empty() {
                    format!("Display {}", idx + 1)
                } else {
                    name
                },
                x: item.x,
                y: item.y,
                width: item.width.max(1),
                height: item.height.max(1),
                dpi_scale: item.dpi_scale.max(1.0),
                is_primary: item.is_primary != 0,
            });
        }
        if out.is_empty() {
            out.push(MonitorInfo {
                id: 0,
                handle_raw: 0,
                name: "Primary Display".to_string(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                dpi_scale: 1.0,
                is_primary: true,
            });
        }
        out
    }

    fn enumerate_bindable_windows_mac() -> Vec<BindableWindowInfo> {
        let mut raw = vec![SpotInkMacWindowInfo::default(); 64];
        let count = unsafe { spotink_mac_enumerate_windows(raw.as_mut_ptr(), raw.len() as u32) } as usize;
        raw.into_iter()
            .take(count)
            .map(|w| BindableWindowInfo {
                hwnd_raw: w.window_id as isize,
                title: cstr_to_string(&w.title),
                process_name: cstr_to_string(&w.process_name),
                width: w.width,
                height: w.height,
            })
            .collect()
    }

    fn default_region_for_monitor(mon: &MonitorInfo, aspect: RegionAspectPreset) -> RegionRect {
        let (rw, rh) = match aspect {
            RegionAspectPreset::Portrait9x16 => {
                let h = ((mon.height as f32 * 0.72).round() as i32).max(480);
                let w = (h * 9 / 16).max(270);
                (w, h)
            }
            RegionAspectPreset::Landscape16x9 | RegionAspectPreset::Free => {
                let w = ((mon.width as f32 * 0.68).round() as i32).max(640);
                let h = (w * 9 / 16).max(360);
                (w, h)
            }
        };
        let w = rw.min(mon.width.max(320));
        let h = rh.min(mon.height.max(240));
        RegionRect {
            x: mon.x + ((mon.width - w) / 2).max(0),
            y: mon.y + ((mon.height - h) / 2).max(0),
            width: w,
            height: h,
        }
    }

    fn clamp_region_to_monitor(r: RegionRect, mon: &MonitorInfo) -> RegionRect {
        let w = r.width.clamp(240, mon.width.max(240));
        let h = r.height.clamp(180, mon.height.max(180));
        let x = r.x.clamp(mon.x, mon.x + (mon.width - w).max(0));
        let y = r.y.clamp(mon.y, mon.y + (mon.height - h).max(0));
        RegionRect { x, y, width: w, height: h }
    }

    fn apply_aspect_to_region(r: RegionRect, aspect: RegionAspectPreset, mon: &MonitorInfo) -> RegionRect {
        let mut next = r;
        match aspect {
            RegionAspectPreset::Free => {}
            RegionAspectPreset::Landscape16x9 => {
                next.height = ((next.width as f32) * 9.0 / 16.0).round() as i32;
            }
            RegionAspectPreset::Portrait9x16 => {
                next.width = ((next.height as f32) * 9.0 / 16.0).round() as i32;
            }
        }
        clamp_region_to_monitor(next, mon)
    }

    fn aspect_code(aspect: RegionAspectPreset) -> i32 {
        match aspect {
            RegionAspectPreset::Free => 0,
            RegionAspectPreset::Landscape16x9 => 1,
            RegionAspectPreset::Portrait9x16 => 2,
        }
    }

    unsafe fn create_wgpu_surface_for_metal_layer(
        compositor: &GpuCompositor,
        metal_layer_ptr: *mut c_void,
        width: u32,
        height: u32,
        transparent: bool,
    ) -> Result<CompositorSurface, String> {
        if metal_layer_ptr.is_null() {
            return Err("null CAMetalLayer pointer".to_string());
        }
        let target = wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(metal_layer_ptr);
        compositor.create_surface(target, width, height, transparent)
    }

    fn sync_hotkeys_to_hub(
        hotkeys: &BTreeMap<String, String>,
        hub: &Arc<CallbackHub>,
        hub_raw: *mut c_void,
    ) {
        let mut entries = Vec::new();
        let mut specs = Vec::new();
        for meta in HOTKEY_ACTIONS {
            let combo = hotkeys
                .get(meta.action)
                .map(String::as_str)
                .unwrap_or(meta.default_combo);
            if let Ok(parsed) = parse_hotkey_combo(combo) {
                if let Some(kc) = vk_to_macos_keycode(parsed.vk) {
                    let mut raw_mods = 0u32;
                    if parsed.modifiers.shift {
                        raw_mods |= 1;
                    }
                    if parsed.modifiers.ctrl {
                        raw_mods |= 2;
                    }
                    if parsed.modifiers.alt {
                        raw_mods |= 4;
                    }
                    if parsed.modifiers.cmd {
                        raw_mods |= 8;
                    }
                    entries.push(HotkeyBindingEntry {
                        action: meta.action.to_string(),
                        keycode: kc,
                        modifiers: parsed.modifiers,
                        carbon_registered: false,
                    });
                    specs.push(SpotInkMacHotkeySpec {
                        keycode: kc,
                        modifiers: raw_mods,
                    });
                }
            }
        }
        let mut reg_flags = vec![0u8; specs.len()];
        unsafe {
            spotink_mac_register_carbon_hotkeys(
                specs.as_ptr(),
                specs.len() as u32,
                reg_flags.as_mut_ptr(),
                on_carbon_hotkey_cb,
                hub_raw,
            );
        }
        for (entry, flag) in entries.iter_mut().zip(reg_flags) {
            entry.carbon_registered = flag != 0;
        }
        *hub.bindings.write() = entries;
    }

    struct MacEngineRuntime {
        app: AppHandle,
        shared: Arc<SharedAppState>,
        cmd_rx: Receiver<EngineCommand>,
        hub: Arc<CallbackHub>,
        hub_raw: *mut c_void,
        overlay_handle: *mut c_void,
        overlay_surface: Option<CompositorSurface>,
        region_handle: *mut c_void,
        live_output_handle: *mut c_void,
        live_output_surface: Option<CompositorSurface>,
        display_capture_handle: *mut c_void,
        window_capture_handle: *mut c_void,
        event_tap_handle: *mut c_void,
        compositor: Option<GpuCompositor>,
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
        box_select_start: Option<(f32, f32)>,
        stroke_space: StrokeCoordSpace,
        last_tick_at: Instant,
        render_pending: bool,
        live_output_dirty: bool,
        last_region_ui_sync: Instant,
        live_share_mode: LiveShareMode,
        region_aspect: RegionAspectPreset,
        region_rect: RegionRect,
        bound_window_hwnd: isize,
        bound_window_title: String,
        last_bound_window_bounds: Option<RegionRect>,
        live_last_source_size: Option<(u32, u32)>,
        live_last_adapt_at: Option<Instant>,
        available_windows: Vec<BindableWindowInfo>,
        last_screenshot_path: Option<String>,
        last_screenshot_at: u64,
        palette: Vec<String>,
        launch_at_startup: bool,
        hotkeys: BTreeMap<String, String>,
        hotkey_conflicts: BTreeMap<String, String>,
        hotkey_error: Option<String>,
        screen_recording_granted: bool,
        accessibility_granted: bool,
        quit_requested: bool,
    }

    impl MacEngineRuntime {
        fn current_monitor(&self) -> MonitorInfo {
            self.monitors
                .get(self.active_monitor_id)
                .cloned()
                .or_else(|| self.monitors.first().cloned())
                .unwrap_or(MonitorInfo {
                    id: 0,
                    handle_raw: 0,
                    name: "Primary Display".to_string(),
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                    dpi_scale: 1.0,
                    is_primary: true,
                })
        }

        fn needs_vsync_loop(&self) -> bool {
            self.effects.needs_follow_loop()
                || self.annotations.has_active_laser()
                || self.live_share_mode != LiveShareMode::Off
        }

        fn refresh_permissions(&mut self) {
            let (sr, ax) = check_permissions();
            self.screen_recording_granted = sr;
            self.accessibility_granted = ax;
        }

        fn update_hub_flags(&self) {
            self.hub.drawing_or_selecting.store(
                self.drawing_mode || self.effects.spotlight_selecting,
                std::sync::atomic::Ordering::SeqCst,
            );
            self.hub.selecting_spotlight.store(
                self.effects.spotlight_selecting,
                std::sync::atomic::Ordering::SeqCst,
            );
            self.hub.wheel_hook_active.store(
                self.effects.needs_wheel_hook() || self.drawing_mode,
                std::sync::atomic::Ordering::SeqCst,
            );
        }

        fn sync_overlay_click_through_and_exclude(&self) {
            if self.overlay_handle.is_null() {
                return;
            }
            let interactive = self.drawing_mode || self.effects.spotlight_selecting;
            unsafe {
                spotink_mac_overlay_set_click_through(self.overlay_handle, u8::from(!interactive));
            }
            let exclude = (self.effects.zoom_mode != ZoomMode::Off
                && self.effects.zoom_capture_mode == ZoomCaptureMode::LiveDxgi)
                || self.live_share_mode != LiveShareMode::Off;
            unsafe {
                spotink_mac_overlay_set_exclude_from_capture(self.overlay_handle, u8::from(exclude));
            }
        }

        fn sync_display_capturer(&mut self) {
            let need_live_display = !self.effects.freeze_enabled
                && ((self.effects.zoom_mode != ZoomMode::Off
                    && self.effects.zoom_capture_mode == ZoomCaptureMode::LiveDxgi)
                    || self.live_share_mode == LiveShareMode::Region);

            if need_live_display {
                if self.display_capture_handle.is_null() {
                    let mon = self.current_monitor();
                    self.display_capture_handle = unsafe {
                        spotink_mac_capture_start_display(
                            mon.handle_raw as u32,
                            mon.width.max(1) as u32,
                            mon.height.max(1) as u32,
                            on_frame_cb,
                            self.hub_raw,
                        )
                    };
                }
            } else if !self.display_capture_handle.is_null() {
                unsafe {
                    spotink_mac_capture_stop(self.display_capture_handle);
                }
                self.display_capture_handle = std::ptr::null_mut();
            }
        }

        fn sync_window_capturer(&mut self) {
            if self.live_share_mode == LiveShareMode::Window && self.bound_window_hwnd != 0 {
                if self.window_capture_handle.is_null() {
                    self.window_capture_handle = unsafe {
                        spotink_mac_capture_start_window(
                            self.bound_window_hwnd as u32,
                            on_frame_cb,
                            self.hub_raw,
                        )
                    };
                }
            } else if !self.window_capture_handle.is_null() {
                unsafe {
                    spotink_mac_capture_stop(self.window_capture_handle);
                }
                self.window_capture_handle = std::ptr::null_mut();
                if let Some(c) = self.compositor.as_mut() {
                    c.clear_window_frame();
                }
            }
        }

        fn capture_monitor_once_sync(&self, mon: &MonitorInfo) -> Option<GpuFrame> {
            // Drain latest frame if SCStream already active; else start short one-shot SCStream
            if let Some(frame) = self.hub.latest_display_frame.lock().clone() {
                return Some(frame);
            }
            let stream = unsafe {
                spotink_mac_capture_start_display(
                    mon.handle_raw as u32,
                    mon.width.max(1) as u32,
                    mon.height.max(1) as u32,
                    on_frame_cb,
                    self.hub_raw,
                )
            };
            if stream.is_null() {
                return None;
            }
            let deadline = Instant::now() + Duration::from_millis(600);
            let mut got = None;
            while Instant::now() < deadline {
                if let Some(frame) = self.hub.latest_display_frame.lock().clone() {
                    got = Some(frame);
                    break;
                }
                std::thread::sleep(Duration::from_millis(16));
            }
            unsafe {
                spotink_mac_capture_stop(stream);
            }
            got
        }

        fn persist_config(&self) {
            {
                let mut cfg = self.shared.config.write();
                cfg.color_hex = self.color_hex.clone();
                cfg.stroke_width = self.stroke_width;
                cfg.highlighter_width = self.highlighter_width;
                cfg.palette = self.palette.clone();
                cfg.auto_clear_on_click_through = self.auto_clear_on_click_through;
                cfg.preferred_monitor_name =
                    self.monitors.get(self.active_monitor_id).map(|m| m.name.clone());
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

        fn sync_ui(&self) {
            let snapshot = {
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
                ui.screen_recording_granted = self.screen_recording_granted;
                ui.accessibility_granted = self.accessibility_granted;
                ui.platform_notice = None;
                ui.clone()
            };
            let _ = self.app.emit("state-changed", snapshot);
        }

        fn set_drawing_mode(&mut self, enabled: bool) {
            if self.drawing_mode == enabled {
                return;
            }
            self.drawing_mode = enabled;
            if enabled {
                self.effects.spotlight_selecting = false;
                if !self.active_tool.is_drawing_tool() {
                    self.active_tool = ToolKind::Pen;
                }
                if self.effects.zoom_mode == ZoomMode::LocalLens
                    && !self.effects.zoom_closing
                    && !self.effects.zoom_locked
                {
                    self.effects.zoom_locked = true;
                }
            } else {
                self.is_dragging = false;
                self.annotations.cancel_draft();
                if self.auto_clear_on_click_through {
                    self.annotations.clear();
                }
            }
            self.update_hub_flags();
            self.sync_overlay_click_through_and_exclude();
            self.render_pending = true;
            self.live_output_dirty = true;
            self.sync_ui();
        }

        fn set_zoom_mode(&mut self, next: ZoomMode) {
            match next {
                ZoomMode::LocalLens => {
                    if self.effects.zoom_mode == ZoomMode::LocalLens && !self.effects.zoom_closing {
                        return;
                    }
                    let mon = self.current_monitor();
                    let mut nx = 0.5f32;
                    let mut ny = 0.5f32;
                    unsafe {
                        spotink_mac_cursor_norm(
                            mon.handle_raw as u32,
                            &mut nx,
                            &mut ny,
                        );
                    }
                    self.effects.open_zoom((nx, ny));
                    if self.effects.zoom_capture_mode == ZoomCaptureMode::ObsSnapshot {
                        let snap = self.capture_monitor_once_sync(&mon);
                        if let Some(c) = self.compositor.as_mut() {
                            c.set_snapshot_frame(snap.as_ref());
                        }
                    }
                    self.sync_display_capturer();
                    self.update_hub_flags();
                    self.sync_overlay_click_through_and_exclude();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                ZoomMode::Off => {
                    if self.effects.zoom_mode == ZoomMode::Off || self.effects.zoom_closing {
                        return;
                    }
                    self.effects.request_close_zoom();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
            }
        }

        fn set_freeze(&mut self, enabled: bool) {
            if self.effects.freeze_enabled == enabled {
                return;
            }
            if enabled {
                let mon = self.current_monitor();
                let frame = self.capture_monitor_once_sync(&mon);
                if let Some(c) = self.compositor.as_mut() {
                    c.set_frozen_frame(frame.as_ref());
                }
            } else if let Some(c) = self.compositor.as_mut() {
                c.set_frozen_frame(None);
            }
            self.effects.freeze_enabled = enabled;
            self.sync_display_capturer();
            self.render_pending = true;
            self.live_output_dirty = true;
            self.sync_ui();
        }

        fn set_live_share_mode(&mut self, mode: LiveShareMode) {
            if self.live_share_mode == mode {
                return;
            }
            self.live_share_mode = mode;
            let mon = self.current_monitor();
            if mode != LiveShareMode::Window {
                self.last_bound_window_bounds = None;
            }
            self.live_last_source_size = None;
            self.live_last_adapt_at = None;

            match mode {
                LiveShareMode::Off => {
                    if !self.region_handle.is_null() {
                        unsafe { spotink_mac_region_destroy(self.region_handle) };
                        self.region_handle = std::ptr::null_mut();
                    }
                    self.live_output_surface = None;
                    if !self.live_output_handle.is_null() {
                        unsafe { spotink_mac_live_output_destroy(self.live_output_handle) };
                        self.live_output_handle = std::ptr::null_mut();
                    }
                    self.last_bound_window_bounds = None;
                    self.live_last_source_size = None;
                    self.live_last_adapt_at = None;
                }
                LiveShareMode::Region => {
                    self.region_rect = apply_aspect_to_region(self.region_rect, self.region_aspect, &mon);
                    if self.region_handle.is_null() {
                        self.region_handle = unsafe {
                            spotink_mac_region_create(
                                self.region_rect.x,
                                self.region_rect.y,
                                self.region_rect.width,
                                self.region_rect.height,
                                mon.dpi_scale,
                                aspect_code(self.region_aspect),
                                mon.x,
                                mon.y,
                                mon.width,
                                mon.height,
                                on_region_cb,
                                self.hub_raw,
                            )
                        };
                    } else {
                        unsafe {
                            spotink_mac_region_update(
                                self.region_handle,
                                self.region_rect.x,
                                self.region_rect.y,
                                self.region_rect.width,
                                self.region_rect.height,
                                mon.dpi_scale,
                                aspect_code(self.region_aspect),
                                mon.x,
                                mon.y,
                                mon.width,
                                mon.height,
                            );
                        }
                    }
                    self.ensure_live_output_window(&mon);
                }
                LiveShareMode::Window => {
                    if !self.region_handle.is_null() {
                        unsafe { spotink_mac_region_destroy(self.region_handle) };
                        self.region_handle = std::ptr::null_mut();
                    }
                    self.available_windows = enumerate_bindable_windows_mac();
                    if self.bound_window_hwnd == 0 {
                        if let Some(first) = self.available_windows.first() {
                            self.bound_window_hwnd = first.hwnd_raw;
                            self.bound_window_title = first.title.clone();
                        }
                    }
                    self.ensure_live_output_window(&mon);
                }
            }

            self.sync_display_capturer();
            self.sync_window_capturer();
            self.sync_overlay_click_through_and_exclude();
            self.live_output_dirty = true;
            self.render_pending = true;
            self.sync_ui();
        }

        fn active_live_source_dimensions(&self, mon: &MonitorInfo) -> (u32, u32) {
            if self.live_share_mode == LiveShareMode::Window && self.bound_window_hwnd != 0 {
                let mut wx = 0;
                let mut wy = 0;
                let mut ww = 0;
                let mut wh = 0;
                let ok = unsafe {
                    spotink_mac_get_window_bounds_px(
                        self.bound_window_hwnd as u32,
                        mon.dpi_scale,
                        &mut wx,
                        &mut wy,
                        &mut ww,
                        &mut wh,
                    ) != 0
                };
                if ok && ww > 0 && wh > 0 {
                    return (ww as u32, wh as u32);
                }
                if let Some(bounds) = self.last_bound_window_bounds {
                    return (bounds.width.max(1) as u32, bounds.height.max(1) as u32);
                }
            }
            (
                self.region_rect.width.max(1) as u32,
                self.region_rect.height.max(1) as u32,
            )
        }

        fn ensure_live_output_window(&mut self, mon: &MonitorInfo) {
            if !self.live_output_handle.is_null() {
                return;
            }
            let (src_w, src_h) = self.active_live_source_dimensions(mon);
            let max_cw = ((mon.width as f32 * 0.76).round() as u32).max(240);
            let max_ch = ((mon.height as f32 * 0.76).round() as u32).max(160);
            let (cw, ch) = compute_adapted_live_output_size(src_w, src_h, max_cw, max_ch, 240, 160);
            let out_w = cw as i32;
            let out_h = ch as i32;
            let out_x = mon.x + ((mon.width - out_w) / 2).max(20);
            let out_y = mon.y + ((mon.height - out_h) / 2).max(20);
            let handle = unsafe {
                spotink_mac_live_output_create(
                    out_x,
                    out_y,
                    out_w,
                    out_h,
                    mon.dpi_scale,
                    on_live_closed_cb,
                    self.hub_raw,
                )
            };
            if !handle.is_null() {
                self.live_output_handle = handle;
                self.live_last_source_size = Some((src_w, src_h));
                self.live_last_adapt_at = Some(Instant::now());
                let metal_layer = unsafe { spotink_mac_live_output_metal_layer(handle) };
                if let Some(comp) = self.compositor.as_ref() {
                    match unsafe {
                        create_wgpu_surface_for_metal_layer(
                            comp,
                            metal_layer,
                            out_w as u32,
                            out_h as u32,
                            false,
                        )
                    } {
                        Ok(surf) => self.live_output_surface = Some(surf),
                        Err(err) => eprintln!("[SpotInk macOS] live output surface failed: {}", err),
                    }
                }
            }
        }

        fn adapt_live_output_to_source(
            &mut self,
            src_w: u32,
            src_h: u32,
            mon: &MonitorInfo,
        ) -> bool {
            if self.live_output_handle.is_null() {
                return false;
            }
            let sw = src_w.max(1);
            let sh = src_h.max(1);
            if self.live_last_source_size == Some((sw, sh)) {
                return false;
            }
            if let Some(last) = self.live_last_adapt_at {
                if self.live_last_source_size.is_some()
                    && last.elapsed() < Duration::from_millis(120)
                {
                    return false;
                }
            }
            let max_cw = ((mon.width as f32 * 0.76).round() as u32).max(240);
            let max_ch = ((mon.height as f32 * 0.76).round() as u32).max(160);
            let (cw, ch) = compute_adapted_live_output_size(sw, sh, max_cw, max_ch, 240, 160);
            unsafe {
                spotink_mac_live_output_adapt_size(
                    self.live_output_handle,
                    cw as i32,
                    ch as i32,
                    mon.dpi_scale,
                );
            }
            self.live_last_source_size = Some((sw, sh));
            self.live_last_adapt_at = Some(Instant::now());
            true
        }

        fn select_monitor(&mut self, id: usize) {
            if id >= self.monitors.len() || id == self.active_monitor_id {
                return;
            }
            self.active_monitor_id = id;
            let mon = self.current_monitor();
            if !self.overlay_handle.is_null() {
                unsafe {
                    spotink_mac_overlay_set_frame(
                        self.overlay_handle,
                        mon.x,
                        mon.y,
                        mon.width,
                        mon.height,
                        mon.dpi_scale,
                    );
                }
                if let (Some(comp), Some(surf)) =
                    (self.compositor.as_ref(), self.overlay_surface.as_mut())
                {
                    comp.resize_surface(surf, mon.width as u32, mon.height as u32);
                }
            }
            if !self.display_capture_handle.is_null() {
                unsafe { spotink_mac_capture_stop(self.display_capture_handle) };
                self.display_capture_handle = std::ptr::null_mut();
            }
            self.region_rect = clamp_region_to_monitor(self.region_rect, &mon);
            self.sync_display_capturer();
            self.persist_config();
            self.render_pending = true;
            self.live_output_dirty = true;
            self.sync_ui();
        }

        fn take_screenshot(&mut self) {
            let mon = self.current_monitor();
            let mut need_restore_frame = false;
            if !self.effects.freeze_enabled
                && self.effects.zoom_mode == ZoomMode::Off
                && self.live_share_mode != LiveShareMode::Window
            {
                if let Some(frame) = self.capture_monitor_once_sync(&mon) {
                    if let Some(c) = self.compositor.as_mut() {
                        c.upload_live_frame(&frame);
                    }
                    need_restore_frame = true;
                }
            }

            let (source_rect_local, use_window_frame, out_w, out_h) = match self.live_share_mode {
                LiveShareMode::Window if self.bound_window_hwnd != 0 => {
                    let mut wx = 0;
                    let mut wy = 0;
                    let mut ww = 1280;
                    let mut wh = 720;
                    let ok = unsafe {
                        spotink_mac_get_window_bounds_px(
                            self.bound_window_hwnd as u32,
                            mon.dpi_scale,
                            &mut wx,
                            &mut wy,
                            &mut ww,
                            &mut wh,
                        ) != 0
                    };
                    if ok && ww > 0 && wh > 0 {
                        let sx = (wx - mon.x) as f32;
                        let sy = (wy - mon.y) as f32;
                        (Some((sx, sy, ww as f32, wh as f32)), true, ww as u32, wh as u32)
                    } else {
                        (None, false, mon.width as u32, mon.height as u32)
                    }
                }
                LiveShareMode::Region => {
                    let sx = (self.region_rect.x - mon.x) as f32;
                    let sy = (self.region_rect.y - mon.y) as f32;
                    (
                        Some((
                            sx,
                            sy,
                            self.region_rect.width.max(1) as f32,
                            self.region_rect.height.max(1) as f32,
                        )),
                        false,
                        self.region_rect.width.max(1) as u32,
                        self.region_rect.height.max(1) as u32,
                    )
                }
                _ => (None, false, mon.width.max(1) as u32, mon.height.max(1) as u32),
            };

            let frame = if let Some(comp) = self.compositor.as_mut() {
                let input = CompositorSceneInput {
                    out_width: out_w,
                    out_height: out_h,
                    source_rect_local,
                    use_window_frame,
                    opaque_composite: true,
                    engine: &self.annotations,
                    effects: &self.effects,
                    monitor: &mon,
                };
                comp.render_screenshot_frame(&input)
                    .unwrap_or_else(|_| render_screenshot_cpu_fallback(&input, None))
            } else {
                let input = CompositorSceneInput {
                    out_width: out_w,
                    out_height: out_h,
                    source_rect_local,
                    use_window_frame,
                    opaque_composite: true,
                    engine: &self.annotations,
                    effects: &self.effects,
                    monitor: &mon,
                };
                render_screenshot_cpu_fallback(&input, None)
            };

            if let Ok(path) = save_and_copy_screenshot(&frame) {
                self.last_screenshot_path = Some(path.to_string_lossy().to_string());
                self.last_screenshot_at = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
            }
            if need_restore_frame {
                self.render_pending = true;
            }
            self.sync_ui();
        }

        fn desktop_point_from_visual(&self, vx: f32, vy: f32, mon: &MonitorInfo) -> (f32, f32) {
            match self.stroke_space {
                StrokeCoordSpace::Screen1x => (vx, vy),
                StrokeCoordSpace::LocalLensZoom => {
                    let (_dest, _src, t) = lens_transform(mon, &self.effects);
                    t.visual_to_desktop(vx, vy)
                }
            }
        }

        fn choose_stroke_space(&self, vx: f32, vy: f32, mon: &MonitorInfo) -> StrokeCoordSpace {
            match self.effects.zoom_mode {
                ZoomMode::Off => StrokeCoordSpace::Screen1x,
                ZoomMode::LocalLens => {
                    if self.effects.zoom_closing {
                        return StrokeCoordSpace::Screen1x;
                    }
                    let (dest, _, _) = lens_transform(mon, &self.effects);
                    if is_visual_point_in_lens(dest, self.effects.lens_shape, vx, vy) {
                        StrokeCoordSpace::LocalLensZoom
                    } else {
                        StrokeCoordSpace::Screen1x
                    }
                }
            }
        }

        fn handle_mouse_event(&mut self, ev: SpotInkMacMouseEvent) {
            let mon = self.current_monitor();
            let mon_w = mon.width.max(1) as f32;
            let mon_h = mon.height.max(1) as f32;
            let vx = ev.x_px;
            let vy = ev.y_px;
            let shift_held = (ev.modifiers & 1) != 0;

            match ev.kind {
                0 => {
                    // Left down
                    if self.effects.spotlight_selecting {
                        self.is_dragging = true;
                        let pt = NormPoint::from_px(vx, vy, mon_w, mon_h);
                        self.box_select_start = Some((pt.x, pt.y));
                        self.effects.draft_spotlight = Some(NormRect::new(pt.x, pt.y, pt.x, pt.y));
                        self.render_pending = true;
                        return;
                    }
                    if !self.drawing_mode {
                        return;
                    }
                    if self.effects.zoom_mode == ZoomMode::LocalLens && !self.effects.zoom_locked {
                        self.effects.zoom_locked = true;
                        self.effects.current_zoom_factor = self.effects.target_zoom_factor;
                        self.sync_ui();
                    }
                    self.is_dragging = true;
                    self.stroke_space = self.choose_stroke_space(vx, vy, &mon);
                    let (dx, dy) = self.desktop_point_from_visual(vx, vy, &mon);
                    let pt = NormPoint::from_px(dx, dy, mon_w, mon_h);
                    let zoom_div = match self.stroke_space {
                        StrokeCoordSpace::Screen1x => 1.0,
                        StrokeCoordSpace::LocalLensZoom => self.effects.current_zoom_factor.max(1.0),
                    };
                    if self.active_tool == ToolKind::Eraser {
                        if self.annotations.erase_at(pt, (14.0 * mon.dpi_scale) / zoom_div, mon_w, mon_h) {
                            self.render_pending = true;
                            self.live_output_dirty = true;
                            self.sync_ui();
                        }
                    } else if self.active_tool == ToolKind::Laser {
                        let color = parse_hex_color(&self.color_hex);
                        let width = (self.stroke_width / zoom_div).max(2.0);
                        self.annotations.begin_laser(pt, color, width);
                        self.render_pending = true;
                        if self.live_share_mode != LiveShareMode::Off {
                            self.live_output_dirty = true;
                        }
                    } else {
                        let color = parse_hex_color(&self.color_hex);
                        let base_width = if self.active_tool == ToolKind::Highlighter {
                            self.highlighter_width
                        } else {
                            self.stroke_width
                        };
                        let width = (base_width / zoom_div).max(0.8);
                        self.annotations.begin_stroke(self.active_tool, pt, color, width);
                        self.render_pending = true;
                    }
                }
                1 => {
                    // Move / drag
                    if !self.is_dragging {
                        return;
                    }
                    if self.effects.spotlight_selecting {
                        if let Some((sx, sy)) = self.box_select_start {
                            let pt = NormPoint::from_px(vx, vy, mon_w, mon_h);
                            self.effects.draft_spotlight = Some(NormRect::new(sx, sy, pt.x, pt.y));
                            self.render_pending = true;
                        }
                        return;
                    }
                    let (dx, dy) = self.desktop_point_from_visual(vx, vy, &mon);
                    let pt = NormPoint::from_px(dx, dy, mon_w, mon_h);
                    if self.active_tool == ToolKind::Eraser {
                        if self.annotations.erase_at(pt, 14.0 * mon.dpi_scale, mon_w, mon_h) {
                            self.render_pending = true;
                            self.live_output_dirty = true;
                            self.sync_ui();
                        }
                    } else if self.active_tool == ToolKind::Laser {
                        if self.annotations.update_laser(pt, mon_w, mon_h) {
                            self.render_pending = true;
                            if self.live_share_mode != LiveShareMode::Off {
                                self.live_output_dirty = true;
                            }
                        }
                    } else if self.annotations.update_stroke(pt, shift_held, mon_w, mon_h) {
                        self.render_pending = true;
                        self.live_output_dirty = true;
                    }
                }
                2 => {
                    // Left up
                    if !self.is_dragging {
                        return;
                    }
                    self.is_dragging = false;
                    if self.effects.spotlight_selecting {
                        self.effects.spotlight_selecting = false;
                        self.box_select_start = None;
                        if let Some(nr) = self.effects.draft_spotlight.take() {
                            let (x1, y1, x2, y2) = nr.min_max();
                            if (x2 - x1) * mon_w >= 24.0 && (y2 - y1) * mon_h >= 24.0 {
                                self.effects.fixed_spotlight = Some(nr);
                                self.effects.spotlight_locked = true;
                                self.effects.spotlight_enabled = true;
                            }
                        }
                        self.update_hub_flags();
                        self.sync_overlay_click_through_and_exclude();
                        self.render_pending = true;
                        self.live_output_dirty = true;
                        self.sync_ui();
                        return;
                    }
                    if self.active_tool == ToolKind::Laser {
                        self.annotations.end_laser();
                        self.render_pending = true;
                        if self.live_share_mode != LiveShareMode::Off {
                            self.live_output_dirty = true;
                        }
                        return;
                    }
                    if self.annotations.end_stroke(mon_w, mon_h) {
                        self.render_pending = true;
                        self.live_output_dirty = true;
                        self.sync_ui();
                    }
                }
                3 => {
                    // Right up -> exit drawing or spotlight box selection cleanly
                    if self.effects.spotlight_selecting {
                        self.effects.spotlight_selecting = false;
                        self.effects.draft_spotlight = None;
                        self.is_dragging = false;
                        self.update_hub_flags();
                        self.sync_overlay_click_through_and_exclude();
                        self.render_pending = true;
                        self.sync_ui();
                    } else if self.is_dragging {
                        self.is_dragging = false;
                        self.annotations.cancel_draft();
                        self.annotations.end_laser();
                        self.render_pending = true;
                    }
                }
                4 => {
                    // Wheel on active overlay
                    let steps = if ev.wheel_delta > 0.0 { 1 } else if ev.wheel_delta < 0.0 { -1 } else { 0 };
                    let ctrl = (ev.modifiers & 2) != 0;
                    let alt = (ev.modifiers & 4) != 0;
                    if steps != 0 {
                        if !ctrl && alt && self.effects.zoom_mode == ZoomMode::LocalLens {
                            if self.effects.step_lens_size(steps as f32 * 24.0) {
                                self.persist_config();
                                self.render_pending = true;
                                self.live_output_dirty = true;
                                self.sync_ui();
                            }
                        } else if self.effects.adjust_by_wheel(steps) {
                            self.persist_config();
                            self.render_pending = true;
                            self.live_output_dirty = true;
                            self.sync_ui();
                        } else if self.drawing_mode {
                            if self.active_tool == ToolKind::Highlighter {
                                self.highlighter_width = (self.highlighter_width + steps as f32 * 2.0).clamp(8.0, 48.0);
                            } else {
                                self.stroke_width = (self.stroke_width + steps as f32).clamp(1.0, 32.0);
                            }
                            self.persist_config();
                            self.sync_ui();
                        }
                    }
                }
                _ => {}
            }
        }

        fn handle_hotkey_action(&mut self, action: &str) {
            match action {
                "toggle_draw" => self.set_drawing_mode(!self.drawing_mode),
                "clear" => {
                    if self.annotations.clear() {
                        self.render_pending = true;
                        self.live_output_dirty = true;
                        self.sync_ui();
                    }
                }
                "toggle_toolbar" => {
                    if let Some(win) = self.app.get_webview_window("toolbar") {
                        let visible = win.is_visible().unwrap_or(true);
                        if visible {
                            hide_toolbar_tooltip();
                            let _ = win.hide();
                        } else {
                            let _ = win.show();
                        }
                        self.shared.ui.write().toolbar_visible = !visible;
                        self.sync_ui();
                    }
                }
                "toggle_local_zoom" => {
                    let next = if self.effects.zoom_mode == ZoomMode::LocalLens && !self.effects.zoom_closing {
                        ZoomMode::Off
                    } else {
                        ZoomMode::LocalLens
                    };
                    self.set_zoom_mode(next);
                }
                "zoom_in" => {
                    if self.effects.step_zoom(0.5) {
                        self.persist_config();
                        self.render_pending = true;
                        self.live_output_dirty = true;
                        self.sync_ui();
                    }
                }
                "zoom_out" => {
                    if self.effects.step_zoom(-0.5) {
                        self.persist_config();
                        self.render_pending = true;
                        self.live_output_dirty = true;
                        self.sync_ui();
                    }
                }
                "toggle_zoom_lock" => {
                    if self.effects.zoom_mode != ZoomMode::Off {
                        self.effects.zoom_locked = !self.effects.zoom_locked;
                        self.render_pending = true;
                        self.sync_ui();
                    }
                }
                "refresh_zoom_snapshot" => {
                    if self.effects.zoom_mode != ZoomMode::Off {
                        let mon = self.current_monitor();
                        let snap = self.capture_monitor_once_sync(&mon);
                        if let Some(c) = self.compositor.as_mut() {
                            c.set_snapshot_frame(snap.as_ref());
                        }
                        self.render_pending = true;
                        self.live_output_dirty = true;
                    }
                }
                "toggle_freeze" => self.set_freeze(!self.effects.freeze_enabled),
                "toggle_spotlight" => {
                    self.effects.spotlight_enabled = !self.effects.spotlight_enabled;
                    if !self.effects.spotlight_enabled {
                        self.effects.spotlight_selecting = false;
                    }
                    self.update_hub_flags();
                    self.sync_overlay_click_through_and_exclude();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                "spotlight_box" => {
                    if self.effects.spotlight_locked {
                        self.effects.spotlight_locked = false;
                        self.effects.fixed_spotlight = None;
                        self.effects.spotlight_selecting = false;
                    } else {
                        self.effects.spotlight_enabled = true;
                        self.effects.spotlight_selecting = true;
                        self.set_drawing_mode(false);
                    }
                    self.update_hub_flags();
                    self.sync_overlay_click_through_and_exclude();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                "toggle_live_output" => {
                    let next = if self.live_share_mode == LiveShareMode::Off {
                        LiveShareMode::Region
                    } else {
                        LiveShareMode::Off
                    };
                    self.set_live_share_mode(next);
                }
                "screenshot" => self.take_screenshot(),
                _ => {}
            }
        }

        fn handle_command(&mut self, cmd: EngineCommand) {
            match cmd {
                EngineCommand::SetDrawingMode(enabled) => self.set_drawing_mode(enabled),
                EngineCommand::SetTool(tool) => {
                    self.active_tool = tool;
                    self.set_drawing_mode(tool.is_drawing_tool());
                    self.sync_ui();
                }
                EngineCommand::SetColor(hex) => {
                    self.color_hex = hex;
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetStrokeWidth(w) => {
                    self.stroke_width = w.clamp(1.0, 32.0);
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetHighlighterWidth(w) => {
                    self.highlighter_width = w.clamp(8.0, 48.0);
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetPaletteColor(idx, hex) => {
                    if idx < self.palette.len() {
                        self.palette[idx] = hex;
                        self.persist_config();
                        self.sync_ui();
                    }
                }
                EngineCommand::ResetPalette => {
                    self.palette = default_palette();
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
                        self.render_pending = true;
                        self.live_output_dirty = true;
                        self.sync_ui();
                    }
                }
                EngineCommand::Redo => {
                    if self.annotations.redo() {
                        self.render_pending = true;
                        self.live_output_dirty = true;
                        self.sync_ui();
                    }
                }
                EngineCommand::Clear => {
                    if self.annotations.clear() {
                        self.render_pending = true;
                        self.live_output_dirty = true;
                        self.sync_ui();
                    }
                }
                EngineCommand::SelectMonitor(id) => self.select_monitor(id),
                EngineCommand::RefreshMonitors => {
                    self.monitors = enumerate_monitors_mac();
                    if self.active_monitor_id >= self.monitors.len() {
                        self.active_monitor_id = 0;
                    }
                    self.sync_ui();
                }
                EngineCommand::SetZoomMode(mode) => self.set_zoom_mode(mode),
                EngineCommand::SetZoomCaptureMode(mode) => {
                    self.effects.zoom_capture_mode = mode;
                    self.persist_config();
                    self.sync_display_capturer();
                    self.sync_overlay_click_through_and_exclude();
                    self.render_pending = true;
                    self.sync_ui();
                }
                EngineCommand::RefreshZoomSnapshot => {
                    if self.effects.zoom_mode != ZoomMode::Off {
                        let mon = self.current_monitor();
                        let snap = self.capture_monitor_once_sync(&mon);
                        if let Some(c) = self.compositor.as_mut() {
                            c.set_snapshot_frame(snap.as_ref());
                        }
                        self.render_pending = true;
                        self.live_output_dirty = true;
                    }
                }
                EngineCommand::SetZoomFactor(factor) => {
                    self.effects.target_zoom_factor = factor.clamp(1.25, 6.0);
                    self.effects.current_zoom_factor = self.effects.target_zoom_factor;
                    self.persist_config();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::StepZoomFactor(delta) => {
                    if self.effects.step_zoom(delta) {
                        self.persist_config();
                        self.render_pending = true;
                        self.live_output_dirty = true;
                        self.sync_ui();
                    }
                }
                EngineCommand::SetZoomLocked(locked) => {
                    self.effects.zoom_locked = locked;
                    self.render_pending = true;
                    self.sync_ui();
                }
                EngineCommand::SetLensSize(size) => {
                    self.effects.lens_size = size.clamp(160.0, 900.0);
                    self.persist_config();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::StepLensSize(delta) => {
                    if self.effects.step_lens_size(delta) {
                        self.persist_config();
                        self.render_pending = true;
                        self.live_output_dirty = true;
                        self.sync_ui();
                    }
                }
                EngineCommand::SetLensDimensions(w, h) => {
                    self.effects.lens_width = w.clamp(160.0, 1200.0);
                    self.effects.lens_height = h.clamp(140.0, 900.0);
                    self.persist_config();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::SetLensShape(shape) => {
                    self.effects.lens_shape = shape;
                    self.persist_config();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::SetFreeze(enabled) => self.set_freeze(enabled),
                EngineCommand::SetSpotlightEnabled(enabled) => {
                    self.effects.spotlight_enabled = enabled;
                    if !enabled {
                        self.effects.spotlight_selecting = false;
                    }
                    self.update_hub_flags();
                    self.sync_overlay_click_through_and_exclude();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::SetSpotlightShape(shape) => {
                    self.effects.spotlight_shape = shape;
                    self.persist_config();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::StartSpotlightBoxSelect => {
                    self.effects.spotlight_enabled = true;
                    self.effects.spotlight_selecting = true;
                    self.set_drawing_mode(false);
                }
                EngineCommand::UnlockSpotlight => {
                    self.effects.spotlight_locked = false;
                    self.effects.fixed_spotlight = None;
                    self.effects.spotlight_selecting = false;
                    self.update_hub_flags();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::SetSpotlightRadius(r) => {
                    self.effects.spotlight_radius = r.clamp(50.0, 520.0);
                    self.persist_config();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::SetSpotlightOpacity(o) => {
                    self.effects.spotlight_opacity = o.clamp(0.15, 0.95);
                    self.persist_config();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::SetSpotlightFeather(f) => {
                    self.effects.spotlight_feather = f.clamp(0.0, 120.0);
                    self.persist_config();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::SetLiveShareMode(mode) => self.set_live_share_mode(mode),
                EngineCommand::SetRegionAspect(aspect) => {
                    self.region_aspect = aspect;
                    let mon = self.current_monitor();
                    self.region_rect = apply_aspect_to_region(self.region_rect, aspect, &mon);
                    if !self.region_handle.is_null() {
                        unsafe {
                            spotink_mac_region_update(
                                self.region_handle,
                                self.region_rect.x,
                                self.region_rect.y,
                                self.region_rect.width,
                                self.region_rect.height,
                                mon.dpi_scale,
                                aspect_code(self.region_aspect),
                                mon.x,
                                mon.y,
                                mon.width,
                                mon.height,
                            );
                        }
                    }
                    self.persist_config();
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::SetRegionPresetSize(w, h) => {
                    let mon = self.current_monitor();
                    let nw = w.clamp(240, mon.width.max(240));
                    let nh = h.clamp(180, mon.height.max(180));
                    self.region_rect = RegionRect {
                        x: mon.x + ((mon.width - nw) / 2).max(0),
                        y: mon.y + ((mon.height - nh) / 2).max(0),
                        width: nw,
                        height: nh,
                    };
                    if !self.region_handle.is_null() {
                        unsafe {
                            spotink_mac_region_update(
                                self.region_handle,
                                self.region_rect.x,
                                self.region_rect.y,
                                self.region_rect.width,
                                self.region_rect.height,
                                mon.dpi_scale,
                                aspect_code(self.region_aspect),
                                mon.x,
                                mon.y,
                                mon.width,
                                mon.height,
                            );
                        }
                    }
                    self.persist_config();
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::RefreshWindowList => {
                    self.available_windows = enumerate_bindable_windows_mac();
                    self.sync_ui();
                }
                EngineCommand::BindWindow(wid) => {
                    self.bound_window_hwnd = wid;
                    self.last_bound_window_bounds = None;
                    self.live_last_source_size = None;
                    self.live_last_adapt_at = None;
                    self.bound_window_title = self
                        .available_windows
                        .iter()
                        .find(|w| w.hwnd_raw == wid)
                        .map(|w| w.title.clone())
                        .unwrap_or_default();
                    if !self.window_capture_handle.is_null() {
                        unsafe { spotink_mac_capture_stop(self.window_capture_handle) };
                        self.window_capture_handle = std::ptr::null_mut();
                    }
                    self.sync_window_capturer();
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::SendLiveOutputToBottom => {
                    if !self.live_output_handle.is_null() {
                        unsafe { spotink_mac_live_output_send_to_bottom(self.live_output_handle) };
                    }
                }
                EngineCommand::ResetLiveOutputPosition => {
                    if !self.live_output_handle.is_null() {
                        let mon = self.current_monitor();
                        let (src_w, src_h) = self.active_live_source_dimensions(&mon);
                        let max_cw = ((mon.width as f32 * 0.76).round() as u32).max(240);
                        let max_ch = ((mon.height as f32 * 0.76).round() as u32).max(160);
                        let (cw, ch) =
                            compute_adapted_live_output_size(src_w, src_h, max_cw, max_ch, 240, 160);
                        let ow = cw as i32;
                        let oh = ch as i32;
                        let ox = mon.x + ((mon.width - ow) / 2).max(20);
                        let oy = mon.y + ((mon.height - oh) / 2).max(20);
                        unsafe {
                            spotink_mac_live_output_reset_position(
                                self.live_output_handle,
                                ox,
                                oy,
                                ow,
                                oh,
                                mon.dpi_scale,
                            );
                        }
                        self.live_last_source_size = Some((src_w, src_h));
                        self.live_last_adapt_at = Some(Instant::now());
                        self.live_output_dirty = true;
                    }
                }
                EngineCommand::TakeScreenshot => self.take_screenshot(),
                EngineCommand::SetHotkey(action, combo) => {
                    match validate_hotkey_change(&self.hotkeys, &action, &combo) {
                        Ok(norm) => {
                            self.hotkeys.insert(action, norm);
                            self.hotkey_error = None;
                            sync_hotkeys_to_hub(&self.hotkeys, &self.hub, self.hub_raw);
                            self.persist_config();
                        }
                        Err(err) => {
                            self.hotkey_error = Some(err);
                        }
                    }
                    self.sync_ui();
                }
                EngineCommand::ResetHotkeys => {
                    self.hotkeys = default_hotkey_map();
                    self.hotkey_error = None;
                    sync_hotkeys_to_hub(&self.hotkeys, &self.hub, self.hub_raw);
                    self.persist_config();
                    self.sync_ui();
                }
                EngineCommand::SetLaunchAtStartup(enabled) => {
                    let ok = apply_launch_at_startup(enabled);
                    self.launch_at_startup = if ok {
                        enabled
                    } else {
                        query_launch_at_startup()
                    };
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
                    self.region_aspect = cfg.region_aspect;
                    self.region_rect = default_region_for_monitor(&self.current_monitor(), self.region_aspect);
                    self.launch_at_startup = false;
                    self.hotkeys = cfg.hotkeys.clone();
                    self.hotkey_error = None;
                    sync_hotkeys_to_hub(&self.hotkeys, &self.hub, self.hub_raw);
                    {
                        let mut ui = self.shared.ui.write();
                        ui.theme = cfg.theme;
                        ui.orientation = cfg.orientation;
                        ui.toolbar_collapsed = cfg.toolbar_collapsed;
                        ui.settings_always_on_top = cfg.settings_always_on_top;
                        ui.hide_toolbar_from_capture = cfg.hide_toolbar_from_capture;
                    }
                    *self.shared.config.write() = AppConfig {
                        last_region_rect: Some(self.region_rect),
                        ..AppConfig::default()
                    };
                    self.shared.schedule_config_save();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
                EngineCommand::PrepareForSettings => {
                    self.set_drawing_mode(false);
                    self.effects.spotlight_selecting = false;
                    self.refresh_permissions();
                    self.sync_ui();
                }
                EngineCommand::RefreshPermissions => {
                    self.refresh_permissions();
                    self.sync_ui();
                }
                EngineCommand::Shutdown => {
                    self.persist_config();
                    self.shared.flush_config_sync();
                    self.quit_requested = true;
                }
            }
        }

        fn render_overlay_now(&mut self) {
            let mon = self.current_monitor();
            if let (Some(comp), Some(surf)) = (self.compositor.as_mut(), self.overlay_surface.as_ref()) {
                let input = CompositorSceneInput {
                    out_width: surf.width,
                    out_height: surf.height,
                    source_rect_local: None,
                    use_window_frame: false,
                    opaque_composite: false,
                    engine: &self.annotations,
                    effects: &self.effects,
                    monitor: &mon,
                };
                let _ = comp.render_to_surface(surf, &input);
            }
            self.render_pending = false;
        }

        fn render_live_output_now(&mut self) {
            if self.live_share_mode == LiveShareMode::Off || self.live_output_handle.is_null() {
                self.live_output_dirty = false;
                return;
            }
            let mut ow: u32 = 1;
            let mut oh: u32 = 1;
            let mut minimized: u8 = 0;
            unsafe {
                spotink_mac_live_output_get_size_px(
                    self.live_output_handle,
                    &mut ow,
                    &mut oh,
                    &mut minimized,
                );
            }
            if minimized != 0 {
                self.live_output_dirty = false;
                return;
            }

            let mon = self.current_monitor();
            let (source_rect_local, use_window_frame) = match self.live_share_mode {
                LiveShareMode::Window if self.bound_window_hwnd != 0 => {
                    let mut wx = 0;
                    let mut wy = 0;
                    let mut ww = 0;
                    let mut wh = 0;
                    let ok = unsafe {
                        spotink_mac_get_window_bounds_px(
                            self.bound_window_hwnd as u32,
                            mon.dpi_scale,
                            &mut wx,
                            &mut wy,
                            &mut ww,
                            &mut wh,
                        ) != 0
                    };
                    if ok && ww > 0 && wh > 0 {
                        self.last_bound_window_bounds = Some(RegionRect {
                            x: wx,
                            y: wy,
                            width: ww,
                            height: wh,
                        });
                        (
                            Some(((wx - mon.x) as f32, (wy - mon.y) as f32, ww as f32, wh as f32)),
                            true,
                        )
                    } else if let Some(bounds) = self.last_bound_window_bounds {
                        (
                            Some((
                                (bounds.x - mon.x) as f32,
                                (bounds.y - mon.y) as f32,
                                bounds.width as f32,
                                bounds.height as f32,
                            )),
                            true,
                        )
                    } else {
                        (None, false)
                    }
                }
                LiveShareMode::Region => (
                    Some((
                        (self.region_rect.x - mon.x) as f32,
                        (self.region_rect.y - mon.y) as f32,
                        self.region_rect.width.max(1) as f32,
                        self.region_rect.height.max(1) as f32,
                    )),
                    false,
                ),
                _ => (None, false),
            };

            if let Some((_, _, sw, sh)) = source_rect_local {
                if self.adapt_live_output_to_source(sw.round().max(1.0) as u32, sh.round().max(1.0) as u32, &mon) {
                    unsafe {
                        spotink_mac_live_output_get_size_px(
                            self.live_output_handle,
                            &mut ow,
                            &mut oh,
                            &mut minimized,
                        );
                    }
                }
            }

            if let (Some(comp), Some(surf)) = (self.compositor.as_mut(), self.live_output_surface.as_mut()) {
                comp.resize_surface(surf, ow, oh);
                let input = CompositorSceneInput {
                    out_width: surf.width,
                    out_height: surf.height,
                    source_rect_local,
                    use_window_frame,
                    opaque_composite: true,
                    engine: &self.annotations,
                    effects: &self.effects,
                    monitor: &mon,
                };
                let _ = comp.render_to_surface(surf, &input);
            }
            self.live_output_dirty = false;
        }

        fn tick_frame(&mut self) {
            let dt = self.last_tick_at.elapsed().as_secs_f32();
            self.last_tick_at = Instant::now();
            let mon = self.current_monitor();

            if self.effects.needs_follow_loop() {
                let mut nx = self.effects.cursor_norm.0;
                let mut ny = self.effects.cursor_norm.1;
                unsafe {
                    spotink_mac_cursor_norm(
                        mon.handle_raw as u32,
                        &mut nx,
                        &mut ny,
                    );
                }
                let step = self.effects.step_animation(nx, ny, dt, self.is_dragging);
                if step.dirty {
                    self.render_pending = true;
                    if self.live_share_mode != LiveShareMode::Off {
                        self.live_output_dirty = true;
                    }
                }
                if step.zoom_closed {
                    self.sync_display_capturer();
                    self.update_hub_flags();
                    self.sync_overlay_click_through_and_exclude();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
            }

            if let Some(frame) = self.hub.latest_display_frame.lock().take() {
                if let Some(c) = self.compositor.as_mut() {
                    c.upload_live_frame(&frame);
                }
                if self.effects.zoom_mode != ZoomMode::Off {
                    self.render_pending = true;
                }
                if self.live_share_mode == LiveShareMode::Region {
                    self.live_output_dirty = true;
                }
            }
            if let Some(wframe) = self.hub.latest_window_frame.lock().take() {
                if let Some(c) = self.compositor.as_mut() {
                    c.upload_window_frame(&wframe);
                }
                if self.live_share_mode == LiveShareMode::Window {
                    self.live_output_dirty = true;
                }
            }

            if self.annotations.tick_laser(dt) {
                self.render_pending = true;
                if self.live_share_mode != LiveShareMode::Off {
                    self.live_output_dirty = true;
                }
            }

            if self.render_pending {
                self.render_overlay_now();
            }
            if self.live_output_dirty {
                self.render_live_output_now();
            }
        }
    }

    pub fn start_overlay_engine(app: AppHandle, shared: Arc<SharedAppState>) {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        shared.attach_engine(cmd_tx);
        let wake_tx = ev_tx.clone();
        shared.attach_waker(Arc::new(move || {
            let _ = wake_tx.send(MacEvent::WakeCmd);
        }));

        let cfg = shared.config.read().clone();
        let monitors = enumerate_monitors_mac();
        let initial_monitor_id = cfg
            .preferred_monitor_name
            .as_ref()
            .and_then(|name| monitors.iter().position(|m| &m.name == name))
            .unwrap_or(0);
        let (sr, ax) = check_permissions();
        {
            let mut ui = shared.ui.write();
            ui.monitors = monitors.clone();
            ui.active_monitor_id = initial_monitor_id;
            ui.screen_recording_granted = sr;
            ui.accessibility_granted = ax;
            ui.platform_notice = None;
        }

        let initial_mon = monitors
            .get(initial_monitor_id)
            .cloned()
            .unwrap_or_else(|| monitors[0].clone());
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

        let hub = Arc::new(CallbackHub {
            tx: ev_tx,
            latest_display_frame: Mutex::new(None),
            latest_window_frame: Mutex::new(None),
            bindings: RwLock::new(Vec::new()),
            drawing_or_selecting: std::sync::atomic::AtomicBool::new(false),
            selecting_spotlight: std::sync::atomic::AtomicBool::new(false),
            wheel_hook_active: std::sync::atomic::AtomicBool::new(false),
        });

        let init_hotkeys = cfg.hotkeys.clone();
        std::thread::Builder::new()
            .name("spotink-overlay-engine".to_string())
            .spawn(move || {
                let hub_raw = Arc::as_ptr(&hub) as *mut c_void;
                sync_hotkeys_to_hub(&init_hotkeys, &hub, hub_raw);
                let compositor = GpuCompositor::new().ok();

                let overlay_handle = unsafe {
                    spotink_mac_overlay_create(
                        initial_mon.x,
                        initial_mon.y,
                        initial_mon.width,
                        initial_mon.height,
                        initial_mon.dpi_scale,
                        on_mouse_cb,
                        hub_raw,
                    )
                };
                let overlay_surface = if !overlay_handle.is_null() {
                    let metal_layer = unsafe { spotink_mac_overlay_metal_layer(overlay_handle) };
                    compositor.as_ref().and_then(|c| {
                        match unsafe {
                            create_wgpu_surface_for_metal_layer(
                                c,
                                metal_layer,
                                initial_mon.width.max(1) as u32,
                                initial_mon.height.max(1) as u32,
                                true,
                            )
                        } {
                            Ok(surf) => Some(surf),
                            Err(err) => {
                                eprintln!("[SpotInk macOS] overlay surface failed: {}", err);
                                None
                            }
                        }
                    })
                } else {
                    None
                };

                let event_tap_handle = unsafe {
                    spotink_mac_event_tap_start(
                        on_hotkey_cb,
                        on_wheel_hook_cb,
                        on_perm_cb,
                        hub_raw,
                    )
                };

                let now = Instant::now();
                let mut runtime = MacEngineRuntime {
                    app,
                    shared,
                    cmd_rx,
                    hub,
                    hub_raw,
                    overlay_handle,
                    overlay_surface,
                    region_handle: std::ptr::null_mut(),
                    live_output_handle: std::ptr::null_mut(),
                    live_output_surface: None,
                    display_capture_handle: std::ptr::null_mut(),
                    window_capture_handle: std::ptr::null_mut(),
                    event_tap_handle,
                    compositor,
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
                    box_select_start: None,
                    stroke_space: StrokeCoordSpace::Screen1x,
                    last_tick_at: now,
                    render_pending: true,
                    live_output_dirty: false,
                    last_region_ui_sync: now,
                    live_share_mode: LiveShareMode::Off,
                    region_aspect: cfg.region_aspect,
                    region_rect: initial_region,
                    bound_window_hwnd: 0,
                    bound_window_title: String::new(),
                    last_bound_window_bounds: None,
                    live_last_source_size: None,
                    live_last_adapt_at: None,
                    available_windows: enumerate_bindable_windows_mac(),
                    last_screenshot_path: None,
                    last_screenshot_at: 0,
                    palette: cfg.palette,
                    launch_at_startup: cfg.launch_at_startup,
                    hotkeys: cfg.hotkeys,
                    hotkey_conflicts: BTreeMap::new(),
                    hotkey_error: None,
                    screen_recording_granted: sr,
                    accessibility_granted: ax,
                    quit_requested: false,
                };

                runtime.render_overlay_now();
                runtime.sync_ui();

                while !runtime.quit_requested {
                    let ev = if runtime.needs_vsync_loop() {
                        ev_rx.recv_timeout(Duration::from_millis(16)).ok()
                    } else {
                        ev_rx.recv().ok()
                    };

                    if let Some(first) = ev {
                        let mut pending = vec![first];
                        while let Ok(more) = ev_rx.try_recv() {
                            pending.push(more);
                        }
                        for item in pending {
                            match item {
                                MacEvent::WakeCmd => {
                                    while let Ok(cmd) = runtime.cmd_rx.try_recv() {
                                        runtime.handle_command(cmd);
                                    }
                                }
                                MacEvent::Mouse(mev) => runtime.handle_mouse_event(mev),
                                MacEvent::RegionChanged(x, y, w, h) => {
                                    runtime.region_rect = RegionRect { x, y, width: w, height: h };
                                    runtime.live_output_dirty = true;
                                    if runtime.last_region_ui_sync.elapsed() >= Duration::from_millis(80) {
                                        runtime.last_region_ui_sync = Instant::now();
                                        runtime.persist_config();
                                        runtime.sync_ui();
                                    }
                                }
                                MacEvent::LiveOutputClosed => {
                                    runtime.set_live_share_mode(LiveShareMode::Off);
                                }
                                MacEvent::HotkeyAction(act) => runtime.handle_hotkey_action(&act),
                                MacEvent::DrawingEditHotkey(dh) => match dh {
                                    DrawingHotkey::Undo => {
                                        if runtime.annotations.undo() {
                                            runtime.render_pending = true;
                                            runtime.live_output_dirty = true;
                                            runtime.sync_ui();
                                        }
                                    }
                                    DrawingHotkey::Redo => {
                                        if runtime.annotations.redo() {
                                            runtime.render_pending = true;
                                            runtime.live_output_dirty = true;
                                            runtime.sync_ui();
                                        }
                                    }
                                    DrawingHotkey::Escape => {
                                        if runtime.effects.spotlight_selecting {
                                            runtime.effects.spotlight_selecting = false;
                                            runtime.effects.draft_spotlight = None;
                                            runtime.is_dragging = false;
                                            runtime.update_hub_flags();
                                            runtime.sync_overlay_click_through_and_exclude();
                                            runtime.render_pending = true;
                                            runtime.sync_ui();
                                        }
                                    }
                                    DrawingHotkey::Tool(idx) => {
                                        let tool = match idx {
                                            0 => ToolKind::Pen,
                                            1 => ToolKind::Highlighter,
                                            2 => ToolKind::Line,
                                            3 => ToolKind::Arrow,
                                            4 => ToolKind::Rect,
                                            5 => ToolKind::Ellipse,
                                            6 => ToolKind::Eraser,
                                            7 => ToolKind::Laser,
                                            _ => ToolKind::Number,
                                        };
                                        runtime.active_tool = tool;
                                        runtime.set_drawing_mode(true);
                                        runtime.sync_ui();
                                    }
                                },
                                MacEvent::WheelAdjust { delta_steps, adjust_lens_size } => {
                                    if adjust_lens_size && runtime.effects.zoom_mode == ZoomMode::LocalLens {
                                        if runtime.effects.step_lens_size(delta_steps as f32 * 24.0) {
                                            runtime.persist_config();
                                            runtime.render_pending = true;
                                            runtime.live_output_dirty = true;
                                            runtime.sync_ui();
                                        }
                                    } else if runtime.effects.adjust_by_wheel(delta_steps) {
                                        runtime.persist_config();
                                        runtime.render_pending = true;
                                        runtime.live_output_dirty = true;
                                        runtime.sync_ui();
                                    }
                                }
                                MacEvent::PermissionsChanged => {
                                    runtime.refresh_permissions();
                                    runtime.sync_ui();
                                }
                                MacEvent::NewFrame => {}
                            }
                            if runtime.quit_requested {
                                break;
                            }
                        }
                    }

                    // Drain any remaining commands posted concurrently
                    while let Ok(cmd) = runtime.cmd_rx.try_recv() {
                        runtime.handle_command(cmd);
                    }

                    if !runtime.quit_requested {
                        runtime.tick_frame();
                    }
                }

                unsafe {
                    spotink_mac_hide_toolbar_tooltip();
                    spotink_mac_unregister_carbon_hotkeys();
                    spotink_mac_event_tap_stop(runtime.event_tap_handle);
                    spotink_mac_capture_stop(runtime.display_capture_handle);
                    spotink_mac_capture_stop(runtime.window_capture_handle);
                    spotink_mac_region_destroy(runtime.region_handle);
                    runtime.live_output_surface = None;
                    spotink_mac_live_output_destroy(runtime.live_output_handle);
                    runtime.overlay_surface = None;
                    spotink_mac_overlay_destroy(runtime.overlay_handle);
                }
            })
            .expect("spawn macos overlay engine thread");
    }
}
