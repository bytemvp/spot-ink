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
            notice: "当前运行在 GNOME Wayland 会话：GNOME 安全隔离限制全局穿透叠加层、任意窗口枚举与全局滚轮钩子；目前已支持工具条、配置持久化与带标注截屏。如需完整 60fps 实景放大、穿透标注与单窗直播合成，请在登录界面选择「Ubuntu on Xorg / GNOME on X11」。".to_string(),
        }
    } else if lower.contains("kde")
        || lower.contains("plasma")
        || lower.contains("hyprland")
        || lower.contains("sway")
        || lower.contains("wlroots")
    {
        WaylandCompositorInfo {
            is_layer_shell_capable: true,
            compositor_label: format!("{} (Wayland)", if desktop_env.trim().is_empty() { "wlroots / KDE" } else { desktop_env.trim() }),
            notice: "当前运行在 Wayland 会话：已启用配置持久化与截屏合成（支持 grim / spectacle 等后端）；若需完整 XComposite 单窗绑定、全局快捷键与低延迟 XShm 缩放，可切换至 X11 会话以获得最佳体验。".to_string(),
        }
    } else {
        WaylandCompositorInfo {
            is_layer_shell_capable: false,
            compositor_label: "Wayland".to_string(),
            notice: "当前运行在 Wayland 会话：由于合成器协议限制，部分全局热键、单窗绑定与悬浮穿透能力受限；推荐切换至 X11 会话以获得 SpotInk 完整原生体验。".to_string(),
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

#[cfg(target_os = "linux")]
pub fn capture_wayland_screenshot_frame() -> Option<crate::engine::gpu_compositor::GpuFrame> {
    use crate::engine::gpu_compositor::{FramePixelFormat, GpuFrame};
    let tmp = std::env::temp_dir().join(format!("spotink-wl-cap-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&tmp);

    let captured = std::process::Command::new("grim")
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

    if !captured || !tmp.exists() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }

    let file = std::fs::File::open(&tmp).ok()?;
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = decoder.read_info().ok()?;
    let buf_size = reader.output_buffer_size()?;
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).ok()?;
    let _ = std::fs::remove_file(&tmp);

    let w = info.width;
    let h = info.height;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..(w as usize * h as usize * 4)].to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(w as usize * h as usize * 4);
            for px in buf[..(w as usize * h as usize * 3)].as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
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
pub fn start_wayland_engine(
    app: tauri::AppHandle,
    shared: std::sync::Arc<crate::state::SharedAppState>,
    info: WaylandCompositorInfo,
) {
    {
        shared.ui.write().platform_notice = Some(info.notice.clone());
    }
    crate::engine::cross_platform::start_wayland_host_loop(app, shared, capture_wayland_screenshot_frame);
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

        let hypr = detect_wayland_compositor_info("Hyprland");
        assert!(hypr.is_layer_shell_capable);
    }
}
