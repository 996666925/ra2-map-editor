//! One texel per cell and one line per continuous stretch of grid or border.
//! Both stay in map coordinates until the camera projects them.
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
    grid: Vec<[Pos2; 2]>,
    edges: Vec<([Pos2; 2], Stroke)>,
    overlays: Vec<Pos2>,
}

type Surface = (u8, Option<TemplateId>);

// Scan each shared side once. Either side can own a template, including
// where a multi-cell tile touches the edge of the map.
fn border(a: Option<Surface>, b: Option<Surface>) -> Option<Stroke> {
    if matches!((a, b), (Some((x, _)), Some((y, _))) if x != y) {
        Some(HEIGHT_EDGE)
    } else if a.and_then(|s| s.1) != b.and_then(|s| s.1) {
        Some(TEMPLATE_EDGE)
    } else {
        None
    }
}

fn lines(
    size: [usize; 2],
    values: &[Option<Surface>],
    grid: &mut Vec<[Pos2; 2]>,
    edges: &mut Vec<([Pos2; 2], Stroke)>,
) {
    for axis in 0..2 {
        let [along, across] = [size[axis], size[1 - axis]];
        let [step, stride] = if axis == 0 {
            [1, size[0]]
        } else {
            [size[0], 1]
        };
        for row in 0..=across {
            let tip = |col: usize| {
                let at = if axis == 0 { [col, row] } else { [row, col] };
                position(at.map(|n| n as u16)) - egui::vec2(0., 15.)
            };
            let mut grid_start = None;
            let mut edge_start = 0;
            let mut stroke = None;
            // The last empty pair closes runs at the end of the row.
            for col in 0..=along {
                let i = row * stride + col * step;
                let a = if col < along && row > 0 {
                    values[i - stride]
                } else {
                    None
                };
                let b = if col < along && row < across {
                    values[i]
                } else {
                    None
                };
                if a.is_some() || b.is_some() {
                    grid_start.get_or_insert(col);
                } else if let Some(start) = grid_start.take() {
                    grid.push([tip(start), tip(col)]);
                }
                let next = border(a, b);
                if stroke != next {
                    if let Some(old) = stroke {
                        edges.push(([tip(edge_start), tip(col)], old));
                    }
                    stroke = next;
                    edge_start = col;
                }
            }
        }
    }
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
        for (index, cell) in cells {
            let at = [cell.rx, cell.ry];
            let [x, y] = at.map(usize::from);
            let v = terrain_tools::value(doc, scene, at);
            let template = key.templates.then(|| template_id(scene, at, v)).flatten();
            values[y * width + x] = Some((v.level, template));
            image[(x, y)] = cell_color(scene, index, v);
            if doc.overlay(at).0 != NO_OVERLAY_ID {
                overlays.push(position(at) + egui::vec2(10., 0.));
            }
        }
        let mut grid = Vec::new();
        let mut edges = Vec::new();
        lines([width, height], &values, &mut grid, &mut edges);
        let texture = ctx.load_texture("flat-terrain", image, egui::TextureOptions::NEAREST);
        Self {
            key,
            texture,
            grid,
            edges,
            overlays,
        }
    }

    pub fn draw_base(&self, painter: &egui::Painter, rect: Rect, camera: &MapCamera) {
        draw_texture(painter, rect, camera, &self.texture, Color32::WHITE);
    }
    pub fn draw_grid(&self, painter: &egui::Painter, rect: Rect, camera: &MapCamera) {
        let world = camera.world_rect(rect);
        let project = |p: Pos2| rect.min + (p - world.min) * camera.zoom;
        let margin = world.expand(2. / camera.zoom);
        if camera.zoom >= GRID_ZOOM {
            painter.extend(
                self.grid
                    .iter()
                    .filter(|line| margin.intersects(Rect::from_two_pos(line[0], line[1])))
                    .map(|line| egui::Shape::line_segment(line.map(project), GRID_STROKE)),
            );
        }
    }
    pub fn draw(&self, painter: &egui::Painter, rect: Rect, camera: &MapCamera) {
        let world = camera.world_rect(rect);
        let project = |p: Pos2| rect.min + (p - world.min) * camera.zoom;
        self.draw_base(painter, rect, camera);
        self.draw_grid(painter, rect, camera);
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
                .map(|&p| {
                    egui::Shape::circle_filled(
                        project(p),
                        (2. * camera.zoom).max(1.),
                        Color32::LIGHT_RED,
                    )
                }),
        );
    }
}

pub(crate) fn draw_texture(
    painter: &egui::Painter,
    rect: Rect,
    camera: &MapCamera,
    texture: &egui::TextureHandle,
    color: Color32,
) {
    let world = camera.world_rect(rect);
    let project = |p: Pos2| rect.min + (p - world.min) * camera.zoom;
    let [w, h] = texture.resolution().map(|size| size as u16);
    let mut mesh = egui::Mesh::with_texture(texture.id());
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
            color,
        });
    }
    mesh.indices.extend([0, 1, 2, 2, 1, 3]);
    painter.add(egui::Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Target, Value};
    use ra2_map_assets::catalog::{TerrainSubtile, TerrainTemplate};

    #[test]
    fn grid_runs_stop_at_holes_and_borders_keep_their_stroke() {
        let plain = Some((0, None));
        let high = Some((1, None));
        let tile = Some((0, Some((1, 0, 0, 0))));
        let mut grid = Vec::new();
        let mut edges = Vec::new();
        lines(
            [5, 2],
            &[
                high, high, tile, None, plain, plain, plain, plain, None, plain,
            ],
            &mut grid,
            &mut edges,
        );
        let tip = |x| position([x, 1]) - egui::vec2(0., 15.);
        assert_eq!(grid.len(), 3 * 2 + 6);
        assert!(grid.contains(&[tip(0), tip(3)]));
        assert!(grid.contains(&[tip(4), tip(5)]));
        assert!(edges.contains(&([tip(0), tip(2)], HEIGHT_EDGE)));
        assert!(edges.contains(&([tip(2), tip(3)], TEMPLATE_EDGE)));
    }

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
            // Expand merged runs back into their individual cell sides.
            Overview::new(&ctx, &scene, doc, key)
                .edges
                .into_iter()
                .flat_map(|([a, b], stroke)| {
                    let count = ((b.y - a.y) / 15.) as usize;
                    let step = (b - a) / count as f32;
                    (0..count).map(move |i| {
                        let p = a + step * i as f32;
                        ([p, p + step], stroke)
                    })
                })
                .collect::<Vec<_>>()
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
    fn zoom_and_pan_reuse_the_projected_grid_and_edits_refresh_its_annotations() {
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
            let has_grid = output.shapes.iter().any(|s| {
                matches!(&s.shape, egui::Shape::LineSegment { stroke, .. } if *stroke == GRID_STROKE)
            });
            assert_eq!(has_grid, camera.zoom >= GRID_ZOOM);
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
        for zoom in [0.01, 0.05, 0.29, 0.3, 0.48, CELL_LABEL_ZOOM, 0.23] {
            camera.zoom_at(rect, rect.center(), zoom);
            assert_eq!(draw(&mut view, &editor, camera), None);
        }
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
        let doc = editor.document_mut_for_test().unwrap();
        doc.add_record("Terrain", at, "Neutral", "TREE01").unwrap();
        doc.commit("plant tree");
        editor.cache(&scene);
        draw(&mut view, &editor, camera);
        assert_eq!(view.foundations, [at]);
        assert!(editor.document_mut_for_test().unwrap().undo());
        editor.cache(&scene);
        draw(&mut view, &editor, camera);
        assert!(view.foundations.is_empty());
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}
