use crate::state::{BindableWindowInfo, RegionRect};
use std::ptr::null_mut;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, GWL_EXSTYLE, WS_EX_APPWINDOW,
    WS_EX_TOOLWINDOW,
};

#[link(name = "user32")]
extern "system" {
    fn PrintWindow(hwnd: HWND, hdc_blt: HDC, n_flags: u32) -> BOOL;
}

const PW_RENDERFULLCONTENT: u32 = 2;

/// Enumerates real visible top-level application windows suitable for single-window live binding.
pub fn enumerate_bindable_windows() -> Vec<BindableWindowInfo> {
    struct EnumCtx {
        own_pid: u32,
        list: Vec<BindableWindowInfo>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut EnumCtx);
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == ctx.own_pid {
            return BOOL(1);
        }

        let mut cloaked = 0i32;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut i32).cast(),
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return BOOL(1);
        }

        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0 {
            return BOOL(1);
        }

        let title_len = GetWindowTextLengthW(hwnd);
        if title_len <= 0 {
            return BOOL(1);
        }
        let mut buf = vec![0u16; (title_len as usize) + 2];
        let copied = GetWindowTextW(hwnd, &mut buf);
        if copied <= 0 {
            return BOOL(1);
        }
        let title = String::from_utf16_lossy(&buf[..copied as usize])
            .trim()
            .to_string();
        if title.is_empty()
            || title == "Program Manager"
            || title == "Windows Input Experience"
            || title.starts_with("SpotInk")
        {
            return BOOL(1);
        }

        let Some(bounds) = get_window_bounds(hwnd) else {
            return BOOL(1);
        };
        if bounds.width < 120 || bounds.height < 80 {
            return BOOL(1);
        }

        let process_name = query_process_basename(pid);
        ctx.list.push(BindableWindowInfo {
            hwnd_raw: hwnd.0 as isize,
            title,
            process_name,
            width: bounds.width,
            height: bounds.height,
        });
        BOOL(1)
    }

    let mut ctx = unsafe {
        EnumCtx {
            own_pid: GetCurrentProcessId(),
            list: Vec::new(),
        }
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut EnumCtx as isize));
    }
    ctx.list
}

fn query_process_basename(pid: u32) -> String {
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = vec![0u16; 260];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || size == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..size as usize]);
        full.rsplit('\\').next().unwrap_or(&full).to_string()
    }
}

/// Returns the visible DWM extended frame bounds (falling back to `GetWindowRect`).
pub fn get_window_bounds(hwnd: HWND) -> Option<RegionRect> {
    if hwnd.0.is_null() {
        return None;
    }
    unsafe {
        if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool()
        {
            return None;
        }
        let mut rect = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
        {
            GetWindowRect(hwnd, &mut rect).ok()?;
        }
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w <= 0 || h <= 0 {
            return None;
        }
        Some(RegionRect {
            x: rect.left,
            y: rect.top,
            width: w,
            height: h,
        })
    }
}

/// Persistent DIB-backed single-window capturer using `PrintWindow(PW_RENDERFULLCONTENT)`.
/// Crops invisible DWM shadow padding so pixels align 1:1 with `DWMWA_EXTENDED_FRAME_BOUNDS`.
pub struct SingleWindowCapturer {
    hdc_mem: HDC,
    hbmp: HBITMAP,
    old_obj: HGDIOBJ,
    bits_ptr: *mut u8,
    dib_w: i32,
    dib_h: i32,
    cropped_bgra: Vec<u8>,
}

impl SingleWindowCapturer {
    pub fn new() -> Self {
        Self {
            hdc_mem: HDC::default(),
            hbmp: HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            bits_ptr: null_mut(),
            dib_w: 0,
            dib_h: 0,
            cropped_bgra: Vec::new(),
        }
    }

    fn ensure_dib(&mut self, w: i32, h: i32) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        if self.dib_w == w && self.dib_h == h && !self.hbmp.is_invalid() && !self.bits_ptr.is_null()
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
                    biHeight: -h, // top-down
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
            if hbmp.is_invalid() || bits.is_null() {
                let _ = DeleteDC(hdc_mem);
                return false;
            }

            let old_obj = SelectObject(hdc_mem, hbmp);
            self.hdc_mem = hdc_mem;
            self.hbmp = hbmp;
            self.old_obj = old_obj;
            self.bits_ptr = bits.cast::<u8>();
            self.dib_w = w;
            self.dib_h = h;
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
        self.dib_w = 0;
        self.dib_h = 0;
    }

    pub fn release(&mut self) {
        self.release_dib();
        self.cropped_bgra.clear();
        self.cropped_bgra.shrink_to_fit();
    }

    /// Captures `hwnd` cleanly even if obscured by other windows or desktop popups.
    /// Returns `(visible_width, visible_height, top_down_opaque_bgra)`.
    pub fn capture(&mut self, hwnd: HWND) -> Option<(u32, u32, &[u8])> {
        let ext = get_window_bounds(hwnd)?;
        unsafe {
            let mut wr = RECT::default();
            GetWindowRect(hwnd, &mut wr).ok()?;
            let wr_w = (wr.right - wr.left).max(1);
            let wr_h = (wr.bottom - wr.top).max(1);

            if !self.ensure_dib(wr_w, wr_h) {
                return None;
            }
            if !PrintWindow(hwnd, self.hdc_mem, PW_RENDERFULLCONTENT).as_bool() {
                return None;
            }

            let raw_slice =
                std::slice::from_raw_parts(self.bits_ptr, (wr_w as usize) * (wr_h as usize) * 4);

            let crop_x = (ext.x - wr.left).clamp(0, wr_w - 1);
            let crop_y = (ext.y - wr.top).clamp(0, wr_h - 1);
            let out_w = ext.width.clamp(1, wr_w - crop_x) as usize;
            let out_h = ext.height.clamp(1, wr_h - crop_y) as usize;

            self.cropped_bgra.resize(out_w * out_h * 4, 255);
            let src_stride = (wr_w as usize) * 4;
            let dst_stride = out_w * 4;

            for row in 0..out_h {
                let src_off = ((crop_y as usize + row) * src_stride) + (crop_x as usize) * 4;
                let dst_off = row * dst_stride;
                let dst_row = &mut self.cropped_bgra[dst_off..dst_off + dst_stride];
                dst_row.copy_from_slice(&raw_slice[src_off..src_off + dst_stride]);
                for px in dst_row.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }

            Some((out_w as u32, out_h as u32, &self.cropped_bgra))
        }
    }
}

impl Drop for SingleWindowCapturer {
    fn drop(&mut self) {
        self.release_dib();
    }
}
