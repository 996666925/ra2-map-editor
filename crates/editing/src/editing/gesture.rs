//! Pointer-driven map edits, frozen gesture inputs, and canvas previews.
use super::*;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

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
            (
                self.stroke
                    .as_ref()
                    .is_some_and(|stroke| stroke.settings().tool.brush()),
                GestureKind::Brush,
            ),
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

    /// Actual transient owners, including tunnel drafts which are not pointer-busy gestures.
    pub fn interaction_state(&self) -> serde_json::Value {
        use serde_json::json;
        let kind = self.gesture.kind().map(|kind| match kind {
            GestureKind::Brush => "brush",
            GestureKind::Object => "object_brush",
            GestureKind::Fill => "fill",
            GestureKind::Flatten => "flatten",
            GestureKind::Plateau => "terrain_path",
            GestureKind::Region => "region_selection",
        });
        let active = kind.is_some()
            || self.gesture.tunnel_edit.has_draft()
            || self.gesture.picking_height
            || self.tool == Tool::Move;
        json!({"active":active,"gesture":kind,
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
        let height = match self.gesture.kind() {
            Some(GestureKind::Brush) => self
                .gesture
                .stroke
                .as_ref()
                .map(BrushStroke::settings)
                .is_some_and(|settings| {
                    settings.tool == Tool::Terrain
                        && settings.mode.edits_height()
                        && settings.smooth
                }),
            _ => {
                self.tool == Tool::Terrain
                    && self.terrain_mode.edits_height()
                    && self.smooth_heights
            }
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
        if self.gesture.flatten.active() {
            return true;
        }
        if self.gesture.object_brush.active() {
            return true;
        }
        let (tool, mode) = if self.gesture_active() {
            let Some(stroke) = self.gesture.stroke.as_ref().map(BrushStroke::settings) else {
                return false;
            };
            (stroke.tool, stroke.mode)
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
        let active = self.gesture.kind();
        let at = if active.is_some() && self.uses_brush_direction() && (press || down || release) {
            self.gesture.brush_direction.constrain(at, press)
        } else {
            at
        };
        match active {
            Some(GestureKind::Object) => {
                self.object_pointer(scene, at, press, down, release);
                return;
            }
            Some(GestureKind::Fill) => {
                self.fill_pointer(scene, at, press, down, release);
                return;
            }
            Some(GestureKind::Flatten) => {
                self.flatten_pointer(scene, at, press, down, release);
                return;
            }
            Some(GestureKind::Plateau) => {
                self.plateau_pointer(scene, at, press, down, release);
                return;
            }
            Some(GestureKind::Region) => {
                self.region_pointer(scene, at, press, down, release);
                return;
            }
            Some(GestureKind::Brush) | None => {}
        }
        if active.is_none() {
            if press
                && matches!(
                    self.tool,
                    Tool::Terrain
                        | Tool::Ore
                        | Tool::Gems
                        | Tool::Overlay
                        | Tool::Erase
                        | Tool::Place
                        | Tool::Move
                        | Tool::Clone
                        | Tool::Paste
                        | Tool::RegionMove
                        | Tool::Waypoint
                        | Tool::Tunnel
                )
            {
                if self.gesture.pending_symmetry.is_none() {
                    self.gesture.pending_symmetry =
                        Some((self.symmetry, self.symmetry_offset(scene), self.tool));
                }
            } else if press {
                self.gesture.pending_symmetry = None;
            }
        }
        if active.is_none()
            && self.tool == Tool::Terrain
            && matches!(
                self.terrain_mode,
                TerrainMode::Flatten | TerrainMode::HeightFill
            )
            && self.gesture.picking_height
        {
            if press && let Some(at) = at {
                match ra2_map_scene::height_tools::sample(
                    self.session.document.as_ref().unwrap(),
                    scene,
                    at,
                ) {
                    Ok(level) => {
                        self.flatten_level = level;
                        if self.terrain_mode == TerrainMode::Flatten {
                            self.flatten_fixed = true;
                        }
                        self.gesture.picking_height = false;
                        self.status =
                            tr!(editing.picked_level_click_target_ground_hold, arg0 = level);
                    }
                    Err(e) => self.status = format!("{e:#}"),
                }
            }
            return;
        }
        if active.is_none() && self.tool == Tool::Tunnel {
            if press && !self.check_property_draft() {
                return;
            }
            if press && !self.gesture.tunnel_edit.has_draft() {
                self.gesture.tunnel_edit.begin_new();
            }
            if (press || down || release)
                && let Some(at) = at
                && let Err(error) = self
                    .gesture
                    .tunnel_edit
                    .append_pointer(self.session.document.as_ref().unwrap(), at)
            {
                self.status = format!("{error:#}");
            }
            return;
        }
        if active.is_none() && press && self.tool != Tool::Select && !self.check_property_draft() {
            return;
        }
        let at = if active.is_none() && self.uses_brush_direction() && (press || down || release) {
            self.gesture.brush_direction.constrain(at, press)
        } else {
            at
        };
        if active.is_none() && self.object_pointer(scene, at, press, down, release) {
            return;
        }
        if active.is_none() && self.fill_pointer(scene, at, press, down, release) {
            return;
        }
        if active.is_none() && self.plateau_pointer(scene, at, press, down, release) {
            return;
        }
        if active.is_none() && self.flatten_pointer(scene, at, press, down, release) {
            return;
        }
        if active.is_none() && self.region_pointer(scene, at, press, down, release) {
            return;
        }
        // A click picks up the object; dragging can also place it on release.
        // Releasing the initial click in the same cell keeps click-to-place active.
        let mut finish_move = false;
        if active.is_none()
            && self.tool == Tool::Move
            && let Some(pickup) = &mut self.gesture.move_pickup
        {
            let left_cell = at != Some(pickup.cell);
            finish_move = pickup.held && release && left_cell && at.is_some();
            if release {
                pickup.held = false;
            }
            if press || (!pickup.held && left_cell) {
                self.gesture.move_pickup = None;
            }
        }
        if active.is_none() && (press || finish_move) {
            self.gesture.feedback.clear();
            self.gesture.stroke = Some(BrushStroke::new(StrokeSettings {
                tool: self.tool,
                mode: self.terrain_mode,
                erase_layers: self.erase_layers,
                brush: self.brush,
                radius: if self.tool == Tool::Terrain && self.terrain_mode == TerrainMode::Template
                {
                    1
                } else {
                    self.brush_size()
                },
                lat: self.auto_lat && !(self.gesture.brush_ctrl && self.gesture.brush_shift),
                smooth: self.smooth_heights,
                level: self.flatten_level,
                height_change: self.height_change(),
                height_origin: at,
                height_connected: self.gesture.brush_ctrl,
                height_steep: self.gesture.brush_shift,
                height_vertices: self.height_vertices && self.smooth_heights,
                height_force: self.gesture.brush_ctrl
                    && self.gesture.brush_shift
                    && self.smooth_heights,
                walls: self.auto_walls,
                overlay: self.overlay_id,
                frame: self.overlay_frame,
                template_level: self.template_level,
            }));
            if self.tool == Tool::Select {
                if self.select_from_canvas(marker)
                    && let Some(origin) = self
                        .selected
                        .and_then(|id| self.records.get(&id))
                        .and_then(Record::cell)
                {
                    self.activate_tool(Tool::Move);
                    if self.tool == Tool::Move {
                        // A label or sprite may extend beyond the map. Prefer the
                        // pressed cell so a stationary click never moves the record.
                        self.gesture.move_pickup = Some(MovePickup {
                            cell: at.unwrap_or(origin),
                            held: !release,
                        });
                        if self.gesture.pending_symmetry.is_none() {
                            self.gesture.pending_symmetry =
                                Some((self.symmetry, self.symmetry_offset(scene), Tool::Move));
                        }
                    }
                }
            } else if self.tool == Tool::Pick {
                if let Some(at) = at
                    && let Some(value) = self
                        .session
                        .document
                        .as_ref()
                        .and_then(|doc| doc.terrain(at))
                    && let Some(tile) = scene.palette.raw_ids.get(&value.tile)
                    && let Some(index) = scene
                        .brushes
                        .iter()
                        .position(|b| b.key.tile_id == *tile && b.key.sub_tile == value.sub)
                {
                    self.select_terrain_material(index, true);
                }
            } else if self.tool.brush() && at.is_some() {
                // The brush writes below from the press-time settings snapshot.
            } else if let Some(at) = at {
                let result = (|| -> Result<()> {
                    let doc = self.session.document.as_mut().unwrap();
                    match self.tool {
                        Tool::Waypoint => doc.waypoint(self.waypoint, at)?,
                        Tool::Move => {
                            let id = self
                                .selected
                                .context(tr!(editing.select_object_waypoint_first))?;
                            let record = self
                                .records
                                .get(&id)
                                .context(tr!(editing.selected_object_no_longer_exists))?
                                .moved(at)?;
                            super::object_commands::move_records(
                                doc,
                                scene,
                                &[(id, record)],
                                self.allow_overlap,
                                self.auto_walls,
                            )?;
                        }
                        Tool::Clone => {
                            let id = self
                                .selected
                                .context(tr!(editing.select_object_clone_first))?;
                            let record = self
                                .records
                                .get(&id)
                                .context(tr!(editing.selected_object_no_longer_exists))?
                                .moved(at)?;
                            self.selected = Some(super::object_commands::copy_record(
                                doc,
                                scene,
                                record,
                                self.allow_overlap,
                                self.auto_walls,
                            )?);
                        }
                        _ => {}
                    }
                    Ok(())
                })();
                match result {
                    Ok(()) => {
                        self.commit(scene, self.tool.name_key());
                        let id = self.selected;
                        self.select(id);
                        if self.tool == Tool::Move {
                            self.activate_tool(Tool::Select);
                        }
                    }
                    Err(e) => self.status = format!("{e:#}"),
                }
            }
        }
        // Capture settings on press: releasing over a sidebar must still finish
        // the original tool's transaction. Deduplicate cells for height strokes.
        if self.gesture_active() && (down || press || release) {
            let stroke = self
                .gesture
                .stroke
                .as_ref()
                .expect("active stroke settings")
                .settings();
            if let Some(origin) = self.gesture.brush_direction.line_origin() {
                let rewind = {
                    let (stroke, document, feedback) = (
                        &mut self.gesture.stroke,
                        &mut self.session.document,
                        &mut self.gesture.feedback,
                    );
                    let stroke = stroke.as_mut().expect("active stroke settings");
                    stroke.remember_line_segment(document.as_ref().unwrap(), feedback);
                    stroke.rewind_line_if_pointer_moved(
                        document.as_mut().unwrap(),
                        feedback,
                        origin,
                        at,
                    )
                };
                match rewind {
                    Ok(true) => {
                        self.cache(scene);
                    }
                    Ok(false) => {}
                    Err(error) => {
                        self.abort_stroke(scene, error);
                        return;
                    }
                }
            } else {
                self.gesture
                    .stroke
                    .as_mut()
                    .expect("active stroke settings")
                    .clear_line_segment();
            }
            if let Some(at) = at {
                let line = self
                    .gesture
                    .stroke
                    .as_mut()
                    .expect("active stroke settings")
                    .sample_line(Some(at));
                let symmetry = self.gesture.pending_symmetry;
                for center in line {
                    for dx in 0..stroke.radius {
                        for dy in 0..stroke.radius {
                            let x =
                                i32::from(center[0]) + i32::from(dx) - i32::from(stroke.radius / 2);
                            let y =
                                i32::from(center[1]) + i32::from(dy) - i32::from(stroke.radius / 2);
                            if !(0..i32::from(MAX_CELL_SIDE)).contains(&x)
                                || !(0..i32::from(MAX_CELL_SIDE)).contains(&y)
                            {
                                continue;
                            }
                            let cell = [x as u16, y as u16];
                            if !self.session.document.as_ref().unwrap().contains_cell(cell) {
                                continue;
                            }
                            if stroke.tool == Tool::Terrain {
                                if stroke.mode.edits_height() {
                                    self.gesture
                                        .stroke
                                        .as_mut()
                                        .expect("active stroke settings")
                                        .record(cell);
                                    self.gesture.feedback.insert(cell);
                                } else if let Err(e) = self.stamp_terrain_brush(scene, stroke, cell)
                                {
                                    self.abort_stroke(scene, e);
                                    return;
                                }
                                continue;
                            }
                            let mirrored = symmetry.and_then(|(mode, offset, _)| {
                                Self::mirror_cell(scene, cell, mode, offset)
                            });
                            for cell in std::iter::once(cell).chain(mirrored) {
                                let doc = self.session.document.as_mut().unwrap();
                                if doc.check_cell(cell).is_err()
                                    || !self
                                        .gesture
                                        .stroke
                                        .as_mut()
                                        .expect("active stroke settings")
                                        .record(cell)
                                {
                                    continue;
                                }
                                if stroke.tool == Tool::Erase && !stroke.erase_layers.overlays {
                                    self.gesture.feedback.insert(cell);
                                    continue;
                                }
                                let result = (|| -> Result<Vec<Cell>> {
                                    match stroke.tool {
                                        Tool::Erase => {
                                            let mut changed = if let Some(plan) =
                                                ra2_map_scene::bridge_tools::erase_head(
                                                    doc, scene, cell,
                                                )? {
                                                plan.apply(doc)?
                                            } else {
                                                Vec::new()
                                            };
                                            doc.set(
                                                Target::Overlay(cell),
                                                Some(Value::Overlay(NO_OVERLAY_ID, 0)),
                                            )?;
                                            changed.push(cell);
                                            Ok(changed)
                                        }
                                        Tool::Ore | Tool::Gems | Tool::Overlay => {
                                            let id = match stroke.tool {
                                                Tool::Ore => {
                                                    scene.catalog.ore.context(tr!(editing
                                                        .no_ore_overlay_registered_current_rules))?
                                                }
                                                Tool::Gems => {
                                                    scene.catalog.gems.context(tr!(editing
                                                        .no_gem_overlay_registered_current_rules))?
                                                }
                                                _ => stroke.overlay,
                                            };
                                            doc.set(
                                                Target::Overlay(cell),
                                                Some(Value::Overlay(
                                                    id,
                                                    if id == NO_OVERLAY_ID {
                                                        0
                                                    } else {
                                                        stroke.frame
                                                    },
                                                )),
                                            )?;
                                            Ok(vec![cell])
                                        }
                                        _ => Ok(Vec::new()),
                                    }
                                })();
                                match result {
                                    Ok(cells) => {
                                        for changed in cells {
                                            self.gesture.feedback.insert(changed);
                                            let v = doc.overlay(changed);
                                            if v.0 == NO_OVERLAY_ID {
                                                self.overlays.remove(&changed);
                                            } else {
                                                self.overlays.insert(changed, v);
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        self.abort_stroke(scene, e);
                                        return;
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                self.gesture
                    .stroke
                    .as_mut()
                    .expect("active stroke settings")
                    .sample_line(None);
            }
        }
        if self.gesture_active() && (release || !down) {
            let stroke = self.gesture.stroke.take().expect("active stroke settings");

            let result = stroke.finish(
                self.session.document.as_mut().unwrap(),
                scene,
                &mut self.gesture.height_edit,
                &mut self.gesture.feedback,
            );
            match result {
                Ok(summary) => {
                    if !summary.mirrors_at_commit {
                        // Both halves were edited during the drag, including
                        // LAT/wall/bridge repair work. Don't reflect them again.
                        self.gesture.pending_symmetry = None;
                    }
                    self.commit(scene, summary.name);
                    self.status = tr!(
                        common.cells,
                        arg0 = crate::i18n::text(summary.name),
                        arg1 = summary.feedback_count
                    );
                    if summary.clear_feedback {
                        self.gesture.feedback.clear();
                    }
                }
                Err(e) => self.abort_stroke(scene, e),
            }
        }
    }
    fn stamp_terrain_brush(
        &mut self,
        scene: &MapScene,
        stroke: StrokeSettings,
        cell: Cell,
    ) -> Result<()> {
        let doc = self.session.document.as_mut().unwrap();
        let brush = scene
            .brushes
            .get(stroke.brush)
            .context(tr!(editing.choose_terrain))?;
        let whole = stroke.mode == TerrainMode::Template;
        let symmetry = self
            .gesture
            .pending_symmetry
            .map(|(mode, axis, _)| (mode, axis));
        let mut edits: BTreeMap<Cell, TerrainValue> = if whole {
            let Some(footprint) = terrain_tools::drag_template_footprint(doc, scene, brush, cell)?
            else {
                return Ok(());
            };
            if footprint
                .iter()
                .any(|(at, _, _)| self.gesture.stroke.as_ref().unwrap().contains(at))
            {
                return Ok(());
            }
            terrain_tools::template_placement(doc, scene, brush, cell, stroke.template_level)?
                .into_iter()
                .collect()
        } else {
            if self.gesture.stroke.as_ref().unwrap().contains(&cell) {
                return Ok(());
            }
            BTreeMap::from([(
                cell,
                terrain_tools::subtile_placement_at_height(
                    doc,
                    scene,
                    brush,
                    cell,
                    stroke.template_level,
                )?,
            )])
        };
        if let Some((mode, offset)) = symmetry
            && mode != SymmetryMode::Off
        {
            // Plan the two stamps before either is written. Never leave a
            // partial reflected template at an edge or an overlapping stamp.
            let reflected = edits
                .iter()
                .map(|(&at, &value)| {
                    let to = Self::mirror_cell(scene, at, mode, offset)?;
                    doc.check_cell(to).ok()?;
                    let value = if at == to && !whole {
                        value
                    } else {
                        Self::mirror_terrain_value(scene, value, at, to, mode, offset)?
                    };
                    Some((to, value))
                })
                .collect::<Option<Vec<_>>>();
            if let Some(reflected) = reflected {
                if reflected.iter().any(|(at, value)| {
                    self.gesture.stroke.as_ref().unwrap().contains(at)
                        || edits.get(at).is_some_and(|v| v != value)
                }) {
                    return Ok(());
                }
                edits.extend(reflected);
            }
        }
        for (at, value) in edits {
            if !self.gesture.stroke.as_mut().unwrap().record(at) {
                continue;
            }
            if doc.terrain(at) != Some(value) {
                doc.set(Target::Terrain(at), Some(Value::Terrain(value)))?;
                self.gesture.feedback.insert(at);
            }
        }
        Ok(())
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
        if self.terrain_mode == TerrainMode::Bridge
            && self.bridge_layers
            && self.bridge_kind.high()
            && !self.gesture_active()
            && let Some(doc) = self.session.document.as_ref()
            && let Some((span, row)) = self.ui_state.layer_selection.row(doc)
        {
            let world = camera.world_rect(rect);
            for at in span.cells(row) {
                let level = if self.flat_view { 0 } else { span.level };
                let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], level);
                let center = rect.min + (egui::pos2(x + 30., y + 15.) - world.min) * camera.zoom;
                let points = [[0., -15.], [30., 0.], [0., 15.], [-30., 0.]]
                    .map(|[dx, dy]| center + egui::vec2(dx, dy) * camera.zoom);
                painter.add(egui::Shape::convex_polygon(
                    points.to_vec(),
                    Color32::from_rgba_unmultiplied(25, 200, 240, 45),
                    egui::Stroke::new(1.5, Color32::from_rgb(53, 223, 255)),
                ));
            }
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
            let radius = self.radius;
            (0..radius)
                .flat_map(|dx| (0..radius).map(move |dy| (dx, dy)))
                .filter_map(|(dx, dy)| {
                    let x = i32::from(at[0]) + i32::from(dx) - i32::from(radius / 2);
                    let y = i32::from(at[1]) + i32::from(dy) - i32::from(radius / 2);
                    if !(0..i32::from(MAX_CELL_SIDE)).contains(&x)
                        || !(0..i32::from(MAX_CELL_SIDE)).contains(&y)
                    {
                        return None;
                    }
                    let cell = [x as u16, y as u16];
                    doc.check_cell(cell).ok()?;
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
                    Some((cell, level))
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
            .filter(|_| self.gesture_active())
            .map_or(self.erase_brush_size, |stroke| stroke.settings().radius);
        let color = Color32::from_rgb(245, 150, 80);
        let world = camera.world_rect(rect);
        for dx in 0..size {
            for dy in 0..size {
                let Some(x) = at[0].checked_add_signed(dx as i16 - (size / 2) as i16) else {
                    continue;
                };
                let Some(y) = at[1].checked_add_signed(dy as i16 - (size / 2) as i16) else {
                    continue;
                };
                let cell = [x, y];
                if !doc.contains_cell(cell) {
                    continue;
                }
                let points = if self.flat_view {
                    crate::flat_view::points(cell, rect, camera)
                } else {
                    let level = terrain_tools::value(doc, scene, cell).level;
                    let (x, y) = vera20k_core::map::terrain::iso_to_screen(cell[0], cell[1], level);
                    let center =
                        rect.min + (egui::pos2(x + 30., y + 15.) - world.min) * camera.zoom;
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
}
