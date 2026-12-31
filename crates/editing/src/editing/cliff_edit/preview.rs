//! Draw a planned terrain edit and its guides without changing the document.
use super::*;
use crate::{camera::MapCamera, flat_view};
use egui::{Painter, Pos2, Rect, Shape, Stroke};

mod guides;
mod hints;
mod terrain;

const VALID: Color32 = Color32::from_rgb(80, 220, 170);

struct View<'a> {
    painter: &'a Painter,
    scene: &'a MapScene,
    doc: &'a MapDocument,
    camera: &'a MapCamera,
    rect: Rect,
    world_min: Pos2,
    flat: bool,
    framework: bool,
}

struct Draft<'a> {
    gesture: &'a Gesture,
    at: Cell,
    cut: CutOptions,
    error: Option<&'a str>,
}

impl Draft<'_> {
    fn guide_color(&self) -> Color32 {
        if self.error.is_some() {
            Color32::LIGHT_RED
        } else {
            VALID
        }
    }

    fn plan_color(&self) -> Color32 {
        // A failed road extension still displays the confirmed route in green.
        if self.gesture.mode == TerrainMode::RoadPolyline {
            VALID
        } else {
            self.guide_color()
        }
    }
}

impl Editor {
    pub(in crate::editing) fn plateau_preview(
        &mut self,
        painter: &Painter,
        scene: &MapScene,
        labels: &mut MarkerLabels,
        camera: &MapCamera,
        at: Cell,
        replaces_terrain: bool,
    ) {
        let Some(doc) = self.session.document.as_ref() else {
            return;
        };
        let view = View {
            painter,
            scene,
            doc,
            camera,
            rect: labels.viewport,
            world_min: camera.world_rect(labels.viewport).min,
            flat: self.flat_view,
            framework: self.framework,
        };
        let plateau = &mut self.gesture.plateau;
        let Some(gesture) = &mut plateau.gesture else {
            view.idle(self, labels, at);
            return;
        };
        if view.waiting_for_endpoint(gesture, labels, at) {
            return;
        }

        let result = plateau
            .cache
            .generate(gesture, doc, scene, at, self.cliff_cut);
        let starting_road = gesture.mode == TerrainMode::RoadPolyline
            && gesture.path.len() == 1
            && gesture.road_endpoint(at) == gesture.start;
        let draft = Draft {
            gesture,
            at,
            cut: self.cliff_cut,
            error: result
                .as_ref()
                .err()
                .filter(|_| !starting_road)
                .map(|e| crate::i18n::text(e)),
        };
        if let Some(brush) = &gesture.repair_brush {
            for &cell in &brush.cells {
                view.brush_guide(cell, draft.guide_color());
            }
        }
        let plan = result
            .as_ref()
            .ok()
            .or_else(|| plateau.cache.fallback(gesture.mode));
        if let Some(plan) = plan {
            view.terrain(
                &draft,
                plan,
                &mut plateau.draw_order,
                &mut self.ui_state,
                replaces_terrain,
            );
            let preview = plateau.cache.preview.as_ref();
            view.overlays(&draft, plan, preview, &mut self.ui_state);
            view.plan_hint(&draft, plan, labels);
            if let Some(preview) = preview {
                view.repair_huts(plan, &preview.bridge_repair_huts, labels);
            }
        } else {
            view.unplanned(&draft, labels);
        }
        view.guides(&draft);
    }
}

impl View<'_> {
    fn project(&self, point: Pos2) -> Pos2 {
        self.rect.min + (point - self.world_min) * self.camera.zoom
    }

    fn center(&self, cell: Cell, level: u8) -> Pos2 {
        self.project(object_markers::cell_center(
            cell,
            if self.flat { 0 } else { level },
        ))
    }

    fn level(&self, cell: Cell) -> u8 {
        terrain_tools::value(self.doc, self.scene, cell).level
    }

    fn surface(&self, cell: Cell) -> Pos2 {
        self.center(cell, if self.flat { 0 } else { self.level(cell) })
    }

    fn cell_points(&self, cell: Cell, level: u8) -> Option<(Pos2, [Pos2; 4])> {
        let center = self.center(cell, level);
        self.rect
            .expand(60. * self.camera.zoom)
            .contains(center)
            .then(|| (center, flat_view::diamond(center, self.camera.zoom)))
    }

    fn brush_guide(&self, cell: Cell, color: Color32) {
        if let Some((_, points)) = self.cell_points(cell, self.level(cell)) {
            self.painter.add(Shape::convex_polygon(
                points.to_vec(),
                color.gamma_multiply(0.08),
                Stroke::new(1., color.gamma_multiply(0.6)),
            ));
        }
    }

    fn outline(&self, cell: Cell, level: u8, color: Color32) {
        let Some((center, points)) = self.cell_points(cell, level) else {
            return;
        };
        self.painter.add(Shape::convex_polygon(
            points.to_vec(),
            if self.flat && !self.framework {
                crate::flat_view::height_color(level)
            } else {
                color.gamma_multiply(0.10)
            },
            Stroke::new(1., color),
        ));
        if self.flat && self.camera.zoom >= 0.65 {
            self.painter.text(
                center,
                egui::Align2::CENTER_CENTER,
                (level as i8).to_string(),
                egui::FontId::monospace(11.),
                color,
            );
        }
    }
}
