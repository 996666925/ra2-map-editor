//! Sparse height numbers stay attached to real cells as the camera moves.
use super::*;
use crate::editing::MarkerLabels;

pub(super) const FULL_DETAIL_ZOOM: f32 = CELL_LABEL_ZOOM + 0.10;

pub(super) fn detail_opacity(zoom: f32) -> f32 {
    egui::remap_clamp(zoom, CELL_LABEL_ZOOM..=FULL_DETAIL_ZOOM, 0.0..=1.0)
}

#[derive(Default)]
struct Samples(HashMap<(i32, i32, u8), Sample>);

#[derive(Clone, Copy)]
struct Sample {
    at: Cell,
    level: u8,
    interior: bool,
    distance: f32,
}

struct Anchor {
    at: Cell,
    level: u8,
    min_zoom: f32,
}

pub(super) struct Labels {
    pub key: (u64, u64, u64),
    anchors: Vec<Anchor>,
    pub cells: std::collections::HashSet<Cell>,
}

impl Samples {
    fn add(&mut self, at: Cell, level: u8, interior: bool) {
        // Keep a candidate for each height, so a small plateau can be labelled
        // even when most of this block is low ground. Prefer clear interiors.
        let block = egui::vec2(180., 120.);
        let p = position(at).to_vec2() / block;
        let origin = p.floor();
        let distance = (p - origin - egui::Vec2::splat(0.5)).length_sq();
        let key = (origin.x as i32, origin.y as i32, level);
        let candidate = Sample {
            at,
            level,
            interior,
            distance,
        };
        self.0
            .entry(key)
            .and_modify(|old| {
                if (!interior, distance, at) < (!old.interior, old.distance, old.at) {
                    *old = candidate;
                }
            })
            .or_insert(candidate);
    }

    fn finish(self) -> Vec<Anchor> {
        let mut samples: Vec<_> = self.0.into_values().collect();
        samples.sort_unstable_by_key(|s| (!s.interior, s.at));
        // Thin the same set from fine to coarse. A removed cell can never
        // replace a surviving one as the camera crosses a spacing threshold.
        let mut anchors = Vec::new();
        let mut previous = CELL_LABEL_ZOOM;
        let mut zoom = 0.55;
        while previous > 0.01 {
            let mut occupied = MarkerLabels::new(Rect::EVERYTHING);
            let mut per_level = HashMap::new();
            samples.retain(|s| {
                let p = position(s.at) * zoom;
                let nearby = per_level
                    .entry(s.level)
                    .or_insert_with(|| MarkerLabels::new(Rect::EVERYTHING));
                let gap = Rect::from_center_size(p, egui::vec2(86., 46.));
                let badge = Rect::from_center_size(p, egui::vec2(38., 22.));
                if nearby.free(gap) && occupied.free(badge) {
                    nearby.reserve(gap);
                    occupied.reserve(badge);
                    true
                } else {
                    if previous < CELL_LABEL_ZOOM {
                        anchors.push(Anchor {
                            at: s.at,
                            level: s.level,
                            min_zoom: previous,
                        });
                    }
                    false
                }
            });
            previous = zoom;
            zoom = (zoom * 0.75).max(0.01);
        }
        anchors.extend(samples.into_iter().map(|s| Anchor {
            at: s.at,
            level: s.level,
            min_zoom: 0.,
        }));
        anchors.reverse();
        anchors
    }
}

impl Labels {
    pub fn new(scene: &MapScene, doc: &MapDocument, key: (u64, u64, u64)) -> Self {
        // Both rendering paths use the same whole-map anchors. A one-cell
        // border lets the four neighbour reads treat missing cells as edges.
        let cells = scene
            .cells
            .iter()
            .filter(|c| c.rx < MAX_CELL_SIDE && c.ry < MAX_CELL_SIDE);
        let (stride, rows) = cells.clone().fold((2, 2), |(w, h), c| {
            (w.max(usize::from(c.rx) + 3), h.max(usize::from(c.ry) + 3))
        });
        let index = |x: u16, y: u16| (usize::from(y) + 1) * stride + usize::from(x) + 1;
        let mut levels = vec![None; stride * rows];
        for c in cells.clone() {
            levels[index(c.rx, c.ry)] = Some(terrain_tools::value(doc, scene, [c.rx, c.ry]).level);
        }
        let mut samples = Samples::default();
        for c in cells {
            let i = index(c.rx, c.ry);
            let interior = [i - 1, i + 1, i - stride, i + stride]
                .into_iter()
                .all(|j| levels[i] == levels[j]);
            samples.add([c.rx, c.ry], levels[i].unwrap(), interior);
        }
        let anchors = samples.finish();
        let cells = anchors.iter().map(|a| a.at).collect();
        Self {
            key,
            anchors,
            cells,
        }
    }

    pub fn draw(&self, painter: &egui::Painter, rect: Rect, camera: &MapCamera) {
        self.draw_with_sketch(painter, rect, camera, None);
    }
    pub(super) fn draw_with_sketch(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        camera: &MapCamera,
        sketch: Option<&crate::editing::SketchState>,
    ) {
        let world = camera.world_rect(rect);
        for anchor in &self.anchors {
            if camera.zoom <= anchor.min_zoom {
                break;
            }
            let p = position(anchor.at);
            if !world.contains(p) {
                continue;
            }
            let center = rect.min + (p - world.min) * camera.zoom;
            let opacity = if anchor.min_zoom == 0. {
                1.
            } else {
                ((camera.zoom / anchor.min_zoom - 1.) * 6.).min(1.)
            };
            if let Some(target) = sketch.and_then(|s| s.target_height(anchor.at, anchor.level)) {
                let valid = (0..=127).contains(&target);
                badge_text(
                    painter,
                    rect,
                    center,
                    target.to_string(),
                    opacity,
                    if valid {
                        Color32::LIGHT_GREEN
                    } else {
                        Color32::LIGHT_RED
                    }
                    .gamma_multiply(opacity),
                );
                continue;
            }
            badge(
                painter,
                rect,
                center,
                anchor.level,
                opacity,
                Color32::WHITE.gamma_multiply(opacity),
            );
        }
    }
}

pub(super) fn badge(
    painter: &egui::Painter,
    rect: Rect,
    center: Pos2,
    level: u8,
    background: f32,
    color: Color32,
) {
    badge_text(
        painter,
        rect,
        center,
        (level as i8).to_string(),
        background,
        color,
    );
}
fn badge_text(
    painter: &egui::Painter,
    rect: Rect,
    center: Pos2,
    label: String,
    background: f32,
    color: Color32,
) {
    let text = painter.layout_no_wrap(label, egui::FontId::monospace(12.), Color32::PLACEHOLDER);
    let bounds = Rect::from_center_size(center, text.size() + egui::vec2(8., 2.));
    if rect.contains_rect(bounds) {
        painter.rect_filled(
            bounds,
            4.,
            Color32::from_black_alpha(160).gamma_multiply(background),
        );
        painter.galley(center - text.size() * 0.5, text, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Target, Value};

    #[test]
    fn zooming_adds_numbers_without_relocating_existing_ones() {
        let scene = crate::test_support::terrain_scene();
        let (mut editor, ctx, root) = crate::test_support::editor();
        editor.attach(&scene);
        let mut view = FlatView::default();
        view.prepare(&scene);
        let rect = Rect::from_min_size(egui::pos2(41., 37.), egui::vec2(480., 320.));
        let pointer = rect.center() + egui::vec2(63.25, -29.75);
        let mut camera = MapCamera {
            center: view.bounds.center(),
            zoom: 0.29,
        };
        let mut draw = |camera: MapCamera| {
            let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
                view.draw(ui.painter(), &scene, &editor, rect, &camera);
            });
            let mut cells = std::collections::BTreeSet::new();
            for s in output.shapes {
                if let egui::Shape::Text(t) = s.shape {
                    let p = t.pos + t.galley.size() * 0.5;
                    let world = camera.world_point(rect, p);
                    let c = &scene.cells[view.pick(world).unwrap()];
                    let at = [c.rx, c.ry];
                    assert!(position(at).distance(world) * camera.zoom < 0.01);
                    assert!(
                        cells.insert(at),
                        "duplicate label on {at:?} at zoom {}",
                        camera.zoom
                    );
                }
            }
            cells
        };
        let mut frames: Vec<(f32, std::collections::BTreeSet<Cell>)> = Vec::new();
        for step in 10..=80 {
            camera.zoom_at(rect, pointer, step as f32 / 100.);
            let cells = draw(camera);
            assert!(!cells.is_empty());
            if let Some((_, previous)) = frames.last() {
                for &at in previous {
                    let p = rect.center() + (position(at) - camera.center) * camera.zoom;
                    if rect.shrink(22.).contains(p) {
                        assert!(cells.contains(&at), "lost {at:?} at zoom {}", camera.zoom);
                    }
                }
            }
            frames.push((camera.zoom, cells));
        }
        for (zoom, expected) in frames.into_iter().rev() {
            camera.zoom_at(rect, pointer, zoom);
            assert_eq!(draw(camera), expected);
        }
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn zoomed_out_numbers_track_terrain_and_never_overlap() {
        let scene = crate::test_support::terrain_scene();
        let (mut editor, ctx, root) = crate::test_support::editor();
        editor.attach(&scene);
        let mut view = FlatView::default();
        view.prepare(&scene);
        let rect = Rect::from_min_size(egui::pos2(50., 80.), egui::vec2(800., 500.));
        let draw = |view: &mut FlatView, editor: &crate::editing::Editor, zoom| {
            let camera = MapCamera {
                center: view.bounds.center(),
                zoom,
            };
            let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
                view.draw(ui.painter(), &scene, editor, rect, &camera);
            });
            let mut numbers = Vec::new();
            let mut occupied: Vec<Rect> = Vec::new();
            for shape in output.shapes {
                let egui::Shape::Text(t) = shape.shape else {
                    continue;
                };
                let bounds = Rect::from_min_size(t.pos, t.galley.size());
                assert!(rect.contains_rect(bounds));
                assert!(!occupied.iter().any(|r| r.intersects(bounds)));
                occupied.push(bounds.expand(4.));
                let index = view
                    .pick(camera.world_point(rect, bounds.center()))
                    .unwrap();
                let cell = &scene.cells[index];
                let v =
                    terrain_tools::value(editor.document().unwrap(), &scene, [cell.rx, cell.ry]);
                assert_eq!(t.galley.text(), (v.level as i8).to_string());
                numbers.push(v.level);
            }
            numbers
        };
        let doc = editor.document_mut_for_test().unwrap();
        for c in scene.cells.iter().filter(|c| c.rx > c.ry) {
            let at = [c.rx, c.ry];
            let mut v = terrain_tools::value(doc, &scene, at);
            v.level = 12;
            doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
                .unwrap();
        }
        // Pending edits bypass the overview cache even at low zoom.
        assert!(draw(&mut view, &editor, 0.2).contains(&12));
        editor.document_mut_for_test().unwrap().commit("raise half");
        for zoom in [0.12, 0.29, 0.3, 0.5, 0.64] {
            let numbers = draw(&mut view, &editor, zoom);
            assert!(numbers.contains(&12) && numbers.iter().any(|&n| n != 12));
            view.heights = false;
            assert!(draw(&mut view, &editor, zoom).is_empty());
            view.heights = true;
        }
        assert!(editor.document_mut_for_test().unwrap().undo());
        assert!(!draw(&mut view, &editor, 0.2).contains(&12));
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}
