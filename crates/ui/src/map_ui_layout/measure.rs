//! Passive Alt-hover measurements in logical layout coordinates.
use super::egui;
use crate::ui_theme::{BACKGROUND, WARNING};
use egui::{Painter, Pos2, Rect, Stroke, vec2};

pub(super) fn distances(p: &Painter, origin: Pos2, scale: f32, selected: Rect, target: Rect) {
    let transform = |point: Pos2| origin + point.to_vec2() * scale;
    let stroke = Stroke::new(1., WARNING);
    let mut labels = Vec::new();
    let mut segment = |from: Pos2, to: Pos2| {
        let distance = from.distance(to).round();
        if distance < 1. {
            return;
        }
        let (a, b) = (transform(from), transform(to));
        let visible = Rect::from_two_pos(a, b).intersect(p.clip_rect());
        if visible.is_negative() {
            return;
        }
        p.line_segment([a, b], stroke);
        let tick = if a.x == b.x {
            vec2(4., 0.)
        } else {
            vec2(0., 4.)
        };
        for end in [a, b] {
            p.line_segment([end - tick, end + tick], stroke);
        }
        labels.push((visible.center(), distance));
    };
    // Show all four insets for a component inside a group or the artboard.
    if selected.contains_rect(target) || target.contains_rect(selected) {
        let inner = selected.intersect(target);
        let outer = selected.union(target);
        let center = inner.center();
        segment(inner.left_center(), egui::pos2(outer.left(), center.y));
        segment(inner.right_center(), egui::pos2(outer.right(), center.y));
        segment(inner.center_top(), egui::pos2(center.x, outer.top()));
        segment(inner.center_bottom(), egui::pos2(center.x, outer.bottom()));
    } else {
        // Closest points coincide along overlapping axes. Diagonal gaps form an L.
        let middle = selected.intersect(target).center();
        let a = selected.clamp(middle);
        let b = target.clamp(middle);
        let corner = egui::pos2(b.x, a.y);
        segment(a, corner);
        segment(corner, b);
    }
    let mut placed: Vec<Rect> = Vec::new();
    for (center, distance) in labels {
        let text = p.layout_no_wrap(
            format!("{distance:.0} px"),
            egui::FontId::monospace(11.),
            BACKGROUND,
        );
        let extent = text.size() + vec2(10., 4.);
        let clip = p.clip_rect().shrink(2.);
        let min = (center - extent * 0.5).min(clip.max - extent).max(clip.min);
        let label = Rect::from_min_size(min, extent);
        if !clip.contains_rect(label)
            || placed
                .iter()
                .any(|other| other.expand(2.).intersects(label))
        {
            continue;
        }
        p.rect_filled(label, 3., WARNING);
        p.galley(label.center() - text.size() * 0.5, text, BACKGROUND);
        placed.push(label);
    }
}
