//! Handles are laid out in screen points. Keeping the cell itself clear makes
//! it possible to pick B even a single tile away from A on a zoomed-out map.
use super::*;

const STEM: f32 = 22.;
const HIT_RADIUS: f32 = 13.;

#[derive(Clone, Copy)]
pub(super) struct Handle {
    start: bool,
    anchor: Pos2,
    center: Pos2,
}

impl Handle {
    fn place(
        rect: Rect,
        anchor: Pos2,
        start: bool,
        other_anchor: Option<Pos2>,
        other_handle: Option<Pos2>,
    ) -> Option<Self> {
        if !rect.contains(anchor) {
            return None;
        }
        let dy = if start { -STEM } else { STEM };
        let candidates = [vec2(0., dy), vec2(0., -dy), vec2(STEM, 0.), vec2(-STEM, 0.)];
        let bounds = rect.shrink(HIT_RADIUS.min(rect.width().min(rect.height()) * 0.5));
        let mut best = anchor;
        let mut separation = f32::NEG_INFINITY;
        // At a viewport corner two coincident anchors have little room.
        // Try a longer leader only when every adjacent position overlaps.
        for delta in candidates.into_iter().chain(candidates.map(|d| d * 2.)) {
            let center = bounds.clamp(anchor + delta);
            if center.distance(anchor) < STEM - 1. {
                continue;
            }
            let distance = other_handle
                .map_or(f32::INFINITY, |p| p.distance(center) - 30.)
                .min(other_anchor.map_or(f32::INFINITY, |p| p.distance(center) - 17.));
            if distance > separation {
                best = center;
                separation = distance;
            }
            if distance >= 0. {
                break;
            }
        }
        Some(Self {
            start,
            anchor,
            center: best,
        })
    }

    pub(super) fn layout(
        rect: Rect,
        a: Pos2,
        b: Option<Pos2>,
        fixed: bool,
    ) -> impl Iterator<Item = Self> {
        // A must remain a stable drag target while a provisional B follows
        // the pointer. Once committed, keep both markers clear of both cells.
        let start = Self::place(rect, a, true, if fixed { b } else { None }, None);
        let goal =
            b.and_then(|anchor| Self::place(rect, anchor, false, Some(a), start.map(|h| h.center)));
        start.into_iter().chain(goal)
    }

    fn contains(self, pointer: Pos2) -> bool {
        self.center.distance_sq(pointer) <= HIT_RADIUS * HIT_RADIUS
    }

    pub(super) fn paint(self, painter: &Painter, analysis: &Analysis) {
        let color = if self.start { START_COLOR } else { GOAL_COLOR };
        let active = analysis.picking && !analysis.sampling;
        let moving = active && analysis.drag_handle.or(analysis.repicking) == Some(self.start);
        let hover =
            active && analysis.drag_handle.is_none() && analysis.hover_handle == Some(self.start);
        let preview = moving || (!self.start && analysis.goal.is_none());
        let p = self.center;
        if self.anchor != p {
            painter.line_segment([self.anchor, p], Stroke::new(4., INK));
            painter.line_segment([self.anchor, p], Stroke::new(1.5, color));
            painter.circle(self.anchor, 3.5, color, Stroke::new(1.5, INK));
        }
        let (bg, fg) = if preview || analysis.grid.is_none() {
            (INK, color)
        } else {
            (color, INK)
        };
        if moving || hover {
            painter.circle_stroke(p, 14., Stroke::new(4., INK));
            painter.circle_stroke(
                p,
                14.,
                Stroke::new(2., if moving { color } else { Color32::WHITE }),
            );
        }
        painter.circle(p, 11., bg, Stroke::new(2., fg));
        painter.text(
            p,
            egui::Align2::CENTER_CENTER,
            if self.start { "A" } else { "B" },
            egui::FontId::proportional(14.),
            fg,
        );
    }
}

impl Analysis {
    /// Only committed handles can initiate a drag. A preview under the
    /// pointer must never intercept the click which would commit it.
    pub(in crate::map_view) fn handle_at(
        &self,
        camera: &MapCamera,
        rect: Rect,
        scene: &MapScene,
        flat: bool,
        pointer: Pos2,
    ) -> Option<bool> {
        if !rect.contains(pointer) {
            return None;
        }
        let world = camera.world_rect(rect);
        let point = |at| rect.min + (self.center_at(scene, flat, at) - world.min) * camera.zoom;
        Handle::layout(rect, point(self.start?), self.goal.map(point), true)
            .filter(|h| h.contains(pointer))
            .min_by(|a, b| {
                a.center
                    .distance_sq(pointer)
                    .total_cmp(&b.center.distance_sq(pointer))
            })
            .map(|h| h.start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_handles_stay_separate_at_the_canvas_edges() {
        let rect = Rect::from_min_size(pos2(87., 59.), vec2(310., 210.));
        for anchor in [
            rect.center(),
            rect.left_top(),
            rect.right_top(),
            rect.left_bottom(),
            rect.right_bottom(),
            rect.center_top(),
            rect.center_bottom(),
            rect.left_center(),
            rect.right_center(),
        ] {
            let mut handles = Handle::layout(rect, anchor, Some(anchor), true);
            let a = handles.next().unwrap();
            let b = handles.next().unwrap();
            for h in [a, b] {
                assert!(rect.shrink(HIT_RADIUS).contains(h.center));
                assert!(h.contains(h.center));
                assert!(!h.contains(anchor));
            }
            assert!(a.center.distance(b.center) >= HIT_RADIUS * 2.);
        }
    }

    #[test]
    fn low_zoom_handles_hit_in_screen_space_without_stealing_preview_clicks() {
        let scene = crate::test_support::terrain_scene();
        let cell = &scene.cells[scene.cells.len() / 2];
        let start = Endpoint {
            cell: [cell.rx, cell.ry],
            deck: false,
        };
        let goal = Endpoint {
            deck: true,
            ..start
        };
        let mut analysis = Analysis {
            start: Some(start),
            picking: true,
            hover: Some(goal),
            ..Default::default()
        };
        let rect = Rect::from_min_size(pos2(139., 73.), vec2(480., 360.));
        let camera = MapCamera {
            center: flat_view::position(start.cell),
            zoom: 0.0625,
        };
        let a = rect.center() - vec2(0., STEM);
        let b = rect.center() + vec2(0., STEM);
        let hit = |state: &Analysis, p| state.handle_at(&camera, rect, &scene, true, p);
        assert_eq!(hit(&analysis, a + vec2(11., 0.)), Some(true));
        assert_eq!(hit(&analysis, b), None);
        assert_eq!(hit(&analysis, rect.center()), None);
        assert_eq!(hit(&analysis, a + vec2(14., 0.)), None);
        analysis.goal = Some(goal);
        assert_eq!(hit(&analysis, a), Some(true));
        assert_eq!(hit(&analysis, b), Some(false));
        analysis.goal = Some(start);
        assert_eq!(hit(&analysis, b), Some(false));
    }

    #[test]
    fn marker_projection_uses_signed_deck_elevation() {
        let rect = Rect::from_center_size(pos2(120., 120.), vec2(220., 220.));
        let at = Endpoint {
            cell: [4, 8],
            deck: true,
        };
        let project =
            |height| rect.center() + (center(at, height, false) - center(at, 0, false)) * 0.5;
        let handles = Handle::layout(rect, project(-2), Some(project(2)), true).collect::<Vec<_>>();
        assert_eq!(handles.len(), 2);
        assert_eq!(handles[0].anchor, pos2(120., 135.));
        assert_eq!(handles[1].anchor, pos2(120., 105.));
        assert!(handles[0].center.distance(handles[1].center) >= HIT_RADIUS * 2.);
        assert!(!handles[0].contains(handles[1].anchor));
        assert!(!handles[1].contains(handles[0].anchor));
        let preview = Handle::layout(rect, project(-2), Some(project(2)), false)
            .next()
            .unwrap();
        assert_eq!(preview.center, project(-2) - vec2(0., STEM));
    }
}
