//! Region interaction and overlays; document transforms and placement rules live below app.
use super::*;
use crate::i18n::tr;
use ra2_map_document::player_starts::PlayerSlots;
use ra2_map_document::region::{self, Clipboard, RegionLayers};
use ra2_map_scene::placement;
use vera20k_core::map::cell_index::MAX_CELL_SIDE;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;
mod ore;
pub(crate) mod transfer;

#[derive(Clone, Copy, Default, PartialEq)]
enum SelectionOp {
    #[default]
    Replace,
    Add,
    Subtract,
}

/// The payload, page text and identity always refer to the same copy.
struct RegionClipboard {
    data: std::sync::Arc<Clipboard>,
    text: String,
    content_id: String,
}

#[derive(Default)]
pub(super) struct RegionEdit {
    pub cells: BTreeSet<Cell>,
    clipboard: Option<RegionClipboard>,
    pub layers: RegionLayers,
    custom: bool,
    op: SelectionOp,
    drag: Option<SelectionDrag>,
    input_op: Option<SelectionOp>,
    revision: u64,
    ore: ore::OreStats,
    preview: Option<Preview>,
}
struct SelectionDrag {
    interaction_id: String,
    start: Cell,
    last: Cell,
    before: BTreeSet<Cell>,
    op: SelectionOp,
    custom: bool,
}

#[derive(Default)]
struct Preview {
    key: String,
    cells: Vec<(Cell, u8)>,
    records: Vec<PreviewRecord>,
    ground: Vec<(Cell, crate::document::TerrainValue)>,
    waypoints: BTreeMap<Cell, PreviewWaypoints>,
    cell_tags: Vec<(egui::Pos2, String)>,
    error: Option<String>,
}
struct PreviewWaypoints {
    origin: egui::Pos2,
    numbers: Vec<(String, bool)>,
}
struct PreviewRecord {
    binding: Option<(MarkerIcon, String)>,
    record: Record,
    at: Cell,
    ground: crate::document::TerrainValue,
    overlay: u16,
    world_z: i32,
}

fn clear_tile(scene: &MapScene) -> i32 {
    scene
        .palette
        .tile_ids
        .and_then(|ids| u16::try_from(ids.clear).ok())
        .and_then(|id| scene.catalog.raw_tiles.get(&id))
        .copied()
        .unwrap_or(0)
}

impl RegionEdit {
    pub(super) fn clipboard(&self) -> Option<&Clipboard> {
        self.clipboard.as_ref().map(|clip| clip.data.as_ref())
    }

    pub(super) fn interaction_summary(&self) -> Option<serde_json::Value> {
        let drag = self.drag.as_ref()?;
        Some(
            serde_json::json!({"id":drag.interaction_id,"start":drag.start,"last":drag.last,
            "before":super::gesture::interaction_cells(drag.before.iter().copied())}),
        )
    }
    pub fn active(&self) -> bool {
        self.drag.is_some()
    }

    fn dimensions(&self) -> Option<[usize; 2]> {
        let mut cells = self.cells.iter();
        let &[x, y] = cells.next()?;
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (x, x, y, y);
        for &[x, y] in cells {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        Some([
            usize::from(max_x - min_x) + 1,
            usize::from(max_y - min_y) + 1,
        ])
    }

    pub(super) fn invalidate_preview(&mut self) {
        self.preview = None;
        self.revision += 1;
    }
    pub fn cancel(&mut self) {
        self.input_op = None;
        if let Some(drag) = self.drag.take() {
            self.cells = drag.before;
        }
        self.preview = None;
        self.revision += 1;
    }
}
#[derive(Clone, Copy)]
pub(super) enum Action {
    Copy,
    Cut,
    Paste,
    Move,
    Delete,
    Clone,
}
impl Editor {
    pub fn region_configuration(&self) -> ra2_map_mcp::contracts::RegionConfiguration {
        use ra2_map_mcp::contracts::{RegionConfiguration, SelectionAction};
        let r = &self.gesture.region;
        RegionConfiguration {
            custom: r.custom,
            selection_action: match r.op {
                SelectionOp::Replace => SelectionAction::Replace,
                SelectionOp::Add => SelectionAction::Add,
                SelectionOp::Subtract => SelectionAction::Subtract,
            },
            layers: Self::region_layer_contract(r.layers),
        }
    }
    fn region_layer_contract(layers: RegionLayers) -> ra2_map_mcp::spatial::RegionLayers {
        ra2_map_mcp::spatial::RegionLayers {
            terrain: layers.terrain,
            overlays: layers.overlays,
            structures: layers.objects[0],
            units: layers.objects[1],
            infantry: layers.objects[2],
            aircraft: layers.objects[3],
            trees: layers.objects[4],
            smudges: layers.objects[5],
            waypoints: layers.waypoints,
            cell_tags: layers.cell_tags,
        }
    }
    pub fn effective_region_layers(&self) -> ra2_map_mcp::spatial::RegionLayers {
        Self::region_layer_contract(self.region_operation_layers())
    }
    fn region_operation_layers(&self) -> RegionLayers {
        self.gesture
            .region
            .layers
            .visible(self.layers)
            .with_cell_tags_visible(self.task_labels)
    }
    pub fn set_region_configuration(
        &mut self,
        configuration: &ra2_map_mcp::contracts::RegionConfiguration,
    ) {
        use ra2_map_mcp::contracts::SelectionAction;
        let l = &configuration.layers;
        self.publish_region_options(
            RegionLayers {
                terrain: l.terrain,
                overlays: l.overlays,
                objects: [
                    l.structures,
                    l.units,
                    l.infantry,
                    l.aircraft,
                    l.trees,
                    l.smudges,
                ],
                waypoints: l.waypoints,
                cell_tags: l.cell_tags,
            },
            configuration.custom,
            match configuration.selection_action {
                SelectionAction::Replace => SelectionOp::Replace,
                SelectionAction::Add => SelectionOp::Add,
                SelectionAction::Subtract => SelectionOp::Subtract,
            },
        );
    }
    fn publish_region_options(&mut self, layers: RegionLayers, custom: bool, op: SelectionOp) {
        let region = &mut self.gesture.region;
        if region.layers != layers || region.custom != custom || region.op != op {
            region.layers = layers;
            region.custom = custom;
            region.op = op;
            region.invalidate_preview();
        }
    }
    pub fn region_modifiers(&mut self, modifiers: egui::Modifiers) {
        self.gesture.region.input_op = if modifiers.alt {
            Some(SelectionOp::Subtract)
        } else if modifiers.shift {
            Some(SelectionOp::Add)
        } else {
            None
        };
    }
    pub(super) fn region_action(&mut self, scene: &MapScene, action: Action) {
        if !self.check_property_draft() {
            return;
        }
        if self.gesture_active() {
            self.status = tr!(editing.finish_current_operation_first).into();
            return;
        }
        let result = (|| -> Result<()> {
            if matches!(action, Action::Clone) {
                ensure!(
                    self.selected.is_some(),
                    tr!(editing.select_object_clone_first)
                );
                self.activate_tool(Tool::Clone);
                return Ok(());
            }
            if matches!(action, Action::Paste) {
                ensure!(
                    self.gesture.region.clipboard().is_some(),
                    tr!(editing.copy_region_first)
                );
                self.tool = Tool::Paste;
                return Ok(());
            }
            ensure!(
                !self.gesture.region.cells.is_empty(),
                tr!(common.select_region_first)
            );
            if matches!(action, Action::Move) {
                self.tool = Tool::RegionMove;
                return Ok(());
            }
            let offset = self.symmetry_offset(scene);
            let layers = self.region_operation_layers();
            let clip = std::sync::Arc::new(Clipboard::capture(
                self.session
                    .document
                    .as_ref()
                    .context(tr!(common.no_editable_map))?,
                &self.gesture.region.cells,
                layers,
            )?);
            if matches!(action, Action::Copy | Action::Cut) {
                self.publish_region_clipboard(Some(clip.clone()));
            }
            if matches!(action, Action::Cut | Action::Delete) {
                self.gesture.pending_symmetry = Some((self.symmetry, offset, Tool::Erase));
                transfer::cut(
                    self.session
                        .document
                        .as_mut()
                        .context(tr!(common.no_editable_map))?,
                    scene,
                    &clip,
                    &self.gesture.region.cells,
                    &transfer::Options {
                        auto_lat: self.auto_lat,
                        auto_walls: self.auto_walls,
                        allow_overlap: self.allow_overlap,
                    },
                )?;
                self.commit(
                    scene,
                    if matches!(action, Action::Cut) {
                        crate::i18n::source!(editing.cut_region)
                    } else {
                        crate::i18n::source!(editing.delete_region)
                    },
                );
            }
            self.status = if matches!(action, Action::Copy | Action::Cut) {
                tr!(
                    editing.copied_cells_cells_objects_objects_press,
                    cells = clip.cells.len(),
                    objects = clip.records.len()
                )
            } else {
                tr!(
                    editing.deleted_cells_cells_objects_objects,
                    cells = clip.cells.len(),
                    objects = clip.records.len()
                )
            };
            Ok(())
        })();
        if let Err(e) = result {
            self.gesture.pending_symmetry = None;
            self.status = format!("{e:#}");
        }
        self.gesture.region.preview = None;
        self.gesture.region.revision += 1;
    }
    /// Apply current visibility to a private copy before both validation and
    /// insertion. Turning a layer back on must restore the clipboard contents.
    fn transfer_clipboard(&self, doc: &MapDocument, moving: bool) -> Result<Clipboard> {
        if moving {
            return Clipboard::capture(
                doc,
                &self.gesture.region.cells,
                self.region_operation_layers(),
            );
        }
        let mut clip = self
            .gesture
            .region
            .clipboard()
            .context(tr!(editing.copy_region_first))?
            .clone();
        clip.layers = clip
            .layers
            .visible(self.layers)
            .with_cell_tags_visible(self.task_labels);
        clip.records
            .retain(|(_, r)| clip.layers.includes(&r.section));
        if !clip.layers.overlays {
            for cell in &mut clip.cells {
                cell.overlay = None;
            }
        }
        Ok(clip)
    }
    fn paste_region(&mut self, scene: &MapScene, at: Cell, moving: bool) -> Result<()> {
        let clip = self.transfer_clipboard(
            self.session
                .document
                .as_ref()
                .context(tr!(common.no_editable_map))?,
            moving,
        )?;
        let result = transfer::paste(
            self.session
                .document
                .as_mut()
                .context(tr!(common.no_editable_map))?,
            scene,
            &clip,
            at,
            moving,
            &transfer::Options {
                auto_lat: self.auto_lat,
                auto_walls: self.auto_walls,
                allow_overlap: self.allow_overlap,
            },
        )?;
        self.gesture.feedback = result.touched;
        if moving {
            self.gesture.region.cells = result.cells;
            self.tool = Tool::Region;
        }
        self.selected = None;
        self.commit(
            scene,
            if moving {
                crate::i18n::source!(editing.move_region)
            } else {
                crate::i18n::source!(editing.paste_region)
            },
        );
        self.gesture.region.preview = None;
        self.gesture.region.revision += 1;
        self.status = tr!(editing.region_operation_completed_undoable_one_step).into();
        Ok(())
    }
    pub(super) fn region_pointer(
        &mut self,
        scene: &MapScene,
        at: Option<Cell>,
        press: bool,
        down: bool,
        release: bool,
    ) {
        if matches!(self.tool, Tool::Paste | Tool::RegionMove) && self.gesture.region.drag.is_none()
        {
            if press
                && let Some(at) = at
                && let Err(e) = self.paste_region(scene, at, self.tool == Tool::RegionMove)
            {
                self.status = tr!(editing.not_changed_e, e = format!("{:#}", e));
            }
            return;
        }
        if press && let Some(at) = at {
            self.select(None);
            let op = self
                .gesture
                .region
                .input_op
                .take()
                .unwrap_or(self.gesture.region.op);
            self.gesture.region.drag = Some(SelectionDrag {
                interaction_id: ra2_map_mcp::identity("interaction"),
                start: at,
                last: at,
                before: self.gesture.region.cells.clone(),
                op,
                custom: self.gesture.region.custom,
            });
            if op == SelectionOp::Replace {
                self.gesture.region.cells.clear();
            }
        }
        if let Some(SelectionDrag {
            start,
            last,
            before,
            op,
            custom,
            ..
        }) = self.gesture.region.drag.as_mut()
            && let Some(at) = at
            && let Some(doc) = self.session.document.as_ref()
            && (press || *last != at)
        {
            if !*custom {
                self.gesture.region.cells = if *op == SelectionOp::Replace {
                    BTreeSet::new()
                } else {
                    before.clone()
                };
            }
            let mut select = |cell| {
                if doc.contains_cell(cell) {
                    if *op == SelectionOp::Subtract {
                        self.gesture.region.cells.remove(&cell);
                    } else {
                        self.gesture.region.cells.insert(cell);
                    }
                }
            };
            if *custom {
                cell_line(*last, at).into_iter().for_each(select);
            } else {
                for x in start[0].min(at[0])..=start[0].max(at[0]) {
                    for y in start[1].min(at[1])..=start[1].max(at[1]) {
                        select([x, y]);
                    }
                }
            }
            *last = at;
            self.gesture.region.revision += 1;
        }
        if self.gesture.region.drag.is_some() && (release || !down) {
            self.gesture.region.drag = None;

            self.status = tr!(
                editing.cells_selected_ctrl_c_copies_ctrl,
                arg0 = self.gesture.region.cells.len()
            );
        }
    }
    pub(super) fn region_options(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        let mut layers = self.gesture.region.layers;
        let mut custom = self.gesture.region.custom;
        let mut op = self.gesture.region.op;
        let count = self.gesture.region.cells.len();
        if let Some([length, width]) = self.gesture.region.dimensions() {
            ui.label(tr!(
                editing.selection_count_cells_length_width,
                count = count,
                length = length,
                width = width,
            ));
        } else {
            ui.label(tr!(editing.selection_cells, arg0 = count));
        }
        if let Some(doc) = &self.session.document {
            let region = &mut self.gesture.region;
            region.ore.update(doc, region.revision, &region.cells);
            region.ore.show(ui, scene.catalog.ore_values(), count > 0);
        }
        ui.horizontal_wrapped(|ui| {
            for (label, action) in [
                (tr!(common.copy), Action::Copy),
                (tr!(editing.cut), Action::Cut),
                (tr!(editing.paste), Action::Paste),
                (tr!(common.move_label), Action::Move),
                (tr!(common.delete), Action::Delete),
            ] {
                let enabled = !self.gesture_active()
                    && if matches!(action, Action::Paste) {
                        self.gesture.region.clipboard().is_some()
                    } else {
                        !self.gesture.region.cells.is_empty()
                    };
                if ui
                    .add_enabled(enabled, egui::Button::new(label))
                    .on_disabled_hover_text(
                        tr!(editing.select_region_first_pasting_requires_copied),
                    )
                    .clicked()
                {
                    self.region_action(scene, action);
                    if matches!(action, Action::Copy | Action::Cut) {
                        self.export_region_clipboard(ui.ctx());
                    }
                }
            }
        });
        if self.tool == Tool::Region {
            if scene.palette.supports_ice {
                ui.horizontal_wrapped(|ui| {
                    for (enabled, label) in [
                        (true, crate::i18n::source!(editing.mark_ice_growth)),
                        (false, crate::i18n::source!(editing.clear_ice_growth_marks)),
                    ] {
                        if ui
                            .add_enabled(
                                !self.gesture_active() && count > 0,
                                egui::Button::new(crate::i18n::text(label)),
                            )
                            .clicked()
                            && self.check_property_draft()
                            && let Some(doc) = &mut self.session.document
                        {
                            match region::set_ice_growth(doc, &self.gesture.region.cells, enabled) {
                                Ok(()) => self.commit(scene, label),
                                Err(error) => self.status = error.to_string(),
                            }
                        }
                    }
                });
            }
            ui.small(tr!(editing.hold_shift_add_alt_subtract_release));
            crate::ui_theme::check(
                ui,
                &mut custom,
                tr!(editing.custom_selection_paint_dragging),
            );
            egui::ComboBox::from_id_salt("selection-op")
                .selected_text(match op {
                    SelectionOp::Replace => tr!(editing.replace_selection),
                    SelectionOp::Add => tr!(editing.add_selection),
                    SelectionOp::Subtract => tr!(editing.subtract_selection),
                })
                .show_ui(ui, |ui| {
                    for (choice, name) in [
                        (SelectionOp::Replace, tr!(editing.replace_selection)),
                        (SelectionOp::Add, tr!(editing.add_selection)),
                        (SelectionOp::Subtract, tr!(editing.subtract_selection)),
                    ] {
                        ui.selectable_value(&mut op, choice, name);
                    }
                })
                .response
                .accessible_name(tr!(editing.selection_mode));
        }
        egui::CollapsingHeader::new(tr!(editing.affected_data_layers))
            .id_salt("region-affected-layers")
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    crate::ui_theme::check(ui, &mut layers.terrain, tr!(editing.terrain_height));
                    ui.add_enabled(
                        self.layers[0],
                        egui::Checkbox::new(&mut layers.overlays, tr!(editing.overlays_resources)),
                    );
                });
                for (flags, names) in layers.objects.chunks_mut(2).zip([
                    [tr!(common.buildings), tr!(editing.vehicles)],
                    [tr!(editing.infantry), tr!(editing.aircraft)],
                    [tr!(editing.trees), tr!(editing.smudges)],
                ]) {
                    ui.horizontal(|ui| {
                        for (flag, name) in flags.iter_mut().zip(names) {
                            ui.add_enabled(self.layers[1], egui::Checkbox::new(flag, name));
                        }
                    });
                }
                ui.add_enabled(
                    self.task_labels,
                    egui::Checkbox::new(
                        &mut layers.cell_tags,
                        tr!(editing.cell_tags_shared_tag_references),
                    ),
                );
                ui.small(tr!(editing.tag_layer_enabled_clipboard_content_replaces));
                ui.add_enabled(
                    self.layers[2],
                    egui::Checkbox::new(
                        &mut layers.waypoints,
                        tr!(editing.waypoints_new_ids_copying),
                    ),
                );
            });
        ui.small(tr!(editing.hidden_layers_excluded_object_anchors));
        crate::ui_theme::check(
            ui,
            &mut self.allow_overlap,
            tr!(editing.allow_overlapping_objects),
        );
        if let Some(clip) = self.gesture.region.clipboard() {
            ui.small(tr!(
                editing.clipboard_cells_objects,
                arg0 = clip.cells.len(),
                arg1 = clip.records.len()
            ));
        }
        if let Some(error) = self
            .gesture
            .region
            .preview
            .as_ref()
            .and_then(|p| p.error.as_ref())
        {
            ui.colored_label(crate::ui_theme::ERROR, error);
        }
        if matches!(self.tool, Tool::Paste | Tool::RegionMove) {
            ui.small(tr!(editing.pointer_aligns_selection_minimum));
        }
        self.publish_region_options(layers, custom, op);
    }
    fn make_preview(&self, scene: &MapScene, at: Cell) -> Result<Preview> {
        let doc = self.session.document.as_ref().context(tr!(common.no_map))?;
        if matches!(self.tool, Tool::Paste | Tool::RegionMove) {
            let clip = self.transfer_clipboard(doc, self.tool == Tool::RegionMove)?;
            if self.tool == Tool::RegionMove && at == clip.origin {
                // The selection outline and the original markers are already visible.
                return Ok(Preview::default());
            }
            let plan = clip.plan(doc, at)?;
            let mut records: Vec<_> = plan.records.into_iter().map(|(_, r)| r).collect();
            if self.tool == Tool::Paste {
                doc.number_copied_waypoints(&mut records)?;
            }
            let ground = plan
                .cells
                .iter()
                .filter_map(|c| c.terrain.map(|v| (c.at, v)))
                .collect();
            let ignored = if self.tool == Tool::RegionMove {
                clip.records.iter().map(|(id, _)| *id).collect()
            } else {
                BTreeSet::new()
            };
            placement::validate(doc, scene, &records, &ignored, self.allow_overlap, &ground)?;
            let mut cells = Vec::with_capacity(plan.cells.len());
            let mut cell_tags = Vec::new();
            for c in &plan.cells {
                let level = c
                    .terrain
                    .unwrap_or_else(|| terrain_tools::value(doc, scene, c.at))
                    .level;
                cells.push((c.at, level));
                if plan.cell_tags
                    && let Some(tag) = &c.cell_tag
                {
                    cell_tags.push((
                        object_markers::cell_center(c.at, level),
                        String::from_utf8_lossy(tag).into_owned(),
                    ));
                }
            }
            for r in &records {
                for at in placement::footprint(scene, r)? {
                    cells.push((
                        at,
                        ground
                            .get(&at)
                            .copied()
                            .unwrap_or_else(|| terrain_tools::value(doc, scene, at))
                            .level,
                    ));
                }
            }
            let mut overlays = BTreeMap::new();
            let mut cleared_ground = BTreeMap::new();
            if self.tool == Tool::RegionMove {
                let clear = clear_tile(scene);
                cleared_ground.extend(clip.cells.iter().filter_map(|cell| {
                    cell.terrain.map(|v| {
                        (
                            cell.at,
                            crate::document::TerrainValue {
                                tile: clear,
                                sub: 0,
                                ..v
                            },
                        )
                    })
                }));
                overlays.extend(
                    clip.cells
                        .iter()
                        .filter(|cell| cell.overlay.is_some())
                        .map(|cell| (cell.at, NO_OVERLAY_ID)),
                );
            }
            overlays.extend(
                plan.cells
                    .iter()
                    .filter_map(|cell| cell.overlay.map(|(id, _)| (cell.at, id))),
            );
            let terrain_at = |at| {
                doc.check_cell(at).ok()?;
                Some(
                    ground
                        .get(&at)
                        .or_else(|| cleared_ground.get(&at))
                        .copied()
                        .unwrap_or_else(|| terrain_tools::value(doc, scene, at)),
                )
            };
            let overlay_at = |at| {
                overlays
                    .get(&at)
                    .copied()
                    .unwrap_or_else(|| doc.overlay(at).0)
            };
            let mut waypoints = BTreeMap::new();
            let records = records
                .into_iter()
                .filter_map(|record| {
                    let at = record.cell()?;
                    let ground = terrain_at(at)?;
                    if record.section == "Waypoints" {
                        let group = waypoints.entry(at).or_insert_with(|| PreviewWaypoints {
                            origin: object_markers::cell_center(at, ground.level),
                            numbers: Vec::new(),
                        });
                        group.numbers.push((record.key, false));
                        return None;
                    }
                    let world_z = terrain_tools::preview_region_object_world_z(
                        scene,
                        at,
                        ra2_map_scene::visual::object_on_bridge(&record),
                        terrain_at,
                        overlay_at,
                    );
                    Some(PreviewRecord {
                        binding: self
                            .task_labels
                            .then(|| MarkerIcon::binding(&record))
                            .flatten(),
                        record,
                        at,
                        ground,
                        overlay: overlay_at(at),
                        world_z,
                    })
                })
                .collect();
            if !waypoints.is_empty() {
                self.classify_preview_waypoints(&mut waypoints);
            }
            return Ok(Preview {
                cells,
                records,
                ground: ground.into_iter().collect(),
                waypoints,
                cell_tags,
                ..Default::default()
            });
        }
        let (record, ignored) = if self.tool == Tool::Place {
            let mut record = doc.object_template(&self.section, at, &self.owner, &self.type_id)?;
            if self.section == "Infantry" {
                record = record.patched(&[(5, self.infantry_subcell.to_string())])?;
            }
            (record, BTreeSet::new())
        } else {
            let id = self.selected.context(tr!(editing.select_object_first))?;
            let record = self
                .records
                .get(&id)
                .context(tr!(editing.object_no_longer_exists))?
                .moved(at)?;
            (
                record,
                if self.tool == Tool::Move {
                    BTreeSet::from([id])
                } else {
                    BTreeSet::new()
                },
            )
        };
        placement::validate(
            doc,
            scene,
            std::slice::from_ref(&record),
            &ignored,
            self.allow_overlap,
            &BTreeMap::new(),
        )?;
        let cells = placement::footprint(scene, &record)?
            .into_iter()
            .map(|at| (at, terrain_tools::value(doc, scene, at).level))
            .collect();
        let at = record
            .cell()
            .context(tr!(editing.valid_map_position_required_preview_object))?;
        let terrain_at = |at| terrain_tools::value(doc, scene, at);
        let overlay_at = |at| doc.overlay(at).0;
        let world_z = terrain_tools::preview_object_world_z(
            scene,
            at,
            ra2_map_scene::visual::object_on_bridge(&record),
            terrain_at,
            overlay_at,
        );
        Ok(Preview {
            cells,
            records: vec![PreviewRecord {
                binding: (self.task_labels && self.layers[1])
                    .then(|| MarkerIcon::binding(&record))
                    .flatten(),
                record,
                at,
                ground: terrain_at(at),
                overlay: overlay_at(at),
                world_z,
            }],
            ..Default::default()
        })
    }
    fn classify_preview_waypoints(&self, groups: &mut BTreeMap<Cell, PreviewWaypoints>) {
        // A copied batch may fill the last slot of an extended MaxPlayers range.
        let incoming = groups
            .values()
            .flat_map(|g| g.numbers.iter())
            .filter_map(|(key, _)| PlayerSlots::slot(key));
        let starts = self.marker_cache.player_slots.including(incoming);
        for group in groups.values_mut() {
            group
                .numbers
                .sort_by_key(|(key, _)| key.parse::<u32>().unwrap_or(u32::MAX));
            for (key, start) in &mut group.numbers {
                *start = PlayerSlots::slot(key).is_some_and(|n| starts.contains(&n));
            }
        }
    }
    pub fn region_preview(
        &mut self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
        at: Option<Cell>,
    ) {
        self.draw_region_preview(painter, scene, &mut MarkerLabels::new(rect), camera, at);
    }
    /// Reuse the canvas layout so the moving number avoids existing labels.
    pub fn draw_region_preview(
        &mut self,
        painter: &egui::Painter,
        scene: &MapScene,
        labels: &mut MarkerLabels,
        camera: &crate::camera::MapCamera,
        at: Option<Cell>,
    ) {
        let rect = labels.viewport;
        self.object_brush_preview(painter, rect, camera);
        if self.gesture.object_brush.active() || self.over_move_pickup(at) {
            return;
        }
        let Some(doc) = self.session.document.as_ref() else {
            return;
        };
        let world = camera.world_rect(rect);
        let project = |cell: Cell| {
            let level = terrain_tools::value(doc, scene, cell).level;
            rect.min + (object_markers::cell_center(cell, level) - world.min) * camera.zoom
        };
        let outline = |labels: &mut MarkerLabels, cell: Cell, level: u8, color: Color32| {
            let center =
                rect.min + (object_markers::cell_center(cell, level) - world.min) * camera.zoom;
            if !rect.expand(50.).contains(center) {
                return;
            }
            let points = [[0., -15.], [30., 0.], [0., 15.], [-30., 0.]]
                .map(|[x, y]| center + egui::vec2(x, y) * camera.zoom);
            labels.guide(
                painter,
                egui::Shape::convex_polygon(
                    points.to_vec(),
                    color.gamma_multiply(0.12),
                    egui::Stroke::new(1., color),
                ),
            );
        };
        if self.tool == Tool::Waypoint
            && let Some(at) = at
        {
            // Placement keeps the tool and number active after the click.
            let existing = self.marker_cache.waypoint(self.waypoint);
            if self.layers[2] && existing.is_some_and(|m| m.cell == at) {
                return;
            }
            let number = self.waypoint.to_string();
            let start = PlayerSlots::slot(&number)
                .is_some_and(|n| self.marker_cache.player_slots.including([n]).contains(&n));
            let color = if MapDocument::validate_waypoint(self.waypoint, at).is_ok() {
                Color32::from_rgb(90, 225, 170)
            } else {
                Color32::LIGHT_RED
            };
            object_markers::waypoint_preview(painter, labels, project(at), &number, start, color);
            return;
        }
        if matches!(self.tool, Tool::Region | Tool::RegionMove) {
            for &cell in &self.gesture.region.cells {
                outline(
                    labels,
                    cell,
                    terrain_tools::value(doc, scene, cell).level,
                    Color32::from_rgb(90, 190, 255),
                );
            }
        }
        if !matches!(
            self.tool,
            Tool::Paste | Tool::RegionMove | Tool::Place | Tool::Move | Tool::Clone
        ) {
            return;
        }
        let Some(at) = at else { return };
        let key = format!(
            "{}:{}:{at:?}:{:?}:{}:{}:{}:{}:{}:{}:{:?}:{:?}:{:?}",
            doc.id,
            doc.state_id,
            self.tool,
            self.allow_overlap,
            self.infantry_subcell,
            self.gesture.region.revision,
            self.section,
            self.type_id,
            self.owner,
            self.selected,
            (self.layers, self.gesture.region.layers, self.task_labels),
            crate::i18n::selected_language()
        );
        if self
            .gesture
            .region
            .preview
            .as_ref()
            .is_none_or(|p| p.key != key)
        {
            self.gesture.region.preview = Some(match self.make_preview(scene, at) {
                Ok(preview) => Preview { key, ..preview },
                Err(e) => {
                    // Keep a red spatial outline even if one destination is invalid.
                    let cells = if matches!(self.tool, Tool::Paste | Tool::RegionMove) {
                        let clip = self
                            .transfer_clipboard(doc, self.tool == Tool::RegionMove)
                            .ok();
                        clip.map(|clip| {
                            clip.cells
                                .iter()
                                .filter_map(|c| {
                                    let [x, y] = [0, 1].map(|axis| {
                                        i32::from(c.at[axis]) + i32::from(at[axis])
                                            - i32::from(clip.origin[axis])
                                    });
                                    ((0..i32::from(MAX_CELL_SIDE)).contains(&x)
                                        && (0..i32::from(MAX_CELL_SIDE)).contains(&y))
                                    .then_some((
                                        [x as u16, y as u16],
                                        c.terrain.map_or(0, |v| v.level),
                                    ))
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                    } else {
                        let (section, id) = if self.tool == Tool::Place {
                            (self.section.clone(), self.type_id.clone())
                        } else {
                            self.selected
                                .and_then(|id| self.records.get(&id))
                                .map(|r| (r.section.clone(), r.type_id()))
                                .unwrap_or_default()
                        };
                        placement::offsets(scene, &section, &id)
                            .into_iter()
                            .filter_map(|(dx, dy)| {
                                let x = i32::from(at[0]) + i32::from(dx);
                                let y = i32::from(at[1]) + i32::from(dy);
                                ((0..i32::from(MAX_CELL_SIDE)).contains(&x)
                                    && (0..i32::from(MAX_CELL_SIDE)).contains(&y))
                                .then_some((
                                    [x as u16, y as u16],
                                    terrain_tools::value(doc, scene, at).level,
                                ))
                            })
                            .collect()
                    };
                    Preview {
                        key,
                        cells,
                        error: Some(e.to_string()),
                        ..Default::default()
                    }
                }
            });
        }
        let preview = self.gesture.region.preview.as_ref().unwrap();
        let color = if preview.error.is_some() {
            Color32::LIGHT_RED
        } else {
            Color32::from_rgb(90, 225, 170)
        };
        // Objects and waypoints share the same move guide and validated footprint.
        if self.tool == Tool::Move
            && let Some(record) = self.selected.and_then(|id| self.records.get(&id))
            && let Some(origin) = record.cell()
        {
            if origin == at {
                return;
            }
            let target = project(at);
            labels.leader(painter, project(origin), target, color);
            if record.section == "Waypoints" {
                let start = record
                    .key
                    .parse()
                    .ok()
                    .and_then(|n| self.marker_cache.waypoint(n))
                    .is_some_and(|m| m.player_start && Some(m.id) == self.selected);
                object_markers::waypoint_preview(
                    painter,
                    labels,
                    target,
                    &record.key,
                    start,
                    color,
                );
            }
        }
        if preview.error.is_none() && !preview.ground.is_empty() {
            terrain_ui::sync_palette(&mut self.ui_state, scene);
            for &(at, v) in &preview.ground {
                let Some(&tile_id) = scene.palette.raw_ids.get(&v.tile) else {
                    continue;
                };
                let key = vera20k_core::map::theater::TileKey {
                    tile_id,
                    sub_tile: v.sub,
                    variant: 0,
                };
                let Some(image) = scene.palette.images.get(&key) else {
                    continue;
                };
                let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], v.level);
                let origin = rect.min
                    + (egui::pos2(
                        x + image.info.offset[0] as f32,
                        y + image.info.offset[1] as f32,
                    ) - world.min)
                        * camera.zoom;
                let target = egui::Rect::from_min_size(
                    origin,
                    egui::vec2(image.info.width as f32, image.info.height as f32) * camera.zoom,
                );
                if !target.intersects(rect) {
                    continue;
                }
                let texture = self
                    .ui_state
                    .textures
                    .entry((tile_id, v.sub, 0))
                    .or_insert_with(|| {
                        painter.ctx().load_texture(
                            format!("paste-terrain-{tile_id}-{}", v.sub),
                            egui::ColorImage::from_rgba_unmultiplied(
                                [image.info.width as usize, image.info.height as usize],
                                &image.rgba,
                            ),
                            egui::TextureOptions::NEAREST,
                        )
                    });
                painter.image(
                    texture.id(),
                    target,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    Color32::from_white_alpha(170),
                );
            }
        }
        for &(cell, level) in &preview.cells {
            outline(labels, cell, level, color);
        }
        let screen = |origin: egui::Pos2| rect.min + (origin - world.min) * camera.zoom;
        for origin in preview
            .waypoints
            .values()
            .map(|g| g.origin)
            .chain(preview.cell_tags.iter().map(|(origin, _)| *origin))
            .chain(
                preview
                    .records
                    .iter()
                    .filter(|g| g.binding.is_some())
                    .map(|g| object_markers::cell_center(g.at, g.ground.level)),
            )
        {
            let center = screen(origin);
            if rect.contains(center) {
                labels.reserve(egui::Rect::from_center_size(center, egui::Vec2::splat(12.)));
            }
        }
        let mut missing = BTreeMap::new();
        let mut bindings = Vec::new();
        let moving = matches!(self.tool, Tool::Move | Tool::RegionMove);
        for ghost in &preview.records {
            let r = &ghost.record;
            let at = ghost.at;
            if r.section == "Waypoints" {
                // A single waypoint move is painted with its guide above.
                continue;
            }
            let sprite = if let Some(appearance) =
                scene.object_sprite_for_record_terrain(r, ghost.ground, ghost.overlay)
            {
                let facing = r
                    .fields()
                    .get(if r.section == "Infantry" { 7 } else { 5 })
                    .and_then(|f| f.parse().ok())
                    .unwrap_or(0);
                let image = appearance.image_at(facing, at);
                let point = ra2_map_scene::visual::object_anchor(r, appearance, ghost.world_z);
                let position = ra2_map_scene::visual::sprite_position(point, image);
                let target = egui::Rect::from_min_size(
                    screen(position),
                    egui::vec2(image.info.width as f32, image.info.height as f32) * camera.zoom,
                );
                if target.intersects(rect) {
                    let texture = editing_ui::map_sprite_texture(
                        &mut self.ui_state.map_sprites,
                        painter.ctx(),
                        image,
                    );
                    painter.image(
                        texture,
                        target,
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                        Color32::from_white_alpha(160),
                    );
                }
                Some(target)
            } else {
                let origin = screen(object_markers::cell_center(at, ghost.ground.level));
                if rect.contains(origin) {
                    missing.entry(at).or_insert((origin, 0_usize)).1 += 1;
                }
                None
            };
            if let Some((subject, tag)) = &ghost.binding {
                let origin = screen(object_markers::cell_center(at, ghost.ground.level));
                // A copy gets its own key when inserted. Only moves retain the source key.
                let number = moving.then_some(r.key.as_str());
                bindings.push((origin, sprite, *subject, number, tag));
            }
        }
        for (cell, (origin, count)) in missing {
            for index in 0..count {
                let preferred = if count > 1 || preview.waypoints.contains_key(&cell) {
                    let slot = index as f32 - (count as f32 - 1.) * 0.5;
                    origin + egui::vec2(slot * 14., 14.)
                } else {
                    origin
                };
                let handle = labels.place_handle(origin, preferred);
                if handle != origin {
                    labels.guide(
                        painter,
                        egui::Shape::line_segment([origin, handle], egui::Stroke::new(1., color)),
                    );
                }
                object_markers::preview_handle(painter, handle, camera.zoom, color);
            }
        }
        let mut numbers = Vec::new();
        for group in preview.waypoints.values() {
            let at = screen(group.origin);
            if !rect.contains(at) {
                continue;
            }
            numbers.clear();
            numbers.extend(group.numbers.iter().map(|(n, start)| (n.as_str(), *start)));
            object_markers::waypoint_group_preview(painter, labels, at, &numbers, color);
        }
        for (origin, tag) in &preview.cell_tags {
            object_markers::preview_tag(
                painter,
                labels,
                screen(*origin),
                None,
                MarkerIcon::Cell,
                None,
                tag,
            );
        }
        for (at, sprite, subject, number, tag) in bindings {
            object_markers::preview_tag(painter, labels, at, sprite, subject, number, tag);
        }
    }
}

const CLIPBOARD_PREFIX: &str = "RA2MAP_REGION_V1\n";
impl Editor {
    pub fn region_clipboard(&self) -> Option<std::sync::Arc<Clipboard>> {
        self.gesture
            .region
            .clipboard
            .as_ref()
            .map(|clip| clip.data.clone())
    }
    pub fn region_clipboard_summary(&self) -> serde_json::Value {
        let Some(clip) = &self.gesture.region.clipboard else {
            return serde_json::json!({"present":false});
        };
        serde_json::json!({
            "present": true,
            "content_id": clip.content_id,
            "utf8_bytes": clip.text.len(),
            "cells": clip.data.cells.len(),
            "records": clip.data.records.len(),
            "theater": clip.data.theater,
            "resource_profile": clip.data.resource_profile,
            "layers": Self::region_layer_contract(clip.data.layers),
        })
    }
    pub fn region_clipboard_content_id(&self) -> Option<&str> {
        self.gesture
            .region
            .clipboard
            .as_ref()
            .map(|clip| clip.content_id.as_str())
    }
    pub fn region_clipboard_text(&self) -> Option<&str> {
        self.gesture
            .region
            .clipboard
            .as_ref()
            .map(|clip| clip.text.as_str())
    }
    pub fn encode_region_clipboard(clip: &Clipboard) -> Result<String> {
        Ok(format!(
            "{CLIPBOARD_PREFIX}{}",
            serde_json::to_string(clip)?
        ))
    }
    pub fn publish_region_clipboard(&mut self, clip: Option<std::sync::Arc<Clipboard>>) {
        use sha2::{Digest, Sha256};
        let encoded = clip.map(|data| {
            let text = Self::encode_region_clipboard(&data).expect("clipboard serialization");
            (data, text)
        });
        if encoded.as_ref().map(|(_, text)| text.as_str()) == self.region_clipboard_text() {
            return;
        }
        let region = &mut self.gesture.region;
        region.clipboard = encoded.map(|(data, text)| RegionClipboard {
            content_id: format!("{:x}", Sha256::digest(text.as_bytes())),
            data,
            text,
        });
        region.invalidate_preview();
    }
    pub fn validate_agent_clipboard_budget(clip: &Clipboard) -> Result<()> {
        ensure!(
            clip.cells.len() <= 4096 && clip.records.len() <= 4096,
            "Agent clipboard exceeds 4096 cells or records"
        );
        ensure!(
            Self::encode_region_clipboard(clip)?.len() <= 1_048_576,
            "Agent clipboard exceeds 1 MiB UTF8"
        );
        Ok(())
    }
    pub(super) fn export_region_clipboard(&self, ctx: &egui::Context) {
        if let Some(text) = self.region_clipboard_text() {
            ctx.copy_text(text.to_owned());
        }
    }
    pub(super) fn import_region_clipboard(&mut self, text: &str) -> Result<()> {
        let clip = self.parse_region_clipboard(text)?;
        self.publish_region_clipboard(Some(std::sync::Arc::new(clip)));
        Ok(())
    }
    pub fn parse_region_clipboard(&self, text: &str) -> Result<Clipboard> {
        let json = text
            .strip_prefix(CLIPBOARD_PREFIX)
            .context(tr!(editing.clipboard_does_not_contain_map_region))?;
        let clip: Clipboard =
            serde_json::from_str(json).context(tr!(editing.invalid_region_clipboard_format))?;
        ensure!(
            !clip.cells.is_empty() && clip.cells.len() <= usize::from(MAX_CELL_SIDE).pow(2),
            tr!(editing.invalid_clipboard_region_size)
        );
        ensure!(
            clip.cells.iter().all(|c| c.at[0] < MAX_CELL_SIDE
                && c.at[1] < MAX_CELL_SIDE
                && c.terrain.is_none_or(|v| v.level <= 127)),
            tr!(editing.invalid_clipboard_coordinates_height)
        );
        ensure!(
            clip.cells.iter().all(|c| c.cell_tag.as_ref().is_none_or(
                |v| v.len() <= 480 && !v.iter().any(|b| matches!(b, b'\r' | b'\n' | 0 | b';'))
            )),
            tr!(editing.invalid_clipboard_cell_tags)
        );
        ensure!(
            clip.records.iter().all(
                |(_, r)| region::OBJECT_SECTIONS.contains(&r.section.as_str())
                    || r.section == "Waypoints"
            ),
            tr!(editing.invalid_clipboard_object_category)
        );
        ensure!(
            self.session
                .document
                .as_ref()
                .is_some_and(|doc| doc.resource_profile == clip.resource_profile),
            tr!(editing.clipboard_another_mod_unknown_older_version)
        );
        let cells: BTreeSet<_> = clip.cells.iter().map(|cell| cell.at).collect();
        ensure!(
            cells.len() == clip.cells.len(),
            tr!(editing.clipboard_contains_duplicate_cells)
        );
        ensure!(
            clip.origin
                == [
                    cells.iter().map(|c| c[0]).min().unwrap(),
                    cells.iter().map(|c| c[1]).min().unwrap()
                ],
            tr!(editing.clipboard_origin_match_minimum_coordinates)
        );
        let mut ids = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for (id, record) in &clip.records {
            ensure!(
                ids.insert(*id) && keys.insert((&record.section, &record.key)),
                tr!(editing.clipboard_contains_duplicate_record_ids)
            );
            ensure!(
                record.cell().is_some_and(|at| cells.contains(&at)),
                tr!(editing.clipboard_record_lies_outside_copied_region)
            );
            ensure!(
                [128, 1000, 10_000].contains(&record.coordinate_radix)
                    && record.key.len() <= 480
                    && !record
                        .key
                        .bytes()
                        .any(|b| matches!(b, b'\r' | b'\n' | 0 | b';' | b'='))
                    && record.value.len() <= 65536
                    && !record.value.iter().any(|b| matches!(b, b'\r' | b'\n' | 0)),
                tr!(editing.invalid_clipboard_record_fields)
            );
            ensure!(
                clip.layers.includes(&record.section),
                tr!(editing.clipboard_record_outside_selected_layers)
            );
        }
        ensure!(
            clip.cells
                .iter()
                .all(|cell| (clip.layers.terrain || cell.terrain.is_none())
                    && (clip.layers.overlays || cell.overlay.is_none())
                    && (clip.layers.cell_tags || cell.cell_tag.is_none())),
            tr!(editing.clipboard_contains_data_outside_selected)
        );
        clip.validate_compatibility(self.document().context(tr!(common.no_editable_map))?)?;
        Ok(clip)
    }
}

mod smoke;
#[cfg(test)]
mod tests;
