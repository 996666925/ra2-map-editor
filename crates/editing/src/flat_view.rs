//! Elevation-free terrain workspace. Drawing and picking share the same grid.
use crate::{
    camera::MapCamera,
    document::{Cell, MapDocument, TerrainValue},
    map::MapScene,
};
use eframe::egui::{self, Color32, Pos2, Rect, Stroke};
use ra2_map_scene::{radar, terrain_tools};
use std::collections::HashMap;
use vera20k_core::{map::cell_index::MAX_CELL_SIDE, rules::overlay_types::NO_OVERLAY_ID};

mod heights;
mod overview;
pub(crate) use overview::draw_texture;

/// Below this scale neighbouring diamonds no longer fit individual numbers.
pub const CELL_LABEL_ZOOM: f32 = 0.65;
const GRID_ZOOM: f32 = 0.3;
const GRID_STROKE: Stroke = Stroke {
    width: 0.5,
    color: Color32::from_black_alpha(90),
};
const HEIGHT_EDGE: Stroke = Stroke {
    width: 1.5,
    color: Color32::from_rgb(250, 201, 100),
};
const TEMPLATE_EDGE: Stroke = Stroke {
    width: 1.,
    color: Color32::from_rgb(150, 200, 225),
};

pub struct FlatView {
    scene_key: (usize, usize),
    cells: HashMap<Cell, usize>,
    pub bounds: Rect,
    pub heights: bool,
    pub templates: bool,
    textures: crate::framework_view::Textures,
    overview: Option<overview::Overview>,
    height_labels: Option<heights::Labels>,
    foundation_key: Option<(u64, u64)>,
    foundations: Vec<Cell>,
}

impl Default for FlatView {
    fn default() -> Self {
        Self {
            scene_key: (0, 0),
            cells: HashMap::new(),
            bounds: Rect::NOTHING,
            heights: true,
            templates: true,
            textures: Default::default(),
            overview: None,
            height_labels: None,
            foundation_key: None,
            foundations: Vec::new(),
        }
    }
}

pub fn position(at: Cell) -> Pos2 {
    radar::cell_position(at)
}

pub fn converted_center(
    editor: &crate::editing::Editor,
    scene: &MapScene,
    center: Pos2,
    enabled: bool,
) -> Pos2 {
    if enabled {
        radar::radar_position(scene, center)
    } else {
        radar::canvas_position(scene, editor.document(), center)
    }
}

pub fn set_enabled(
    editor: &mut crate::editing::Editor,
    scene: &MapScene,
    center: &mut Pos2,
    enabled: bool,
) {
    if editor.flat_view == enabled || editor.gesture_active() {
        return;
    }
    *center = converted_center(editor, scene, *center, enabled);
    editor.flat_view = enabled;
    if enabled {
        editor.set_framework(false);
    }
}

pub fn points(at: Cell, rect: Rect, camera: &MapCamera) -> [Pos2; 4] {
    let center = rect.min + (position(at) - camera.world_rect(rect).min) * camera.zoom;
    diamond(center, camera.zoom)
}

pub(crate) fn diamond(center: Pos2, zoom: f32) -> [Pos2; 4] {
    [[0., -15.], [30., 0.], [0., 15.], [-30., 0.]].map(|[x, y]| center + egui::vec2(x, y) * zoom)
}

fn coordinates(p: Pos2) -> (i32, i32) {
    let (x, y) = vera20k_core::map::terrain::screen_to_iso(p.x, p.y);
    (x.round() as i32, y.round() as i32)
}

type TemplateId = (u16, i32, i32, i16);

fn template_id(scene: &MapScene, at: Cell, v: TerrainValue) -> Option<TemplateId> {
    let &tile = scene.palette.raw_ids.get(&v.tile)?;
    let t = scene.palette.templates.get(&(tile, 0))?;
    if t.width == 0 || t.width == 1 && t.height == 1 {
        return None;
    }
    let metadata = t.cells.get(usize::from(v.sub))?.as_ref()?;
    Some((
        tile,
        i32::from(at[0]) - i32::from(v.sub) % i32::from(t.width),
        i32::from(at[1]) - i32::from(v.sub) / i32::from(t.width),
        i16::from(v.level) - i16::from(metadata.height),
    ))
}

fn cell_color(scene: &MapScene, index: usize, v: TerrainValue) -> Color32 {
    use ra2_map_assets::terrain_library::TerrainCategory;
    let category = scene
        .palette
        .raw_ids
        .get(&v.tile)
        .and_then(|tile| scene.palette.groups.get(tile))
        .map(|group| group.category);
    let color = match category {
        Some(TerrainCategory::Cliff) => {
            let color = height_color(v.level);
            Color32::from_rgb(color.r().saturating_add(45), color.g(), color.b() / 2)
        }
        Some(TerrainCategory::Water) => Color32::from_rgb(35, 80, 135),
        Some(TerrainCategory::Shore) => Color32::from_rgb(96, 118, 136),
        Some(TerrainCategory::Road | TerrainCategory::Bridge) => Color32::from_rgb(100, 103, 109),
        _ => height_color(v.level),
    };
    if scene.is_playable(&scene.cells[index]) {
        color
    } else {
        color.gamma_multiply(0.5)
    }
}

const NEIGHBORS: [[i32; 2]; 4] = [[0, -1], [1, 0], [0, 1], [-1, 0]];

fn edge_stroke(
    scene: &MapScene,
    level: u8,
    template: Option<TemplateId>,
    neighbor: Cell,
    value: Option<TerrainValue>,
) -> Option<Stroke> {
    if value.is_some_and(|n| n.level != level) {
        Some(HEIGHT_EDGE)
    } else if template.is_some()
        && value.is_none_or(|n| template_id(scene, neighbor, n) != template)
    {
        Some(TEMPLATE_EDGE)
    } else {
        None
    }
}

/// Fixed height colours make low and high sides distinguishable across strokes.
pub(crate) fn height_color(level: u8) -> Color32 {
    // Give the common 0..12 terrain range most of the cool-to-warm ramp.
    let low = Color32::from_rgb(32, 62, 86);
    let middle = Color32::from_rgb(43, 106, 96);
    let high = Color32::from_rgb(137, 132, 65);
    let peak = Color32::from_rgb(195, 166, 105);
    let level = (level as i8).max(0);
    match level {
        0..=4 => low.lerp_to_gamma(middle, f32::from(level) / 4.),
        5..=12 => middle.lerp_to_gamma(high, f32::from(level - 4) / 8.),
        _ => high.lerp_to_gamma(peak, (f32::from(level - 12) / 115.).sqrt()),
    }
}

impl FlatView {
    pub fn invalidate(&mut self) {
        self.scene_key = (0, 0);
        self.foundation_key = None;
        self.overview = None;
        self.height_labels = None;
    }
    pub fn prepare(&mut self, scene: &MapScene) {
        let key = (scene.cells.as_ptr() as usize, scene.cells.len());
        if self.scene_key == key {
            return;
        }
        self.scene_key = key;
        self.foundation_key = None;
        self.overview = None;
        self.height_labels = None;
        self.cells.clear();
        self.bounds = Rect::NOTHING;
        for (i, c) in scene.cells.iter().enumerate() {
            let at = [c.rx, c.ry];
            self.cells.insert(at, i);
            self.bounds = self
                .bounds
                .union(Rect::from_center_size(position(at), egui::vec2(60., 30.)));
        }
    }

    pub fn pick(&self, p: Pos2) -> Option<usize> {
        let (x, y) = coordinates(p);
        let at = [u16::try_from(x).ok()?, u16::try_from(y).ok()?];
        self.cells.get(&at).copied()
    }
    pub fn cell_index(&self, at: Cell) -> Option<usize> {
        self.cells.get(&at).copied()
    }

    pub fn draw_sketch(
        &mut self,
        painter: &egui::Painter,
        scene: &MapScene,
        editor: &mut crate::editing::Editor,
        rect: Rect,
        camera: &MapCamera,
        at: Option<Cell>,
    ) {
        let Some(doc) = editor.document() else {
            return;
        };
        let key = overview::Key {
            document: doc.id,
            edits: doc.edit_revision(),
            scene: editor.visual_revision(),
            templates: false,
        };
        if self.overview.as_ref().is_none_or(|o| o.key != key) {
            self.overview = Some(overview::Overview::new(painter.ctx(), scene, doc, key));
        }
        let overview = self.overview.as_ref().unwrap();
        if editor.sketch.terrain {
            overview.draw_base(painter, rect, camera);
        } else {
            painter.rect_filled(
                egui::Rect::from_min_size(
                    rect.min + (self.bounds.min - camera.world_rect(rect).min) * camera.zoom,
                    self.bounds.size() * camera.zoom,
                ),
                0.,
                Color32::from_rgb(42, 59, 70),
            );
        }
        if editor.sketch.heights {
            let key = (doc.id, doc.edit_revision(), editor.visual_revision());
            if self
                .height_labels
                .as_ref()
                .is_none_or(|labels| labels.key != key)
            {
                self.height_labels = Some(heights::Labels::new(scene, doc, key));
            }
        }
        editor.draw_sketch(painter, rect, camera, self.bounds, at);
        if editor.sketch.grid {
            overview.draw_grid(painter, rect, camera);
        }
        editor.draw_sketch_slopes(painter, scene, rect, camera);
        if editor.sketch.heights
            && let Some(labels) = &self.height_labels
        {
            labels.draw_with_sketch(painter, rect, camera, Some(&editor.sketch));
        }
    }

    pub fn draw(
        &mut self,
        painter: &egui::Painter,
        scene: &MapScene,
        editor: &crate::editing::Editor,
        rect: Rect,
        camera: &MapCamera,
    ) {
        let Some(doc) = editor.document() else {
            return;
        };
        if self.heights && camera.zoom < heights::FULL_DETAIL_ZOOM {
            let key = (doc.id, doc.edit_revision(), editor.visual_revision());
            if self
                .height_labels
                .as_ref()
                .is_none_or(|labels| labels.key != key)
            {
                self.height_labels = Some(heights::Labels::new(scene, doc, key));
            }
        }
        if camera.zoom <= CELL_LABEL_ZOOM
            && !editor.framework
            && doc.pending_targets().next().is_none()
        {
            // Until individual labels appear, the same projection serves both
            // sides of the grid threshold. Zooming never rebuilds the map.
            let key = overview::Key {
                document: doc.id,
                edits: doc.edit_revision(),
                scene: editor.visual_revision(),
                templates: self.templates,
            };
            if self
                .overview
                .as_ref()
                .is_none_or(|overview| overview.key != key)
            {
                self.overview = Some(overview::Overview::new(painter.ctx(), scene, doc, key));
            }
            self.overview.as_ref().unwrap().draw(painter, rect, camera);
        } else {
            self.draw_cells(painter, scene, doc, editor.framework, rect, camera);
        }
        if self.heights && camera.zoom <= CELL_LABEL_ZOOM {
            self.height_labels
                .as_ref()
                .unwrap()
                .draw(painter, rect, camera);
        }
        // Editor::cache refreshes records and the visual revision together.
        // Resolve building art and footprints once, even when the whole map fits.
        let key = (doc.id, editor.visual_revision());
        if self.foundation_key != Some(key) {
            self.foundations.clear();
            for record in editor.records.values().filter(|r| r.section != "Waypoints") {
                if let Ok(cells) = ra2_map_scene::placement::footprint(scene, record) {
                    self.foundations.extend(cells);
                }
            }
            self.foundation_key = Some(key);
        }
        let world = camera.world_rect(rect).expand(30.);
        let stroke = Stroke::new(1., Color32::LIGHT_RED);
        for &at in &self.foundations {
            if world.contains(position(at)) {
                let p = points(at, rect, camera);
                painter.line_segment([p[0], p[2]], stroke);
                painter.line_segment([p[1], p[3]], stroke);
            }
        }
    }

    fn draw_cells(
        &mut self,
        painter: &egui::Painter,
        scene: &MapScene,
        doc: &MapDocument,
        framework: bool,
        rect: Rect,
        camera: &MapCamera,
    ) {
        let world = camera.world_rect(rect).expand(60.);
        let detail = heights::detail_opacity(camera.zoom);
        // Fade the background of each existing label in place, without
        // drawing a second copy of its number underneath it.
        let draw_height = |at: Cell, center: Pos2, v: TerrainValue, color: Color32| {
            if detail < 1.
                && self
                    .height_labels
                    .as_ref()
                    .is_some_and(|labels| labels.cells.contains(&at))
            {
                heights::badge(
                    painter,
                    rect,
                    center,
                    v.level,
                    1. - detail,
                    Color32::WHITE.lerp_to_gamma(color, detail),
                );
                return;
            }
            let slope = !framework
                && scene
                    .palette
                    .raw_ids
                    .get(&v.tile)
                    .and_then(|&tile| scene.palette.templates.get(&(tile, 0)))
                    .and_then(|t| t.cells.get(usize::from(v.sub)))
                    .and_then(|s| *s)
                    .is_some_and(|s| s.slope != 0);
            painter.text(
                center,
                egui::Align2::CENTER_CENTER,
                format!("{}{}", v.level as i8, if slope { "/" } else { "" }),
                egui::FontId::monospace((11. * camera.zoom).clamp(12., 18.)),
                color.gamma_multiply(detail),
            );
        };
        let mut visible = Vec::new();
        let corners = [
            world.left_top(),
            world.right_top(),
            world.right_bottom(),
            world.left_bottom(),
        ]
        .map(coordinates);
        let min_x = corners.iter().map(|p| p.0).min().unwrap().max(0);
        let max_x = corners
            .iter()
            .map(|p| p.0)
            .max()
            .unwrap()
            .min(i32::from(MAX_CELL_SIDE) - 1);
        let min_y = corners.iter().map(|p| p.1).min().unwrap().max(0);
        let max_y = corners
            .iter()
            .map(|p| p.1)
            .max()
            .unwrap()
            .min(i32::from(MAX_CELL_SIDE) - 1);
        for x in min_x..=max_x {
            for y in min_y..=max_y {
                let at = [x as u16, y as u16];
                let Some(&index) = self.cells.get(&at) else {
                    continue;
                };
                let p = points(at, rect, camera);
                let bounds = Rect::from_min_max(
                    p[3] - egui::vec2(0., 15. * camera.zoom),
                    p[1] + egui::vec2(0., 15. * camera.zoom),
                );
                if !bounds.intersects(rect) {
                    continue;
                }
                let v = terrain_tools::value(doc, scene, at);
                if framework {
                    visible.push((at, v));
                }
                let fill = cell_color(scene, index, v);
                painter.add(egui::Shape::convex_polygon(
                    p.to_vec(),
                    fill,
                    if camera.zoom >= GRID_ZOOM {
                        GRID_STROKE
                    } else {
                        Stroke::NONE
                    },
                ));
                let own = self.templates.then(|| template_id(scene, at, v)).flatten();
                for (edge, [dx, dy]) in NEIGHBORS.into_iter().enumerate() {
                    let neighbor = [(x + dx) as u16, (y + dy) as u16];
                    let n = self
                        .cells
                        .get(&neighbor)
                        .map(|_| terrain_tools::value(doc, scene, neighbor));
                    if let Some(stroke) = edge_stroke(scene, v.level, own, neighbor, n) {
                        painter.line_segment([p[edge], p[(edge + 1) % 4]], stroke);
                    }
                }
                if self.heights && detail > 0. && !framework {
                    let color = if fill.intensity() > 0.47 {
                        Color32::BLACK
                    } else {
                        Color32::WHITE
                    };
                    draw_height(at, bounds.center(), v, color);
                }
                if camera.zoom >= 1.5
                    && let Some((tile, ..)) = own
                {
                    painter.text(
                        bounds.center() + egui::vec2(0., 10. * camera.zoom),
                        egui::Align2::CENTER_CENTER,
                        format!("{}:{}", tile, v.sub),
                        egui::FontId::monospace(10.),
                        Color32::LIGHT_BLUE,
                    );
                }
                if doc.overlay(at).0 != NO_OVERLAY_ID {
                    painter.circle_filled(
                        bounds.center() + egui::vec2(10., 0.) * camera.zoom,
                        (2. * camera.zoom).clamp(1., 4.),
                        Color32::LIGHT_RED,
                    );
                }
            }
        }
        if framework {
            visible.sort_by_key(|(at, _)| (u32::from(at[0]) + u32::from(at[1]), at[0]));
            for (at, value) in visible {
                self.textures.draw(
                    painter,
                    scene,
                    crate::framework_view::View {
                        rect,
                        camera,
                        flat: true,
                    },
                    at,
                    value,
                    Color32::WHITE,
                );
                if self.heights && detail > 0. {
                    let center =
                        rect.min + (position(at) - camera.world_rect(rect).min) * camera.zoom;
                    draw_height(at, center, value, Color32::BLACK);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_picking_matches_diamond_interiors_at_every_height_zoom_and_pan() {
        let mut scene = crate::test_support::terrain_scene();
        let rect = Rect::from_min_size(egui::pos2(271., 93.), egui::vec2(800., 600.));
        for level in [0, 4, 28, 127] {
            for c in &mut scene.cells {
                c.z = level;
            }
            let mut flat = FlatView::default();
            flat.prepare(&scene);
            for zoom in [0.25, 0.65, 1., 2.5] {
                let camera = MapCamera {
                    center: egui::pos2(-47.25, 792.5),
                    zoom,
                };
                for at in [[18, 20], [20, 20], [22, 20]] {
                    for delta in [
                        egui::vec2(0., 0.),
                        egui::vec2(20., 0.),
                        egui::vec2(0., -10.),
                        egui::vec2(-10., 5.),
                    ] {
                        let screen =
                            rect.min + (position(at) + delta - camera.world_rect(rect).min) * zoom;
                        let i = flat.pick(camera.world_point(rect, screen)).unwrap();
                        assert_eq!([scene.cells[i].rx, scene.cells[i].ry], at);
                    }
                }
            }
            assert!(flat.pick(egui::pos2(-50000., -50000.)).is_none());
        }
    }
}
