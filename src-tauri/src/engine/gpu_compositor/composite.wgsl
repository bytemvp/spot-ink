struct CompositeUniforms {
    output_and_mon: vec4<f32>,
    viewport_rect: vec4<f32>,
    source_rect: vec4<f32>,
    flags: vec4<u32>,
    zoom_transform: vec4<f32>,
    zoom_extra: vec4<f32>,
    bg_extra: vec4<f32>,
    lens_rect: vec4<f32>,
    spotlight_geom: vec4<f32>,
    spotlight_params: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: CompositeUniforms;
@group(0) @binding(1) var bg_tex: texture_2d<f32>;
@group(0) @binding(2) var ann_tex: texture_2d<f32>;
@group(0) @binding(3) var lin_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var pts = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, 1.0),
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
    );
    let p = pts[vid];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
    return out;
}

fn over_premul(src: vec4<f32>, dst: vec4<f32>) -> vec4<f32> {
    return src + dst * (1.0 - src.a);
}

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let rad = min(r, min(b.x, b.y));
    let q = abs(p) - (b - vec2<f32>(rad, rad));
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - rad;
}

fn sd_ellipse_approx(p: vec2<f32>, r: vec2<f32>) -> f32 {
    let rx = max(r.x, 1.0);
    let ry = max(r.y, 1.0);
    let scaled = p / vec2<f32>(rx, ry);
    let k = length(scaled);
    if (k < 1e-5) {
        return -min(rx, ry);
    }
    let avg_r = (rx + ry) * 0.5;
    return (k - 1.0) * avg_r;
}

// Tolerate tiny float rounding at exact monitor/bg edges (e.g. -1e-6 / 1.0 + 1e-6)
// so an edge-pinned lens never shows a 1px transparent seam. Real out-of-bounds
// pixels (beyond this epsilon) stay transparent for window-capture letterboxing.
const EDGE_UV_EPS: f32 = 1e-4;

fn sample_bg(desk_pos: vec2<f32>) -> vec4<f32> {
    let bg_origin = vec2<f32>(u.zoom_extra.y, u.zoom_extra.z);
    let bg_size = vec2<f32>(max(u.zoom_extra.w, 1.0), max(u.bg_extra.x, 1.0));
    let raw_uv = (desk_pos - bg_origin) / bg_size;
    if (raw_uv.x < -EDGE_UV_EPS || raw_uv.y < -EDGE_UV_EPS || raw_uv.x > 1.0 + EDGE_UV_EPS || raw_uv.y > 1.0 + EDGE_UV_EPS) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let uv = clamp(raw_uv, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0));
    return textureSampleLevel(bg_tex, lin_sampler, uv, 0.0);
}

fn sample_ann(desk_pos: vec2<f32>, mon_size: vec2<f32>) -> vec4<f32> {
    let raw_uv = desk_pos / mon_size;
    if (raw_uv.x < -EDGE_UV_EPS || raw_uv.y < -EDGE_UV_EPS || raw_uv.x > 1.0 + EDGE_UV_EPS || raw_uv.y > 1.0 + EDGE_UV_EPS) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let uv = clamp(raw_uv, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0));
    return textureSampleLevel(ann_tex, lin_sampler, uv, 0.0);
}

fn lens_signed_distance(mpos: vec2<f32>, inset: f32, dpi_scale: f32, lens_shape: u32) -> f32 {
    let center = vec2<f32>((u.lens_rect.x + u.lens_rect.z) * 0.5, (u.lens_rect.y + u.lens_rect.w) * 0.5);
    let half_ext = max(
        vec2<f32>((u.lens_rect.z - u.lens_rect.x) * 0.5 - inset, (u.lens_rect.w - u.lens_rect.y) * 0.5 - inset),
        vec2<f32>(4.0, 4.0)
    );
    let rel = mpos - center;
    if (lens_shape == 0u) {
        return sd_ellipse_approx(rel, half_ext);
    }
    return sd_rounded_box(rel, half_ext, 12.0 * dpi_scale);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let out_pos = in.uv * u.output_and_mon.xy;
    let mon_size = max(u.output_and_mon.zw, vec2<f32>(1.0, 1.0));
    let vp_pos = u.viewport_rect.xy;
    let vp_size = max(u.viewport_rect.zw, vec2<f32>(1.0, 1.0));
    let inv_vp_scale = u.source_rect.z;
    let dpi_scale = u.source_rect.w;

    let opaque_composite = (u.flags.w & 2u) != 0u;
    if (out_pos.x < vp_pos.x || out_pos.y < vp_pos.y || out_pos.x > vp_pos.x + vp_size.x || out_pos.y > vp_pos.y + vp_size.y) {
        if (opaque_composite) {
            return vec4<f32>(0.05, 0.05, 0.07, 1.0);
        }
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }

    let mpos = u.source_rect.xy + (out_pos - vp_pos) * inv_vp_scale;
    let zoom_mode = u.flags.x;
    let lens_shape = u.flags.y;
    let has_bg = u.flags.z != 0u;
    let draw_base = (u.flags.w & 1u) != 0u;
    let has_annotations = (u.flags.w & 4u) != 0u;

    let z_scale = max(u.zoom_transform.x, 1.0);
    let src_local = u.zoom_transform.yz;
    let dst_local = vec2<f32>(u.zoom_transform.w, u.zoom_extra.x);
    let zoomed_pos = src_local + (mpos - dst_local) / z_scale;

    // Layer 0 & 1: Base backdrop + Zoom
    var color = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    if (opaque_composite) {
        color = vec4<f32>(0.05, 0.05, 0.07, 1.0);
    }

    let zoom_open = clamp(u.bg_extra.y, 0.0, 1.0);
    var lens_cov = 0.0;
    if (zoom_mode == 1u) {
        let lens_sdf = lens_signed_distance(mpos, 0.0, dpi_scale, lens_shape);
        lens_cov = (1.0 - smoothstep(-0.75, 0.75, lens_sdf)) * zoom_open;
    }

    if (has_bg) {
        if (zoom_mode == 0u) {
            if (draw_base) {
                color = over_premul(sample_bg(mpos), color);
            }
        } else if (zoom_mode == 1u) {
            if (draw_base) {
                color = over_premul(sample_bg(mpos), color);
            }
            if (lens_cov > 0.001) {
                let zoomed_sample = sample_bg(zoomed_pos);
                color = over_premul(zoomed_sample * lens_cov, color);
            }
        }
    }

    // Layer 2: Spotlight dimming mask & focus rim
    let sp_mode = u.spotlight_params.x;
    if (sp_mode > 0.5) {
        let rel = mpos - u.spotlight_geom.xy;
        let radii = max(u.spotlight_geom.zw, vec2<f32>(1.0, 1.0));
        var sp_sdf: f32;
        if (sp_mode < 1.5) {
            sp_sdf = sd_ellipse_approx(rel, radii);
        } else {
            sp_sdf = sd_rounded_box(rel, radii, 12.0 * dpi_scale);
        }

        let feather = max(u.spotlight_params.z, 1.0);
        let dim_a = clamp(smoothstep(0.0, feather, sp_sdf), 0.0, 1.0) * u.spotlight_params.y;
        color = over_premul(vec4<f32>(0.0, 0.0, 0.0, dim_a), color);

        let selecting = u.spotlight_params.w > 0.5;
        let rim_half_w = select(0.75 * dpi_scale, 1.25 * dpi_scale, selecting);
        let rim_cov = 1.0 - smoothstep(rim_half_w - 0.6, rim_half_w + 0.6, abs(sp_sdf));
        if (rim_cov > 0.001) {
            let rim_rgba = select(
                vec4<f32>(1.0, 1.0, 1.0, 0.22),
                vec4<f32>(0.22, 0.74, 0.97, 0.95),
                selecting
            );
            let rim_a = rim_rgba.a * rim_cov;
            color = over_premul(vec4<f32>(rim_rgba.rgb * rim_a, rim_a), color);
        }
    }

    // Layer 3: Vector annotations mapped into active Zoom view space
    if (has_annotations) {
        var ann = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        if (zoom_mode == 0u) {
            ann = sample_ann(mpos, mon_size);
        } else if (zoom_mode == 1u) {
            let ann_1x = sample_ann(mpos, mon_size);
            let ann_zoom = sample_ann(zoomed_pos, mon_size);
            ann = mix(ann_1x, ann_zoom, lens_cov);
        }
        color = over_premul(ann, color);
    }

    // Layer 1b: Local magnifier lens outer chrome
    if (zoom_mode == 1u && zoom_open > 0.005) {
        let chrome_sdf = abs(lens_signed_distance(mpos, 1.5 * dpi_scale, dpi_scale, lens_shape));
        let outer_half = 2.25 * dpi_scale;
        let outer_cov = 1.0 - smoothstep(outer_half - 0.7, outer_half + 0.7, chrome_sdf);
        if (outer_cov > 0.001) {
            let a = 0.42 * outer_cov * zoom_open;
            color = over_premul(vec4<f32>(0.0, 0.0, 0.0, a), color);
        }

        let inner_half = 1.0 * dpi_scale;
        let inner_cov = 1.0 - smoothstep(inner_half - 0.7, inner_half + 0.7, chrome_sdf);
        if (inner_cov > 0.001) {
            let follow_tint = u.bg_extra.z > 0.5;
            let tint_rgb = select(vec3<f32>(0.22, 0.74, 0.97), vec3<f32>(0.18, 0.83, 0.75), follow_tint);
            let a = 0.88 * inner_cov * zoom_open;
            color = over_premul(vec4<f32>(tint_rgb * a, a), color);
        }
    }

    if (opaque_composite) {
        color.a = 1.0;
    }
    return clamp(color, vec4<f32>(0.0, 0.0, 0.0, 0.0), vec4<f32>(1.0, 1.0, 1.0, 1.0));
}
