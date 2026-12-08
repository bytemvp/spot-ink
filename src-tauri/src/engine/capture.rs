use crate::state::MonitorInfo;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
    GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
    DIB_RGB_COLORS, HDC, SRCCOPY,
};

/// CPU-side BGRA32 premultiplied snapshot of a single monitor.
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub bgra_premul: Vec<u8>,
}

/// Captures a crisp clean snapshot of `mon` via GDI BitBlt (used for Freeze Frame).
/// Caller should temporarily hide own overlay/magnifier windows if they shouldn't appear in the freeze.
pub fn capture_monitor_snapshot(mon: &MonitorInfo) -> Option<CapturedFrame> {
    let w = mon.width.max(1);
    let h = mon.height.max(1);

    unsafe {
        let hdc_screen = GetDC(None);
        if hdc_screen.is_invalid() {
            return None;
        }

        let hdc_mem = CreateCompatibleDC(hdc_screen);
        if hdc_mem.is_invalid() {
            let _ = ReleaseDC(None, hdc_screen);
            return None;
        }

        let hbitmap = CreateCompatibleBitmap(hdc_screen, w, h);
        if hbitmap.is_invalid() {
            let _ = DeleteDC(hdc_mem);
            let _ = ReleaseDC(None, hdc_screen);
            return None;
        }

        let old_obj = SelectObject(hdc_mem, hbitmap);
        let blt_ok = BitBlt(
            hdc_mem,
            0,
            0,
            w,
            h,
            hdc_screen,
            mon.x,
            mon.y,
            SRCCOPY | CAPTUREBLT,
        )
        .is_ok();

        let mut buffer = vec![0u8; (w as usize) * (h as usize) * 4];
        let mut ok = false;

        if blt_ok {
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    // Negative height requests top-down scanlines matching Direct2D memory layout.
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let lines = GetDIBits(
                hdc_mem,
                hbitmap,
                0,
                h as u32,
                Some(buffer.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if lines > 0 {
                // Force alpha = 255 for opaque premultiplied D2D bitmap rendering.
                for px in buffer.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
                ok = true;
            }
        }

        SelectObject(hdc_mem, old_obj);
        let _ = DeleteObject(hbitmap);
        let _ = DeleteDC(hdc_mem);
        let _ = ReleaseDC(None, hdc_screen);

        if ok {
            Some(CapturedFrame {
                width: w as u32,
                height: h as u32,
                bgra_premul: buffer,
            })
        } else {
            let _ = HDC::default();
            None
        }
    }
}
