//! Semantic commands for the map canvas that do not edit the document.
use super::*;
use anyhow::ensure;
use ra2_map_mcp::contracts::{MapDisplayOption, MapViewMode, MapViewOperation};
use ra2_map_scene::terrain_tools::MAX_TERRAIN_LEVEL;
use serde_json::{Value, json};
#[cfg(test)]
mod quick_actions_tests;
mod selection;
#[cfg(test)]
mod terrain_path_tests;

pub(super) fn set_mode(
    editor: &mut crate::editing::Editor,
    scene: &MapScene,
    center: &mut egui::Pos2,
    flat: bool,
    framework: bool,
) {
    crate::flat_view::set_enabled(editor, scene, center, flat && !framework);
    editor.set_framework(framework);
}

struct Presentation {
    terrain_path: crate::editing::TerrainPathDraft,
    terrain_path_changed: bool,
    tunnel: crate::editing::TunnelEdit,
    tunnel_changed: bool,
    terrain_options: ra2_map_mcp::contracts::TerrainConfiguration,
    clipboard: Option<std::sync::Arc<ra2_map_document::region::Clipboard>>,
    clipboard_changed: bool,
    region_options: ra2_map_mcp::contracts::RegionConfiguration,
    section: String,
    type_id: String,
    owner: String,
    overlay_id: u16,
    brush: usize,
    subtiles: bool,
    parameters: ra2_map_mcp::contracts::ToolParameters,
    terrain_mode: ra2_map_scene::terrain_tools::TerrainMode,
    terrain_activation: bool,
    height_picking: bool,
    selection: std::collections::BTreeSet<crate::document::Cell>,
    selected: Option<u64>,
    symmetry: Option<ra2_map_mcp::contracts::SymmetryConfiguration>,
    mode: MapViewMode,
    flags: [bool; 11],
    camera: crate::camera::MapCamera,
    fit: bool,
    tool: crate::editing::Tool,
}
const OPTIONS: [MapDisplayOption; 11] = [
    MapDisplayOption::Overlays,
    MapDisplayOption::Objects,
    MapDisplayOption::Waypoints,
    MapDisplayOption::TaskLabels,
    MapDisplayOption::BaseNodes,
    MapDisplayOption::Tunnels,
    MapDisplayOption::MapBoundaries,
    MapDisplayOption::Remap,
    MapDisplayOption::Lighting,
    MapDisplayOption::FlatHeights,
    MapDisplayOption::FlatTemplates,
];
fn option_index(option: MapDisplayOption) -> usize {
    match option {
        MapDisplayOption::Overlays => 0,
        MapDisplayOption::Objects => 1,
        MapDisplayOption::Waypoints => 2,
        MapDisplayOption::TaskLabels => 3,
        MapDisplayOption::BaseNodes => 4,
        MapDisplayOption::Tunnels => 5,
        MapDisplayOption::MapBoundaries => 6,
        MapDisplayOption::Remap => 7,
        MapDisplayOption::Lighting => 8,
        MapDisplayOption::FlatHeights => 9,
        MapDisplayOption::FlatTemplates => 10,
    }
}
fn finite(point: [f32; 2]) -> Result<egui::Pos2> {
    ensure!(
        point
            .into_iter()
            .all(|v| v.is_finite() && v.abs() <= 10_000_000.),
        "World coordinates must be finite and within +/-10000000 pixels"
    );
    Ok(egui::pos2(point[0], point[1]))
}
fn checked_zoom(zoom: f32) -> Result<f32> {
    ensure!(
        zoom.is_finite() && (0.01..=8.).contains(&zoom),
        "Zoom must be between 0.01 and 8"
    );
    Ok(zoom)
}
pub(super) fn camera_operation(
    camera: &mut crate::camera::MapCamera,
    operation: &MapViewOperation,
) -> Result<()> {
    let mut next = *camera;
    match operation {
        MapViewOperation::CameraSet { center_world, zoom } => {
            next.center = finite(*center_world)?;
            next.zoom = checked_zoom(*zoom)?;
        }
        MapViewOperation::CameraPan { delta_world } => {
            next.center += finite(*delta_world)?.to_vec2();
        }
        MapViewOperation::CameraZoom { zoom, anchor_world } => {
            let zoom = checked_zoom(*zoom)?;
            let anchor = anchor_world.map(finite).transpose()?.unwrap_or(next.center);
            next.zoom_at_world(anchor, zoom);
        }
        _ => anyhow::bail!("Expected a camera set, pan or zoom operation"),
    }
    finite([next.center.x, next.center.y])?;
    *camera = next;
    Ok(())
}
impl Presentation {
    fn read(view: &MapView) -> Self {
        let editor = &view.editor;
        Self {
            terrain_path: editor.terrain_path_draft(),
            terrain_path_changed: false,
            tunnel: editor.tunnel_draft(),
            tunnel_changed: false,
            terrain_options: editor.terrain_configuration(),
            clipboard: editor.region_clipboard(),
            clipboard_changed: false,
            region_options: editor.region_configuration(),
            section: editor.section.clone(),
            type_id: editor.type_id.clone(),
            owner: editor.owner.clone(),
            overlay_id: editor.overlay_id,
            brush: editor.brush,
            subtiles: editor.terrain_subtiles(),
            parameters: editor.tool_parameters(),
            terrain_mode: editor.terrain_mode,
            terrain_activation: false,
            height_picking: editor.height_picking(),
            selection: editor.agent_selection(),
            selected: editor.selected,
            symmetry: view
                .scene
                .as_ref()
                .map(|scene| editor.symmetry_configuration(scene)),
            mode: if editor.flat_view {
                MapViewMode::Flat
            } else if editor.framework {
                MapViewMode::Framework
            } else {
                MapViewMode::Isometric
            },
            flags: [
                editor.layers[0],
                editor.layers[1],
                editor.layers[2],
                editor.task_labels,
                editor.base_nodes_visible,
                editor.tunnels_visible,
                editor.map_boundaries,
                editor.remap,
                editor.lighting,
                view.workbench.flat_view.heights,
                view.workbench.flat_view.templates,
            ],
            camera: crate::camera::MapCamera {
                center: view.center,
                zoom: view.zoom,
            },
            fit: view.fit,
            tool: editor.tool,
        }
    }
    fn plan(&mut self, view: &MapView, operation: &MapViewOperation) -> Result<()> {
        let scene = view.scene.as_ref().context("No map is open")?;
        match operation {
            MapViewOperation::TerrainPath { operation } => {
                self.terrain_path.plan_operation(
                    view.editor.document().context("No editable map")?,
                    scene,
                    operation,
                )?;
                if let Some(mode) = self.terrain_path.mode() {
                    self.tool = crate::editing::Tool::Terrain;
                    self.terrain_mode = crate::editing::Editor::terrain_mode_from_id(mode);
                }
                self.terrain_path_changed = true;
            }
            MapViewOperation::Tunnel { operation } => {
                let activate = self.tunnel.plan_operation(
                    view.editor.document().context("No editable map")?,
                    scene,
                    operation,
                )?;
                if activate {
                    self.tool = crate::editing::Tool::Tunnel;
                }
                self.tunnel_changed = true;
            }
            MapViewOperation::CancelInteraction => {
                anyhow::bail!("cancel_interaction must be the sole operation")
            }
            MapViewOperation::TerrainOptions { configuration } => {
                crate::editing::Editor::validate_terrain_configuration(
                    configuration,
                    scene,
                    configuration.road_style != self.terrain_options.road_style,
                )?;
                self.terrain_options = configuration.clone();
            }
            MapViewOperation::ClipboardCopy => {
                ensure!(
                    self.selection.len() <= 4096,
                    "Agent clipboard exceeds 4096 selected cells"
                );
                let layers = &self.region_options.layers;
                let clip = ra2_map_document::region::Clipboard::capture(
                    view.editor.document().context("No editable map")?,
                    &self.selection,
                    ra2_map_document::region::RegionLayers {
                        terrain: layers.terrain,
                        overlays: layers.overlays,
                        objects: [
                            layers.structures,
                            layers.units,
                            layers.infantry,
                            layers.aircraft,
                            layers.trees,
                            layers.smudges,
                        ],
                        waypoints: layers.waypoints,
                        cell_tags: layers.cell_tags,
                    }
                    .visible([self.flags[0], self.flags[1], self.flags[2]])
                    .with_cell_tags_visible(self.flags[3]),
                )?;
                crate::editing::Editor::validate_agent_clipboard_budget(&clip)?;
                self.clipboard = Some(std::sync::Arc::new(clip));
                self.clipboard_changed = true;
            }
            MapViewOperation::ClipboardImport { text } => {
                ensure!(
                    text.len() <= 1_048_576,
                    "Agent clipboard exceeds 1 MiB UTF8"
                );
                let clip = view.editor.parse_region_clipboard(text)?;
                crate::editing::Editor::validate_agent_clipboard_budget(&clip)?;
                self.clipboard = Some(std::sync::Arc::new(clip));
                self.clipboard_changed = true;
            }
            MapViewOperation::ClipboardClear => {
                self.clipboard = None;
                self.clipboard_changed = true;
            }
            MapViewOperation::RegionOptions { configuration } => {
                self.region_options = configuration.clone()
            }
            MapViewOperation::ObjectMaterial { section, type_id } => {
                crate::editing::Editor::validate_object_material(scene, section.name(), type_id)?;
                ensure!(
                    self.mode != MapViewMode::Flat,
                    "Place is unavailable in flat mode"
                );
                view.editor.validate_planned_tool_activation(
                    crate::editing::Tool::Place,
                    self.selected,
                    self.selection.is_empty(),
                    self.clipboard.is_some(),
                )?;
                self.section = section.name().into();
                self.type_id = type_id.clone();
                self.tool = crate::editing::Tool::Place;
            }
            MapViewOperation::PlacementOwner { owner } => {
                ensure!(
                    view.editor.placement_houses(scene).contains(owner),
                    "Unknown placement owner; use state.materials.houses"
                );
                self.owner = owner.clone();
            }
            MapViewOperation::OverlayMaterial { type_id } => {
                ensure!(
                    self.mode != MapViewMode::Flat,
                    "Overlay is unavailable in flat mode"
                );
                self.overlay_id = crate::editing::Editor::resolve_overlay_material(scene, type_id)?;
                self.parameters.overlay_frame = Some(0);
                self.tool = crate::editing::Tool::Overlay;
            }
            MapViewOperation::TerrainMaterial {
                tile_id,
                variant,
                subtile,
                subtiles,
            } => {
                let mode = if self.tool == crate::editing::Tool::Terrain
                    && self.terrain_mode == ra2_map_scene::terrain_tools::TerrainMode::Fill
                {
                    ra2_map_scene::terrain_tools::TerrainMode::Fill
                } else if *subtiles {
                    ra2_map_scene::terrain_tools::TerrainMode::Subtile
                } else {
                    ra2_map_scene::terrain_tools::TerrainMode::Template
                };
                self.brush = crate::editing::Editor::resolve_terrain_material(
                    scene, *tile_id, *variant, *subtile, *subtiles, mode,
                )?;
                self.activate_terrain(mode);
                self.subtiles = *subtiles;
            }
            MapViewOperation::ToolParameters { parameters } => {
                if parameters
                    .flatten_level
                    .is_some_and(|level| Some(level) != self.parameters.flatten_level)
                    || self.parameters.flatten_fixed == Some(true)
                        && parameters.flatten_fixed == Some(false)
                {
                    self.height_picking = false;
                }
                crate::editing::Editor::patch_tool_parameters(&mut self.parameters, parameters);
            }
            MapViewOperation::TerrainMode { mode } => {
                let mode = crate::editing::Editor::terrain_mode_from_id(*mode);
                if matches!(
                    mode,
                    ra2_map_scene::terrain_tools::TerrainMode::Road
                        | ra2_map_scene::terrain_tools::TerrainMode::RoadPolyline
                        | ra2_map_scene::terrain_tools::TerrainMode::RoadCut
                ) {
                    crate::editing::Editor::normalize_road_style(scene, &mut self.terrain_options);
                }
                if mode == ra2_map_scene::terrain_tools::TerrainMode::Fill {
                    self.brush = crate::editing::Editor::fill_material_index(scene, self.brush)?;
                }
                self.activate_terrain(mode);
            }
            MapViewOperation::SelectionCells { action, cells } => {
                let document = view.editor.document().context("No editable map")?;
                ensure!(
                    cells.len() <= 4096 && !cells.is_empty(),
                    "Select 1..4096 cells"
                );
                ensure!(
                    cells.iter().all(|&cell| document.contains_cell(cell)),
                    "Selection contains cells outside the actual map"
                );
                self.select_cells(*action, cells.iter().copied());
            }
            MapViewOperation::SelectionRect { action, min, max } => {
                ensure!(
                    min[0] <= max[0] && min[1] <= max[1],
                    "Selection rectangle min must not exceed max"
                );
                let area = (u64::from(max[0]) - u64::from(min[0]) + 1)
                    * (u64::from(max[1]) - u64::from(min[1]) + 1);
                ensure!(area <= 65536, "Selection rectangle exceeds 65536 cells");
                let document = view.editor.document().context("No editable map")?;
                let cells: Vec<_> = (min[0]..=max[0])
                    .flat_map(|x| (min[1]..=max[1]).map(move |y| [x, y]))
                    .filter(|&cell| document.contains_cell(cell))
                    .collect();
                self.select_cells(*action, cells);
            }
            MapViewOperation::SelectionPolygon { action, vertices } => {
                let document = view.editor.document().context("No editable map")?;
                let cells = selection::polygon(vertices, |cell| document.contains_cell(cell))?;
                self.select_cells(*action, cells);
            }
            MapViewOperation::SelectionExpand {
                steps,
                neighborhood,
            } => {
                let document = view.editor.document().context("No editable map")?;
                let cells = selection::expand(&self.selection, *steps, *neighborhood, |cell| {
                    document.contains_cell(cell)
                })?;
                self.select_cells(ra2_map_mcp::contracts::SelectionAction::Replace, cells);
            }
            MapViewOperation::SelectionFilter {
                action,
                rectangle,
                section,
                type_id,
                owner,
            } => {
                let cells = selection::filter(
                    view.editor.document().context("No editable map")?,
                    &self.selection,
                    *rectangle,
                    *section,
                    type_id.as_deref(),
                    owner.as_deref(),
                )?;
                self.select_cells(*action, cells);
                ensure!(
                    self.selection.len() <= 65536,
                    "Filtered selection exceeds 65536 cells"
                );
            }
            MapViewOperation::Pick { cell, source } => self.pick(view, *cell, *source)?,
            MapViewOperation::SelectionClear { target } => {
                use ra2_map_mcp::contracts::SelectionTarget::*;
                if matches!(target, Region | All) {
                    self.selection.clear();
                }
                if matches!(target, Object | All) {
                    self.selected = None;
                }
            }
            MapViewOperation::SelectionObject { object_id } => {
                let id: u64 = object_id
                    .parse()
                    .context("object_id must be a decimal identity from editor_query.objects")?;
                ensure!(
                    id.to_string() == *object_id,
                    "object_id must be a canonical decimal identity"
                );
                ensure!(
                    view.editor
                        .records()
                        .get(&id)
                        .is_some_and(|record| record.cell().is_some()),
                    "Selected object is missing or has no map position"
                );
                self.selected = Some(id);
            }
            MapViewOperation::Tool { tool } => {
                let tool = crate::editing::Tool::from_agent(*tool);
                ensure!(
                    self.mode != MapViewMode::Flat || tool.available_in_flat(),
                    "Tool is unavailable in flat mode; change mode first"
                );
                view.editor.validate_planned_tool_activation(
                    tool,
                    self.selected,
                    self.selection.is_empty(),
                    self.clipboard.is_some(),
                )?;
                if tool == crate::editing::Tool::Tunnel && !self.tunnel.has_draft() {
                    self.tunnel.plan_operation(
                        view.editor.document().unwrap(),
                        scene,
                        &ra2_map_mcp::contracts::TunnelDraftOperation::New,
                    )?;
                    self.tunnel_changed = true;
                }
                self.tool = tool;
            }
            MapViewOperation::Symmetry { configuration } => {
                crate::editing::Editor::validate_symmetry_configuration(scene, *configuration)?;
                self.symmetry = Some(*configuration);
            }
            MapViewOperation::Display { option, enabled } => {
                self.flags[option_index(*option)] = *enabled
            }
            MapViewOperation::Mode { mode } => {
                if *mode == MapViewMode::Flat {
                    ensure!(
                        !view.workbench.management.open
                            && !view.workbench.mission.open
                            && !view.workbench.mission.picking(),
                        "Finish the map-management or mission workspace before switching to flat mode"
                    );
                    if !self.tool.available_in_flat() {
                        self.tool = crate::editing::Tool::Terrain;
                    }
                }
                if self.mode == MapViewMode::Flat && *mode != MapViewMode::Flat {
                    self.camera.center = crate::flat_view::converted_center(
                        &view.editor,
                        scene,
                        self.camera.center,
                        false,
                    );
                } else if self.mode != MapViewMode::Flat && *mode == MapViewMode::Flat {
                    self.camera.center = crate::flat_view::converted_center(
                        &view.editor,
                        scene,
                        self.camera.center,
                        true,
                    );
                }
                self.mode = *mode;
            }
            MapViewOperation::CameraSet { .. }
            | MapViewOperation::CameraPan { .. }
            | MapViewOperation::CameraZoom { .. } => {
                camera_operation(&mut self.camera, operation)?;
                self.fit = false;
            }
            MapViewOperation::CameraFocusCell { cell, zoom } => {
                self.camera.center = ra2_map_scene::radar::current_cell_position(
                    scene,
                    view.editor.document(),
                    *cell,
                    self.mode == MapViewMode::Flat,
                )
                .context("Cell is outside the actual map terrain")?;
                if let Some(zoom) = zoom {
                    self.camera.zoom = checked_zoom(*zoom)?;
                }
                self.fit = false;
            }
            MapViewOperation::CameraFit => {
                let size = view.workbench.canvas_rect.map(|r| r.size()).context(
                    "Map canvas is not visible; reveal the map pane and query again before fitting",
                )?;
                ensure!(
                    size.is_finite() && size.x > 0. && size.y > 0.,
                    "Map canvas has no usable viewport"
                );
                let bounds = if self.mode == MapViewMode::Flat {
                    scene
                        .cells
                        .iter()
                        .fold(egui::Rect::NOTHING, |bounds, cell| {
                            bounds.union(egui::Rect::from_center_size(
                                crate::flat_view::position([cell.rx, cell.ry]),
                                egui::vec2(60., 30.),
                            ))
                        })
                } else {
                    scene.bounds
                };
                self.camera = crate::camera::MapCamera::fit(bounds, size);
                self.fit = false;
            }
        }
        finite([self.camera.center.x, self.camera.center.y])?;
        checked_zoom(self.camera.zoom)?;
        Ok(())
    }
    fn activate_terrain(&mut self, mode: ra2_map_scene::terrain_tools::TerrainMode) {
        use ra2_map_scene::terrain_tools::TerrainMode::*;
        if self.tool != crate::editing::Tool::Terrain || self.terrain_mode != mode {
            self.height_picking = mode == HeightFill;
        }
        if matches!(mode, Subtile | Template | Fill) {
            self.subtiles = mode == Subtile;
        }
        self.terrain_mode = mode;
        self.tool = crate::editing::Tool::Terrain;
        self.terrain_activation = true;
    }
    fn pick(
        &mut self,
        view: &MapView,
        cell: crate::document::Cell,
        source: ra2_map_mcp::contracts::MapPickSource,
    ) -> Result<()> {
        use ra2_map_mcp::contracts::MapPickSource;
        let document = view.editor.document().context("No editable map")?;
        document.check_cell(cell)?;
        let scene = view.scene.as_ref().context("No map is open")?;
        if source != MapPickSource::Terrain {
            let mut objects = view.editor.records().values().filter(|record| {
                record.cell() == Some(cell)
                    && matches!(
                        record.section.as_str(),
                        "Structures" | "Units" | "Infantry" | "Aircraft" | "Terrain" | "Smudge"
                    )
            });
            if let Some(record) = objects.next() {
                ensure!(
                    objects.next().is_none(),
                    "Multiple objects share this cell; use object_material or pick with source terrain"
                );
                let section = serde_json::from_value(json!(record.section))?;
                self.plan(
                    view,
                    &MapViewOperation::ObjectMaterial {
                        section,
                        type_id: record.type_id(),
                    },
                )?;
                if matches!(
                    record.section.as_str(),
                    "Structures" | "Units" | "Infantry" | "Aircraft"
                ) {
                    self.plan(
                        view,
                        &MapViewOperation::PlacementOwner {
                            owner: record
                                .fields()
                                .first()
                                .context("Object has no placement owner")?
                                .clone(),
                        },
                    )?;
                }
                return Ok(());
            }
            ensure!(
                source != MapPickSource::Object,
                "No placeable object is anchored at this cell"
            );
        }
        // Use the same raw-tile/subtile lookup and single-cell mode as the GUI eyedropper.
        let terrain = document.terrain(cell).context("No terrain at this cell")?;
        let tile = scene
            .palette
            .raw_ids
            .get(&terrain.tile)
            .context("Sampled terrain tile is unavailable")?;
        let brush = scene
            .brushes
            .iter()
            .find(|brush| brush.key.tile_id == *tile && brush.key.sub_tile == terrain.sub)
            .context("Sampled terrain material is unavailable")?;
        self.tool = crate::editing::Tool::Pick;
        self.plan(
            view,
            &MapViewOperation::TerrainMaterial {
                tile_id: brush.key.tile_id,
                variant: brush.key.variant,
                subtile: brush.key.sub_tile,
                subtiles: true,
            },
        )
    }
    fn select_cells(
        &mut self,
        action: ra2_map_mcp::contracts::SelectionAction,
        cells: impl IntoIterator<Item = crate::document::Cell>,
    ) {
        use ra2_map_mcp::contracts::SelectionAction::*;
        if action == Replace {
            self.selection.clear();
        }
        for cell in cells {
            if action == Subtract {
                self.selection.remove(&cell);
            } else {
                self.selection.insert(cell);
            }
        }
        self.selected = None;
    }
    fn publish(self, view: &mut MapView) {
        view.editor
            .publish_terrain_configuration(&self.terrain_options);
        if self.clipboard_changed {
            view.editor.publish_region_clipboard(self.clipboard);
        }
        view.editor.set_region_configuration(&self.region_options);
        view.editor.publish_tool_parameters(&self.parameters);
        if self.selection != view.editor.agent_selection() || self.selected != view.editor.selected
        {
            view.editor
                .set_view_selection(self.selection, self.selected)
                .expect("validated selection");
        }
        if self.terrain_activation {
            view.editor.activate_terrain_mode(self.terrain_mode);
        }
        if self.tool != view.editor.tool && !self.terrain_path_changed {
            view.editor.activate_tool(self.tool);
        }
        if self.tunnel_changed {
            view.editor.publish_tunnel_draft(self.tunnel);
        }
        view.editor.publish_materials(
            self.section,
            self.type_id,
            self.owner,
            self.overlay_id,
            self.brush,
            self.subtiles,
        );
        view.editor.set_height_picking(self.height_picking);
        set_mode(
            &mut view.editor,
            view.scene.as_ref().unwrap(),
            &mut view.center,
            self.mode == MapViewMode::Flat,
            self.mode == MapViewMode::Framework,
        );
        view.editor.layers.copy_from_slice(&self.flags[..3]);
        if let Some(configuration) = self.symmetry
            && configuration
                != view
                    .editor
                    .symmetry_configuration(view.scene.as_ref().unwrap())
        {
            view.editor
                .set_symmetry_configuration(view.scene.as_ref().unwrap(), configuration)
                .expect("validated symmetry");
        }
        view.editor.task_labels = self.flags[3];
        view.editor.base_nodes_visible = self.flags[4];
        view.editor.tunnels_visible = self.flags[5];
        view.editor.map_boundaries = self.flags[6];
        view.editor.remap = self.flags[7];
        view.editor.lighting = self.flags[8];
        view.workbench.flat_view.heights = self.flags[9];
        view.workbench.flat_view.templates = self.flags[10];
        view.center = self.camera.center;
        view.zoom = self.camera.zoom;
        view.fit = self.fit;
        if self.terrain_path_changed {
            view.editor.publish_terrain_path_draft(self.terrain_path);
        }
    }
}
impl MapView {
    pub(crate) fn agent_terrain_path_page(
        &self,
        request: &ra2_map_mcp::contracts::TerrainPathRead,
    ) -> Result<Value> {
        let scene = self.scene.as_ref().context("Open an editable map first")?;
        let doc = self
            .editor
            .document()
            .context("Open an editable map first")?;
        self.editor
            .terrain_path_draft()
            .settled(doc, scene)
            .read_page(
                &request.content_id,
                request.part,
                request.offset,
                request.limit,
            )
    }

    pub(crate) fn agent_clipboard_page(
        &self,
        request: &ra2_map_mcp::contracts::ClipboardPage,
    ) -> Result<Value> {
        let summary = self.editor.region_clipboard_summary();
        ensure!(
            summary["content_id"].as_str() == Some(request.content_id.as_str()),
            "Clipboard identity changed; read editor_map_view_state again"
        );
        ensure!(
            (4..=2048).contains(&request.limit),
            "Clipboard page limit must be 4..2048 UTF8 bytes"
        );
        let text = self
            .editor
            .region_clipboard_text()
            .context("No GUI clipboard")?;
        let start = request.offset as usize;
        ensure!(
            start <= text.len() && text.is_char_boundary(start),
            "Clipboard offset must be a UTF8 boundary within text"
        );
        let mut end = (start + usize::from(request.limit)).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        Ok(
            json!({"content_id":request.content_id,"offset":start,"utf8_bytes":text.len(),"text":&text[start..end],"next_offset":(end < text.len()).then_some(end)}),
        )
    }
    pub(crate) fn agent_view_state(&self) -> Value {
        let terrain_path_edit_only = self.editor.terrain_path_candidate_allowed();
        let unavailable = if self.loading {
            Some("map_loading")
        } else if self.scene.is_none() || self.editor.document().is_none() {
            Some("no_map")
        } else if self.editing_blocked() || self.workbench.management.open {
            Some("finish_current_workspace_or_dialog")
        } else if (self.workspace_locked()
            && !(terrain_path_edit_only && !self.editor.object_properties_dirty()))
            || self.workbench.canvas_drag.active()
        {
            Some("finish_gesture_or_property_draft")
        } else {
            None
        };
        let state = Presentation::read(self);
        let effective_region_layers = self.editor.effective_region_layers();
        let display: serde_json::Map<String, Value> = OPTIONS
            .into_iter()
            .map(|option| {
                (
                    serde_json::to_value(option)
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .into(),
                    json!(state.flags[option_index(option)]),
                )
            })
            .collect();
        json!({"available":unavailable.is_none(),"unavailable_reason":unavailable,
            "document":self.editor.document().map(|document|json!({"id":document.snapshot().document_id,"revision":document.edit_revision()})),
            "resources":self.scene.as_ref().map(|scene|scene.revision.id()),
            "mode":state.mode,"display":display,"active_tool":format!("{:?}",state.tool),
            "tool_id":state.tool.agent_id(),
            "terrain_mode":self.editor.terrain_mode_id(),"tool_parameters":state.parameters,
            "height_picking":self.editor.height_picking(),
            "interaction":self.editor.interaction_state(),
            "terrain_path":self.scene.as_ref().zip(self.editor.document()).map(|(scene,doc)|state.terrain_path.state(doc,scene)),
            "terrain_path_edit_only":terrain_path_edit_only,
            "allowed_operations":terrain_path_edit_only.then_some(["terrain_path","cancel_interaction"]),
            "tunnel":self.scene.as_ref().zip(self.editor.document()).map(|(scene,doc)|self.editor.tunnel_draft().state(doc,scene)),
            "region_options":state.region_options,"effective_region_layers":effective_region_layers,
            "terrain_options":state.terrain_options,"supported_road_styles":self.scene.as_ref().map(crate::editing::Editor::supported_road_styles),
            "clipboard":self.editor.region_clipboard_summary(),
            "materials":{"object":{"section":state.section,"type_id":state.type_id},"owner":state.owner,
                "overlay":self.scene.as_ref().and_then(|scene|scene.catalog.overlays.get(state.overlay_id as usize).map(|id|json!({"type_id":id,"index":state.overlay_id}))),
                "terrain":self.scene.as_ref().and_then(|scene|scene.brushes.get(state.brush).map(|b|json!({"tile_id":b.key.tile_id,"variant":b.key.variant,"subtile":b.key.sub_tile}))),
                "subtiles":state.subtiles,"houses":self.scene.as_ref().map(|scene|self.editor.placement_houses(scene))},
            "terrain_modes":ra2_map_scene::terrain_tools::TerrainMode::ALL.map(crate::editing::Editor::terrain_mode_identity),
            "tool_parameter_limits":{"brush_size":[1,50],"height":[0,MAX_TERRAIN_LEVEL],"smooth_height":[0,MAX_TERRAIN_LEVEL],"overlay_frame_max":self.scene.as_ref().map(|scene|self.editor.tool_overlay_frame_max(scene,self.editor.tool)),"ice_available":self.scene.as_ref().is_some_and(|scene|scene.palette.bundled_ice_sets.is_some())},
            "tools":["select","region","paste","region_move","clone","terrain","ore","gems","overlay","erase","place","move","waypoint","pick","tunnel"],
            "selection":{"cells":state.selection,"object_id":state.selected.map(|id|id.to_string())},
            "selection_limits":{"polygon_vertices":[3,256],"polygon_bounding_cells":65536,"polygon_axis_span_max":ra2_map_scene::cliff_tools::MAX_DRAG_COORD,"expanded_cells":65536,"expand_steps":[1,32],"neighborhoods":["edge","edge_and_corner"],"filter_rectangle_cells":65536,"filter_coordinates":"object_anchors","filters":["section","type_id","owner"]},
            "pick":{"sources":["auto","object","terrain"],"object_coordinates":"logical_anchor","multiple_objects":"refuse; choose object_material or terrain source","result":"materials and tool_id"},
            "symmetry":state.symmetry,"symmetry_limits":self.scene.as_ref().map(|scene|json!({"horizontal":[-(scene.source.header.height as i32-1),scene.source.header.height as i32-1],"vertical":[-(scene.source.header.width as i32-1),scene.source.header.width as i32-1]})),
            "camera":{"center_world":[self.center.x,self.center.y],"zoom":self.zoom,"fit_pending":self.fit,
                "coordinate_space":if state.mode==MapViewMode::Flat {"flat_world_pixels"}else{"isometric_world_pixels"},
                "zoom_units":"logical_ui_points_per_world_pixel","zoom_range":[0.01,8.0]},
            "viewport":self.workbench.canvas_rect.map(|rect|json!({"size_points":[rect.width(),rect.height()]})),
            "focus_input":"camera_focus_cell uses actual logical cells and current terrain elevation"})
    }
    pub(crate) fn agent_view_edit(&mut self, operations: &[MapViewOperation]) -> Result<()> {
        if operations
            .iter()
            .any(|op| matches!(op, MapViewOperation::CancelInteraction))
        {
            ensure!(
                operations.len() == 1,
                "cancel_interaction must be the sole operation"
            );
            ensure!(
                !self.loading && self.scene.is_some() && self.editor.document().is_some(),
                "No ready editable map"
            );
            ensure!(
                !self.editing_blocked()
                    && !self.workbench.canvas_drag.active()
                    && !self.editor.object_properties_dirty(),
                "Finish the dialog, property draft or camera drag before cancelling a map interaction"
            );
            if self.editor.interaction_state()["active"] == true {
                self.editor.cancel_operation(self.scene.as_ref().unwrap());
            }
            return Ok(());
        }
        let state = self.agent_view_state();
        ensure!(
            state["available"] == true,
            "Map view unavailable: {}",
            state["unavailable_reason"]
        );
        if self.editor.terrain_path_candidate_allowed()
            || operations
                .iter()
                .any(|operation| matches!(operation, MapViewOperation::TerrainPath { .. }))
        {
            ensure!(
                operations
                    .iter()
                    .all(|operation| matches!(operation, MapViewOperation::TerrainPath { .. })),
                "Use only terrain_path operations in a path batch; cancel_interaction must be separate"
            );
        }
        let mut prepared = Presentation::read(self);
        for operation in operations {
            prepared.plan(self, operation)?;
        }
        crate::editing::Editor::validate_terrain_configuration(
            &prepared.terrain_options,
            self.scene.as_ref().unwrap(),
            false,
        )?;
        if prepared.tool == crate::editing::Tool::Terrain
            && matches!(
                prepared.terrain_mode,
                ra2_map_scene::terrain_tools::TerrainMode::Plateau
                    | ra2_map_scene::terrain_tools::TerrainMode::CliffOutline
                    | ra2_map_scene::terrain_tools::TerrainMode::PlateauCut
                    | ra2_map_scene::terrain_tools::TerrainMode::RampEntrance
                    | ra2_map_scene::terrain_tools::TerrainMode::CliffPolyline
            )
        {
            let max = if prepared.terrain_mode
                == ra2_map_scene::terrain_tools::TerrainMode::CliffPolyline
            {
                127
            } else {
                123
            };
            ensure!(
                !matches!(prepared.parameters.template_height,Some(ra2_map_mcp::contracts::TemplateHeight::Fixed{level}) if level>max),
                "Template height exceeds the current cliff mode range"
            );
        }
        self.editor.validate_tool_parameters(
            &prepared.parameters,
            prepared.tool,
            prepared.terrain_mode,
            self.scene.as_ref().unwrap(),
            prepared.overlay_id,
        )?;
        // Later selection edits can invalidate an earlier tool activation in this same batch.
        if prepared.tool != self.editor.tool
            || prepared.selected != self.editor.selected
            || prepared.selection != self.editor.agent_selection()
            || prepared.clipboard_changed
            || operations
                .iter()
                .any(|op| matches!(op, MapViewOperation::Tool { .. }))
        {
            self.editor.validate_planned_tool_activation(
                prepared.tool,
                prepared.selected,
                prepared.selection.is_empty(),
                prepared.clipboard.is_some(),
            )?;
        }
        prepared.publish(self);
        Ok(())
    }
}

impl MapView {
    pub(crate) fn agent_graph_state(&mut self) -> Result<Value> {
        ensure!(
            !self.loading
                && !self.sprite_library_pending
                && !self.editor.refresh
                && !self.editor.structural_refresh_pending(),
            "Wait for map/resource loading before graph navigation"
        );
        let doc = self
            .editor
            .document()
            .context("Open an editable map first")?;
        Ok(self.workbench.mission.agent_graph_state(doc))
    }
    pub(crate) fn agent_graph_pages(
        &mut self,
        request: &ra2_map_mcp::contracts::MissionGraphState,
    ) -> Result<Value> {
        let doc = self
            .editor
            .document()
            .context("Open an editable map first")?;
        self.workbench.mission.agent_graph_pages(doc, request)
    }
    pub(crate) fn agent_graph_edit(
        &mut self,
        operation: &ra2_map_mcp::contracts::GraphOperation,
    ) -> Result<()> {
        use ra2_map_mcp::contracts::GraphOperation;
        if matches!(
            operation,
            GraphOperation::Show
                | GraphOperation::Hide
                | GraphOperation::OpenDefinition { .. }
                | GraphOperation::LocateSource { .. }
                | GraphOperation::Back
        ) {
            ensure!(
                !self.editor.gesture_active() && !self.editing_blocked_except_mission(),
                "Finish active map interaction or dialog before mission navigation"
            );
            let scene = self
                .scene
                .as_ref()
                .context("Wait for the current map scene")?;
            return self.workbench.mission.agent_graph_navigation(
                &mut self.editor,
                scene,
                operation,
            );
        }
        let doc = self
            .editor
            .document()
            .context("Open an editable map first")?;
        self.workbench.mission.agent_graph_edit(doc, operation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ra2_map_mcp::contracts::MapViewOperation::*;
    #[test]
    fn tunnel_draft_batches_interpolate_preserve_map_and_reject_atomically() {
        use ra2_map_mcp::contracts::{TunnelArt, TunnelConfiguration, TunnelDraftOperation as Op};
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let initial = view.agent_view_state();
        let bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let history = view.editor.document().unwrap().history_token(false);
        let configuration = TunnelConfiguration {
            auto_art: false,
            art: TunnelArt::Auto,
        };
        view.agent_view_edit(&[
            Tool {
                tool: ra2_map_mcp::contracts::EditorTool::Tunnel,
            },
            Tunnel {
                operation: Op::Configuration {
                    configuration: configuration.clone(),
                },
            },
            Tunnel {
                operation: Op::Path {
                    points: vec![[20, 20], [23, 20]],
                    exit_facing: 7,
                },
            },
        ])
        .unwrap();
        let draft = view.agent_view_state();
        assert_eq!(
            draft["tunnel"]["draft"]["path"],
            json!([[20, 20], [21, 20], [22, 20], [23, 20]])
        );
        assert_eq!(draft["tunnel"]["draft"]["exit_facing"], 7);
        assert_eq!(draft["tunnel"]["configuration"], json!(configuration));
        assert_eq!(draft["tunnel"]["draft"]["path_valid"], true);
        for operations in [
            vec![Tunnel { operation: Op::New }],
            vec![Tunnel {
                operation: Op::Append {
                    points: vec![[65535, 65535]],
                },
            }],
            vec![Tunnel {
                operation: Op::Truncate { keep: 100 },
            }],
            vec![
                Tunnel {
                    operation: Op::Path {
                        points: vec![[20, 20]],
                        exit_facing: 0,
                    },
                },
                CameraFocusCell {
                    cell: [65535, 65535],
                    zoom: None,
                },
            ],
            vec![Tunnel {
                operation: Op::Select {
                    key: Some("missing".into()),
                },
            }],
            vec![Tunnel {
                operation: Op::Configuration {
                    configuration: TunnelConfiguration {
                        auto_art: true,
                        art: TunnelArt::Family { id: 65535 },
                    },
                },
            }],
        ] {
            assert!(view.agent_view_edit(&operations).is_err());
            assert_eq!(view.agent_view_state(), draft);
        }
        view.agent_view_edit(&[
            Tunnel {
                operation: Op::Append {
                    points: vec![[23, 22]],
                },
            },
            Tunnel {
                operation: Op::Truncate { keep: 3 },
            },
        ])
        .unwrap();
        assert_eq!(
            view.agent_view_state()["tunnel"]["draft"]["path"],
            json!([[20, 20], [21, 20], [22, 20]])
        );
        view.agent_view_edit(&[Tunnel {
            operation: Op::Path {
                points: vec![],
                exit_facing: 2,
            },
        }])
        .unwrap();
        assert_eq!(
            view.agent_view_state()["tunnel"]["draft"]["path_valid"],
            false
        );
        view.agent_view_edit(&[CancelInteraction]).unwrap();
        view.agent_view_edit(&[Tunnel {
            operation: Op::Configuration {
                configuration: serde_json::from_value(initial["tunnel"]["configuration"].clone())
                    .unwrap(),
            },
        }])
        .unwrap();
        assert_eq!(view.agent_view_state(), initial);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            bytes
        );
        assert_eq!(
            view.editor.document().unwrap().history_token(false),
            history
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn specialized_terrain_preferences_roundtrip_validate_and_preserve_history() {
        use ra2_map_mcp::contracts::{
            BridgeKind, CutHeight, EditorTerrainMode, PlateauCutMethod, TemplateHeight,
            TerrainSide, ToolParameters as Params,
        };
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let initial = view.agent_view_state();
        let bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let history = view.editor.document().unwrap().history_token(false);
        let mut unavailable = view.editor.terrain_configuration();
        if crate::editing::Editor::supported_road_styles(view.scene.as_ref().unwrap()).is_empty() {
            unavailable.road_style = ra2_map_mcp::contracts::RoadStyle::Dirt;
            assert!(
                view.agent_view_edit(&[TerrainOptions {
                    configuration: unavailable
                }])
                .is_err()
            );
            assert_eq!(view.agent_view_state(), initial);
        }
        let mut config = view.editor.terrain_configuration();
        config.bridge_kind = BridgeKind::LowConcrete;
        config.bridge_repair_huts = true;
        config.cliff_high_side = TerrainSide::Right;
        config.cliff_repair_base = 123;
        config.cliff_brush_width = 17;
        config.shore_brush_width = 29;
        config.plateau_cut_method = PlateauCutMethod::TwoPoint;
        config.cut_side = TerrainSide::Right;
        config.cut_height = CutHeight::Fixed { level: 126 };
        view.agent_view_edit(&[TerrainOptions {
            configuration: config.clone(),
        }])
        .unwrap();
        let before = view.agent_view_state();
        assert_eq!(before["terrain_options"], json!(config));
        assert_eq!(before["tool_id"], initial["tool_id"]);
        let mut bad = config.clone();
        bad.cliff_brush_width = 0;
        assert!(
            view.agent_view_edit(&[TerrainOptions { configuration: bad }])
                .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        assert!(
            view.agent_view_edit(&[
                ToolParameters {
                    parameters: Params {
                        template_height: Some(TemplateHeight::Fixed { level: 124 }),
                        ..Default::default()
                    }
                },
                TerrainMode {
                    mode: EditorTerrainMode::Plateau
                }
            ])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        view.agent_view_edit(&[
            ToolParameters {
                parameters: Params {
                    template_height: Some(TemplateHeight::Fixed { level: 127 }),
                    ..Default::default()
                },
            },
            TerrainMode {
                mode: EditorTerrainMode::CliffPolyline,
            },
        ])
        .unwrap();
        assert_eq!(
            view.agent_view_state()["tool_parameters"]["template_height"],
            json!({"mode":"fixed","level":127})
        );
        view.agent_view_edit(&[
            TerrainOptions {
                configuration: serde_json::from_value(initial["terrain_options"].clone()).unwrap(),
            },
            ToolParameters {
                parameters: serde_json::from_value(initial["tool_parameters"].clone()).unwrap(),
            },
            TerrainMode {
                mode: serde_json::from_value(initial["terrain_mode"].clone()).unwrap(),
            },
            Tool {
                tool: serde_json::from_value(initial["tool_id"].clone()).unwrap(),
            },
        ])
        .unwrap();
        assert_eq!(view.agent_view_state(), initial);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            bytes
        );
        assert_eq!(
            view.editor.document().unwrap().history_token(false),
            history
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn clipboard_batch_handoff_paging_and_failures_preserve_document() {
        use ra2_map_mcp::contracts::{ClipboardPage, EditorTool, SelectionAction};
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let revision = view.editor.document().unwrap().edit_revision();
        let history = view.editor.document().unwrap().history_token(false);
        view.agent_view_edit(&[
            SelectionCells {
                action: SelectionAction::Replace,
                cells: vec![[20, 20], [21, 20]],
            },
            ClipboardCopy,
            Tool {
                tool: EditorTool::Paste,
            },
        ])
        .unwrap();
        let before = view.agent_view_state();
        assert_eq!(before["clipboard"]["cells"], 2);
        let text = view.editor.region_clipboard_text().unwrap().to_owned();
        let mut combined = String::new();
        let mut offset = 0;
        loop {
            let page = view
                .agent_clipboard_page(&ClipboardPage {
                    content_id: before["clipboard"]["content_id"].as_str().unwrap().into(),
                    offset,
                    limit: 17,
                })
                .unwrap();
            combined.push_str(page["text"].as_str().unwrap());
            match page["next_offset"].as_u64() {
                Some(next) => offset = next as u32,
                None => break,
            }
        }
        assert_eq!(combined, text);
        for operations in [
            vec![ClipboardClear],
            vec![ClipboardImport {
                text: "RA2MAP_REGION_V1:broken".into(),
            }],
            vec![
                ClipboardClear,
                CameraFocusCell {
                    cell: [65535, 65535],
                    zoom: None,
                },
            ],
        ] {
            assert!(view.agent_view_edit(&operations).is_err());
            assert_eq!(view.agent_view_state(), before);
        }
        let mut invalid: Value = serde_json::from_str(text.split_once('\n').unwrap().1).unwrap();
        let duplicate = invalid["cells"][0].clone();
        invalid["cells"].as_array_mut().unwrap().push(duplicate);
        assert!(
            view.agent_view_edit(&[ClipboardImport {
                text: format!("{}\n{}", text.split_once('\n').unwrap().0, invalid)
            }])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        assert!(
            view.agent_clipboard_page(&ClipboardPage {
                content_id: "wrong".into(),
                offset: 0,
                limit: 17
            })
            .is_err()
        );
        view.agent_view_edit(&[
            Tool {
                tool: EditorTool::Select,
            },
            ClipboardClear,
        ])
        .unwrap();
        assert_eq!(view.agent_view_state()["clipboard"]["present"], false);
        view.agent_view_edit(&[
            ClipboardImport { text: text.clone() },
            Tool {
                tool: EditorTool::Paste,
            },
        ])
        .unwrap();
        assert_eq!(view.agent_view_state(), before);
        let mut unicode: Value = serde_json::from_str(text.split_once('\n').unwrap().1).unwrap();
        unicode["resource_profile"] = json!("测试资源");
        view.editor
            .document_mut_for_test()
            .unwrap()
            .resource_profile = Some("测试资源".into());
        let unicode_text = format!("RA2MAP_REGION_V1\n{unicode}");
        view.agent_view_edit(&[ClipboardImport { text: unicode_text }])
            .unwrap();
        let encoded = view.editor.region_clipboard_text().unwrap();
        let at = encoded.find('测').unwrap();
        let id = view.agent_view_state()["clipboard"]["content_id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            view.agent_clipboard_page(&ClipboardPage {
                content_id: id.clone(),
                offset: (at + 1) as u32,
                limit: 4
            })
            .is_err()
        );
        let page = view
            .agent_clipboard_page(&ClipboardPage {
                content_id: id,
                offset: at as u32,
                limit: 4,
            })
            .unwrap();
        assert_eq!(page["text"], "测");
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            bytes
        );
        assert_eq!(view.editor.document().unwrap().edit_revision(), revision);
        assert_eq!(
            view.editor.document().unwrap().history_token(false),
            history
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn region_preferences_retain_hidden_layers_and_preserve_selection_and_history() {
        use ra2_map_mcp::contracts::{RegionConfiguration, SelectionAction};
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let initial = view.agent_view_state();
        let bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let mut configuration: RegionConfiguration =
            serde_json::from_value(initial["region_options"].clone()).unwrap();
        configuration.custom = true;
        configuration.selection_action = SelectionAction::Subtract;
        configuration.layers=serde_json::from_value(json!({"terrain":true,"overlays":true,"structures":true,"units":true,"infantry":true,"aircraft":true,"trees":true,"smudges":true,"waypoints":true,"cell_tags":true})).unwrap();
        view.agent_view_edit(&[
            RegionOptions {
                configuration: configuration.clone(),
            },
            Display {
                option: MapDisplayOption::Objects,
                enabled: false,
            },
            Display {
                option: MapDisplayOption::Overlays,
                enabled: false,
            },
            Display {
                option: MapDisplayOption::Waypoints,
                enabled: false,
            },
            Display {
                option: MapDisplayOption::TaskLabels,
                enabled: false,
            },
        ])
        .unwrap();
        let state = view.agent_view_state();
        assert_eq!(state["region_options"], json!(configuration));
        assert_eq!(
            state["effective_region_layers"],
            json!({"terrain":true,"overlays":false,"structures":false,"units":false,"infantry":false,"aircraft":false,"trees":false,"smudges":false,"waypoints":false,"cell_tags":false})
        );
        let mut cleared = configuration.clone();
        cleared.custom = false;
        assert!(
            view.agent_view_edit(&[
                RegionOptions {
                    configuration: cleared
                },
                CameraFocusCell {
                    cell: [u16::MAX; 2],
                    zoom: None
                }
            ])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), state);
        view.agent_view_edit(&[
            Display {
                option: MapDisplayOption::Objects,
                enabled: true,
            },
            Display {
                option: MapDisplayOption::Overlays,
                enabled: true,
            },
            Display {
                option: MapDisplayOption::Waypoints,
                enabled: true,
            },
            Display {
                option: MapDisplayOption::TaskLabels,
                enabled: true,
            },
        ])
        .unwrap();
        assert_eq!(
            view.agent_view_state()["effective_region_layers"],
            json!(configuration.layers)
        );
        assert_eq!(view.agent_view_state()["selection"], initial["selection"]);
        assert_eq!(view.agent_view_state()["document"], initial["document"]);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            bytes
        );
        view.agent_view_edit(&[RegionOptions {
            configuration: serde_json::from_value(initial["region_options"].clone()).unwrap(),
        }])
        .unwrap();
        assert_eq!(view.agent_view_state(), initial);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn unprepared_materials_and_invalid_fill_reject_without_effects() {
        use ra2_map_mcp::{contracts::EditorTerrainMode, spatial::ObjectSection};
        let (mut view, root) = crate::test_support::map_view();
        let mut scene = crate::test_support::terrain_scene();
        std::sync::Arc::make_mut(&mut scene.catalog)
            .object_types
            .insert("Units".into(), vec!["NOT_READY".into()]);
        std::sync::Arc::make_mut(&mut scene.catalog).overlays = vec!["NOT_READY".into()];
        scene.sprites = std::sync::Arc::new(Default::default());
        let mut invalid = scene.brushes[0].clone();
        invalid.key.variant = 1;
        scene.brushes.push(invalid.clone());
        let image = scene.palette.images.values().next().unwrap().clone();
        std::sync::Arc::get_mut(&mut scene.palette)
            .expect("exclusive fixture palette")
            .images
            .insert(invalid.key, image);
        view.editor.attach(&scene);
        view.scene = Some(scene);
        for op in [
            ObjectMaterial {
                section: ObjectSection::Units,
                type_id: "NOT_READY".into(),
            },
            OverlayMaterial {
                type_id: "NOT_READY".into(),
            },
        ] {
            let before = view.agent_view_state();
            assert!(view.agent_view_edit(&[op]).is_err());
            assert_eq!(view.agent_view_state(), before);
        }
        view.editor.brush = usize::MAX;
        view.agent_view_edit(&[TerrainMode {
            mode: EditorTerrainMode::Fill,
        }])
        .unwrap();
        assert_eq!(view.editor.brush, 0);
        let before = view.agent_view_state();
        assert!(
            view.agent_view_edit(&[TerrainMaterial {
                tile_id: invalid.key.tile_id,
                variant: 1,
                subtile: 0,
                subtiles: true
            }])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn material_handoff_uses_real_catalog_identity_sequential_frames_and_preserves_document() {
        use ra2_map_mcp::{
            contracts::{EditorTerrainMode as ModeId, ToolParameters as Params},
            spatial::ObjectSection,
        };
        let (mut view, root) = crate::test_support::map_view();
        let mut scene = crate::test_support::terrain_scene();
        let catalog = std::sync::Arc::make_mut(&mut scene.catalog);
        catalog
            .object_types
            .insert("Units".into(), vec!["SAME".into()]);
        catalog
            .object_types
            .insert("Structures".into(), vec!["SAME".into()]);
        catalog.overlays = vec!["FIRST".into(), "SECOND".into()];
        std::sync::Arc::make_mut(&mut scene.sprites).complete = true;
        let brush = scene
            .brushes
            .iter()
            .find(|b| ra2_map_scene::fill_tools::material(&scene, b).is_ok())
            .unwrap()
            .clone();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let revision = view.editor.document().unwrap().edit_revision();
        let dirty = view.editor.dirty();
        let undo = view.editor.document().unwrap().history_token(false);
        view.agent_view_edit(&[
            ObjectMaterial {
                section: ObjectSection::Units,
                type_id: "SAME".into(),
            },
            PlacementOwner {
                owner: "Special".into(),
            },
        ])
        .unwrap();
        let state = view.agent_view_state();
        assert_eq!(
            state["materials"]["object"],
            json!({"section":"Units","type_id":"SAME"})
        );
        assert_eq!(state["materials"]["owner"], "Special");
        assert_eq!(state["tool_id"], "place");
        view.agent_view_edit(&[ObjectMaterial {
            section: ObjectSection::Structures,
            type_id: "SAME".into(),
        }])
        .unwrap();
        assert_eq!(view.editor.section, "Structures");
        for operation in [
            ObjectMaterial {
                section: ObjectSection::Infantry,
                type_id: "SAME".into(),
            },
            PlacementOwner {
                owner: "UnknownHouse".into(),
            },
            OverlayMaterial {
                type_id: "UnknownOverlay".into(),
            },
            TerrainMaterial {
                tile_id: u16::MAX,
                variant: 0,
                subtile: 0,
                subtiles: false,
            },
            TerrainMaterial {
                tile_id: brush.key.tile_id,
                variant: brush.key.variant,
                subtile: 1,
                subtiles: false,
            },
        ] {
            let before = view.agent_view_state();
            assert!(
                view.agent_view_edit(&[
                    PlacementOwner {
                        owner: "Neutral".into()
                    },
                    operation
                ])
                .is_err()
            );
            assert_eq!(view.agent_view_state(), before);
        }
        view.agent_view_edit(&[
            ToolParameters {
                parameters: Params {
                    overlay_frame: Some(17),
                    ..Default::default()
                },
            },
            OverlayMaterial {
                type_id: "SECOND".into(),
            },
        ])
        .unwrap();
        assert_eq!(view.editor.overlay_frame, 0);
        assert_eq!(view.editor.overlay_id, 1);
        view.agent_view_edit(&[
            OverlayMaterial {
                type_id: "FIRST".into(),
            },
            ToolParameters {
                parameters: Params {
                    overlay_frame: Some(17),
                    ..Default::default()
                },
            },
        ])
        .unwrap();
        assert_eq!(view.editor.overlay_frame, 17);
        assert_eq!(view.editor.overlay_id, 0);
        let material = |subtiles| TerrainMaterial {
            tile_id: brush.key.tile_id,
            variant: brush.key.variant,
            subtile: brush.key.sub_tile,
            subtiles,
        };
        view.agent_view_edit(&[material(true)]).unwrap();
        assert_eq!(view.agent_view_state()["terrain_mode"], "subtile");
        assert!(view.editor.terrain_subtiles());
        view.agent_view_edit(&[material(false)]).unwrap();
        assert_eq!(view.agent_view_state()["terrain_mode"], "template");
        view.agent_view_edit(&[TerrainMode { mode: ModeId::Fill }, material(false)])
            .unwrap();
        assert_eq!(view.agent_view_state()["terrain_mode"], "fill");
        view.agent_view_edit(&[super::MapViewOperation::Mode {
            mode: MapViewMode::Flat,
        }])
        .unwrap();
        let before = view.agent_view_state();
        assert!(
            view.agent_view_edit(&[ObjectMaterial {
                section: ObjectSection::Units,
                type_id: "SAME".into()
            }])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        assert!(
            view.agent_view_edit(&[OverlayMaterial {
                type_id: "FIRST".into()
            }])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            bytes
        );
        assert_eq!(view.editor.document().unwrap().edit_revision(), revision);
        assert_eq!(view.editor.document().unwrap().history_token(false), undo);
        assert_eq!(view.editor.dirty(), dirty);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn tool_parameters_preserve_inactive_values_reject_invalid_batches_and_share_mode_side_effects()
    {
        use ra2_map_mcp::contracts::{
            EditorFillStyle, EditorTerrainMode as Terrain, TemplateHeight,
            ToolParameters as Parameters,
        };
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let initial = view.agent_view_state();
        let bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
        view.agent_view_edit(&[ToolParameters {
            parameters: Parameters {
                brush_size: Some(7),
                erase_brush_size: Some(11),
                fill_brush_size: Some(13),
                fill_style: Some(EditorFillStyle::Brush),
                height_target: Some(90),
                template_height: Some(TemplateHeight::Fixed { level: 19 }),
                ..Default::default()
            },
        }])
        .unwrap();
        let p = view.editor.tool_parameters();
        assert_eq!(p.brush_size, Some(7));
        assert_eq!(p.erase_brush_size, Some(11));
        assert_eq!(p.fill_brush_size, Some(13));
        assert_eq!(p.height_target, Some(90));
        let before = view.agent_view_state();
        assert_eq!(
            before["tool_parameter_limits"]["smooth_height"],
            json!([0, 127])
        );
        assert!(
            view.agent_view_edit(&[
                TerrainMode {
                    mode: Terrain::Raise
                },
                ToolParameters {
                    parameters: Parameters {
                        smooth_heights: Some(true),
                        height_absolute: Some(true),
                        height_target: Some(128),
                        ..Default::default()
                    }
                }
            ])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        assert!(
            view.agent_view_edit(&[
                ToolParameters {
                    parameters: Parameters {
                        overlay_frame: Some(12),
                        ..Default::default()
                    }
                },
                Tool {
                    tool: ra2_map_mcp::contracts::EditorTool::Ore
                }
            ])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        for patch in [
            Parameters {
                brush_size: Some(0),
                ..Default::default()
            },
            Parameters {
                infantry_subcell: Some(5),
                ..Default::default()
            },
            Parameters {
                waypoint: Some(18278),
                ..Default::default()
            },
            Parameters {
                template_height: Some(TemplateHeight::Fixed { level: 128 }),
                ..Default::default()
            },
        ] {
            assert!(
                view.agent_view_edit(&[
                    ToolParameters {
                        parameters: Parameters {
                            auto_lat: Some(false),
                            ..Default::default()
                        }
                    },
                    ToolParameters { parameters: patch }
                ])
                .is_err()
            );
            assert_eq!(view.agent_view_state(), before);
        }
        view.agent_view_edit(&[
            TerrainMode {
                mode: Terrain::Raise,
            },
            ToolParameters {
                parameters: Parameters {
                    smooth_heights: Some(true),
                    height_absolute: Some(true),
                    ..Default::default()
                },
            },
        ])
        .unwrap();
        assert_eq!(
            view.editor.terrain_mode,
            ra2_map_scene::terrain_tools::TerrainMode::Raise
        );
        assert_eq!(view.editor.tool_parameters().height_target, Some(90));
        view.agent_view_edit(&[TerrainMode {
            mode: Terrain::HeightFill,
        }])
        .unwrap();
        assert!(view.editor.height_picking());
        view.agent_view_edit(&[
            TerrainMode {
                mode: Terrain::Template,
            },
            TerrainMode {
                mode: Terrain::HeightFill,
            },
            ToolParameters {
                parameters: Parameters {
                    flatten_level: Some(3),
                    ..Default::default()
                },
            },
        ])
        .unwrap();
        assert!(!view.editor.height_picking());
        view.agent_view_edit(&[
            TerrainMode {
                mode: Terrain::Template,
            },
            ToolParameters {
                parameters: Parameters {
                    flatten_level: Some(4),
                    ..Default::default()
                },
            },
            TerrainMode {
                mode: Terrain::HeightFill,
            },
        ])
        .unwrap();
        assert!(view.editor.height_picking());
        view.agent_view_edit(&[
            TerrainMode {
                mode: Terrain::Template,
            },
            ToolParameters {
                parameters: Parameters {
                    template_height: Some(TemplateHeight::FollowGround),
                    ..Default::default()
                },
            },
        ])
        .unwrap();
        assert!(!view.editor.height_picking());
        assert_eq!(view.editor.template_level, None);
        let params = serde_json::from_value(initial["tool_parameters"].clone()).unwrap();
        let mode = serde_json::from_value(initial["terrain_mode"].clone()).unwrap();
        let tool = serde_json::from_value(initial["tool_id"].clone()).unwrap();
        view.agent_view_edit(&[
            ToolParameters { parameters: params },
            TerrainMode { mode },
            Tool { tool },
        ])
        .unwrap();
        assert_eq!(view.agent_view_state(), initial);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            bytes
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn polygon_selection_expansion_publishes_planned_cells_without_map_history() {
        use ra2_map_mcp::contracts::{EditorTool, SelectionAction::*, SelectionNeighborhood::*};
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let initial = view.agent_view_state();
        let document = view.editor.document().unwrap();
        let bytes = document.snapshot().bytes().unwrap();
        let revision = document.edit_revision();
        let history = document.history_token(false);
        let dirty = view.editor.dirty();
        let vertices = vec![[18, 18], [22, 18], [18, 22]];
        let outline = ra2_map_scene::cliff_tools::enclose(&vertices).unwrap();
        view.agent_view_edit(&[
            SelectionPolygon {
                action: Replace,
                vertices,
            },
            SelectionExpand {
                steps: 1,
                neighborhood: Edge,
            },
            Tool {
                tool: EditorTool::RegionMove,
            },
        ])
        .unwrap();
        let mut expected = outline.clone();
        for [x, y] in outline {
            for cell in [[x - 1, y], [x + 1, y], [x, y - 1], [x, y + 1]] {
                if view.editor.document().unwrap().contains_cell(cell) {
                    expected.insert(cell);
                }
            }
        }
        assert_eq!(view.editor.agent_selection(), expected);
        assert_eq!(
            view.agent_view_state()["selection"]["cells"],
            json!(expected)
        );
        assert_eq!(view.editor.selected, None);
        assert_eq!(view.editor.tool, crate::editing::Tool::RegionMove);

        let square = vec![[0, 0], [24, 0], [24, 24], [0, 24]];
        view.agent_view_edit(&[
            Tool {
                tool: EditorTool::Region,
            },
            SelectionPolygon {
                action: Replace,
                vertices: square.clone(),
            },
            SelectionPolygon {
                action: Subtract,
                vertices: square.clone(),
            },
        ])
        .unwrap();
        assert!(view.editor.agent_selection().is_empty());
        view.agent_view_edit(&[
            SelectionPolygon {
                action: Add,
                vertices: square,
            },
            SelectionExpand {
                steps: 1,
                neighborhood: EdgeAndCorner,
            },
        ])
        .unwrap();
        let selected = view.editor.agent_selection();
        assert!(!selected.is_empty());
        assert!(
            selected
                .iter()
                .all(|&cell| view.editor.document().unwrap().contains_cell(cell))
        );
        assert!(!selected.contains(&[0, 0]));
        for key in [
            "region_options",
            "materials",
            "camera",
            "display",
            "terrain_options",
        ] {
            assert_eq!(view.agent_view_state()[key], initial[key]);
        }
        let document = view.editor.document().unwrap();
        assert_eq!(document.snapshot().bytes().unwrap(), bytes);
        assert_eq!(document.edit_revision(), revision);
        assert_eq!(document.history_token(false), history);
        assert_eq!(view.editor.dirty(), dirty);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn polygon_and_expansion_batches_reject_without_partial_presentation_effects() {
        use ra2_map_mcp::contracts::{
            SelectionAction::*, SelectionNeighborhood::*, SelectionTarget,
        };
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        view.agent_view_edit(&[SelectionCells {
            action: Replace,
            cells: vec![[20, 20]],
        }])
        .unwrap();
        let before = view.agent_view_state();
        for invalid in [
            SelectionPolygon {
                action: Replace,
                vertices: vec![[0, 0], [256, 0], [256, 256]],
            },
            SelectionPolygon {
                action: Add,
                vertices: vec![[20, 20], [21, 21], [22, 22]],
            },
            SelectionExpand {
                steps: 0,
                neighborhood: Edge,
            },
            SelectionExpand {
                steps: 33,
                neighborhood: EdgeAndCorner,
            },
        ] {
            assert!(
                view.agent_view_edit(&[
                    CameraPan {
                        delta_world: [10., 20.]
                    },
                    invalid
                ])
                .is_err()
            );
            assert_eq!(view.agent_view_state(), before);
        }
        assert!(
            view.agent_view_edit(&[
                SelectionClear {
                    target: SelectionTarget::Region
                },
                SelectionExpand {
                    steps: 1,
                    neighborhood: Edge
                },
            ])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        assert!(
            view.agent_view_edit(&[
                Tool {
                    tool: ra2_map_mcp::contracts::EditorTool::RegionMove,
                },
                SelectionPolygon {
                    action: Replace,
                    vertices: vec![[100, 100], [104, 100], [100, 104]],
                },
            ])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        // An existing workspace draft/dialog gate applies before planning geometry.
        view.workbench.management.open = true;
        let blocked = view.agent_view_state();
        assert_eq!(blocked["available"], false);
        assert!(
            view.agent_view_edit(&[SelectionExpand {
                steps: 1,
                neighborhood: Edge
            }])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), blocked);
        view.workbench.management.open = false;
        assert_eq!(view.agent_view_state(), before);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn selection_and_tool_batches_share_gui_prerequisites_are_atomic_and_preserve_history() {
        use ra2_map_mcp::contracts::{EditorTool, SelectionAction::*, SelectionTarget};
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let cells: Vec<_> = view
            .scene
            .as_ref()
            .unwrap()
            .cells
            .iter()
            .take(3)
            .map(|cell| [cell.rx, cell.ry])
            .collect();
        view.editor
            .edit_document(view.scene.as_ref().unwrap(), "waypoint", |document| {
                document.waypoint(200, cells[0])
            })
            .unwrap();
        let id = *view
            .editor
            .records()
            .iter()
            .find(|(_, record)| record.section == "Waypoints")
            .unwrap()
            .0;
        let bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let revision = view.editor.document().unwrap().edit_revision();
        let undo = view.editor.document().unwrap().history_token(false);
        let dirty = view.editor.dirty();
        view.agent_view_edit(&[
            SelectionObject {
                object_id: id.to_string(),
            },
            Tool {
                tool: EditorTool::Move,
            },
        ])
        .unwrap();
        let before = view.agent_view_state();
        assert!(
            view.agent_view_edit(&[SelectionCells {
                action: Replace,
                cells: vec![cells[0]]
            }])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        assert!(
            view.agent_view_edit(&[
                Tool {
                    tool: EditorTool::Select
                },
                SelectionClear {
                    target: SelectionTarget::All
                },
                SelectionObject {
                    object_id: u64::MAX.to_string()
                }
            ])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        view.agent_view_edit(&[
            Tool {
                tool: EditorTool::Region,
            },
            SelectionCells {
                action: Replace,
                cells: vec![cells[0], cells[0], cells[1]],
            },
            SelectionCells {
                action: Add,
                cells: vec![cells[2]],
            },
            SelectionCells {
                action: Subtract,
                cells: vec![cells[1]],
            },
        ])
        .unwrap();
        assert_eq!(
            view.editor.agent_selection(),
            std::collections::BTreeSet::from([cells[0], cells[2]])
        );
        assert_eq!(view.editor.selected, None);
        let before = view.agent_view_state();
        for operation in [
            Tool {
                tool: EditorTool::Paste,
            },
            SelectionCells {
                action: Add,
                cells: vec![[u16::MAX; 2]],
            },
            SelectionRect {
                action: Replace,
                min: [0; 2],
                max: [u16::MAX; 2],
            },
            SelectionRect {
                action: Replace,
                min: [10; 2],
                max: [0; 2],
            },
        ] {
            assert!(view.agent_view_edit(&[operation]).is_err());
            assert_eq!(view.agent_view_state(), before);
        }
        view.agent_view_edit(&[
            SelectionRect {
                action: Replace,
                min: [0; 2],
                max: [20; 2],
            },
            Tool {
                tool: EditorTool::RegionMove,
            },
        ])
        .unwrap();
        let expected = view
            .scene
            .as_ref()
            .unwrap()
            .cells
            .iter()
            .map(|c| [c.rx, c.ry])
            .filter(|cell| cell[0] <= 20 && cell[1] <= 20)
            .collect();
        assert_eq!(view.editor.agent_selection(), expected);
        view.agent_view_edit(&[Mode {
            mode: MapViewMode::Flat,
        }])
        .unwrap();
        let before = view.agent_view_state();
        assert!(
            view.agent_view_edit(&[Tool {
                tool: EditorTool::Region
            }])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        view.agent_view_edit(&[
            Mode {
                mode: MapViewMode::Isometric,
            },
            SelectionObject {
                object_id: id.to_string(),
            },
        ])
        .unwrap();
        let before = view.agent_view_state();
        assert!(
            view.agent_view_edit(&[Tool {
                tool: EditorTool::Clone
            }])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before);
        view.agent_view_edit(&[
            Tool {
                tool: EditorTool::Select,
            },
            SelectionClear {
                target: SelectionTarget::All,
            },
        ])
        .unwrap();
        assert!(view.editor.agent_selection().is_empty());
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            bytes
        );
        assert_eq!(view.editor.document().unwrap().edit_revision(), revision);
        assert_eq!(view.editor.document().unwrap().history_token(false), undo);
        assert_eq!(view.editor.dirty(), dirty);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn symmetry_configuration_preserves_both_offsets_and_rejects_invalid_batches_without_history() {
        use ra2_map_mcp::contracts::{SymmetryConfiguration, SymmetryMode};
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let initial = view.agent_view_state();
        let bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let configuration = SymmetryConfiguration {
            mode: SymmetryMode::Horizontal,
            horizontal_offset: -3,
            vertical_offset: 4,
        };
        view.agent_view_edit(&[Symmetry { configuration }]).unwrap();
        assert_eq!(view.agent_view_state()["symmetry"], json!(configuration));
        let configuration = SymmetryConfiguration {
            mode: SymmetryMode::Vertical,
            ..configuration
        };
        view.agent_view_edit(&[Symmetry { configuration }]).unwrap();
        assert_eq!(view.editor.symmetry_offset(view.scene.as_ref().unwrap()), 4);
        let state = view.agent_view_state();
        assert!(
            view.agent_view_edit(&[
                Symmetry {
                    configuration: SymmetryConfiguration {
                        mode: SymmetryMode::Off,
                        ..configuration
                    }
                },
                Symmetry {
                    configuration: SymmetryConfiguration {
                        horizontal_offset: 20,
                        ..configuration
                    }
                }
            ])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), state);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            bytes
        );
        assert_eq!(view.agent_view_state()["document"], initial["document"]);
        let configuration = SymmetryConfiguration {
            mode: SymmetryMode::Off,
            horizontal_offset: 0,
            vertical_offset: 0,
        };
        view.agent_view_edit(&[Symmetry { configuration }]).unwrap();
        assert_eq!(view.agent_view_state(), initial);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn view_batch_is_atomic_uses_current_elevation_and_preserves_history() {
        let (mut view, root) = crate::test_support::map_view();
        assert_eq!(view.agent_view_state()["unavailable_reason"], "no_map");
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        view.fit = false;
        let cell = view.scene.as_ref().unwrap().cells[0].clone();
        let at = [cell.rx, cell.ry];
        view.editor
            .edit_document(view.scene.as_ref().unwrap(), "elevate", |document| {
                let mut value = document.terrain(at).unwrap();
                value.level = 5;
                document.set(
                    crate::document::Target::Terrain(at),
                    Some(crate::document::Value::Terrain(value)),
                )
            })
            .unwrap();
        let document = view.editor.document().unwrap();
        let before = document.snapshot().bytes().unwrap();
        let revision = document.edit_revision();
        let undo = document.history_token(false);
        let dirty = view.editor.dirty();
        let initial = view.agent_view_state();
        assert!(
            view.agent_view_edit(&[
                Display {
                    option: MapDisplayOption::Objects,
                    enabled: false
                },
                CameraFocusCell {
                    cell: [u16::MAX; 2],
                    zoom: None
                },
            ])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), initial);
        view.agent_view_edit(&[
            Display {
                option: MapDisplayOption::Objects,
                enabled: false,
            },
            CameraFocusCell {
                cell: at,
                zoom: Some(2.),
            },
        ])
        .unwrap();
        let flat = ra2_map_scene::radar::cell_position(at);
        assert_eq!(view.center, flat - egui::vec2(0., 75.));
        assert!(!view.editor.layers[1]);
        view.agent_view_edit(&[
            Mode {
                mode: MapViewMode::Flat,
            },
            CameraFocusCell {
                cell: at,
                zoom: None,
            },
        ])
        .unwrap();
        assert!(view.editor.flat_view);
        assert!(!view.editor.framework);
        assert_eq!(view.center, flat);
        let anchor = view.center + egui::vec2(25., -10.);
        let offset = (anchor - view.center) * view.zoom;
        view.agent_view_edit(&[CameraZoom {
            zoom: 4.,
            anchor_world: Some([anchor.x, anchor.y]),
        }])
        .unwrap();
        assert!(((anchor - view.center) * view.zoom - offset).length() < 0.001);
        let before_invalid = view.agent_view_state();
        assert!(
            view.agent_view_edit(&[
                Mode {
                    mode: MapViewMode::Framework
                },
                CameraSet {
                    center_world: [f32::NAN, 0.],
                    zoom: 1.
                }
            ])
            .is_err()
        );
        assert_eq!(view.agent_view_state(), before_invalid);
        assert!(view.agent_view_edit(&[CameraFit]).is_err());
        view.workbench.canvas_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900., 600.),
        ));
        view.agent_view_edit(&[
            Mode {
                mode: MapViewMode::Framework,
            },
            CameraFit,
        ])
        .unwrap();
        let fitted = crate::camera::MapCamera::fit(
            view.scene.as_ref().unwrap().bounds,
            egui::vec2(900., 600.),
        );
        assert_eq!(view.center, fitted.center);
        assert_eq!(view.zoom, fitted.zoom);
        assert!(view.editor.framework);
        assert!(!view.editor.flat_view);
        let document = view.editor.document().unwrap();
        assert_eq!(document.snapshot().bytes().unwrap(), before);
        assert_eq!(document.edit_revision(), revision);
        assert_eq!(document.history_token(false), undo);
        assert_eq!(view.editor.dirty(), dirty);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}
