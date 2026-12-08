/// Checks `(screen_recording_granted, accessibility_granted)` on macOS.
#[cfg(target_os = "macos")]
pub fn check_permissions() -> (bool, bool) {
    unsafe {
        let sr = super::ffi::spotink_mac_check_screen_recording() != 0;
        let ax = super::ffi::spotink_mac_check_accessibility() != 0;
        (sr, ax)
    }
}

#[cfg(not(target_os = "macos"))]
#[allow(dead_code)]
pub fn check_permissions() -> (bool, bool) {
    (true, true)
}

/// Opens macOS System Settings -> Privacy & Security pane for `"screen_recording"` or `"accessibility"`.
#[cfg(target_os = "macos")]
pub fn open_permission_settings(kind: &str) {
    let url = if kind == "accessibility" {
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
    } else {
        unsafe {
            let _ = super::ffi::spotink_mac_request_screen_recording();
        }
        "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
    };
    let _ = std::process::Command::new("open").arg(url).spawn();
}

#[cfg(not(target_os = "macos"))]
#[allow(dead_code)]
pub fn open_permission_settings(_kind: &str) {}
