use crate::engine::annotation::{AnnotationEngine, AnnotationItem, AnnotationShape, NormPoint};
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

    #[allow(dead_code)]
    pub fn dimensions(&self) -> (u32, u32) {
        (self.last_width.max(1), self.last_height.max(1))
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
        let empty = engine.items().is_empty() && engine.draft().is_none();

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
}
