#[cfg(target_os = "linux")]
mod ffi;
pub mod keysym;
pub mod wayland;
#[cfg(target_os = "linux")]
mod wayland_engine;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "linux")]
pub fn start_overlay_engine(app: tauri::AppHandle, shared: std::sync::Arc<crate::state::SharedAppState>) {
    let display_server = crate::state::current_display_server();
    if display_server == "wayland" {
        let info = wayland::current_wayland_info();
        if wayland_engine::start_wayland_engine(app.clone(), shared.clone(), info.clone()) {
            return;
        }
        wayland::start_wayland_fallback(app, shared, info);
        return;
    }

    if x11::start_x11_engine(app.clone(), shared.clone()) {
        return;
    }

    // Fallback (e.g. headless / unknown display session)
    crate::engine::cross_platform::start_overlay_engine(app, shared);
}
