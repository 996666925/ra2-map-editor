//! Render routes below the other layers, then fit the portal labels around them.
use super::*;
use crate::editing::{
    MarkerBadge, MarkerIcon, MarkerLabels,
    object_markers::{INK, cell_center},
};
use egui::{Painter, Pos2, Rect, Shape, Stroke, Vec2, vec2};

const ENTRY: Color32 = Color32::from_rgb(107, 241, 164);
const EXIT: Color32 = Color32::from_rgb(255, 148, 97);
const ROUTE: Color32 = Color32::from_rgb(80, 230, 230);
const SELECTED: Color32 = Color32::from_rgb(255, 242, 96);

struct Portal {
    anchor: Rect,
    accent: Color32,
    text: Option<String>,
    selected: bool,
}

#[derive(Default)]
pub struct TunnelMarkers {
    portals: Vec<Portal>,
}

impl Editor {
    pub fn prepare_tunnels(
        &self,
        painter: &Painter,
        scene: &MapScene,
        labels: &mut MarkerLabels,
        camera: &MapCamera,
    ) -> TunnelMarkers {
        self.gesture
            .tunnel_edit
            .prepare(painter, scene, labels, camera, self)
    }
}

impl TunnelEdit {
    pub(super) fn prepare(
        &self,
        painter: &Painter,
        scene: &MapScene,
        labels: &mut MarkerLabels,
        camera: &MapCamera,
        editor: &Editor,
    ) -> TunnelMarkers {
        let mut markers = TunnelMarkers::default();
        let Some(doc) = editor
            .document()
            .filter(|_| editor.tunnels_visible || editor.tool == Tool::Tunnel)
        else {
            return markers;
        };
        let rect = labels.viewport;
        let world = camera.world_rect(rect);
        let project = |at: Cell| {
            let point = if editor.flat_view {
                crate::flat_view::position(at)
            } else {
                cell_center(
                    at,
                    ra2_map_scene::terrain_tools::value(doc, scene, at).level,
                )
            };
            rect.min + (point - world.min) * camera.zoom
        };
        let scale = camera.zoom.clamp(0.55, 1.6);
        let mut draw_route =
            |points: &[Cell], exit: Cell, facing: Option<u8>, key: &str, selected: bool| {
                let Some(&entry) = points.first() else { return };
                let color = if selected { SELECTED } else { ROUTE };
                if points.len() > 1 {
                    let path: Vec<_> = points.iter().copied().map(project).collect();
                    let width = (if selected { 3. } else { 2. }) * scale;
                    painter.add(Shape::line(path.clone(), Stroke::new(width + 1.75, INK)));
                    painter.add(Shape::line(path, Stroke::new(width, color)));
                    if let Some(direction) = facing {
                        let (dx, dy) = DIRECTIONS[usize::from(direction & 7)];
                        if let (Some(x), Some(y)) = (
                            exit[0].checked_add_signed(dx as i16),
                            exit[1].checked_add_signed(dy as i16),
                        ) {
                            facing_arrow(painter, labels, project(exit), project([x, y]), scale);
                        }
                    }
                }
                for (cell, accent, entrance) in [(entry, ENTRY, true), (exit, EXIT, false)] {
                    let at = project(cell);
                    if !rect.contains(at) || (!entrance && points.len() == 1 && entry == exit) {
                        continue;
                    }
                    let anchor = Rect::from_center_size(at, Vec2::splat(15.));
                    labels.reserve(anchor);
                    let text = (camera.zoom >= 0.32 || selected).then(|| {
                        if entrance {
                            tr!(terrain.key, key = key)
                        } else if let Some(direction) = facing {
                            tr!(
                                terrain.key_out_direction,
                                key = key,
                                direction =
                                    crate::i18n::text(DIRECTION_NAMES[usize::from(direction & 7)])
                            )
                        } else {
                            tr!(terrain.key_out, key = key)
                        }
                    });
                    markers.portals.push(Portal {
                        anchor,
                        accent,
                        text,
                        selected,
                    });
                }
            };
        let replaced = self.draft.as_ref().and_then(|d| d.replace.as_ref());
        for row in rows(doc) {
            if row.error.is_none() && Some(&row.target) != replaced {
                let selected = self.selected.as_ref() == Some(&row.target);
                draw_route(
                    &route(row.entry, &row.steps),
                    row.exit,
                    exit_facing(&row),
                    &row.key,
                    selected,
                );
            }
        }
        if let Some(draft) = &self.draft
            && let Some(&exit) = draft.points.last()
        {
            draw_route(&draft.points, exit, Some(draft.direction), "…", true);
        }
        markers
    }
}

fn facing_arrow(painter: &Painter, labels: &mut MarkerLabels, start: Pos2, end: Pos2, scale: f32) {
    let delta = end - start;
    if delta.length_sq() < 0.01 {
        return;
    }
    let unit = delta.normalized();
    let side = vec2(-unit.y, unit.x);
    // Keep the arrowhead beyond the fixed-size portal even at overview zoom.
    let tip = start + unit * delta.length().clamp(17., 42.);
    let head = tip - unit * (10. * scale);
    let wing = side * (5. * scale);
    let bounds = Rect::from_two_pos(start, tip)
        .expand(4.)
        .intersect(labels.viewport);
    if !bounds.is_positive() {
        return;
    }
    labels.reserve(bounds);
    for stroke in [
        Stroke::new(2.5 * scale + 2., INK),
        Stroke::new(2.5 * scale, EXIT),
    ] {
        painter.line_segment([start, tip], stroke);
        painter.add(Shape::line(vec![head + wing, tip, head - wing], stroke));
    }
}

impl TunnelMarkers {
    pub fn paint(self, painter: &Painter, labels: &mut MarkerLabels) {
        let mut badges = Vec::new();
        for portal in self.portals {
            let at = portal.anchor.center();
            if let Some(text) = portal.text
                && let Some(badge) = MarkerBadge::place(
                    painter,
                    labels,
                    portal.anchor,
                    None,
                    None,
                    &text,
                    portal.selected,
                )
            {
                badge.connect(painter, labels, at, 6., portal.accent);
                badges.push((badge, portal.accent));
            }
            // An open arch leaves a waypoint or a tag on the same cell visible.
            let top = at - vec2(0., 7.);
            let arch = [
                at + vec2(-7., 6.),
                at + vec2(-7., -2.),
                top - vec2(3., 0.),
                top + vec2(3., 0.),
                at + vec2(7., -2.),
                at + vec2(7., 6.),
            ];
            for stroke in [Stroke::new(4., INK), Stroke::new(2., portal.accent)] {
                painter.add(Shape::line(arch.to_vec(), stroke));
            }
        }
        for (badge, color) in badges {
            badge.paint(painter, MarkerIcon::Tunnel, color);
        }
    }
}
