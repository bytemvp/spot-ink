use crate::config::settings::{
    apply_launch_at_startup, default_palette, query_launch_at_startup, AppConfig,
};
use crate::engine::annotation::AnnotationEngine;
use crate::engine::effects::EffectState;
use crate::engine::gpu_compositor::{
    render_screenshot_cpu_fallback, save_and_copy_screenshot, CompositorSceneInput, GpuCompositor,
    GpuFrame,
};
use crate::engine::hotkey::{default_hotkey_map, validate_hotkey_change};
use crate::state::{
    EngineCommand, LiveShareMode, MonitorInfo, RegionAspectPreset, RegionRect, SharedAppState,
    ToolKind,
};
use std::collections::BTreeMap;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

fn discover_monitors(app: &AppHandle) -> Vec<MonitorInfo> {
    let primary_name = app
        .primary_monitor()
        .ok()
        .flatten()
        .and_then(|m| m.name().map(|n| n.to_string()));

    let mut out = Vec::new();
    if let Ok(list) = app.available_monitors() {
        for (id, mon) in list.into_iter().enumerate() {
            let pos = mon.position();
            let size = mon.size();
            let name = mon
                .name()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("unknown"))
                .unwrap_or_else(|| format!("Display {}", id + 1));
            let is_primary = primary_name
                .as_ref()
                .map(|p| p == &name)
                .unwrap_or(id == 0);
            out.push(MonitorInfo {
                id,
                handle_raw: (id + 1) as isize,
                name,
                x: pos.x,
                y: pos.y,
                width: size.width as i32,
                height: size.height as i32,
                dpi_scale: mon.scale_factor() as f32,
                is_primary,
            });
        }
    }
    if out.is_empty() {
        out.push(MonitorInfo {
            id: 0,
            handle_raw: 1,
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
    let x = mon.x + ((mon.width - w) / 2).max(0);
    let y = mon.y + ((mon.height - h) / 2).max(0);
    RegionRect {
        x,
        y,
        width: w,
        height: h,
    }
}

struct CrossPlatformRuntime {
    app: AppHandle,
    shared: Arc<SharedAppState>,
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
    live_share_mode: LiveShareMode,
    region_aspect: RegionAspectPreset,
    region_rect: RegionRect,
    palette: Vec<String>,
    launch_at_startup: bool,
    hotkeys: BTreeMap<String, String>,
    hotkey_conflicts: BTreeMap<String, String>,
    hotkey_error: Option<String>,
    last_screenshot_path: Option<String>,
    last_screenshot_at: u64,
    compositor: Option<GpuCompositor>,
    capture_bg_fn: Option<fn() -> Option<GpuFrame>>,
    quit_requested: bool,
}

impl CrossPlatformRuntime {
    fn current_monitor(&self) -> MonitorInfo {
        self.monitors
            .get(self.active_monitor_id)
            .cloned()
            .or_else(|| self.monitors.first().cloned())
            .unwrap_or(MonitorInfo {
                id: 0,
                handle_raw: 1,
                name: "Primary Display".to_string(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                dpi_scale: 1.0,
                is_primary: true,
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
            cfg.preferred_monitor_name = self.monitors.get(self.active_monitor_id).map(|m| m.name.clone());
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
            ui.zoom_mode = self.effects.zoom_mode;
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
            ui.palette = self.palette.clone();
            ui.launch_at_startup = self.launch_at_startup;
            ui.hotkeys = self.hotkeys.clone();
            ui.hotkey_conflicts = self.hotkey_conflicts.clone();
            ui.hotkey_error = self.hotkey_error.clone();
            ui.last_screenshot_path = self.last_screenshot_path.clone();
            ui.last_screenshot_at = self.last_screenshot_at;
            ui.clone()
        };
        let _ = self.app.emit("state-changed", snapshot);
    }

    fn ensure_compositor(&mut self) -> Option<&mut GpuCompositor> {
        if self.compositor.is_none() {
            match GpuCompositor::new() {
                Ok(comp) => self.compositor = Some(comp),
                Err(err) => {
                    eprintln!("GpuCompositor init failed, falling back to CPU: {}", err);
                }
            }
        }
        self.compositor.as_mut()
    }

    fn take_screenshot(&mut self) {
        let mon = self.current_monitor();
        let captured_bg = self.capture_bg_fn.and_then(|f| f());
        if let Some(bg) = captured_bg.as_ref() {
            if let Some(comp) = self.ensure_compositor() {
                comp.upload_live_frame(bg);
            }
        }
        let source_rect_local = if self.live_share_mode == LiveShareMode::Region {
            let sx = (self.region_rect.x - mon.x) as f32;
            let sy = (self.region_rect.y - mon.y) as f32;
            Some((
                sx,
                sy,
                self.region_rect.width.max(1) as f32,
                self.region_rect.height.max(1) as f32,
            ))
        } else {
            None
        };
        let (out_w, out_h) = match source_rect_local {
            Some((_, _, w, h)) => (w.round().max(1.0) as u32, h.round().max(1.0) as u32),
            None => (mon.width.max(1) as u32, mon.height.max(1) as u32),
        };

        let frame_res = if self.ensure_compositor().is_some() {
            let input = CompositorSceneInput {
                out_width: out_w,
                out_height: out_h,
                source_rect_local,
                use_window_frame: false,
                opaque_composite: true,
                engine: &self.annotations,
                effects: &self.effects,
                monitor: &mon,
            };
            self.compositor
                .as_mut()
                .expect("compositor initialized")
                .render_screenshot_frame(&input)
        } else {
            Err("no gpu compositor".to_string())
        };

        let frame = match frame_res {
            Ok(f) => f,
            Err(_) => {
                let input = CompositorSceneInput {
                    out_width: out_w,
                    out_height: out_h,
                    source_rect_local,
                    use_window_frame: false,
                    opaque_composite: true,
                    engine: &self.annotations,
                    effects: &self.effects,
                    monitor: &mon,
                };
                render_screenshot_cpu_fallback(&input, captured_bg.as_ref())
            }
        };

        if let Ok(path) = save_and_copy_screenshot(&frame) {
            self.last_screenshot_path = Some(path.to_string_lossy().to_string());
            self.last_screenshot_at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
        }
    }

    fn handle_command(&mut self, cmd: EngineCommand) {
        match cmd {
            EngineCommand::SetDrawingMode(enabled) => {
                self.drawing_mode = enabled;
                if !enabled && self.auto_clear_on_click_through {
                    self.annotations.clear();
                }
            }
            EngineCommand::SetTool(tool) => {
                self.active_tool = tool;
                self.drawing_mode = tool.is_drawing_tool();
            }
            EngineCommand::SetColor(hex) => {
                self.color_hex = hex;
                self.persist_config();
            }
            EngineCommand::SetStrokeWidth(w) => {
                self.stroke_width = w.clamp(1.0, 32.0);
                self.persist_config();
            }
            EngineCommand::SetHighlighterWidth(w) => {
                self.highlighter_width = w.clamp(8.0, 48.0);
                self.persist_config();
            }
            EngineCommand::SetPaletteColor(idx, hex) => {
                if idx < self.palette.len() {
                    self.palette[idx] = hex;
                    self.persist_config();
                }
            }
            EngineCommand::ResetPalette => {
                self.palette = default_palette();
                self.persist_config();
            }
            EngineCommand::SetAutoClear(enabled) => {
                self.auto_clear_on_click_through = enabled;
                self.persist_config();
            }
            EngineCommand::Undo => {
                self.annotations.undo();
            }
            EngineCommand::Redo => {
                self.annotations.redo();
            }
            EngineCommand::Clear => {
                self.annotations.clear();
            }
            EngineCommand::SelectMonitor(id) => {
                if id < self.monitors.len() {
                    self.active_monitor_id = id;
                    self.persist_config();
                }
            }
            EngineCommand::RefreshMonitors => {
                self.monitors = discover_monitors(&self.app);
                if self.active_monitor_id >= self.monitors.len() {
                    self.active_monitor_id = 0;
                }
            }
            EngineCommand::SetZoomMode(mode) => {
                self.effects.zoom_mode = mode;
                self.effects.zoom_locked = false;
            }
            EngineCommand::SetZoomCaptureMode(mode) => {
                self.effects.zoom_capture_mode = mode;
                self.persist_config();
            }
            EngineCommand::RefreshZoomSnapshot => {}
            EngineCommand::SetZoomFactor(factor) => {
                self.effects.target_zoom_factor = factor.clamp(1.25, 6.0);
                self.effects.current_zoom_factor = self.effects.target_zoom_factor;
                self.persist_config();
            }
            EngineCommand::StepZoomFactor(delta) => {
                if self.effects.step_zoom(delta) {
                    self.effects.current_zoom_factor = self.effects.target_zoom_factor;
                    self.persist_config();
                }
            }
            EngineCommand::SetZoomLocked(locked) => {
                self.effects.zoom_locked = locked;
            }
            EngineCommand::SetLensSize(size) => {
                self.effects.lens_size = size.clamp(160.0, 900.0);
                self.persist_config();
            }
            EngineCommand::StepLensSize(delta) => {
                if self.effects.step_lens_size(delta) {
                    self.persist_config();
                }
            }
            EngineCommand::SetLensDimensions(w, h) => {
                self.effects.lens_width = w.clamp(160.0, 1200.0);
                self.effects.lens_height = h.clamp(140.0, 900.0);
                self.persist_config();
            }
            EngineCommand::SetLensShape(shape) => {
                self.effects.lens_shape = shape;
                self.persist_config();
            }
            EngineCommand::SetFreeze(enabled) => {
                self.effects.freeze_enabled = enabled;
            }
            EngineCommand::SetSpotlightEnabled(enabled) => {
                self.effects.spotlight_enabled = enabled;
                if !enabled {
                    self.effects.spotlight_selecting = false;
                }
            }
            EngineCommand::SetSpotlightShape(shape) => {
                self.effects.spotlight_shape = shape;
                self.persist_config();
            }
            EngineCommand::StartSpotlightBoxSelect => {
                self.effects.spotlight_enabled = true;
                self.effects.spotlight_selecting = true;
                self.drawing_mode = false;
            }
            EngineCommand::UnlockSpotlight => {
                self.effects.spotlight_locked = false;
                self.effects.fixed_spotlight = None;
                self.effects.spotlight_selecting = false;
            }
            EngineCommand::SetSpotlightRadius(radius) => {
                self.effects.spotlight_radius = radius.clamp(50.0, 520.0);
                self.persist_config();
            }
            EngineCommand::SetSpotlightOpacity(opacity) => {
                self.effects.spotlight_opacity = opacity.clamp(0.15, 0.95);
                self.persist_config();
            }
            EngineCommand::SetSpotlightFeather(feather) => {
                self.effects.spotlight_feather = feather.clamp(0.0, 120.0);
                self.persist_config();
            }
            EngineCommand::SetLiveShareMode(mode) => {
                self.live_share_mode = mode;
            }
            EngineCommand::SetRegionAspect(aspect) => {
                self.region_aspect = aspect;
                self.persist_config();
            }
            EngineCommand::SetRegionPresetSize(width, height) => {
                let mon = self.current_monitor();
                let w = width.clamp(320, mon.width.max(320));
                let h = height.clamp(240, mon.height.max(240));
                self.region_rect = RegionRect {
                    x: mon.x + ((mon.width - w) / 2).max(0),
                    y: mon.y + ((mon.height - h) / 2).max(0),
                    width: w,
                    height: h,
                };
                self.persist_config();
            }
            EngineCommand::RefreshWindowList
            | EngineCommand::BindWindow(_)
            | EngineCommand::SendLiveOutputToBottom
            | EngineCommand::ResetLiveOutputPosition => {}
            EngineCommand::TakeScreenshot => self.take_screenshot(),
            EngineCommand::SetHotkey(action, combo) => {
                match validate_hotkey_change(&self.hotkeys, &action, &combo) {
                    Ok(normalized) => {
                        self.hotkeys.insert(action, normalized);
                        self.hotkey_error = None;
                        self.persist_config();
                    }
                    Err(err) => {
                        self.hotkey_error = Some(err);
                    }
                }
            }
            EngineCommand::ResetHotkeys => {
                self.hotkeys = default_hotkey_map();
                self.hotkey_error = None;
                self.persist_config();
            }
            EngineCommand::SetLaunchAtStartup(enabled) => {
                let ok = apply_launch_at_startup(enabled);
                self.launch_at_startup = if ok {
                    enabled
                } else {
                    query_launch_at_startup()
                };
                self.persist_config();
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
            }
            EngineCommand::PrepareForSettings => {
                self.drawing_mode = false;
                self.effects.spotlight_selecting = false;
            }
            EngineCommand::Shutdown => {
                self.persist_config();
                self.shared.flush_config_sync();
                self.quit_requested = true;
            }
        }
    }
}

pub fn start_overlay_engine(app: AppHandle, shared: Arc<SharedAppState>) {
    start_wayland_host_loop_inner(app, shared, None);
}

#[cfg(target_os = "linux")]
pub fn start_wayland_host_loop(
    app: AppHandle,
    shared: Arc<SharedAppState>,
    capture_bg_fn: fn() -> Option<GpuFrame>,
) {
    start_wayland_host_loop_inner(app, shared, Some(capture_bg_fn));
}

fn start_wayland_host_loop_inner(
    app: AppHandle,
    shared: Arc<SharedAppState>,
    capture_bg_fn: Option<fn() -> Option<GpuFrame>>,
) {
    let (tx, rx) = mpsc::channel();
    shared.attach_engine(tx);

    let cfg = shared.config.read().clone();
    let monitors = discover_monitors(&app);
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

    let initial_mon = monitors
        .get(initial_monitor_id)
        .cloned()
        .unwrap_or_else(|| monitors[0].clone());
    let initial_region = cfg
        .last_region_rect
        .unwrap_or_else(|| default_region_for_monitor(&initial_mon, cfg.region_aspect));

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

    std::thread::Builder::new()
        .name("spotink-overlay-engine".to_string())
        .spawn(move || {
            let mut runtime = CrossPlatformRuntime {
                app,
                shared,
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
                live_share_mode: LiveShareMode::Off,
                region_aspect: cfg.region_aspect,
                region_rect: initial_region,
                palette: cfg.palette,
                launch_at_startup: cfg.launch_at_startup,
                hotkeys: cfg.hotkeys,
                hotkey_conflicts: BTreeMap::new(),
                hotkey_error: None,
                last_screenshot_path: None,
                last_screenshot_at: 0,
                compositor: None,
                capture_bg_fn,
                quit_requested: false,
            };

            runtime.sync_ui();

            while let Ok(first) = rx.recv() {
                runtime.handle_command(first);
                while let Ok(next) = rx.try_recv() {
                    runtime.handle_command(next);
                    if runtime.quit_requested {
                        break;
                    }
                }
                if runtime.quit_requested {
                    break;
                }
                runtime.sync_ui();
            }
        })
        .expect("spawn cross-platform overlay engine thread");
}
