use crate::state::{LensShape, MonitorInfo, SpotlightShape, ZoomCaptureMode, ZoomMode};
#[cfg(target_os = "windows")]
use windows::Foundation::Numerics::Matrix3x2;
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormRect {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

impl NormRect {
    pub fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        Self {
            x1: x1.clamp(0.0, 1.0),
            y1: y1.clamp(0.0, 1.0),
            x2: x2.clamp(0.0, 1.0),
            y2: y2.clamp(0.0, 1.0),
        }
    }

    pub fn min_max(self) -> (f32, f32, f32, f32) {
        (
            self.x1.min(self.x2),
            self.y1.min(self.y2),
            self.x1.max(self.x2),
            self.y1.max(self.y2),
        )
    }
}

/// Monitor-local sub-pixel rectangle (`[0..mon_w, 0..mon_h]`) used for zero-jitter Direct2D zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl FloatRect {
    #[cfg(test)]
    pub fn width(self) -> f32 {
        (self.right - self.left).max(1.0)
    }

    #[cfg(test)]
    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(1.0)
    }

    #[cfg(target_os = "windows")]
    pub fn to_d2d_rect(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.left,
            top: self.top,
            right: self.right,
            bottom: self.bottom,
        }
    }
}

/// Exact floating-point affine mapping between monitor-local 1x desktop coordinates
/// and visual screen coordinates on `OverlayWindow`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomViewTransform {
    pub scale: f32,
    pub src_local_x: f32,
    pub src_local_y: f32,
    pub dst_local_x: f32,
    pub dst_local_y: f32,
}

impl ZoomViewTransform {
    #[cfg(test)]
    pub fn desktop_to_visual(self, dx: f32, dy: f32) -> (f32, f32) {
        (
            self.dst_local_x + (dx - self.src_local_x) * self.scale,
            self.dst_local_y + (dy - self.src_local_y) * self.scale,
        )
    }

    pub fn visual_to_desktop(self, vx: f32, vy: f32) -> (f32, f32) {
        let z = self.scale.max(1.0);
        (
            self.src_local_x + (vx - self.dst_local_x) / z,
            self.src_local_y + (vy - self.dst_local_y) / z,
        )
    }

    #[cfg(target_os = "windows")]
    pub fn to_d2d_matrix(self) -> Matrix3x2 {
        Matrix3x2 {
            M11: self.scale,
            M12: 0.0,
            M21: 0.0,
            M22: self.scale,
            M31: self.dst_local_x - self.src_local_x * self.scale,
            M32: self.dst_local_y - self.src_local_y * self.scale,
        }
    }
}

/// Computes pure `f32` sub-pixel fullscreen zoom transform in monitor-local space `[0..w, 0..h]`.
pub fn fullscreen_transform(mon: &MonitorInfo, effects: &EffectState) -> ZoomViewTransform {
    let scale = effects.current_zoom_factor.max(1.0);
    let mon_w = mon.width.max(1) as f32;
    let mon_h = mon.height.max(1) as f32;

    let src_w = (mon_w / scale).clamp(16.0, mon_w);
    let src_h = (mon_h / scale).clamp(16.0, mon_h);

    let cx = effects.focus_norm.0.clamp(0.0, 1.0) * mon_w;
    let cy = effects.focus_norm.1.clamp(0.0, 1.0) * mon_h;

    let max_left = (mon_w - src_w).max(0.0);
    let max_top = (mon_h - src_h).max(0.0);

    let src_local_x = (cx - src_w * 0.5).clamp(0.0, max_left);
    let src_local_y = (cy - src_h * 0.5).clamp(0.0, max_top);

    ZoomViewTransform {
        scale,
        src_local_x,
        src_local_y,
        dst_local_x: 0.0,
        dst_local_y: 0.0,
    }
}

/// Computes pure `f32` sub-pixel `(dest_rect, src_rect, transform)` in monitor-local `[0..w, 0..h]`.
pub fn lens_transform(
    mon: &MonitorInfo,
    effects: &EffectState,
) -> (FloatRect, FloatRect, ZoomViewTransform) {
    let scale = effects.current_zoom_factor.max(1.0);
    let mon_w = mon.width.max(1) as f32;
    let mon_h = mon.height.max(1) as f32;

    let dest_size = (effects.lens_size * mon.dpi_scale).clamp(80.0, mon_w.min(mon_h));
    let cx = effects.lens_norm.0.clamp(0.0, 1.0) * mon_w;
    let cy = effects.lens_norm.1.clamp(0.0, 1.0) * mon_h;

    let dest_left = (cx - dest_size * 0.5).clamp(0.0, (mon_w - dest_size).max(0.0));
    let dest_top = (cy - dest_size * 0.5).clamp(0.0, (mon_h - dest_size).max(0.0));
    let dest = FloatRect {
        left: dest_left,
        top: dest_top,
        right: dest_left + dest_size,
        bottom: dest_top + dest_size,
    };

    let src_size = (dest_size / scale).clamp(16.0, dest_size);
    let src_left = (cx - src_size * 0.5).clamp(0.0, (mon_w - src_size).max(0.0));
    let src_top = (cy - src_size * 0.5).clamp(0.0, (mon_h - src_size).max(0.0));
    let src = FloatRect {
        left: src_left,
        top: src_top,
        right: src_left + src_size,
        bottom: src_top + src_size,
    };

    let transform = ZoomViewTransform {
        scale,
        src_local_x: src_left,
        src_local_y: src_top,
        dst_local_x: dest_left,
        dst_local_y: dest_top,
    };
    (dest, src, transform)
}

pub fn is_visual_point_in_lens(dest: FloatRect, shape: LensShape, vx: f32, vy: f32) -> bool {
    if vx < dest.left || vx > dest.right || vy < dest.top || vy > dest.bottom {
        return false;
    }
    match shape {
        LensShape::RoundedRect => true,
        LensShape::Circle => {
            let cx = (dest.left + dest.right) * 0.5;
            let cy = (dest.top + dest.bottom) * 0.5;
            let rx = ((dest.right - dest.left) * 0.5).max(1.0);
            let ry = ((dest.bottom - dest.top) * 0.5).max(1.0);
            let nx = (vx - cx) / rx;
            let ny = (vy - cy) / ry;
            nx * nx + ny * ny <= 1.0
        }
    }
}

/// Pure-Rust state and coordinate math for Zoom, Freeze, and Spotlight effects.
pub struct EffectState {
    pub zoom_mode: ZoomMode,
    pub zoom_capture_mode: ZoomCaptureMode,
    pub target_zoom_factor: f32,
    pub current_zoom_factor: f32,
    pub zoom_locked: bool,
    pub lens_size: f32,
    pub lens_shape: LensShape,
    pub freeze_enabled: bool,

    pub spotlight_enabled: bool,
    pub spotlight_shape: SpotlightShape,
    pub spotlight_locked: bool,
    pub spotlight_selecting: bool,
    pub spotlight_radius: f32,
    pub spotlight_opacity: f32,
    pub spotlight_feather: f32,

    pub cursor_norm: (f32, f32),
    pub lens_norm: (f32, f32),
    pub focus_norm: (f32, f32),
    pub fixed_spotlight: Option<NormRect>,
    pub draft_spotlight: Option<NormRect>,
}

impl EffectState {
    pub fn new() -> Self {
        Self {
            zoom_mode: ZoomMode::Off,
            zoom_capture_mode: ZoomCaptureMode::LiveDxgi,
            target_zoom_factor: 2.5,
            current_zoom_factor: 2.5,
            zoom_locked: false,
            lens_size: 380.0,
            lens_shape: LensShape::Circle,
            freeze_enabled: false,

            spotlight_enabled: false,
            spotlight_shape: SpotlightShape::Circle,
            spotlight_locked: false,
            spotlight_selecting: false,
            spotlight_radius: 160.0,
            spotlight_opacity: 0.68,
            spotlight_feather: 48.0,

            cursor_norm: (0.5, 0.5),
            lens_norm: (0.5, 0.5),
            focus_norm: (0.5, 0.5),
            fixed_spotlight: None,
            draft_spotlight: None,
        }
    }

    pub fn is_zoom_animating(&self) -> bool {
        (self.current_zoom_factor - self.target_zoom_factor).abs() > 0.002
            || (!self.zoom_locked
                && self.zoom_mode != ZoomMode::Off
                && (((self.lens_norm.0 - self.cursor_norm.0).abs() > 0.00015
                    || (self.lens_norm.1 - self.cursor_norm.1).abs() > 0.00015)
                    || ((self.focus_norm.0 - self.cursor_norm.0).abs() > 0.00015
                        || (self.focus_norm.1 - self.cursor_norm.1).abs() > 0.00015)))
    }

    pub fn needs_follow_loop(&self) -> bool {
        (!self.zoom_locked && self.zoom_mode != ZoomMode::Off)
            || (self.spotlight_enabled && !self.spotlight_locked && !self.spotlight_selecting)
            || self.is_zoom_animating()
    }

    pub fn needs_wheel_hook(&self) -> bool {
        self.zoom_mode != ZoomMode::Off || self.spotlight_enabled
    }

    /// Advances frame-rate-independent exponential smoothing for VSync-paced zoom & spotlight.
    /// Returns `true` when visual output changed and needs a GPU present.
    pub fn step_animation(
        &mut self,
        cursor_nx: f32,
        cursor_ny: f32,
        dt_secs: f32,
        pause_zoom_follow: bool,
    ) -> bool {
        let cx = cursor_nx.clamp(0.0, 1.0);
        let cy = cursor_ny.clamp(0.0, 1.0);
        let dt = dt_secs.clamp(0.001, 0.05);
        let mut overlay_dirty = false;

        // Ignore sub-pixel resting sensor noise (<0.00025 ~ <0.5px on 2K)
        let cursor_moved = (self.cursor_norm.0 - cx).abs() > 0.00025
            || (self.cursor_norm.1 - cy).abs() > 0.00025;
        if cursor_moved {
            self.cursor_norm = (cx, cy);
            if self.spotlight_enabled && !self.spotlight_locked && !self.spotlight_selecting {
                overlay_dirty = true;
            }
        }

        if !pause_zoom_follow && !self.zoom_locked && self.zoom_mode != ZoomMode::Off {
            let lens_alpha = 1.0 - (-38.0 * dt).exp();
            let dlx = self.cursor_norm.0 - self.lens_norm.0;
            let dly = self.cursor_norm.1 - self.lens_norm.1;
            if dlx.abs() > 0.00015 || dly.abs() > 0.00015 {
                let next_lx = if dlx.abs() < 0.0004 {
                    self.cursor_norm.0
                } else {
                    self.lens_norm.0 + dlx * lens_alpha
                };
                let next_ly = if dly.abs() < 0.0004 {
                    self.cursor_norm.1
                } else {
                    self.lens_norm.1 + dly * lens_alpha
                };
                if (next_lx - self.lens_norm.0).abs() > 1e-6
                    || (next_ly - self.lens_norm.1).abs() > 1e-6
                {
                    self.lens_norm = (next_lx, next_ly);
                    overlay_dirty = true;
                }
            }

            let focus_alpha = 1.0 - (-20.0 * dt).exp();
            let dfx = self.cursor_norm.0 - self.focus_norm.0;
            let dfy = self.cursor_norm.1 - self.focus_norm.1;
            if dfx.abs() > 0.00015 || dfy.abs() > 0.00015 {
                let next_fx = if dfx.abs() < 0.0004 {
                    self.cursor_norm.0
                } else {
                    self.focus_norm.0 + dfx * focus_alpha
                };
                let next_fy = if dfy.abs() < 0.0004 {
                    self.cursor_norm.1
                } else {
                    self.focus_norm.1 + dfy * focus_alpha
                };
                if (next_fx - self.focus_norm.0).abs() > 1e-6
                    || (next_fy - self.focus_norm.1).abs() > 1e-6
                {
                    self.focus_norm = (next_fx, next_fy);
                    overlay_dirty = true;
                }
            }
        }

        let zoom_alpha = 1.0 - (-22.0 * dt).exp();
        let z_diff = self.target_zoom_factor - self.current_zoom_factor;
        if z_diff.abs() > 0.002 {
            self.current_zoom_factor += z_diff * zoom_alpha;
            overlay_dirty = true;
        } else if (self.current_zoom_factor - self.target_zoom_factor).abs() > 1e-4 {
            self.current_zoom_factor = self.target_zoom_factor;
            overlay_dirty = true;
        }

        overlay_dirty
    }

    pub fn step_zoom(&mut self, delta: f32) -> bool {
        let next = (self.target_zoom_factor + delta).clamp(1.25, 6.0);
        if (next - self.target_zoom_factor).abs() > 1e-3 {
            self.target_zoom_factor = next;
            return true;
        }
        false
    }

    pub fn step_lens_size(&mut self, delta: f32) -> bool {
        let next = (self.lens_size + delta).clamp(160.0, 900.0);
        if (next - self.lens_size).abs() > 1e-3 {
            self.lens_size = next;
            return true;
        }
        false
    }

    /// Adjusts zoom factor or spotlight radius on `Ctrl + Wheel` / `Alt + Wheel`.
    pub fn adjust_by_wheel(&mut self, delta_steps: i32) -> bool {
        if delta_steps == 0 {
            return false;
        }
        if self.zoom_mode != ZoomMode::Off {
            return self.step_zoom(delta_steps as f32 * 0.25);
        }
        if self.spotlight_enabled {
            let next = (self.spotlight_radius + delta_steps as f32 * 20.0).clamp(50.0, 520.0);
            if (next - self.spotlight_radius).abs() > 1e-3 {
                self.spotlight_radius = next;
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_mon() -> MonitorInfo {
        MonitorInfo {
            id: 0,
            handle_raw: 0,
            name: "Test".to_string(),
            x: 100,
            y: 50,
            width: 1920,
            height: 1080,
            dpi_scale: 1.5,
            is_primary: true,
        }
    }

    #[test]
    fn fullscreen_transform_clamps_to_monitor_local_bounds() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.target_zoom_factor = 2.0;
        eff.current_zoom_factor = 2.0;

        eff.focus_norm = (0.0, 0.0);
        let top_left = fullscreen_transform(&mon, &eff);
        assert!((top_left.src_local_x - 0.0).abs() < 1e-4);
        assert!((top_left.src_local_y - 0.0).abs() < 1e-4);

        eff.focus_norm = (1.0, 1.0);
        let bottom_right = fullscreen_transform(&mon, &eff);
        assert!((bottom_right.src_local_x - 960.0).abs() < 1e-4);
        assert!((bottom_right.src_local_y - 540.0).abs() < 1e-4);
    }

    #[test]
    fn local_lens_rects_respect_dpi_and_zoom_ratio() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.target_zoom_factor = 3.0;
        eff.current_zoom_factor = 3.0;
        eff.lens_size = 200.0;
        eff.lens_norm = (0.5, 0.5);

        let (dest, src, _) = lens_transform(&mon, &eff);
        assert!((dest.width() - 300.0).abs() < 1e-4); // 200 * 1.5
        assert!((dest.height() - 300.0).abs() < 1e-4);
        assert!((src.width() - 100.0).abs() < 1e-4); // 300 / 3.0
        assert!((src.height() - 100.0).abs() < 1e-4);
    }

    #[test]
    fn subpixel_panning_preserves_center_lockstep_without_integer_staircase() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_size = 380.0;
        eff.current_zoom_factor = 4.0;
        eff.target_zoom_factor = 4.0;

        // Tiny sub-pixel move: 0.25 desktop px at 1920px wide
        let nx_a = 0.5;
        let nx_b = 0.5 + 0.25 / 1920.0;
        eff.lens_norm = (nx_a, 0.5);
        let (_, src_a, t_a) = lens_transform(&mon, &eff);

        eff.lens_norm = (nx_b, 0.5);
        let (_, src_b, t_b) = lens_transform(&mon, &eff);

        // Source rect shifts smoothly by exact sub-pixel fraction (0.25px), not quantized to 0 or 1
        let src_delta = src_b.left - src_a.left;
        assert!((src_delta - 0.25).abs() < 1e-3);

        // Focus desktop point stays locked to center of lens visually
        let focus_dx = nx_b * mon.width as f32;
        let focus_dy = 0.5 * mon.height as f32;
        let (vx_a, _) = t_a.desktop_to_visual(nx_a * mon.width as f32, focus_dy);
        let (vx_b, _) = t_b.desktop_to_visual(focus_dx, focus_dy);
        assert!((vx_b - vx_a - 0.25).abs() < 1e-3);
    }

    #[test]
    fn wheel_adjusts_zoom_and_spotlight_within_bounds() {
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        assert!(eff.adjust_by_wheel(2));
        assert!((eff.target_zoom_factor - 3.0).abs() < 1e-4);
        assert!(eff.adjust_by_wheel(-100));
        assert!((eff.target_zoom_factor - 1.25).abs() < 1e-4);

        eff.zoom_mode = ZoomMode::Off;
        eff.spotlight_enabled = true;
        assert!(eff.adjust_by_wheel(2));
        assert!((eff.spotlight_radius - 200.0).abs() < 1e-4);

        assert!(eff.step_lens_size(120.0));
        assert!((eff.lens_size - 500.0).abs() < 1e-4);
        assert!(eff.step_lens_size(9999.0));
        assert!((eff.lens_size - 900.0).abs() < 1e-4);
        assert!(eff.step_lens_size(-9999.0));
        assert!((eff.lens_size - 160.0).abs() < 1e-4);
    }

    #[test]
    fn smooth_animation_converges_to_cursor_and_target_zoom() {
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::Fullscreen;
        eff.target_zoom_factor = 4.0;
        eff.current_zoom_factor = 2.0;

        for _ in 0..60 {
            eff.step_animation(0.8, 0.2, 1.0 / 60.0, false);
        }
        assert!((eff.focus_norm.0 - 0.8).abs() < 0.005);
        assert!((eff.focus_norm.1 - 0.2).abs() < 0.005);
        assert!((eff.lens_norm.0 - 0.8).abs() < 0.005);
        assert!((eff.current_zoom_factor - 4.0).abs() < 0.005);
    }

    #[test]
    fn locked_zoom_holds_position_during_drawing_while_allowing_ratio_change() {
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_norm = (0.3, 0.4);
        eff.focus_norm = (0.3, 0.4);
        eff.target_zoom_factor = 3.5;

        for _ in 0..60 {
            eff.step_animation(0.9, 0.9, 1.0 / 60.0, true);
        }
        // Magnifier position remains pinned so strokes stay aligned
        assert!((eff.lens_norm.0 - 0.3).abs() < 1e-4);
        assert!((eff.lens_norm.1 - 0.4).abs() < 1e-4);
        assert!((eff.focus_norm.0 - 0.3).abs() < 1e-4);
        // Zoom factor still converges smoothly
        assert!((eff.current_zoom_factor - 3.5).abs() < 0.005);
    }

    #[test]
    fn locked_static_zoom_emits_no_dirty_redraws() {
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::Fullscreen;
        eff.zoom_locked = true;
        eff.spotlight_enabled = false;
        eff.current_zoom_factor = eff.target_zoom_factor;

        let dirty = eff.step_animation(0.7, 0.3, 1.0 / 60.0, true);
        assert!(!dirty);
        assert!(!eff.needs_follow_loop());
    }

    #[test]
    fn zoom_view_transform_round_trips_for_fullscreen_and_local_lens() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.target_zoom_factor = 3.25;
        eff.current_zoom_factor = 3.25;
        eff.focus_norm = (0.37, 0.61);
        eff.lens_norm = (0.42, 0.53);
        eff.lens_size = 280.0;

        let fs = fullscreen_transform(&mon, &eff);
        let (dx, dy) = fs.visual_to_desktop(840.5, 420.25);
        let (vx, vy) = fs.desktop_to_visual(dx, dy);
        assert!((vx - 840.5).abs() < 1e-3);
        assert!((vy - 420.25).abs() < 1e-3);

        let (dest, _src, lt) = lens_transform(&mon, &eff);
        let center_vx = (dest.left + dest.right) * 0.5;
        let center_vy = (dest.top + dest.bottom) * 0.5;
        assert!(is_visual_point_in_lens(
            dest,
            LensShape::Circle,
            center_vx,
            center_vy
        ));
        let (ldx, ldy) = lt.visual_to_desktop(center_vx + 18.0, center_vy - 12.0);
        let (lvx, lvy) = lt.desktop_to_visual(ldx, ldy);
        assert!((lvx - (center_vx + 18.0)).abs() < 1e-3);
        assert!((lvy - (center_vy - 12.0)).abs() < 1e-3);
    }
}
