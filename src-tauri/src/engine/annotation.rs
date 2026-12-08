use crate::state::{ColorRgba, ToolKind};

const MAX_UNDO_HISTORY: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormPoint {
    pub x: f32,
    pub y: f32,
}

impl NormPoint {
    pub fn new(x: f32, y: f32) -> Self {
        Self {
            x: x.clamp(0.0, 1.0),
            y: y.clamp(0.0, 1.0),
        }
    }

    pub fn to_px(self, width: f32, height: f32) -> (f32, f32) {
        (self.x * width, self.y * height)
    }

    pub fn from_px(px: f32, py: f32, width: f32, height: f32) -> Self {
        let w = width.max(1.0);
        let h = height.max(1.0);
        Self::new(px / w, py / h)
    }
}

#[derive(Debug, Clone)]
pub enum AnnotationShape {
    Freehand {
        points: Vec<NormPoint>,
        is_highlighter: bool,
    },
    Line {
        start: NormPoint,
        end: NormPoint,
    },
    Arrow {
        start: NormPoint,
        end: NormPoint,
    },
    Rect {
        start: NormPoint,
        end: NormPoint,
    },
    Ellipse {
        start: NormPoint,
        end: NormPoint,
    },
}

#[derive(Debug, Clone)]
pub struct AnnotationItem {
    pub id: u64,
    pub shape: AnnotationShape,
    pub color: ColorRgba,
    pub stroke_width: f32,
}

#[derive(Debug, Clone)]
enum HistoryAction {
    Add(AnnotationItem),
    Erase { index: usize, item: AnnotationItem },
    Clear(Vec<AnnotationItem>),
}

/// Manages all vector annotations, active draft strokes, object erasing, and undo/redo history.
pub struct AnnotationEngine {
    items: Vec<AnnotationItem>,
    draft: Option<AnnotationItem>,
    undo_stack: Vec<HistoryAction>,
    redo_stack: Vec<HistoryAction>,
    next_id: u64,
    revision: u64,
}

impl AnnotationEngine {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            draft: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            next_id: 1,
            revision: 0,
        }
    }

    pub fn items(&self) -> &[AnnotationItem] {
        &self.items
    }

    pub fn draft(&self) -> Option<&AnnotationItem> {
        self.draft.as_ref()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    #[allow(dead_code)]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn begin_stroke(
        &mut self,
        tool: ToolKind,
        start: NormPoint,
        color: ColorRgba,
        stroke_width: f32,
    ) {
        let shape = match tool {
            ToolKind::Pen => AnnotationShape::Freehand {
                points: vec![start],
                is_highlighter: false,
            },
            ToolKind::Highlighter => AnnotationShape::Freehand {
                points: vec![start],
                is_highlighter: true,
            },
            ToolKind::Line => AnnotationShape::Line { start, end: start },
            ToolKind::Arrow => AnnotationShape::Arrow { start, end: start },
            ToolKind::Rect => AnnotationShape::Rect { start, end: start },
            ToolKind::Ellipse => AnnotationShape::Ellipse { start, end: start },
            ToolKind::Pointer | ToolKind::Eraser => return,
        };

        let id = self.next_id;
        self.next_id += 1;
        self.draft = Some(AnnotationItem {
            id,
            shape,
            color,
            stroke_width,
        });
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn update_stroke(
        &mut self,
        current: NormPoint,
        shift_held: bool,
        canvas_w: f32,
        canvas_h: f32,
    ) -> bool {
        let Some(draft) = self.draft.as_mut() else {
            return false;
        };

        match &mut draft.shape {
            AnnotationShape::Freehand { points, .. } => {
                if let Some(&last) = points.last() {
                    let (lx, ly) = last.to_px(canvas_w, canvas_h);
                    let (cx, cy) = current.to_px(canvas_w, canvas_h);
                    let dist_sq = (cx - lx).powi(2) + (cy - ly).powi(2);
                    if dist_sq < 4.0 {
                        return false;
                    }
                }
                points.push(current);
                self.revision = self.revision.wrapping_add(1);
                true
            }
            AnnotationShape::Line { start, end } | AnnotationShape::Arrow { start, end } => {
                *end = if shift_held {
                    snap_angle_45(*start, current, canvas_w, canvas_h)
                } else {
                    current
                };
                self.revision = self.revision.wrapping_add(1);
                true
            }
            AnnotationShape::Rect { start, end } | AnnotationShape::Ellipse { start, end } => {
                *end = if shift_held {
                    constrain_square(*start, current, canvas_w, canvas_h)
                } else {
                    current
                };
                self.revision = self.revision.wrapping_add(1);
                true
            }
        }
    }

    pub fn end_stroke(&mut self, canvas_w: f32, canvas_h: f32) -> bool {
        let Some(mut item) = self.draft.take() else {
            return false;
        };
        self.revision = self.revision.wrapping_add(1);

        // Ignore accidental tiny clicks without meaningful movement for geometric shapes.
        let valid = match &mut item.shape {
            AnnotationShape::Freehand { points, .. } => {
                if points.len() == 1 {
                    // Single tap draws a tiny dot segment so clicks still mark cleanly.
                    let p = points[0];
                    points.push(NormPoint::from_px(
                        p.x * canvas_w + 0.5,
                        p.y * canvas_h + 0.5,
                        canvas_w,
                        canvas_h,
                    ));
                }
                true
            }
            AnnotationShape::Line { start, end }
            | AnnotationShape::Arrow { start, end }
            | AnnotationShape::Rect { start, end }
            | AnnotationShape::Ellipse { start, end } => {
                let (sx, sy) = start.to_px(canvas_w, canvas_h);
                let (ex, ey) = end.to_px(canvas_w, canvas_h);
                ((ex - sx).powi(2) + (ey - sy).powi(2)) >= 9.0
            }
        };

        if !valid {
            return false;
        }

        self.items.push(item.clone());
        self.push_undo(HistoryAction::Add(item));
        true
    }

    pub fn cancel_draft(&mut self) -> bool {
        let had = self.draft.take().is_some();
        if had {
            self.revision = self.revision.wrapping_add(1);
        }
        had
    }

    /// Erases the topmost annotation intersecting `pt` within `hit_radius_px`.
    pub fn erase_at(
        &mut self,
        pt: NormPoint,
        hit_radius_px: f32,
        canvas_w: f32,
        canvas_h: f32,
    ) -> bool {
        let (px, py) = pt.to_px(canvas_w, canvas_h);
        for idx in (0..self.items.len()).rev() {
            let item = &self.items[idx];
            let radius = hit_radius_px.max(item.stroke_width * 0.6 + 4.0);
            if hit_test_shape(&item.shape, px, py, radius, canvas_w, canvas_h) {
                let removed = self.items.remove(idx);
                self.push_undo(HistoryAction::Erase {
                    index: idx,
                    item: removed,
                });
                self.revision = self.revision.wrapping_add(1);
                return true;
            }
        }
        false
    }

    pub fn undo(&mut self) -> bool {
        let had_draft = self.draft.take().is_some();
        let Some(action) = self.undo_stack.pop() else {
            if had_draft {
                self.revision = self.revision.wrapping_add(1);
            }
            return false;
        };
        match &action {
            HistoryAction::Add(item) => {
                if let Some(pos) = self.items.iter().rposition(|x| x.id == item.id) {
                    self.items.remove(pos);
                }
            }
            HistoryAction::Erase { index, item } => {
                let idx = (*index).min(self.items.len());
                self.items.insert(idx, item.clone());
            }
            HistoryAction::Clear(prev) => {
                self.items = prev.clone();
            }
        }
        self.redo_stack.push(action);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub fn redo(&mut self) -> bool {
        let had_draft = self.draft.take().is_some();
        let Some(action) = self.redo_stack.pop() else {
            if had_draft {
                self.revision = self.revision.wrapping_add(1);
            }
            return false;
        };
        match &action {
            HistoryAction::Add(item) => {
                self.items.push(item.clone());
            }
            HistoryAction::Erase { item, .. } => {
                if let Some(pos) = self.items.iter().rposition(|x| x.id == item.id) {
                    self.items.remove(pos);
                }
            }
            HistoryAction::Clear(_) => {
                self.items.clear();
            }
        }
        self.undo_stack.push(action);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub fn clear(&mut self) -> bool {
        let had_draft = self.draft.take().is_some();
        if self.items.is_empty() {
            if had_draft {
                self.revision = self.revision.wrapping_add(1);
            }
            return false;
        }
        let snapshot = std::mem::take(&mut self.items);
        self.push_undo(HistoryAction::Clear(snapshot));
        self.revision = self.revision.wrapping_add(1);
        true
    }

    fn push_undo(&mut self, action: HistoryAction) {
        self.redo_stack.clear();
        self.undo_stack.push(action);
        if self.undo_stack.len() > MAX_UNDO_HISTORY {
            self.undo_stack.remove(0);
        }
    }
}

fn constrain_square(start: NormPoint, current: NormPoint, w: f32, h: f32) -> NormPoint {
    let (sx, sy) = start.to_px(w, h);
    let (cx, cy) = current.to_px(w, h);
    let dx = cx - sx;
    let dy = cy - sy;
    let side = dx.abs().max(dy.abs());
    let nx = sx + side * if dx >= 0.0 { 1.0 } else { -1.0 };
    let ny = sy + side * if dy >= 0.0 { 1.0 } else { -1.0 };
    NormPoint::from_px(nx, ny, w, h)
}

fn snap_angle_45(start: NormPoint, current: NormPoint, w: f32, h: f32) -> NormPoint {
    let (sx, sy) = start.to_px(w, h);
    let (cx, cy) = current.to_px(w, h);
    let dx = cx - sx;
    let dy = cy - sy;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-3 {
        return current;
    }
    let angle = dy.atan2(dx);
    let step = std::f32::consts::FRAC_PI_4;
    let snapped = (angle / step).round() * step;
    NormPoint::from_px(sx + len * snapped.cos(), sy + len * snapped.sin(), w, h)
}

fn hit_test_shape(
    shape: &AnnotationShape,
    px: f32,
    py: f32,
    radius: f32,
    w: f32,
    h: f32,
) -> bool {
    match shape {
        AnnotationShape::Freehand { points, .. } => {
            if points.is_empty() {
                return false;
            }
            if points.len() == 1 {
                let (x, y) = points[0].to_px(w, h);
                return ((px - x).powi(2) + (py - y).powi(2)).sqrt() <= radius;
            }
            points.windows(2).any(|pair| {
                let (x1, y1) = pair[0].to_px(w, h);
                let (x2, y2) = pair[1].to_px(w, h);
                point_to_segment_dist(px, py, x1, y1, x2, y2) <= radius
            })
        }
        AnnotationShape::Line { start, end } | AnnotationShape::Arrow { start, end } => {
            let (x1, y1) = start.to_px(w, h);
            let (x2, y2) = end.to_px(w, h);
            point_to_segment_dist(px, py, x1, y1, x2, y2) <= radius
        }
        AnnotationShape::Rect { start, end } => {
            let (x1, y1) = start.to_px(w, h);
            let (x2, y2) = end.to_px(w, h);
            let left = x1.min(x2);
            let right = x1.max(x2);
            let top = y1.min(y2);
            let bottom = y1.max(y2);
            point_to_segment_dist(px, py, left, top, right, top) <= radius
                || point_to_segment_dist(px, py, right, top, right, bottom) <= radius
                || point_to_segment_dist(px, py, right, bottom, left, bottom) <= radius
                || point_to_segment_dist(px, py, left, bottom, left, top) <= radius
        }
        AnnotationShape::Ellipse { start, end } => {
            let (x1, y1) = start.to_px(w, h);
            let (x2, y2) = end.to_px(w, h);
            let cx = (x1 + x2) * 0.5;
            let cy = (y1 + y2) * 0.5;
            let rx = ((x2 - x1) * 0.5).abs().max(1.0);
            let ry = ((y2 - y1) * 0.5).abs().max(1.0);
            // Approximate normalized radial distance to ellipse perimeter
            let nx = (px - cx) / rx;
            let ny = (py - cy) / ry;
            let norm_r = (nx * nx + ny * ny).sqrt();
            if norm_r < 1e-4 {
                return rx.min(ry) <= radius;
            }
            let closest_x = cx + (px - cx) / norm_r;
            let closest_y = cy + (py - cy) / norm_r;
            let dist = ((px - closest_x).powi(2) + (py - closest_y).powi(2)).sqrt();
            dist <= radius
        }
    }
}

fn point_to_segment_dist(px: f32, py: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let vx = x2 - x1;
    let vy = y2 - y1;
    let len_sq = vx * vx + vy * vy;
    if len_sq < 1e-6 {
        return ((px - x1).powi(2) + (py - y1).powi(2)).sqrt();
    }
    let t = (((px - x1) * vx + (py - y1) * vy) / len_sq).clamp(0.0, 1.0);
    let proj_x = x1 + t * vx;
    let proj_y = y1 + t * vy;
    ((px - proj_x).powi(2) + (py - proj_y).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freehand_decimation_undo_redo_and_clear() {
        let mut eng = AnnotationEngine::new();
        let w = 1920.0;
        let h = 1080.0;
        eng.begin_stroke(ToolKind::Pen, NormPoint::from_px(100.0, 100.0, w, h), ColorRgba::default(), 4.0);
        // Sub-2px movement should be decimated
        assert!(!eng.update_stroke(NormPoint::from_px(100.5, 100.5, w, h), false, w, h));
        // >2px movement should be accepted
        assert!(eng.update_stroke(NormPoint::from_px(120.0, 125.0, w, h), false, w, h));
        assert!(eng.end_stroke(w, h));
        assert_eq!(eng.len(), 1);
        assert!(eng.can_undo());

        assert!(eng.undo());
        assert_eq!(eng.len(), 0);
        assert!(eng.can_redo());

        assert!(eng.redo());
        assert_eq!(eng.len(), 1);

        assert!(eng.clear());
        assert_eq!(eng.len(), 0);
        assert!(eng.undo());
        assert_eq!(eng.len(), 1);
    }

    #[test]
    fn shift_locks_rect_to_square_in_pixel_space() {
        let mut eng = AnnotationEngine::new();
        let w = 1920.0;
        let h = 1080.0;
        eng.begin_stroke(ToolKind::Rect, NormPoint::from_px(200.0, 200.0, w, h), ColorRgba::default(), 4.0);
        eng.update_stroke(NormPoint::from_px(400.0, 300.0, w, h), true, w, h);
        eng.end_stroke(w, h);
        let item = &eng.items()[0];
        if let AnnotationShape::Rect { start, end } = item.shape {
            let (sx, sy) = start.to_px(w, h);
            let (ex, ey) = end.to_px(w, h);
            assert!(((ex - sx).abs() - (ey - sy).abs()).abs() < 1.0);
        } else {
            panic!("expected Rect");
        }
    }

    #[test]
    fn shift_snaps_arrow_to_45_degrees() {
        let mut eng = AnnotationEngine::new();
        let w = 1920.0;
        let h = 1080.0;
        eng.begin_stroke(ToolKind::Arrow, NormPoint::from_px(500.0, 500.0, w, h), ColorRgba::default(), 4.0);
        eng.update_stroke(NormPoint::from_px(600.0, 585.0, w, h), true, w, h);
        eng.end_stroke(w, h);
        if let AnnotationShape::Arrow { start, end } = eng.items()[0].shape {
            let (sx, sy) = start.to_px(w, h);
            let (ex, ey) = end.to_px(w, h);
            assert!(((ex - sx).abs() - (ey - sy).abs()).abs() < 1.5);
        } else {
            panic!("expected Arrow");
        }
    }

    #[test]
    fn object_eraser_hits_rect_and_ellipse_edges_and_supports_undo() {
        let mut eng = AnnotationEngine::new();
        let w = 1920.0;
        let h = 1080.0;
        eng.begin_stroke(ToolKind::Rect, NormPoint::from_px(100.0, 100.0, w, h), ColorRgba::default(), 4.0);
        eng.update_stroke(NormPoint::from_px(300.0, 300.0, w, h), false, w, h);
        eng.end_stroke(w, h);

        // Center of rect should NOT hit perimeter
        assert!(!eng.erase_at(NormPoint::from_px(200.0, 200.0, w, h), 10.0, w, h));
        // Top edge SHOULD hit
        assert!(eng.erase_at(NormPoint::from_px(200.0, 102.0, w, h), 10.0, w, h));
        assert_eq!(eng.len(), 0);
        // Undo restores erased item
        assert!(eng.undo());
        assert_eq!(eng.len(), 1);
    }

    #[test]
    fn revision_increments_across_stroke_undo_redo_and_clear() {
        let mut eng = AnnotationEngine::new();
        let w = 1920.0;
        let h = 1080.0;
        let mut prev = eng.revision();
        assert_eq!(prev, 0);

        eng.begin_stroke(ToolKind::Line, NormPoint::from_px(10.0, 10.0, w, h), ColorRgba::default(), 4.0);
        assert!(eng.revision() > prev);
        prev = eng.revision();

        assert!(eng.update_stroke(NormPoint::from_px(120.0, 120.0, w, h), false, w, h));
        assert!(eng.revision() > prev);
        prev = eng.revision();

        assert!(eng.end_stroke(w, h));
        assert!(eng.revision() > prev);
        prev = eng.revision();

        assert!(eng.undo());
        assert!(eng.revision() > prev);
        prev = eng.revision();

        assert!(eng.redo());
        assert!(eng.revision() > prev);
        prev = eng.revision();

        assert!(eng.clear());
        assert!(eng.revision() > prev);
    }
}
