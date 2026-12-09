use std::ffi::CStr;
use std::os::raw::{c_char, c_void};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpotInkX11Monitor {
    pub output_id: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub dpi_scale: f32,
    pub is_primary: u8,
    pub name: [c_char; 128],
}

impl Default for SpotInkX11Monitor {
    fn default() -> Self {
        Self {
            output_id: 0,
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
pub struct SpotInkX11WindowInfo {
    pub window_id: u64,
    pub width: i32,
    pub height: i32,
    pub title: [c_char; 256],
    pub process_name: [c_char; 128],
}

impl Default for SpotInkX11WindowInfo {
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
#[derive(Debug, Clone, Copy, Default)]
pub struct SpotInkX11Event {
    pub kind: i32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub delta: i32,
    pub keysym: u32,
    pub modifiers: u32,
}

extern "C" {
    pub fn spotink_x11_init() -> *mut c_void;
    pub fn spotink_x11_shutdown(ctx: *mut c_void);
    pub fn spotink_x11_display_ptr(ctx: *mut c_void) -> *mut c_void;
    pub fn spotink_x11_screen(ctx: *mut c_void) -> i32;
    pub fn spotink_x11_connection_fd(ctx: *mut c_void) -> i32;

    pub fn spotink_x11_enumerate_monitors(
        ctx: *mut c_void,
        out_list: *mut SpotInkX11Monitor,
        cap: u32,
    ) -> u32;
    pub fn spotink_x11_cursor_pos(
        ctx: *mut c_void,
        mon_x: i32,
        mon_y: i32,
        mon_w: i32,
        mon_h: i32,
        out_nx: *mut f32,
        out_ny: *mut f32,
    );

    pub fn spotink_x11_overlay_create(
        ctx: *mut c_void,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        out_visual_id: *mut u64,
    ) -> u64;
    pub fn spotink_x11_overlay_set_geometry(ctx: *mut c_void, x: i32, y: i32, w: i32, h: i32);
    pub fn spotink_x11_overlay_set_click_through(ctx: *mut c_void, click_through: u8);
    pub fn spotink_x11_overlay_set_click_through_with_hole(
        ctx: *mut c_void,
        click_through: u8,
        hole_x: i32,
        hole_y: i32,
        hole_w: i32,
        hole_h: i32,
    );
    pub fn spotink_x11_overlay_set_visible(ctx: *mut c_void, visible: u8);
    pub fn spotink_x11_has_compositor(ctx: *mut c_void) -> u8;
    pub fn spotink_x11_overlay_present_bgra(
        ctx: *mut c_void,
        bgra: *const u8,
        w: u32,
        h: u32,
    ) -> u8;
    pub fn spotink_x11_live_output_present_bgra(
        ctx: *mut c_void,
        bgra: *const u8,
        w: u32,
        h: u32,
    ) -> u8;
    pub fn spotink_x11_raise_self_ui_windows(ctx: *mut c_void);

    pub fn spotink_x11_region_create(
        ctx: *mut c_void,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        aspect_mode: i32,
        mon_x: i32,
        mon_y: i32,
        mon_w: i32,
        mon_h: i32,
    ) -> u64;
    pub fn spotink_x11_region_update(
        ctx: *mut c_void,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        aspect_mode: i32,
        mon_x: i32,
        mon_y: i32,
        mon_w: i32,
        mon_h: i32,
    );
    pub fn spotink_x11_region_destroy(ctx: *mut c_void);

    pub fn spotink_x11_live_output_create(
        ctx: *mut c_void,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        out_visual_id: *mut u64,
    ) -> u64;
    pub fn spotink_x11_live_output_get_state(
        ctx: *mut c_void,
        out_w: *mut u32,
        out_h: *mut u32,
        out_minimized: *mut u8,
    );
    pub fn spotink_x11_live_output_send_to_bottom(ctx: *mut c_void);
    pub fn spotink_x11_live_output_reset_position(
        ctx: *mut c_void,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    );
    pub fn spotink_x11_live_output_adapt_size(
        ctx: *mut c_void,
        w: u32,
        h: u32,
        work_x: i32,
        work_y: i32,
        work_w: i32,
        work_h: i32,
    );
    pub fn spotink_x11_live_output_ensure_unminimized_at_bottom(ctx: *mut c_void);
    pub fn spotink_x11_live_output_destroy(ctx: *mut c_void);

    pub fn spotink_x11_ungrab_all_hotkeys(ctx: *mut c_void);
    pub fn spotink_x11_grab_hotkey(ctx: *mut c_void, keysym: u32, modifiers: u32) -> u8;

    pub fn spotink_x11_enumerate_windows(
        ctx: *mut c_void,
        out_list: *mut SpotInkX11WindowInfo,
        cap: u32,
    ) -> u32;
    pub fn spotink_x11_get_window_bounds(
        ctx: *mut c_void,
        win_id: u64,
        out_x: *mut i32,
        out_y: *mut i32,
        out_w: *mut i32,
        out_h: *mut i32,
    ) -> u8;
    pub fn spotink_x11_capture_region(
        ctx: *mut c_void,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        out_bgra: *mut u8,
        cap_bytes: u32,
    ) -> u8;
    pub fn spotink_x11_capture_window(
        ctx: *mut c_void,
        win_id: u64,
        out_bgra: *mut u8,
        cap_bytes: u32,
        out_w: *mut u32,
        out_h: *mut u32,
    ) -> u8;

    pub fn spotink_x11_poll_event(ctx: *mut c_void, out_ev: *mut SpotInkX11Event) -> u8;
}

pub fn cstr_to_string(buf: &[c_char]) -> String {
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .trim()
        .to_string()
}
