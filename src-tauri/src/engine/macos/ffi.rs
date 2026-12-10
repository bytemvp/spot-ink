use std::ffi::CStr;
use std::os::raw::{c_char, c_void};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpotInkMacMonitor {
    pub display_id: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub dpi_scale: f32,
    pub is_primary: u8,
    pub name: [c_char; 128],
}

impl Default for SpotInkMacMonitor {
    fn default() -> Self {
        Self {
            display_id: 0,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            dpi_scale: 1.0,
            is_primary: 0,
            name: [0; 128],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpotInkMacWindowInfo {
    pub window_id: u32,
    pub width: i32,
    pub height: i32,
    pub title: [c_char; 256],
    pub process_name: [c_char; 128],
}

impl Default for SpotInkMacWindowInfo {
    fn default() -> Self {
        Self {
            window_id: 0,
            width: 0,
            height: 0,
            title: [0; 256],
            process_name: [0; 128],
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SpotInkMacMouseEvent {
    pub kind: i32,
    pub x_px: f32,
    pub y_px: f32,
    pub wheel_delta: f32,
    pub modifiers: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SpotInkMacHotkeySpec {
    pub keycode: u16,
    pub modifiers: u32,
}

pub type SpotInkMouseCb = extern "C" fn(ctx: *mut c_void, ev: SpotInkMacMouseEvent);
pub type SpotInkRegionCb = extern "C" fn(ctx: *mut c_void, x: i32, y: i32, w: i32, h: i32);
pub type SpotInkLiveOutputClosedCb = extern "C" fn(ctx: *mut c_void);
pub type SpotInkFrameCb = extern "C" fn(
    ctx: *mut c_void,
    width: u32,
    height: u32,
    bgra: *const u8,
    stride: u32,
    is_window: u8,
);
pub type SpotInkHotkeyCb = extern "C" fn(ctx: *mut c_void, keycode: u16, modifiers: u32) -> u8;
pub type SpotInkWheelHookCb = extern "C" fn(ctx: *mut c_void, delta_steps: i32, modifiers: u32) -> u8;
pub type SpotInkCarbonHotkeyCb = extern "C" fn(ctx: *mut c_void, index: u32);
pub type SpotInkPermCb = extern "C" fn(ctx: *mut c_void);

extern "C" {
    pub fn spotink_mac_check_screen_recording() -> u8;
    pub fn spotink_mac_request_screen_recording() -> u8;
    pub fn spotink_mac_check_accessibility() -> u8;

    pub fn spotink_mac_enumerate_monitors(out_list: *mut SpotInkMacMonitor, cap: u32) -> u32;
    pub fn spotink_mac_cursor_norm(
        display_id: u32,
        out_nx: *mut f32,
        out_ny: *mut f32,
    );

    pub fn spotink_mac_configure_toolbar_window(ns_window_ptr: *mut c_void);
    pub fn spotink_mac_set_toolbar_cursor(ns_window_ptr: *mut c_void, kind: i32);
    pub fn spotink_mac_show_toolbar_tooltip(
        ns_window_ptr: *mut c_void,
        utf8_text: *const c_char,
        x_pt: f64,
        y_pt: f64,
        w_pt: f64,
        h_pt: f64,
        is_dark: u8,
    );
    pub fn spotink_mac_hide_toolbar_tooltip();

    pub fn spotink_mac_overlay_create(
        x_px: i32,
        y_px: i32,
        w_px: i32,
        h_px: i32,
        dpi_scale: f32,
        cb: SpotInkMouseCb,
        ctx: *mut c_void,
    ) -> *mut c_void;
    pub fn spotink_mac_overlay_metal_layer(handle: *mut c_void) -> *mut c_void;
    pub fn spotink_mac_overlay_set_frame(
        handle: *mut c_void,
        x_px: i32,
        y_px: i32,
        w_px: i32,
        h_px: i32,
        dpi_scale: f32,
    );
    pub fn spotink_mac_overlay_set_click_through(handle: *mut c_void, click_through: u8);
    pub fn spotink_mac_overlay_set_exclude_from_capture(handle: *mut c_void, exclude: u8);
    pub fn spotink_mac_overlay_destroy(handle: *mut c_void);

    pub fn spotink_mac_region_create(
        x_px: i32,
        y_px: i32,
        w_px: i32,
        h_px: i32,
        dpi_scale: f32,
        aspect_mode: i32,
        mon_x: i32,
        mon_y: i32,
        mon_w: i32,
        mon_h: i32,
        cb: SpotInkRegionCb,
        ctx: *mut c_void,
    ) -> *mut c_void;
    pub fn spotink_mac_region_update(
        handle: *mut c_void,
        x_px: i32,
        y_px: i32,
        w_px: i32,
        h_px: i32,
        dpi_scale: f32,
        aspect_mode: i32,
        mon_x: i32,
        mon_y: i32,
        mon_w: i32,
        mon_h: i32,
    );
    pub fn spotink_mac_region_destroy(handle: *mut c_void);

    pub fn spotink_mac_live_output_create(
        x_px: i32,
        y_px: i32,
        w_px: i32,
        h_px: i32,
        dpi_scale: f32,
        cb: SpotInkLiveOutputClosedCb,
        ctx: *mut c_void,
    ) -> *mut c_void;
    pub fn spotink_mac_live_output_metal_layer(handle: *mut c_void) -> *mut c_void;
    pub fn spotink_mac_live_output_get_size_px(
        handle: *mut c_void,
        out_w: *mut u32,
        out_h: *mut u32,
        out_minimized: *mut u8,
    );
    pub fn spotink_mac_live_output_send_to_bottom(handle: *mut c_void);
    pub fn spotink_mac_live_output_reset_position(
        handle: *mut c_void,
        x_px: i32,
        y_px: i32,
        w_px: i32,
        h_px: i32,
        dpi_scale: f32,
    );
    pub fn spotink_mac_live_output_adapt_size(
        handle: *mut c_void,
        content_w_px: i32,
        content_h_px: i32,
        dpi_scale: f32,
    );
    pub fn spotink_mac_live_output_destroy(handle: *mut c_void);

    pub fn spotink_mac_enumerate_windows(out_list: *mut SpotInkMacWindowInfo, cap: u32) -> u32;
    pub fn spotink_mac_get_window_bounds_px(
        window_id: u32,
        dpi_scale: f32,
        out_x: *mut i32,
        out_y: *mut i32,
        out_w: *mut i32,
        out_h: *mut i32,
    ) -> u8;
    pub fn spotink_mac_capture_start_display(
        display_id: u32,
        width_px: u32,
        height_px: u32,
        cb: SpotInkFrameCb,
        ctx: *mut c_void,
    ) -> *mut c_void;
    pub fn spotink_mac_capture_start_window(
        window_id: u32,
        cb: SpotInkFrameCb,
        ctx: *mut c_void,
    ) -> *mut c_void;
    pub fn spotink_mac_capture_stop(handle: *mut c_void);

    pub fn spotink_mac_register_carbon_hotkeys(
        specs: *const SpotInkMacHotkeySpec,
        count: u32,
        out_registered: *mut u8,
        cb: SpotInkCarbonHotkeyCb,
        ctx: *mut c_void,
    );
    pub fn spotink_mac_unregister_carbon_hotkeys();
    pub fn spotink_mac_event_tap_start(
        hk_cb: SpotInkHotkeyCb,
        wheel_cb: SpotInkWheelHookCb,
        perm_cb: SpotInkPermCb,
        ctx: *mut c_void,
    ) -> *mut c_void;
    pub fn spotink_mac_event_tap_stop(handle: *mut c_void);
}

pub fn cstr_to_string(buf: &[c_char]) -> String {
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .trim()
        .to_string()
}
