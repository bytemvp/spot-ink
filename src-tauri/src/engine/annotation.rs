use crate::state::{ColorRgba, ToolKind};

const MAX_UNDO_HISTORY: usize = 100;
pub const LASER_TRAIL_LIFETIME_SECS: f32 = 1.4;
const MAX_ACTIVE_LASER_STROKES: usize = 16;

/// Shared screen-space radius for `NumberBadge` so D2D, tiny-skia, and eraser hit-testing align.
pub fn number_badge_radius_px(stroke_width: f32, dpi_scale: f32) -> f32 {
    (13.0 + stroke_width * 1.15).clamp(14.0, 28.0) * dpi_scale.max(0.5)
}

#[derive(Debug, Clone, Copy)]
pub struct LaserPoint {
    pub pt: NormPoint,
    pub age: f32,
}

#[derive(Debug, Clone)]
pub struct LaserStroke {
    pub color: ColorRgba,
    pub stroke_width: f32,
    pub points: Vec<LaserPoint>,
}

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
    NumberBadge {
        center: NormPoint,
        number: u32,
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
    laser_strokes: Vec<LaserStroke>,
    active_laser_drawing: bool,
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
            laser_strokes: Vec::new(),
            active_laser_drawing: false,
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

    pub fn laser_strokes(&self) -> &[LaserStroke] {
        &self.laser_strokes
    }

    pub fn has_active_laser(&self) -> bool {
        !self.laser_strokes.is_empty()
    }

    pub fn next_badge_number(&self) -> u32 {
        self.items
            .iter()
            .filter_map(|it| match it.shape {
                AnnotationShape::NumberBadge { number, .. } => Some(number),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            .saturating_add(1)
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
            ToolKind::Number => AnnotationShape::NumberBadge {
                center: start,
                number: self.next_badge_number(),
            },
            ToolKind::Pointer | ToolKind::Eraser | ToolKind::Laser => return,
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
            AnnotationShape::NumberBadge { center, .. } => {
                *center = current;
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
            AnnotationShape::NumberBadge { .. } => true,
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

    /// Starts a transient laser pointer trail that auto-fades and does not pollute undo history.
    pub fn begin_laser(&mut self, start: NormPoint, color: ColorRgba, stroke_width: f32) {
        if self.laser_strokes.len() >= MAX_ACTIVE_LASER_STROKES {
            self.laser_strokes.remove(0);
        }
        self.laser_strokes.push(LaserStroke {
            color,
            stroke_width: (stroke_width * 1.35).clamp(4.0, 20.0),
            points: vec![LaserPoint { pt: start, age: 0.0 }],
        });
        self.active_laser_drawing = true;
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn update_laser(&mut self, current: NormPoint, canvas_w: f32, canvas_h: f32) -> bool {
        if !self.active_laser_drawing {
            return false;
        }
        let Some(stroke) = self.laser_strokes.last_mut() else {
            return false;
        };
        if let Some(last) = stroke.points.last() {
            let (lx, ly) = last.pt.to_px(canvas_w, canvas_h);
            let (cx, cy) = current.to_px(canvas_w, canvas_h);
            if (cx - lx).powi(2) + (cy - ly).powi(2) < 4.0 {
                return false;
            }
        }
        stroke.points.push(LaserPoint {
            pt: current,
            age: 0.0,
        });
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub fn end_laser(&mut self) {
        if !self.active_laser_drawing {
            return;
        }
        self.active_laser_drawing = false;
        if let Some(stroke) = self.laser_strokes.last_mut() {
            if stroke.points.len() == 1 {
                let pt = stroke.points[0].pt;
                stroke.points.push(LaserPoint {
                    pt: NormPoint::new(pt.x + 0.0005, pt.y + 0.0005),
                    age: 0.0,
                });
            }
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn tick_laser(&mut self, dt_secs: f32) -> bool {
        if self.laser_strokes.is_empty() {
            return false;
        }
        let step = dt_secs.clamp(0.0, 0.1);
        for stroke in &mut self.laser_strokes {
            for p in &mut stroke.points {
                p.age += step;
            }
            stroke
                .points
                .retain(|p| p.age < LASER_TRAIL_LIFETIME_SECS);
        }
        self.laser_strokes.retain(|s| !s.points.is_empty());
        self.revision = self.revision.wrapping_add(1);
        true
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
            let radius = match item.shape {
                AnnotationShape::NumberBadge { .. } => {
                    hit_radius_px.max(number_badge_radius_px(item.stroke_width, 1.0))
                }
                _ => hit_radius_px.max(item.stroke_width * 0.6 + 4.0),
            };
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
        let had_laser = !self.laser_strokes.is_empty();
        self.laser_strokes.clear();
        self.active_laser_drawing = false;
        if self.items.is_empty() {
            if had_draft || had_laser {
                self.revision = self.revision.wrapping_add(1);
            }
            return had_laser;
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
        AnnotationShape::NumberBadge { center, .. } => {
            let (cx, cy) = center.to_px(w, h);
            ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() <= radius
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

    #[test]
    fn number_badge_auto_increments_and_resets_after_undo_and_clear() {
        let mut eng = AnnotationEngine::new();
        let w = 1920.0;
        let h = 1080.0;

        eng.begin_stroke(ToolKind::Number, NormPoint::from_px(100.0, 100.0, w, h), ColorRgba::default(), 4.0);
        assert!(eng.end_stroke(w, h));
        eng.begin_stroke(ToolKind::Number, NormPoint::from_px(250.0, 180.0, w, h), ColorRgba::default(), 4.0);
        assert!(eng.end_stroke(w, h));

        assert_eq!(eng.len(), 2);
        assert!(matches!(eng.items()[0].shape, AnnotationShape::NumberBadge { number: 1, .. }));
        assert!(matches!(eng.items()[1].shape, AnnotationShape::NumberBadge { number: 2, .. }));
        assert_eq!(eng.next_badge_number(), 3);

        assert!(eng.undo());
        assert_eq!(eng.next_badge_number(), 2);

        assert!(eng.clear());
        assert_eq!(eng.next_badge_number(), 1);
    }

    #[test]
    fn laser_trail_fades_out_and_clears_after_lifetime() {
        let mut eng = AnnotationEngine::new();
        let w = 1920.0;
        let h = 1080.0;

        eng.begin_laser(NormPoint::from_px(100.0, 100.0, w, h), ColorRgba::default(), 4.0);
        assert!(eng.update_laser(NormPoint::from_px(180.0, 140.0, w, h), w, h));
        eng.end_laser();
        assert!(eng.has_active_laser());
        // Laser strokes are ephemeral and should not enter permanent annotations or undo stack.
        assert_eq!(eng.len(), 0);
        assert!(!eng.can_undo());

        for _ in 0..20 {
            let _ = eng.tick_laser(0.1);
        }
        assert!(!eng.has_active_laser());
        assert!(!eng.tick_laser(0.016));
    }
}
