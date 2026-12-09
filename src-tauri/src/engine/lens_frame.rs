use super::effects::{apply_lens_drag, hit_test_lens, FloatRect, LensHitZone};
use super::windows::set_window_exclude_from_capture;
use crate::state::{LensShape, MonitorInfo, WM_APP_LENS_INTERACT};
use parking_lot::Mutex;
use std::ptr::null_mut;
use std::sync::Arc;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HMODULE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowLongPtrW, LoadCursorW,
    PostMessageW, RegisterClassExW, SetCursor, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, CREATESTRUCTW, GWLP_USERDATA, IDC_ARROW, IDC_SIZEALL, IDC_SIZENESW,
    IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_CREATE, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const HIT_PAD: i32 = 10;
const WM_MOUSELEAVE: u32 = 0x02A3;

#[derive(Debug, Clone)]
pub struct LensProxySnapshot {
    pub lens_norm: (f32, f32),
    pub lens_width: f32,
    pub lens_height: f32,
    pub lens_size: f32,
    pub hovered: bool,
    pub geom_dirty: bool,
    pub commit_persist: bool,
}

impl Default for LensProxySnapshot {
    fn default() -> Self {
        Self {
            lens_norm: (0.5, 0.5),
            lens_width: 480.0,
            lens_height: 320.0,
            lens_size: 380.0,
            hovered: false,
            geom_dirty: false,
            commit_persist: false,
        }
    }
}

struct LensFrameState {
    hwnd: HWND,
    notify_hwnd: HWND,
    monitor: MonitorInfo,
    dest_local: FloatRect,
    shape: LensShape,
    lens_norm: (f32, f32),
    lens_width: f32,
    lens_height: f32,
    lens_size: f32,
    drag_zone: LensHitZone,
    drag_start_px: (f32, f32),
    drag_start_norm: (f32, f32),
    drag_start_w: f32,
    drag_start_h: f32,
    drag_start_size: f32,
    tracking_leave: bool,
    shared_proxy: Arc<Mutex<LensProxySnapshot>>,
    hdc_mem: HDC,
    hbmp: HBITMAP,
    old_obj: HGDIOBJ,
    bits_ptr: *mut u8,
    buf_w: i32,
    buf_h: i32,
    mask_shape: LensShape,
    mask_dest_w: i32,
    mask_dest_h: i32,
}

impl LensFrameState {
    fn win_rect(&self) -> (i32, i32, i32, i32) {
        let left = self.monitor.x + self.dest_local.left.floor() as i32 - HIT_PAD;
        let top = self.monitor.y + self.dest_local.top.floor() as i32 - HIT_PAD;
        let right = self.monitor.x + self.dest_local.right.ceil() as i32 + HIT_PAD;
        let bottom = self.monitor.y + self.dest_local.bottom.ceil() as i32 + HIT_PAD;
        (left, top, (right - left).max(16), (bottom - top).max(16))
    }

    fn ensure_dib(&mut self, w: i32, h: i32) -> bool {
        if self.buf_w == w && self.buf_h == h && !self.hbmp.is_invalid() && !self.bits_ptr.is_null()
        {
            return true;
        }
        self.release_dib();
        unsafe {
            let hdc_scr = GetDC(None);
            if hdc_scr.is_invalid() {
                return false;
            }
            let hdc_mem = CreateCompatibleDC(hdc_scr);
            let _ = ReleaseDC(None, hdc_scr);
            if hdc_mem.is_invalid() {
                return false;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = null_mut();
            let Ok(hbmp) = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(hdc_mem);
                return false;
            };
            let old_obj = SelectObject(hdc_mem, hbmp);
            self.hdc_mem = hdc_mem;
            self.hbmp = hbmp;
            self.old_obj = old_obj;
            self.bits_ptr = bits.cast::<u8>();
            self.buf_w = w;
            self.buf_h = h;
            true
        }
    }

    fn release_dib(&mut self) {
        unsafe {
            if !self.hdc_mem.is_invalid() {
                if !self.old_obj.is_invalid() {
                    let _ = SelectObject(self.hdc_mem, self.old_obj);
                }
                if !self.hbmp.is_invalid() {
                    let _ = DeleteObject(self.hbmp);
                }
                let _ = DeleteDC(self.hdc_mem);
            }
        }
        self.hdc_mem = HDC::default();
        self.hbmp = HBITMAP::default();
        self.old_obj = HGDIOBJ::default();
        self.bits_ptr = null_mut();
        self.buf_w = 0;
        self.buf_h = 0;
    }

    /// Updates the invisible alpha=1 hit-test mask (`UpdateLayeredWindow`) when size or shape changed,
    /// or repositions with `SetWindowPos` when only position moved.
    fn sync_window(&mut self, force_repaint: bool) {
        let (wx, wy, ww, wh) = self.win_rect();
        let needs_mask = force_repaint
            || self.buf_w != ww
            || self.buf_h != wh
            || self.mask_shape != self.shape
            || self.mask_dest_w != self.dest_local.width().round() as i32
            || self.mask_dest_h != self.dest_local.height().round() as i32;

        if !needs_mask {
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND::default(),
                    wx,
                    wy,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            return;
        }

        if !self.ensure_dib(ww, wh) {
            return;
        }

        unsafe {
            let buf = std::slice::from_raw_parts_mut(self.bits_ptr, (ww * wh * 4) as usize);
            buf.fill(0);

            let pad = HIT_PAD as f32;
            let iw = (ww - HIT_PAD * 2).max(1) as f32;
            let ih = (wh - HIT_PAD * 2).max(1) as f32;
            let cx = ww as f32 * 0.5;
            let cy = wh as f32 * 0.5;

            match self.shape {
                LensShape::Circle => {
                    let r_hit = (iw.min(ih) * 0.5) + pad;
                    let r2 = r_hit * r_hit;
                    for py in 0..wh {
                        let dy = py as f32 + 0.5 - cy;
                        for px in 0..ww {
                            let dx = px as f32 + 0.5 - cx;
                            if dx * dx + dy * dy <= r2 {
                                let idx = ((py * ww + px) * 4) as usize;
                                // alpha=1 is invisible while making Win32 hit-test solid inside the lens
                                buf[idx + 3] = 1;
                            }
                        }
                    }
                }
                LensShape::RoundedRect => {
                    // Include full padded rectangle so 8 resize handles outside the border are clickable
                    for py in 0..wh {
                        for px in 0..ww {
                            let idx = ((py * ww + px) * 4) as usize;
                            buf[idx + 3] = 1;
                        }
                    }
                }
            }

            self.mask_shape = self.shape;
            self.mask_dest_w = self.dest_local.width().round() as i32;
            self.mask_dest_h = self.dest_local.height().round() as i32;

            let dst_pt = POINT { x: wx, y: wy };
            let size = SIZE { cx: ww, cy: wh };
            let src_pt = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&dst_pt),
                Some(&size),
                self.hdc_mem,
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }
}

pub struct LensInteractionWindow {
    state: Box<LensFrameState>,
    shared_proxy: Arc<Mutex<LensProxySnapshot>>,
    visible: bool,
}

impl LensInteractionWindow {
    pub fn new(hinstance: HMODULE, notify_hwnd: HWND, monitor: &MonitorInfo) -> Option<Self> {
        unsafe {
            let class_name = w!("SpotInkLensProxyClass");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(lens_frame_wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let shared_proxy = Arc::new(Mutex::new(LensProxySnapshot::default()));
            let initial_dest = FloatRect {
                left: 100.0,
                top: 100.0,
                right: 580.0,
                bottom: 420.0,
            };
            let mut state = Box::new(LensFrameState {
                hwnd: HWND::default(),
                notify_hwnd,
                monitor: monitor.clone(),
                dest_local: initial_dest,
                shape: LensShape::RoundedRect,
                lens_norm: (0.5, 0.5),
                lens_width: 480.0,
                lens_height: 320.0,
                lens_size: 380.0,
                drag_zone: LensHitZone::None,
                drag_start_px: (0.0, 0.0),
                drag_start_norm: (0.5, 0.5),
                drag_start_w: 480.0,
                drag_start_h: 320.0,
                drag_start_size: 380.0,
                tracking_leave: false,
                shared_proxy: shared_proxy.clone(),
                hdc_mem: HDC::default(),
                hbmp: HBITMAP::default(),
                old_obj: HGDIOBJ::default(),
                bits_ptr: null_mut(),
                buf_w: 0,
                buf_h: 0,
                mask_shape: LensShape::RoundedRect,
                mask_dest_w: 0,
                mask_dest_h: 0,
            });
            let state_ptr: *mut LensFrameState = &mut *state;
            let (wx, wy, ww, wh) = state.win_rect();
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                class_name,
                w!("SpotInk Lens Proxy"),
                WS_POPUP,
                wx,
                wy,
                ww,
                wh,
                None,
                None,
                hinstance,
                Some(state_ptr as *const _),
            )
            .ok()?;

            state.hwnd = hwnd;
            set_window_exclude_from_capture(hwnd, true);

            Some(Self {
                state,
                shared_proxy,
                visible: false,
            })
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.state.hwnd
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn take_proxy_update(&self) -> LensProxySnapshot {
        let mut guard = self.shared_proxy.lock();
        let snap = guard.clone();
        guard.geom_dirty = false;
        guard.commit_persist = false;
        snap
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync_state(
        &mut self,
        mon: &MonitorInfo,
        dest_local: FloatRect,
        shape: LensShape,
        lens_norm: (f32, f32),
        lens_width: f32,
        lens_height: f32,
        lens_size: f32,
    ) {
        self.state.monitor = mon.clone();
        self.state.dest_local = dest_local;
        self.state.shape = shape;
        self.state.lens_norm = lens_norm;
        self.state.lens_width = lens_width;
        self.state.lens_height = lens_height;
        self.state.lens_size = lens_size;
        if self.visible {
            self.state.sync_window(false);
        }
    }

    pub fn show(&mut self) {
        self.state.sync_window(!self.visible);
        if !self.visible {
            unsafe {
                let _ = ShowWindow(self.state.hwnd, SW_SHOWNOACTIVATE);
            }
            self.visible = true;
        }
    }

    pub fn hide(&mut self) {
        if !self.visible {
            return;
        }
        self.state.drag_zone = LensHitZone::None;
        self.state.tracking_leave = false;
        {
            let mut guard = self.shared_proxy.lock();
            guard.hovered = false;
            guard.geom_dirty = false;
            guard.commit_persist = false;
        }
        unsafe {
            let _ = ShowWindow(self.state.hwnd, SW_HIDE);
        }
        self.visible = false;
    }
}

impl Drop for LensInteractionWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.state.hwnd);
        }
        self.state.release_dib();
    }
}

pub fn cursor_for_lens_zone(zone: LensHitZone) -> windows::core::PCWSTR {
    match zone {
        LensHitZone::TopLeft | LensHitZone::BottomRight => IDC_SIZENWSE,
        LensHitZone::TopRight | LensHitZone::BottomLeft => IDC_SIZENESW,
        LensHitZone::Left | LensHitZone::Right => IDC_SIZEWE,
        LensHitZone::Top | LensHitZone::Bottom => IDC_SIZENS,
        LensHitZone::MoveGrip | LensHitZone::Interior | LensHitZone::CircleRim => IDC_SIZEALL,
        LensHitZone::None => IDC_ARROW,
    }
}

unsafe extern "system" fn lens_frame_wnd_proc(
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

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut LensFrameState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;

    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let zone = if state.drag_zone != LensHitZone::None {
                state.drag_zone
            } else {
                let lx = (pt.x - state.monitor.x) as f32;
                let ly = (pt.y - state.monitor.y) as f32;
                hit_test_lens(
                    state.dest_local,
                    state.shape,
                    state.monitor.dpi_scale,
                    lx,
                    ly,
                )
            };
            if let Ok(cur) = LoadCursorW(None, cursor_for_lens_zone(zone)) {
                SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                let lx = (pt.x - state.monitor.x) as f32;
                let ly = (pt.y - state.monitor.y) as f32;
                let zone = hit_test_lens(
                    state.dest_local,
                    state.shape,
                    state.monitor.dpi_scale,
                    lx,
                    ly,
                );
                if zone != LensHitZone::None {
                    state.drag_zone = zone;
                    state.drag_start_px = (lx, ly);
                    state.drag_start_norm = state.lens_norm;
                    state.drag_start_w = state.lens_width;
                    state.drag_start_h = state.lens_height;
                    state.drag_start_size = state.lens_size;
                    SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !state.tracking_leave {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                if TrackMouseEvent(&mut tme).is_ok() {
                    state.tracking_leave = true;
                }
            }

            if state.drag_zone != LensHitZone::None {
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    let lx = (pt.x - state.monitor.x) as f32;
                    let ly = (pt.y - state.monitor.y) as f32;
                    let (next_norm, next_w, next_h, next_size) = apply_lens_drag(
                        state.drag_start_norm,
                        state.drag_start_w,
                        state.drag_start_h,
                        state.drag_start_size,
                        state.shape,
                        state.drag_zone,
                        state.drag_start_px,
                        (lx, ly),
                        &state.monitor,
                    );
                    {
                        let mut guard = state.shared_proxy.lock();
                        guard.lens_norm = next_norm;
                        guard.lens_width = next_w;
                        guard.lens_height = next_h;
                        guard.lens_size = next_size;
                        guard.hovered = true;
                        guard.geom_dirty = true;
                    }
                    if !state.notify_hwnd.0.is_null() {
                        let _ = PostMessageW(
                            state.notify_hwnd,
                            WM_APP_LENS_INTERACT,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            } else {
                let mut notify = false;
                {
                    let mut guard = state.shared_proxy.lock();
                    if !guard.hovered {
                        guard.hovered = true;
                        notify = true;
                    }
                }
                if notify && !state.notify_hwnd.0.is_null() {
                    let _ = PostMessageW(
                        state.notify_hwnd,
                        WM_APP_LENS_INTERACT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            state.tracking_leave = false;
            let mut notify = false;
            {
                let mut guard = state.shared_proxy.lock();
                if guard.hovered {
                    guard.hovered = false;
                    notify = true;
                }
            }
            if notify && !state.notify_hwnd.0.is_null() {
                let _ = PostMessageW(
                    state.notify_hwnd,
                    WM_APP_LENS_INTERACT,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if state.drag_zone != LensHitZone::None {
                state.drag_zone = LensHitZone::None;
                let _ = ReleaseCapture();
                {
                    let mut guard = state.shared_proxy.lock();
                    guard.commit_persist = true;
                }
                if !state.notify_hwnd.0.is_null() {
                    let _ = PostMessageW(
                        state.notify_hwnd,
                        WM_APP_LENS_INTERACT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if state.drag_zone != LensHitZone::None {
                state.drag_zone = LensHitZone::None;
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
