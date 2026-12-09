#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub struct WaylandCompositorInfo {
    pub is_layer_shell_capable: bool,
    pub compositor_label: String,
    pub notice: String,
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn detect_wayland_compositor_info(desktop_env: &str) -> WaylandCompositorInfo {
    let lower = desktop_env.trim().to_ascii_lowercase();
    if lower.contains("gnome") || lower.contains("ubuntu") || lower.contains("mutter") {
        WaylandCompositorInfo {
            is_layer_shell_capable: false,
            compositor_label: "GNOME / Mutter (Wayland)".to_string(),
            notice: "当前运行在 GNOME Wayland 全屏透明画布模式：已启用屏幕标注、放大镜、聚光灯、定格与截图；操作时按 Esc 切回穿透（1–9 切工具，Ctrl+Z/Y 撤销）。放大/定格首次将调用系统截屏授权；如需 60fps 实时放大与全局非聚焦热键，可在登录界面切换「Ubuntu on Xorg / GNOME on X11」。".to_string(),
        }
    } else if lower.contains("kde")
        || lower.contains("plasma")
        || lower.contains("hyprland")
        || lower.contains("sway")
        || lower.contains("wlroots")
    {
        WaylandCompositorInfo {
            is_layer_shell_capable: true,
            compositor_label: format!(
                "{} (Wayland)",
                if desktop_env.trim().is_empty() {
                    "wlroots / KDE"
                } else {
                    desktop_env.trim()
                }
            ),
            notice: "当前运行在 Wayland 原生叠加层模式（Layer-Shell）：已启用屏幕标注、放大镜、聚光灯、定格与截图；绘制/跟随态按 Esc 可随时切回穿透（支持 1–9 切换工具、Ctrl+Z/Y 撤销重做）。如需 XComposite 单窗直播绑定与非聚焦全局热键，可切换至 X11 会话。".to_string(),
        }
    } else {
        WaylandCompositorInfo {
            is_layer_shell_capable: false,
            compositor_label: "Wayland".to_string(),
            notice: "当前运行在 Wayland 透明画布模式：已启用屏幕标注、放大镜、聚光灯、定格与截图；操作时按 Esc 可切回穿透。如需 60fps 实时放大与 XComposite 单窗绑定，推荐切换至 X11 会话。".to_string(),
        }
    }
}

#[cfg(target_os = "linux")]
pub fn current_wayland_info() -> WaylandCompositorInfo {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .or_else(|_| std::env::var("XDG_SESSION_DESKTOP"))
        .unwrap_or_default();
    detect_wayland_compositor_info(&desktop)
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn parse_portal_screenshot_uri(line: &str) -> Option<String> {
    let needle = "file://";
    let start = line.find(needle)?;
    let rest = &line[start + needle.len()..];
    let end = rest
        .find(['\'', '"', ',', '}', ')'])
        .unwrap_or(rest.len());
    let encoded = &rest[..end];
    if encoded.is_empty() {
        return None;
    }
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

#[cfg(target_os = "linux")]
fn decode_png_to_gpu_frame(path: &std::path::Path) -> Option<crate::engine::gpu_compositor::GpuFrame> {
    use crate::engine::gpu_compositor::{FramePixelFormat, GpuFrame};
    let file = std::fs::File::open(path).ok()?;
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = decoder.read_info().ok()?;
    let buf_size = reader.output_buffer_size()?;
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).ok()?;

    let w = info.width;
    let h = info.height;
    let px_count = (w as usize) * (h as usize);
    let rgba = match info.color_type {
        png::ColorType::Rgba => {
            let need = px_count * 4;
            if buf.len() < need {
                return None;
            }
            buf[..need].to_vec()
        }
        png::ColorType::Rgb => {
            let need = px_count * 3;
            if buf.len() < need {
                return None;
            }
            let mut out = Vec::with_capacity(px_count * 4);
            for px in buf[..need].as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let need = px_count * 2;
            if buf.len() < need {
                return None;
            }
            let mut out = Vec::with_capacity(px_count * 4);
            for px in buf[..need].as_chunks::<2>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            if buf.len() < px_count {
                return None;
            }
            let mut out = Vec::with_capacity(px_count * 4);
            for &g in &buf[..px_count] {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        _ => return None,
    };

    Some(GpuFrame {
        width: w,
        height: h,
        pixels: rgba,
        format: FramePixelFormat::Rgba8,
    })
}

#[cfg(target_os = "linux")]
fn run_portal_screenshot_once(interactive: bool, timeout_ms: u64) -> Option<String> {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let token = format!("spotink_{}_{}", std::process::id(), nonce % 1_000_000);

    let mut monitor = Command::new("gdbus")
        .args(["monitor", "--session", "--dest", "org.freedesktop.portal.Desktop"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let stdout = monitor.stdout.take();
    let (tx, rx) = mpsc::channel::<String>();
    if let Some(out) = stdout {
        std::thread::spawn(move || {
            let reader = BufReader::new(out);
            for line in reader.lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }

    // Brief pause for gdbus monitor to subscribe before calling Screenshot
    std::thread::sleep(Duration::from_millis(60));

    let opt_str = format!(
        "{{'handle_token': <'{}'>, 'interactive': <{}>}}",
        token,
        if interactive { "true" } else { "false" }
    );
    let call_ok = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.portal.Desktop",
            "--object-path",
            "/org/freedesktop/portal/desktop",
            "--method",
            "org.freedesktop.portal.Screenshot.Screenshot",
            "",
            &opt_str,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);

    let mut result_path = None;
    if call_ok {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut saw_our_token = false;
        while Instant::now() < deadline {
            let remain = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(remain.min(Duration::from_millis(120))) {
                Ok(line) => {
                    if line.contains(&token) {
                        saw_our_token = true;
                    }
                    if (saw_our_token || line.contains("org.freedesktop.portal.Request.Response"))
                        && line.contains("file://")
                    {
                        if let Some(uri_path) = parse_portal_screenshot_uri(&line) {
                            result_path = Some(uri_path);
                            break;
                        }
                    }
                    if saw_our_token
                        && (line.contains("(uint32 1,") || line.contains("(uint32 2,"))
                    {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    let _ = monitor.kill();
    let _ = monitor.wait();
    result_path
}

#[cfg(target_os = "linux")]
pub fn capture_wayland_screenshot_frame_with_interactive(
    allow_interactive_portal: bool,
) -> Option<crate::engine::gpu_compositor::GpuFrame> {
    let tmp = std::env::temp_dir().join(format!("spotink-wl-cap-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&tmp);

    let captured_cli = std::process::Command::new("grim")
        .arg(&tmp)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
        || std::process::Command::new("spectacle")
            .args(["-b", "-n", "-f", "-o"])
            .arg(&tmp)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        || std::process::Command::new("gnome-screenshot")
            .arg("-f")
            .arg(&tmp)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

    if captured_cli && tmp.exists() {
        let frame = decode_png_to_gpu_frame(&tmp);
        let _ = std::fs::remove_file(&tmp);
        if frame.is_some() {
            return frame;
        }
    }
    let _ = std::fs::remove_file(&tmp);

    let portal_path = run_portal_screenshot_once(false, 2500).or_else(|| {
        if allow_interactive_portal {
            run_portal_screenshot_once(true, 15000)
        } else {
            None
        }
    })?;

    decode_png_to_gpu_frame(std::path::Path::new(&portal_path))
}

#[cfg(target_os = "linux")]
pub fn capture_wayland_screenshot_frame() -> Option<crate::engine::gpu_compositor::GpuFrame> {
    capture_wayland_screenshot_frame_with_interactive(true)
}

#[cfg(target_os = "linux")]
pub fn start_wayland_fallback(
    app: tauri::AppHandle,
    shared: std::sync::Arc<crate::state::SharedAppState>,
    info: WaylandCompositorInfo,
) {
    {
        shared.ui.write().platform_notice = Some(format!(
            "{}（无法连接 Wayland 原生叠加层，已降级为截屏宿主模式）",
            info.notice
        ));
    }
    crate::engine::cross_platform::start_wayland_host_loop(
        app,
        shared,
        capture_wayland_screenshot_frame,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_gnome_vs_wlroots_wayland_compositors() {
        let gnome = detect_wayland_compositor_info("ubuntu:GNOME");
        assert!(!gnome.is_layer_shell_capable);
        assert!(gnome.notice.contains("GNOME Wayland"));

        let kde = detect_wayland_compositor_info("KDE");
        assert!(kde.is_layer_shell_capable);
        assert!(kde.compositor_label.contains("KDE"));
        assert!(kde.notice.contains("Layer-Shell"));

        let hypr = detect_wayland_compositor_info("Hyprland");
        assert!(hypr.is_layer_shell_capable);
    }

    #[test]
    fn parses_portal_screenshot_file_uris() {
        let line = "/org/freedesktop/portal/desktop/request/1_23/spotink_42_99: org.freedesktop.portal.Request.Response (uint32 0, {'uri': <'file:///home/user/Pictures/Screenshot%202026.png'>})";
        assert_eq!(
            parse_portal_screenshot_uri(line),
            Some("/home/user/Pictures/Screenshot 2026.png".to_string())
        );
        assert_eq!(parse_portal_screenshot_uri("no uri here"), None);
    }
}
