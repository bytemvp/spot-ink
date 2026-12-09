#[cfg(target_os = "windows")]
mod platform {
    use crate::state::WM_APP_SHOW_EXISTING;
    use windows::core::{w, HSTRING};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HANDLE, LPARAM,
        WPARAM,
    };
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

    const PRIMARY_MUTEX_NAME: &str = "Local\\com.bytemvp.spotink.single-instance";

    /// Holds the OS-level single-instance lock for the lifetime of the primary process.
    pub struct SingleInstanceGuard {
        raw_handle: isize,
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            if self.raw_handle != 0 {
                unsafe {
                    let _ = CloseHandle(HANDLE(self.raw_handle as *mut _));
                }
                self.raw_handle = 0;
            }
        }
    }

    fn notify_existing_instance() {
        unsafe {
            if let Ok(hwnd) = FindWindowW(w!("SpotInkOverlayWindowClass"), w!("SpotInk Overlay")) {
                if !hwnd.0.is_null() {
                    let _ = PostMessageW(hwnd, WM_APP_SHOW_EXISTING, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    pub(crate) fn acquire_named_mutex(
        name: &str,
        notify_on_conflict: bool,
    ) -> Option<SingleInstanceGuard> {
        let wide_name = HSTRING::from(name);
        unsafe {
            match CreateMutexW(None, false, &wide_name) {
                Ok(handle) => {
                    if GetLastError() == ERROR_ALREADY_EXISTS {
                        let _ = CloseHandle(handle);
                        if notify_on_conflict {
                            notify_existing_instance();
                        }
                        None
                    } else {
                        Some(SingleInstanceGuard {
                            raw_handle: handle.0 as isize,
                        })
                    }
                }
                Err(err) => {
                    if err.code() == ERROR_ACCESS_DENIED.to_hresult() {
                        if notify_on_conflict {
                            notify_existing_instance();
                        }
                        None
                    } else {
                        Some(SingleInstanceGuard { raw_handle: 0 })
                    }
                }
            }
        }
    }

    pub fn acquire_primary_instance() -> Option<SingleInstanceGuard> {
        acquire_named_mutex(PRIMARY_MUTEX_NAME, true)
    }

    impl SingleInstanceGuard {
        /// No-op on Windows because `overlay_wnd_proc` handles `WM_APP_SHOW_EXISTING` directly.
        pub fn start_wake_listener(&self, _on_wake: impl Fn() + Send + Sync + 'static) {}
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use crate::config::settings::config_dir;
    use std::io::Write;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::Mutex;

    /// Holds the Unix domain socket single-instance lock for the lifetime of the primary process.
    pub struct SingleInstanceGuard {
        socket_path: PathBuf,
        listener: Mutex<Option<UnixListener>>,
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            if !self.socket_path.as_os_str().is_empty() {
                let _ = std::fs::remove_file(&self.socket_path);
            }
        }
    }

    pub(crate) fn acquire_socket_path(
        path: PathBuf,
        notify_on_conflict: bool,
    ) -> Option<SingleInstanceGuard> {
        if let Ok(mut stream) = UnixStream::connect(&path) {
            if notify_on_conflict {
                let _ = stream.write_all(b"SHOW\n");
                let _ = stream.flush();
            }
            return None;
        }

        let _ = std::fs::remove_file(&path);
        match UnixListener::bind(&path) {
            Ok(listener) => Some(SingleInstanceGuard {
                socket_path: path,
                listener: Mutex::new(Some(listener)),
            }),
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
                if notify_on_conflict {
                    if let Ok(mut stream) = UnixStream::connect(&path) {
                        let _ = stream.write_all(b"SHOW\n");
                        let _ = stream.flush();
                    }
                }
                None
            }
            Err(_) => Some(SingleInstanceGuard {
                socket_path: PathBuf::new(),
                listener: Mutex::new(None),
            }),
        }
    }

    pub fn acquire_primary_instance() -> Option<SingleInstanceGuard> {
        let dir = config_dir();
        let _ = std::fs::create_dir_all(&dir);
        acquire_socket_path(dir.join("spotink.sock"), true)
    }

    impl SingleInstanceGuard {
        pub fn start_wake_listener(&self, on_wake: impl Fn() + Send + Sync + 'static) {
            let listener = self.listener.lock().ok().and_then(|mut g| g.take());
            let Some(listener) = listener else {
                return;
            };
            let _ = std::thread::Builder::new()
                .name("spotink-single-instance".to_string())
                .spawn(move || {
                    for stream in listener.incoming() {
                        if stream.is_ok() {
                            on_wake();
                        }
                    }
                });
        }
    }
}

pub use platform::{acquire_primary_instance, SingleInstanceGuard};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_instance_blocks_second_acquire_and_recovers_after_drop() {
        #[cfg(target_os = "windows")]
        {
            let name = format!("Local\\com.bytemvp.spotink.test.{}", std::process::id());
            let first = platform::acquire_named_mutex(&name, false);
            assert!(first.is_some());

            let second = platform::acquire_named_mutex(&name, false);
            assert!(second.is_none());

            drop(first);

            let third = platform::acquire_named_mutex(&name, false);
            assert!(third.is_some());
        }

        #[cfg(not(target_os = "windows"))]
        {
            let sock = std::env::temp_dir().join(format!("spotink-test-{}.sock", std::process::id()));
            let _ = std::fs::remove_file(&sock);

            let first = platform::acquire_socket_path(sock.clone(), false);
            assert!(first.is_some());

            let second = platform::acquire_socket_path(sock.clone(), false);
            assert!(second.is_none());

            drop(first);

            let third = platform::acquire_socket_path(sock.clone(), false);
            assert!(third.is_some());
            drop(third);
            let _ = std::fs::remove_file(&sock);
        }
    }
}
