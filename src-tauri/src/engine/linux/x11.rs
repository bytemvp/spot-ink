use super::ffi::*;
use super::keysym::{vk_to_x11_keysym, x11_keysym_to_vk};
use crate::config::settings::{
    apply_launch_at_startup, default_palette, query_launch_at_startup, AppConfig,
};
use crate::engine::annotation::{AnnotationEngine, NormPoint};
use crate::engine::effects::{
    compute_adapted_live_output_size, is_visual_point_in_lens, lens_transform, EffectState,
    NormRect,
};
use crate::engine::gpu_compositor::{
    save_and_copy_screenshot, CompositorSceneInput, CompositorSurface, FramePixelFormat,
    GpuCompositor, GpuFrame, SoftwareCompositor,
};
use crate::engine::hotkey::{
    default_hotkey_map, parse_hotkey_combo, validate_hotkey_change, HotkeyModifiers,
    HOTKEY_ACTIONS,
};
use crate::state::{
    parse_hex_color, BindableWindowInfo, EngineCommand, LiveShareMode, MonitorInfo,
    RegionAspectPreset, RegionRect, SharedAppState, ToolKind, ZoomCaptureMode, ZoomMode,
};
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, XlibDisplayHandle, XlibWindowHandle,
};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::os::raw::c_ulong;
use std::ptr::NonNull;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StrokeCoordSpace {
    Screen1x,
    LocalLensZoom,
}

#[derive(Debug, Clone)]
struct X11HotkeyBinding {
    action: String,
    keysym: u32,
    modifiers: HotkeyModifiers,
}

fn mods_bits(m: HotkeyModifiers) -> u32 {
    let mut b = 0u32;
    if m.shift {
        b |= 1;
    }
    if m.ctrl {
        b |= 2;
    }
    if m.alt {
        b |= 4;
    }
    if m.cmd {
        b |= 8;
    }
    b
}

fn mods_match(raw: u32, m: HotkeyModifiers) -> bool {
    let shift = (raw & 1) != 0;
    let ctrl = (raw & 2) != 0;
    let alt = (raw & 4) != 0;
    let cmd = (raw & 8) != 0;
    shift == m.shift && ctrl == m.ctrl && alt == m.alt && cmd == m.cmd
}

fn enumerate_monitors_x11(ctx: *mut c_void) -> Vec<MonitorInfo> {
    let mut raw = vec![SpotInkX11Monitor::default(); 16];
    let count =
        unsafe { spotink_x11_enumerate_monitors(ctx, raw.as_mut_ptr(), raw.len() as u32) } as usize;
    let mut out = Vec::with_capacity(count);
    for (id, item) in raw.into_iter().take(count).enumerate() {
        let name = cstr_to_string(&item.name);
        out.push(MonitorInfo {
            id,
            handle_raw: item.output_id as isize,
            name: if name.is_empty() {
                format!("Display {}", id + 1)
            } else {
                name
            },
            x: item.x,
            y: item.y,
            width: item.width.max(1),
            height: item.height.max(1),
            dpi_scale: item.dpi_scale.clamp(0.75, 4.0),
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

fn enumerate_windows_x11(ctx: *mut c_void) -> Vec<BindableWindowInfo> {
    let mut raw = vec![SpotInkX11WindowInfo::default(); 64];
    let count =
        unsafe { spotink_x11_enumerate_windows(ctx, raw.as_mut_ptr(), raw.len() as u32) } as usize;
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

unsafe fn create_wgpu_surface_for_x11(
    compositor: &GpuCompositor,
    x11_ctx: *mut c_void,
    win_id: u64,
    visual_id: u64,
    width: u32,
    height: u32,
    transparent: bool,
) -> Result<CompositorSurface, String> {
    let dpy_ptr = spotink_x11_display_ptr(x11_ctx);
    let screen = spotink_x11_screen(x11_ctx);
    let dpy_handle = XlibDisplayHandle::new(NonNull::new(dpy_ptr), screen);
    let mut win_handle = XlibWindowHandle::new(win_id as c_ulong);
    win_handle.visual_id = visual_id as c_ulong;

    let target = wgpu::SurfaceTargetUnsafe::RawHandle {
        raw_display_handle: RawDisplayHandle::Xlib(dpy_handle),
        raw_window_handle: RawWindowHandle::Xlib(win_handle),
    };
    compositor.create_surface(target, width, height, transparent)
}

struct X11EngineRuntime {
    app: AppHandle,
    shared: Arc<SharedAppState>,
    cmd_rx: Receiver<EngineCommand>,
    x11_ctx: *mut c_void,
    compositor: Option<GpuCompositor>,
    software_compositor: SoftwareCompositor,
    use_software_overlay: bool,
    use_software_live: bool,
    platform_notice: Option<String>,
    live_clean_bg: Option<GpuFrame>,
    last_lens_rect_px: Option<(i32, i32, i32, i32)>,
    overlay_surface: Option<CompositorSurface>,
    live_output_surface: Option<CompositorSurface>,
    has_live_output: bool,
    has_region_frame: bool,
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
    live_last_restore_attempt_at: Option<Instant>,
    available_windows: Vec<BindableWindowInfo>,
    last_screenshot_path: Option<String>,
    last_screenshot_at: u64,
    palette: Vec<String>,
    launch_at_startup: bool,
    hotkeys: BTreeMap<String, String>,
    hotkey_bindings: Vec<X11HotkeyBinding>,
    hotkey_conflicts: BTreeMap<String, String>,
    hotkey_error: Option<String>,
    capture_scratch: Vec<u8>,
    window_capture_tick: u8,
    quit_requested: bool,
}

impl X11EngineRuntime {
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

    fn sync_overlay_click_through(&self) {
        let interactive = self.drawing_mode || self.effects.spotlight_selecting;
        if interactive {
            if let Some(tb) = self.app.get_webview_window("toolbar") {
                if tb.is_visible().unwrap_or(true) {
                    if let (Ok(pos), Ok(size)) = (tb.outer_position(), tb.outer_size()) {
                        unsafe {
                            spotink_x11_overlay_set_click_through_with_hole(
                                self.x11_ctx,
                                0,
                                pos.x,
                                pos.y,
                                size.width as i32,
                                size.height as i32,
                            );
                            spotink_x11_raise_self_ui_windows(self.x11_ctx);
                        }
                        return;
                    }
                }
            }
        }
        unsafe {
            spotink_x11_overlay_set_click_through(self.x11_ctx, u8::from(!interactive));
        }
    }

    fn upload_live_frame_all(&mut self, frame: &GpuFrame) {
        self.software_compositor.upload_live_frame(frame);
        if let Some(c) = self.compositor.as_mut() {
            c.upload_live_frame(frame);
        }
    }

    fn set_frozen_frame_all(&mut self, frame: Option<&GpuFrame>) {
        self.software_compositor.set_frozen_frame(frame);
        if let Some(c) = self.compositor.as_mut() {
            c.set_frozen_frame(frame);
        }
    }

    fn set_snapshot_frame_all(&mut self, frame: Option<&GpuFrame>) {
        self.software_compositor.set_snapshot_frame(frame);
        if let Some(c) = self.compositor.as_mut() {
            c.set_snapshot_frame(frame);
        }
    }

    fn upload_window_frame_all(&mut self, frame: &GpuFrame) {
        self.software_compositor.upload_window_frame(frame);
        if let Some(c) = self.compositor.as_mut() {
            c.upload_window_frame(frame);
        }
    }

    fn clear_window_frame_all(&mut self) {
        self.software_compositor.clear_window_frame();
        if let Some(c) = self.compositor.as_mut() {
            c.clear_window_frame();
        }
    }

    fn register_hotkeys(&mut self) {
        unsafe {
            spotink_x11_ungrab_all_hotkeys(self.x11_ctx);
        }
        self.hotkey_bindings.clear();
        let mut conflicts = BTreeMap::new();

        for meta in HOTKEY_ACTIONS {
            let combo = self
                .hotkeys
                .get(meta.action)
                .map(String::as_str)
                .unwrap_or(meta.default_combo);
            let parsed = parse_hotkey_combo(combo).or_else(|_| parse_hotkey_combo(meta.default_combo));
            if let Ok(p) = parsed {
                if let Some(ks) = vk_to_x11_keysym(p.vk) {
                    let ok = unsafe {
                        spotink_x11_grab_hotkey(self.x11_ctx, ks, mods_bits(p.modifiers)) != 0
                    };
                    if ok {
                        self.hotkey_bindings.push(X11HotkeyBinding {
                            action: meta.action.to_string(),
                            keysym: ks,
                            modifiers: p.modifiers,
                        });
                    } else {
                        conflicts.insert(
                            meta.action.to_string(),
                            format!("{} 已被系统或桌面环境占用", p.canonical),
                        );
                    }
                }
            }
        }

        let drawing_keys = self.drawing_mode;
        if self.effects.spotlight_selecting {
            unsafe {
                let _ = spotink_x11_grab_hotkey(self.x11_ctx, 0xFF1B, 0); // Escape
            }
        }
        if drawing_keys {
            unsafe {
                let _ = spotink_x11_grab_hotkey(self.x11_ctx, b'z' as u32, 2); // Ctrl+Z
                let _ = spotink_x11_grab_hotkey(self.x11_ctx, b'y' as u32, 2); // Ctrl+Y
                for k in b'1'..=b'9' {
                    let _ = spotink_x11_grab_hotkey(self.x11_ctx, k as u32, 0);
                }
            }
        }

        self.hotkey_conflicts = conflicts;
    }

    fn capture_monitor_frame(&mut self, mon: &MonitorInfo, hide_overlay_briefly: bool) -> Option<GpuFrame> {
        let w = mon.width.max(1) as u32;
        let h = mon.height.max(1) as u32;
        let bytes = (w as usize) * (h as usize) * 4;
        if self.capture_scratch.len() < bytes {
            self.capture_scratch.resize(bytes, 0);
        }

        if hide_overlay_briefly {
            unsafe { spotink_x11_overlay_set_visible(self.x11_ctx, 0) };
        }
        let ok = unsafe {
            spotink_x11_capture_region(
                self.x11_ctx,
                mon.x,
                mon.y,
                w as i32,
                h as i32,
                self.capture_scratch.as_mut_ptr(),
                bytes as u32,
            ) != 0
        };
        if hide_overlay_briefly {
            unsafe {
                spotink_x11_overlay_set_visible(self.x11_ctx, 1);
                spotink_x11_raise_self_ui_windows(self.x11_ctx);
            }
        }

        if !ok {
            return None;
        }
        Some(GpuFrame {
            width: w,
            height: h,
            pixels: self.capture_scratch[..bytes].to_vec(),
            format: FramePixelFormat::Bgra8,
        })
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
            ui.platform_notice = self.platform_notice.clone();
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
        self.register_hotkeys();
        self.sync_overlay_click_through();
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
                    spotink_x11_cursor_pos(
                        self.x11_ctx,
                        mon.x,
                        mon.y,
                        mon.width,
                        mon.height,
                        &mut nx,
                        &mut ny,
                    );
                }
                self.effects.open_zoom((nx, ny));
                if let Some(frame) = self.capture_monitor_frame(&mon, true) {
                    self.live_clean_bg = Some(frame.clone());
                    if self.effects.zoom_capture_mode == ZoomCaptureMode::ObsSnapshot {
                        self.set_snapshot_frame_all(Some(&frame));
                    } else {
                        self.upload_live_frame_all(&frame);
                    }
                }
                let (dest, _, _) = lens_transform(&mon, &self.effects);
                self.last_lens_rect_px = Some((
                    (dest.left.floor() as i32 - 8).max(0),
                    (dest.top.floor() as i32 - 8).max(0),
                    (dest.right.ceil() as i32 + 8).min(mon.width.max(1)),
                    (dest.bottom.ceil() as i32 + 8).min(mon.height.max(1)),
                ));
                self.register_hotkeys();
                self.sync_overlay_click_through();
                self.render_pending = true;
                self.live_output_dirty = true;
                self.sync_ui();
            }
            ZoomMode::Off => {
                if self.effects.zoom_mode == ZoomMode::Off || self.effects.zoom_closing {
                    return;
                }
                self.effects.request_close_zoom();
                self.register_hotkeys();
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
            if let Some(frame) = self.capture_monitor_frame(&mon, true) {
                self.set_frozen_frame_all(Some(&frame));
            }
        } else {
            self.set_frozen_frame_all(None);
        }
        self.effects.freeze_enabled = enabled;
        self.render_pending = true;
        self.live_output_dirty = true;
        self.sync_ui();
    }

    fn active_live_source_dimensions(&self) -> (u32, u32) {
        if self.live_share_mode == LiveShareMode::Window && self.bound_window_hwnd != 0 {
            let mut wx = 0;
            let mut wy = 0;
            let mut ww = 0;
            let mut wh = 0;
            let ok = unsafe {
                spotink_x11_get_window_bounds(
                    self.x11_ctx,
                    self.bound_window_hwnd as u64,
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

    fn adapt_live_output_to_source(&mut self, src_w: u32, src_h: u32, mon: &MonitorInfo) -> bool {
        if !self.has_live_output {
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
            spotink_x11_live_output_adapt_size(
                self.x11_ctx,
                cw,
                ch,
                mon.x,
                mon.y,
                mon.width,
                mon.height,
            );
        }
        self.live_last_source_size = Some((sw, sh));
        self.live_last_adapt_at = Some(Instant::now());
        true
    }

    fn ensure_live_output(&mut self, mon: &MonitorInfo) {
        if self.has_live_output {
            return;
        }
        let (src_w, src_h) = self.active_live_source_dimensions();
        let max_cw = ((mon.width as f32 * 0.76).round() as u32).max(240);
        let max_ch = ((mon.height as f32 * 0.76).round() as u32).max(160);
        let (cw, ch) = compute_adapted_live_output_size(src_w, src_h, max_cw, max_ch, 240, 160);
        let ow = cw as i32;
        let oh = ch as i32;
        let ox = mon.x + ((mon.width - ow) / 2).max(20);
        let oy = mon.y + ((mon.height - oh) / 2).max(20);
        let mut visual_id = 0u64;
        let win_id = unsafe {
            spotink_x11_live_output_create(self.x11_ctx, ox, oy, ow, oh, &mut visual_id)
        };
        if win_id != 0 {
            self.has_live_output = true;
            self.live_last_source_size = Some((src_w, src_h));
            self.live_last_adapt_at = Some(Instant::now());
            if let Some(comp) = self.compositor.as_ref() {
                if let Ok(surf) = unsafe {
                    create_wgpu_surface_for_x11(
                        comp,
                        self.x11_ctx,
                        win_id,
                        visual_id,
                        ow as u32,
                        oh as u32,
                        false,
                    )
                } {
                    self.live_output_surface = Some(surf);
                }
            }
        }
    }

    fn set_live_share_mode(&mut self, mode: LiveShareMode) {
        if self.live_share_mode == mode {
            return;
        }
        self.live_share_mode = mode;
        let mon = self.current_monitor();

        if mode != LiveShareMode::Window {
            self.last_bound_window_bounds = None;
            self.clear_window_frame_all();
        }
        self.live_last_source_size = None;
        self.live_last_adapt_at = None;

        match mode {
            LiveShareMode::Off => {
                if self.has_region_frame {
                    unsafe { spotink_x11_region_destroy(self.x11_ctx) };
                    self.has_region_frame = false;
                }
                self.live_output_surface = None;
                if self.has_live_output {
                    unsafe { spotink_x11_live_output_destroy(self.x11_ctx) };
                    self.has_live_output = false;
                }
                self.live_last_restore_attempt_at = None;
            }
            LiveShareMode::Region => {
                self.region_rect = apply_aspect_to_region(self.region_rect, self.region_aspect, &mon);
                if !self.has_region_frame {
                    let wid = unsafe {
                        spotink_x11_region_create(
                            self.x11_ctx,
                            self.region_rect.x,
                            self.region_rect.y,
                            self.region_rect.width,
                            self.region_rect.height,
                            aspect_code(self.region_aspect),
                            mon.x,
                            mon.y,
                            mon.width,
                            mon.height,
                        )
                    };
                    self.has_region_frame = wid != 0;
                } else {
                    unsafe {
                        spotink_x11_region_update(
                            self.x11_ctx,
                            self.region_rect.x,
                            self.region_rect.y,
                            self.region_rect.width,
                            self.region_rect.height,
                            aspect_code(self.region_aspect),
                            mon.x,
                            mon.y,
                            mon.width,
                            mon.height,
                        );
                    }
                }
                self.ensure_live_output(&mon);
            }
            LiveShareMode::Window => {
                if self.has_region_frame {
                    unsafe { spotink_x11_region_destroy(self.x11_ctx) };
                    self.has_region_frame = false;
                }
                self.available_windows = enumerate_windows_x11(self.x11_ctx);
                if self.bound_window_hwnd == 0 {
                    if let Some(first) = self.available_windows.first() {
                        self.bound_window_hwnd = first.hwnd_raw;
                        self.bound_window_title = first.title.clone();
                    }
                }
                self.ensure_live_output(&mon);
            }
        }

        self.render_pending = true;
        self.live_output_dirty = true;
        self.sync_ui();
    }

    fn poll_window_capture(&mut self) {
        if self.live_share_mode != LiveShareMode::Window || self.bound_window_hwnd == 0 {
            return;
        }
        let max_bytes = 3840 * 2160 * 4;
        if self.capture_scratch.len() < max_bytes {
            self.capture_scratch.resize(max_bytes, 0);
        }
        let mut ww = 0u32;
        let mut wh = 0u32;
        let ok = unsafe {
            spotink_x11_capture_window(
                self.x11_ctx,
                self.bound_window_hwnd as u64,
                self.capture_scratch.as_mut_ptr(),
                max_bytes as u32,
                &mut ww,
                &mut wh,
            ) != 0
        };
        if ok && ww > 0 && wh > 0 {
            let need = (ww as usize) * (wh as usize) * 4;
            let frame = GpuFrame {
                width: ww,
                height: wh,
                pixels: self.capture_scratch[..need].to_vec(),
                format: FramePixelFormat::Bgra8,
            };
            self.upload_window_frame_all(&frame);
            self.live_output_dirty = true;
        }
    }

    fn take_screenshot(&mut self) {
        let mon = self.current_monitor();
        if !self.effects.freeze_enabled && self.live_share_mode != LiveShareMode::Window {
            if let Some(frame) = self.capture_monitor_frame(&mon, true) {
                self.upload_live_frame_all(&frame);
            }
        } else if self.live_share_mode == LiveShareMode::Window {
            self.poll_window_capture();
        }

        let (source_rect_local, use_window_frame, out_w, out_h) = match self.live_share_mode {
            LiveShareMode::Window if self.bound_window_hwnd != 0 => {
                let mut wx = 0;
                let mut wy = 0;
                let mut ww = 1280;
                let mut wh = 720;
                let ok = unsafe {
                    spotink_x11_get_window_bounds(
                        self.x11_ctx,
                        self.bound_window_hwnd as u64,
                        &mut wx,
                        &mut wy,
                        &mut ww,
                        &mut wh,
                    ) != 0
                };
                if ok && ww > 0 && wh > 0 {
                    (
                        Some(((wx - mon.x) as f32, (wy - mon.y) as f32, ww as f32, wh as f32)),
                        true,
                        ww as u32,
                        wh as u32,
                    )
                } else {
                    (None, false, mon.width as u32, mon.height as u32)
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
                self.region_rect.width.max(1) as u32,
                self.region_rect.height.max(1) as u32,
            ),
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
                .unwrap_or_else(|_| self.software_compositor.render_screenshot_rgba(&input, None))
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
            self.software_compositor.render_screenshot_rgba(&input, None)
        };

        if let Ok(path) = save_and_copy_screenshot(&frame) {
            self.last_screenshot_path = Some(path.to_string_lossy().to_string());
            self.last_screenshot_at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
        }
        self.render_pending = true;
        self.sync_ui();
    }

    fn desktop_point_from_visual(&self, vx: f32, vy: f32, mon: &MonitorInfo) -> (f32, f32) {
        match self.stroke_space {
            StrokeCoordSpace::Screen1x => (vx, vy),
            StrokeCoordSpace::LocalLensZoom => {
                let (_, _, t) = lens_transform(mon, &self.effects);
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
                    if let Some(frame) = self.capture_monitor_frame(&mon, true) {
                        self.set_snapshot_frame_all(Some(&frame));
                        self.render_pending = true;
                        self.live_output_dirty = true;
                    }
                }
            }
            "toggle_freeze" => self.set_freeze(!self.effects.freeze_enabled),
            "toggle_spotlight" => {
                self.effects.spotlight_enabled = !self.effects.spotlight_enabled;
                if !self.effects.spotlight_enabled {
                    self.effects.spotlight_selecting = false;
                }
                self.register_hotkeys();
                self.sync_overlay_click_through();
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
                self.register_hotkeys();
                self.sync_overlay_click_through();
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

    fn handle_x11_event(&mut self, ev: SpotInkX11Event) {
        let mon = self.current_monitor();
        let mon_w = mon.width.max(1) as f32;
        let mon_h = mon.height.max(1) as f32;
        let shift_held = (ev.modifiers & 1) != 0;

        match ev.kind {
            1 => {
                let vx = ev.x as f32;
                let vy = ev.y as f32;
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
            2 => {
                if !self.is_dragging {
                    return;
                }
                let vx = ev.x as f32;
                let vy = ev.y as f32;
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
            3 => {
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
                    self.register_hotkeys();
                    self.sync_overlay_click_through();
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
            4 => {
                if self.effects.spotlight_selecting {
                    self.effects.spotlight_selecting = false;
                    self.effects.draft_spotlight = None;
                    self.is_dragging = false;
                    self.register_hotkeys();
                    self.sync_overlay_click_through();
                    self.render_pending = true;
                    self.sync_ui();
                } else if self.is_dragging {
                    self.is_dragging = false;
                    self.annotations.cancel_draft();
                    self.annotations.end_laser();
                    self.render_pending = true;
                }
            }
            5 | 7 => {
                let ctrl = (ev.modifiers & 2) != 0;
                let alt = (ev.modifiers & 4) != 0;
                if (ev.kind == 7 && (ctrl || alt)) || ev.kind == 5 {
                    if !ctrl && alt && self.effects.zoom_mode == ZoomMode::LocalLens {
                        if self.effects.step_lens_size(ev.delta as f32 * 24.0) {
                            self.persist_config();
                            self.render_pending = true;
                            self.live_output_dirty = true;
                            self.sync_ui();
                        }
                    } else if (ctrl || self.effects.needs_wheel_hook())
                        && self.effects.adjust_by_wheel(ev.delta)
                    {
                        self.persist_config();
                        self.render_pending = true;
                        self.live_output_dirty = true;
                        self.sync_ui();
                    } else if ev.kind == 5 && self.drawing_mode {
                        if self.active_tool == ToolKind::Highlighter {
                            self.highlighter_width = (self.highlighter_width + ev.delta as f32 * 2.0).clamp(8.0, 48.0);
                        } else {
                            self.stroke_width = (self.stroke_width + ev.delta as f32).clamp(1.0, 32.0);
                        }
                        self.persist_config();
                        self.sync_ui();
                    }
                }
            }
            6 => {
                if let Some(matched) = self
                    .hotkey_bindings
                    .iter()
                    .find(|b| b.keysym == ev.keysym && mods_match(ev.modifiers, b.modifiers))
                    .map(|b| b.action.clone())
                {
                    self.handle_hotkey_action(&matched);
                    return;
                }
                if ev.keysym == 0xFF1B {
                    if self.effects.spotlight_selecting {
                        self.effects.spotlight_selecting = false;
                        self.effects.draft_spotlight = None;
                        self.is_dragging = false;
                        self.register_hotkeys();
                        self.sync_overlay_click_through();
                        self.render_pending = true;
                        self.sync_ui();
                    }
                    return;
                }
                if self.drawing_mode {
                    if let Some(vk) = x11_keysym_to_vk(ev.keysym) {
                        let ctrl = (ev.modifiers & 2) != 0;
                        if ctrl && vk == b'Z' as u32 {
                            if self.annotations.undo() {
                                self.render_pending = true;
                                self.live_output_dirty = true;
                                self.sync_ui();
                            }
                        } else if ctrl && vk == b'Y' as u32 {
                            if self.annotations.redo() {
                                self.render_pending = true;
                                self.live_output_dirty = true;
                                self.sync_ui();
                            }
                        } else if (b'1' as u32..=b'9' as u32).contains(&vk) && ev.modifiers == 0 {
                            let tool = match (vk - b'1' as u32) as u8 {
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
                            self.active_tool = tool;
                            self.set_drawing_mode(true);
                            self.sync_ui();
                        }
                    }
                }
            }
            8 => {
                self.region_rect = RegionRect {
                    x: ev.x,
                    y: ev.y,
                    width: ev.w,
                    height: ev.h,
                };
                self.live_output_dirty = true;
                if self.last_region_ui_sync.elapsed().as_millis() >= 80 {
                    self.last_region_ui_sync = Instant::now();
                    self.persist_config();
                    self.sync_ui();
                }
            }
            9 => self.set_live_share_mode(LiveShareMode::Off),
            10 => {
                self.monitors = enumerate_monitors_x11(self.x11_ctx);
                if self.active_monitor_id >= self.monitors.len() {
                    self.active_monitor_id = 0;
                }
                let mon = self.current_monitor();
                unsafe {
                    spotink_x11_overlay_set_geometry(
                        self.x11_ctx,
                        mon.x,
                        mon.y,
                        mon.width,
                        mon.height,
                    );
                }
                if let (Some(c), Some(s)) = (self.compositor.as_ref(), self.overlay_surface.as_mut()) {
                    c.resize_surface(s, mon.width as u32, mon.height as u32);
                }
                self.render_pending = true;
                self.sync_ui();
            }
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
            EngineCommand::SelectMonitor(id) => {
                if id < self.monitors.len() {
                    self.active_monitor_id = id;
                    let mon = self.current_monitor();
                    unsafe {
                        spotink_x11_overlay_set_geometry(
                            self.x11_ctx,
                            mon.x,
                            mon.y,
                            mon.width,
                            mon.height,
                        );
                    }
                    if let (Some(c), Some(s)) =
                        (self.compositor.as_ref(), self.overlay_surface.as_mut())
                    {
                        c.resize_surface(s, mon.width as u32, mon.height as u32);
                    }
                    self.region_rect = clamp_region_to_monitor(self.region_rect, &mon);
                    self.persist_config();
                    self.render_pending = true;
                    self.live_output_dirty = true;
                    self.sync_ui();
                }
            }
            EngineCommand::RefreshMonitors => {
                self.monitors = enumerate_monitors_x11(self.x11_ctx);
                if self.active_monitor_id >= self.monitors.len() {
                    self.active_monitor_id = 0;
                }
                self.sync_ui();
            }
            EngineCommand::SetZoomMode(mode) => self.set_zoom_mode(mode),
            EngineCommand::SetZoomCaptureMode(mode) => {
                self.effects.zoom_capture_mode = mode;
                self.persist_config();
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::RefreshZoomSnapshot => {
                if self.effects.zoom_mode != ZoomMode::Off {
                    let mon = self.current_monitor();
                    if let Some(frame) = self.capture_monitor_frame(&mon, true) {
                        self.set_snapshot_frame_all(Some(&frame));
                        self.render_pending = true;
                        self.live_output_dirty = true;
                    }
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
                self.register_hotkeys();
                self.sync_overlay_click_through();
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
                self.register_hotkeys();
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
                if self.has_region_frame {
                    unsafe {
                        spotink_x11_region_update(
                            self.x11_ctx,
                            self.region_rect.x,
                            self.region_rect.y,
                            self.region_rect.width,
                            self.region_rect.height,
                            aspect_code(aspect),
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
                if self.has_region_frame {
                    unsafe {
                        spotink_x11_region_update(
                            self.x11_ctx,
                            self.region_rect.x,
                            self.region_rect.y,
                            self.region_rect.width,
                            self.region_rect.height,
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
                self.available_windows = enumerate_windows_x11(self.x11_ctx);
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
                self.live_output_dirty = true;
                self.sync_ui();
            }
            EngineCommand::SendLiveOutputToBottom => {
                if self.has_live_output {
                    unsafe { spotink_x11_live_output_send_to_bottom(self.x11_ctx) };
                }
            }
            EngineCommand::ResetLiveOutputPosition => {
                if self.has_live_output {
                    let mon = self.current_monitor();
                    let (src_w, src_h) = self.active_live_source_dimensions();
                    let max_cw = ((mon.width as f32 * 0.76).round() as u32).max(240);
                    let max_ch = ((mon.height as f32 * 0.76).round() as u32).max(160);
                    let (cw, ch) =
                        compute_adapted_live_output_size(src_w, src_h, max_cw, max_ch, 240, 160);
                    let ow = cw as i32;
                    let oh = ch as i32;
                    let ox = mon.x + ((mon.width - ow) / 2).max(20);
                    let oy = mon.y + ((mon.height - oh) / 2).max(20);
                    unsafe { spotink_x11_live_output_reset_position(self.x11_ctx, ox, oy, ow, oh) };
                    self.live_last_source_size = Some((src_w, src_h));
                    self.live_last_adapt_at = Some(Instant::now());
                    self.live_last_restore_attempt_at = None;
                    self.live_output_dirty = true;
                }
            }
            EngineCommand::TakeScreenshot => self.take_screenshot(),
            EngineCommand::SetHotkey(action, combo) => {
                match validate_hotkey_change(&self.hotkeys, &action, &combo) {
                    Ok(norm) => {
                        self.hotkeys.insert(action, norm);
                        self.hotkey_error = None;
                        self.register_hotkeys();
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
                self.register_hotkeys();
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
                self.register_hotkeys();
                {
                    let mut ui = self.shared.ui.write();
                    ui.theme = cfg.theme;
                    ui.orientation = cfg.orientation;
                    ui.toolbar_collapsed = cfg.toolbar_collapsed;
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
                self.register_hotkeys();
                self.sync_overlay_click_through();
            }
            EngineCommand::Shutdown => {
                self.persist_config();
                self.shared.flush_config_sync();
                self.quit_requested = true;
            }
        }
    }

    fn tick_frame(&mut self) {
        let dt = self.last_tick_at.elapsed().as_secs_f32();
        self.last_tick_at = Instant::now();
        let mon = self.current_monitor();

        if self.effects.needs_follow_loop() {
            let mut nx = self.effects.cursor_norm.0;
            let mut ny = self.effects.cursor_norm.1;
            unsafe {
                spotink_x11_cursor_pos(
                    self.x11_ctx,
                    mon.x,
                    mon.y,
                    mon.width,
                    mon.height,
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
                self.last_lens_rect_px = None;
                self.live_clean_bg = None;
                self.register_hotkeys();
                self.sync_overlay_click_through();
                self.render_pending = true;
                self.live_output_dirty = true;
                self.sync_ui();
            }
        }

        if self.effects.zoom_mode == ZoomMode::Off {
            self.last_lens_rect_px = None;
            self.live_clean_bg = None;
        }

        let need_live_capture = !self.effects.freeze_enabled
            && ((self.effects.zoom_mode != ZoomMode::Off
                && self.effects.zoom_capture_mode == ZoomCaptureMode::LiveDxgi)
                || self.live_share_mode == LiveShareMode::Region);

        if need_live_capture {
            if let Some(mut frame) = self.capture_monitor_frame(&mon, false) {
                if self.effects.zoom_mode == ZoomMode::LocalLens && !self.effects.zoom_closing {
                    if let (Some((lx0, ly0, lx1, ly1)), Some(prev)) =
                        (self.last_lens_rect_px, self.live_clean_bg.as_ref())
                    {
                        if prev.width == frame.width
                            && prev.height == frame.height
                            && prev.format == frame.format
                        {
                            let fw = frame.width as i32;
                            let fh = frame.height as i32;
                            let x0 = lx0.clamp(0, fw);
                            let y0 = ly0.clamp(0, fh);
                            let x1 = lx1.clamp(0, fw);
                            let y1 = ly1.clamp(0, fh);
                            if x1 > x0 && y1 > y0 {
                                let stride = frame.width as usize * 4;
                                let row_bytes = (x1 - x0) as usize * 4;
                                for row in y0..y1 {
                                    let off = (row as usize) * stride + (x0 as usize) * 4;
                                    frame.pixels[off..off + row_bytes]
                                        .copy_from_slice(&prev.pixels[off..off + row_bytes]);
                                }
                            }
                        }
                    }
                    self.live_clean_bg = Some(frame.clone());
                    let (dest, _, _) = lens_transform(&mon, &self.effects);
                    self.last_lens_rect_px = Some((
                        (dest.left.floor() as i32 - 8).max(0),
                        (dest.top.floor() as i32 - 8).max(0),
                        (dest.right.ceil() as i32 + 8).min(mon.width.max(1)),
                        (dest.bottom.ceil() as i32 + 8).min(mon.height.max(1)),
                    ));
                }
                self.upload_live_frame_all(&frame);
                if self.effects.zoom_mode != ZoomMode::Off {
                    self.render_pending = true;
                }
                if self.live_share_mode == LiveShareMode::Region {
                    self.live_output_dirty = true;
                }
            }
        }

        if self.live_share_mode == LiveShareMode::Window {
            self.window_capture_tick = self.window_capture_tick.wrapping_add(1);
            if self.window_capture_tick.is_multiple_of(2) {
                self.poll_window_capture();
            }
        }

        if self.annotations.tick_laser(dt) {
            self.render_pending = true;
            if self.live_share_mode != LiveShareMode::Off {
                self.live_output_dirty = true;
            }
        }

        if self.render_pending {
            let out_w = self
                .overlay_surface
                .as_ref()
                .map(|s| s.width)
                .unwrap_or_else(|| mon.width.max(1) as u32);
            let out_h = self
                .overlay_surface
                .as_ref()
                .map(|s| s.height)
                .unwrap_or_else(|| mon.height.max(1) as u32);
            let input = CompositorSceneInput {
                out_width: out_w,
                out_height: out_h,
                source_rect_local: None,
                use_window_frame: false,
                opaque_composite: false,
                engine: &self.annotations,
                effects: &self.effects,
                monitor: &mon,
            };
            let mut presented_gpu = false;
            if !self.use_software_overlay {
                if let (Some(c), Some(s)) = (self.compositor.as_mut(), self.overlay_surface.as_ref()) {
                    match c.render_to_surface(s, &input) {
                        Ok(()) => presented_gpu = true,
                        Err(err) => {
                            eprintln!(
                                "[SpotInk X11] GPU overlay present failed ({err}); falling back to software ARGB"
                            );
                            self.use_software_overlay = true;
                        }
                    }
                }
            }
            if !presented_gpu {
                let bgra = self.software_compositor.render_scene_bgra(&input);
                unsafe {
                    spotink_x11_overlay_present_bgra(
                        self.x11_ctx,
                        bgra.as_ptr(),
                        input.out_width,
                        input.out_height,
                    );
                }
            }
            self.render_pending = false;
        }

        if self.live_output_dirty && self.has_live_output && self.live_share_mode != LiveShareMode::Off {
            let mut ow = 1u32;
            let mut oh = 1u32;
            let mut minimized = 0u8;
            unsafe {
                spotink_x11_live_output_get_state(self.x11_ctx, &mut ow, &mut oh, &mut minimized);
            }
            if minimized != 0 {
                let can_try = self
                    .live_last_restore_attempt_at
                    .map(|t| t.elapsed() >= Duration::from_millis(500))
                    .unwrap_or(true);
                if can_try {
                    self.live_last_restore_attempt_at = Some(Instant::now());
                    unsafe {
                        spotink_x11_live_output_ensure_unminimized_at_bottom(self.x11_ctx);
                        spotink_x11_live_output_get_state(
                            self.x11_ctx,
                            &mut ow,
                            &mut oh,
                            &mut minimized,
                        );
                    }
                }
            }
            if minimized == 0 {
                let (source_rect_local, use_window_frame) = match self.live_share_mode {
                    LiveShareMode::Window if self.bound_window_hwnd != 0 => {
                        let mut wx = 0;
                        let mut wy = 0;
                        let mut ww = 0;
                        let mut wh = 0;
                        let ok = unsafe {
                            spotink_x11_get_window_bounds(
                                self.x11_ctx,
                                self.bound_window_hwnd as u64,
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
                    if self.adapt_live_output_to_source(
                        sw.round().max(1.0) as u32,
                        sh.round().max(1.0) as u32,
                        &mon,
                    ) {
                        unsafe {
                            spotink_x11_live_output_get_state(
                                self.x11_ctx,
                                &mut ow,
                                &mut oh,
                                &mut minimized,
                            );
                        }
                    }
                }

                let mut presented_live_gpu = false;
                if !self.use_software_live {
                    if let (Some(c), Some(s)) =
                        (self.compositor.as_mut(), self.live_output_surface.as_mut())
                    {
                        c.resize_surface(s, ow, oh);
                        let input = CompositorSceneInput {
                            out_width: s.width,
                            out_height: s.height,
                            source_rect_local,
                            use_window_frame,
                            opaque_composite: true,
                            engine: &self.annotations,
                            effects: &self.effects,
                            monitor: &mon,
                        };
                        if c.render_to_surface(s, &input).is_ok() {
                            presented_live_gpu = true;
                        } else {
                            self.use_software_live = true;
                        }
                    }
                }
                if !presented_live_gpu {
                    let input = CompositorSceneInput {
                        out_width: ow.max(1),
                        out_height: oh.max(1),
                        source_rect_local,
                        use_window_frame,
                        opaque_composite: true,
                        engine: &self.annotations,
                        effects: &self.effects,
                        monitor: &mon,
                    };
                    let bgra = self.software_compositor.render_scene_bgra(&input);
                    unsafe {
                        spotink_x11_live_output_present_bgra(
                            self.x11_ctx,
                            bgra.as_ptr(),
                            ow.max(1),
                            oh.max(1),
                        );
                    }
                }
            }
            self.live_output_dirty = false;
        }
    }
}

pub fn start_x11_engine(app: AppHandle, shared: Arc<SharedAppState>) -> bool {
    let x11_ctx = unsafe { spotink_x11_init() };
    if x11_ctx.is_null() {
        return false;
    }

    let mut pipe_fds = [0i32; 2];
    if unsafe { libc::pipe(pipe_fds.as_mut_ptr()) } != 0 {
        unsafe { spotink_x11_shutdown(x11_ctx) };
        return false;
    }
    let wake_read_fd = pipe_fds[0];
    let wake_write_fd = pipe_fds[1];
    unsafe {
        let flags = libc::fcntl(wake_read_fd, libc::F_GETFL);
        let _ = libc::fcntl(wake_read_fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
    }

    let (cmd_tx, cmd_rx) = mpsc::channel();
    shared.attach_engine(cmd_tx);
    shared.attach_waker(Arc::new(move || {
        let byte = [1u8; 1];
        unsafe {
            let _ = libc::write(wake_write_fd, byte.as_ptr() as *const c_void, 1);
        }
    }));

    let cfg = shared.config.read().clone();
    let monitors = enumerate_monitors_x11(x11_ctx);
    let initial_monitor_id = cfg
        .preferred_monitor_name
        .as_ref()
        .and_then(|name| monitors.iter().position(|m| &m.name == name))
        .unwrap_or(0);
    let has_compositor = unsafe { spotink_x11_has_compositor(x11_ctx) != 0 };
    let platform_notice = if has_compositor {
        None
    } else {
        Some("未检测到 X11 桌面合成器（如 picom / KWin / Mutter）：透明叠加层可能无法正常透明，建议启用窗口合成器。".to_string())
    };
    {
        let mut ui = shared.ui.write();
        ui.monitors = monitors.clone();
        ui.active_monitor_id = initial_monitor_id;
        ui.platform_notice = platform_notice.clone();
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

    let mut visual_id = 0u64;
    let overlay_win = unsafe {
        spotink_x11_overlay_create(
            x11_ctx,
            initial_mon.x,
            initial_mon.y,
            initial_mon.width,
            initial_mon.height,
            &mut visual_id,
        )
    };
    let (compositor, overlay_surface, use_software_overlay, use_software_live) =
        if overlay_win != 0 {
            let dpy_ptr = unsafe { spotink_x11_display_ptr(x11_ctx) };
            let screen = unsafe { spotink_x11_screen(x11_ctx) };
            let dpy_handle = XlibDisplayHandle::new(NonNull::new(dpy_ptr), screen);
            let mut win_handle = XlibWindowHandle::new(overlay_win as c_ulong);
            win_handle.visual_id = visual_id as c_ulong;
            let target = wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: RawDisplayHandle::Xlib(dpy_handle),
                raw_window_handle: RawWindowHandle::Xlib(win_handle),
            };
            match unsafe {
                GpuCompositor::new_for_surface(
                    target,
                    initial_mon.width.max(1) as u32,
                    initial_mon.height.max(1) as u32,
                    true,
                )
            } {
                Ok((comp, surf)) => (Some(comp), Some(surf), false, false),
                Err(err) => {
                    eprintln!(
                        "[SpotInk X11] GPU overlay unavailable ({err}); enabling software ARGB compositor"
                    );
                    (None, None, true, true)
                }
            }
        } else {
            (None, None, true, true)
        };

    let x11_ptr_usize = x11_ctx as usize;
    std::thread::Builder::new()
        .name("spotink-overlay-engine".to_string())
        .spawn(move || {
            let x11_ctx = x11_ptr_usize as *mut c_void;
            let now = Instant::now();
            let mut runtime = X11EngineRuntime {
                app,
                shared,
                cmd_rx,
                x11_ctx,
                compositor,
                software_compositor: SoftwareCompositor::new(),
                use_software_overlay,
                use_software_live,
                platform_notice,
                live_clean_bg: None,
                last_lens_rect_px: None,
                overlay_surface,
                live_output_surface: None,
                has_live_output: false,
                has_region_frame: false,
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
                live_last_restore_attempt_at: None,
                available_windows: enumerate_windows_x11(x11_ctx),
                last_screenshot_path: None,
                last_screenshot_at: 0,
                palette: cfg.palette,
                launch_at_startup: cfg.launch_at_startup,
                hotkeys: cfg.hotkeys,
                hotkey_bindings: Vec::new(),
                hotkey_conflicts: BTreeMap::new(),
                hotkey_error: None,
                capture_scratch: Vec::new(),
                window_capture_tick: 0,
                quit_requested: false,
            };

            runtime.register_hotkeys();
            runtime.tick_frame();
            runtime.sync_ui();

            let x11_fd = unsafe { spotink_x11_connection_fd(x11_ctx) };
            let mut ev = SpotInkX11Event::default();
            let mut drain_buf = [0u8; 64];

            while !runtime.quit_requested {
                let mut fds = [
                    libc::pollfd {
                        fd: x11_fd,
                        events: libc::POLLIN,
                        revents: 0,
                    },
                    libc::pollfd {
                        fd: wake_read_fd,
                        events: libc::POLLIN,
                        revents: 0,
                    },
                ];
                let timeout_ms = if runtime.needs_vsync_loop() { 16 } else { -1 };
                unsafe {
                    let _ = libc::poll(fds.as_mut_ptr(), 2, timeout_ms);
                    if (fds[1].revents & libc::POLLIN) != 0 {
                        while libc::read(wake_read_fd, drain_buf.as_mut_ptr() as *mut c_void, drain_buf.len()) > 0 {}
                    }
                }

                while let Ok(cmd) = runtime.cmd_rx.try_recv() {
                    runtime.handle_command(cmd);
                    if runtime.quit_requested {
                        break;
                    }
                }
                if runtime.quit_requested {
                    break;
                }

                while unsafe { spotink_x11_poll_event(x11_ctx, &mut ev) != 0 } {
                    runtime.handle_x11_event(ev);
                    if runtime.quit_requested {
                        break;
                    }
                }
                if !runtime.quit_requested {
                    runtime.tick_frame();
                }
            }

            runtime.live_output_surface = None;
            runtime.overlay_surface = None;
            unsafe {
                libc::close(wake_read_fd);
                libc::close(wake_write_fd);
                spotink_x11_shutdown(x11_ctx);
            }
        })
        .expect("spawn x11 overlay engine thread");

    true
}
