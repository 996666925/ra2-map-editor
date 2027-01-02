//! Read-only map overlays. The projected mask and hit testing use the same
//! signed layer heights. Camera motion only moves the cached textured quads.
use super::{Analysis, Layer, Pick};
use crate::{camera::MapCamera, flat_view, map::MapScene, ui_theme as theme};
use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};
use ra2_map_scene::navigation::{Endpoint, Grid, Outcome, Search};
use std::sync::{Arc, Weak};
use vera20k_core::map::terrain::{HEIGHT_STEP, screen_to_iso};

mod handles;
mod mask;

const INK: Color32 = theme::BACKGROUND;
pub(super) const START_COLOR: Color32 = theme::MINT;
pub(super) const GOAL_COLOR: Color32 = theme::WARNING;
const PATH: Color32 = Color32::from_rgb(255, 223, 126);
const UNKNOWN: Color32 = Color32::from_rgb(216, 161, 255);

#[derive(Default)]
pub(super) struct Cache {
    grid: Weak<Grid>,
    search: Option<Weak<Search>>,
    mode: Option<(Layer, Pick, bool)>,
    tiles: Vec<mask::Tile>,
}

fn center(at: Endpoint, height: i16, flat: bool) -> Pos2 {
    let mut p = flat_view::position(at.cell);
    if !flat {
        p.y -= f32::from(height) * HEIGHT_STEP;
    }
    p
}

/// The deck and the terrain under the cursor need not have the same logical
/// coordinates. Scan the narrow column of possible projected diamonds in
/// front-to-back order instead of scanning every bridge on every hover.
fn deck_hit(world: Pos2, height_at: impl Fn(Endpoint) -> Option<i16>) -> Option<Endpoint> {
    use vera20k_core::util::lepton::BRIDGE_DECK_HEIGHT_LEVELS;
    let (x, y) = screen_to_iso(world.x, world.y);
    let max_height = i16::from(i8::MAX) + BRIDGE_DECK_HEIGHT_LEVELS as i16;
    for height in (i16::from(i8::MIN)..=max_height).rev() {
        let shift = f32::from(height) * 0.5;
        let rx = (x + shift).round();
        let ry = (y + shift).round();
        if rx < 0. || ry < 0. {
            break;
        }
        let at = Endpoint {
            cell: [rx as u16, ry as u16],
            deck: true,
        };
        if height_at(at) == Some(height) {
            return Some(at);
        }
    }
    None
}

impl Analysis {
    pub(in crate::map_view) fn pick_at(
        &self,
        scene: &MapScene,
        flat: Option<&flat_view::FlatView>,
        world: Pos2,
    ) -> Option<Endpoint> {
        // An author can click before the first projection finishes. Use the
        // published scene's bridge geometry until the analysis grid arrives.
        let deck_height = |at: Endpoint| match self.grid.as_deref() {
            Some(grid) => grid.node(at).map(|n| n.height),
            None => scene
                .resolved_terrain()?
                .corrected_high_bridge_deck_level(at.cell.into()),
        };
        if flat.is_none()
            && self.pick != Pick::Ground
            && let Some(deck) = deck_hit(world, deck_height)
        {
            return Some(deck);
        }
        let index = match flat {
            Some(view) => view.pick(world)?,
            None => scene.pick(world)?,
        };
        let cell = scene.cells.get(index)?;
        let mut at = Endpoint {
            cell: [cell.rx, cell.ry],
            deck: false,
        };
        at.deck = flat.is_some()
            && self.pick != Pick::Ground
            && deck_height(Endpoint { deck: true, ..at }).is_some();
        if self.pick == Pick::Deck && !at.deck {
            return None;
        }
        Some(at)
    }

    pub(in crate::map_view) fn center_at(
        &self,
        scene: &MapScene,
        flat: bool,
        at: Endpoint,
    ) -> Pos2 {
        let z = self
            .grid
            .as_ref()
            .and_then(|grid| grid.node(at))
            .map(|n| n.height)
            .or_else(|| {
                let [x, y] = at.cell;
                let terrain = scene.resolved_terrain()?;
                if at.deck
                    && let Some(z) = terrain.corrected_high_bridge_deck_level((x, y))
                {
                    return Some(z);
                }
                terrain.cell(x, y).map(|c| i16::from(c.level as i8))
            });
        center(at, z.unwrap_or_default(), flat)
    }

    pub(in crate::map_view) fn paint(
        &mut self,
        painter: &Painter,
        camera: &MapCamera,
        rect: Rect,
        scene: &MapScene,
        flat: bool,
    ) {
        let world = camera.world_rect(rect);
        let project = |p: Pos2| rect.min + (p - world.min) * camera.zoom;
        let moving_start = self.picking
            && !self.sampling
            && self.drag_handle.or(self.repicking) == Some(true)
            && self.hover.is_some()
            && self.hover != self.start;
        if let Some(grid) = self.grid.as_ref().filter(|_| self.layer != Layer::Off) {
            let search = self
                .search
                .as_ref()
                .filter(|_| self.layer == Layer::Reachable);
            let mode = Some((self.layer, self.pick, flat));
            if self.drawing.mode != mode
                || self.drawing.grid.as_ptr() != Arc::as_ptr(grid)
                || self.drawing.search.as_ref().map(Weak::as_ptr) != search.map(Arc::as_ptr)
            {
                self.drawing = Cache {
                    grid: Arc::downgrade(grid),
                    search: search.map(Arc::downgrade),
                    mode,
                    tiles: mask::build(
                        painter.ctx(),
                        grid,
                        search.map(Arc::as_ref),
                        flat,
                        self.pick,
                    ),
                };
            }
            // A different start invalidates the old reachable area. Keep the
            // cached texture for Escape, but don't present it as a preview.
            if !moving_start || search.is_none() {
                for tile in &self.drawing.tiles {
                    if world.intersects(tile.bounds) {
                        tile.draw(painter, world, project, camera.zoom, self.opacity);
                    }
                }
            }
        } else if self.drawing.mode.is_some() {
            self.drawing = Cache::default();
        }

        let point = |at| project(self.center_at(scene, flat, at));
        if self.picking
            && (self.hover_handle.is_none() || self.drag_handle.is_some())
            && let Some(hover) = self.hover
        {
            let p = point(hover);
            let color = self.hover_color(hover, moving_start);
            let points = [[0., -15.], [30., 0.], [0., 15.], [-30., 0.], [0., -15.]]
                .map(|[x, y]| p + vec2(x, y) * camera.zoom.max(0.36));
            painter.line(points.to_vec(), Stroke::new(4., INK));
            painter.line(points.to_vec(), Stroke::new(2., color));
        }
        let Some(start) = self.start else { return };
        // Moving A would require another search. Preview only the guide and
        // handle until release, keeping the old tree available for Escape.
        let start = if moving_start {
            self.hover.unwrap_or(start)
        } else {
            start
        };
        let a = point(start);
        let b = self.target().map(point);
        if let Some(b) = b {
            let guide = match self.route.as_ref().map(|r| r.outcome) {
                _ if moving_start => START_COLOR,
                Some(Outcome::Indeterminate) => UNKNOWN,
                None | Some(Outcome::Reached) => Color32::from_white_alpha(200),
                _ => theme::ERROR,
            };
            dash(
                painter,
                a,
                b,
                Stroke::new(3.5, Color32::from_black_alpha(160)),
            );
            dash(painter, a, b, Stroke::new(1.5, guide));
            if !moving_start && let (Some(route), Some(grid)) = (&self.route, &self.grid) {
                if route.outcome == Outcome::Reached {
                    if route.points.first() == Some(&start)
                        && route.points.last().copied() == self.target()
                    {
                        path(painter, grid, &route.points, point);
                    }
                } else if let Some((at, _)) = self.barrier {
                    let radius = (16. * camera.zoom).clamp(15., 30.);
                    let p = point(at);
                    painter.circle_stroke(p, radius, Stroke::new(5., INK));
                    painter.circle_stroke(p, radius, Stroke::new(2.5, guide));
                }
            }
        }
        for handle in handles::Handle::layout(rect, a, b, self.goal.is_some()) {
            handle.paint(painter, self);
        }
    }

    fn hover_color(&self, at: Endpoint, moving_start: bool) -> Color32 {
        use ra2_map_scene::navigation::Reason;
        if self.sampling {
            return theme::BLUE;
        }
        let Some(grid) = &self.grid else {
            return Color32::WHITE;
        };
        if !moving_start && let Some(search) = &self.search {
            return match search.status(grid, at) {
                Outcome::Reached => START_COLOR,
                Outcome::Indeterminate => UNKNOWN,
                _ => theme::ERROR,
            };
        }
        match grid.node(at).map(|n| n.reason) {
            Some(Reason::Open) => START_COLOR,
            Some(Reason::Unknown) => UNKNOWN,
            Some(Reason::Conditional) => theme::WARNING,
            _ => theme::ERROR,
        }
    }
}

// Clip before dashing. A maximally zoomed straight guide can span hundreds
// of thousands of points even with only a few hundred points on screen.
fn dash(painter: &Painter, a: Pos2, b: Pos2, stroke: Stroke) {
    let rect = painter.clip_rect().expand(2.);
    let delta = b - a;
    let (mut lo, mut hi) = (0f32, 1f32);
    for axis in 0..2 {
        if delta[axis] == 0. {
            if a[axis] < rect.min[axis] || a[axis] > rect.max[axis] {
                return;
            }
            continue;
        }
        let t0 = (rect.min[axis] - a[axis]) / delta[axis];
        let t1 = (rect.max[axis] - a[axis]) / delta[axis];
        lo = lo.max(t0.min(t1));
        hi = hi.min(t0.max(t1));
    }
    if lo < hi && delta.length_sq() > 0. {
        painter.extend(Shape::dashed_line(
            &[a + delta * lo, a + delta * hi],
            stroke,
            6.,
            5.,
        ));
    }
}

fn path(painter: &Painter, grid: &Grid, route: &[Endpoint], point: impl Fn(Endpoint) -> Pos2) {
    let clip = painter.clip_rect().expand(8.);
    // Place the first arrow early, even for a one-cell route. Further arrows
    // are spaced in screen points to keep the overview readable.
    let mut distance = 56.;
    let mut strokes = Vec::new();
    let mut arrows = Vec::new();
    for &[from, to] in route.array_windows::<2>() {
        let a = point(from);
        let b = point(to);
        if a == b || !clip.intersects(Rect::from_two_pos(a, b)) {
            continue;
        }
        let tube = grid.tubes.get(&from).is_some_and(|t| t.exit == to);
        if tube {
            dash(painter, a, b, Stroke::new(5., INK));
            dash(painter, a, b, Stroke::new(3., PATH));
        } else {
            strokes.push([a, b]);
        }
        distance += a.distance(b);
        if distance >= 76. || tube {
            let dir = (b - a).normalized();
            let arrow = if tube {
                a + dir * (a.distance(b) * 0.5).min(24.)
            } else {
                a.lerp(b, 0.5)
            };
            let tip = arrow + dir * 3.5;
            let base = tip - dir * 7.;
            let wing = dir.rot90() * 4.5;
            arrows.push([base + wing, tip, base - wing]);
            distance = 0.;
        }
    }
    for stroke in [Stroke::new(5.5, INK), Stroke::new(3., PATH)] {
        painter.extend(
            strokes
                .iter()
                .map(|&pair| Shape::line_segment(pair, stroke)),
        );
        painter.extend(arrows.iter().map(|pts| Shape::line(pts.to_vec(), stroke)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deck_hit_matches_signed_projection_and_rejects_neighbour() {
        let at = Endpoint {
            cell: [4, 10],
            deck: true,
        };
        for z in [-128, -3, 5, 131] {
            let height = |e: Endpoint| (e == at).then_some(z);
            let p = center(at, z, false);
            assert_eq!(deck_hit(p + vec2(10., -9.), height), Some(at));
            assert_eq!(deck_hit(p + vec2(10., -11.), height), None);
            assert_eq!(center(at, z, true), flat_view::position(at.cell));
        }
    }

    #[test]
    fn deck_hit_prefers_frontmost_projection() {
        let near = Endpoint {
            cell: [15, 18],
            deck: true,
        };
        let far = Endpoint {
            cell: [14, 17],
            deck: true,
        };
        let p = center(far, 4, false);
        assert_eq!(p, center(near, 6, false));
        let height = |at| match at {
            e if e == near => Some(6),
            e if e == far => Some(4),
            _ => None,
        };
        assert_eq!(deck_hit(p, height), Some(near));
    }

    #[test]
    fn terrain_and_flat_picks_agree_at_a_ground_cell() {
        let scene = crate::test_support::terrain_scene();
        let mut flat = flat_view::FlatView::default();
        flat.prepare(&scene);
        let mut analysis = Analysis::default();
        let cell = &scene.cells[scene.cells.len() / 2];
        let at = Endpoint {
            cell: [cell.rx, cell.ry],
            deck: false,
        };
        // The fixture's TMP only has opaque pixels in row 0 of a 4×2 image.
        let terrain_pixel = scene.cell_rect(cell).unwrap().min + vec2(1.5, 0.5);
        let views = [
            (None, terrain_pixel),
            (Some(&flat), analysis.center_at(&scene, true, at)),
        ];
        for (view, p) in views {
            assert_eq!(analysis.pick_at(&scene, view, p), Some(at));
        }
        analysis.grid = Some(Arc::new(Grid::new(40, 40)));
        analysis.pick = Pick::Deck;
        for (view, p) in views {
            assert_eq!(analysis.pick_at(&scene, view, p), None);
        }
    }

    #[test]
    fn long_guide_only_generates_visible_dashes() {
        let ctx = egui::Context::default();
        let frame = crate::test_support::run_ui(&ctx, egui::RawInput::default(), |ui| {
            let painter = ui.painter_at(Rect::from_min_size(pos2(10., 10.), vec2(180., 80.)));
            let stroke = Stroke::new(1., PATH);
            dash(&painter, pos2(-100_000., 50.), pos2(100_000., 50.), stroke);
            dash(
                &painter,
                pos2(-100_000., 150.),
                pos2(100_000., 150.),
                stroke,
            );
        });
        let count = frame
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, Shape::LineSegment { .. }))
            .count();
        assert!((15..=18).contains(&count), "visible dashes: {count}");
    }
}
