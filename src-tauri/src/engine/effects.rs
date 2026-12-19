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
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn width(self) -> f32 {
        (self.right - self.left).max(1.0)
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub enum LensHitZone {
    None,
    Interior,
    MoveGrip,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    CircleRim,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
impl LensHitZone {
    pub fn is_resize(self) -> bool {
        matches!(
            self,
            LensHitZone::Left
                | LensHitZone::Right
                | LensHitZone::Top
                | LensHitZone::Bottom
                | LensHitZone::TopLeft
                | LensHitZone::TopRight
                | LensHitZone::BottomLeft
                | LensHitZone::BottomRight
                | LensHitZone::CircleRim
        )
    }

    pub fn is_border_or_grip(self) -> bool {
        self == LensHitZone::MoveGrip || self.is_resize()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AnimationStepResult {
    pub dirty: bool,
    pub zoom_closed: bool,
}

/// Whether a single follow axis still needs smoothing toward `cursor`, including
/// the stricter convergence requirement at exact monitor boundaries (0.0 / 1.0).
fn is_follow_axis_animating(lens: f32, cursor: f32) -> bool {
    let diff = (lens - cursor).abs();
    diff > 0.00015 || ((cursor == 0.0 || cursor == 1.0) && diff > 1e-6)
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// Computes the unscaled target `(dest_w, dest_h)` in monitor-local pixels for `lens_shape`.
fn lens_target_pixel_dims(mon: &MonitorInfo, effects: &EffectState) -> (f32, f32) {
    let mon_w = mon.width.max(1) as f32;
    let mon_h = mon.height.max(1) as f32;
    let dpi = mon.dpi_scale.max(0.5);
    match effects.lens_shape {
        LensShape::Circle => {
            let s = (effects.lens_size * dpi).clamp(80.0, mon_w.min(mon_h));
            (s, s)
        }
        LensShape::RoundedRect => {
            let w = (effects.lens_width * dpi).clamp(80.0, mon_w);
            let h = (effects.lens_height * dpi).clamp(80.0, mon_h);
            (w, h)
        }
    }
}

/// Computes unscaled interactive bounds (`[0..mon_w, 0..mon_h]`) used for hit-testing and
/// positioning the native interaction proxy without fighting the entrance/exit scale animation.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn lens_base_rect(mon: &MonitorInfo, effects: &EffectState) -> FloatRect {
    let mon_w = mon.width.max(1) as f32;
    let mon_h = mon.height.max(1) as f32;
    let (dest_w, dest_h) = lens_target_pixel_dims(mon, effects);
    let cx = effects.lens_norm.0.clamp(0.0, 1.0) * mon_w;
    let cy = effects.lens_norm.1.clamp(0.0, 1.0) * mon_h;
    let left = (cx - dest_w * 0.5).clamp(0.0, (mon_w - dest_w).max(0.0));
    let top = (cy - dest_h * 0.5).clamp(0.0, (mon_h - dest_h).max(0.0));
    FloatRect {
        left,
        top,
        right: left + dest_w,
        bottom: top + dest_h,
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

    let (base_w, base_h) = lens_target_pixel_dims(mon, effects);
    let open_scale = if effects.zoom_mode == ZoomMode::LocalLens {
        0.90 + 0.10 * ease_out_cubic(effects.zoom_open_progress)
    } else {
        1.0
    };
    let dest_w = (base_w * open_scale).clamp(48.0, mon_w);
    let dest_h = (base_h * open_scale).clamp(48.0, mon_h);

    let cx = effects.lens_norm.0.clamp(0.0, 1.0) * mon_w;
    let cy = effects.lens_norm.1.clamp(0.0, 1.0) * mon_h;

    let dest_left = (cx - dest_w * 0.5).clamp(0.0, (mon_w - dest_w).max(0.0));
    let dest_top = (cy - dest_h * 0.5).clamp(0.0, (mon_h - dest_h).max(0.0));
    let dest = FloatRect {
        left: dest_left,
        top: dest_top,
        right: dest_left + dest_w,
        bottom: dest_top + dest_h,
    };

    // Cursor-anchored source mapping: keeps `desktop_to_visual(cx, cy) == (cx, cy)`
    // everywhere, including when the viewport is pinned against a monitor edge.
    let src_w = (dest_w / scale).clamp(16.0, mon_w);
    let src_h = (dest_h / scale).clamp(16.0, mon_h);
    let src_left = (cx - (cx - dest_left) / scale).clamp(0.0, (mon_w - src_w).max(0.0));
    let src_top = (cy - (cy - dest_top) / scale).clamp(0.0, (mon_h - src_h).max(0.0));
    let src = FloatRect {
        left: src_left,
        top: src_top,
        right: src_left + src_w,
        bottom: src_top + src_h,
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

/// Maps a monitor-local pixel coordinate in `[origin, origin + extent - 1.0]`
/// to normalized `[0.0, 1.0]`, so the rightmost/bottommost pixel reaches `1.0`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn normalize_cursor_pixel(coord: f32, origin: f32, extent: f32) -> f32 {
    if extent > 1.0 {
        ((coord - origin) / (extent - 1.0)).clamp(0.0, 1.0)
    } else {
        0.5
    }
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

/// Hit-tests `(vx, vy)` in monitor-local coordinates against the floating magnifier viewport.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn hit_test_lens(
    dest: FloatRect,
    shape: LensShape,
    dpi_scale: f32,
    vx: f32,
    vy: f32,
) -> LensHitZone {
    let dpi = dpi_scale.max(0.5);
    let ring = 8.0 * dpi;

    match shape {
        LensShape::Circle => {
            let cx = (dest.left + dest.right) * 0.5;
            let cy = (dest.top + dest.bottom) * 0.5;
            let r = ((dest.right - dest.left) * 0.5).max(1.0);
            let dist = (vx - cx).hypot(vy - cy);
            let grip_half_w = (26.0 * dpi).min(r * 0.45);
            let grip_y = dest.top + 10.0 * dpi;
            if (vx - cx).abs() <= grip_half_w && (vy - grip_y).abs() <= 8.0 * dpi && dist <= r {
                return LensHitZone::MoveGrip;
            }
            if (dist - r).abs() <= ring {
                LensHitZone::CircleRim
            } else if dist < r {
                LensHitZone::Interior
            } else {
                LensHitZone::None
            }
        }
        LensShape::RoundedRect => {
            if vx < dest.left - ring
                || vx > dest.right + ring
                || vy < dest.top - ring
                || vy > dest.bottom + ring
            {
                return LensHitZone::None;
            }

            let cx = (dest.left + dest.right) * 0.5;
            let grip_half_w = (28.0 * dpi).min((dest.right - dest.left) * 0.3);
            if (vx - cx).abs() <= grip_half_w
                && vy >= dest.top - 3.0 * dpi
                && vy <= dest.top + 15.0 * dpi
            {
                return LensHitZone::MoveGrip;
            }

            let near_l = (vx - dest.left).abs() <= ring;
            let near_r = (vx - dest.right).abs() <= ring;
            let near_t = (vy - dest.top).abs() <= ring;
            let near_b = (vy - dest.bottom).abs() <= ring;

            if near_l && near_t {
                LensHitZone::TopLeft
            } else if near_r && near_t {
                LensHitZone::TopRight
            } else if near_l && near_b {
                LensHitZone::BottomLeft
            } else if near_r && near_b {
                LensHitZone::BottomRight
            } else if near_l {
                LensHitZone::Left
            } else if near_r {
                LensHitZone::Right
            } else if near_t {
                LensHitZone::Top
            } else if near_b {
                LensHitZone::Bottom
            } else if vx >= dest.left && vx <= dest.right && vy >= dest.top && vy <= dest.bottom {
                LensHitZone::Interior
            } else {
                LensHitZone::None
            }
        }
    }
}

/// Applies a move or resize drag delta (in monitor-local pixels) from initial lens state,
/// keeping the opposite edge anchored during resize and clamping cleanly inside monitor bounds.
/// Returns `(next_lens_norm, next_width, next_height, next_size)`.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn apply_lens_drag(
    start_norm: (f32, f32),
    start_w: f32,
    start_h: f32,
    start_size: f32,
    shape: LensShape,
    zone: LensHitZone,
    start_px: (f32, f32),
    cur_px: (f32, f32),
    mon: &MonitorInfo,
) -> ((f32, f32), f32, f32, f32) {
    let mon_w = mon.width.max(1) as f32;
    let mon_h = mon.height.max(1) as f32;
    let dpi = mon.dpi_scale.max(0.5);
    let dx = cur_px.0 - start_px.0;
    let dy = cur_px.1 - start_px.1;

    match shape {
        LensShape::Circle => {
            let diam_px = (start_size * dpi).clamp(80.0, mon_w.min(mon_h));
            let focus_x0 = start_norm.0.clamp(0.0, 1.0) * mon_w;
            let focus_y0 = start_norm.1.clamp(0.0, 1.0) * mon_h;

            if zone == LensHitZone::CircleRim {
                // Measure rim drag against the visual clamped circle center so an
                // edge-pinned lens still tracks the visible rim accurately.
                let half = diam_px * 0.5;
                let vis_cx0 = focus_x0.clamp(half, (mon_w - half).max(half));
                let vis_cy0 = focus_y0.clamp(half, (mon_h - half).max(half));
                let start_r = (start_px.0 - vis_cx0).hypot(start_px.1 - vis_cy0);
                let cur_r = (cur_px.0 - vis_cx0).hypot(cur_px.1 - vis_cy0);
                let delta_diam = (cur_r - start_r) * 2.0 / dpi;
                let max_logical = (mon_w.min(mon_h) / dpi).clamp(160.0, 900.0);
                let next_size = (start_size + delta_diam).clamp(160.0, max_logical);
                // Preserve the edge-pinned focus instead of snapping it inward.
                return (
                    (start_norm.0.clamp(0.0, 1.0), start_norm.1.clamp(0.0, 1.0)),
                    start_w,
                    start_h,
                    next_size,
                );
            }

            // Move drag: keep focus unclamped by lens half-size so over-drag pans
            // smoothly all the way to monitor edges (0.0 / 1.0).
            let cx = (focus_x0 + dx).clamp(0.0, mon_w);
            let cy = (focus_y0 + dy).clamp(0.0, mon_h);
            ((cx / mon_w, cy / mon_h), start_w, start_h, start_size)
        }
        LensShape::RoundedRect => {
            let w_px = (start_w * dpi).clamp(80.0, mon_w);
            let h_px = (start_h * dpi).clamp(80.0, mon_h);
            let cx0 = start_norm.0.clamp(0.0, 1.0) * mon_w;
            let cy0 = start_norm.1.clamp(0.0, 1.0) * mon_h;

            if matches!(zone, LensHitZone::Interior | LensHitZone::MoveGrip) {
                let cx = (cx0 + dx).clamp(0.0, mon_w);
                let cy = (cy0 + dy).clamp(0.0, mon_h);
                return ((cx / mon_w, cy / mon_h), start_w, start_h, start_size);
            }

            let left0 = (cx0 - w_px * 0.5).clamp(0.0, (mon_w - w_px).max(0.0));
            let top0 = (cy0 - h_px * 0.5).clamp(0.0, (mon_h - h_px).max(0.0));
            let right0 = left0 + w_px;
            let bottom0 = top0 + h_px;
            let mut left = left0;
            let mut top = top0;
            let mut right = right0;
            let mut bottom = bottom0;

            let min_w_px = (160.0 * dpi).min(mon_w);
            let min_h_px = (140.0 * dpi).min(mon_h);
            let max_w_px = (1200.0 * dpi).min(mon_w);
            let max_h_px = (900.0 * dpi).min(mon_h);

            if matches!(
                zone,
                LensHitZone::Left | LensHitZone::TopLeft | LensHitZone::BottomLeft
            ) {
                left = (left + dx)
                    .clamp((right - max_w_px).max(0.0), (right - min_w_px).max(0.0));
            }
            if matches!(
                zone,
                LensHitZone::Right | LensHitZone::TopRight | LensHitZone::BottomRight
            ) {
                right = (right + dx)
                    .clamp((left + min_w_px).min(mon_w), (left + max_w_px).min(mon_w));
            }
            if matches!(
                zone,
                LensHitZone::Top | LensHitZone::TopLeft | LensHitZone::TopRight
            ) {
                top = (top + dy)
                    .clamp((bottom - max_h_px).max(0.0), (bottom - min_h_px).max(0.0));
            }
            if matches!(
                zone,
                LensHitZone::Bottom | LensHitZone::BottomLeft | LensHitZone::BottomRight
            ) {
                bottom = (bottom + dy)
                    .clamp((top + min_h_px).min(mon_h), (top + max_h_px).min(mon_h));
            }

            let next_w = ((right - left) / dpi).clamp(160.0, 1200.0);
            let next_h = ((bottom - top) / dpi).clamp(140.0, 900.0);
            let new_w_px = (next_w * dpi).clamp(80.0, mon_w);
            let new_h_px = (next_h * dpi).clamp(80.0, mon_h);

            let was_left_pinned = left0 <= 0.5 && cx0 < (left0 + right0) * 0.5;
            let was_right_pinned = right0 >= mon_w - 0.5 && cx0 > (left0 + right0) * 0.5;
            let cx = if was_left_pinned && left <= 0.5 {
                cx0.clamp(0.0, (new_w_px * 0.5).min(mon_w))
            } else if was_right_pinned && right >= mon_w - 0.5 {
                cx0.clamp((mon_w - new_w_px * 0.5).max(0.0), mon_w)
            } else {
                (left + right) * 0.5
            };

            let was_top_pinned = top0 <= 0.5 && cy0 < (top0 + bottom0) * 0.5;
            let was_bottom_pinned = bottom0 >= mon_h - 0.5 && cy0 > (top0 + bottom0) * 0.5;
            let cy = if was_top_pinned && top <= 0.5 {
                cy0.clamp(0.0, (new_h_px * 0.5).min(mon_h))
            } else if was_bottom_pinned && bottom >= mon_h - 0.5 {
                cy0.clamp((mon_h - new_h_px * 0.5).max(0.0), mon_h)
            } else {
                (top + bottom) * 0.5
            };

            ((cx / mon_w, cy / mon_h), next_w, next_h, start_size)
        }
    }
}

/// Computes proportional `[min, max]` client dimensions preserving the source aspect ratio.
/// Shared across Windows and macOS live-output windows.
pub fn compute_adapted_live_output_size(
    src_w: u32,
    src_h: u32,
    max_cw: u32,
    max_ch: u32,
    min_cw: u32,
    min_ch: u32,
) -> (u32, u32) {
    let sw = src_w.max(1) as f32;
    let sh = src_h.max(1) as f32;
    let max_w = max_cw.max(1) as f32;
    let max_h = max_ch.max(1) as f32;
    let min_w = (min_cw.max(1) as f32).min(max_w);
    let min_h = (min_ch.max(1) as f32).min(max_h);

    let down_scale = (max_w / sw).min(max_h / sh).min(1.0);
    let mut cw = sw * down_scale;
    let mut ch = sh * down_scale;

    if cw < min_w || ch < min_h {
        let want_up = (min_w / cw.max(1.0)).max(min_h / ch.max(1.0));
        let max_up = (max_w / cw.max(1.0)).min(max_h / ch.max(1.0)).max(1.0);
        let up = want_up.min(max_up);
        cw *= up;
        ch *= up;
    }

    let out_w = (cw.round() as u32)
        .clamp(min_w as u32, max_w as u32)
        .max(1);
    let out_h = (ch.round() as u32)
        .clamp(min_h as u32, max_h as u32)
        .max(1);
    (out_w, out_h)
}

/// Pure-Rust state and coordinate math for Zoom, Freeze, and Spotlight effects.
pub struct EffectState {
    pub zoom_mode: ZoomMode,
    pub zoom_capture_mode: ZoomCaptureMode,
    pub target_zoom_factor: f32,
    pub current_zoom_factor: f32,
    pub zoom_locked: bool,
    pub lens_size: f32,
    pub lens_width: f32,
    pub lens_height: f32,
    pub lens_shape: LensShape,
    pub zoom_open_progress: f32,
    pub zoom_closing: bool,
    pub zoom_badge_ttl: f32,
    pub lens_hovered: bool,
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
            lens_width: 480.0,
            lens_height: 320.0,
            lens_shape: LensShape::RoundedRect,
            zoom_open_progress: 1.0,
            zoom_closing: false,
            zoom_badge_ttl: 0.0,
            lens_hovered: false,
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
            fixed_spotlight: None,
            draft_spotlight: None,
        }
    }

    pub fn open_zoom(&mut self, cursor_norm: (f32, f32)) {
        let cx = cursor_norm.0.clamp(0.0, 1.0);
        let cy = cursor_norm.1.clamp(0.0, 1.0);
        self.zoom_mode = ZoomMode::LocalLens;
        self.zoom_closing = false;
        self.zoom_locked = false;
        self.cursor_norm = (cx, cy);
        self.lens_norm = (cx, cy);
        self.zoom_open_progress = 0.0;
        self.current_zoom_factor = 1.0;
        self.zoom_badge_ttl = 1.5;
        self.lens_hovered = false;
    }

    pub fn request_close_zoom(&mut self) {
        if self.zoom_mode == ZoomMode::LocalLens && !self.zoom_closing {
            self.zoom_closing = true;
            self.zoom_badge_ttl = 0.0;
            self.lens_hovered = false;
        }
    }

    pub fn pulse_zoom_badge(&mut self) {
        if self.zoom_mode == ZoomMode::LocalLens && !self.zoom_closing {
            self.zoom_badge_ttl = self.zoom_badge_ttl.max(1.35);
        }
    }

    pub fn is_zoom_animating(&self) -> bool {
        if self.zoom_mode == ZoomMode::Off {
            return false;
        }
        let target_factor = if self.zoom_closing {
            1.0
        } else {
            self.target_zoom_factor
        };
        let target_open = if self.zoom_closing { 0.0 } else { 1.0 };
        self.zoom_closing
            || (self.zoom_open_progress - target_open).abs() > 0.003
            || (self.current_zoom_factor - target_factor).abs() > 0.003
            || self.zoom_badge_ttl > 0.0
            || (!self.zoom_locked
                && (is_follow_axis_animating(self.lens_norm.0, self.cursor_norm.0)
                    || is_follow_axis_animating(self.lens_norm.1, self.cursor_norm.1)))
    }

    pub fn needs_follow_loop(&self) -> bool {
        (!self.zoom_locked && self.zoom_mode != ZoomMode::Off && !self.zoom_closing)
            || (self.spotlight_enabled && !self.spotlight_locked && !self.spotlight_selecting)
            || self.is_zoom_animating()
    }

    pub fn needs_wheel_hook(&self) -> bool {
        (self.zoom_mode != ZoomMode::Off && !self.zoom_closing) || self.spotlight_enabled
    }

    /// Advances frame-rate-independent exponential smoothing for VSync-paced zoom & spotlight.
    pub fn step_animation(
        &mut self,
        cursor_nx: f32,
        cursor_ny: f32,
        dt_secs: f32,
        pause_zoom_follow: bool,
    ) -> AnimationStepResult {
        let cx = cursor_nx.clamp(0.0, 1.0);
        let cy = cursor_ny.clamp(0.0, 1.0);
        let dt = dt_secs.clamp(0.001, 0.05);
        let mut overlay_dirty = false;
        let mut zoom_closed = false;

        // Ignore sub-pixel resting sensor noise (<0.00025 ~ <0.5px on 2K),
        // but always register exact monitor-boundary targets so the edge is reachable.
        let cursor_moved = (self.cursor_norm.0 - cx).abs() > 0.00025
            || (self.cursor_norm.1 - cy).abs() > 0.00025
            || ((cx == 0.0 || cx == 1.0) && self.cursor_norm.0 != cx)
            || ((cy == 0.0 || cy == 1.0) && self.cursor_norm.1 != cy);
        if cursor_moved {
            self.cursor_norm = (cx, cy);
            if self.spotlight_enabled && !self.spotlight_locked && !self.spotlight_selecting {
                overlay_dirty = true;
            }
        }

        if self.zoom_mode == ZoomMode::LocalLens {
            if !pause_zoom_follow && !self.zoom_locked && !self.zoom_closing {
                let lens_alpha = 1.0 - (-38.0 * dt).exp();
                let dlx = self.cursor_norm.0 - self.lens_norm.0;
                let dly = self.cursor_norm.1 - self.lens_norm.1;
                let x_animating = is_follow_axis_animating(self.lens_norm.0, self.cursor_norm.0);
                let y_animating = is_follow_axis_animating(self.lens_norm.1, self.cursor_norm.1);
                if x_animating || y_animating {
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
            }

            if self.zoom_closing {
                let close_alpha = 1.0 - (-24.0 * dt).exp();
                self.zoom_open_progress += (0.0 - self.zoom_open_progress) * close_alpha;
                self.current_zoom_factor += (1.0 - self.current_zoom_factor) * close_alpha;
                overlay_dirty = true;

                if self.zoom_open_progress <= 0.025 && (self.current_zoom_factor - 1.0).abs() <= 0.03
                {
                    self.zoom_mode = ZoomMode::Off;
                    self.zoom_closing = false;
                    self.zoom_open_progress = 1.0;
                    self.current_zoom_factor = self.target_zoom_factor;
                    self.zoom_badge_ttl = 0.0;
                    zoom_closed = true;
                }
            } else {
                if self.zoom_open_progress < 1.0 {
                    let open_alpha = 1.0 - (-20.0 * dt).exp();
                    self.zoom_open_progress += (1.0 - self.zoom_open_progress) * open_alpha;
                    if (1.0 - self.zoom_open_progress) <= 0.004 {
                        self.zoom_open_progress = 1.0;
                    }
                    overlay_dirty = true;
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

                if self.zoom_badge_ttl > 0.0 {
                    let prev = self.zoom_badge_ttl;
                    self.zoom_badge_ttl = (prev - dt).max(0.0);
                    if self.zoom_badge_ttl < 0.001 {
                        self.zoom_badge_ttl = 0.0;
                    }
                    if prev <= 0.40 || self.zoom_badge_ttl <= 0.38 {
                        overlay_dirty = true;
                    }
                }
            }
        }

        AnimationStepResult {
            dirty: overlay_dirty,
            zoom_closed,
        }
    }

    pub fn step_zoom(&mut self, delta: f32) -> bool {
        let next = (self.target_zoom_factor + delta).clamp(1.25, 6.0);
        if (next - self.target_zoom_factor).abs() > 1e-3 {
            self.target_zoom_factor = next;
            self.pulse_zoom_badge();
            return true;
        }
        false
    }

    pub fn step_lens_size(&mut self, delta: f32) -> bool {
        match self.lens_shape {
            LensShape::Circle => {
                let next = (self.lens_size + delta).clamp(160.0, 900.0);
                if (next - self.lens_size).abs() > 1e-3 {
                    self.lens_size = next;
                    return true;
                }
                false
            }
            LensShape::RoundedRect => {
                let next_w = (self.lens_width + delta * 1.25).clamp(160.0, 1200.0);
                let next_h = (self.lens_height + delta * 0.85).clamp(140.0, 900.0);
                let changed = (next_w - self.lens_width).abs() > 1e-3
                    || (next_h - self.lens_height).abs() > 1e-3;
                if changed {
                    self.lens_width = next_w;
                    self.lens_height = next_h;
                }
                changed
            }
        }
    }

    /// Adjusts zoom factor or spotlight radius on `Ctrl + Wheel` / `Alt + Wheel`.
    pub fn adjust_by_wheel(&mut self, delta_steps: i32) -> bool {
        if delta_steps == 0 {
            return false;
        }
        if self.zoom_mode == ZoomMode::LocalLens && !self.zoom_closing {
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
    fn local_lens_rects_respect_dpi_and_free_aspect_ratio() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.target_zoom_factor = 3.0;
        eff.current_zoom_factor = 3.0;
        eff.lens_norm = (0.5, 0.5);

        eff.lens_shape = LensShape::Circle;
        eff.lens_size = 200.0;
        let (dest_c, src_c, _) = lens_transform(&mon, &eff);
        assert!((dest_c.width() - 300.0).abs() < 1e-4); // 200 * 1.5
        assert!((dest_c.height() - 300.0).abs() < 1e-4);
        assert!((src_c.width() - 100.0).abs() < 1e-4); // 300 / 3.0

        eff.lens_shape = LensShape::RoundedRect;
        eff.lens_width = 400.0;
        eff.lens_height = 240.0;
        let (dest_r, src_r, _) = lens_transform(&mon, &eff);
        assert!((dest_r.width() - 600.0).abs() < 1e-4);
        assert!((dest_r.height() - 360.0).abs() < 1e-4);
        assert!((src_r.width() - 200.0).abs() < 1e-4);
        assert!((src_r.height() - 120.0).abs() < 1e-4);
    }

    #[test]
    fn subpixel_panning_preserves_center_lockstep_without_integer_staircase() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::Circle;
        eff.lens_size = 380.0;
        eff.current_zoom_factor = 4.0;
        eff.target_zoom_factor = 4.0;

        let nx_a = 0.5;
        let nx_b = 0.5 + 0.25 / 1920.0;
        eff.lens_norm = (nx_a, 0.5);
        let (_, src_a, t_a) = lens_transform(&mon, &eff);

        eff.lens_norm = (nx_b, 0.5);
        let (_, src_b, t_b) = lens_transform(&mon, &eff);

        let src_delta = src_b.left - src_a.left;
        assert!((src_delta - 0.25).abs() < 1e-3);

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

        eff.lens_shape = LensShape::Circle;
        assert!(eff.step_lens_size(120.0));
        assert!((eff.lens_size - 500.0).abs() < 1e-4);
        assert!(eff.step_lens_size(9999.0));
        assert!((eff.lens_size - 900.0).abs() < 1e-4);
        assert!(eff.step_lens_size(-9999.0));
        assert!((eff.lens_size - 160.0).abs() < 1e-4);
    }

    #[test]
    fn open_and_close_zoom_animations_converge_smoothly() {
        let mut eff = EffectState::new();
        eff.target_zoom_factor = 3.0;
        eff.open_zoom((0.4, 0.6));
        assert_eq!(eff.zoom_mode, ZoomMode::LocalLens);
        assert!(!eff.zoom_locked);
        assert!((eff.current_zoom_factor - 1.0).abs() < 1e-4);
        assert!((eff.zoom_open_progress - 0.0).abs() < 1e-4);

        for _ in 0..90 {
            eff.step_animation(0.4, 0.6, 1.0 / 60.0, false);
        }
        assert!((eff.zoom_open_progress - 1.0).abs() < 0.01);
        assert!((eff.current_zoom_factor - 3.0).abs() < 0.01);
        assert_eq!(eff.zoom_badge_ttl, 0.0);
        assert!(!eff.is_zoom_animating());

        eff.request_close_zoom();
        assert!(eff.zoom_closing);
        let mut closed = false;
        for _ in 0..90 {
            if eff.step_animation(0.4, 0.6, 1.0 / 60.0, false).zoom_closed {
                closed = true;
                break;
            }
        }
        assert!(closed);
        assert_eq!(eff.zoom_mode, ZoomMode::Off);
        assert!(!eff.zoom_closing);
    }

    #[test]
    fn hit_test_and_drag_anchor_opposite_edges() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::RoundedRect;
        eff.lens_norm = (0.5, 0.5);
        eff.lens_width = 400.0;
        eff.lens_height = 200.0;

        let base = lens_base_rect(&mon, &eff);
        assert_eq!(
            hit_test_lens(base, LensShape::RoundedRect, mon.dpi_scale, (base.left + base.right) * 0.5, base.top + 4.0),
            LensHitZone::MoveGrip
        );
        assert_eq!(
            hit_test_lens(base, LensShape::RoundedRect, mon.dpi_scale, base.right, base.bottom),
            LensHitZone::BottomRight
        );
        assert_eq!(
            hit_test_lens(base, LensShape::RoundedRect, mon.dpi_scale, (base.left + base.right) * 0.5, (base.top + base.bottom) * 0.5),
            LensHitZone::Interior
        );

        let (next_norm, next_w, next_h, _) = apply_lens_drag(
            eff.lens_norm,
            eff.lens_width,
            eff.lens_height,
            eff.lens_size,
            LensShape::RoundedRect,
            LensHitZone::BottomRight,
            (base.right, base.bottom),
            (base.right + 60.0, base.bottom + 30.0),
            &mon,
        );
        assert!((next_w - 440.0).abs() < 1e-2);
        assert!((next_h - 220.0).abs() < 1e-2);
        // Top-left corner stays anchored at base.left, base.top
        eff.lens_norm = next_norm;
        eff.lens_width = next_w;
        eff.lens_height = next_h;
        let updated = lens_base_rect(&mon, &eff);
        assert!((updated.left - base.left).abs() < 0.5);
        assert!((updated.top - base.top).abs() < 0.5);
    }

    #[test]
    fn locked_static_zoom_emits_no_dirty_redraws() {
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.zoom_locked = true;
        eff.spotlight_enabled = false;
        eff.current_zoom_factor = eff.target_zoom_factor;
        eff.zoom_open_progress = 1.0;
        eff.zoom_badge_ttl = 0.0;

        let res = eff.step_animation(0.7, 0.3, 1.0 / 60.0, true);
        assert!(!res.dirty);
        assert!(!res.zoom_closed);
        assert!(!eff.needs_follow_loop());
    }

    #[test]
    fn zoom_view_transform_round_trips_for_local_lens() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.target_zoom_factor = 3.25;
        eff.current_zoom_factor = 3.25;
        eff.lens_norm = (0.42, 0.53);
        eff.lens_shape = LensShape::Circle;
        eff.lens_size = 280.0;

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

    #[test]
    fn normalize_cursor_pixel_maps_pixel_range_to_unit_interval() {
        let origin = 100.0;
        let extent = 1920.0;
        assert_eq!(normalize_cursor_pixel(origin, origin, extent), 0.0);
        assert!((normalize_cursor_pixel(origin + extent - 1.0, origin, extent) - 1.0).abs() < 1e-6);
        assert_eq!(normalize_cursor_pixel(origin - 50.0, origin, extent), 0.0);
        assert_eq!(normalize_cursor_pixel(origin + extent + 50.0, origin, extent), 1.0);
        assert!((normalize_cursor_pixel(origin + (extent - 1.0) * 0.5, origin, extent) - 0.5).abs() < 1e-6);
        assert_eq!(normalize_cursor_pixel(origin, origin, 1.0), 0.5);
        assert_eq!(normalize_cursor_pixel(origin, origin, 0.0), 0.5);
    }

    #[test]
    fn lens_edges_reach_exact_desktop_bounds_and_keep_cursor_lockstep() {
        let mon = test_mon();
        let mon_w = mon.width as f32;
        let mon_h = mon.height as f32;
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::RoundedRect;
        eff.lens_width = 480.0;
        eff.lens_height = 320.0;
        eff.current_zoom_factor = 2.5;
        eff.target_zoom_factor = 2.5;
        eff.zoom_open_progress = 1.0;

        let cases = [
            ((0.0, 0.5), true, false, false, false),
            ((1.0, 0.5), false, true, false, false),
            ((0.5, 0.0), false, false, true, false),
            ((0.5, 1.0), false, false, false, true),
        ];
        for ((nx, ny), at_left, at_right, at_top, at_bottom) in cases {
            eff.lens_norm = (nx, ny);
            let cx = nx * mon_w;
            let cy = ny * mon_h;
            let (dest, src, t) = lens_transform(&mon, &eff);
            assert!(dest.left >= -1e-3 && dest.top >= -1e-3);
            assert!(dest.right <= mon_w + 1e-3 && dest.bottom <= mon_h + 1e-3);
            assert!(src.left >= -1e-3 && src.top >= -1e-3);
            assert!(src.right <= mon_w + 1e-3 && src.bottom <= mon_h + 1e-3);
            if at_left {
                assert!(src.left.abs() < 1e-3);
                assert!(dest.left.abs() < 1e-3);
            }
            if at_right {
                assert!((src.right - mon_w).abs() < 1e-3);
                assert!((dest.right - mon_w).abs() < 1e-3);
            }
            if at_top {
                assert!(src.top.abs() < 1e-3);
                assert!(dest.top.abs() < 1e-3);
            }
            if at_bottom {
                assert!((src.bottom - mon_h).abs() < 1e-3);
                assert!((dest.bottom - mon_h).abs() < 1e-3);
            }
            let (vx, vy) = t.desktop_to_visual(cx, cy);
            assert!((vx - cx).abs() < 1e-2, "x lockstep failed at {:?}: {} vs {}", (nx, ny), vx, cx);
            assert!((vy - cy).abs() < 1e-2, "y lockstep failed at {:?}: {} vs {}", (nx, ny), vy, cy);
        }
    }

    #[test]
    fn lens_edge_transition_is_continuous_and_lockstep_during_animation() {
        let mon = test_mon();
        let mon_w = mon.width as f32;
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::RoundedRect;
        eff.lens_width = 480.0;
        eff.lens_height = 320.0;
        eff.zoom_open_progress = 1.0;
        eff.current_zoom_factor = 2.5;
        eff.target_zoom_factor = 2.5;

        let dest_w = 480.0 * mon.dpi_scale;
        let half = dest_w * 0.5;
        let sweep = [
            0.0, 1.0, 10.0, 100.0, 180.0, 300.0, 350.0, half - 0.01, half, half + 0.01,
            400.0, 600.0, mon_w,
        ];
        let mut prev: Option<(f32, f32)> = None;
        for cx in sweep {
            eff.lens_norm = (cx / mon_w, 0.5);
            let (_dest, src, t) = lens_transform(&mon, &eff);
            if let Some((prev_cx, prev_left)) = prev {
                let dx = cx - prev_cx;
                let src_dx = src.left - prev_left;
                assert!(
                    src_dx >= -1e-3 && src_dx <= dx + 1e-2,
                    "src jump at cx={}: {} -> {} (dx={})",
                    cx,
                    prev_left,
                    src.left,
                    dx
                );
            }
            prev = Some((cx, src.left));
            let (vx, vy) = t.desktop_to_visual(cx, 0.5 * mon.height as f32);
            assert!((vx - cx).abs() < 1e-2);
            assert!((vy - 0.5 * mon.height as f32).abs() < 1e-2);
        }
        // C0 continuity right across the edge-clamp boundary.
        eff.lens_norm = ((half - 0.01) / mon_w, 0.5);
        let (_, src_a, _) = lens_transform(&mon, &eff);
        eff.lens_norm = ((half + 0.01) / mon_w, 0.5);
        let (_, src_b, _) = lens_transform(&mon, &eff);
        assert!((src_b.left - src_a.left).abs() < 0.05);

        // Lockstep invariant while open progress and zoom factor animate.
        for open in [0.0, 0.25, 0.5, 1.0] {
            for zoom in [1.0, 1.25, 2.5, 4.0] {
                eff.zoom_open_progress = open;
                eff.current_zoom_factor = zoom;
                for (nx, ny) in [(0.0, 0.5), (1.0, 0.5), (0.5, 0.0), (0.5, 1.0), (0.15, 0.85)] {
                    eff.lens_norm = (nx, ny);
                    let (dest, _src, t) = lens_transform(&mon, &eff);
                    assert!(dest.left >= -1e-3 && dest.top >= -1e-3);
                    assert!(dest.right <= mon_w + 1e-3);
                    assert!(dest.bottom <= mon.height as f32 + 1e-3);
                    let cx = nx * mon_w;
                    let cy = ny * mon.height as f32;
                    let (vx, vy) = t.desktop_to_visual(cx, cy);
                    assert!((vx - cx).abs() < 2e-2, "open={} zoom={} pos=({},{}) -> {} vs {}", open, zoom, nx, ny, vx, cx);
                    assert!((vy - cy).abs() < 2e-2);
                }
            }
        }
    }

    #[test]
    fn lens_edge_visual_to_desktop_round_trips_for_annotations() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::RoundedRect;
        eff.lens_width = 480.0;
        eff.lens_height = 320.0;
        eff.current_zoom_factor = 2.5;
        eff.target_zoom_factor = 2.5;
        eff.zoom_open_progress = 1.0;

        for (nx, ny) in [(0.0, 0.5), (1.0, 0.5), (0.5, 0.0), (0.5, 1.0)] {
            eff.lens_norm = (nx, ny);
            let (dest, _src, t) = lens_transform(&mon, &eff);
            let points = [
                (dest.left + dest.width() * 0.25, dest.top + dest.height() * 0.5),
                (dest.left + dest.width() * 0.5, dest.top + dest.height() * 0.25),
                (dest.left + dest.width() * 0.75, dest.top + dest.height() * 0.75),
            ];
            for (vx, vy) in points {
                let (dx, dy) = t.visual_to_desktop(vx, vy);
                let (rvx, rvy) = t.desktop_to_visual(dx, dy);
                assert!((rvx - vx).abs() < 1e-2);
                assert!((rvy - vy).abs() < 1e-2);
            }
            let cx = nx * mon.width as f32;
            let cy = ny * mon.height as f32;
            let (rdx, rdy) = t.visual_to_desktop(cx, cy);
            assert!((rdx - cx).abs() < 1e-2);
            assert!((rdy - cy).abs() < 1e-2);
        }
    }

    #[test]
    fn apply_lens_drag_overdrag_moves_focus_to_monitor_edges() {
        let mon = test_mon();
        let mon_w = mon.width as f32;
        let mon_h = mon.height as f32;
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::RoundedRect;
        eff.lens_width = 400.0;
        eff.lens_height = 200.0;

        // Partial over-drag past left pins viewport left while focus moves smoothly.
        let (norm, _, _, _) = apply_lens_drag(
            (0.5, 0.5), 400.0, 200.0, 380.0, LensShape::RoundedRect, LensHitZone::Interior,
            (0.0, 0.0), (-800.0, 0.0), &mon,
        );
        assert!((norm.0 - 160.0 / mon_w).abs() < 1e-4);
        eff.lens_norm = norm;
        let base = lens_base_rect(&mon, &eff);
        assert!(base.left.abs() < 0.5);

        // Full over-drag to left/top and right/bottom clamps focus to 0.0 / 1.0.
        let (norm_min, _, _, _) = apply_lens_drag(
            (0.5, 0.5), 400.0, 200.0, 380.0, LensShape::RoundedRect, LensHitZone::MoveGrip,
            (0.0, 0.0), (-5000.0, -5000.0), &mon,
        );
        assert_eq!(norm_min, (0.0, 0.0));
        eff.lens_norm = norm_min;
        let base_min = lens_base_rect(&mon, &eff);
        assert!(base_min.left.abs() < 0.5 && base_min.top.abs() < 0.5);
        assert!(base_min.right <= mon_w + 0.5 && base_min.bottom <= mon_h + 0.5);

        let (norm_max, _, _, _) = apply_lens_drag(
            (0.5, 0.5), 400.0, 200.0, 380.0, LensShape::RoundedRect, LensHitZone::Interior,
            (0.0, 0.0), (5000.0, 5000.0), &mon,
        );
        assert_eq!(norm_max, (1.0, 1.0));
        eff.lens_norm = norm_max;
        let base_max = lens_base_rect(&mon, &eff);
        assert!((base_max.right - mon_w).abs() < 0.5);
        assert!((base_max.bottom - mon_h).abs() < 0.5);

        // Circle lens over-drag reaches edges and picking up an edge-pinned lens has no jump.
        let (c_min, _, _, _) = apply_lens_drag(
            (0.5, 0.5), 400.0, 200.0, 380.0, LensShape::Circle, LensHitZone::Interior,
            (0.0, 0.0), (-5000.0, -5000.0), &mon,
        );
        assert_eq!(c_min, (0.0, 0.0));
        let (c_max, _, _, _) = apply_lens_drag(
            (0.5, 0.5), 400.0, 200.0, 380.0, LensShape::Circle, LensHitZone::Interior,
            (0.0, 0.0), (5000.0, 5000.0), &mon,
        );
        assert_eq!(c_max, (1.0, 1.0));
        let (c_hold, _, _, _) = apply_lens_drag(
            (0.0, 0.5), 400.0, 200.0, 380.0, LensShape::Circle, LensHitZone::Interior,
            (0.0, 540.0), (0.0, 540.0), &mon,
        );
        assert_eq!(c_hold, (0.0, 0.5));
    }

    #[test]
    fn apply_lens_drag_preserves_edge_focus_when_resizing_opposite_edge() {
        let mon = test_mon();
        let mon_w = mon.width as f32;
        let mon_h = mon.height as f32;

        // Left-pinned RoundedRect, drag right edge outward and inward.
        for dx in [100.0_f32, -100.0_f32] {
            let (norm, next_w, _next_h, _) = apply_lens_drag(
                (0.0, 0.5), 400.0, 200.0, 380.0, LensShape::RoundedRect, LensHitZone::Right,
                (600.0, 540.0), (600.0 + dx, 540.0), &mon,
            );
            assert!(norm.0.abs() < 1e-6, "left-pinned focus snapped inward: {}", norm.0);
            let mut eff = EffectState::new();
            eff.zoom_mode = ZoomMode::LocalLens;
            eff.lens_shape = LensShape::RoundedRect;
            eff.lens_width = next_w;
            eff.lens_height = 200.0;
            eff.lens_norm = norm;
            let base = lens_base_rect(&mon, &eff);
            assert!(base.left.abs() < 0.5);
        }

        // Right-pinned RoundedRect, drag left edge outward and inward.
        for dx in [-100.0_f32, 100.0_f32] {
            let (norm, next_w, _next_h, _) = apply_lens_drag(
                (1.0, 0.5), 400.0, 200.0, 380.0, LensShape::RoundedRect, LensHitZone::Left,
                (1320.0, 540.0), (1320.0 + dx, 540.0), &mon,
            );
            assert!((norm.0 - 1.0).abs() < 1e-6, "right-pinned focus snapped inward: {}", norm.0);
            let mut eff = EffectState::new();
            eff.zoom_mode = ZoomMode::LocalLens;
            eff.lens_shape = LensShape::RoundedRect;
            eff.lens_width = next_w;
            eff.lens_height = 200.0;
            eff.lens_norm = norm;
            let base = lens_base_rect(&mon, &eff);
            assert!((base.right - mon_w).abs() < 0.5);
        }

        // Top-pinned RoundedRect, drag bottom edge outward.
        let (norm, _w, next_h, _) = apply_lens_drag(
            (0.5, 0.0), 400.0, 200.0, 380.0, LensShape::RoundedRect, LensHitZone::Bottom,
            (960.0, 300.0), (960.0, 400.0), &mon,
        );
        assert!(norm.1.abs() < 1e-6);
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::RoundedRect;
        eff.lens_width = 400.0;
        eff.lens_height = next_h;
        eff.lens_norm = norm;
        let base = lens_base_rect(&mon, &eff);
        assert!(base.top.abs() < 0.5 && base.bottom <= mon_h + 0.5);

        // Bottom-pinned RoundedRect, drag top edge outward.
        let (norm, _w, next_h, _) = apply_lens_drag(
            (0.5, 1.0), 400.0, 200.0, 380.0, LensShape::RoundedRect, LensHitZone::Top,
            (960.0, 780.0), (960.0, 680.0), &mon,
        );
        assert!((norm.1 - 1.0).abs() < 1e-6);
        eff.lens_height = next_h;
        eff.lens_norm = norm;
        let base = lens_base_rect(&mon, &eff);
        assert!((base.bottom - mon_h).abs() < 0.5);
    }

    #[test]
    fn apply_lens_drag_pinned_edge_inward_moves_cleanly() {
        let mon = test_mon();
        // Left edge of left-pinned lens dragged inward by 100px.
        let (norm, next_w, _, _) = apply_lens_drag(
            (0.0, 0.5), 400.0, 200.0, 380.0, LensShape::RoundedRect, LensHitZone::Left,
            (0.0, 540.0), (100.0, 540.0), &mon,
        );
        assert!((norm.0 * mon.width as f32 - 350.0).abs() < 0.5);
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::RoundedRect;
        eff.lens_width = next_w;
        eff.lens_height = 200.0;
        eff.lens_norm = norm;
        let base = lens_base_rect(&mon, &eff);
        assert!((base.left - 100.0).abs() < 0.5);

        // Right edge of right-pinned lens dragged inward by 100px.
        let (norm, next_w, _, _) = apply_lens_drag(
            (1.0, 0.5), 400.0, 200.0, 380.0, LensShape::RoundedRect, LensHitZone::Right,
            (1920.0, 540.0), (1820.0, 540.0), &mon,
        );
        eff.lens_width = next_w;
        eff.lens_norm = norm;
        let base = lens_base_rect(&mon, &eff);
        assert!((base.right - 1820.0).abs() < 0.5);
    }

    #[test]
    fn apply_lens_drag_circle_rim_preserves_edge_focus() {
        let mon = test_mon();
        // lens_size 200 @1.5dpi -> 300px diameter, visual clamped center at x=150.
        let (norm, _w, _h, next_size) = apply_lens_drag(
            (0.0, 0.5), 400.0, 200.0, 200.0, LensShape::Circle, LensHitZone::CircleRim,
            (300.0, 540.0), (350.0, 540.0), &mon,
        );
        assert!(norm.0.abs() < 1e-6, "circle edge focus snapped inward: {}", norm.0);
        assert!((norm.1 - 0.5).abs() < 1e-6);
        assert!(next_size > 200.0);

        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::Circle;
        eff.lens_size = next_size;
        eff.lens_norm = norm;
        let base = lens_base_rect(&mon, &eff);
        assert!(base.left.abs() < 0.5);
    }

    #[test]
    fn step_animation_converges_to_exact_boundaries_and_stops() {
        let targets = [
            (0.0, 0.5, 0.0002, 0.5, 0.05),
            (1.0, 0.5, 0.9998, 0.5, 0.95),
            (0.5, 0.0, 0.5, 0.0002, 0.05),
            (0.5, 1.0, 0.5, 0.9998, 0.95),
        ];
        for (tx, ty, cx_near, cy_near, lens_start) in targets {
            let mut eff = EffectState::new();
            eff.zoom_mode = ZoomMode::LocalLens;
            eff.zoom_locked = false;
            eff.zoom_closing = false;
            eff.current_zoom_factor = 2.5;
            eff.target_zoom_factor = 2.5;
            eff.zoom_open_progress = 1.0;
            eff.zoom_badge_ttl = 0.0;
            if tx == 0.5 {
                eff.cursor_norm = (0.5, cy_near);
                eff.lens_norm = (0.5, lens_start);
            } else {
                eff.cursor_norm = (cx_near, 0.5);
                eff.lens_norm = (lens_start, 0.5);
            }
            // First step registers the exact boundary target despite the deadband.
            let res = eff.step_animation(tx, ty, 1.0 / 60.0, false);
            assert!(res.dirty);
            assert_eq!(eff.cursor_norm, (tx, ty));

            let mut converged = false;
            for _ in 0..240 {
                eff.step_animation(tx, ty, 1.0 / 60.0, false);
                if !eff.is_zoom_animating() {
                    converged = true;
                    break;
                }
            }
            assert!(converged, "animation never converged for target ({}, {})", tx, ty);
            assert_eq!(eff.lens_norm, (tx, ty));
            assert!(!eff.is_zoom_animating());
        }
    }
}
