use super::{
    AnnotationLayerCache, CompositeUniforms, CompositorSceneInput, FramePixelFormat, GpuFrame,
};

#[inline(always)]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = (edge1 - edge0).max(1e-6);
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline(always)]
fn sd_rounded_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let rad = r.min(bx.min(by));
    let qx = px.abs() - (bx - rad);
    let qy = py.abs() - (by - rad);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - rad
}

#[inline(always)]
fn sd_ellipse_approx(px: f32, py: f32, rx: f32, ry: f32) -> f32 {
    let rx = rx.max(1.0);
    let ry = ry.max(1.0);
    let sx = px / rx;
    let sy = py / ry;
    let k = (sx * sx + sy * sy).sqrt();
    if k < 1e-5 {
        return -rx.min(ry);
    }
    let avg_r = (rx + ry) * 0.5;
    (k - 1.0) * avg_r
}

#[inline(always)]
fn lens_signed_distance(
    mx: f32,
    my: f32,
    lens_rect: [f32; 4],
    inset: f32,
    dpi_scale: f32,
    lens_shape: u32,
) -> f32 {
    let cx = (lens_rect[0] + lens_rect[2]) * 0.5;
    let cy = (lens_rect[1] + lens_rect[3]) * 0.5;
    let hx = ((lens_rect[2] - lens_rect[0]) * 0.5 - inset).max(4.0);
    let hy = ((lens_rect[3] - lens_rect[1]) * 0.5 - inset).max(4.0);
    let rx = mx - cx;
    let ry = my - cy;
    if lens_shape == 0 {
        sd_ellipse_approx(rx, ry, hx, hy)
    } else {
        sd_rounded_box(rx, ry, hx, hy, 12.0 * dpi_scale)
    }
}

/// Premultiplied `src` over `dst` in `[b, g, r, a]` float `[0.0..1.0]`.
#[inline(always)]
fn over_premul_bgra(src: [f32; 4], dst: [f32; 4]) -> [f32; 4] {
    let inv = 1.0 - src[3];
    [
        src[0] + dst[0] * inv,
        src[1] + dst[1] * inv,
        src[2] + dst[2] * inv,
        src[3] + dst[3] * inv,
    ]
}

#[inline(always)]
fn u8_to_bgra_f32(px: [u8; 4]) -> [f32; 4] {
    [
        px[0] as f32 / 255.0,
        px[1] as f32 / 255.0,
        px[2] as f32 / 255.0,
        px[3] as f32 / 255.0,
    ]
}

#[inline(always)]
fn bgra_f32_to_u8(c: [f32; 4]) -> [u8; 4] {
    [
        (c[0].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (c[1].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (c[2].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (c[3].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
    ]
}

/// UV rounding tolerance at exact texture/monitor edges (matches `composite.wgsl`).
const EDGE_UV_EPS: f32 = 1e-4;

/// Samples a `GpuFrame` bilinearly as opaque premultiplied BGRA `[0..1]`.
#[inline(always)]
fn sample_frame_bilinear_bgra(frame: &GpuFrame, u: f32, v: f32) -> [f32; 4] {
    if !((-EDGE_UV_EPS)..=(1.0 + EDGE_UV_EPS)).contains(&u)
        || !((-EDGE_UV_EPS)..=(1.0 + EDGE_UV_EPS)).contains(&v)
    {
        return [0.0, 0.0, 0.0, 0.0];
    }
    let u = u.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let w = frame.width.max(1);
    let h = frame.height.max(1);
    let fx = (u * (w as f32) - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (v * (h as f32) - 0.5).clamp(0.0, (h - 1) as f32);
    let x0 = fx.floor() as u32;
    let y0 = fy.floor() as u32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;

    let stride = w as usize;
    let i00 = ((y0 as usize) * stride + (x0 as usize)) * 4;
    let i10 = ((y0 as usize) * stride + (x1 as usize)) * 4;
    let i01 = ((y1 as usize) * stride + (x0 as usize)) * 4;
    let i11 = ((y1 as usize) * stride + (x1 as usize)) * 4;

    if i11 + 3 >= frame.pixels.len() {
        return [0.0, 0.0, 0.0, 0.0];
    }

    let p00 = &frame.pixels[i00..i00 + 4];
    let p10 = &frame.pixels[i10..i10 + 4];
    let p01 = &frame.pixels[i01..i01 + 4];
    let p11 = &frame.pixels[i11..i11 + 4];

    let w00 = (1.0 - tx) * (1.0 - ty);
    let w10 = tx * (1.0 - ty);
    let w01 = (1.0 - tx) * ty;
    let w11 = tx * ty;

    let inv255 = 1.0 / 255.0;
    match frame.format {
        FramePixelFormat::Bgra8 => [
            (p00[0] as f32 * w00 + p10[0] as f32 * w10 + p01[0] as f32 * w01 + p11[0] as f32 * w11) * inv255,
            (p00[1] as f32 * w00 + p10[1] as f32 * w10 + p01[1] as f32 * w01 + p11[1] as f32 * w11) * inv255,
            (p00[2] as f32 * w00 + p10[2] as f32 * w10 + p01[2] as f32 * w01 + p11[2] as f32 * w11) * inv255,
            1.0,
        ],
        FramePixelFormat::Rgba8 => [
            (p00[2] as f32 * w00 + p10[2] as f32 * w10 + p01[2] as f32 * w01 + p11[2] as f32 * w11) * inv255,
            (p00[1] as f32 * w00 + p10[1] as f32 * w10 + p01[1] as f32 * w01 + p11[1] as f32 * w11) * inv255,
            (p00[0] as f32 * w00 + p10[0] as f32 * w10 + p01[0] as f32 * w01 + p11[0] as f32 * w11) * inv255,
            1.0,
        ],
    }
}

/// Samples premultiplied RGBA8 annotation buffer bilinearly and returns premultiplied BGRA `[0..1]`.
#[inline(always)]
fn sample_ann_bilinear_bgra(ann_rgba: &[u8], w: u32, h: u32, u: f32, v: f32) -> [f32; 4] {
    if !((-EDGE_UV_EPS)..=(1.0 + EDGE_UV_EPS)).contains(&u)
        || !((-EDGE_UV_EPS)..=(1.0 + EDGE_UV_EPS)).contains(&v)
    {
        return [0.0, 0.0, 0.0, 0.0];
    }
    let u = u.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let w = w.max(1);
    let h = h.max(1);
    let fx = (u * (w as f32) - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (v * (h as f32) - 0.5).clamp(0.0, (h - 1) as f32);
    let x0 = fx.floor() as u32;
    let y0 = fy.floor() as u32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;

    let stride = w as usize;
    let i00 = ((y0 as usize) * stride + (x0 as usize)) * 4;
    let i10 = ((y0 as usize) * stride + (x1 as usize)) * 4;
    let i01 = ((y1 as usize) * stride + (x0 as usize)) * 4;
    let i11 = ((y1 as usize) * stride + (x1 as usize)) * 4;
    if i11 + 3 >= ann_rgba.len() {
        return [0.0, 0.0, 0.0, 0.0];
    }

    let p00 = &ann_rgba[i00..i00 + 4];
    let p10 = &ann_rgba[i10..i10 + 4];
    let p01 = &ann_rgba[i01..i01 + 4];
    let p11 = &ann_rgba[i11..i11 + 4];

    if p00[3] == 0 && p10[3] == 0 && p01[3] == 0 && p11[3] == 0 {
        return [0.0, 0.0, 0.0, 0.0];
    }

    let w00 = (1.0 - tx) * (1.0 - ty);
    let w10 = tx * (1.0 - ty);
    let w01 = (1.0 - tx) * ty;
    let w11 = tx * ty;
    let inv255 = 1.0 / 255.0;

    [
        (p00[2] as f32 * w00 + p10[2] as f32 * w10 + p01[2] as f32 * w01 + p11[2] as f32 * w11) * inv255,
        (p00[1] as f32 * w00 + p10[1] as f32 * w10 + p01[1] as f32 * w01 + p11[1] as f32 * w11) * inv255,
        (p00[0] as f32 * w00 + p10[0] as f32 * w10 + p01[0] as f32 * w01 + p11[0] as f32 * w11) * inv255,
        (p00[3] as f32 * w00 + p10[3] as f32 * w10 + p01[3] as f32 * w01 + p11[3] as f32 * w11) * inv255,
    ]
}

/// Shared 4-layer CPU software compositor matching `composite.wgsl`.
/// Outputs premultiplied BGRA8 (`[B, G, R, A]`) plus opaque RGBA8 offscreen screenshots.
#[allow(dead_code)]
pub struct SoftwareCompositor {
    ann_cache: AnnotationLayerCache,
    live_bg: Option<GpuFrame>,
    frozen_bg: Option<GpuFrame>,
    snapshot_bg: Option<GpuFrame>,
    window_bg: Option<GpuFrame>,
    output_bgra: Vec<u8>,
}

#[allow(dead_code)]
impl SoftwareCompositor {
    pub fn new() -> Self {
        Self {
            ann_cache: AnnotationLayerCache::new(),
            live_bg: None,
            frozen_bg: None,
            snapshot_bg: None,
            window_bg: None,
            output_bgra: Vec::new(),
        }
    }

    pub fn upload_live_frame(&mut self, frame: &GpuFrame) {
        self.live_bg = Some(frame.clone());
    }

    pub fn set_frozen_frame(&mut self, frame: Option<&GpuFrame>) {
        self.frozen_bg = frame.cloned();
    }

    pub fn set_snapshot_frame(&mut self, frame: Option<&GpuFrame>) {
        self.snapshot_bg = frame.cloned();
    }

    pub fn upload_window_frame(&mut self, frame: &GpuFrame) {
        self.window_bg = Some(frame.clone());
    }

    pub fn clear_window_frame(&mut self) {
        self.window_bg = None;
    }

    fn select_bg(&self, use_window_frame: bool, freeze_enabled: bool) -> Option<&GpuFrame> {
        if use_window_frame {
            self.window_bg.as_ref()
        } else if freeze_enabled {
            self.frozen_bg.as_ref()
        } else {
            self.live_bg.as_ref().or(self.snapshot_bg.as_ref())
        }
    }

    pub fn render_scene_bgra(&mut self, input: &CompositorSceneInput<'_>) -> &[u8] {
        let out_w = input.out_width.max(1);
        let out_h = input.out_height.max(1);
        let mon_w = input.monitor.width.max(1) as u32;
        let mon_h = input.monitor.height.max(1) as u32;

        let total_bytes = (out_w as usize) * (out_h as usize) * 4;
        if self.output_bgra.len() != total_bytes {
            self.output_bgra.resize(total_bytes, 0);
        }

        self.ann_cache
            .sync(input.engine, mon_w, mon_h, input.monitor.dpi_scale);
        let has_annotations = self.ann_cache.has_content();
        let bg_ref = if input.use_window_frame {
            self.window_bg.as_ref()
        } else if input.effects.freeze_enabled {
            self.frozen_bg.as_ref()
        } else {
            self.live_bg.as_ref().or(self.snapshot_bg.as_ref())
        };
        let has_bg = bg_ref.is_some();

        let u = CompositeUniforms::build(
            out_w as f32,
            out_h as f32,
            input.source_rect_local,
            input.use_window_frame,
            input.opaque_composite,
            has_bg,
            has_annotations,
            input.effects,
            input.monitor,
        );

        let zoom_mode = u.flags[0];
        let lens_shape = u.flags[1];
        let draw_base = (u.flags[3] & 1) != 0;
        let opaque_composite = (u.flags[3] & 2) != 0;
        let sp_mode = u.spotlight_params[0];
        let zoom_open = u.bg_extra[1].clamp(0.0, 1.0);
        let output_bgra = &mut self.output_bgra;

        // Fast empty transparent frame
        if !opaque_composite
            && !draw_base
            && zoom_mode == 0
            && sp_mode <= 0.5
            && !has_annotations
        {
            output_bgra.fill(0);
            return output_bgra;
        }

        // Fast 1:1 transparent annotation-only frame (common drawing state)
        if !opaque_composite
            && !draw_base
            && zoom_mode == 0
            && sp_mode <= 0.5
            && has_annotations
            && input.source_rect_local.is_none()
            && out_w == mon_w
            && out_h == mon_h
        {
            if let Some(ann) = self.ann_cache.pixels_rgba_premul() {
                let copy_len = total_bytes.min(ann.len());
                for (dst, src) in output_bgra[..copy_len]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(ann[..copy_len].as_chunks::<4>().0.iter())
                {
                    if src[3] == 0 {
                        *dst = [0, 0, 0, 0];
                    } else {
                        // Premultiplied RGBA -> Premultiplied BGRA
                        *dst = [src[2], src[1], src[0], src[3]];
                    }
                }
                return output_bgra;
            }
        }

        let vp_x = u.viewport_rect[0];
        let vp_y = u.viewport_rect[1];
        let vp_w = u.viewport_rect[2].max(1.0);
        let vp_h = u.viewport_rect[3].max(1.0);
        let src_x = u.source_rect[0];
        let src_y = u.source_rect[1];
        let inv_vp_scale = u.source_rect[2];
        let dpi_scale = u.source_rect[3];

        let vp_x0 = (vp_x.floor() as i32).clamp(0, out_w as i32) as u32;
        let vp_y0 = (vp_y.floor() as i32).clamp(0, out_h as i32) as u32;
        let vp_x1 = ((vp_x + vp_w).ceil() as i32).clamp(0, out_w as i32) as u32;
        let vp_y1 = ((vp_y + vp_h).ceil() as i32).clamp(0, out_h as i32) as u32;

        // Layer 0: Clear + optional 1x base backdrop
        if opaque_composite {
            for px in output_bgra.as_chunks_mut::<4>().0 {
                *px = [18, 13, 13, 255]; // ~ (0.05, 0.05, 0.07, 1.0) in BGRA
            }
        } else {
            output_bgra.fill(0);
        }

        let bg_origin_x = u.zoom_extra[1];
        let bg_origin_y = u.zoom_extra[2];
        let bg_w = u.zoom_extra[3].max(1.0);
        let bg_h = u.bg_extra[0].max(1.0);

        if draw_base {
            if let Some(bg) = bg_ref {
                if input.source_rect_local.is_none()
                    && bg.width == out_w
                    && bg.height == out_h
                    && bg_origin_x.abs() < 0.5
                    && bg_origin_y.abs() < 0.5
                    && (bg_w - out_w as f32).abs() < 0.5
                    && (bg_h - out_h as f32).abs() < 0.5
                {
                    let copy_len = total_bytes.min(bg.pixels.len());
                    match bg.format {
                        FramePixelFormat::Bgra8 => {
                            output_bgra[..copy_len].copy_from_slice(&bg.pixels[..copy_len]);
                            for px in output_bgra[..copy_len].as_chunks_mut::<4>().0 {
                                px[3] = 255;
                            }
                        }
                        FramePixelFormat::Rgba8 => {
                            for (dst, src) in output_bgra[..copy_len]
                                .as_chunks_mut::<4>()
                                .0
                                .iter_mut()
                                .zip(bg.pixels[..copy_len].as_chunks::<4>().0.iter())
                            {
                                *dst = [src[2], src[1], src[0], 255];
                            }
                        }
                    }
                } else {
                    for y in vp_y0..vp_y1 {
                        let my = src_y + ((y as f32 + 0.5) - vp_y) * inv_vp_scale;
                        let bv = (my - bg_origin_y) / bg_h;
                        let row_off = (y as usize) * (out_w as usize) * 4;
                        for x in vp_x0..vp_x1 {
                            let mx = src_x + ((x as f32 + 0.5) - vp_x) * inv_vp_scale;
                            let bu = (mx - bg_origin_x) / bg_w;
                            let sample = sample_frame_bilinear_bgra(bg, bu, bv);
                            if sample[3] > 0.001 {
                                let idx = row_off + (x as usize) * 4;
                                let dst = u8_to_bgra_f32([
                                    output_bgra[idx],
                                    output_bgra[idx + 1],
                                    output_bgra[idx + 2],
                                    output_bgra[idx + 3],
                                ]);
                                let out = bgra_f32_to_u8(over_premul_bgra(sample, dst));
                                output_bgra[idx..idx + 4].copy_from_slice(&out);
                            }
                        }
                    }
                }
            }
        }

        // Layer 1: LocalLens magnifier (bounded to lens rect)
        let z_scale = u.zoom_transform[0].max(1.0);
        let z_src_x = u.zoom_transform[1];
        let z_src_y = u.zoom_transform[2];
        let z_dst_x = u.zoom_transform[3];
        let z_dst_y = u.zoom_extra[0];

        if zoom_mode == 1 && zoom_open > 0.005 {
            let pad = 4.0 * dpi_scale;
            let lx0 = ((u.lens_rect[0] - pad - src_x) / inv_vp_scale + vp_x).floor() as i32;
            let ly0 = ((u.lens_rect[1] - pad - src_y) / inv_vp_scale + vp_y).floor() as i32;
            let lx1 = ((u.lens_rect[2] + pad - src_x) / inv_vp_scale + vp_x).ceil() as i32;
            let ly1 = ((u.lens_rect[3] + pad - src_y) / inv_vp_scale + vp_y).ceil() as i32;
            let sx0 = lx0.max(vp_x0 as i32).clamp(0, out_w as i32) as u32;
            let sy0 = ly0.max(vp_y0 as i32).clamp(0, out_h as i32) as u32;
            let sx1 = lx1.min(vp_x1 as i32).clamp(0, out_w as i32) as u32;
            let sy1 = ly1.min(vp_y1 as i32).clamp(0, out_h as i32) as u32;

            for y in sy0..sy1 {
                let my = src_y + ((y as f32 + 0.5) - vp_y) * inv_vp_scale;
                let zy = z_src_y + (my - z_dst_y) / z_scale;
                let bv = (zy - bg_origin_y) / bg_h;
                let row_off = (y as usize) * (out_w as usize) * 4;
                for x in sx0..sx1 {
                    let mx = src_x + ((x as f32 + 0.5) - vp_x) * inv_vp_scale;
                    let sdf = lens_signed_distance(mx, my, u.lens_rect, 0.0, dpi_scale, lens_shape);
                    let lens_cov = (1.0 - smoothstep(-0.75, 0.75, sdf)) * zoom_open;
                    if lens_cov <= 0.001 {
                        continue;
                    }
                    let src_sample = if let Some(bg) = bg_ref {
                        let zx = z_src_x + (mx - z_dst_x) / z_scale;
                        let bu = (zx - bg_origin_x) / bg_w;
                        let s = sample_frame_bilinear_bgra(bg, bu, bv);
                        [
                            s[0] * lens_cov,
                            s[1] * lens_cov,
                            s[2] * lens_cov,
                            s[3] * lens_cov,
                        ]
                    } else {
                        // Subtle translucent glass fallback when screen capture is unavailable
                        let a = 0.38 * lens_cov;
                        [
                            (36.0 / 255.0) * a,
                            (26.0 / 255.0) * a,
                            (22.0 / 255.0) * a,
                            a,
                        ]
                    };
                    let idx = row_off + (x as usize) * 4;
                    let dst = u8_to_bgra_f32([
                        output_bgra[idx],
                        output_bgra[idx + 1],
                        output_bgra[idx + 2],
                        output_bgra[idx + 3],
                    ]);
                    let out = bgra_f32_to_u8(over_premul_bgra(src_sample, dst));
                    output_bgra[idx..idx + 4].copy_from_slice(&out);
                }
            }
        }

        // Layer 2: Spotlight dimming mask & focus rim
        if sp_mode > 0.5 {
            let sp_cx = u.spotlight_geom[0];
            let sp_cy = u.spotlight_geom[1];
            let sp_rx = u.spotlight_geom[2].max(1.0);
            let sp_ry = u.spotlight_geom[3].max(1.0);
            let opacity = u.spotlight_params[1];
            let feather = u.spotlight_params[2].max(1.0);
            let selecting = u.spotlight_params[3] > 0.5;
            let rim_half_w = if selecting {
                1.25 * dpi_scale
            } else {
                0.75 * dpi_scale
            };
            let margin = feather + rim_half_w + 4.0;
            let lit_x0 = ((sp_cx - sp_rx - margin - src_x) / inv_vp_scale + vp_x).floor() as i32;
            let lit_y0 = ((sp_cy - sp_ry - margin - src_y) / inv_vp_scale + vp_y).floor() as i32;
            let lit_x1 = ((sp_cx + sp_rx + margin - src_x) / inv_vp_scale + vp_x).ceil() as i32;
            let lit_y1 = ((sp_cy + sp_ry + margin - src_y) / inv_vp_scale + vp_y).ceil() as i32;
            let inv_dim = 1.0 - opacity;
            let dim_alpha_u8 = (opacity * 255.0).round() as u8;

            for y in vp_y0..vp_y1 {
                let yi = y as i32;
                let row_off = (y as usize) * (out_w as usize) * 4;
                if yi < lit_y0 || yi >= lit_y1 {
                    for x in vp_x0..vp_x1 {
                        let idx = row_off + (x as usize) * 4;
                        output_bgra[idx] = (output_bgra[idx] as f32 * inv_dim) as u8;
                        output_bgra[idx + 1] =
                            (output_bgra[idx + 1] as f32 * inv_dim) as u8;
                        output_bgra[idx + 2] =
                            (output_bgra[idx + 2] as f32 * inv_dim) as u8;
                        output_bgra[idx + 3] = (dim_alpha_u8 as f32
                            + output_bgra[idx + 3] as f32 * inv_dim)
                            .min(255.0) as u8;
                    }
                    continue;
                }

                let my = src_y + ((y as f32 + 0.5) - vp_y) * inv_vp_scale;
                let rel_y = my - sp_cy;
                for x in vp_x0..vp_x1 {
                    let xi = x as i32;
                    let idx = row_off + (x as usize) * 4;
                    if xi < lit_x0 || xi >= lit_x1 {
                        output_bgra[idx] = (output_bgra[idx] as f32 * inv_dim) as u8;
                        output_bgra[idx + 1] =
                            (output_bgra[idx + 1] as f32 * inv_dim) as u8;
                        output_bgra[idx + 2] =
                            (output_bgra[idx + 2] as f32 * inv_dim) as u8;
                        output_bgra[idx + 3] = (dim_alpha_u8 as f32
                            + output_bgra[idx + 3] as f32 * inv_dim)
                            .min(255.0) as u8;
                        continue;
                    }

                    let mx = src_x + ((x as f32 + 0.5) - vp_x) * inv_vp_scale;
                    let rel_x = mx - sp_cx;
                    let sp_sdf = if sp_mode < 1.5 {
                        sd_ellipse_approx(rel_x, rel_y, sp_rx, sp_ry)
                    } else {
                        sd_rounded_box(rel_x, rel_y, sp_rx, sp_ry, 12.0 * dpi_scale)
                    };
                    let dim_a = smoothstep(0.0, feather, sp_sdf).clamp(0.0, 1.0) * opacity;
                    let mut col = u8_to_bgra_f32([
                        output_bgra[idx],
                        output_bgra[idx + 1],
                        output_bgra[idx + 2],
                        output_bgra[idx + 3],
                    ]);
                    if dim_a > 0.001 {
                        col = over_premul_bgra([0.0, 0.0, 0.0, dim_a], col);
                    }
                    let rim_cov =
                        1.0 - smoothstep(rim_half_w - 0.6, rim_half_w + 0.6, sp_sdf.abs());
                    if rim_cov > 0.001 {
                        let (rim_bgra, rim_base_a) = if selecting {
                            ([0.97, 0.74, 0.22, 1.0], 0.95)
                        } else {
                            ([1.0, 1.0, 1.0, 1.0], 0.22)
                        };
                        let ra = rim_base_a * rim_cov;
                        col = over_premul_bgra(
                            [rim_bgra[0] * ra, rim_bgra[1] * ra, rim_bgra[2] * ra, ra],
                            col,
                        );
                    }
                    let out = bgra_f32_to_u8(col);
                    output_bgra[idx..idx + 4].copy_from_slice(&out);
                }
            }
        }

        // Layer 3: Vector annotations mapped into active Zoom view space
        if has_annotations {
            if let Some(ann) = self.ann_cache.pixels_rgba_premul() {
                let mon_wf = mon_w as f32;
                let mon_hf = mon_h as f32;
                if zoom_mode == 0
                    && input.source_rect_local.is_none()
                    && out_w == mon_w
                    && out_h == mon_h
                {
                    let copy_len = total_bytes.min(ann.len());
                    for (dst, src) in output_bgra[..copy_len]
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(ann[..copy_len].as_chunks::<4>().0.iter())
                    {
                        if src[3] == 0 {
                            continue;
                        }
                        if src[3] == 255 {
                            *dst = [src[2], src[1], src[0], 255];
                        } else {
                            let inv = 1.0 - (src[3] as f32 / 255.0);
                            dst[0] = (src[2] as f32 + dst[0] as f32 * inv).min(255.0) as u8;
                            dst[1] = (src[1] as f32 + dst[1] as f32 * inv).min(255.0) as u8;
                            dst[2] = (src[0] as f32 + dst[2] as f32 * inv).min(255.0) as u8;
                            dst[3] = (src[3] as f32 + dst[3] as f32 * inv).min(255.0) as u8;
                        }
                    }
                } else {
                    let lens_active = zoom_mode == 1 && zoom_open > 0.005;
                    for y in vp_y0..vp_y1 {
                        let my = src_y + ((y as f32 + 0.5) - vp_y) * inv_vp_scale;
                        let v1 = my / mon_hf;
                        let zy = z_src_y + (my - z_dst_y) / z_scale;
                        let vz = zy / mon_hf;
                        let row_off = (y as usize) * (out_w as usize) * 4;
                        for x in vp_x0..vp_x1 {
                            let mx = src_x + ((x as f32 + 0.5) - vp_x) * inv_vp_scale;
                            let u1 = mx / mon_wf;
                            let ann_1x = sample_ann_bilinear_bgra(ann, mon_w, mon_h, u1, v1);
                            let ann_px = if lens_active
                                && mx >= u.lens_rect[0] - 2.0
                                && mx <= u.lens_rect[2] + 2.0
                                && my >= u.lens_rect[1] - 2.0
                                && my <= u.lens_rect[3] + 2.0
                            {
                                let sdf = lens_signed_distance(
                                    mx,
                                    my,
                                    u.lens_rect,
                                    0.0,
                                    dpi_scale,
                                    lens_shape,
                                );
                                let lens_cov =
                                    (1.0 - smoothstep(-0.75, 0.75, sdf)) * zoom_open;
                                if lens_cov > 0.001 {
                                    let zx = z_src_x + (mx - z_dst_x) / z_scale;
                                    let uz = zx / mon_wf;
                                    let ann_zoom =
                                        sample_ann_bilinear_bgra(ann, mon_w, mon_h, uz, vz);
                                    let inv_l = 1.0 - lens_cov;
                                    [
                                        ann_1x[0] * inv_l + ann_zoom[0] * lens_cov,
                                        ann_1x[1] * inv_l + ann_zoom[1] * lens_cov,
                                        ann_1x[2] * inv_l + ann_zoom[2] * lens_cov,
                                        ann_1x[3] * inv_l + ann_zoom[3] * lens_cov,
                                    ]
                                } else {
                                    ann_1x
                                }
                            } else {
                                ann_1x
                            };
                            if ann_px[3] > 0.001 {
                                let idx = row_off + (x as usize) * 4;
                                let dst = u8_to_bgra_f32([
                                    output_bgra[idx],
                                    output_bgra[idx + 1],
                                    output_bgra[idx + 2],
                                    output_bgra[idx + 3],
                                ]);
                                let out = bgra_f32_to_u8(over_premul_bgra(ann_px, dst));
                                output_bgra[idx..idx + 4].copy_from_slice(&out);
                            }
                        }
                    }
                }
            }
        }

        // Layer 1b: Local magnifier lens outer chrome
        if zoom_mode == 1 && zoom_open > 0.005 {
            let pad = 6.0 * dpi_scale;
            let lx0 = ((u.lens_rect[0] - pad - src_x) / inv_vp_scale + vp_x).floor() as i32;
            let ly0 = ((u.lens_rect[1] - pad - src_y) / inv_vp_scale + vp_y).floor() as i32;
            let lx1 = ((u.lens_rect[2] + pad - src_x) / inv_vp_scale + vp_x).ceil() as i32;
            let ly1 = ((u.lens_rect[3] + pad - src_y) / inv_vp_scale + vp_y).ceil() as i32;
            let sx0 = lx0.max(vp_x0 as i32).clamp(0, out_w as i32) as u32;
            let sy0 = ly0.max(vp_y0 as i32).clamp(0, out_h as i32) as u32;
            let sx1 = lx1.min(vp_x1 as i32).clamp(0, out_w as i32) as u32;
            let sy1 = ly1.min(vp_y1 as i32).clamp(0, out_h as i32) as u32;

            let inner_pad = 6.0 * dpi_scale;
            let ix0 = ((u.lens_rect[0] + inner_pad - src_x) / inv_vp_scale + vp_x).ceil() as u32;
            let iy0 = ((u.lens_rect[1] + inner_pad - src_y) / inv_vp_scale + vp_y).ceil() as u32;
            let ix1 = ((u.lens_rect[2] - inner_pad - src_x) / inv_vp_scale + vp_x).floor() as u32;
            let iy1 = ((u.lens_rect[3] - inner_pad - src_y) / inv_vp_scale + vp_y).floor() as u32;

            let follow_tint = u.bg_extra[2] > 0.5;
            let tint_bgr = if follow_tint {
                [0.75, 0.83, 0.18]
            } else {
                [0.97, 0.74, 0.22]
            };
            let outer_half = 2.25 * dpi_scale;
            let inner_half = 1.0 * dpi_scale;

            for y in sy0..sy1 {
                let my = src_y + ((y as f32 + 0.5) - vp_y) * inv_vp_scale;
                let row_off = (y as usize) * (out_w as usize) * 4;
                let inside_y = y >= iy0 && y < iy1;
                for x in sx0..sx1 {
                    if inside_y && x >= ix0 && x < ix1 && lens_shape == 1 {
                        continue;
                    }
                    let mx = src_x + ((x as f32 + 0.5) - vp_x) * inv_vp_scale;
                    let chrome_sdf = lens_signed_distance(
                        mx,
                        my,
                        u.lens_rect,
                        1.5 * dpi_scale,
                        dpi_scale,
                        lens_shape,
                    )
                    .abs();
                    if chrome_sdf > outer_half + 1.0 {
                        continue;
                    }

                    let idx = row_off + (x as usize) * 4;
                    let mut col = u8_to_bgra_f32([
                        output_bgra[idx],
                        output_bgra[idx + 1],
                        output_bgra[idx + 2],
                        output_bgra[idx + 3],
                    ]);
                    let outer_cov =
                        1.0 - smoothstep(outer_half - 0.7, outer_half + 0.7, chrome_sdf);
                    if outer_cov > 0.001 {
                        let a = 0.42 * outer_cov * zoom_open;
                        col = over_premul_bgra([0.0, 0.0, 0.0, a], col);
                    }
                    let inner_cov =
                        1.0 - smoothstep(inner_half - 0.7, inner_half + 0.7, chrome_sdf);
                    if inner_cov > 0.001 {
                        let a = 0.88 * inner_cov * zoom_open;
                        col = over_premul_bgra(
                            [tint_bgr[0] * a, tint_bgr[1] * a, tint_bgr[2] * a, a],
                            col,
                        );
                    }
                    let out = bgra_f32_to_u8(col);
                    output_bgra[idx..idx + 4].copy_from_slice(&out);
                }
            }
        }

        if opaque_composite {
            for px in output_bgra.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }

        output_bgra
    }

    pub fn render_screenshot_rgba(
        &mut self,
        input: &CompositorSceneInput<'_>,
        extra_bg: Option<&GpuFrame>,
    ) -> GpuFrame {
        let mut temp_installed = false;
        if extra_bg.is_some()
            && self.select_bg(input.use_window_frame, input.effects.freeze_enabled).is_none()
        {
            if let Some(bg) = extra_bg {
                self.live_bg = Some(bg.clone());
                temp_installed = true;
            }
        }
        let w = input.out_width.max(1);
        let h = input.out_height.max(1);
        let bgra = self.render_scene_bgra(input);
        let mut rgba = vec![255u8; (w as usize) * (h as usize) * 4];
        let copy_len = rgba.len().min(bgra.len());
        for (dst, src) in rgba[..copy_len]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(bgra[..copy_len].as_chunks::<4>().0.iter())
        {
            *dst = [src[2], src[1], src[0], 255];
        }
        if temp_installed {
            self.live_bg = None;
        }
        GpuFrame {
            width: w,
            height: h,
            pixels: rgba,
            format: FramePixelFormat::Rgba8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::annotation::{AnnotationEngine, NormPoint};
    use crate::engine::effects::EffectState;
    use crate::state::{ColorRgba, LensShape, MonitorInfo, SpotlightShape, ToolKind, ZoomMode};

    fn test_mon() -> MonitorInfo {
        MonitorInfo {
            id: 0,
            handle_raw: 1,
            name: "Test".to_string(),
            x: 0,
            y: 0,
            width: 128,
            height: 128,
            dpi_scale: 1.0,
            is_primary: true,
        }
    }

    #[test]
    fn empty_transparent_scene_is_zeroed() {
        let mon = test_mon();
        let eff = EffectState::new();
        let eng = AnnotationEngine::new();
        let mut sw = SoftwareCompositor::new();
        let out = sw.render_scene_bgra(&CompositorSceneInput {
            out_width: 128,
            out_height: 128,
            source_rect_local: None,
            use_window_frame: false,
            opaque_composite: false,
            engine: &eng,
            effects: &eff,
            monitor: &mon,
        });
        assert_eq!(out.len(), 128 * 128 * 4);
        assert!(out.iter().all(|&b| b == 0));
    }

    #[test]
    fn transparent_annotation_renders_premul_bgra() {
        let mon = test_mon();
        let eff = EffectState::new();
        let mut eng = AnnotationEngine::new();
        eng.begin_stroke(
            ToolKind::Line,
            NormPoint::from_px(16.0, 64.0, 128.0, 128.0),
            ColorRgba {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            6.0,
        );
        eng.update_stroke(NormPoint::from_px(112.0, 64.0, 128.0, 128.0), false, 128.0, 128.0);
        eng.end_stroke(128.0, 128.0);

        let mut sw = SoftwareCompositor::new();
        let out = sw.render_scene_bgra(&CompositorSceneInput {
            out_width: 128,
            out_height: 128,
            source_rect_local: None,
            use_window_frame: false,
            opaque_composite: false,
            engine: &eng,
            effects: &eff,
            monitor: &mon,
        });
        let center = (64 * 128 + 64) * 4;
        // BGRA red: B=0, G=0, R>200, A=255
        assert!(out[center + 2] > 200);
        assert!(out[center] < 20);
        assert_eq!(out[center + 3], 255);
        // Far corner stays fully transparent
        assert_eq!(&out[0..4], &[0, 0, 0, 0]);
    }

    #[test]
    fn local_lens_renders_zoomed_background_and_chrome() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::RoundedRect;
        eff.lens_width = 96.0;
        eff.lens_height = 96.0;
        eff.target_zoom_factor = 2.0;
        eff.current_zoom_factor = 2.0;
        eff.zoom_open_progress = 1.0;
        eff.lens_norm = (0.5, 0.5);

        let eng = AnnotationEngine::new();
        // Left half red (BGRA: 0,0,255,255), right half blue (BGRA: 255,0,0,255)
        let mut pixels = vec![0u8; 128 * 128 * 4];
        for y in 0..128 {
            for x in 0..128 {
                let idx = (y * 128 + x) * 4;
                if x < 64 {
                    pixels[idx..idx + 4].copy_from_slice(&[0, 0, 255, 255]);
                } else {
                    pixels[idx..idx + 4].copy_from_slice(&[255, 0, 0, 255]);
                }
            }
        }
        let mut sw = SoftwareCompositor::new();
        sw.upload_live_frame(&GpuFrame {
            width: 128,
            height: 128,
            pixels,
            format: FramePixelFormat::Bgra8,
        });

        let out = sw.render_scene_bgra(&CompositorSceneInput {
            out_width: 128,
            out_height: 128,
            source_rect_local: None,
            use_window_frame: false,
            opaque_composite: false,
            engine: &eng,
            effects: &eff,
            monitor: &mon,
        });

        // Outside lens stays transparent
        assert_eq!(&out[0..4], &[0, 0, 0, 0]);
        // Inside left side of lens (x=40, y=64) shows opaque zoomed red background
        let left_in = (64 * 128 + 40) * 4;
        assert!(out[left_in + 2] > 200);
        assert_eq!(out[left_in + 3], 255);
        // Inside right side of lens (x=88, y=64) shows opaque zoomed blue background
        let right_in = (64 * 128 + 88) * 4;
        assert!(out[right_in] > 200);
        assert_eq!(out[right_in + 3], 255);
    }

    #[test]
    fn bilinear_sampling_tolerates_tiny_uv_rounding_at_edges() {
        let frame = GpuFrame {
            width: 4,
            height: 4,
            pixels: [10u8, 20, 30, 255].repeat(16),
            format: FramePixelFormat::Bgra8,
        };
        let neg = sample_frame_bilinear_bgra(&frame, -1e-6, 0.5);
        assert!(neg[3] > 0.99);
        let over = sample_frame_bilinear_bgra(&frame, 1.0 + 1e-6, 0.5);
        assert!(over[3] > 0.99);
        assert_eq!(sample_frame_bilinear_bgra(&frame, -0.01, 0.5), [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(sample_frame_bilinear_bgra(&frame, 1.01, 0.5), [0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn edge_pinned_lens_renders_opaque_edge_pixels() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.zoom_mode = ZoomMode::LocalLens;
        eff.lens_shape = LensShape::RoundedRect;
        eff.lens_width = 96.0;
        eff.lens_height = 96.0;
        eff.target_zoom_factor = 2.0;
        eff.current_zoom_factor = 2.0;
        eff.zoom_open_progress = 1.0;

        let eng = AnnotationEngine::new();
        let mut pixels = vec![0u8; 128 * 128 * 4];
        for y in 0..128 {
            for x in 0..128 {
                let idx = (y * 128 + x) * 4;
                if x < 64 {
                    pixels[idx..idx + 4].copy_from_slice(&[0, 0, 255, 255]);
                } else {
                    pixels[idx..idx + 4].copy_from_slice(&[255, 0, 0, 255]);
                }
            }
        }
        let mut sw = SoftwareCompositor::new();
        sw.upload_live_frame(&GpuFrame {
            width: 128,
            height: 128,
            pixels,
            format: FramePixelFormat::Bgra8,
        });

        for (nx, expect_blue) in [(0.0f32, false), (1.0f32, true)] {
            eff.lens_norm = (nx, 0.5);
            let out = sw.render_scene_bgra(&CompositorSceneInput {
                out_width: 128,
                out_height: 128,
                source_rect_local: None,
                use_window_frame: false,
                opaque_composite: false,
                engine: &eng,
                effects: &eff,
                monitor: &mon,
            });
            let sample_x = if nx == 0.0 { 8usize } else { 119usize };
            let idx = (64 * 128 + sample_x) * 4;
            assert_eq!(out[idx + 3], 255, "edge pixel transparent at nx={}", nx);
            if expect_blue {
                assert!(out[idx] > 200, "expected blue at right edge");
            } else {
                assert!(out[idx + 2] > 200, "expected red at left edge");
            }

            // Literal screen-boundary pixel on the straight vertical lens edge
            // (chrome border alpha keeps it opaque, never a transparent seam).
            let boundary_x = if nx == 0.0 { 0usize } else { 127usize };
            let bidx = (64 * 128 + boundary_x) * 4;
            assert!(
                out[bidx + 3] >= 240,
                "screen-boundary pixel transparent at nx={}: alpha={}",
                nx,
                out[bidx + 3]
            );
            assert!(
                out[bidx].max(out[bidx + 1]).max(out[bidx + 2]) > 40,
                "screen-boundary pixel unexpectedly black at nx={}",
                nx
            );
        }
    }

    #[test]
    fn spotlight_dims_outside_and_preserves_center() {
        let mon = test_mon();
        let mut eff = EffectState::new();
        eff.spotlight_enabled = true;
        eff.spotlight_shape = SpotlightShape::Circle;
        eff.spotlight_radius = 24.0;
        eff.spotlight_opacity = 0.7;
        eff.spotlight_feather = 8.0;
        eff.cursor_norm = (0.5, 0.5);
        let eng = AnnotationEngine::new();

        let mut sw = SoftwareCompositor::new();
        let out = sw.render_scene_bgra(&CompositorSceneInput {
            out_width: 128,
            out_height: 128,
            source_rect_local: None,
            use_window_frame: false,
            opaque_composite: false,
            engine: &eng,
            effects: &eff,
            monitor: &mon,
        });

        let center = (64 * 128 + 64) * 4;
        assert_eq!(out[center + 3], 0);
        let corner = (2 * 128 + 2) * 4;
        assert!(out[corner + 3] >= 170);
    }
}
