use crate::engine::annotation::{
    number_badge_radius_px, AnnotationEngine, AnnotationItem, AnnotationShape, LaserStroke,
    NormPoint, LASER_TRAIL_LIFETIME_SECS,
};
use crate::state::ColorRgba;
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder,
    Pixmap, PixmapPaint, Rect, Stroke, Transform,
};

pub const HIGHLIGHTER_OPACITY: f32 = 0.38;

/// Caches the anti-aliased rasterized vector annotation layer using `AnnotationEngine::revision()`.
/// Outputs premultiplied RGBA8 pixels matching monitor resolution for GPU upload.
pub struct AnnotationLayerCache {
    pixmap: Option<Pixmap>,
    scratch: Option<Pixmap>,
    last_revision: u64,
    last_width: u32,
    last_height: u32,
    last_dpi: f32,
    has_content: bool,
}

impl AnnotationLayerCache {
    pub fn new() -> Self {
        Self {
            pixmap: None,
            scratch: None,
            last_revision: u64::MAX,
            last_width: 0,
            last_height: 0,
            last_dpi: 0.0,
            has_content: false,
        }
    }

    pub fn has_content(&self) -> bool {
        self.has_content
    }

    pub fn pixels_rgba_premul(&self) -> Option<&[u8]> {
        self.pixmap.as_ref().map(|p| p.data())
    }

    /// Synchronizes cached raster bitmap with `engine`.
    /// Returns `true` when pixels changed and must be re-uploaded to GPU texture.
    pub fn sync(
        &mut self,
        engine: &AnnotationEngine,
        width: u32,
        height: u32,
        dpi_scale: f32,
    ) -> bool {
        let w = width.max(1);
        let h = height.max(1);
        let dpi = dpi_scale.max(0.5);
        let rev = engine.revision();
        let empty =
            engine.items().is_empty() && engine.draft().is_none() && !engine.has_active_laser();

        if empty {
            if !self.has_content && self.last_width == w && self.last_height == h {
                self.last_revision = rev;
                self.last_dpi = dpi;
                return false;
            }
            if let Some(pm) = self.pixmap.as_mut() {
                pm.fill(Color::TRANSPARENT);
            }
            self.last_revision = rev;
            self.last_width = w;
            self.last_height = h;
            self.last_dpi = dpi;
            self.has_content = false;
            return true;
        }

        if self.has_content
            && self.last_revision == rev
            && self.last_width == w
            && self.last_height == h
            && (self.last_dpi - dpi).abs() < 1e-4
        {
            return false;
        }

        let need_new = self
            .pixmap
            .as_ref()
            .map(|p| p.width() != w || p.height() != h)
            .unwrap_or(true);
        if need_new {
            self.pixmap = Pixmap::new(w, h);
            self.scratch = None;
        } else if let Some(pm) = self.pixmap.as_mut() {
            pm.fill(Color::TRANSPARENT);
        }

        let Some(mut target) = self.pixmap.take() else {
            return false;
        };

        let wf = w as f32;
        let hf = h as f32;
        for item in engine.items() {
            draw_item_to_pixmap(&mut target, &mut self.scratch, item, wf, hf, dpi);
        }
        if let Some(draft) = engine.draft() {
            draw_item_to_pixmap(&mut target, &mut self.scratch, draft, wf, hf, dpi);
        }
        if !engine.laser_strokes().is_empty() {
            draw_laser_strokes_to_pixmap(&mut target, engine.laser_strokes(), wf, hf, dpi);
        }

        self.pixmap = Some(target);
        self.last_revision = rev;
        self.last_width = w;
        self.last_height = h;
        self.last_dpi = dpi;
        self.has_content = true;
        true
    }
}

fn to_skia_color(c: ColorRgba) -> Color {
    Color::from_rgba(
        c.r.clamp(0.0, 1.0),
        c.g.clamp(0.0, 1.0),
        c.b.clamp(0.0, 1.0),
        c.a.clamp(0.0, 1.0),
    )
    .unwrap_or(Color::BLACK)
}

fn make_stroke(width: f32) -> Stroke {
    Stroke {
        width: width.max(1.0),
        miter_limit: 10.0,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash: None,
    }
}

fn make_paint(color: ColorRgba) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(to_skia_color(color));
    paint.anti_alias = true;
    paint
}

fn build_smooth_path(points: &[NormPoint], w: f32, h: f32) -> Option<Path> {
    if points.is_empty() {
        return None;
    }
    let mut pb = PathBuilder::new();
    let (x0, y0) = points[0].to_px(w, h);
    pb.move_to(x0, y0);

    if points.len() == 1 {
        pb.line_to(x0 + 0.5, y0 + 0.5);
    } else if points.len() == 2 {
        let (x1, y1) = points[1].to_px(w, h);
        pb.line_to(x1, y1);
    } else {
        for i in 1..points.len() - 1 {
            let (cx, cy) = points[i].to_px(w, h);
            let (nx, ny) = points[i + 1].to_px(w, h);
            let mid_x = (cx + nx) * 0.5;
            let mid_y = (cy + ny) * 0.5;
            pb.quad_to(cx, cy, mid_x, mid_y);
        }
        let (lx, ly) = points[points.len() - 1].to_px(w, h);
        pb.line_to(lx, ly);
    }
    pb.finish()
}

fn draw_item_to_pixmap(
    target: &mut Pixmap,
    scratch: &mut Option<Pixmap>,
    item: &AnnotationItem,
    w: f32,
    h: f32,
    dpi_scale: f32,
) {
    let stroke_width = (item.stroke_width * dpi_scale).max(1.0);
    let paint = make_paint(item.color);
    let stroke = make_stroke(stroke_width);

    match &item.shape {
        AnnotationShape::Freehand {
            points,
            is_highlighter,
        } => {
            let Some(path) = build_smooth_path(points, w, h) else {
                return;
            };
            if *is_highlighter {
                let tw = target.width();
                let th = target.height();
                let need_new = scratch
                    .as_ref()
                    .map(|s| s.width() != tw || s.height() != th)
                    .unwrap_or(true);
                if need_new {
                    *scratch = Pixmap::new(tw, th);
                }
                if let Some(layer) = scratch.as_mut() {
                    layer.fill(Color::TRANSPARENT);
                    layer.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                    let composite_paint = PixmapPaint {
                        opacity: HIGHLIGHTER_OPACITY,
                        blend_mode: BlendMode::SourceOver,
                        quality: FilterQuality::Nearest,
                    };
                    target.draw_pixmap(0, 0, layer.as_ref(), &composite_paint, Transform::identity(), None);
                }
            } else {
                target.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
        AnnotationShape::Line { start, end } => {
            let (x1, y1) = start.to_px(w, h);
            let (x2, y2) = end.to_px(w, h);
            let mut pb = PathBuilder::new();
            pb.move_to(x1, y1);
            pb.line_to(x2, y2);
            if let Some(path) = pb.finish() {
                target.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
        AnnotationShape::Arrow { start, end } => {
            let (x1, y1) = start.to_px(w, h);
            let (x2, y2) = end.to_px(w, h);
            let dx = x2 - x1;
            let dy = y2 - y1;
            let len = (dx * dx + dy * dy).sqrt();
            if len < 2.0 {
                return;
            }
            let head_len = (stroke_width * 3.6).clamp(12.0, 36.0).min(len * 0.55);
            let head_half_w = head_len * 0.45;
            let ux = dx / len;
            let uy = dy / len;

            let shaft_end_x = x2 - ux * (head_len * 0.65);
            let shaft_end_y = y2 - uy * (head_len * 0.65);
            let mut shaft_pb = PathBuilder::new();
            shaft_pb.move_to(x1, y1);
            shaft_pb.line_to(shaft_end_x, shaft_end_y);
            if let Some(shaft) = shaft_pb.finish() {
                target.stroke_path(&shaft, &paint, &stroke, Transform::identity(), None);
            }

            let base_x = x2 - ux * head_len;
            let base_y = y2 - uy * head_len;
            let px = -uy * head_half_w;
            let py = ux * head_half_w;
            let mut head_pb = PathBuilder::new();
            head_pb.move_to(x2, y2);
            head_pb.line_to(base_x + px, base_y + py);
            head_pb.line_to(base_x - px, base_y - py);
            head_pb.close();
            if let Some(head) = head_pb.finish() {
                target.fill_path(&head, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        AnnotationShape::Rect { start, end } => {
            let (x1, y1) = start.to_px(w, h);
            let (x2, y2) = end.to_px(w, h);
            let left = x1.min(x2);
            let top = y1.min(y2);
            let rw = (x1.max(x2) - left).max(0.5);
            let rh = (y1.max(y2) - top).max(0.5);
            if let Some(rect) = Rect::from_xywh(left, top, rw, rh) {
                let path = PathBuilder::from_rect(rect);
                target.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
        AnnotationShape::Ellipse { start, end } => {
            let (x1, y1) = start.to_px(w, h);
            let (x2, y2) = end.to_px(w, h);
            let left = x1.min(x2);
            let top = y1.min(y2);
            let rw = (x1.max(x2) - left).max(0.5);
            let rh = (y1.max(y2) - top).max(0.5);
            if let Some(rect) = Rect::from_xywh(left, top, rw, rh) {
                if let Some(path) = PathBuilder::from_oval(rect) {
                    target.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
        AnnotationShape::NumberBadge { center, number } => {
            let (cx, cy) = center.to_px(w, h);
            let dpi = dpi_scale.max(0.5);
            let r = number_badge_radius_px(item.stroke_width, dpi);

            if let Some(shadow_rect) =
                Rect::from_xywh(cx - r - dpi, cy - r + 0.5 * dpi, (r + dpi) * 2.0, (r + dpi) * 2.0)
            {
                if let Some(shadow_oval) = PathBuilder::from_oval(shadow_rect) {
                    let spaint = make_paint(ColorRgba {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 0.34,
                    });
                    target.fill_path(&shadow_oval, &spaint, FillRule::Winding, Transform::identity(), None);
                }
            }

            if let Some(badge_rect) = Rect::from_xywh(cx - r, cy - r, r * 2.0, r * 2.0) {
                if let Some(oval) = PathBuilder::from_oval(badge_rect) {
                    target.fill_path(&oval, &paint, FillRule::Winding, Transform::identity(), None);
                    let border_paint = make_paint(ColorRgba {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.94,
                    });
                    let border_stroke = make_stroke((2.0 * dpi).max(1.2));
                    target.stroke_path(
                        &oval,
                        &border_paint,
                        &border_stroke,
                        Transform::identity(),
                        None,
                    );
                }
            }

            let luma = 0.299 * item.color.r + 0.587 * item.color.g + 0.114 * item.color.b;
            let fg = if luma > 0.68 {
                ColorRgba {
                    r: 0.06,
                    g: 0.09,
                    b: 0.16,
                    a: 1.0,
                }
            } else {
                ColorRgba {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                }
            };
            draw_vector_number_digits(target, *number, cx, cy, r, fg);
        }
    }
}

fn draw_vector_number_digits(
    target: &mut Pixmap,
    number: u32,
    cx: f32,
    cy: f32,
    badge_radius: f32,
    color: ColorRgba,
) {
    let text = number.to_string();
    let count = text.len().max(1) as f32;
    let scale_adj = if count >= 3.0 {
        0.70
    } else if count >= 2.0 {
        0.82
    } else {
        1.0
    };
    let digit_h = badge_radius * 0.95 * scale_adj;
    let digit_w = digit_h * 0.64;
    let spacing = digit_w * 1.24;
    let total_w = (count - 1.0) * spacing;
    let start_x = cx - total_w * 0.5;
    let stroke = make_stroke((badge_radius * 0.16 * scale_adj).max(1.4));
    let paint = make_paint(color);

    let add_poly = |pb: &mut PathBuilder, ox: f32, pts: &[(f32, f32)]| {
        if let Some((x0, y0)) = pts.first() {
            pb.move_to(ox + x0 * digit_w, cy + y0 * digit_h);
            for (x, y) in &pts[1..] {
                pb.line_to(ox + x * digit_w, cy + y * digit_h);
            }
        }
    };

    let mut pb = PathBuilder::new();
    for (idx, ch) in text.chars().enumerate() {
        let ox = start_x + (idx as f32) * spacing;
        match ch {
            '0' => add_poly(
                &mut pb,
                ox,
                &[
                    (0.0, -0.52),
                    (0.28, -0.34),
                    (0.32, 0.0),
                    (0.28, 0.34),
                    (0.0, 0.52),
                    (-0.28, 0.34),
                    (-0.32, 0.0),
                    (-0.28, -0.34),
                    (0.0, -0.52),
                ],
            ),
            '1' => {
                add_poly(&mut pb, ox, &[(-0.16, -0.30), (0.04, -0.52), (0.04, 0.52)]);
                add_poly(&mut pb, ox, &[(-0.22, 0.52), (0.26, 0.52)]);
            }
            '2' => add_poly(
                &mut pb,
                ox,
                &[
                    (-0.28, -0.30),
                    (-0.12, -0.52),
                    (0.16, -0.52),
                    (0.30, -0.30),
                    (0.26, -0.08),
                    (-0.30, 0.52),
                    (0.32, 0.52),
                ],
            ),
            '3' => {
                add_poly(
                    &mut pb,
                    ox,
                    &[
                        (-0.26, -0.36),
                        (0.0, -0.52),
                        (0.28, -0.34),
                        (0.28, -0.12),
                        (0.02, -0.02),
                        (-0.08, -0.02),
                    ],
                );
                add_poly(
                    &mut pb,
                    ox,
                    &[
                        (-0.08, -0.02),
                        (0.02, -0.02),
                        (0.30, 0.12),
                        (0.30, 0.36),
                        (0.0, 0.52),
                        (-0.28, 0.36),
                    ],
                );
            }
            '4' => add_poly(
                &mut pb,
                ox,
                &[(0.16, 0.52), (0.16, -0.52), (-0.32, 0.18), (0.32, 0.18)],
            ),
            '5' => add_poly(
                &mut pb,
                ox,
                &[
                    (0.28, -0.52),
                    (-0.26, -0.52),
                    (-0.28, -0.06),
                    (0.06, -0.08),
                    (0.30, 0.10),
                    (0.30, 0.34),
                    (0.04, 0.52),
                    (-0.26, 0.38),
                ],
            ),
            '6' => add_poly(
                &mut pb,
                ox,
                &[
                    (0.24, -0.44),
                    (0.0, -0.52),
                    (-0.26, -0.24),
                    (-0.30, 0.24),
                    (-0.04, 0.52),
                    (0.26, 0.36),
                    (0.28, 0.10),
                    (0.02, -0.06),
                    (-0.26, 0.08),
                ],
            ),
            '7' => add_poly(&mut pb, ox, &[(-0.30, -0.52), (0.30, -0.52), (-0.08, 0.52)]),
            '8' => add_poly(
                &mut pb,
                ox,
                &[
                    (-0.26, -0.28),
                    (0.0, -0.52),
                    (0.26, -0.28),
                    (0.0, -0.02),
                    (-0.28, 0.24),
                    (0.0, 0.52),
                    (0.28, 0.24),
                    (0.0, -0.02),
                    (-0.26, -0.28),
                ],
            ),
            '9' => add_poly(
                &mut pb,
                ox,
                &[
                    (-0.24, 0.44),
                    (0.0, 0.52),
                    (0.26, 0.24),
                    (0.30, -0.24),
                    (0.04, -0.52),
                    (-0.26, -0.36),
                    (-0.28, -0.10),
                    (-0.02, 0.06),
                    (0.26, -0.08),
                ],
            ),
            _ => {}
        }
    }
    if let Some(path) = pb.finish() {
        target.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn draw_laser_strokes_to_pixmap(
    target: &mut Pixmap,
    strokes: &[LaserStroke],
    w: f32,
    h: f32,
    dpi_scale: f32,
) {
    let dpi = dpi_scale.max(0.5);
    for stroke in strokes {
        if stroke.points.is_empty() {
            continue;
        }
        let base_w = stroke.stroke_width * dpi;

        for pair in stroke.points.windows(2) {
            let p1 = pair[0];
            let p2 = pair[1];
            let life = (1.0 - ((p1.age + p2.age) * 0.5 / LASER_TRAIL_LIFETIME_SECS))
                .clamp(0.0, 1.0);
            if life <= 0.01 {
                continue;
            }
            let fade = life * life;
            let wf = 0.25 + 0.75 * life;
            let (x1, y1) = p1.pt.to_px(w, h);
            let (x2, y2) = p2.pt.to_px(w, h);
            let mut pb = PathBuilder::new();
            pb.move_to(x1, y1);
            pb.line_to(x2, y2);
            let Some(path) = pb.finish() else {
                continue;
            };

            let glow_paint = make_paint(ColorRgba {
                a: 0.26 * fade,
                ..stroke.color
            });
            target.stroke_path(
                &path,
                &glow_paint,
                &make_stroke(base_w * 2.5 * wf),
                Transform::identity(),
                None,
            );
            let body_paint = make_paint(ColorRgba {
                a: 0.88 * fade,
                ..stroke.color
            });
            target.stroke_path(
                &path,
                &body_paint,
                &make_stroke(base_w * wf),
                Transform::identity(),
                None,
            );
            let core_paint = make_paint(ColorRgba {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.90 * fade,
            });
            target.stroke_path(
                &path,
                &core_paint,
                &make_stroke((base_w * 0.38 * wf).max(1.2 * dpi)),
                Transform::identity(),
                None,
            );
        }

        if let Some(head) = stroke.points.last() {
            let life = (1.0 - head.age / LASER_TRAIL_LIFETIME_SECS).clamp(0.0, 1.0);
            if life > 0.02 {
                let (hx, hy) = head.pt.to_px(w, h);
                let r = base_w * 0.72 * (0.45 + 0.55 * life);
                let gr = r * 1.9;
                if let Some(rect) = Rect::from_xywh(hx - gr, hy - gr, gr * 2.0, gr * 2.0) {
                    if let Some(oval) = PathBuilder::from_oval(rect) {
                        let glow = make_paint(ColorRgba {
                            a: 0.30 * life,
                            ..stroke.color
                        });
                        target.fill_path(&oval, &glow, FillRule::Winding, Transform::identity(), None);
                    }
                }
                if let Some(rect) = Rect::from_xywh(hx - r, hy - r, r * 2.0, r * 2.0) {
                    if let Some(oval) = PathBuilder::from_oval(rect) {
                        let core = make_paint(ColorRgba {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                            a: 0.95 * life,
                        });
                        target.fill_path(&oval, &core, FillRule::Winding, Transform::identity(), None);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ToolKind;

    #[test]
    fn revision_cache_skips_redundant_rasterization_and_updates_on_undo() {
        let mut eng = AnnotationEngine::new();
        let mut cache = AnnotationLayerCache::new();
        let w = 128.0;
        let h = 128.0;

        // First sync on empty sets baseline
        assert!(cache.sync(&eng, 128, 128, 1.0));
        assert!(!cache.has_content());
        assert!(!cache.sync(&eng, 128, 128, 1.0));

        eng.begin_stroke(
            ToolKind::Line,
            NormPoint::from_px(16.0, 64.0, w, h),
            ColorRgba {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
            6.0,
        );
        eng.update_stroke(NormPoint::from_px(112.0, 64.0, w, h), false, w, h);
        eng.end_stroke(w, h);

        assert!(cache.sync(&eng, 128, 128, 1.0));
        assert!(cache.has_content());
        assert!(!cache.sync(&eng, 128, 128, 1.0));

        let px = cache.pixels_rgba_premul().expect("pixmap pixels");
        let idx = (64 * 128 + 64) * 4;
        assert!(px[idx] > 200);
        assert!(px[idx + 3] > 200);

        eng.undo();
        assert!(cache.sync(&eng, 128, 128, 1.0));
        assert!(!cache.has_content());
    }

    #[test]
    fn highlighter_self_overlap_stays_uniform_at_single_layer_opacity() {
        let mut eng = AnnotationEngine::new();
        let w = 128.0;
        let h = 128.0;
        let yellow = ColorRgba {
            r: 1.0,
            g: 0.9,
            b: 0.0,
            a: 1.0,
        };
        eng.begin_stroke(
            ToolKind::Highlighter,
            NormPoint::from_px(20.0, 64.0, w, h),
            yellow,
            20.0,
        );
        // Backtrack across center multiple times inside the same stroke
        eng.update_stroke(NormPoint::from_px(100.0, 64.0, w, h), false, w, h);
        eng.update_stroke(NormPoint::from_px(25.0, 64.0, w, h), false, w, h);
        eng.update_stroke(NormPoint::from_px(105.0, 64.0, w, h), false, w, h);
        eng.end_stroke(w, h);

        let mut cache = AnnotationLayerCache::new();
        cache.sync(&eng, 128, 128, 1.0);
        let px = cache.pixels_rgba_premul().expect("pixmap pixels");
        let center_a = px[(64 * 128 + 64) * 4 + 3];
        // 0.38 * 255 = ~97; must NOT double-darken toward ~157
        assert!((center_a as i32 - 97).abs() <= 6, "alpha was {}", center_a);
    }

    #[test]
    fn rasterizes_number_badge_and_fading_laser_trail() {
        let mut eng = AnnotationEngine::new();
        let mut cache = AnnotationLayerCache::new();
        let w = 160.0;
        let h = 160.0;
        let red = ColorRgba {
            r: 0.95,
            g: 0.25,
            b: 0.25,
            a: 1.0,
        };

        eng.begin_stroke(
            ToolKind::Number,
            NormPoint::from_px(50.0, 50.0, w, h),
            red,
            4.0,
        );
        assert!(eng.end_stroke(w, h));
        assert!(cache.sync(&eng, 160, 160, 1.0));
        assert!(cache.has_content());
        let px = cache.pixels_rgba_premul().expect("pixmap");
        let badge_edge_idx = (50 * 160 + 40) * 4;
        assert!(px[badge_edge_idx + 3] > 200);

        assert!(eng.clear());
        eng.begin_laser(NormPoint::from_px(30.0, 120.0, w, h), red, 4.0);
        eng.update_laser(NormPoint::from_px(120.0, 120.0, w, h), w, h);
        eng.end_laser();
        assert!(cache.sync(&eng, 160, 160, 1.0));
        assert!(cache.has_content());

        for _ in 0..20 {
            let _ = eng.tick_laser(0.1);
        }
        assert!(cache.sync(&eng, 160, 160, 1.0));
        assert!(!cache.has_content());
    }
}
