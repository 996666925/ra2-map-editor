use super::MarkerLabels;
use crate::ui_theme::{self, Icon};
use eframe::egui::{
    self, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, vec2,
};
use std::sync::Arc;

pub(in crate::editing) const INK: Color32 = Color32::from_rgb(12, 23, 34);
const START: Color32 = Color32::from_rgb(255, 209, 89);
const WAYPOINT: Color32 = Color32::from_rgb(95, 224, 255);
const OBJECT: Color32 = Color32::from_rgb(255, 176, 90);
const SELECTED: Color32 = Color32::from_rgb(104, 255, 186);

pub(super) struct Badge {
    pub rect: Rect,
    text: Arc<egui::Galley>,
    start: bool,
}

impl Badge {
    pub fn measure(painter: &Painter, number: &str, start: bool) -> Self {
        let text =
            painter.layout_no_wrap(number.into(), FontId::monospace(13.), Color32::PLACEHOLDER);
        Self {
            rect: Rect::NOTHING,
            text,
            start,
        }
    }

    /// Numbers sharing one cell form a single label with independent hit areas.
    /// Wrap long rows without changing the order when hovering or selecting.
    pub fn layout(
        badges: &mut [Self],
        labels: &mut MarkerLabels,
        at: Pos2,
        required: bool,
    ) -> Option<Rect> {
        let target = Rect::from_center_size(at, Vec2::splat(10.));
        let width = badges
            .iter()
            .map(|b| {
                b.text.size().x.max(9.)
                    + if b.start {
                        27.
                    } else if badges.len() > 1 {
                        9.
                    } else {
                        12.
                    }
            })
            .fold(0., f32::max);
        if badges.len() == 1 {
            let rect = labels.place(target, vec2(width, 20.), required)?;
            badges[0].rect = rect;
            return Some(rect);
        }
        // Short runs stay on one line. Aim for a 2:1 block as the stack grows,
        // and try a different aspect ratio before giving up near an edge.
        let count = badges.len();
        let limit = (((labels.viewport.width() - 4.) / width) as usize).clamp(1, count);
        let ideal = (count as f32 * 40. / width).sqrt().round() as usize;
        let preferred = ideal.max((132. / width) as usize).clamp(1, limit);
        let place = |cols: usize| {
            let rows = count.div_ceil(cols);
            let cols = count.div_ceil(rows);
            let size = vec2(width * cols as f32, 20. * rows as f32);
            labels.place(target, size, false).map(|r| (r, cols))
        };
        let (rect, cols) = [preferred, preferred.div_ceil(2), (preferred * 2).min(limit)]
            .into_iter()
            .find_map(place)?;
        for (row, items) in badges.chunks_mut(cols).enumerate() {
            let step = rect.width() / items.len() as f32;
            for (column, item) in items.iter_mut().enumerate() {
                let min = rect.min + vec2(column as f32 * step, row as f32 * 20.);
                item.rect = Rect::from_min_size(min, vec2(step, 20.));
            }
        }
        Some(rect)
    }

    pub fn paint(&self, painter: &Painter, color: Color32, focused: bool, grouped: bool) {
        let rect = self.rect;
        let (fill, fg) = if self.start || focused {
            (color, INK)
        } else {
            (INK, Color32::WHITE)
        };
        if grouped {
            if focused || self.start {
                painter.rect_filled(rect.shrink(1.), 3., fill);
            }
        } else {
            painter.rect_filled(rect.expand(1.), 5., INK);
            painter.rect(
                rect,
                4.,
                fill,
                Stroke::new(1.25, if focused { Color32::WHITE } else { color }),
                StrokeKind::Inside,
            );
        }
        let mut center = rect.center();
        if self.start {
            let icon = Rect::from_center_size(rect.left_center() + vec2(11., 0.), Vec2::splat(16.));
            ui_theme::icon(painter, icon, Icon::Flag, fg);
            center.x += 7.5;
        }
        painter.galley(center - self.text.size() * 0.5, self.text.clone(), fg);
    }
}

pub(super) fn group(painter: &Painter, rect: Rect, badges: &[Badge], color: Color32) {
    painter.rect_filled(rect.expand(1.), 5., INK);
    painter.rect_stroke(rect, 4., Stroke::new(1.25, color), StrokeKind::Inside);
    let divider = Stroke::new(1., color.gamma_multiply(0.45));
    for badge in badges {
        let part = badge.rect;
        if part.left() > rect.left() {
            let inset = vec2(0., 4.);
            painter.line_segment(
                [part.left_top() + inset, part.left_bottom() - inset],
                divider,
            );
        } else if part.top() > rect.top() {
            let inset = vec2(4., 0.);
            painter.line_segment(
                [
                    part.left_top() + inset,
                    egui::pos2(rect.right(), part.top()) - inset,
                ],
                divider,
            );
        }
    }
}

pub(super) fn waypoint_color(start: bool, selected: bool) -> Color32 {
    if selected {
        SELECTED
    } else if start {
        START
    } else {
        WAYPOINT
    }
}

pub(super) fn anchor(painter: &Painter, at: Pos2, color: Color32, focused: bool) {
    let radius = if focused { 6. } else { 4.5 };
    let corners = [Vec2::UP, Vec2::RIGHT, Vec2::DOWN, Vec2::LEFT].map(|d| at + d * radius);
    painter.add(Shape::convex_polygon(
        corners.to_vec(),
        color,
        Stroke::new(1.5, INK),
    ));
    if focused {
        painter.circle_stroke(at, 8., Stroke::new(2.5, INK));
        painter.circle_stroke(at, 8., Stroke::new(1.25, Color32::WHITE));
    }
}

pub(super) fn object_handle(
    painter: &Painter,
    origin: Pos2,
    handle: Pos2,
    zoom: f32,
    hovered: bool,
    selected: bool,
) {
    let color = if selected {
        SELECTED
    } else if hovered {
        Color32::WHITE
    } else {
        OBJECT
    };
    if origin != handle {
        painter.line_segment([origin, handle], Stroke::new(1., color));
    }
    let side = (10. * zoom).clamp(6., 10.);
    let rect = Rect::from_center_size(handle, Vec2::splat(side));
    painter.rect_filled(rect.expand(1.), 2., INK);
    let fill = if selected || hovered { color } else { INK };
    painter.rect(rect, 1., fill, Stroke::new(1.5, color), StrokeKind::Inside);
}

pub(super) fn corners(painter: &Painter, frame: Rect, color: Color32) {
    let length = (frame.width().min(frame.height()) * 0.28).clamp(4., 11.);
    for corner in [
        frame.left_top(),
        frame.right_top(),
        frame.left_bottom(),
        frame.right_bottom(),
    ] {
        let delta = frame.center() - corner;
        let inward = vec2(delta.x.signum(), delta.y.signum()) * length;
        let points = [
            corner + vec2(inward.x, 0.),
            corner,
            corner + vec2(0., inward.y),
        ];
        for stroke in [Stroke::new(3.5, INK), Stroke::new(1.75, color)] {
            painter.add(Shape::line(points.to_vec(), stroke));
        }
    }
}

pub(super) fn object_focus(
    painter: &Painter,
    labels: &mut MarkerLabels,
    bounds: Rect,
    category: &str,
    name: &str,
    selected: bool,
) {
    let color = if selected { SELECTED } else { Color32::WHITE };
    let frame =
        Rect::from_center_size(bounds.center(), bounds.size().max(Vec2::splat(12.))).expand(3.);
    corners(painter, frame, color);

    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.max_width = (labels.viewport.width() - 20.).clamp(1., 300.);
    job.append(
        category,
        0.,
        egui::TextFormat::simple(
            FontId::proportional(11.),
            if selected { SELECTED } else { OBJECT },
        ),
    );
    job.append(
        name,
        7.,
        egui::TextFormat::simple(FontId::proportional(12.), Color32::WHITE),
    );
    labels.object_name(
        painter,
        ObjectName {
            frame,
            text: painter.layout_job(job),
            color,
        },
    );
}

pub(super) struct ObjectName {
    frame: Rect,
    text: Arc<egui::Galley>,
    color: Color32,
}

impl ObjectName {
    pub(super) fn paint(self, painter: &Painter, labels: &mut MarkerLabels) {
        let size = self.text.size() + vec2(14., 7.);
        if let Some(rect) = labels.place(self.frame, size, false) {
            painter.rect(
                rect,
                4.,
                INK,
                Stroke::new(1., self.color),
                StrokeKind::Inside,
            );
            painter.galley(
                rect.center() - self.text.size() * 0.5,
                self.text,
                self.color,
            );
        }
    }
}
