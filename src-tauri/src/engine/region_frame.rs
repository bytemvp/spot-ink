use crate::state::{MonitorInfo, RegionAspectPreset, RegionRect, WM_APP_REGION_CHANGED};
use std::ptr::null_mut;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{COLORREF, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    GetDC, ReleaseDC, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLEARTYPE_QUALITY, DIB_RGB_COLORS,
    DT_LEFT, DT_SINGLELINE, DT_VCENTER, HBITMAP, HDC, HGDIOBJ, TRANSPARENT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW, PostMessageW,
    RegisterClassExW, SetCursor, SetWindowLongPtrW, SetWindowPos, ShowWindow, UpdateLayeredWindow,
    CREATESTRUCTW, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS,
    IDC_SIZENWSE, IDC_SIZEWE, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WM_CREATE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use super::windows::set_window_exclude_from_capture;

const PAD: i32 = 8;
const HEADER_H: i32 = 30;
const HANDLE_HALF: i32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragHandle {
    None,
    Move,
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

pub fn aspect_ratio_value(aspect: RegionAspectPreset) -> Option<f32> {
    match aspect {
        RegionAspectPreset::Free => None,
        RegionAspectPreset::Landscape16x9 => Some(16.0 / 9.0),
        RegionAspectPreset::Portrait9x16 => Some(9.0 / 16.0),
    }
}

pub fn default_region_for_monitor(mon: &MonitorInfo, aspect: RegionAspectPreset) -> RegionRect {
    let mon_w = mon.width.max(320);
    let mon_h = mon.height.max(320);
    let max_w = ((mon_w as f32 * 0.82) as i32).max(320);
    let max_h = ((mon_h as f32 * 0.80) as i32).max(240);

    let (mut w, mut h) = match aspect {
        RegionAspectPreset::Landscape16x9 => {
            if mon_w >= 1600 && mon_h >= 900 {
                (1280, 720)
            } else {
                let w = max_w;
                let h = ((w as f32) * 9.0 / 16.0).round() as i32;
                (w, h)
            }
        }
        RegionAspectPreset::Portrait9x16 => {
            let target_h = if mon_h >= 1400 { 1120 } else { max_h };
            let target_w = ((target_h as f32) * 9.0 / 16.0).round() as i32;
            (target_w, target_h)
        }
        RegionAspectPreset::Free => (1080.min(max_w), 680.min(max_h)),
    };

    if w > max_w {
        w = max_w;
        if let Some(ar) = aspect_ratio_value(aspect) {
            h = (w as f32 / ar).round() as i32;
        }
    }
    if h > max_h {
        h = max_h;
        if let Some(ar) = aspect_ratio_value(aspect) {
            w = (h as f32 * ar).round() as i32;
        }
    }

    let x = mon.x + ((mon_w - w) / 2);
    let y = mon.y + ((mon_h - h) / 2).max(HEADER_H + 8);
    clamp_region_to_monitor(
        RegionRect {
            x,
            y,
            width: w,
            height: h,
        },
        mon,
    )
}

pub fn clamp_region_to_monitor(rect: RegionRect, mon: &MonitorInfo) -> RegionRect {
    let min_x = mon.x + PAD;
    let min_y = mon.y + HEADER_H;
    let max_right = mon.x + mon.width - PAD;
    let max_bottom = mon.y + mon.height - PAD;
    let avail_w = (max_right - min_x).max(180);
    let avail_h = (max_bottom - min_y).max(180);

    let w = rect.width.clamp(180, avail_w);
    let h = rect.height.clamp(180, avail_h);
    let x = rect.x.clamp(min_x, (max_right - w).max(min_x));
    let y = rect.y.clamp(min_y, (max_bottom - h).max(min_y));

    RegionRect {
        x,
        y,
        width: w,
        height: h,
    }
}

pub fn apply_aspect_to_region(
    rect: RegionRect,
    aspect: RegionAspectPreset,
    mon: &MonitorInfo,
) -> RegionRect {
    let Some(ar) = aspect_ratio_value(aspect) else {
        return clamp_region_to_monitor(rect, mon);
    };

    let cx = rect.x + rect.width / 2;
    let cy = rect.y + rect.height / 2;

    let max_w = (mon.width - PAD * 2).max(180);
    let max_h = (mon.height - HEADER_H - PAD).max(180);

    let (mut w, mut h) = if aspect == RegionAspectPreset::Portrait9x16 {
        let h = rect.height.clamp(320, max_h);
        let w = ((h as f32) * ar).round() as i32;
        (w, h)
    } else {
        let w = rect.width.clamp(320, max_w);
        let h = ((w as f32) / ar).round() as i32;
        (w, h)
    };

    if w > max_w {
        w = max_w;
        h = ((w as f32) / ar).round() as i32;
    }
    if h > max_h {
        h = max_h;
        w = ((h as f32) * ar).round() as i32;
    }

    clamp_region_to_monitor(
        RegionRect {
            x: cx - w / 2,
            y: cy - h / 2,
            width: w,
            height: h,
        },
        mon,
    )
}

pub fn resize_region_by_handle(
    start: RegionRect,
    handle: DragHandle,
    dx: i32,
    dy: i32,
    aspect: RegionAspectPreset,
    mon: &MonitorInfo,
) -> RegionRect {
    if handle == DragHandle::Move {
        return clamp_region_to_monitor(
            RegionRect {
                x: start.x + dx,
                y: start.y + dy,
                width: start.width,
                height: start.height,
            },
            mon,
        );
    }

    let min_x = mon.x + PAD;
    let min_y = mon.y + HEADER_H;
    let max_right = mon.x + mon.width - PAD;
    let max_bottom = mon.y + mon.height - PAD;
    let (min_w, min_h) = match aspect {
        RegionAspectPreset::Portrait9x16 => (180, 320),
        _ => (320, 180),
    };

    let mut left = start.x;
    let mut top = start.y;
    let mut right = start.x + start.width;
    let mut bottom = start.y + start.height;

    match handle {
        DragHandle::Left | DragHandle::TopLeft | DragHandle::BottomLeft => {
            left = (start.x + dx).clamp(min_x, right - min_w);
        }
        DragHandle::Right | DragHandle::TopRight | DragHandle::BottomRight => {
            right = (start.x + start.width + dx).clamp(left + min_w, max_right);
        }
        _ => {}
    }
    match handle {
        DragHandle::Top | DragHandle::TopLeft | DragHandle::TopRight => {
            top = (start.y + dy).clamp(min_y, bottom - min_h);
        }
        DragHandle::Bottom | DragHandle::BottomLeft | DragHandle::BottomRight => {
            bottom = (start.y + start.height + dy).clamp(top + min_h, max_bottom);
        }
        _ => {}
    }

    if let Some(ar) = aspect_ratio_value(aspect) {
        let mut w = (right - left).max(min_w);
        let mut h = (bottom - top).max(min_h);
        match handle {
            DragHandle::Top | DragHandle::Bottom => {
                w = ((h as f32) * ar).round() as i32;
                let max_avail_w = (max_right - start.x).max(min_w);
                if w > max_avail_w {
                    w = max_avail_w;
                    h = ((w as f32) / ar).round() as i32;
                }
                right = left + w;
                if matches!(handle, DragHandle::Top) {
                    top = bottom - h;
                } else {
                    bottom = top + h;
                }
            }
            _ => {
                h = ((w as f32) / ar).round() as i32;
                let max_avail_h = (max_bottom - min_y).max(min_h);
                if h > max_avail_h {
                    h = max_avail_h;
                    w = ((h as f32) * ar).round() as i32;
                }
                if matches!(handle, DragHandle::Left | DragHandle::TopLeft | DragHandle::BottomLeft)
                {
                    left = (right - w).max(min_x);
                    w = right - left;
                    h = ((w as f32) / ar).round() as i32;
                } else {
                    right = (left + w).min(max_right);
                    w = right - left;
                    h = ((w as f32) / ar).round() as i32;
                }
                if matches!(handle, DragHandle::TopLeft | DragHandle::TopRight) {
                    top = (bottom - h).max(min_y);
                    h = bottom - top;
                    w = ((h as f32) * ar).round() as i32;
                    if handle == DragHandle::TopLeft {
                        left = right - w;
                    } else {
                        right = left + w;
                    }
                } else {
                    bottom = (top + h).min(max_bottom);
                    h = bottom - top;
                    w = ((h as f32) * ar).round() as i32;
                    if handle == DragHandle::BottomLeft {
                        left = right - w;
                    } else {
                        right = left + w;
                    }
                }
            }
        }
    }

    clamp_region_to_monitor(
        RegionRect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        },
        mon,
    )
}

struct FrameWindowState {
    hwnd: HWND,
    notify_hwnd: HWND,
    region: RegionRect,
    aspect: RegionAspectPreset,
    monitor: MonitorInfo,
    dragging_handle: DragHandle,
    drag_start_cursor: POINT,
    drag_start_region: RegionRect,
    hdc_mem: HDC,
    hbmp: HBITMAP,
    old_obj: HGDIOBJ,
    bits_ptr: *mut u8,
    buf_w: i32,
    buf_h: i32,
}

impl FrameWindowState {
    fn win_rect(&self) -> (i32, i32, i32, i32) {
        (
            self.region.x - PAD,
            self.region.y - HEADER_H,
            self.region.width + PAD * 2,
            self.region.height + HEADER_H + PAD,
        )
    }

    fn hit_test_local(&self, lx: i32, ly: i32) -> DragHandle {
        let win_w = self.region.width + PAD * 2;
        let win_h = self.region.height + HEADER_H + PAD;
        let rx1 = PAD;
        let ry1 = HEADER_H;
        let rx2 = win_w - PAD;
        let ry2 = win_h - PAD;

        let near_l = (lx - rx1).abs() <= HANDLE_HALF;
        let near_r = (lx - rx2).abs() <= HANDLE_HALF;
        let near_t = (ly - ry1).abs() <= HANDLE_HALF;
        let near_b = (ly - ry2).abs() <= HANDLE_HALF;
        let in_x = lx >= rx1 - HANDLE_HALF && lx <= rx2 + HANDLE_HALF;
        let in_y = ly >= ry1 - HANDLE_HALF && ly <= ry2 + HANDLE_HALF;

        if near_l && near_t {
            DragHandle::TopLeft
        } else if near_r && near_t {
            DragHandle::TopRight
        } else if near_l && near_b {
            DragHandle::BottomLeft
        } else if near_r && near_b {
            DragHandle::BottomRight
        } else if near_l && in_y {
            DragHandle::Left
        } else if near_r && in_y {
            DragHandle::Right
        } else if near_b && in_x {
            DragHandle::Bottom
        } else if near_t && in_x && ly >= HEADER_H - 4 {
            DragHandle::Top
        } else if lx >= rx1 && lx <= rx2 && (0..HEADER_H).contains(&ly) {
            DragHandle::Move
        } else {
            DragHandle::None
        }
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

    fn repaint(&mut self) {
        let (wx, wy, ww, wh) = self.win_rect();
        if !self.ensure_dib(ww, wh) {
            return;
        }

        unsafe {
            let buf = std::slice::from_raw_parts_mut(self.bits_ptr, (ww * wh * 4) as usize);
            buf.fill(0);

            let set_px = |buf: &mut [u8], x: i32, y: i32, b: u8, g: u8, r: u8, a: u8| {
                if x < 0 || y < 0 || x >= ww || y >= wh {
                    return;
                }
                let idx = ((y * ww + x) * 4) as usize;
                let af = a as f32 / 255.0;
                buf[idx] = (b as f32 * af).round() as u8;
                buf[idx + 1] = (g as f32 * af).round() as u8;
                buf[idx + 2] = (r as f32 * af).round() as u8;
                buf[idx + 3] = a;
            };

            let fill_rect =
                |buf: &mut [u8], x1: i32, y1: i32, x2: i32, y2: i32, b: u8, g: u8, r: u8, a: u8| {
                    for py in y1.max(0)..y2.min(wh) {
                        for px in x1.max(0)..x2.min(ww) {
                            set_px(buf, px, py, b, g, r, a);
                        }
                    }
                };

            let rx1 = PAD;
            let ry1 = HEADER_H;
            let rx2 = ww - PAD;
            let ry2 = wh - PAD;

            // Header bar (opaque dark slate; interior remains 100% alpha=0 click-through)
            let bar_w = (rx2 - rx1).clamp(200, 460);
            let bar_x1 = rx1;
            let bar_x2 = (bar_x1 + bar_w).min(rx2);
            fill_rect(buf, bar_x1, 2, bar_x2, HEADER_H - 1, 32, 24, 24, 242);
            fill_rect(buf, bar_x1, HEADER_H - 2, bar_x2, HEADER_H, 248, 189, 56, 255);

            // Outer 4-px frame border around capture region (dark outline + dashed cyan inner line)
            for t in 0..3 {
                // Top & bottom
                for px in (rx1 - 3)..(rx2 + 3) {
                    let dash_on = ((px - rx1).rem_euclid(14)) < 9;
                    let (b, g, r, a) = if t == 0 {
                        (18, 18, 18, 200)
                    } else if dash_on {
                        (248, 189, 56, 255)
                    } else {
                        (129, 185, 16, 220)
                    };
                    set_px(buf, px, ry1 - 3 + t, b, g, r, a);
                    set_px(buf, px, ry2 + 2 - t, b, g, r, a);
                }
                // Left & right
                for py in (ry1 - 3)..(ry2 + 3) {
                    let dash_on = ((py - ry1).rem_euclid(14)) < 9;
                    let (b, g, r, a) = if t == 0 {
                        (18, 18, 18, 200)
                    } else if dash_on {
                        (248, 189, 56, 255)
                    } else {
                        (129, 185, 16, 220)
                    };
                    set_px(buf, rx1 - 3 + t, py, b, g, r, a);
                    set_px(buf, rx2 + 2 - t, py, b, g, r, a);
                }
            }

            // 8 white resize handles with cyan border
            let mid_x = (rx1 + rx2) / 2;
            let mid_y = (ry1 + ry2) / 2;
            let handles = [
                (rx1 - 2, ry1 - 2),
                (mid_x, ry1 - 2),
                (rx2 + 1, ry1 - 2),
                (rx2 + 1, mid_y),
                (rx2 + 1, ry2 + 1),
                (mid_x, ry2 + 1),
                (rx1 - 2, ry2 + 1),
                (rx1 - 2, mid_y),
            ];
            for (hx, hy) in handles {
                fill_rect(buf, hx - 5, hy - 5, hx + 6, hy + 6, 248, 189, 56, 255);
                fill_rect(buf, hx - 3, hy - 3, hx + 4, hy + 4, 255, 255, 255, 255);
            }

            // Draw crisp GDI header label text, then restore header bar alpha=245
            let aspect_label = match self.aspect {
                RegionAspectPreset::Landscape16x9 => "16:9 横屏",
                RegionAspectPreset::Portrait9x16 => "9:16 竖屏",
                RegionAspectPreset::Free => "自由比例",
            };
            let text = format!(
                "直播画框 {}×{} · {}（拖拽移动 / 边缘缩放）",
                self.region.width, self.region.height, aspect_label
            );
            let hfont = CreateFontW(
                15,
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                1,
                0,
                0,
                CLEARTYPE_QUALITY.0 as u32,
                0,
                w!("Segoe UI"),
            );
            let old_font = SelectObject(self.hdc_mem, hfont);
            let _ = SetBkMode(self.hdc_mem, TRANSPARENT);
            let _ = SetTextColor(self.hdc_mem, COLORREF(0x00F8FAFC));
            let mut text_rect = RECT {
                left: bar_x1 + 10,
                top: 2,
                right: bar_x2 - 8,
                bottom: HEADER_H - 2,
            };
            let wide: Vec<u16> = HSTRING::from(&text).as_wide().to_vec();
            let mut wide_mut = wide;
            let _ = DrawTextW(
                self.hdc_mem,
                &mut wide_mut,
                &mut text_rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            let _ = SelectObject(self.hdc_mem, old_font);
            let _ = DeleteObject(hfont);

            for py in 2..(HEADER_H - 2) {
                for px in bar_x1..bar_x2 {
                    let idx = ((py * ww + px) * 4) as usize;
                    buf[idx + 3] = 245;
                }
            }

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

pub struct RegionFrameWindow {
    state: Box<FrameWindowState>,
    visible: bool,
}

impl RegionFrameWindow {
    pub fn new(hinstance: HMODULE, notify_hwnd: HWND, monitor: &MonitorInfo) -> Option<Self> {
        unsafe {
            let class_name = w!("SpotInkRegionFrameClass");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(region_frame_wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let initial_region =
                default_region_for_monitor(monitor, RegionAspectPreset::Landscape16x9);
            let mut state = Box::new(FrameWindowState {
                hwnd: HWND::default(),
                notify_hwnd,
                region: initial_region,
                aspect: RegionAspectPreset::Landscape16x9,
                monitor: monitor.clone(),
                dragging_handle: DragHandle::None,
                drag_start_cursor: POINT::default(),
                drag_start_region: initial_region,
                hdc_mem: HDC::default(),
                hbmp: HBITMAP::default(),
                old_obj: HGDIOBJ::default(),
                bits_ptr: null_mut(),
                buf_w: 0,
                buf_h: 0,
            });
            let state_ptr: *mut FrameWindowState = &mut *state;

            let (wx, wy, ww, wh) = state.win_rect();
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                class_name,
                w!("SpotInk Region Frame"),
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
            // Critical: Exclude frame border from OBS Monitor Capture and LiveOutputWindow capture.
            set_window_exclude_from_capture(hwnd, true);

            Some(Self {
                state,
                visible: false,
            })
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.state.hwnd
    }

    pub fn region(&self) -> RegionRect {
        self.state.region
    }

    pub fn set_region_and_aspect(
        &mut self,
        region: RegionRect,
        aspect: RegionAspectPreset,
        monitor: &MonitorInfo,
    ) {
        self.state.monitor = monitor.clone();
        self.state.aspect = aspect;
        self.state.region = clamp_region_to_monitor(region, monitor);
        if self.visible {
            self.state.repaint();
        }
    }

    pub fn show(&mut self) {
        self.state.repaint();
        unsafe {
            let (wx, wy, ww, wh) = self.state.win_rect();
            let _ = SetWindowPos(
                self.state.hwnd,
                HWND_TOPMOST,
                wx,
                wy,
                ww,
                wh,
                SWP_NOACTIVATE,
            );
            let _ = ShowWindow(self.state.hwnd, SW_SHOWNOACTIVATE);
        }
        self.visible = true;
    }

    pub fn hide(&mut self) {
        if !self.visible {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.state.hwnd, SW_HIDE);
        }
        self.visible = false;
    }
}

impl Drop for RegionFrameWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.state.hwnd);
        }
        self.state.release_dib();
    }
}

unsafe extern "system" fn region_frame_wnd_proc(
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

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut FrameWindowState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;

    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
            let (wx, wy, _, _) = state.win_rect();
            let handle = if state.dragging_handle != DragHandle::None {
                state.dragging_handle
            } else {
                state.hit_test_local(pt.x - wx, pt.y - wy)
            };
            let cursor_id = match handle {
                DragHandle::Move => IDC_SIZEALL,
                DragHandle::TopLeft | DragHandle::BottomRight => IDC_SIZENWSE,
                DragHandle::TopRight | DragHandle::BottomLeft => IDC_SIZENESW,
                DragHandle::Left | DragHandle::Right => IDC_SIZEWE,
                DragHandle::Top | DragHandle::Bottom => IDC_SIZENS,
                DragHandle::None => IDC_ARROW,
            };
            if let Ok(cur) = LoadCursorW(None, cursor_id) {
                SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            let lx = (lparam.0 & 0xFFFF) as i16 as i32;
            let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let handle = state.hit_test_local(lx, ly);
            if handle != DragHandle::None {
                state.dragging_handle = handle;
                let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(
                    &mut state.drag_start_cursor,
                );
                state.drag_start_region = state.region;
                SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if state.dragging_handle != DragHandle::None {
                let mut pt = POINT::default();
                if windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt).is_ok() {
                    let dx = pt.x - state.drag_start_cursor.x;
                    let dy = pt.y - state.drag_start_cursor.y;
                    let next = resize_region_by_handle(
                        state.drag_start_region,
                        state.dragging_handle,
                        dx,
                        dy,
                        state.aspect,
                        &state.monitor,
                    );
                    if next != state.region {
                        state.region = next;
                        state.repaint();
                        let (wx, wy, _, _) = state.win_rect();
                        let _ = SetWindowPos(
                            hwnd,
                            HWND::default(),
                            wx,
                            wy,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE | windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
                        );
                        if !state.notify_hwnd.0.is_null() {
                            let _ = PostMessageW(
                                state.notify_hwnd,
                                WM_APP_REGION_CHANGED,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if state.dragging_handle != DragHandle::None {
                state.dragging_handle = DragHandle::None;
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_mon() -> MonitorInfo {
        MonitorInfo {
            id: 0,
            handle_raw: 0,
            name: "Main".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            dpi_scale: 1.0,
            is_primary: true,
        }
    }

    #[test]
    fn default_regions_match_16x9_and_9x16_presets_within_monitor() {
        let mon = test_mon();
        let r16 = default_region_for_monitor(&mon, RegionAspectPreset::Landscape16x9);
        assert_eq!(r16.width, 1280);
        assert_eq!(r16.height, 720);
        assert!(r16.x >= mon.x + PAD);
        assert!(r16.y >= mon.y + HEADER_H);

        let r9 = default_region_for_monitor(&mon, RegionAspectPreset::Portrait9x16);
        let ar = r9.width as f32 / r9.height as f32;
        assert!((ar - 9.0 / 16.0).abs() < 0.02);
        assert!(r9.y + r9.height <= mon.y + mon.height - PAD);
    }

    #[test]
    fn resize_respects_aspect_lock_and_clamps_to_monitor() {
        let mon = test_mon();
        let start = RegionRect {
            x: 200,
            y: 120,
            width: 640,
            height: 360,
        };
        let resized = resize_region_by_handle(
            start,
            DragHandle::BottomRight,
            320,
            50,
            RegionAspectPreset::Landscape16x9,
            &mon,
        );
        assert_eq!(resized.width, 960);
        assert_eq!(resized.height, 540);
    }
}
