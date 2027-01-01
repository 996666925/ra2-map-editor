use super::{Canvas, Hit, MarkerLabels, Tool, Viewport};
use crate::{editing::TunnelMarkers, i18n::tr, mission_overlay::Mark};
use eframe::egui;

pub(super) struct MarkerHit {
    pub object: Option<u64>,
    pub selecting: bool,
    pub consumed: bool,
}

impl Canvas<'_> {
    pub(super) fn flat_feedback(&self, view: &Viewport) {
        let generator = self.editor.local_generator_cells(self.scene);
        let cleared = self.editor.local_generator_cleared(self.scene);
        for &cell in generator.unwrap_or_else(|| self.editor.feedback()) {
            let points = crate::flat_view::points(cell, view.rect, &view.camera).to_vec();
            if cleared.is_some_and(|cells| cells.contains(&cell)) {
                view.painter.add(egui::Shape::convex_polygon(
                    points,
                    egui::Color32::from_rgba_unmultiplied(255, 140, 30, 105),
                    egui::Stroke::new(2., egui::Color32::from_rgb(255, 160, 50)),
                ));
            } else if generator.is_some() {
                view.painter.add(egui::Shape::convex_polygon(
                    points,
                    egui::Color32::from_rgba_unmultiplied(30, 210, 255, 105),
                    egui::Stroke::new(2., egui::Color32::from_rgb(90, 235, 255)),
                ));
            } else {
                view.painter.add(egui::Shape::closed_line(
                    points,
                    egui::Stroke::new(1., egui::Color32::LIGHT_GREEN),
                ));
            }
        }
    }

    pub(super) fn flat_labels(
        &self,
        view: &Viewport,
        hit: &Hit,
        selected: Option<usize>,
        labels: &mut MarkerLabels,
    ) {
        let scene = self.scene;
        let rect = view.rect;
        let camera = &view.camera;
        let painter = &view.painter;
        for (index, color) in [
            (hit.hover, egui::Color32::YELLOW),
            (selected, egui::Color32::LIGHT_BLUE),
        ] {
            if let Some(c) = index.and_then(|i| scene.cells.get(i)) {
                painter.add(egui::Shape::closed_line(
                    crate::flat_view::points([c.rx, c.ry], rect, camera).to_vec(),
                    egui::Stroke::new(2., color),
                ));
            }
        }
        if let Some(at) = hit.hover_cell
            && let Some(doc) = self.editor.document()
        {
            let v = ra2_map_scene::terrain_tools::value(doc, scene, at);
            if let Some(hint) = MarkerLabels::caption(
                painter,
                rect.shrink(10.),
                egui::Align2::LEFT_BOTTOM,
                &tr!(
                    workspace.value_2d_height_template,
                    arg0 = at[0],
                    arg1 = at[1],
                    arg2 = v.level as i8,
                    arg3 = scene
                        .palette
                        .raw_ids
                        .get(&v.tile)
                        .copied()
                        .map_or(v.tile, i32::from),
                    arg4 = v.sub
                ),
                egui::Color32::LIGHT_BLUE,
            ) {
                labels.reserve(hint);
            }
            if self.workbench.flat_view.heights
                && camera.zoom < crate::flat_view::CELL_LABEL_ZOOM
                && let Some(pos) = hit.hover_pos
            {
                let text = format!("{} {}", tr!(common.height), v.level as i8);
                let cursor = egui::Rect::from_center_size(pos, egui::Vec2::splat(28.));
                if let Some(area) = labels.place(cursor, egui::vec2(96., 26.), false) {
                    MarkerLabels::caption(
                        painter,
                        area,
                        egui::Align2::CENTER_CENTER,
                        &text,
                        egui::Color32::YELLOW,
                    );
                }
            }
        }
    }

    pub(super) fn mission_overlays(
        &mut self,
        view: &Viewport,
        hit: &Hit,
        labels: &mut MarkerLabels,
        tunnels: TunnelMarkers,
    ) -> MarkerHit {
        let painter = &view.painter;
        let camera = &view.camera;
        let ctx = &view.response.ctx;
        let pointer = &view.pointer;
        self.workbench
            .mission
            .base
            .prepare(self.editor, labels, camera);
        let tasks = self
            .workbench
            .task_overlay
            .prepare(self.editor, labels, camera);
        labels.begin_guides(painter);
        let marker = self
            .editor
            .draw_markers(painter, self.scene, labels, camera, hit.hover_pos);
        let selecting_marker = self.editor.tool == Tool::Select && marker.is_some();
        if selecting_marker && view.can_edit && !pointer.space {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let task_hit = tasks.draw(painter, labels, hit.hover_pos);
        tunnels.paint(painter, labels);
        let mission = &mut self.workbench.mission;
        let task_navigation =
            task_hit.is_some_and(|mark| view.task_navigation(mark, mission, self.editor));
        let parameter_pick = mission.picking();
        mission.base.canvas(
            painter,
            self.editor,
            self.scene,
            labels,
            camera,
            hit.hover_pos,
            hit.hover_cell,
            view.pressed_here(),
            pointer.down,
            pointer.release,
            mission.open && !view.panning() && view.response.contains_pointer(),
        );
        if task_hit.is_none()
            && let Some(description) = hit
                .hover_pos
                .and_then(|p| mission.base.badge_description(p))
        {
            if mission.base.active {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            view.response.clone().on_hover_text_at_pointer(description);
        }
        if parameter_pick
            && !view.panning()
            && !mission.base.active
            && view.pressed_here()
            && let Some(at) = hit
                .hover_cell
                .or_else(|| marker.and_then(|id| self.editor.records().get(&id)?.cell()))
        {
            if mission.binding_pick() {
                mission.bind_canvas(self.editor, self.scene, at, marker);
            } else {
                mission.pick_canvas(self.editor, at, marker);
            }
        }
        MarkerHit {
            object: marker,
            selecting: selecting_marker,
            consumed: task_navigation || parameter_pick,
        }
    }

    pub(super) fn region_guides(
        &mut self,
        view: &Viewport,
        hit: &Hit,
        selected: Option<usize>,
        selecting_marker: bool,
        labels: &mut MarkerLabels,
    ) {
        let painter = &view.painter;
        self.editor
            .draw_region_preview(painter, self.scene, labels, &view.camera, hit.hover_cell);
        // A number or a sprite can sit over a different tile than its anchor.
        // Don't highlight the incidental cell beneath a marker being picked.
        for (index, color) in [
            (
                hit.hover
                    .filter(|_| !selecting_marker && !self.editor.over_move_pickup(hit.hover_cell)),
                egui::Color32::YELLOW,
            ),
            (
                selected.filter(|_| {
                    self.editor.selected.is_none() && !self.workbench.mission.base.active
                }),
                egui::Color32::from_rgb(70, 230, 250),
            ),
        ] {
            if let Some(c) = index.and_then(|i| self.scene.cells.get(i)) {
                let origin = egui::pos2(c.screen_x, c.screen_y);
                let points = [[30., 0.], [60., 15.], [30., 30.], [0., 15.], [30., 0.]].map(|p| {
                    view.rect.min
                        + (origin + egui::vec2(p[0], p[1]) - view.world.min) * view.camera.zoom
                });
                labels.guide(
                    painter,
                    egui::Shape::line(points.to_vec(), egui::Stroke::new(1.5, color)),
                );
            }
        }
        labels.finish_guides(painter);
    }
}

impl Viewport {
    fn task_navigation(
        &self,
        mark: &Mark,
        mission: &mut crate::mission_ui::MissionUi,
        editor: &super::Editor,
    ) -> bool {
        self.response.clone().on_hover_ui_at_pointer(|ui| {
            ui.strong(&mark.description);
            ui.weak(tr!(workspace.ctrl_click_mission_marker_edit_trigger));
        });
        if mission.picking()
            || !self.can_edit
            || editor.gesture_active()
            || !self.response.contains_pointer()
            || !self.response.ctx.input(|i| i.modifiers.ctrl)
        {
            return false;
        }
        self.response
            .ctx
            .set_cursor_icon(egui::CursorIcon::PointingHand);
        if self.pressed_here() {
            let (kind, id) = mark.target();
            mission.open_map_logic(editor, kind, id);
        }
        true
    }
}
