//! Pointer-driven map edits, frozen gesture inputs, and canvas previews.
use super::*;

mod click;

/// A small content identity without cloning or serializing potentially map-sized cell sets.
pub(super) fn interaction_cells(cells: impl IntoIterator<Item = Cell>) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for [x, y] in cells {
        digest.update(x.to_le_bytes());
        digest.update(y.to_le_bytes());
    }
    format!("{:x}", digest.finalize())
}

#[derive(Default)]
pub(super) struct GestureState {
    pub(super) plateau: cliff_edit::PlateauEdit,
    pub(super) fill: fill_edit::FillEdit,
    pub(super) flatten: flatten_edit::FlattenEdit,
    pub(super) height_edit: height_edit::HeightEdit,
    pub(super) object_brush: object_brush::ObjectBrush,
    pub(super) region: region_edit::RegionEdit,
    pub(super) tunnel_edit: tunnel_edit::TunnelEdit,
    pub(super) picking_height: bool,
    pub(super) terrain_hover: Option<Cell>,
    pub(super) feedback: BTreeSet<Cell>,
    pub(super) stroke: Option<super::BrushStroke>,
    pub(super) brush_direction: crate::brush_direction::BrushDirection,
    pub(super) brush_ctrl: bool,
    pub(super) brush_shift: bool,
    pub(super) pending_symmetry: Option<(super::SymmetryMode, i16, super::Tool)>,
    pub(super) move_pickup: Option<MovePickup>,
}

/// The terrain under a number or tall sprite need not be its record's cell.
/// Keep that incidental cell out of the preview until the pointer leaves it.
pub(super) struct MovePickup {
    cell: Cell,
    held: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GestureKind {
    Brush,
    Object,
    Fill,
    Flatten,
    Plateau,
    Region,
}

impl GestureState {
    /// Tool payloads are the source of truth; no parallel busy flag is maintained.
    fn kind(&self) -> Option<GestureKind> {
        let owners = [
            (self.stroke.is_some(), GestureKind::Brush),
            (self.object_brush.active(), GestureKind::Object),
            (self.fill.active(), GestureKind::Fill),
            (self.flatten.active(), GestureKind::Flatten),
            (self.plateau.active(), GestureKind::Plateau),
            (self.region.active(), GestureKind::Region),
        ];
        debug_assert!(owners.iter().filter(|(active, _)| *active).count() <= 1);
        owners
            .into_iter()
            .find_map(|(active, kind)| active.then_some(kind))
    }

    /// Cancel transient work but preserve the region selection, clipboard and preferences.
    pub(super) fn cancel(&mut self) {
        self.stroke = None;
        self.object_brush.cancel();
        self.fill.cancel();
        self.flatten.cancel();
        self.height_edit.cancel();
        self.plateau.cancel();
        self.region.cancel();
        self.tunnel_edit.cancel_draft();
        self.feedback.clear();
        self.brush_direction.reset();
        self.pending_symmetry = None;
        self.move_pickup = None;
        self.picking_height = false;
        self.terrain_hover = None;
    }

    /// A different document cannot reuse selections, drafts or input constraints.
    pub(super) fn reset_document(&mut self) {
        *self = Self::default();
    }

    pub(super) fn scene_published(&mut self) {
        if self.kind().is_none() {
            self.feedback.clear();
        }
    }
}

impl Editor {
    pub fn over_move_pickup(&self, at: Option<Cell>) -> bool {
        self.tool == Tool::Move
            && self
                .gesture
                .move_pickup
                .as_ref()
                .is_some_and(|pickup| Some(pickup.cell) == at)
    }

    /// Cancel also handles drafts and tool handoffs that do not lock the canvas.
    pub fn interaction_active(&self) -> bool {
        self.gesture_active()
            || self.gesture.tunnel_edit.has_draft()
            || self.gesture.picking_height
            || self.tool == Tool::Move
    }

    /// The agent uses this snapshot to reject commands for changed or replaced gestures.
    pub fn interaction_state(&self) -> serde_json::Value {
        use serde_json::json;
        let kind = if self.sketch.drawing() {
            Some("sketch")
        } else {
            self.gesture.kind().map(|kind| match kind {
                GestureKind::Brush => "brush",
                GestureKind::Object => "object_brush",
                GestureKind::Fill => "fill",
                GestureKind::Flatten => "flatten",
                GestureKind::Plateau => "terrain_path",
                GestureKind::Region => "region_selection",
            })
        };
        json!({"active":self.interaction_active(),"gesture":kind,
            "sketch":self.sketch.interaction_summary(),
            "brush":self.gesture.stroke.as_ref().map(|stroke|json!({"id":stroke.interaction_id,"cells":stroke.cells().len(),"content_id":interaction_cells(stroke.cells().iter().copied())})),
            "object_brush":self.gesture.object_brush.interaction_summary(),
            "fill":self.gesture.fill.interaction_summary(),
            "flatten":self.gesture.flatten.interaction_summary(),
            "terrain_path":self.gesture.plateau.interaction_summary(),
            "region_selection":self.gesture.region.interaction_summary(),
            "tunnel":self.gesture.tunnel_edit.interaction_summary(),
            "height_picking":self.gesture.picking_height,"move_handoff":self.tool==Tool::Move,
            "cancel_operation":"cancel_interaction"})
    }

    /// Includes multi-click drafts that remain active between pointer releases.
    pub fn gesture_active(&self) -> bool {
        self.sketch.drawing() || self.gesture.kind().is_some()
    }

    /// Preview or completed-stroke cells; nonempty feedback does not imply an active gesture.
    pub fn feedback(&self) -> &BTreeSet<Cell> {
        &self.gesture.feedback
    }

    /// Scene publication may discard completed feedback, but never active preview cells.
    pub fn clear_completed_feedback(&mut self) {
        self.gesture.scene_published();
    }

    pub fn brush_modifiers(&mut self, modifiers: egui::Modifiers) {
        self.gesture.brush_ctrl = modifiers.ctrl || modifiers.command;
        self.gesture.brush_shift = modifiers.shift;
        let height = if let Some(stroke) = &self.gesture.stroke {
            let settings = stroke.settings();
            settings.tool == Tool::Terrain && settings.mode.edits_height() && settings.smooth
        } else {
            self.tool == Tool::Terrain && self.terrain_mode.edits_height() && self.smooth_heights
        };
        let axis_shift = modifiers.shift && (!height || modifiers.alt);
        self.gesture
            .brush_direction
            .set_modifiers(axis_shift, modifiers.alt);
        if !axis_shift && !modifiers.alt {
            self.gesture.flatten.finish_segment();
            if let Some(stroke) = &mut self.gesture.stroke {
                stroke.clear_line_segment();
            }
            self.gesture.object_brush.finish_segment();
        }
    }

    fn uses_brush_direction(&self) -> bool {
        if self.gesture.flatten.active() || self.gesture.object_brush.active() {
            return true;
        }
        let (tool, mode) = if let Some(stroke) = &self.gesture.stroke {
            let settings = stroke.settings();
            (settings.tool, settings.mode)
        } else if self.gesture_active() {
            return false;
        } else {
            (self.tool, self.terrain_mode)
        };
        tool == Tool::Place
            || tool.brush()
                && (tool != Tool::Terrain || !mode.planned() && !mode.uses_fill_gesture())
    }

    pub fn tracks_projected_drag(&self) -> bool {
        matches!(
            self.gesture.kind(),
            Some(
                GestureKind::Brush
                    | GestureKind::Fill
                    | GestureKind::Flatten
                    | GestureKind::Plateau
                    | GestureKind::Region
            )
        )
    }

    pub fn projected_drag_cell(&self, world: egui::Pos2) -> Option<Cell> {
        let doc = self.session.document.as_ref()?;
        let (x, y) = vera20k_core::map::terrain::screen_to_iso(world.x, world.y);
        // Bound work even if the pointer moves far beyond the canvas. The
        // square includes the Size diamond and room for footprints at its edge.
        let header = &doc.base.header;
        let limit = (header.width + header.height + u32::from(self.radius.max(8)))
            .min(u32::from(ra2_map_scene::cliff_tools::MAX_DRAG_COORD)) as f32;
        Some([x, y].map(|v| v.round().clamp(0., limit) as u16))
    }

    pub fn pointer(
        &mut self,
        scene: &MapScene,
        at: Option<Cell>,
        press: bool,
        down: bool,
        release: bool,
        marker: Option<u64>,
    ) {
        if self.session.document.is_none() {
            return;
        }
        if self.sketch.active {
            self.sketch_pointer(at, press, down, release);
            return;
        }
        // An in-progress gesture owns all later samples, even if the toolbar changes.
        let active = self.gesture.kind();
        if active.is_none() {
            if press {
                self.capture_symmetry(scene);
            }
            if self.gesture.picking_height
                && self.tool == Tool::Terrain
                && matches!(
                    self.terrain_mode,
                    TerrainMode::Flatten | TerrainMode::HeightFill
                )
            {
                if press && let Some(at) = at {
                    self.pick_height(scene, at);
                }
                return;
            }
            if press && self.tool != Tool::Select && !self.check_property_draft() {
                return;
            }
            if self.tool == Tool::Tunnel {
                self.tunnel_pointer(at, press, down, release);
                return;
            }
        }

        let at = if (press || down || release) && self.uses_brush_direction() {
            self.gesture.brush_direction.constrain(at, press)
        } else {
            at
        };
        match active.or_else(|| self.requested_gesture()) {
            Some(GestureKind::Object) => self.object_pointer(scene, at, press, down, release),
            Some(GestureKind::Fill) => self.fill_pointer(scene, at, press, down, release),
            Some(GestureKind::Flatten) => self.flatten_pointer(scene, at, press, down, release),
            Some(GestureKind::Plateau) => self.plateau_pointer(scene, at, press, down, release),
            Some(GestureKind::Region) => self.region_pointer(scene, at, press, down, release),
            Some(GestureKind::Brush) => self.brush_pointer(scene, at, press, down, release),
            None => self.click_pointer(scene, at, press, release, marker),
        }
    }

    fn requested_gesture(&self) -> Option<GestureKind> {
        match self.tool {
            Tool::Place => Some(GestureKind::Object),
            Tool::Region | Tool::Paste | Tool::RegionMove => Some(GestureKind::Region),
            Tool::Terrain if self.fill_active_or_requested() => Some(GestureKind::Fill),
            Tool::Terrain if self.terrain_mode.planned() => Some(GestureKind::Plateau),
            Tool::Terrain if self.terrain_mode == TerrainMode::Flatten => {
                Some(GestureKind::Flatten)
            }
            tool if tool.brush() => Some(GestureKind::Brush),
            _ => None,
        }
    }

    fn capture_symmetry(&mut self, scene: &MapScene) {
        if matches!(self.tool, Tool::Select | Tool::Region | Tool::Pick) {
            self.gesture.pending_symmetry = None;
        } else if self.gesture.pending_symmetry.is_none() {
            self.gesture.pending_symmetry =
                Some((self.symmetry, self.symmetry_offset(scene), self.tool));
        }
    }

    fn pick_height(&mut self, scene: &MapScene, at: Cell) {
        let doc = self.session.document.as_ref().unwrap();
        match ra2_map_scene::height_tools::sample(doc, scene, at) {
            Ok(level) => {
                self.flatten_level = level;
                if self.terrain_mode == TerrainMode::Flatten {
                    self.flatten_fixed = true;
                }
                self.gesture.picking_height = false;
                self.status = tr!(editing.picked_level_click_target_ground_hold, arg0 = level);
            }
            Err(e) => self.status = format!("{e:#}"),
        }
    }

    fn tunnel_pointer(&mut self, at: Option<Cell>, press: bool, down: bool, release: bool) {
        let tunnel = &mut self.gesture.tunnel_edit;
        if press && !tunnel.has_draft() {
            tunnel.begin_new();
        }
        if (press || down || release)
            && let Some(at) = at
            && let Err(error) = tunnel.append_pointer(self.session.document.as_ref().unwrap(), at)
        {
            self.status = format!("{error:#}");
        }
    }

    pub fn symmetry_offset(&self, scene: &MapScene) -> i16 {
        self.symmetry_offsets.offset(scene, self.symmetry)
    }

    pub fn set_symmetry_offset(&mut self, scene: &MapScene, offset: i16) {
        self.symmetry_offsets.set(scene, self.symmetry, offset);
    }

    /// The same discrete axis coordinate drives both reflection and the canvas
    /// guide. Each step moves one projected row/column, preserving the grid.
    fn symmetry_axis_coordinate(scene: &MapScene, mode: SymmetryMode, offset: i16) -> Option<i32> {
        symmetry::axis_coordinate(scene, mode, offset)
    }

    pub(super) fn mirror_cell(
        scene: &MapScene,
        [x, y]: Cell,
        mode: SymmetryMode,
        offset: i16,
    ) -> Option<Cell> {
        symmetry::mirror_cell(scene, [x, y], mode, offset)
    }

    pub(crate) fn mirror_terrain_value(
        scene: &MapScene,
        value: ra2_map_document::document::TerrainValue,
        at: Cell,
        mirrored: Cell,
        symmetry: SymmetryMode,
        offset: i16,
    ) -> Option<ra2_map_document::document::TerrainValue> {
        symmetry::mirror_terrain_value(scene, value, at, mirrored, symmetry, offset)
    }
    pub(super) fn apply_pending_symmetry(&mut self, scene: &MapScene) {
        let Some((mode, offset, operation)) = self.gesture.pending_symmetry.take() else {
            return;
        };
        let Some(document) = &mut self.session.document else {
            return;
        };
        if let Some(status) = symmetry::apply_pending(symmetry::ApplyContext {
            document,
            scene,
            records: &self.records,
            mode,
            offset,
            operation,
            allow_overlap: self.allow_overlap,
            auto_walls: self.auto_walls,
        }) {
            self.status = status;
        }
    }
    pub(super) fn abort_stroke(&mut self, scene: &MapScene, error: anyhow::Error) {
        self.gesture.cancel();
        if let Some(doc) = &mut self.session.document {
            doc.cancel();
        }

        self.cache(scene);
        self.status = tr!(
            editing.stroke_unchanged_error,
            error = format!("{:#}", error)
        );
    }
    /// Outline the complete footprint, including invalid boundary cells, before
    /// writing. Uses geometry cached by the resource worker.
    pub fn terrain_preview(
        &mut self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
        at: Option<Cell>,
    ) {
        self.paint_terrain_preview(painter, scene, rect, camera, at, false);
    }

    pub(super) fn paint_symmetry_axis(
        &self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
    ) {
        let (mode, offset) = if self.gesture_active() {
            self.gesture
                .pending_symmetry
                .map(|(mode, offset, _)| (mode, offset))
                .unwrap_or_else(|| (self.symmetry, self.symmetry_offset(scene)))
        } else {
            (self.symmetry, self.symmetry_offset(scene))
        };
        let Some(axis) = Self::symmetry_axis_coordinate(scene, mode, offset) else {
            return;
        };
        let world = camera.world_rect(rect);
        let points = match mode {
            SymmetryMode::Off => return,
            SymmetryMode::Horizontal => {
                let y = rect.top() + (axis as f32 * 15. + 30. - world.top()) * camera.zoom;
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)]
            }
            SymmetryMode::Vertical => {
                let x = rect.left() + (axis as f32 * 30. - world.left()) * camera.zoom;
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())]
            }
        };
        painter.line_segment(
            points,
            egui::Stroke::new(1.5, Color32::from_rgb(70, 210, 255)),
        );
    }

    pub fn paint_terrain_preview(
        &mut self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
        at: Option<Cell>,
        replaces_terrain: bool,
    ) {
        self.draw_terrain_preview(
            painter,
            scene,
            &mut MarkerLabels::new(rect),
            camera,
            at,
            replaces_terrain,
        );
    }

    pub fn draw_terrain_preview(
        &mut self,
        painter: &egui::Painter,
        scene: &MapScene,
        labels: &mut MarkerLabels,
        camera: &crate::camera::MapCamera,
        at: Option<Cell>,
        replaces_terrain: bool,
    ) {
        let rect = labels.viewport;
        self.set_framework(self.framework);
        self.gesture.terrain_hover = at;
        self.draw_local_generator(painter, scene, rect, camera);
        self.paint_symmetry_axis(painter, scene, rect, camera);
        if self.session.document.is_some() && self.raise_lower_preview_active() {
            self.raise_lower_preview(painter, scene, labels, camera, at);
            return;
        }
        if self.tool == Tool::Erase {
            self.erase_preview(painter, scene, rect, camera, at);
            return;
        }
        if self.tool != Tool::Terrain {
            return;
        }
        if self.gesture.flatten.active() {
            self.flatten_preview(painter, scene, labels, camera);
            return;
        }
        if self.fill_active_or_requested() {
            self.fill_preview(painter, scene, labels, camera, at);
            return;
        }
        let at = if self.gesture_active() && self.uses_brush_direction() {
            self.gesture.brush_direction.preview(at)
        } else {
            at
        };
        let (Some(at), Some(doc)) = (
            at.or_else(|| self.gesture.plateau.road_draft_end()),
            self.session.document.as_ref(),
        ) else {
            return;
        };
        if self.terrain_mode.planned() {
            self.plateau_preview(painter, scene, labels, camera, at, replaces_terrain);
            return;
        }
        let mut placement_error = None;
        let cells = if self.terrain_mode == TerrainMode::Template {
            let Some(brush) = scene.brushes.get(self.brush) else {
                return;
            };
            match terrain_tools::template_placement(doc, scene, brush, at, self.template_level) {
                Ok(cells) => {
                    if self.framework {
                        let mut sorted = cells.clone();
                        sorted.sort_by_key(|(at, _)| (u32::from(at[0]) + u32::from(at[1]), at[0]));
                        for (at, value) in sorted {
                            self.ui_state.framework_textures.draw(
                                painter,
                                scene,
                                crate::framework_view::View {
                                    rect,
                                    camera,
                                    flat: self.flat_view,
                                },
                                at,
                                value,
                                Color32::from_white_alpha(210),
                            );
                        }
                    }
                    if !self.flat_view
                        && !self.framework
                        && let Some(texture) = terrain_ui::template_texture(
                            &mut self.ui_state,
                            painter.ctx(),
                            scene,
                            brush.key,
                        )
                    {
                        let t = &scene.palette.templates[&(brush.key.tile_id, brush.key.variant)];
                        let sub = usize::from(brush.key.sub_tile);
                        let anchor_height = t.cells[sub].unwrap().height;
                        let base =
                            i32::from(cells.iter().find(|(cell, _)| *cell == at).unwrap().1.level)
                                - i32::from(anchor_height);
                        let x = i32::from(at[0]) - sub as i32 % i32::from(t.width);
                        let y = i32::from(at[1]) - sub as i32 / i32::from(t.width);
                        let image =
                            &scene.palette.previews[&(brush.key.tile_id, brush.key.variant)];
                        let origin = egui::pos2(
                            (x - y) as f32 * 30.,
                            (x + y) as f32 * 15. - base as f32 * 15.,
                        ) + egui::vec2(
                            image.info.offset[0] as f32,
                            image.info.offset[1] as f32,
                        );
                        let world = camera.world_rect(rect);
                        let target = egui::Rect::from_min_size(
                            rect.min + (origin - world.min) * camera.zoom,
                            egui::vec2(image.info.width as f32, image.info.height as f32)
                                * camera.zoom,
                        );
                        painter.image(
                            texture.id(),
                            target,
                            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                            Color32::from_white_alpha(170),
                        );
                    }
                    cells
                        .into_iter()
                        .map(|(cell, value)| (cell, value.level))
                        .collect()
                }
                Err(error) => {
                    placement_error = Some(error);
                    terrain_tools::footprint(scene, brush, at)
                        .map(|cells| {
                            cells
                                .into_iter()
                                .map(|(cell, _, _)| {
                                    (cell, terrain_tools::value(doc, scene, cell).level)
                                })
                                .collect()
                        })
                        .unwrap_or_else(|_| vec![(at, terrain_tools::value(doc, scene, at).level)])
                }
            }
        } else {
            brush_stroke::brush_cells(at, self.radius)
                .filter(|&cell| doc.contains_cell(cell))
                .map(|cell| {
                    let mut level = terrain_tools::value(doc, scene, cell).level;
                    if self.terrain_mode == TerrainMode::Subtile
                        && let Some(brush) = scene.brushes.get(self.brush)
                    {
                        match terrain_tools::subtile_placement_at_height(
                            doc,
                            scene,
                            brush,
                            cell,
                            self.template_level,
                        ) {
                            Ok(v) => level = v.level,
                            Err(error) => {
                                placement_error.get_or_insert(error);
                            }
                        }
                    }
                    (cell, level)
                })
                .collect()
        };
        let color = if placement_error.is_none() {
            Color32::from_rgb(80, 220, 170)
        } else {
            Color32::from_rgb(245, 90, 80)
        };
        let world = camera.world_rect(rect);
        for (cell, level) in cells {
            let (x, y) = vera20k_core::map::terrain::iso_to_screen(
                cell[0],
                cell[1],
                if self.flat_view { 0 } else { level },
            );
            let p = egui::pos2(x + 30., y + 15.);
            let center = rect.min + (p - world.min) * camera.zoom;
            let points = [[0., -15.], [30., 0.], [0., 15.], [-30., 0.]]
                .map(|[x, y]| center + egui::vec2(x, y) * camera.zoom);
            painter.add(egui::Shape::convex_polygon(
                points.to_vec(),
                if self.flat_view && !self.framework {
                    crate::flat_view::height_color(level)
                } else {
                    color.gamma_multiply(0.12)
                },
                egui::Stroke::new(1., color),
            ));
            if self.flat_view && camera.zoom >= 0.65 {
                painter.text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    (level as i8).to_string(),
                    egui::FontId::monospace(11.),
                    color,
                );
            }
        }
        if let Some(error) = placement_error {
            labels.terrain_hint(painter, &error.to_string(), Color32::LIGHT_RED);
        }
    }
    fn erase_preview(
        &self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
        at: Option<Cell>,
    ) {
        if !self.gesture_active() && !self.erase_layers.any() {
            return;
        }
        let at = if self.gesture_active() {
            self.gesture.brush_direction.preview(at)
        } else {
            at
        };
        let (Some(at), Some(doc)) = (at, self.session.document.as_ref()) else {
            return;
        };
        let size = self
            .gesture
            .stroke
            .as_ref()
            .map_or(self.erase_brush_size, |stroke| stroke.settings().radius);
        let color = Color32::from_rgb(245, 150, 80);
        let world = camera.world_rect(rect);
        for cell in brush_stroke::brush_cells(at, size).filter(|&cell| doc.contains_cell(cell)) {
            let points = if self.flat_view {
                crate::flat_view::points(cell, rect, camera)
            } else {
                let level = terrain_tools::value(doc, scene, cell).level;
                let (x, y) = vera20k_core::map::terrain::iso_to_screen(cell[0], cell[1], level);
                let center = rect.min + (egui::pos2(x + 30., y + 15.) - world.min) * camera.zoom;
                [[0., -15.], [30., 0.], [0., 15.], [-30., 0.]]
                    .map(|[x, y]| center + egui::vec2(x, y) * camera.zoom)
            };
            painter.add(egui::Shape::convex_polygon(
                points.to_vec(),
                color.gamma_multiply(0.12),
                egui::Stroke::new(1., color),
            ));
        }
    }
}
