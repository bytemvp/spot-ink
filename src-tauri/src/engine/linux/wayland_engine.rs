use super::wayland::{
    capture_wayland_screenshot_frame_with_interactive, WaylandCompositorInfo,
};
use crate::config::settings::{
    apply_launch_at_startup, default_palette, query_launch_at_startup, AppConfig,
};
use crate::engine::annotation::{AnnotationEngine, NormPoint};
use crate::engine::effects::{is_visual_point_in_lens, lens_transform, EffectState, NormRect};
use crate::engine::gpu_compositor::{
    save_and_copy_screenshot, CompositorSceneInput, FramePixelFormat, GpuFrame, SoftwareCompositor,
};
use crate::engine::hotkey::{default_hotkey_map, validate_hotkey_change};
use crate::state::{
    parse_hex_color, EngineCommand, LiveShareMode, MonitorInfo, RegionAspectPreset, RegionRect,
    SharedAppState, ToolKind, ZoomCaptureMode, ZoomMode,
};
use std::collections::BTreeMap;
use std::ffi::{c_void, CStr};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::ptr;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region, wl_registry, wl_seat,
    wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1, zwlr_layer_surface_v1,
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1, zwlr_screencopy_manager_v1,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StrokeCoordSpace {
    Screen1x,
    LocalLensZoom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverlayBackendKind {
    LayerShell,
    XdgToplevel,
}

#[derive(Clone)]
struct OutputEntry {
    global_name: u32,
    wl_output: wl_output::WlOutput,
    x: i32,
    y: i32,
    mode_w: i32,
    mode_h: i32,
    scale: i32,
    name: String,
    description: String,
}

impl OutputEntry {
    fn new(global_name: u32, wl_output: wl_output::WlOutput) -> Self {
        Self {
            global_name,
            wl_output,
            x: 0,
            y: 0,
            mode_w: 0,
            mode_h: 0,
            scale: 1,
            name: String::new(),
            description: String::new(),
        }
    }

    fn display_name(&self, idx: usize) -> String {
        let candidate = if !self.name.trim().is_empty() {
            self.name.trim()
        } else if !self.description.trim().is_empty() {
            self.description.trim()
        } else {
            ""
        };
        if candidate.is_empty() || candidate.eq_ignore_ascii_case("unknown") {
            format!("Display {}", idx + 1)
        } else {
            candidate.to_string()
        }
    }
}

struct ShmMmap {
    ptr: *mut u8,
    len: usize,
}

// Safety: ShmMmap uniquely owns an mmap region in the process address space and is
// never shared across threads concurrently; transferring ownership to the engine
// thread is safe.
unsafe impl Send for ShmMmap {}

impl ShmMmap {
    fn map(fd: &OwnedFd, len: usize) -> Result<Self, String> {
        let ptr = map_shm_fd(fd, len)?;
        Ok(Self { ptr, len })
    }

    fn as_slice(&self) -> &[u8] {
        if self.ptr.is_null() || self.len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
        }
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        if self.ptr.is_null() || self.len == 0 {
            &mut []
        } else {
            unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
        }
    }
}

impl Drop for ShmMmap {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.len > 0 {
            unsafe {
                libc::munmap(self.ptr as *mut c_void, self.len);
            }
        }
    }
}

struct ShmSlot {
    pool: wl_shm_pool::WlShmPool,
    buffer: wl_buffer::WlBuffer,
    mmap: ShmMmap,
    width: i32,
    height: i32,
    busy: bool,
}

impl Drop for ShmSlot {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
    }
}

struct ScreencopyJob {
    format: Option<wl_shm::Format>,
    width: u32,
    height: u32,
    stride: u32,
    y_invert: bool,
    copied: bool,
    done: bool,
    failed: bool,
    mmap: Option<ShmMmap>,
    pool: Option<wl_shm_pool::WlShmPool>,
    buffer: Option<wl_buffer::WlBuffer>,
    _fd: Option<OwnedFd>,
}

impl Drop for ScreencopyJob {
    fn drop(&mut self) {
        if let Some(buf) = self.buffer.take() {
            buf.destroy();
        }
        if let Some(pool) = self.pool.take() {
            pool.destroy();
        }
    }
}

#[derive(Default)]
struct ModifierTracker {
    shift: bool,
    ctrl: bool,
    alt: bool,
}

impl ModifierTracker {
    fn update_evdev(&mut self, key: u32, pressed: bool) -> bool {
        match key {
            42 | 54 => {
                self.shift = pressed;
                true
            }
            29 | 97 => {
                self.ctrl = pressed;
                true
            }
            56 | 100 => {
                self.alt = pressed;
                true
            }
            125 | 126 => true,
            _ => false,
        }
    }

    fn clear(&mut self) {
        self.shift = false;
        self.ctrl = false;
        self.alt = false;
    }
}

#[derive(Debug, Clone)]
enum InputEvent {
    PointerMotion { sx: f64, sy: f64 },
    PointerButton { button: u32, pressed: bool },
    PointerAxis { delta: i32 },
    KeyPress { key: u32 },
}

struct WaylandApp {
    compositor: Option<wl_compositor::WlCompositor>,
    compositor_version: u32,
    shm: Option<wl_shm::WlShm>,
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    xdg_wm_base: Option<xdg_wm_base::XdgWmBase>,
    screencopy_mgr: Option<zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1>,
    screencopy_version: u32,
    #[allow(dead_code)]
    seat: Option<wl_seat::WlSeat>,
    #[allow(dead_code)]
    pointer: Option<wl_pointer::WlPointer>,
    #[allow(dead_code)]
    keyboard: Option<wl_keyboard::WlKeyboard>,

    outputs: Vec<OutputEntry>,
    outputs_dirty: bool,

    wl_surface: Option<wl_surface::WlSurface>,
    layer_surface: Option<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1>,
    xdg_surface: Option<xdg_surface::XdgSurface>,
    xdg_toplevel: Option<xdg_toplevel::XdgToplevel>,

    logical_w: i32,
    logical_h: i32,
    configured: bool,
    surface_closed: bool,
    needs_render: bool,

    shm_slots: [Option<ShmSlot>; 2],
    screencopy_job: Option<ScreencopyJob>,
    modifiers: ModifierTracker,
    pending_events: Vec<InputEvent>,
    axis_accum: f64,
}

impl WaylandApp {
    fn new() -> Self {
        Self {
            compositor: None,
            compositor_version: 1,
            shm: None,
            layer_shell: None,
            xdg_wm_base: None,
            screencopy_mgr: None,
            screencopy_version: 1,
            seat: None,
            pointer: None,
            keyboard: None,
            outputs: Vec::new(),
            outputs_dirty: false,
            wl_surface: None,
            layer_surface: None,
            xdg_surface: None,
            xdg_toplevel: None,
            logical_w: 1920,
            logical_h: 1080,
            configured: false,
            surface_closed: false,
            needs_render: false,
            shm_slots: [None, None],
            screencopy_job: None,
            modifiers: ModifierTracker::default(),
            pending_events: Vec::new(),
            axis_accum: 0.0,
        }
    }
}

fn create_shm_fd(len: usize) -> Result<OwnedFd, String> {
    let size = len.max(4) as libc::off_t;
    let name = CStr::from_bytes_with_nul(b"spotink-wl-shm\0").expect("valid cstr");
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    let owned = if fd >= 0 {
        unsafe { OwnedFd::from_raw_fd(fd) }
    } else {
        let shm_name_str = format!("/spotink-wl-{}\0", std::process::id());
        let shm_cstr = CStr::from_bytes_with_nul(shm_name_str.as_bytes())
            .map_err(|e| format!("shm name cstr failed: {}", e))?;
        let sfd = unsafe {
            libc::shm_open(
                shm_cstr.as_ptr(),
                libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
                0o600,
            )
        };
        if sfd < 0 {
            return Err(format!("shm_open failed: {}", std::io::Error::last_os_error()));
        }
        unsafe {
            libc::shm_unlink(shm_cstr.as_ptr());
            OwnedFd::from_raw_fd(sfd)
        }
    };
    let rc = unsafe { libc::ftruncate(owned.as_raw_fd(), size) };
    if rc != 0 {
        return Err(format!("ftruncate failed: {}", std::io::Error::last_os_error()));
    }
    Ok(owned)
}

fn map_shm_fd(fd: &OwnedFd, len: usize) -> Result<*mut u8, String> {
    let ptr = unsafe {
        libc::mmap(
            ptr::null_mut(),
            len.max(4),
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd.as_raw_fd(),
            0,
        )
    };
    if ptr == libc::MAP_FAILED || ptr.is_null() {
        return Err(format!("mmap failed: {}", std::io::Error::last_os_error()));
    }
    Ok(ptr as *mut u8)
}

impl Dispatch<wl_registry::WlRegistry, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => match interface.as_str() {
                "wl_compositor" => {
                    let v = version.min(6);
                    state.compositor = Some(registry.bind(name, v, qh, ()));
                    state.compositor_version = v;
                }
                "wl_shm" => {
                    state.shm = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "zwlr_layer_shell_v1" => {
                    state.layer_shell = Some(registry.bind(name, version.min(4), qh, ()));
                }
                "xdg_wm_base" => {
                    state.xdg_wm_base = Some(registry.bind(name, version.min(5), qh, ()));
                }
                "zwlr_screencopy_manager_v1" => {
                    let v = version.min(3);
                    state.screencopy_mgr = Some(registry.bind(name, v, qh, ()));
                    state.screencopy_version = v;
                }
                "wl_seat" => {
                    state.seat = Some(registry.bind(name, version.min(7), qh, ()));
                }
                "wl_output" => {
                    let output: wl_output::WlOutput = registry.bind(name, version.min(4), qh, name);
                    state.outputs.push(OutputEntry::new(name, output));
                }
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                let prev_len = state.outputs.len();
                state.outputs.retain(|o| o.global_name != name);
                if state.outputs.len() != prev_len {
                    state.outputs_dirty = true;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for WaylandApp {
    fn event(
        state: &mut Self,
        _proxy: &wl_output::WlOutput,
        event: wl_output::Event,
        global_name: &u32,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let Some(entry) = state
            .outputs
            .iter_mut()
            .find(|o| o.global_name == *global_name)
        else {
            return;
        };
        match event {
            wl_output::Event::Geometry { x, y, .. } => {
                entry.x = x;
                entry.y = y;
            }
            wl_output::Event::Mode {
                flags,
                width,
                height,
                ..
            } => {
                if matches!(flags, WEnum::Value(m) if m.contains(wl_output::Mode::Current))
                    || entry.mode_w <= 0
                {
                    entry.mode_w = width.max(1);
                    entry.mode_h = height.max(1);
                }
            }
            wl_output::Event::Scale { factor } => {
                entry.scale = factor.max(1);
            }
            wl_output::Event::Name { name } => {
                entry.name = name;
            }
            wl_output::Event::Description { description } => {
                entry.description = description;
            }
            wl_output::Event::Done => {
                state.outputs_dirty = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
                state.pointer = Some(seat.get_pointer(qh, ()));
            }
            if caps.contains(wl_seat::Capability::Keyboard) && state.keyboard.is_none() {
                state.keyboard = Some(seat.get_keyboard(qh, ()));
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        _pointer: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface_x,
                surface_y,
                ..
            }
            | wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.pending_events.push(InputEvent::PointerMotion {
                    sx: surface_x,
                    sy: surface_y,
                });
            }
            wl_pointer::Event::Button {
                button,
                state: WEnum::Value(st),
                ..
            } => {
                state.pending_events.push(InputEvent::PointerButton {
                    button,
                    pressed: st == wl_pointer::ButtonState::Pressed,
                });
            }
            wl_pointer::Event::Axis { axis, value, .. } => {
                if matches!(axis, WEnum::Value(wl_pointer::Axis::VerticalScroll)) {
                    state.axis_accum += value;
                    if state.axis_accum.abs() >= 10.0 {
                        let steps = (state.axis_accum / 10.0).trunc() as i32;
                        state.axis_accum -= steps as f64 * 10.0;
                        // Wayland positive vertical scroll value = scroll down -> delta -1
                        let delta = -steps;
                        if delta != 0 {
                            state.pending_events.push(InputEvent::PointerAxis { delta });
                        }
                    } else if value.abs() > 0.1 {
                        let delta = if value < 0.0 { 1 } else { -1 };
                        state.axis_accum = 0.0;
                        state.pending_events.push(InputEvent::PointerAxis { delta });
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        _keyboard: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(st),
                ..
            } => {
                let pressed = st == wl_keyboard::KeyState::Pressed;
                if !state.modifiers.update_evdev(key, pressed) && pressed {
                    state.pending_events.push(InputEvent::KeyPress { key });
                }
            }
            wl_keyboard::Event::Leave { .. } => {
                state.modifiers.clear();
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, usize> for WaylandApp {
    fn event(
        state: &mut Self,
        _proxy: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        slot_idx: &usize,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_buffer::Event::Release) {
            if let Some(slot) = state.shm_slots.get_mut(*slot_idx).and_then(|o| o.as_mut()) {
                slot.busy = false;
            }
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for WaylandApp {
    fn event(
        _state: &mut Self,
        wm_base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        xdg_surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg_surface.ack_configure(serial);
            state.configured = true;
            state.needs_render = true;
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        _toplevel: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                if width > 0 && height > 0 {
                    state.logical_w = width;
                    state.logical_h = height;
                    state.needs_render = true;
                }
            }
            xdg_toplevel::Event::Close => {
                state.surface_closed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        layer_surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer_surface.ack_configure(serial);
                if width > 0 && height > 0 {
                    state.logical_w = width as i32;
                    state.logical_h = height as i32;
                }
                state.configured = true;
                state.needs_render = true;
            }
            zwlr_layer_surface_v1::Event::Closed => {
                state.surface_closed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        frame: &zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let Some(shm) = state.shm.clone() else {
            return;
        };
        let sc_ver = state.screencopy_version;
        let Some(job) = state.screencopy_job.as_mut() else {
            return;
        };
        let prepare_and_copy = |job: &mut ScreencopyJob| {
            if job.copied || job.width == 0 || job.height == 0 || job.stride == 0 {
                return;
            }
            let fmt = job.format.unwrap_or(wl_shm::Format::Argb8888);
            let len = (job.stride as usize) * (job.height as usize);
            let Ok(fd) = create_shm_fd(len) else {
                job.failed = true;
                return;
            };
            let Ok(mmap) = ShmMmap::map(&fd, len) else {
                job.failed = true;
                return;
            };
            let pool = shm.create_pool(fd.as_fd(), len as i32, qh, ());
            let buffer = pool.create_buffer(
                0,
                job.width as i32,
                job.height as i32,
                job.stride as i32,
                fmt,
                qh,
                99,
            );
            frame.copy(&buffer);
            job.mmap = Some(mmap);
            job.pool = Some(pool);
            job.buffer = Some(buffer);
            job._fd = Some(fd);
            job.copied = true;
        };

        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format: WEnum::Value(fmt),
                width,
                height,
                stride,
            } => {
                let supported = matches!(
                    fmt,
                    wl_shm::Format::Argb8888
                        | wl_shm::Format::Xrgb8888
                        | wl_shm::Format::Abgr8888
                        | wl_shm::Format::Xbgr8888
                );
                if supported && job.format.is_none() {
                    job.format = Some(fmt);
                    job.width = width;
                    job.height = height;
                    job.stride = stride;
                    if sc_ver < 3 {
                        prepare_and_copy(job);
                    }
                }
            }
            zwlr_screencopy_frame_v1::Event::BufferDone => {
                prepare_and_copy(job);
            }
            zwlr_screencopy_frame_v1::Event::Flags {
                flags: WEnum::Value(f),
            } => {
                job.y_invert = f.contains(zwlr_screencopy_frame_v1::Flags::YInvert);
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                job.done = true;
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                job.failed = true;
            }
            _ => {}
        }
    }
}

delegate_noop!(WaylandApp: ignore wl_compositor::WlCompositor);
delegate_noop!(WaylandApp: ignore wl_surface::WlSurface);
delegate_noop!(WaylandApp: ignore wl_region::WlRegion);
delegate_noop!(WaylandApp: ignore wl_shm::WlShm);
delegate_noop!(WaylandApp: ignore wl_shm_pool::WlShmPool);
delegate_noop!(WaylandApp: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(WaylandApp: ignore zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1);

fn discover_monitors_from_state(app: &AppHandle, wl: &WaylandApp) -> Vec<MonitorInfo> {
    let mut out = Vec::new();
    for (id, entry) in wl.outputs.iter().enumerate() {
        if entry.mode_w > 0 && entry.mode_h > 0 {
            out.push(MonitorInfo {
                id,
                handle_raw: entry.global_name as isize,
                name: entry.display_name(id),
                x: entry.x,
                y: entry.y,
                width: entry.mode_w,
                height: entry.mode_h,
                dpi_scale: entry.scale.max(1) as f32,
                is_primary: id == 0,
            });
        }
    }
    if !out.is_empty() {
        return out;
    }

    if let Ok(list) = app.available_monitors() {
        for (id, mon) in list.into_iter().enumerate() {
            let pos = mon.position();
            let size = mon.size();
            let name = mon
                .name()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("unknown"))
                .unwrap_or_else(|| format!("Display {}", id + 1));
            out.push(MonitorInfo {
                id,
                handle_raw: (id + 1) as isize,
                name,
                x: pos.x,
                y: pos.y,
                width: size.width as i32,
                height: size.height as i32,
                dpi_scale: mon.scale_factor() as f32,
                is_primary: id == 0,
            });
        }
    }

    if out.is_empty() {
        out.push(MonitorInfo {
            id: 0,
            handle_raw: 1,
            name: "Display 1".to_string(),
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
    RegionRect {
        x,
        y,
        width: w,
        height: h,
    }
}

struct WaylandRuntime {
    app: AppHandle,
    shared: Arc<SharedAppState>,
    cmd_rx: Receiver<EngineCommand>,
    conn: Connection,
    qh: QueueHandle<WaylandApp>,
    wl: WaylandApp,
    backend_kind: OverlayBackendKind,
    compositor: SoftwareCompositor,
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
    live_share_mode: LiveShareMode,
    region_aspect: RegionAspectPreset,
    region_rect: RegionRect,
    last_screenshot_path: Option<String>,
    last_screenshot_at: u64,
    palette: Vec<String>,
    launch_at_startup: bool,
    hotkeys: BTreeMap<String, String>,
    hotkey_conflicts: BTreeMap<String, String>,
    hotkey_error: Option<String>,
    platform_notice: String,
    quit_requested: bool,
}

impl WaylandRuntime {
    fn current_monitor(&self) -> MonitorInfo {
        self.monitors
            .get(self.active_monitor_id)
            .cloned()
            .or_else(|| self.monitors.first().cloned())
            .unwrap_or(MonitorInfo {
                id: 0,
                handle_raw: 1,
                name: "Display 1".to_string(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                dpi_scale: 1.0,
                is_primary: true,
            })
    }

    fn current_wl_output(&self) -> Option<&wl_output::WlOutput> {
        let mon = self.current_monitor();
        self.wl
            .outputs
            .iter()
            .find(|o| o.global_name as isize == mon.handle_raw)
            .or_else(|| self.wl.outputs.first())
            .map(|o| &o.wl_output)
    }

    fn current_scale(&self) -> i32 {
        let mon = self.current_monitor();
        self.wl
            .outputs
            .iter()
            .find(|o| o.global_name as isize == mon.handle_raw)
            .or_else(|| self.wl.outputs.first())
            .map(|o| o.scale.max(1))
            .unwrap_or_else(|| mon.dpi_scale.round().max(1.0) as i32)
    }

    fn is_interactive(&self) -> bool {
        let follow_zoom = self.effects.zoom_mode == ZoomMode::LocalLens
            && !self.effects.zoom_closing
            && !self.effects.zoom_locked;
        let follow_spotlight = self.effects.spotlight_enabled && !self.effects.spotlight_locked;
        self.drawing_mode
            || self.effects.spotlight_selecting
            || follow_zoom
            || follow_spotlight
    }

    fn has_visible_overlay_content(&self) -> bool {
        self.drawing_mode
            || self.effects.spotlight_enabled
            || self.effects.zoom_mode != ZoomMode::Off
            || self.effects.freeze_enabled
            || !self.annotations.items().is_empty()
            || self.annotations.draft().is_some()
            || self.annotations.has_active_laser()
    }

    fn needs_vsync_loop(&self) -> bool {
        self.effects.needs_follow_loop() || self.annotations.has_active_laser()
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
            ui.last_screenshot_path = self.last_screenshot_path.clone();
            ui.last_screenshot_at = self.last_screenshot_at;
            ui.palette = self.palette.clone();
            ui.launch_at_startup = self.launch_at_startup;
            ui.hotkeys = self.hotkeys.clone();
            ui.hotkey_conflicts = self.hotkey_conflicts.clone();
            ui.hotkey_error = self.hotkey_error.clone();
            ui.platform_notice = Some(self.platform_notice.clone());
            ui.clone()
        };
        let _ = self.app.emit("state-changed", snapshot);
    }

    fn destroy_overlay_surface(&mut self) {
        self.wl.shm_slots = [None, None];
        if let Some(ls) = self.wl.layer_surface.take() {
            ls.destroy();
        }
        if let Some(tl) = self.wl.xdg_toplevel.take() {
            tl.destroy();
        }
        if let Some(xs) = self.wl.xdg_surface.take() {
            xs.destroy();
        }
        if let Some(surf) = self.wl.wl_surface.take() {
            surf.destroy();
        }
        self.wl.configured = false;
        let _ = self.conn.flush();
    }

    fn create_layer_shell_surface(&mut self, event_queue: &mut wayland_client::EventQueue<WaylandApp>) {
        self.destroy_overlay_surface();
        let (Some(comp), Some(layer_shell)) =
            (self.wl.compositor.as_ref(), self.wl.layer_shell.as_ref())
        else {
            return;
        };
        let target_out = self.current_wl_output().cloned();
        let mon = self.current_monitor();
        let scale = self.current_scale().max(1);
        self.wl.logical_w = (mon.width / scale).max(1);
        self.wl.logical_h = (mon.height / scale).max(1);

        let surface = comp.create_surface(&self.qh, ());
        let layer_surface = layer_shell.get_layer_surface(
            &surface,
            target_out.as_ref(),
            zwlr_layer_shell_v1::Layer::Overlay,
            "spotink-overlay".to_string(),
            &self.qh,
            (),
        );
        layer_surface.set_anchor(
            zwlr_layer_surface_v1::Anchor::Top
                | zwlr_layer_surface_v1::Anchor::Bottom
                | zwlr_layer_surface_v1::Anchor::Left
                | zwlr_layer_surface_v1::Anchor::Right,
        );
        layer_surface.set_exclusive_zone(-1);
        layer_surface.set_size(0, 0);
        layer_surface.set_keyboard_interactivity(
            zwlr_layer_surface_v1::KeyboardInteractivity::None,
        );
        let empty = comp.create_region(&self.qh, ());
        surface.set_input_region(Some(&empty));
        empty.destroy();
        surface.commit();

        self.wl.wl_surface = Some(surface);
        self.wl.layer_surface = Some(layer_surface);
        self.wl.surface_closed = false;

        let _ = event_queue.roundtrip(&mut self.wl);
        self.sync_surface_interactivity();
        self.render_pending = true;
    }

    fn ensure_xdg_surface(&mut self, event_queue: &mut wayland_client::EventQueue<WaylandApp>) {
        if self.wl.wl_surface.is_some() {
            return;
        }
        let (Some(comp), Some(wm_base)) =
            (self.wl.compositor.as_ref(), self.wl.xdg_wm_base.as_ref())
        else {
            return;
        };
        let target_out = self.current_wl_output().cloned();
        let mon = self.current_monitor();
        let scale = self.current_scale().max(1);
        self.wl.logical_w = (mon.width / scale).max(1);
        self.wl.logical_h = (mon.height / scale).max(1);

        let surface = comp.create_surface(&self.qh, ());
        let xdg_surf = wm_base.get_xdg_surface(&surface, &self.qh, ());
        let toplevel = xdg_surf.get_toplevel(&self.qh, ());
        toplevel.set_title("SpotInk Overlay".to_string());
        toplevel.set_app_id("spotink-overlay".to_string());
        toplevel.set_fullscreen(target_out.as_ref());
        surface.commit();

        self.wl.wl_surface = Some(surface);
        self.wl.xdg_surface = Some(xdg_surf);
        self.wl.xdg_toplevel = Some(toplevel);
        self.wl.configured = false;
        self.wl.surface_closed = false;

        let _ = event_queue.roundtrip(&mut self.wl);
        self.sync_surface_interactivity();
        self.render_pending = true;
    }

    fn sync_surface_presence_and_input(
        &mut self,
        event_queue: &mut wayland_client::EventQueue<WaylandApp>,
    ) {
        match self.backend_kind {
            OverlayBackendKind::LayerShell => {
                if self.wl.wl_surface.is_none() {
                    self.create_layer_shell_surface(event_queue);
                } else {
                    self.sync_surface_interactivity();
                }
            }
            OverlayBackendKind::XdgToplevel => {
                if self.has_visible_overlay_content() {
                    self.ensure_xdg_surface(event_queue);
                    self.sync_surface_interactivity();
                } else if self.wl.wl_surface.is_some() {
                    self.destroy_overlay_surface();
                }
            }
        }
    }

    fn sync_surface_interactivity(&self) {
        let Some(comp) = self.wl.compositor.as_ref() else {
            return;
        };
        let Some(surf) = self.wl.wl_surface.as_ref() else {
            return;
        };
        let interactive = self.is_interactive();
        if interactive {
            surf.set_input_region(None);
        } else {
            let empty = comp.create_region(&self.qh, ());
            surf.set_input_region(Some(&empty));
            empty.destroy();
        }

        if let Some(ls) = self.wl.layer_surface.as_ref() {
            let kbd = if self.drawing_mode || self.effects.spotlight_selecting {
                zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive
            } else if interactive {
                zwlr_layer_surface_v1::KeyboardInteractivity::OnDemand
            } else {
                zwlr_layer_surface_v1::KeyboardInteractivity::None
            };
            ls.set_keyboard_interactivity(kbd);
        }
        surf.commit();
        let _ = self.conn.flush();
    }

    fn capture_desktop_frame(
        &mut self,
        event_queue: &mut wayland_client::EventQueue<WaylandApp>,
        allow_interactive_portal: bool,
    ) -> Option<GpuFrame> {
        // Prefer zero-dialog in-process wlr-screencopy when supported
        if let (Some(mgr), Some(out)) = (
            self.wl.screencopy_mgr.clone(),
            self.current_wl_output().cloned(),
        ) {
            if let Some(frame) = self.capture_via_screencopy(event_queue, &mgr, &out) {
                return Some(frame);
            }
        }

        // For GNOME xdg_toplevel mode, temporarily hide our fullscreen window before capturing
        let was_xdg_mapped =
            self.backend_kind == OverlayBackendKind::XdgToplevel && self.wl.wl_surface.is_some();
        if was_xdg_mapped {
            self.destroy_overlay_surface();
        }
        let captured = capture_wayland_screenshot_frame_with_interactive(allow_interactive_portal);
        if was_xdg_mapped && self.has_visible_overlay_content() {
            self.ensure_xdg_surface(event_queue);
        }
        captured
    }

    fn capture_via_screencopy(
        &mut self,
        event_queue: &mut wayland_client::EventQueue<WaylandApp>,
        mgr: &zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
        output: &wl_output::WlOutput,
    ) -> Option<GpuFrame> {
        self.wl.screencopy_job = Some(ScreencopyJob {
            format: None,
            width: 0,
            height: 0,
            stride: 0,
            y_invert: false,
            copied: false,
            done: false,
            failed: false,
            mmap: None,
            pool: None,
            buffer: None,
            _fd: None,
        });

        let sc_frame = mgr.capture_output(0, output, &self.qh, ());
        let deadline = Instant::now() + Duration::from_millis(450);

        loop {
            let _ = event_queue.flush();
            let _ = event_queue.dispatch_pending(&mut self.wl);
            let finished = match &self.wl.screencopy_job {
                Some(j) => j.done || j.failed,
                None => true,
            };
            if finished || Instant::now() >= deadline {
                break;
            }
            if let Some(guard) = self.conn.prepare_read() {
                let wl_backend = self.conn.backend();
                let fd = wl_backend.poll_fd();
                let mut pfd = libc::pollfd {
                    fd: fd.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                let remain = deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .min(100) as i32;
                let rc = unsafe { libc::poll(&mut pfd, 1, remain.max(1)) };
                if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
                    let _ = guard.read();
                    let _ = event_queue.dispatch_pending(&mut self.wl);
                } else {
                    drop(guard);
                }
            }
        }

        sc_frame.destroy();
        let job = self.wl.screencopy_job.take()?;
        if !job.done || job.failed || job.width == 0 || job.height == 0 {
            return None;
        }
        let Some(mmap) = job.mmap.as_ref() else {
            return None;
        };

        let w = job.width;
        let h = job.height;
        let stride = job.stride as usize;
        let fmt = job.format.unwrap_or(wl_shm::Format::Argb8888);
        let src_slice = mmap.as_slice();
        let mut out = vec![0u8; (w as usize) * (h as usize) * 4];

        for row in 0..h as usize {
            let src_row = if job.y_invert {
                (h as usize - 1) - row
            } else {
                row
            };
            let s_off = src_row * stride;
            let d_off = row * (w as usize) * 4;
            if s_off + (w as usize) * 4 > src_slice.len() {
                return None;
            }
            let row_src = &src_slice[s_off..s_off + (w as usize) * 4];
            let row_dst = &mut out[d_off..d_off + (w as usize) * 4];
            match fmt {
                wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888 => {
                    row_dst.copy_from_slice(row_src);
                    for px in row_dst.as_chunks_mut::<4>().0 {
                        px[3] = 255;
                    }
                }
                wl_shm::Format::Abgr8888 | wl_shm::Format::Xbgr8888 => {
                    for (dst, src) in row_dst
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(row_src.as_chunks::<4>().0.iter())
                    {
                        *dst = [src[2], src[1], src[0], 255];
                    }
                }
                _ => return None,
            }
        }

        Some(GpuFrame {
            width: w,
            height: h,
            pixels: out,
            format: FramePixelFormat::Bgra8,
        })
    }

    fn present_overlay_frame(&mut self) {
        if !self.wl.configured {
            return;
        }
        let Some(shm) = self.wl.shm.clone() else {
            return;
        };
        if self.wl.wl_surface.is_none() {
            return;
        }

        let scale = self.current_scale().max(1);
        let buf_w = (self.wl.logical_w.max(1) * scale).max(1) as u32;
        let buf_h = (self.wl.logical_h.max(1) * scale).max(1) as u32;

        // Keep MonitorInfo synchronized with real surface buffer size
        if let Some(m) = self.monitors.get_mut(self.active_monitor_id) {
            m.width = buf_w as i32;
            m.height = buf_h as i32;
            m.dpi_scale = scale as f32;
        }
        let mon_updated = self.current_monitor();

        let input = CompositorSceneInput {
            out_width: buf_w,
            out_height: buf_h,
            source_rect_local: None,
            use_window_frame: false,
            opaque_composite: false,
            engine: &self.annotations,
            effects: &self.effects,
            monitor: &mon_updated,
        };
        let bgra = self.compositor.render_scene_bgra(&input);

        let slot_idx = if match &self.wl.shm_slots[0] {
            Some(s) => !s.busy,
            None => true,
        } {
            0
        } else if match &self.wl.shm_slots[1] {
            Some(s) => !s.busy,
            None => true,
        } {
            1
        } else {
            return;
        };

        let need_alloc = match &self.wl.shm_slots[slot_idx] {
            Some(s) => s.width != buf_w as i32 || s.height != buf_h as i32,
            None => true,
        };
        if need_alloc {
            self.wl.shm_slots[slot_idx] = None;
            let len = (buf_w as usize) * (buf_h as usize) * 4;
            let Ok(fd) = create_shm_fd(len) else {
                return;
            };
            let Ok(mmap) = ShmMmap::map(&fd, len) else {
                return;
            };
            let pool = shm.create_pool(fd.as_fd(), len as i32, &self.qh, ());
            let buffer = pool.create_buffer(
                0,
                buf_w as i32,
                buf_h as i32,
                (buf_w * 4) as i32,
                wl_shm::Format::Argb8888,
                &self.qh,
                slot_idx,
            );
            self.wl.shm_slots[slot_idx] = Some(ShmSlot {
                pool,
                buffer,
                mmap,
                width: buf_w as i32,
                height: buf_h as i32,
                busy: false,
            });
        }

        let Some(slot) = self.wl.shm_slots[slot_idx].as_mut() else {
            return;
        };
        let dst = slot.mmap.as_mut_slice();
        let copy_len = dst.len().min(bgra.len());
        dst[..copy_len].copy_from_slice(&bgra[..copy_len]);
        slot.busy = true;

        let Some(surf) = self.wl.wl_surface.as_ref() else {
            return;
        };
        surf.attach(Some(&slot.buffer), 0, 0);
        if self.wl.compositor_version >= 3 {
            surf.set_buffer_scale(scale);
        }
        if self.wl.compositor_version >= 4 {
            surf.damage_buffer(0, 0, buf_w as i32, buf_h as i32);
        } else {
            surf.damage(0, 0, self.wl.logical_w.max(1), self.wl.logical_h.max(1));
        }
        surf.commit();
        let _ = self.conn.flush();
    }

    fn set_drawing_mode(
        &mut self,
        enabled: bool,
        event_queue: &mut wayland_client::EventQueue<WaylandApp>,
    ) {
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
        self.sync_surface_presence_and_input(event_queue);
        self.render_pending = true;
        self.sync_ui();
    }

    fn set_zoom_mode(
        &mut self,
        next: ZoomMode,
        event_queue: &mut wayland_client::EventQueue<WaylandApp>,
    ) {
        match next {
            ZoomMode::LocalLens => {
                if self.effects.zoom_mode == ZoomMode::LocalLens && !self.effects.zoom_closing {
                    return;
                }
                let captured = self.capture_desktop_frame(event_queue, true);
                if let Some(frame) = captured.as_ref() {
                    if self.effects.zoom_capture_mode == ZoomCaptureMode::ObsSnapshot {
                        self.compositor.set_snapshot_frame(Some(frame));
                    } else {
                        self.compositor.upload_live_frame(frame);
                    }
                }
                self.effects.open_zoom(self.effects.cursor_norm);
                self.sync_surface_presence_and_input(event_queue);
                self.render_pending = true;
                self.sync_ui();
            }
            ZoomMode::Off => {
                if self.effects.zoom_mode == ZoomMode::Off || self.effects.zoom_closing {
                    return;
                }
                self.effects.request_close_zoom();
                self.sync_surface_presence_and_input(event_queue);
                self.render_pending = true;
                self.sync_ui();
            }
        }
    }

    fn set_freeze(
        &mut self,
        enabled: bool,
        event_queue: &mut wayland_client::EventQueue<WaylandApp>,
    ) {
        if self.effects.freeze_enabled == enabled {
            return;
        }
        if enabled {
            if let Some(frame) = self.capture_desktop_frame(event_queue, true) {
                self.compositor.set_frozen_frame(Some(&frame));
            }
        } else {
            self.compositor.set_frozen_frame(None);
        }
        self.effects.freeze_enabled = enabled;
        self.sync_surface_presence_and_input(event_queue);
        self.render_pending = true;
        self.sync_ui();
    }

    fn take_screenshot(&mut self, event_queue: &mut wayland_client::EventQueue<WaylandApp>) {
        let mon = self.current_monitor();
        if !self.effects.freeze_enabled {
            if let Some(frame) = self.capture_desktop_frame(event_queue, true) {
                self.compositor.upload_live_frame(&frame);
            }
        }
        let source_rect_local = if self.live_share_mode == LiveShareMode::Region {
            Some((
                (self.region_rect.x - mon.x) as f32,
                (self.region_rect.y - mon.y) as f32,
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
        let frame = self.compositor.render_screenshot_rgba(&input, None);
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

    fn desktop_point_from_visual(&self, vx: f32, vy: f32, mon: &MonitorInfo) -> (f32, f32) {
        match self.stroke_space {
            StrokeCoordSpace::Screen1x => (vx, vy),
            StrokeCoordSpace::LocalLensZoom => {
                let (_, _, t) = lens_transform(mon, &self.effects);
                t.visual_to_desktop(vx, vy)
            }
        }
    }

    fn handle_input_event(
        &mut self,
        ev: InputEvent,
        event_queue: &mut wayland_client::EventQueue<WaylandApp>,
    ) {
        let mon = self.current_monitor();
        let mon_w = mon.width.max(1) as f32;
        let mon_h = mon.height.max(1) as f32;
        let scale = self.current_scale().max(1) as f32;
        let shift_held = self.wl.modifiers.shift;

        match ev {
            InputEvent::PointerMotion { sx, sy } => {
                let vx = (sx as f32 * scale).clamp(0.0, mon_w);
                let vy = (sy as f32 * scale).clamp(0.0, mon_h);
                let nx = (vx / mon_w).clamp(0.0, 1.0);
                let ny = (vy / mon_h).clamp(0.0, 1.0);
                self.effects.cursor_norm = (nx, ny);
                if self.effects.needs_follow_loop() {
                    self.render_pending = true;
                }
                if !self.is_dragging {
                    return;
                }
                if self.effects.spotlight_selecting {
                    if let Some((bx, by)) = self.box_select_start {
                        let pt = NormPoint::from_px(vx, vy, mon_w, mon_h);
                        self.effects.draft_spotlight = Some(NormRect::new(bx, by, pt.x, pt.y));
                        self.render_pending = true;
                    }
                    return;
                }
                let (dx, dy) = self.desktop_point_from_visual(vx, vy, &mon);
                let pt = NormPoint::from_px(dx, dy, mon_w, mon_h);
                if self.active_tool == ToolKind::Eraser {
                    if self
                        .annotations
                        .erase_at(pt, 14.0 * mon.dpi_scale, mon_w, mon_h)
                    {
                        self.render_pending = true;
                        self.sync_ui();
                    }
                } else if self.active_tool == ToolKind::Laser {
                    if self.annotations.update_laser(pt, mon_w, mon_h) {
                        self.render_pending = true;
                    }
                } else if self.annotations.update_stroke(pt, shift_held, mon_w, mon_h) {
                    self.render_pending = true;
                }
            }
            InputEvent::PointerButton { button, pressed } => {
                // BTN_LEFT = 0x110 (272), BTN_RIGHT = 0x111 (273)
                if button == 0x110 && pressed {
                    let vx = self.effects.cursor_norm.0 * mon_w;
                    let vy = self.effects.cursor_norm.1 * mon_h;
                    if self.effects.spotlight_selecting {
                        self.is_dragging = true;
                        let pt = NormPoint::from_px(vx, vy, mon_w, mon_h);
                        self.box_select_start = Some((pt.x, pt.y));
                        self.effects.draft_spotlight =
                            Some(NormRect::new(pt.x, pt.y, pt.x, pt.y));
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
                        if self.annotations.erase_at(
                            pt,
                            (14.0 * mon.dpi_scale) / zoom_div,
                            mon_w,
                            mon_h,
                        ) {
                            self.render_pending = true;
                            self.sync_ui();
                        }
                    } else if self.active_tool == ToolKind::Laser {
                        let color = parse_hex_color(&self.color_hex);
                        let width = (self.stroke_width / zoom_div).max(2.0);
                        self.annotations.begin_laser(pt, color, width);
                        self.render_pending = true;
                    } else {
                        let color = parse_hex_color(&self.color_hex);
                        let base_width = if self.active_tool == ToolKind::Highlighter {
                            self.highlighter_width
                        } else {
                            self.stroke_width
                        };
                        let width = (base_width / zoom_div).max(0.8);
                        self.annotations
                            .begin_stroke(self.active_tool, pt, color, width);
                        self.render_pending = true;
                    }
                } else if button == 0x110 && !pressed {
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
                        self.sync_surface_presence_and_input(event_queue);
                        self.render_pending = true;
                        self.sync_ui();
                        return;
                    }
                    if self.active_tool == ToolKind::Laser {
                        self.annotations.end_laser();
                        self.render_pending = true;
                        return;
                    }
                    if self.annotations.end_stroke(mon_w, mon_h) {
                        self.render_pending = true;
                        self.sync_ui();
                    }
                } else if button == 0x111 && !pressed {
                    if self.effects.spotlight_selecting {
                        self.effects.spotlight_selecting = false;
                        self.effects.draft_spotlight = None;
                        self.is_dragging = false;
                        self.sync_surface_presence_and_input(event_queue);
                        self.render_pending = true;
                        self.sync_ui();
                    } else if self.is_dragging {
                        self.is_dragging = false;
                        self.annotations.cancel_draft();
                        self.annotations.end_laser();
                        self.render_pending = true;
                    } else if !self.drawing_mode {
                        let mut changed = false;
                        if self.effects.zoom_mode == ZoomMode::LocalLens
                            && !self.effects.zoom_locked
                        {
                            self.effects.zoom_locked = true;
                            changed = true;
                        }
                        if self.effects.spotlight_enabled && !self.effects.spotlight_locked {
                            self.effects.spotlight_locked = true;
                            changed = true;
                        }
                        if changed {
                            self.sync_surface_presence_and_input(event_queue);
                            self.render_pending = true;
                            self.sync_ui();
                        }
                    }
                }
            }
            InputEvent::PointerAxis { delta } => {
                let ctrl = self.wl.modifiers.ctrl;
                let alt = self.wl.modifiers.alt;
                if !ctrl && alt && self.effects.zoom_mode == ZoomMode::LocalLens {
                    if self.effects.step_lens_size(delta as f32 * 24.0) {
                        self.persist_config();
                        self.render_pending = true;
                        self.sync_ui();
                    }
                } else if (ctrl || self.effects.needs_wheel_hook())
                    && self.effects.adjust_by_wheel(delta)
                {
                    self.persist_config();
                    self.render_pending = true;
                    self.sync_ui();
                } else if self.drawing_mode {
                    if self.active_tool == ToolKind::Highlighter {
                        self.highlighter_width =
                            (self.highlighter_width + delta as f32 * 2.0).clamp(8.0, 48.0);
                    } else {
                        self.stroke_width = (self.stroke_width + delta as f32).clamp(1.0, 32.0);
                    }
                    self.persist_config();
                    self.sync_ui();
                }
            }
            InputEvent::KeyPress { key } => {
                let ctrl = self.wl.modifiers.ctrl;
                let shift = self.wl.modifiers.shift;
                let alt = self.wl.modifiers.alt;

                // KEY_ESC = 1
                if key == 1 {
                    if self.effects.spotlight_selecting {
                        self.effects.spotlight_selecting = false;
                        self.effects.draft_spotlight = None;
                        self.is_dragging = false;
                        self.sync_surface_presence_and_input(event_queue);
                        self.render_pending = true;
                        self.sync_ui();
                    } else if self.drawing_mode {
                        self.set_drawing_mode(false, event_queue);
                    } else {
                        let mut changed = false;
                        if self.effects.zoom_mode == ZoomMode::LocalLens
                            && !self.effects.zoom_locked
                        {
                            self.effects.zoom_locked = true;
                            changed = true;
                        }
                        if self.effects.spotlight_enabled && !self.effects.spotlight_locked {
                            self.effects.spotlight_locked = true;
                            changed = true;
                        }
                        if changed {
                            self.sync_surface_presence_and_input(event_queue);
                            self.render_pending = true;
                            self.sync_ui();
                        }
                    }
                    return;
                }

                // Focused shortcuts when overlay holds keyboard focus
                if ctrl && !shift && !alt {
                    // KEY_Z = 44, KEY_Y = 21
                    if key == 44 && self.annotations.undo() {
                        self.sync_surface_presence_and_input(event_queue);
                        self.render_pending = true;
                        self.sync_ui();
                        return;
                    }
                    if key == 21 && self.annotations.redo() {
                        self.sync_surface_presence_and_input(event_queue);
                        self.render_pending = true;
                        self.sync_ui();
                        return;
                    }
                }

                if ctrl && shift && !alt {
                    match key {
                        32 => self.set_drawing_mode(!self.drawing_mode, event_queue), // D
                        46 => {
                            // C
                            if self.annotations.clear() {
                                self.sync_surface_presence_and_input(event_queue);
                                self.render_pending = true;
                                self.sync_ui();
                            }
                        }
                        44 => {
                            // Z
                            let next = if self.effects.zoom_mode == ZoomMode::LocalLens
                                && !self.effects.zoom_closing
                            {
                                ZoomMode::Off
                            } else {
                                ZoomMode::LocalLens
                            };
                            self.set_zoom_mode(next, event_queue);
                        }
                        38 => {
                            // L
                            self.effects.spotlight_enabled = !self.effects.spotlight_enabled;
                            if !self.effects.spotlight_enabled {
                                self.effects.spotlight_selecting = false;
                            }
                            self.sync_surface_presence_and_input(event_queue);
                            self.render_pending = true;
                            self.sync_ui();
                        }
                        33 => self.set_freeze(!self.effects.freeze_enabled, event_queue), // F
                        31 => self.take_screenshot(event_queue),                          // S
                        19 => {
                            // R
                            if self.effects.zoom_mode != ZoomMode::Off {
                                if let Some(frame) = self.capture_desktop_frame(event_queue, true) {
                                    self.compositor.set_snapshot_frame(Some(&frame));
                                    self.render_pending = true;
                                }
                            }
                        }
                        13 => {
                            // =
                            if self.effects.step_zoom(0.5) {
                                self.persist_config();
                                self.render_pending = true;
                                self.sync_ui();
                            }
                        }
                        12 => {
                            // -
                            if self.effects.step_zoom(-0.5) {
                                self.persist_config();
                                self.render_pending = true;
                                self.sync_ui();
                            }
                        }
                        _ => {}
                    }
                    return;
                }

                if ctrl && alt && !shift && key == 25 && self.effects.zoom_mode != ZoomMode::Off {
                    // P
                    self.effects.zoom_locked = !self.effects.zoom_locked;
                    self.sync_surface_presence_and_input(event_queue);
                    self.render_pending = true;
                    self.sync_ui();
                    return;
                }

                // KEY_1..=KEY_9 = 2..=10
                if self.drawing_mode && !ctrl && !alt && (2..=10).contains(&key) {
                    let tool = match key - 2 {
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
                    self.set_drawing_mode(true, event_queue);
                    self.sync_ui();
                }
            }
        }
    }

    fn handle_command(
        &mut self,
        cmd: EngineCommand,
        event_queue: &mut wayland_client::EventQueue<WaylandApp>,
    ) {
        match cmd {
            EngineCommand::SetDrawingMode(enabled) => self.set_drawing_mode(enabled, event_queue),
            EngineCommand::SetTool(tool) => {
                self.active_tool = tool;
                self.set_drawing_mode(tool.is_drawing_tool(), event_queue);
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
                    self.sync_surface_presence_and_input(event_queue);
                    self.render_pending = true;
                    self.sync_ui();
                }
            }
            EngineCommand::Redo => {
                if self.annotations.redo() {
                    self.sync_surface_presence_and_input(event_queue);
                    self.render_pending = true;
                    self.sync_ui();
                }
            }
            EngineCommand::Clear => {
                if self.annotations.clear() {
                    self.sync_surface_presence_and_input(event_queue);
                    self.render_pending = true;
                    self.sync_ui();
                }
            }
            EngineCommand::SelectMonitor(id) => {
                if id < self.monitors.len() && id != self.active_monitor_id {
                    self.active_monitor_id = id;
                    let mon = self.current_monitor();
                    self.region_rect = clamp_region_to_monitor(self.region_rect, &mon);
                    if self.backend_kind == OverlayBackendKind::LayerShell {
                        self.create_layer_shell_surface(event_queue);
                    } else if self.wl.wl_surface.is_some() {
                        self.destroy_overlay_surface();
                        if self.has_visible_overlay_content() {
                            self.ensure_xdg_surface(event_queue);
                        }
                    }
                    self.persist_config();
                    self.render_pending = true;
                    self.sync_ui();
                }
            }
            EngineCommand::RefreshMonitors => {
                let _ = event_queue.roundtrip(&mut self.wl);
                self.monitors = discover_monitors_from_state(&self.app, &self.wl);
                if self.active_monitor_id >= self.monitors.len() {
                    self.active_monitor_id = 0;
                }
                self.sync_ui();
            }
            EngineCommand::SetZoomMode(mode) => self.set_zoom_mode(mode, event_queue),
            EngineCommand::SetZoomCaptureMode(mode) => {
                self.effects.zoom_capture_mode = mode;
                self.persist_config();
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::RefreshZoomSnapshot => {
                if self.effects.zoom_mode != ZoomMode::Off {
                    if let Some(frame) = self.capture_desktop_frame(event_queue, true) {
                        self.compositor.set_snapshot_frame(Some(&frame));
                        self.render_pending = true;
                    }
                }
            }
            EngineCommand::SetZoomFactor(factor) => {
                self.effects.target_zoom_factor = factor.clamp(1.25, 6.0);
                self.effects.current_zoom_factor = self.effects.target_zoom_factor;
                self.persist_config();
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::StepZoomFactor(delta) => {
                if self.effects.step_zoom(delta) {
                    self.persist_config();
                    self.render_pending = true;
                    self.sync_ui();
                }
            }
            EngineCommand::SetZoomLocked(locked) => {
                self.effects.zoom_locked = locked;
                self.sync_surface_presence_and_input(event_queue);
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::SetLensSize(size) => {
                self.effects.lens_size = size.clamp(160.0, 900.0);
                self.persist_config();
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::StepLensSize(delta) => {
                if self.effects.step_lens_size(delta) {
                    self.persist_config();
                    self.render_pending = true;
                    self.sync_ui();
                }
            }
            EngineCommand::SetLensDimensions(w, h) => {
                self.effects.lens_width = w.clamp(160.0, 1200.0);
                self.effects.lens_height = h.clamp(140.0, 900.0);
                self.persist_config();
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::SetLensShape(shape) => {
                self.effects.lens_shape = shape;
                self.persist_config();
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::SetFreeze(enabled) => self.set_freeze(enabled, event_queue),
            EngineCommand::SetSpotlightEnabled(enabled) => {
                self.effects.spotlight_enabled = enabled;
                if !enabled {
                    self.effects.spotlight_selecting = false;
                }
                self.sync_surface_presence_and_input(event_queue);
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::SetSpotlightShape(shape) => {
                self.effects.spotlight_shape = shape;
                self.persist_config();
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::StartSpotlightBoxSelect => {
                self.effects.spotlight_enabled = true;
                self.effects.spotlight_selecting = true;
                self.set_drawing_mode(false, event_queue);
                self.sync_surface_presence_and_input(event_queue);
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::UnlockSpotlight => {
                self.effects.spotlight_locked = false;
                self.effects.fixed_spotlight = None;
                self.effects.spotlight_selecting = false;
                self.sync_surface_presence_and_input(event_queue);
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::SetSpotlightRadius(r) => {
                self.effects.spotlight_radius = r.clamp(50.0, 520.0);
                self.persist_config();
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::SetSpotlightOpacity(o) => {
                self.effects.spotlight_opacity = o.clamp(0.15, 0.95);
                self.persist_config();
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::SetSpotlightFeather(f) => {
                self.effects.spotlight_feather = f.clamp(0.0, 120.0);
                self.persist_config();
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::SetLiveShareMode(mode) => {
                self.live_share_mode = mode;
                self.sync_ui();
            }
            EngineCommand::SetRegionAspect(aspect) => {
                self.region_aspect = aspect;
                self.persist_config();
                self.sync_ui();
            }
            EngineCommand::SetRegionPresetSize(width, height) => {
                let mon = self.current_monitor();
                let w = width.clamp(240, mon.width.max(240));
                let h = height.clamp(180, mon.height.max(180));
                self.region_rect = RegionRect {
                    x: mon.x + ((mon.width - w) / 2).max(0),
                    y: mon.y + ((mon.height - h) / 2).max(0),
                    width: w,
                    height: h,
                };
                self.persist_config();
                self.sync_ui();
            }
            EngineCommand::RefreshWindowList
            | EngineCommand::BindWindow(_)
            | EngineCommand::SendLiveOutputToBottom
            | EngineCommand::ResetLiveOutputPosition => {}
            EngineCommand::TakeScreenshot => self.take_screenshot(event_queue),
            EngineCommand::SetHotkey(action, combo) => {
                match validate_hotkey_change(&self.hotkeys, &action, &combo) {
                    Ok(norm) => {
                        self.hotkeys.insert(action, norm);
                        self.hotkey_error = None;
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
                self.region_rect =
                    default_region_for_monitor(&self.current_monitor(), self.region_aspect);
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
                self.render_pending = true;
                self.sync_ui();
            }
            EngineCommand::PrepareForSettings => {
                self.set_drawing_mode(false, event_queue);
                self.effects.spotlight_selecting = false;
                self.sync_surface_presence_and_input(event_queue);
            }
            EngineCommand::Shutdown => {
                self.persist_config();
                self.shared.flush_config_sync();
                self.quit_requested = true;
            }
        }
    }

    fn tick_frame(&mut self, event_queue: &mut wayland_client::EventQueue<WaylandApp>) {
        let dt = self.last_tick_at.elapsed().as_secs_f32();
        self.last_tick_at = Instant::now();

        if self.wl.outputs_dirty {
            self.wl.outputs_dirty = false;
            self.monitors = discover_monitors_from_state(&self.app, &self.wl);
            if self.active_monitor_id >= self.monitors.len() {
                self.active_monitor_id = 0;
            }
            self.render_pending = true;
            self.sync_ui();
        }

        if self.wl.surface_closed {
            self.wl.surface_closed = false;
            self.destroy_overlay_surface();
            if self.backend_kind == OverlayBackendKind::LayerShell {
                self.create_layer_shell_surface(event_queue);
            } else {
                self.drawing_mode = false;
                self.effects.spotlight_selecting = false;
                if self.effects.zoom_mode == ZoomMode::LocalLens && !self.effects.zoom_locked {
                    self.effects.zoom_locked = true;
                }
                self.sync_ui();
            }
        }

        if self.effects.needs_follow_loop() {
            let (nx, ny) = self.effects.cursor_norm;
            let step = self.effects.step_animation(nx, ny, dt, self.is_dragging);
            if step.dirty {
                self.render_pending = true;
            }
            if step.zoom_closed {
                self.sync_surface_presence_and_input(event_queue);
                self.render_pending = true;
                self.sync_ui();
            }
        }

        if self.annotations.tick_laser(dt) {
            self.render_pending = true;
            if self.backend_kind == OverlayBackendKind::XdgToplevel
                && !self.has_visible_overlay_content()
                && self.wl.wl_surface.is_some()
            {
                self.destroy_overlay_surface();
            }
        }

        if self.wl.needs_render {
            self.wl.needs_render = false;
            self.render_pending = true;
        }

        if self.render_pending {
            self.present_overlay_frame();
            self.render_pending = false;
        }
    }
}

pub fn start_wayland_engine(
    app: AppHandle,
    shared: Arc<SharedAppState>,
    info: WaylandCompositorInfo,
) -> bool {
    let Ok(conn) = Connection::connect_to_env() else {
        return false;
    };

    let mut event_queue = conn.new_event_queue();
    let qh = event_queue.handle();
    let mut wl = WaylandApp::new();
    let _registry = conn.display().get_registry(&qh, ());
    if event_queue.roundtrip(&mut wl).is_err() {
        return false;
    }
    // Second roundtrip so wl_output Mode/Scale/Done and wl_seat Capabilities arrive
    let _ = event_queue.roundtrip(&mut wl);

    if wl.compositor.is_none() || wl.shm.is_none() {
        return false;
    }

    let backend_kind = if wl.layer_shell.is_some() {
        OverlayBackendKind::LayerShell
    } else if wl.xdg_wm_base.is_some() {
        OverlayBackendKind::XdgToplevel
    } else {
        return false;
    };

    let mut pipe_fds = [0i32; 2];
    if unsafe { libc::pipe(pipe_fds.as_mut_ptr()) } != 0 {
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
    let monitors = discover_monitors_from_state(&app, &wl);
    let initial_monitor_id = cfg
        .preferred_monitor_name
        .as_ref()
        .and_then(|name| monitors.iter().position(|m| &m.name == name))
        .unwrap_or(0);

    let notice = if backend_kind == OverlayBackendKind::LayerShell && !info.is_layer_shell_capable {
        "当前运行在 Wayland 原生叠加层模式（Layer-Shell）：已启用屏幕标注、放大镜、聚光灯、定格与截图；绘制/跟随态按 Esc 可随时切回穿透。".to_string()
    } else {
        info.notice.clone()
    };

    {
        let mut ui = shared.ui.write();
        ui.monitors = monitors.clone();
        ui.active_monitor_id = initial_monitor_id;
        ui.platform_notice = Some(notice.clone());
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

    let spawn_res = std::thread::Builder::new()
        .name("spotink-overlay-engine".to_string())
        .spawn(move || {
            let mut runtime = WaylandRuntime {
                app,
                shared,
                cmd_rx,
                conn,
                qh,
                wl,
                backend_kind,
                compositor: SoftwareCompositor::new(),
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
                last_tick_at: Instant::now(),
                render_pending: true,
                live_share_mode: LiveShareMode::Off,
                region_aspect: cfg.region_aspect,
                region_rect: initial_region,
                last_screenshot_path: None,
                last_screenshot_at: 0,
                palette: cfg.palette,
                launch_at_startup: cfg.launch_at_startup,
                hotkeys: cfg.hotkeys,
                hotkey_conflicts: BTreeMap::new(),
                hotkey_error: None,
                platform_notice: notice,
                quit_requested: false,
            };

            if runtime.backend_kind == OverlayBackendKind::LayerShell {
                runtime.create_layer_shell_surface(&mut event_queue);
            }
            runtime.tick_frame(&mut event_queue);
            runtime.sync_ui();

            let mut drain_buf = [0u8; 64];
            while !runtime.quit_requested {
                let _ = event_queue.flush();
                let _ = event_queue.dispatch_pending(&mut runtime.wl);

                let events: Vec<InputEvent> = runtime.wl.pending_events.drain(..).collect();
                for ev in events {
                    runtime.handle_input_event(ev, &mut event_queue);
                }

                while let Ok(cmd) = runtime.cmd_rx.try_recv() {
                    runtime.handle_command(cmd, &mut event_queue);
                    if runtime.quit_requested {
                        break;
                    }
                }
                if runtime.quit_requested {
                    break;
                }

                runtime.tick_frame(&mut event_queue);
                let _ = event_queue.flush();

                if let Some(guard) = runtime.conn.prepare_read() {
                    let wl_backend = runtime.conn.backend();
                    let wl_fd = wl_backend.poll_fd();
                    let mut fds = [
                        libc::pollfd {
                            fd: wl_fd.as_raw_fd(),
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
                    let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout_ms) };
                    if rc > 0 && (fds[0].revents & libc::POLLIN) != 0 {
                        let _ = guard.read();
                        let _ = event_queue.dispatch_pending(&mut runtime.wl);
                    } else {
                        drop(guard);
                    }
                    if rc > 0 && (fds[1].revents & libc::POLLIN) != 0 {
                        unsafe {
                            while libc::read(
                                wake_read_fd,
                                drain_buf.as_mut_ptr() as *mut c_void,
                                drain_buf.len(),
                            ) > 0
                            {}
                        }
                    }
                }
            }

            runtime.destroy_overlay_surface();
            unsafe {
                libc::close(wake_read_fd);
                libc::close(wake_write_fd);
            }
        });

    spawn_res.is_ok()
}
