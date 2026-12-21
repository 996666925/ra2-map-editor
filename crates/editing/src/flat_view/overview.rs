//! Below grid scale each flat cell is one nearest-filtered texel. Project the
//! texture along the two isometric axes so picking and painting stay aligned.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Key {
    pub document: u64,
    pub edits: u64,
    pub scene: u64,
    pub templates: bool,
}

pub(super) struct Overview {
    pub key: Key,
    texture: egui::TextureHandle,
    edges: Vec<([Pos2; 2], Stroke)>,
    overlays: Vec<Pos2>,
}

impl Overview {
    pub fn new(ctx: &egui::Context, scene: &MapScene, doc: &MapDocument, key: Key) -> Self {
        // Bound storage to the same map grid used by the detailed view.
        let cells = scene
            .cells
            .iter()
            .enumerate()
            .filter(|(_, c)| c.rx < MAX_CELL_SIDE && c.ry < MAX_CELL_SIDE);
        let [width, height] = cells.clone().fold([1, 1], |[w, h], (_, c)| {
            [w.max(usize::from(c.rx) + 1), h.max(usize::from(c.ry) + 1)]
        });
        let mut image = egui::ColorImage::filled([width, height], Color32::TRANSPARENT);
        let mut values = vec![None; width * height];
        let mut overlays = Vec::new();
        for (index, cell) in cells.clone() {
            let at = [cell.rx, cell.ry];
            let [x, y] = at.map(usize::from);
            let v = terrain_tools::value(doc, scene, at);
            values[y * width + x] = Some(v);
            image[(x, y)] = cell_color(scene, index, v);
            if doc.overlay(at).0 != NO_OVERLAY_ID {
                overlays.push(position(at) + egui::vec2(10., 0.));
            }
        }
        let mut edges = Vec::new();
        for (_, cell) in cells {
            let at = [cell.rx, cell.ry];
            let [x, y] = at.map(usize::from);
            let v = values[y * width + x].unwrap();
            let own = key.templates.then(|| template_id(scene, at, v)).flatten();
            for (edge, [dx, dy]) in NEIGHBORS.into_iter().enumerate() {
                let neighbor = [(x as i32 + dx) as u16, (y as i32 + dy) as u16];
                let [nx, ny] = neighbor.map(usize::from);
                let n = if nx < width && ny < height {
                    values[ny * width + nx]
                } else {
                    None
                };
                if let Some(stroke) = edge_stroke(scene, v.level, own, neighbor, n) {
                    // Keep only the first two directions for shared edges. Plain
                    // cells never draw their side of a same-level template border.
                    if edge >= 2
                        && n.is_some_and(|other| {
                            other.level != v.level || template_id(scene, neighbor, other).is_some()
                        })
                    {
                        continue;
                    }
                    let p = diamond(position(at), 1.);
                    edges.push(([p[edge], p[(edge + 1) % 4]], stroke));
                }
            }
        }
        let texture = ctx.load_texture("flat-terrain", image, egui::TextureOptions::NEAREST);
        Self {
            key,
            texture,
            edges,
            overlays,
        }
    }

    pub fn draw(&self, painter: &egui::Painter, rect: Rect, camera: &MapCamera) {
        let world = camera.world_rect(rect);
        let project = |p: Pos2| rect.min + (p - world.min) * camera.zoom;
        let [w, h] = self.texture.resolution().map(|size| size as u16);
        let mut mesh = egui::Mesh::with_texture(self.texture.id());
        // The origin is the top tip of cell (0,0), half a texel before
        // its centre along each of the two axes.
        for ([x, y], uv) in [
            ([0, 0], [0., 0.]),
            ([w, 0], [1., 0.]),
            ([0, h], [0., 1.]),
            ([w, h], [1., 1.]),
        ] {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: project(position([x, y]) - egui::vec2(0., 15.)),
                uv: uv.into(),
                color: Color32::WHITE,
            });
        }
        mesh.indices.extend([0, 1, 2, 2, 1, 3]);
        painter.add(egui::Shape::mesh(mesh));
        let margin = world.expand(2. / camera.zoom);
        painter.extend(
            self.edges
                .iter()
                .filter(|(line, _)| margin.intersects(Rect::from_two_pos(line[0], line[1])))
                .map(|(line, stroke)| egui::Shape::line_segment(line.map(project), *stroke)),
        );
        painter.extend(
            self.overlays
                .iter()
                .filter(|&&p| margin.contains(p))
                .map(|&p| egui::Shape::circle_filled(project(p), 1., Color32::LIGHT_RED)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Target, Value};
    use ra2_map_assets::catalog::{TerrainSubtile, TerrainTemplate};

    #[test]
    fn shared_edges_draw_once_and_one_sided_template_borders_survive() {
        let mut scene = crate::test_support::terrain_scene();
        let palette = std::sync::Arc::get_mut(&mut scene.palette).unwrap();
        palette.raw_ids.insert(1001, 101);
        let subtile = TerrainSubtile {
            height: 0,
            slope: 0,
            terrain: 0,
        };
        palette.templates.insert(
            (101, 0),
            TerrainTemplate {
                width: 2,
                height: 1,
                cells: vec![Some(subtile); 2],
            },
        );
        let ctx = egui::Context::default();
        let edges = |doc: &MapDocument, templates| {
            let key = Key {
                document: doc.id,
                edits: doc.edit_revision(),
                scene: 0,
                templates,
            };
            Overview::new(&ctx, &scene, doc, key).edges
        };
        let mut doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
        let left = [20, 20];
        let right = [21, 20];
        let mut v = doc.terrain(left).unwrap();
        v.tile = 1001;
        v.sub = 0;
        for at in [left, right] {
            doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
                .unwrap();
        }
        // Two different anchors share one edge and have six borders with plain cells.
        let separate = edges(&doc, true);
        assert_eq!(separate.len(), 7);
        let p = diamond(position(left), 1.);
        for i in 0..4 {
            let [a, b] = [p[i], p[(i + 1) % 4]];
            assert_eq!(
                separate
                    .iter()
                    .filter(|(line, _)| *line == [a, b] || *line == [b, a])
                    .count(),
                1
            );
        }
        v.sub = 1;
        doc.set(Target::Terrain(right), Some(Value::Terrain(v)))
            .unwrap();
        assert_eq!(edges(&doc, true).len(), 6);
        v.level += 1;
        doc.set(Target::Terrain(right), Some(Value::Terrain(v)))
            .unwrap();
        assert_eq!(edges(&doc, false).len(), 4);
        assert_eq!(edges(&doc, true).len(), 7);
    }

    #[test]
    fn panning_reuses_the_projected_grid_and_edits_refresh_its_annotations() {
        let scene = crate::test_support::terrain_scene();
        let (mut editor, ctx, root) = crate::test_support::editor();
        editor.attach(&scene);
        let mut view = FlatView::default();
        view.prepare(&scene);
        let at = [20, 20];
        let rect = Rect::from_min_size(egui::pos2(70., 50.), egui::vec2(640., 480.));
        let mut camera = MapCamera {
            center: position(at),
            zoom: 0.23,
        };
        let draw = |view: &mut FlatView, editor: &crate::editing::Editor, camera: MapCamera| {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                view.draw(ui.painter(), &scene, editor, rect, &camera);
            });
            let overview = view.overview.as_ref().unwrap();
            let id = overview.texture.id();
            let mesh = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Mesh(m) if m.texture_id == id => Some(m),
                    _ => None,
                })
                .unwrap();
            let [w, h] = overview.texture.resolution().map(|n| n as f32);
            let [a, b, c, _] = mesh.vertices.as_slice() else {
                panic!("expected one textured quad")
            };
            for cell in [at, [18, 21], [23, 19]] {
                let [x, y] = cell.map(|n| f32::from(n) + 0.5);
                let center = a.pos + (b.pos - a.pos) * (x / w) + (c.pos - a.pos) * (y / h);
                assert_eq!(
                    view.pick(camera.world_point(rect, center)),
                    view.cell_index(cell)
                );
            }
            let color = output.textures_delta.set.get(&id).map(|uploads| {
                let delta = &uploads[0];
                let egui::ImageData::Color(image) = &delta.image;
                assert_eq!(image[(0, 0)], Color32::TRANSPARENT);
                image[(20, 20)]
            });
            output.textures_delta.clear();
            color
        };
        let original = draw(&mut view, &editor, camera).unwrap();
        camera.center += egui::vec2(137.37, -81.25);
        assert_eq!(draw(&mut view, &editor, camera), None);
        let doc = editor.document_mut_for_test().unwrap();
        let mut v = doc.terrain(at).unwrap();
        v.level += 1;
        doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
            .unwrap();
        doc.set(Target::Overlay(at), Some(Value::Overlay(0, 0)))
            .unwrap();
        doc.commit("raise and mark");
        assert_ne!(draw(&mut view, &editor, camera).unwrap(), original);
        let updated = view.overview.as_ref().unwrap();
        assert!(!updated.edges.is_empty());
        assert_eq!(updated.overlays, [position(at) + egui::vec2(10., 0.)]);
        assert!(editor.document_mut_for_test().unwrap().undo());
        assert_eq!(draw(&mut view, &editor, camera), Some(original));
        assert!(view.overview.as_ref().unwrap().overlays.is_empty());
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}
