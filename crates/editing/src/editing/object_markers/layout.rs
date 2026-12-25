//! Screen-space label placement. Keep the map anchor fixed, even at the edge of the canvas.
use eframe::egui::{
    self, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, vec2,
};
use std::collections::HashMap;

struct Deferred {
    slot: egui::layers::ShapeIdx,
    guides: Vec<Shape>,
    object_names: Vec<super::paint::ObjectName>,
}

/// One canvas frame's occupied areas, shared by object, waypoint and mission labels.
pub struct MarkerLabels {
    pub viewport: Rect,
    // Limit intersection tests to nearby labels on large mission maps.
    bins: HashMap<(i32, i32), Vec<Rect>>,
    deferred: Option<Deferred>,
}

fn bins(rect: Rect) -> impl Iterator<Item = (i32, i32)> {
    let bin = |v: f32| (v / 48.).floor() as i32;
    (bin(rect.left())..=bin(rect.right()))
        .flat_map(move |x| (bin(rect.top())..=bin(rect.bottom())).map(move |y| (x, y)))
}

impl MarkerLabels {
    pub fn new(viewport: Rect) -> Self {
        Self {
            viewport,
            bins: HashMap::new(),
            deferred: None,
        }
    }

    /// Place cell outlines and connectors behind the text, including numbers
    /// painted before a neighboring badge has been measured.
    pub fn begin_guides(&mut self, painter: &Painter) {
        self.deferred = Some(Deferred {
            slot: painter.add(Shape::Noop),
            guides: Vec::new(),
            object_names: Vec::new(),
        });
    }

    pub fn finish_guides(&mut self, painter: &Painter) {
        if let Some(frame) = self.deferred.take() {
            painter.set(frame.slot, Shape::Vec(frame.guides));
            for name in frame.object_names {
                name.paint(painter, self);
            }
        }
    }

    /// Place transient names after persistent badges so hovering an object
    /// beneath a tag cannot move that tag away from the pointer.
    pub(super) fn object_name(&mut self, painter: &Painter, name: super::paint::ObjectName) {
        if let Some(frame) = &mut self.deferred {
            frame.object_names.push(name);
        } else {
            name.paint(painter, self);
        }
    }

    pub fn leader(&mut self, painter: &Painter, from: Pos2, to: Pos2, color: Color32) {
        let lines = [
            Shape::line_segment([from, to], Stroke::new(3., super::paint::INK)),
            Shape::line_segment([from, to], Stroke::new(1.25, color)),
        ];
        for line in lines {
            self.guide(painter, line);
        }
    }

    pub fn guide(&mut self, painter: &Painter, shape: Shape) {
        if let Some(frame) = &mut self.deferred {
            frame.guides.push(shape);
        } else {
            painter.add(shape);
        }
    }

    pub fn reserve(&mut self, rect: Rect) {
        let rect = rect.expand(2.);
        for bin in bins(rect) {
            self.bins.entry(bin).or_default().push(rect);
        }
    }

    pub(crate) fn free(&self, rect: Rect) -> bool {
        !bins(rect).any(|key| {
            self.bins
                .get(&key)
                .is_some_and(|items| items.iter().any(|r| r.intersects(rect)))
        })
    }

    /// A neighboring waypoint can end up right under a handle when zoomed out.
    pub(in crate::editing) fn place_handle(&mut self, origin: Pos2, preferred: Pos2) -> Pos2 {
        let size = Vec2::splat(10.);
        let rect = Rect::from_center_size(preferred, size);
        if (!self.viewport.contains_rect(rect) || !self.free(rect))
            && let Some(alternate) = self.place(Rect::from_center_size(origin, size), size, false)
        {
            return alternate.center();
        }
        self.reserve(rect);
        preferred
    }

    /// Keep terrain instructions and validation errors clear of nearby labels.
    pub(in crate::editing) fn terrain_hint(
        &mut self,
        painter: &Painter,
        text: &str,
        color: Color32,
    ) {
        let area = self.viewport.shrink(10.);
        if let Some(rect) = Self::caption(painter, area, Align2::LEFT_TOP, text, color) {
            self.reserve(rect);
        }
    }

    /// A fixed canvas caption, such as a layer name or a tool hint.
    pub fn caption(
        painter: &Painter,
        bounds: Rect,
        align: Align2,
        text: &str,
        color: Color32,
    ) -> Option<Rect> {
        if bounds.width() < 24. || bounds.height() < 20. || text.is_empty() {
            return None;
        }
        let mut job = egui::text::LayoutJob::simple_singleline(
            text.into(),
            FontId::proportional(12.),
            Color32::PLACEHOLDER,
        );
        job.wrap.max_width = bounds.width() - 14.;
        job.wrap.max_rows = match align {
            Align2::LEFT_TOP if bounds.height() >= 58. => 3,
            Align2::LEFT_TOP | Align2::LEFT_BOTTOM if bounds.height() >= 40. => 2,
            _ => 1,
        };
        job.wrap.break_anywhere = job.wrap.max_rows == 1;
        let galley = painter.layout_job(job);
        let size = (galley.size() + vec2(14., 6.))
            .max(vec2(0., 20.))
            .min(bounds.size());
        let rect = align.align_size_within_rect(size, bounds);
        painter.rect(
            rect,
            4.,
            super::paint::INK,
            Stroke::new(1.25, color),
            StrokeKind::Inside,
        );
        painter.galley(rect.center() - galley.size() * 0.5, galley, Color32::WHITE);
        Some(rect)
    }

    pub fn place(&mut self, target: Rect, size: Vec2, required: bool) -> Option<Rect> {
        self.find_place(target, size, required, false)
    }

    /// Don't force a tag far away just to clear a large building's full
    /// transparent sprite bounds. Let the caller retry around its actual cell.
    pub(super) fn place_near(&mut self, target: Rect, size: Vec2) -> Option<Rect> {
        self.find_place(target, size, false, true)
    }

    fn find_place(
        &mut self,
        target: Rect,
        size: Vec2,
        required: bool,
        near_only: bool,
    ) -> Option<Rect> {
        let offset = (target.size() + size) * 0.5 + Vec2::splat(4.);
        let dx = vec2(offset.x, 0.);
        let dy = vec2(0., offset.y);
        // Leave a full label width/height when adjacent anchors block the
        // positions closest to the target.
        let sx = vec2(offset.x.max(size.x + 4.), 0.);
        let sy = vec2(0., offset.y.max(size.y + 4.));
        let bounds = self.viewport.shrink(2.).shrink2(size * 0.5);
        if bounds.is_negative() {
            return required.then(|| Rect::from_center_size(self.viewport.center(), size));
        }
        let candidate = |d| Rect::from_center_size(bounds.clamp(target.center() + d), size);
        let shift = vec2(size.x * 0.34, 0.);
        let near = [-dy, dy, dx, -dx, dx - dy, -dx - dy, dx + dy, -dx + dy];
        let sides = [sx, -sx, sx - sy, -sx - sy, sx + sy, -sx + sy];
        // Look one row further out at a time. Sliding a long label over
        // the anchor is less disruptive than a connector a full badge wide.
        let rows = [dy + sy, dy + sy * 2.].into_iter().flat_map(|offset| {
            [-offset, offset]
                .into_iter()
                .flat_map(move |y| [y, y + shift, y - shift, y + dx, y - dx, y + sx, y - sx])
        });
        let slide = [shift - dy, -shift - dy, shift + dy, -shift + dy];
        let free = near
            .into_iter()
            .chain(sides.into_iter().filter(|_| size.x <= 48.))
            .chain(slide)
            .chain(rows)
            .chain(sides.into_iter().filter(|_| size.x > 48.))
            .take(if near_only { near.len() } else { usize::MAX })
            .map(candidate)
            .find(|rect| !rect.intersects(target) && self.free(*rect));
        let rect = free.or_else(|| required.then(|| candidate(-dy)))?;
        self.reserve(rect);
        Some(rect)
    }
}
