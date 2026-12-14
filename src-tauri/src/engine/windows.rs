use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, IsWindowVisible,
    LoadImageW, SendMessageW, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
    GWL_EXSTYLE, HICON, HWND_TOPMOST, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LR_SHARED,
    SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WM_SETICON, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

const APP_ICON_RESOURCE_ID: usize = 32512;

/// Loads a native Win32 `HICON` directly from the embedded multi-resolution `icon.ico` resource
/// (falling back to PNG decoding), bypassing upstream `tao`'s `CreateIcon` 1bpp `and_mask` bug.
pub fn load_native_app_icon(small: bool) -> Option<HICON> {
    unsafe {
        let (cx, cy) = if small {
            (
                GetSystemMetrics(SM_CXSMICON).max(16),
                GetSystemMetrics(SM_CYSMICON).max(16),
            )
        } else {
            (
                GetSystemMetrics(SM_CXICON).max(32),
                GetSystemMetrics(SM_CYICON).max(32),
            )
        };

        if let Ok(hmod) = GetModuleHandleW(None) {
            let hinst: HINSTANCE = hmod.into();
            if let Ok(handle) = LoadImageW(
                hinst,
                PCWSTR(APP_ICON_RESOURCE_ID as *const u16),
                IMAGE_ICON,
                cx,
                cy,
                LR_SHARED,
            ) {
                if !handle.0.is_null() {
                    return Some(HICON(handle.0));
                }
            }
        }

        let png_bytes: &[u8] = if small {
            include_bytes!("../../icons/32x32.png")
        } else {
            include_bytes!("../../icons/128x128.png")
        };
        CreateIconFromResourceEx(png_bytes, true, 0x00030000, cx, cy, LR_DEFAULTCOLOR)
            .ok()
            .filter(|h| !h.0.is_null())
    }
}

/// Replaces `WM_SETICON` (`ICON_SMALL` & `ICON_BIG`) with crisp native `HICON`s so Task Manager
/// and titlebars never display garbled icons.
pub fn apply_native_window_icon(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        if let Some(small) = load_native_app_icon(true) {
            let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(small.0 as isize));
        }
        if let Some(big) = load_native_app_icon(false) {
            let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(big.0 as isize));
        }
    }
}

/// Builds a crisp Win32 tray icon directly from the embedded multi-resolution `icon.ico` resource
/// (or PNG fallback), bypassing `tray-icon`'s 1bpp `and_mask` bug in `from_rgba`.
pub fn build_native_windows_tray_icon() -> Option<tray_icon::Icon> {
    if let Ok(icon) = tray_icon::Icon::from_resource(APP_ICON_RESOURCE_ID as u16, None) {
        return Some(icon);
    }

    unsafe {
        let cx = GetSystemMetrics(SM_CXSMICON).max(16);
        let cy = GetSystemMetrics(SM_CYSMICON).max(16);
        let png_bytes: &[u8] = include_bytes!("../../icons/32x32.png");
        let hicon = CreateIconFromResourceEx(png_bytes, true, 0x00030000, cx, cy, LR_DEFAULTCOLOR)
            .ok()
            .filter(|h| !h.0.is_null())?;
        Some(tray_icon::Icon::from_handle(hicon.0 as isize))
    }
}

/// Excludes or includes a window from Windows screen capture (OBS / 抖音直播伴侣 / WGC / BitBlt).
pub fn set_window_exclude_from_capture(hwnd: HWND, exclude: bool) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let affinity = if exclude {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    unsafe { SetWindowDisplayAffinity(hwnd, affinity).is_ok() }
}

/// Applies non-activating, topmost, tool-window extended styles so clicking the toolbar
/// never steals keyboard/window focus from full-screen PPT, IDEs, or games.
pub fn apply_toolbar_no_activate(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = ex_style | (WS_EX_NOACTIVATE.0 as isize) | (WS_EX_TOOLWINDOW.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// Switches the native Win32 titlebar immersive dark/light theme for standard windows (e.g. Settings).
pub fn apply_window_titlebar_theme(hwnd: HWND, dark: bool) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let use_dark = BOOL::from(dark);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &use_dark as *const _ as *const _,
            std::mem::size_of::<BOOL>() as u32,
        );
    }
}

/// Toggles `WS_EX_LAYERED | WS_EX_TRANSPARENT` on the native overlay window for
/// genuine cross-process click-through vs drawing capture.
pub fn set_overlay_click_through(hwnd: HWND, click_through: bool) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let mask = (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize;
        let next = if click_through {
            ex_style | mask
        } else {
            ex_style & !mask
        };
        if next != ex_style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

/// Enforces strict topmost window stacking:
///   ToolbarWindow (top) > SettingsWindow (when visible and pinned) > RegionFrameWindow (when visible) > LensInteractionWindow (when visible) > OverlayWindow (bottom).
///
/// `settings_pinned` mirrors the user's "settings always on top" preference:
/// when it is `false` the settings window is left out of the topmost band
/// instead of being forced to `HWND_TOPMOST`.
pub fn enforce_z_order(
    toolbar_hwnd: HWND,
    settings_hwnd: HWND,
    region_frame_hwnd: Option<HWND>,
    lens_frame_hwnd: Option<HWND>,
    overlay_hwnd: HWND,
    settings_pinned: bool,
) {
    unsafe {
        if !overlay_hwnd.0.is_null() {
            let _ = SetWindowPos(
                overlay_hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        if let Some(lens_frame) = lens_frame_hwnd {
            if !lens_frame.0.is_null() && IsWindowVisible(lens_frame).as_bool() {
                let _ = SetWindowPos(
                    lens_frame,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
        if let Some(frame) = region_frame_hwnd {
            if !frame.0.is_null() && IsWindowVisible(frame).as_bool() {
                let _ = SetWindowPos(
                    frame,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
        if settings_pinned
            && !settings_hwnd.0.is_null()
            && IsWindowVisible(settings_hwnd).as_bool()
        {
            let _ = SetWindowPos(
                settings_hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
        }
        if !toolbar_hwnd.0.is_null() {
            let _ = SetWindowPos(
                toolbar_hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
        }
    }
}

/// Returns true if `pt` is within `hwnd`'s screen bounds (expanded by `margin_px`).
pub fn is_cursor_over_hwnd(hwnd: HWND, pt: POINT, margin_px: i32) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_ok() {
            return pt.x >= rc.left - margin_px
                && pt.x <= rc.right + margin_px
                && pt.y >= rc.top - margin_px
                && pt.y <= rc.bottom + margin_px;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_native_app_icons_for_small_and_big_sizes() {
        let small = load_native_app_icon(true);
        let big = load_native_app_icon(false);
        assert!(small.is_some());
        assert!(big.is_some());
        assert!(!small.unwrap().0.is_null());
        assert!(!big.unwrap().0.is_null());
    }

    #[test]
    fn builds_native_windows_tray_icon() {
        assert!(build_native_windows_tray_icon().is_some());
    }
}
