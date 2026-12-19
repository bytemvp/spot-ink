use crate::engine::effects::{lens_transform, EffectState, NormRect};
use crate::state::{LensShape, MonitorInfo, SpotlightShape, ZoomMode};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportMapping {
    pub dst_x: f32,
    pub dst_y: f32,
    pub dst_w: f32,
    pub dst_h: f32,
    pub scale: f32,
}

/// Computes letterboxed/pillarboxed aspect-fit destination rect for a captured region or window.
pub fn compute_aspect_fit_viewport(src_w: f32, src_h: f32, out_w: f32, out_h: f32) -> ViewportMapping {
    let sw = src_w.max(1.0);
    let sh = src_h.max(1.0);
    let ow = out_w.max(1.0);
    let oh = out_h.max(1.0);
    let scale = (ow / sw).min(oh / sh);
    let dst_w = sw * scale;
    let dst_h = sh * scale;
    ViewportMapping {
        dst_x: (ow - dst_w) * 0.5,
        dst_y: (oh - dst_h) * 0.5,
        dst_w,
        dst_h,
        scale,
    }
}

/// Uniform buffer layout matching `composite.wgsl` (`CompositeUniforms`).
/// Strictly packed as 16-byte `[f32; 4]` / `[u32; 4]` blocks (160 bytes total).
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CompositeUniforms {
    /// `[out_w, out_h, mon_w, mon_h]`
    pub output_and_mon: [f32; 4],
    /// `[vp_x, vp_y, vp_w, vp_h]`
    pub viewport_rect: [f32; 4],
    /// `[src_x, src_y, inv_vp_scale, dpi_scale]`
    pub source_rect: [f32; 4],
    /// `[zoom_mode (0=Off,1=LocalLens), lens_shape (0=Circle,1=RoundedRect), has_bg, bitflags]`
    /// `bitflags`: bit0 = draw_base, bit1 = opaque_composite, bit2 = has_annotations
    pub flags: [u32; 4],
    /// `[zoom_scale, src_local_x, src_local_y, dst_local_x]`
    pub zoom_transform: [f32; 4],
    /// `[dst_local_y, bg_dst_x, bg_dst_y, bg_dst_w]`
    pub zoom_extra: [f32; 4],
    /// `[bg_dst_h, zoom_open_progress, chrome_state, 0.0]`
    pub bg_extra: [f32; 4],
    /// `[left, top, right, bottom]` in monitor-local pixels
    pub lens_rect: [f32; 4],
    /// `[cx, cy, rx, ry]` in monitor-local pixels
    pub spotlight_geom: [f32; 4],
    /// `[mode (0=off,1=circle,2=rect), opacity, feather_px, selecting]`
    pub spotlight_params: [f32; 4],
}

impl CompositeUniforms {
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        out_w: f32,
        out_h: f32,
        source_rect_local: Option<(f32, f32, f32, f32)>,
        use_window_frame: bool,
        opaque_composite: bool,
        has_bg: bool,
        has_annotations: bool,
        effects: &EffectState,
        mon: &MonitorInfo,
    ) -> Self {
        let ow = out_w.max(1.0);
        let oh = out_h.max(1.0);
        let mon_w = mon.width.max(1) as f32;
        let mon_h = mon.height.max(1) as f32;
        let dpi = mon.dpi_scale.max(0.5);

        let (vp_x, vp_y, vp_w, vp_h, src_x, src_y, inv_vp_scale) =
            if let Some((sx, sy, sw, sh)) = source_rect_local {
                let vp = compute_aspect_fit_viewport(sw, sh, ow, oh);
                (
                    vp.dst_x,
                    vp.dst_y,
                    vp.dst_w,
                    vp.dst_h,
                    sx,
                    sy,
                    1.0 / vp.scale.max(1e-4),
                )
            } else {
                (0.0, 0.0, ow, oh, 0.0, 0.0, 1.0)
            };

        let zoom_mode_u = match effects.zoom_mode {
            ZoomMode::Off => 0,
            ZoomMode::LocalLens => 1,
        };
        let lens_shape_u = match effects.lens_shape {
            LensShape::Circle => 0,
            LensShape::RoundedRect => 1,
        };
        let draw_base = effects.freeze_enabled || opaque_composite || use_window_frame;
        let mut bitflags: u32 = 0;
        if draw_base {
            bitflags |= 1;
        }
        if opaque_composite {
            bitflags |= 2;
        }
        if has_annotations {
            bitflags |= 4;
        }

        let (zt_scale, zt_sx, zt_sy, zt_dx, zt_dy, lens_arr) = match effects.zoom_mode {
            ZoomMode::Off => (1.0, 0.0, 0.0, 0.0, 0.0, [0.0, 0.0, 0.0, 0.0]),
            ZoomMode::LocalLens => {
                let (dest, _src, t) = lens_transform(mon, effects);
                (
                    t.scale,
                    t.src_local_x,
                    t.src_local_y,
                    t.dst_local_x,
                    t.dst_local_y,
                    [dest.left, dest.top, dest.right, dest.bottom],
                )
            }
        };

        let (bg_x, bg_y, bg_w, bg_h) = if use_window_frame {
            if let Some((sx, sy, sw, sh)) = source_rect_local {
                (sx, sy, sw.max(1.0), sh.max(1.0))
            } else {
                (0.0, 0.0, mon_w, mon_h)
            }
        } else {
            (0.0, 0.0, mon_w, mon_h)
        };

        let spotlight_active = effects.spotlight_enabled || effects.draft_spotlight.is_some();
        let (sp_mode, sp_cx, sp_cy, sp_rx, sp_ry, sp_opacity, sp_feather, sp_selecting) =
            if spotlight_active {
                let dim_alpha = effects.spotlight_opacity.clamp(0.15, 0.95);
                let feather = (effects.spotlight_feather * dpi).clamp(0.0, 140.0);
                let box_rect: Option<NormRect> = if effects.draft_spotlight.is_some() {
                    effects.draft_spotlight
                } else if effects.spotlight_locked {
                    effects.fixed_spotlight
                } else {
                    None
                };

                let (cx, cy, rx, ry) = if let Some(nr) = box_rect {
                    let (nx1, ny1, nx2, ny2) = nr.min_max();
                    let x1 = nx1 * mon_w;
                    let y1 = ny1 * mon_h;
                    let x2 = nx2 * mon_w;
                    let y2 = ny2 * mon_h;
                    (
                        (x1 + x2) * 0.5,
                        (y1 + y2) * 0.5,
                        ((x2 - x1) * 0.5).max(16.0),
                        ((y2 - y1) * 0.5).max(16.0),
                    )
                } else {
                    let cx = effects.cursor_norm.0 * mon_w;
                    let cy = effects.cursor_norm.1 * mon_h;
                    let base_r = (effects.spotlight_radius * dpi).max(32.0);
                    match effects.spotlight_shape {
                        SpotlightShape::Circle => (cx, cy, base_r, base_r),
                        SpotlightShape::Rect => (cx, cy, base_r * 1.35, base_r * 0.9),
                    }
                };

                let mode = match effects.spotlight_shape {
                    SpotlightShape::Circle => 1.0,
                    SpotlightShape::Rect => 2.0,
                };
                let selecting = if effects.draft_spotlight.is_some() {
                    1.0
                } else {
                    0.0
                };
                (mode, cx, cy, rx, ry, dim_alpha, feather, selecting)
            } else {
                (0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0)
            };

        let zoom_open = if effects.zoom_mode == ZoomMode::LocalLens {
            effects.zoom_open_progress.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let chrome_state = if !effects.zoom_locked { 1.0 } else { 0.0 };

        Self {
            output_and_mon: [ow, oh, mon_w, mon_h],
            viewport_rect: [vp_x, vp_y, vp_w, vp_h],
            source_rect: [src_x, src_y, inv_vp_scale, dpi],
            flags: [zoom_mode_u, lens_shape_u, u32::from(has_bg), bitflags],
            zoom_transform: [zt_scale, zt_sx, zt_sy, zt_dx],
            zoom_extra: [zt_dy, bg_x, bg_y, bg_w],
            bg_extra: [bg_h, zoom_open, chrome_state, 0.0],
            lens_rect: lens_arr,
            spotlight_geom: [sp_cx, sp_cy, sp_rx, sp_ry],
            spotlight_params: [sp_mode, sp_opacity, sp_feather, sp_selecting],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_mon() -> MonitorInfo {
        MonitorInfo {
            id: 0,
            handle_raw: 1,
            name: "Test".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            dpi_scale: 1.5,
            is_primary: true,
        }
    }

    #[test]
    fn uniform_struct_is_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<CompositeUniforms>(), 160);
        assert_eq!(std::mem::size_of::<CompositeUniforms>() % 16, 0);
    }

    #[test]
    fn aspect_fit_viewport_centers_9x16_inside_16x9_output() {
        let vp = compute_aspect_fit_viewport(540.0, 960.0, 1280.0, 720.0);
        assert!((vp.dst_h - 720.0).abs() < 1e-3);
        assert!((vp.dst_w - 405.0).abs() < 1e-3);
        assert!((vp.dst_x - 437.5).abs() < 1e-3);
        assert!((vp.dst_y - 0.0).abs() < 1e-3);
    }

    #[test]
    fn builds_uniforms_for_zoom_lens_and_spotlight() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::RoundedRect;
        eff.target_zoom_factor = 3.0;
        eff.current_zoom_factor = 3.0;
        eff.spotlight_enabled = true;
        eff.spotlight_shape = SpotlightShape::Rect;
        eff.spotlight_opacity = 0.72;
        eff.spotlight_feather = 30.0;
        eff.draft_spotlight = Some(NormRect::new(0.2, 0.2, 0.5, 0.6));

        let u = CompositeUniforms::build(
            1280.0,
            720.0,
            Some((100.0, 50.0, 960.0, 540.0)),
            false,
            true,
            true,
            true,
            &eff,
            &mon,
        );
        assert_eq!(u.flags[0], 1); // LocalLens
        assert_eq!(u.flags[1], 1); // RoundedRect
        assert_eq!(u.flags[2], 1); // has_bg
        assert_eq!(u.flags[3], 7); // draw_base | opaque | has_annotations
        assert!((u.zoom_transform[0] - 3.0).abs() < 1e-4);
        assert!((u.spotlight_params[0] - 2.0).abs() < 1e-4); // Rect
        assert!((u.spotlight_params[3] - 1.0).abs() < 1e-4); // selecting
        assert!(u.lens_rect[2] > u.lens_rect[0]);
    }

    #[test]
    fn builds_edge_lens_uniforms_without_blind_spot() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::RoundedRect;
        eff.lens_width = 480.0;
        eff.lens_height = 320.0;
        eff.current_zoom_factor = 2.5;
        eff.target_zoom_factor = 2.5;
        eff.zoom_open_progress = 1.0;

        eff.lens_norm = (0.0, 0.5);
        let left = CompositeUniforms::build(
            1920.0, 1080.0, None, false, false, true, false, &eff, &mon,
        );
        assert_eq!(left.flags[0], 1);
        assert!(left.lens_rect[0].abs() < 1e-4);
        assert!(left.zoom_transform[1].abs() < 1e-4);
        let left_w = left.lens_rect[2] - left.lens_rect[0];
        let left_src_w = left_w / left.zoom_transform[0];
        assert!(left_src_w > 0.0);

        eff.lens_norm = (1.0, 0.5);
        let right = CompositeUniforms::build(
            1920.0, 1080.0, None, false, false, true, false, &eff, &mon,
        );
        assert!((right.lens_rect[2] - 1920.0).abs() < 1e-4);
        let right_w = right.lens_rect[2] - right.lens_rect[0];
        let right_src_w = right_w / right.zoom_transform[0];
        assert!((right.lens_rect[0] - (1920.0 - right_w)).abs() < 1e-3);
        assert!((right.zoom_transform[1] + right_src_w - 1920.0).abs() < 1e-3);
    }
}
