//! Deferred plateau gestures and cached, side-effect-free generation previews.
use super::*;
use crate::i18n::tr;
use ra2_map_scene::bridge_tools;
use ra2_map_scene::cliff_authoring::{self, CliffCut, CutSide, RampOptions};
use ra2_map_scene::cliff_tools::{self, PlateauPlan};
use ra2_map_scene::road_tools::{self, RoadStyle};
use ra2_map_scene::shore_tools;
use std::sync::Weak;
mod ramp;
mod road_route;
mod terrain_path;
pub use terrain_path::TerrainPathDraft;
pub(crate) use terrain_path::{PreparedTerrainPath, TerrainPathCompletion};

fn click_polyline(mode: TerrainMode) -> bool {
    matches!(
        mode,
        TerrainMode::CliffPolyline | TerrainMode::WaterPolyline | TerrainMode::RoadPolyline
    )
}

fn clipped_rectangle(doc: &MapDocument, start: Cell, end: Cell) -> BTreeSet<Cell> {
    let mut cells = cliff_tools::rectangle(start, end);
    cells.retain(|&at| doc.contains_cell(at));
    cells
}

fn plans_both_sides(mode: TerrainMode) -> bool {
    matches!(
        mode,
        TerrainMode::Water
            | TerrainMode::WaterOutline
            | TerrainMode::WaterPolyline
            | TerrainMode::LandFill
            | TerrainMode::ShoreRepair
            | TerrainMode::Bridge
            | TerrainMode::Road
            | TerrainMode::RoadCut
            | TerrainMode::RoadPolyline
            | TerrainMode::Plateau
            | TerrainMode::RampEntrance
            | TerrainMode::CliffOutline
    )
}

fn closed_high_cliff(mode: TerrainMode, path: &[Cell], high_left: bool) -> bool {
    mode == TerrainMode::CliffPolyline
        && path.first() == path.last()
        && !cliff_authoring::polyline_is_pit(path, high_left)
}

#[derive(Default)]
pub(super) struct PlateauEdit {
    gesture: Option<Gesture>,
    committed_patch: Option<CommittedPatch>,
    preview: Option<Preview>,
    draw_order: PreviewDrawOrder,
    road_draft: road_route::Draft,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PlateauCutMethod {
    #[default]
    Rectangle,
    TwoPoint,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct CutOptions {
    pub(super) side: CutSide,
    pub(super) target: Option<u8>,
}

impl CutOptions {
    fn height(self, base: u8) -> u8 {
        self.target.unwrap_or(base).clamp(base, base + 3)
    }
}

// Keep the committed terrain visible until the asynchronous scene refresh.
struct CommittedPatch {
    plan: Arc<PlateauPlan>,
    document: u64,
    revision: u64,
    previous_scene: Weak<ra2_map_scene::visual::VisualScene>,
}

struct CutDraft {
    selection: Option<CliffCut>,
    probe: Option<(Cell, std::result::Result<(), String>)>,
    probe_language: crate::i18n::Language,
    document: u64,
    revision: u64,
    palette: Weak<ra2_map_assets::catalog::TerrainPalette>,
}

impl CutDraft {
    fn is_current(&self, doc: &MapDocument, scene: &MapScene) -> bool {
        self.document == doc.id
            && self.revision == doc.edit_revision()
            && self.palette.as_ptr() == Arc::as_ptr(&scene.palette)
    }

    fn resolve(
        &mut self,
        doc: &MapDocument,
        scene: &MapScene,
        start: Cell,
        end: Cell,
    ) -> std::result::Result<&CliffCut, String> {
        let language = crate::i18n::selected_language();
        if self.probe_language != language || self.probe.as_ref().is_none_or(|(at, _)| *at != end) {
            let result = (|| -> Result<()> {
                let wall = CliffCut::first_wall(doc, scene, start, end)?;
                if self
                    .selection
                    .as_ref()
                    .is_none_or(|cut| !cut.contains_wall(wall))
                {
                    self.selection = Some(CliffCut::select(doc, scene, wall)?);
                }
                Ok(())
            })();
            self.probe = Some((end, result.map_err(|e| e.to_string())));
            self.probe_language = language;
        }
        self.probe.as_ref().unwrap().1.clone()?;
        Ok(self.selection.as_ref().unwrap())
    }

    fn base(&self) -> Option<u8> {
        self.probe.as_ref()?.1.as_ref().ok()?;
        self.selection.as_ref().map(CliffCut::base)
    }
}

// Once the segment reaches a wall, moving farther along the same ray keeps
// the first wall and the infinite cut line unchanged.
fn cut_ray(start: Cell, end: Cell) -> [i32; 2] {
    let [dx, dy] = [0, 1].map(|axis| i32::from(end[axis]) - i32::from(start[axis]));
    let (mut a, mut b) = (dx.abs(), dy.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    [dx / a.max(1), dy / a.max(1)]
}

struct Gesture {
    interaction_id: String,
    path_change_id: String,
    path_configuration: Option<ra2_map_mcp::contracts::TerrainPathConfiguration>,
    mode: TerrainMode,
    symmetry: (SymmetryMode, i16),
    start: Cell,
    path: Vec<Cell>,
    base: u8,
    cut_base: Option<u8>,
    ramp: Option<RampOptions>,
    high_left: bool,
    bridge: ra2_map_scene::bridge_tools::BridgeKind,
    bridge_repair_huts: bool,
    bridge_layers: bool,
    road: RoadStyle,
    shift: bool,
    road_leg_pressed: bool,
    repair_brush: Option<RepairBrush>,
    cut: Option<CutDraft>,
}

struct RepairBrush {
    width: u16,
    last: Option<Cell>,
    cells: BTreeSet<Cell>,
}

impl RepairBrush {
    fn footprint(doc: &MapDocument, at: Cell, width: u16) -> impl Iterator<Item = Cell> + '_ {
        let low = at.map(|v| v.saturating_sub(width / 2));
        let high = at.map(|v| v.saturating_add((width - 1) / 2));
        (low[0]..=high[0])
            .flat_map(move |x| (low[1]..=high[1]).map(move |y| [x, y]))
            .filter(|&cell| doc.check_cell(cell).is_ok())
    }

    fn sample(&mut self, doc: &MapDocument, at: Option<Cell>) -> bool {
        let last = std::mem::replace(&mut self.last, at);
        let Some(at) = at.filter(|at| Some(*at) != last) else {
            return false;
        };
        let before = self.cells.len();
        for center in cell_line(last.unwrap_or(at), at) {
            self.cells.extend(Self::footprint(doc, center, self.width));
        }
        self.cells.len() != before
    }
}

impl Gesture {
    fn expand_shore_selection(
        (symmetry, axis): (SymmetryMode, i16),
        doc: &MapDocument,
        scene: &MapScene,
        mut selection: BTreeSet<Cell>,
    ) -> Result<BTreeSet<Cell>> {
        if symmetry != SymmetryMode::Off {
            // Mirror the wet/dry input, not the fitted directional TMPs.
            let mirrored = selection
                .iter()
                .map(|&at| {
                    Editor::mirror_cell(scene, at, symmetry, axis)
                        .filter(|&at| doc.contains_cell(at))
                        .context(tr!(terrain.water_shoreline_selection_cannot_fully))
                })
                .collect::<Result<Vec<_>>>()?;
            selection.extend(mirrored);
        }
        Ok(selection)
    }

    fn road_endpoint(&self, at: Cell) -> Cell {
        if self.shift {
            road_tools::axis_endpoint(*self.path.last().unwrap(), at)
        } else {
            at
        }
    }
}
#[derive(PartialEq)]
struct Key {
    language: crate::i18n::Language,
    document: u64,
    palette: usize,
    state: u64,
    mode: TerrainMode,
    path: Vec<Cell>,
    base: u8,
    cut_base: Option<u8>,
    ramp: Option<RampOptions>,
    high_left: bool,
    bridge: ra2_map_scene::bridge_tools::BridgeKind,
    bridge_repair_huts: bool,
    bridge_layers: bool,
    road: RoadStyle,
    road_axis_lock: bool,
    cut: Option<(CutOptions, [i32; 2])>,
}
struct Preview {
    key: Key,
    result: std::result::Result<Arc<PlateauPlan>, String>,
    layered_patch: Option<Arc<PlateauPlan>>,
    bridge_draft: Option<Arc<PlateauPlan>>,
    bridge_levels: BTreeMap<Cell, u8>,
    bridge_repair_huts: Vec<Record>,
    layer_plan: Option<bridge_tools::LayerPlan>,
}
#[derive(Default)]
struct PreviewDrawOrder {
    plan: Weak<PlateauPlan>,
    edits: Vec<(Cell, crate::document::TerrainValue)>,
}

impl PreviewDrawOrder {
    fn edits(&mut self, plan: &Arc<PlateauPlan>) -> &[(Cell, crate::document::TerrainValue)] {
        if self.plan.as_ptr() != Arc::as_ptr(plan) {
            self.plan = Arc::downgrade(plan);
            self.edits.clear();
            self.edits
                .extend(plan.edits.iter().map(|(&at, &v)| (at, v)));
            self.edits
                .sort_unstable_by_key(|(at, _)| (u32::from(at[0]) + u32::from(at[1]), at[0]));
        }
        &self.edits
    }
}

impl PlateauEdit {
    pub(super) fn interaction_summary(&self) -> Option<serde_json::Value> {
        let g = self.gesture.as_ref()?;
        Some(
            serde_json::json!({"id":g.interaction_id,"mode":Editor::terrain_mode_identity(g.mode),
            "points":g.path.len(),"content_id":super::gesture::interaction_cells(g.path.iter().copied()),
            "start":g.start,"base":g.base,"cut_base":g.cut_base,
            "cut_probe":g.cut.as_ref().and_then(|cut|cut.probe.as_ref().map(|(at,_)|*at)),
            "repair_cells":g.repair_brush.as_ref().map(|brush|super::gesture::interaction_cells(brush.cells.iter().copied()))}),
        )
    }
    pub(super) fn invalidate_preview(&mut self) {
        self.preview = None;
    }
    pub fn active(&self) -> bool {
        self.gesture.is_some()
    }

    pub fn cancel(&mut self) {
        *self = Self {
            committed_patch: self.committed_patch.take(),
            ..Self::default()
        };
    }

    // Rapid strokes can share an old visual scene. Keep earlier edits visible
    // without adding them to the new stroke's transaction or footprint.
    fn terrain_patch(
        &mut self,
        doc: &MapDocument,
        scene: &MapScene,
        active: Option<Arc<PlateauPlan>>,
    ) -> Option<Arc<PlateauPlan>> {
        let Some(previous) = &self.committed_patch else {
            return active;
        };
        if doc.id != previous.document
            || doc.edit_revision() != previous.revision
            || previous.previous_scene.as_ptr() != Arc::as_ptr(&scene.visual)
        {
            self.committed_patch = None;
            return active;
        }
        let Some(plan) = active else {
            return Some(previous.plan.clone());
        };
        let patch = self.preview.as_mut()?.layered_patch.get_or_insert_with(|| {
            let mut edits = previous.plan.edits.clone();
            edits.extend(&plan.edits);
            Arc::new(PlateauPlan {
                edits,
                overlays: BTreeMap::new(),
                cliffs: Vec::new(),
                interior: BTreeSet::new(),
                base: plan.base,
            })
        });
        Some(patch.clone())
    }
    pub(super) fn road_draft_end(&self) -> Option<Cell> {
        let g = self.gesture.as_ref()?;
        (g.mode == TerrainMode::RoadPolyline).then(|| *g.path.last().unwrap())
    }

    fn displayed_plan(
        &self,
        result: std::result::Result<Arc<PlateauPlan>, String>,
    ) -> Option<Arc<PlateauPlan>> {
        result.ok().or_else(|| {
            if self.road_draft_end().is_some() {
                self.road_draft.last_valid_plan()
            } else {
                self.preview.as_ref()?.bridge_draft.clone()
            }
        })
    }

    fn generate(
        &mut self,
        doc: &MapDocument,
        scene: &MapScene,
        at: Cell,
        cut: CutOptions,
    ) -> std::result::Result<Arc<PlateauPlan>, String> {
        let g = self
            .gesture
            .as_mut()
            .ok_or(tr!(terrain.press_drag_draw_plateau))?;
        let (symmetry, offset) = g.symmetry;
        let mirror = |at| {
            Editor::mirror_cell(scene, at, symmetry, offset)
                .filter(|&at| doc.contains_cell(at))
                .context(tr!(terrain.route_cannot_fully_mirrored_across_symmetry))
        };
        let mirror =
            (symmetry != SymmetryMode::Off).then_some(&mirror as &dyn Fn(Cell) -> Result<Cell>);
        if g.mode == TerrainMode::RoadPolyline {
            return self.road_draft.generate(
                doc,
                scene,
                &g.path,
                g.road_endpoint(at),
                g.road,
                mirror,
            );
        }
        let palette = Arc::as_ptr(&scene.palette) as usize;
        let ramp = g.ramp_options();
        let selection = if let Some(draft) = &mut g.cut {
            if !draft.is_current(doc, scene) {
                return Err(tr!(terrain.map_terrain_assets_changed_cancel_pick).into());
            }
            Some(draft.resolve(doc, scene, g.start, at)?)
        } else {
            None
        };
        let cut_key = selection.map(|selection| {
            (
                CutOptions {
                    target: Some(cut.height(selection.base())),
                    ..cut
                },
                cut_ray(g.start, at),
            )
        });
        let path = if cut_key.is_some() {
            Vec::new()
        } else {
            match g.mode {
                TerrainMode::CliffOutline
                | TerrainMode::CliffPolyline
                | TerrainMode::WaterOutline => {
                    let mut path = g.path.clone();
                    if path.last() != Some(&at) {
                        path.push(at);
                    }
                    path
                }
                // Water previews show the exact closure Enter will commit. Hover
                // only draws a guide for the next edge until that point is clicked.
                TerrainMode::WaterPolyline
                | TerrainMode::ShoreRepair
                | TerrainMode::CliffRepair => g.path.clone(),
                TerrainMode::HeightFill => vec![g.start, g.start],
                _ => vec![g.start, at],
            }
        };
        let key = Key {
            language: crate::i18n::selected_language(),
            document: doc.id,
            palette,
            state: doc.edit_revision(),
            mode: g.mode,
            path,
            base: g.base,
            cut_base: g.cut_base,
            ramp,
            high_left: g.high_left,
            bridge: g.bridge,
            bridge_repair_huts: g.bridge_repair_huts,
            bridge_layers: g.bridge_layers,
            road: g.road,
            road_axis_lock: matches!(g.mode, TerrainMode::Road | TerrainMode::RoadCut) && g.shift,
            cut: cut_key,
        };
        if self.preview.as_ref().is_none_or(|p| p.key != key) {
            let expand_shore =
                |cells| Gesture::expand_shore_selection((symmetry, offset), doc, scene, cells);
            let mut bridge_levels = BTreeMap::new();
            let mut layer_plan = None;
            let mut result = (|| -> Result<Arc<PlateauPlan>> {
                if let (Some(selection), Some((options, _))) = (selection, key.cut) {
                    return Ok(Arc::new(selection.plan_line(
                        doc,
                        scene,
                        [g.start, at],
                        options.side,
                        options.target,
                    )?));
                }
                if key.mode == TerrainMode::CliffPolyline {
                    return Ok(Arc::new(cliff_authoring::polyline(
                        doc,
                        scene,
                        &key.path,
                        key.base,
                        key.high_left,
                    )?));
                }
                if key.mode == TerrainMode::CliffHeightRepair {
                    return Ok(Arc::new(ra2_map_scene::height_tools::repair(
                        doc,
                        scene,
                        &clipped_rectangle(doc, g.start, at),
                        g.base,
                    )?));
                }
                if key.mode == TerrainMode::HeightFill {
                    return Ok(Arc::new(ra2_map_scene::height_tools::fill(
                        doc, scene, g.start, g.base,
                    )?));
                }
                if matches!(key.mode, TerrainMode::Road | TerrainMode::RoadCut) {
                    return Ok(Arc::new(road_tools::plan_segment_with_mirror(
                        doc,
                        scene,
                        g.start,
                        at,
                        key.road,
                        key.mode == TerrainMode::RoadCut,
                        key.road_axis_lock,
                        mirror,
                    )?));
                }
                if let Some(brush) = &g.repair_brush {
                    if key.mode == TerrainMode::CliffRepair {
                        let plan = cliff_authoring::repair(doc, scene, &brush.cells)?;
                        anyhow::ensure!(
                            !plan.edits.is_empty(),
                            tr!(terrain.no_repairable_connection_found_brush_over)
                        );
                        return Ok(Arc::new(plan));
                    }
                    let cells = expand_shore(brush.cells.clone())?;
                    return Ok(Arc::new(shore_tools::plan(doc, scene, cells, None)?));
                }
                if key.mode.joining() {
                    if matches!(
                        key.mode,
                        TerrainMode::WaterPolyline | TerrainMode::WaterOutline
                    ) {
                        let selection = if key.mode == TerrainMode::WaterPolyline {
                            shore_tools::polyline_selection(doc, &key.path)?
                        } else {
                            shore_tools::outline_selection(doc, &key.path)?
                        };
                        return Ok(Arc::new(shore_tools::fit_outline(
                            doc,
                            scene,
                            selection,
                            expand_shore,
                        )?));
                    }
                    let cells = clipped_rectangle(doc, g.start, at);
                    if key.mode == TerrainMode::CoastalCliff {
                        return Ok(Arc::new(ra2_map_scene::coastal_cliffs::plan(
                            doc, scene, cells,
                        )?));
                    }
                    let paint = match key.mode {
                        TerrainMode::Water => Some(true),
                        TerrainMode::LandFill => Some(false),
                        _ => unreachable!("joining mode handled above"),
                    };
                    return Ok(Arc::new(shore_tools::plan(
                        doc,
                        scene,
                        expand_shore(cells)?,
                        paint,
                    )?));
                }
                if key.mode == TerrainMode::Bridge {
                    doc.check_cell(at)?;
                    let plan = if key.bridge_layers {
                        let (preview, transaction) = bridge_tools::plan_layers(
                            doc,
                            scene,
                            g.start,
                            at,
                            key.bridge,
                            key.bridge_repair_huts,
                            mirror,
                        )?;
                        bridge_levels = preview.reflected_levels;
                        layer_plan = Some(transaction);
                        preview.plan
                    } else if let Some(mirror) = mirror {
                        let mirrored = bridge_tools::plan_mirrored(
                            doc, scene, g.start, at, key.bridge, mirror,
                        )?;
                        bridge_levels = mirrored.reflected_levels;
                        mirrored.plan
                    } else {
                        bridge_tools::plan(doc, scene, g.start, at, key.bridge)?
                    };
                    return Ok(Arc::new(plan));
                }
                if key.mode == TerrainMode::RampEntrance {
                    doc.check_cell(at)?;
                    let plan =
                        Editor::fit_ramp([g.start, at], mirror, |start, end| match key.ramp {
                            Some(options) => {
                                cliff_authoring::graded_ramp(doc, scene, start, end, options)
                            }
                            None => cliff_authoring::ramp(doc, scene, start, end, key.base),
                        })?;
                    return Ok(Arc::new(plan));
                }
                if key.mode == TerrainMode::PlateauCut {
                    return Ok(Arc::new(cliff_authoring::rectangle_cut(
                        doc,
                        scene,
                        g.start,
                        clipped_rectangle(doc, g.start, at),
                        key.cut_base,
                    )?));
                }
                let cells = if key.mode != TerrainMode::CliffOutline {
                    cliff_tools::rectangle(g.start, at)
                } else {
                    cliff_tools::enclose(&key.path)?
                };
                Ok(Arc::new(cliff_authoring::reshape(
                    doc, scene, cells, g.base, false,
                )?))
            })()
            .and_then(|plan| {
                if symmetry == SymmetryMode::Off
                    || !(matches!(key.mode, TerrainMode::Plateau | TerrainMode::CliffOutline)
                        || closed_high_cliff(key.mode, &key.path, key.high_left))
                {
                    return Ok(plan);
                }
                // Compile the combined contour before displaying or committing
                // it. In particular, never write the source half if the two
                // sets of cliff templates collide near the shifted axis.
                let mut interior = plan.interior.clone();
                interior.extend(
                    plan.interior
                        .iter()
                        .filter_map(|&at| Editor::mirror_cell(scene, at, symmetry, offset)),
                );
                cliff_authoring::reshape(doc, scene, interior, plan.base, false)
                    .map(Arc::new)
                    .context(tr!(terrain.mirrored_cliffs_could_not_fully_closed))
            })
            .map_err(|e| format!("{e:#}"));
            let huts_result = if let Some(transaction) = &layer_plan {
                Some(Ok(transaction.huts.clone()))
            } else if key.mode == TerrainMode::Bridge
                && key.bridge_repair_huts
                && !key.bridge_layers
            {
                result.as_ref().ok().map(|plan| {
                    (|| -> Result<Vec<Record>> {
                        let mut huts =
                            bridge_tools::repair_hut_records(doc, scene, g.start, at, key.bridge)?;
                        if let Some(mirror) = mirror {
                            huts.extend(bridge_tools::repair_hut_records(
                                doc,
                                scene,
                                mirror(g.start)?,
                                mirror(at)?,
                                key.bridge,
                            )?);
                        }
                        let mut unique = BTreeSet::new();
                        huts.retain(|record| record.cell().is_some_and(|at| unique.insert(at)));
                        ra2_map_scene::placement::validate(
                            doc,
                            scene,
                            &huts,
                            &BTreeSet::new(),
                            false,
                            &plan.edits,
                        )?;
                        Ok(huts)
                    })()
                })
            } else {
                None
            };
            if let Some(Err(error)) = &huts_result {
                result = Err(format!("{error:#}"));
            }
            let bridge_repair_huts = huts_result.and_then(Result::ok).unwrap_or_default();
            let bridge_draft = if result.is_err()
                && key.mode == TerrainMode::Bridge
                && !key.bridge.high()
                && doc.contains_cell(at)
            {
                let draft = if let Some(mirror) = mirror {
                    bridge_tools::preview_low_mirrored(doc, scene, g.start, at, key.bridge, mirror)
                        .map(|mirrored| {
                            bridge_levels = mirrored.reflected_levels;
                            mirrored.plan
                        })
                } else {
                    bridge_tools::preview_low(doc, scene, g.start, at, key.bridge)
                };
                draft.ok().map(Arc::new)
            } else {
                None
            };
            self.preview = Some(Preview {
                key,
                result,
                layered_patch: None,
                bridge_draft,
                bridge_levels,
                bridge_repair_huts,
                layer_plan,
            });
        }
        self.preview.as_ref().unwrap().result.clone()
    }
}
impl Editor {
    pub(super) fn two_point_cut_selected(&self) -> bool {
        self.terrain_mode == TerrainMode::PlateauCut
            && self.plateau_cut_method == PlateauCutMethod::TwoPoint
    }

    pub fn rectangular_plateau_cut_selected(&self) -> bool {
        self.tool == Tool::Terrain
            && self.terrain_mode == TerrainMode::PlateauCut
            && self.plateau_cut_method == PlateauCutMethod::Rectangle
    }

    pub(crate) fn has_polyline_draft(&self) -> bool {
        self.gesture
            .plateau
            .gesture
            .as_ref()
            .is_some_and(|g| click_polyline(g.mode))
    }

    pub fn cliff_polyline_selected(&self) -> bool {
        self.tool == Tool::Terrain && self.terrain_mode == TerrainMode::CliffPolyline
    }

    pub fn tracks_projected_hover(&self) -> bool {
        self.gesture
            .plateau
            .gesture
            .as_ref()
            .is_some_and(|g| g.cut.is_some() || click_polyline(g.mode))
    }

    pub(super) fn polyline_shortcuts(&mut self, ctx: &egui::Context, scene: &MapScene) {
        if !self.has_polyline_draft() {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
            self.finish_plateau(scene);
        } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)) {
            let g = self.gesture.plateau.gesture.as_mut().unwrap();
            if g.path.len() > 1 {
                g.path.pop();
                g.path_change_id = ra2_map_mcp::identity("terrain-path-change");
                self.gesture.plateau.preview = None;
                self.gesture.plateau.road_draft.truncate(g.path.len());
            } else {
                self.cancel_active(scene);
            }
        }
    }

    fn finish_plateau(&mut self, scene: &MapScene) {
        let Some(g) = self.gesture.plateau.gesture.as_ref() else {
            return;
        };
        let last = *g.path.last().unwrap();
        let mode = g.mode;
        let two_point_cut = g.cut.is_some();
        let two_point_ramp = g.ramp.is_some();
        let closed_cliff_polyline = closed_high_cliff(mode, &g.path, g.high_left);
        let result = self.gesture.plateau.generate(
            self.session.document.as_ref().unwrap(),
            scene,
            last,
            self.cliff_cut,
        );
        let layer_plan = self
            .gesture
            .plateau
            .preview
            .as_ref()
            .and_then(|p| p.layer_plan.clone());
        let bridge_repair_huts = if mode == TerrainMode::Bridge {
            self.gesture
                .plateau
                .preview
                .as_ref()
                .map(|preview| preview.bridge_repair_huts.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // Invalid clicks leave the existing draft available for correction.
        if (click_polyline(mode) || two_point_cut)
            && let Err(ref e) = result
        {
            if two_point_cut {
                self.gesture
                    .plateau
                    .gesture
                    .as_mut()
                    .unwrap()
                    .path
                    .truncate(1);
            }
            self.status = crate::i18n::text(e).to_owned();
            return;
        }
        let patch = if matches!(mode, TerrainMode::PlateauCut | TerrainMode::RampEntrance) {
            self.gesture.plateau.terrain_patch(
                self.session.document.as_ref().unwrap(),
                scene,
                result.as_ref().ok().cloned(),
            )
        } else {
            None
        };
        self.gesture.plateau.cancel();

        match result {
            Ok(plan) => {
                let hut_count = bridge_repair_huts.len();
                let doc = self.session.document.as_mut().unwrap();
                let applied = doc.atomic(|doc| {
                    if let Some(transaction) = layer_plan {
                        return transaction.apply(doc, &plan);
                    }
                    let cells = plan.apply(doc)?;
                    if !bridge_repair_huts.is_empty() {
                        doc.insert_records(bridge_repair_huts)?;
                    }
                    Ok(cells)
                });
                match applied {
                    Ok(cells) => {
                        if plans_both_sides(mode) || closed_cliff_polyline {
                            // The preview and final plan already include both sides.
                            // Do not re-mirror the fitted subtiles or bridge overlays.
                            self.gesture.pending_symmetry = None;
                        }
                        self.gesture.feedback = cells.into_iter().collect();
                        let action = if two_point_ramp {
                            crate::i18n::source!(terrain.ramp_two_point)
                        } else {
                            mode.name()
                        };
                        self.commit(scene, action);
                        if let Some(patch) = patch {
                            let doc = self.session.document.as_ref().unwrap();
                            self.gesture.plateau.committed_patch = Some(CommittedPatch {
                                plan: patch,
                                document: doc.id,
                                revision: doc.edit_revision(),
                                previous_scene: Arc::downgrade(&scene.visual),
                            });
                        }
                        self.status = if mode == TerrainMode::RampEntrance {
                            tr!(
                                terrain.ramp_complete,
                                name = crate::i18n::text(action),
                                count = self.gesture.feedback.len()
                            )
                        } else {
                            tr!(
                                terrain.cells_terrain_templates_deck_cells,
                                arg0 = crate::i18n::text(action),
                                arg1 = self.gesture.feedback.len(),
                                arg2 = plan.cliffs.len(),
                                arg3 = plan.overlays.len()
                            )
                        };
                        if hut_count > 0 {
                            self.status = format!(
                                "{} · {}",
                                self.status,
                                tr!(terrain.added_repair_huts, arg0 = hut_count)
                            );
                        }
                    }
                    Err(e) => self.abort_stroke(scene, e),
                }
            }
            Err(e) => self.abort_stroke(scene, anyhow::anyhow!(e)),
        }
    }

    pub fn plateau_preview_plan(&mut self, scene: &MapScene, at: Cell) -> Result<Arc<PlateauPlan>> {
        self.gesture
            .plateau
            .generate(
                self.session
                    .document
                    .as_ref()
                    .context(tr!(common.no_map_document))?,
                scene,
                at,
                self.cliff_cut,
            )
            .map_err(anyhow::Error::msg)
    }

    /// Cuts and ramps can lower terrain behind a visible cliff face.
    /// Preview those edits in the terrain pass to hide the old cliff.
    pub fn cut_terrain_preview(
        &mut self,
        scene: &MapScene,
        at: Option<Cell>,
    ) -> Option<Arc<PlateauPlan>> {
        let active = if let Some(gesture) = &self.gesture.plateau.gesture {
            if !matches!(
                gesture.mode,
                TerrainMode::PlateauCut | TerrainMode::RampEntrance
            ) {
                return None;
            }
            at.filter(|&cell| {
                (gesture.cut.is_none() && gesture.ramp.is_none()) || cell != gesture.start
            })
            .and_then(|at| self.plateau_preview_plan(scene, at).ok())
        } else {
            None
        };
        self.gesture
            .plateau
            .terrain_patch(self.session.document.as_ref()?, scene, active)
    }

    pub(super) fn plateau_pointer(
        &mut self,
        scene: &MapScene,
        at: Option<Cell>,
        press: bool,
        down: bool,
        release: bool,
    ) -> bool {
        if self.gesture.plateau.gesture.is_none()
            && !(self.tool == Tool::Terrain && self.terrain_mode.planned())
        {
            return false;
        }
        if let Some(g) = self.gesture.plateau.gesture.as_mut()
            && g.cut.is_some()
        {
            if press && let Some(at) = at {
                g.path.push(at);
                self.finish_plateau(scene);
            }
            return true;
        }
        if let Some(g) = self.gesture.plateau.gesture.as_mut()
            && click_polyline(g.mode)
        {
            if g.mode == TerrainMode::RoadPolyline {
                g.shift = self.gesture.brush_shift;
                if press && at.is_some() {
                    g.road_leg_pressed = true;
                }
                if (release || !down)
                    && std::mem::take(&mut g.road_leg_pressed)
                    && let Some(at) = at.map(|at| g.road_endpoint(at))
                    && g.path.last() != Some(&at)
                {
                    g.path.push(at);
                    g.path_change_id = ra2_map_mcp::identity("terrain-path-change");
                }
                return true;
            }
            if press && let Some(at) = at {
                if g.mode == TerrainMode::WaterPolyline && at == g.start {
                    // The planner already closes the path. Keep the stored
                    // vertices editable if the attempted closure is invalid.
                    if g.path.len() > 1 {
                        self.finish_plateau(scene);
                    }
                } else if g.path.last() != Some(&at) {
                    g.path.push(at);
                    g.path_change_id = ra2_map_mcp::identity("terrain-path-change");
                    if at == g.start && g.path.len() >= 4 {
                        self.finish_plateau(scene);
                    }
                }
            }
            return true;
        }
        if press && let Some(at) = at {
            let Some(doc) = self.session.document.as_ref() else {
                return true;
            };
            let two_point_cut = self.two_point_cut_selected();
            let ramp = self.two_point_ramp_selected().then_some(RampOptions {
                width: self.ramp.width,
                start_level: self.ramp.start_level,
                end_level: self.ramp.end_level,
                steep: self.ramp.steep,
            });
            let cut = if two_point_cut {
                if let Err(error) = doc.check_cell(at) {
                    self.status = crate::i18n::text(&error.to_string()).into();
                    return true;
                }
                self.status = tr!(terrain.move_pointer_so_line_crosses_cliff).into();
                Some(CutDraft {
                    selection: None,
                    probe: None,
                    probe_language: crate::i18n::selected_language(),
                    document: doc.id,
                    revision: doc.edit_revision(),
                    palette: Arc::downgrade(&scene.palette),
                })
            } else {
                None
            };
            self.gesture.plateau.cancel();
            self.gesture.feedback.clear();

            self.gesture.plateau.gesture = Some(Gesture {
                interaction_id: ra2_map_mcp::identity("interaction"),
                path_change_id: ra2_map_mcp::identity("terrain-path-change"),
                path_configuration: click_polyline(self.terrain_mode)
                    .then(|| terrain_path::gui_configuration(self, scene)),
                mode: self.terrain_mode,
                symmetry: (self.symmetry, self.symmetry_offset(scene)),
                base: if let Some(options) = ramp {
                    options
                        .start_level
                        .unwrap_or_else(|| terrain_tools::value(doc, scene, at).level)
                } else if two_point_cut {
                    terrain_tools::value(doc, scene, at).level
                } else {
                    self.plateau_base_for_click(doc, scene, at)
                },
                // Keep the explicit tier separate from automatic picking and
                // freeze it with the other settings for this gesture.
                cut_base: self
                    .template_level
                    .filter(|_| self.terrain_mode == TerrainMode::PlateauCut),
                cut,
                ramp,
                start: at,
                path: vec![at],
                high_left: self.cliff_high_left,
                bridge: self.bridge_kind,
                bridge_repair_huts: self.bridge_repair_huts,
                bridge_layers: self.bridge_layers && self.bridge_kind.high(),
                road: self.road_style,
                shift: self.gesture.brush_shift,
                repair_brush: matches!(
                    self.terrain_mode,
                    TerrainMode::ShoreRepair | TerrainMode::CliffRepair
                )
                .then(|| RepairBrush {
                    width: if self.terrain_mode == TerrainMode::CliffRepair {
                        self.cliff_brush_width
                    } else {
                        self.shore_brush_width
                    },
                    last: None,
                    cells: BTreeSet::new(),
                }),
                // The first click sets the start. Only a press still held
                // after this frame can also drag out the first leg.
                road_leg_pressed: self.terrain_mode == TerrainMode::RoadPolyline
                    && down
                    && !release,
            });
            if click_polyline(self.terrain_mode) || two_point_cut {
                return true;
            }
        }
        if let Some(g) = self.gesture.plateau.gesture.as_mut() {
            if g.mode == TerrainMode::Road || g.ramp.is_some() {
                g.shift = self.gesture.brush_shift;
            }
            if let Some(brush) = &mut g.repair_brush {
                if (down || press || release)
                    && brush.sample(self.session.document.as_ref().unwrap(), at)
                {
                    self.gesture.plateau.preview = None;
                }
            } else if (down || press || release)
                && let Some(at) = at
                && g.path.last() != Some(&at)
            {
                g.path.push(at);
            }
            if release || !down {
                self.finish_plateau(scene);
            }
        }
        true
    }

    pub fn cliff_polyline_reference_level(&self, scene: &MapScene, at: Cell) -> u8 {
        let Some(doc) = &self.session.document else {
            return scene.source.header.level as u8;
        };
        terrain_path::reference_level(doc, scene, at)
    }

    fn plateau_base_for_click(&self, doc: &MapDocument, scene: &MapScene, at: Cell) -> u8 {
        match self.terrain_mode {
            TerrainMode::HeightFill => self.flatten_level,
            TerrainMode::CliffHeightRepair => self.cliff_repair_base,
            TerrainMode::CliffRepair => terrain_tools::value(doc, scene, at).level,
            mode => self.template_level.unwrap_or_else(|| {
                if mode == TerrainMode::CliffPolyline {
                    self.cliff_polyline_reference_level(scene, at)
                } else if mode.joining() {
                    terrain_tools::value(doc, scene, at).level
                } else if mode == TerrainMode::Bridge {
                    terrain_tools::value(doc, scene, at)
                        .level
                        .saturating_sub(if self.bridge_kind.high() { 4 } else { 0 })
                } else {
                    cliff_authoring::infer_base(doc, scene, at)
                }
            }),
        }
    }

    pub(super) fn plateau_preview(
        &mut self,
        painter: &egui::Painter,
        scene: &MapScene,
        labels: &mut MarkerLabels,
        camera: &crate::camera::MapCamera,
        at: Cell,
        replaces_terrain: bool,
    ) {
        let rect = labels.viewport;
        let Some(doc) = self.session.document.as_ref() else {
            return;
        };
        let world = camera.world_rect(rect);
        let cell_center = |at: Cell, level: u8| {
            let (x, y) = vera20k_core::map::terrain::iso_to_screen(
                at[0],
                at[1],
                if self.flat_view { 0 } else { level },
            );
            rect.min + (egui::pos2(x + 30., y + 15.) - world.min) * camera.zoom
        };
        let cell_points = |at: Cell, level: u8| {
            let center = cell_center(at, level);
            rect.expand(60. * camera.zoom).contains(center).then(|| {
                let points = [[0., -15.], [30., 0.], [0., 15.], [-30., 0.]]
                    .map(|[x, y]| center + egui::vec2(x, y) * camera.zoom);
                (center, points)
            })
        };
        let brush_guide = |cell, color: Color32| {
            let level = terrain_tools::value(doc, scene, cell).level;
            if let Some((_, points)) = cell_points(cell, level) {
                painter.add(egui::Shape::convex_polygon(
                    points.to_vec(),
                    color.gamma_multiply(0.08),
                    egui::Stroke::new(1., color.gamma_multiply(0.6)),
                ));
            }
        };
        let valid_color = Color32::from_rgb(80, 220, 170);
        if self.gesture.plateau.gesture.is_none() {
            if matches!(
                self.terrain_mode,
                TerrainMode::ShoreRepair | TerrainMode::CliffRepair
            ) {
                let width = if self.terrain_mode == TerrainMode::CliffRepair {
                    self.cliff_brush_width
                } else {
                    self.shore_brush_width
                };
                for cell in RepairBrush::footprint(doc, at, width) {
                    brush_guide(cell, valid_color);
                }
            }
            labels.terrain_hint(
                painter,
                if self.gesture.picking_height {
                    tr!(terrain.click_cliff_ground_cell_pick_height)
                } else if self.two_point_ramp_selected() {
                    tr!(terrain.ramp_drag_hint)
                } else if self.two_point_cut_selected() {
                    tr!(terrain.start_low_ground_below_cliff)
                } else if self.terrain_mode == TerrainMode::CliffPolyline {
                    tr!(terrain.click_inside_outside_map_add_vertices)
                } else if self.terrain_mode == TerrainMode::WaterPolyline {
                    tr!(terrain.click_add_vertices_click_start_press)
                } else if self.terrain_mode == TerrainMode::RoadPolyline {
                    tr!(terrain.click_drag_add_road_segments_enter)
                } else {
                    crate::i18n::text(self.terrain_mode.name())
                },
                Color32::LIGHT_GREEN,
            );
            return;
        }
        let gesture = self.gesture.plateau.gesture.as_ref().unwrap();
        let mode = gesture.mode;
        if gesture.ramp.is_some() && at == gesture.start {
            brush_guide(at, valid_color);
            labels.terrain_hint(painter, tr!(terrain.ramp_drag_hint), valid_color);
            return;
        }
        if at == gesture.start
            && gesture
                .cut
                .as_ref()
                .is_some_and(|draft| draft.is_current(doc, scene))
        {
            let surface = cell_center(at, terrain_tools::value(doc, scene, at).level);
            painter.circle_filled(surface, 3., valid_color);
            labels.terrain_hint(
                painter,
                tr!(terrain.move_pointer_so_line_crosses_cliff),
                Color32::LIGHT_GREEN,
            );
            return;
        }
        let starting_road = self.gesture.plateau.gesture.as_ref().is_some_and(|g| {
            g.mode == TerrainMode::RoadPolyline
                && g.path.len() == 1
                && g.road_endpoint(at) == g.start
        });
        let result = self
            .gesture
            .plateau
            .generate(doc, scene, at, self.cliff_cut);
        let error = result
            .as_ref()
            .err()
            .filter(|_| !starting_road)
            .map(|e| crate::i18n::text(e).to_owned());
        let plan = self.gesture.plateau.displayed_plan(result);
        let road_draft = self.gesture.plateau.road_draft_end().is_some();
        let guide_color = if error.is_none() {
            valid_color
        } else {
            Color32::LIGHT_RED
        };
        let color = if road_draft { valid_color } else { guide_color };
        if let Some(brush) = self
            .gesture
            .plateau
            .gesture
            .as_ref()
            .and_then(|g| g.repair_brush.as_ref())
        {
            for &cell in &brush.cells {
                brush_guide(cell, guide_color);
            }
        }
        let outline = |painter: &egui::Painter, at: Cell, level: u8| {
            let Some((center, points)) = cell_points(at, level) else {
                return;
            };
            painter.add(egui::Shape::convex_polygon(
                points.to_vec(),
                if self.flat_view && !self.framework {
                    crate::flat_view::height_color(level)
                } else {
                    color.gamma_multiply(0.10)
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
        };
        match plan {
            Some(plan) => {
                let subtile_preview = matches!(
                    mode,
                    TerrainMode::HeightFill | TerrainMode::CliffHeightRepair
                ) || plan.cliffs.iter().any(|stamp| !stamp.fits(doc, scene));
                if self.framework && !replaces_terrain {
                    for &(at, value) in self.gesture.plateau.draw_order.edits(&plan) {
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
                } else if !self.flat_view && !replaces_terrain {
                    // Filled water and restored ground are part of the ghost too.
                    let stamped: BTreeSet<_> =
                        plan.cliffs.iter().map(|s| (s.tile, s.origin)).collect();
                    for &(at, v) in self.gesture.plateau.draw_order.edits(&plan) {
                        let Some(&tile) = scene.palette.raw_ids.get(&v.tile) else {
                            continue;
                        };
                        if subtile_preview {
                            let key = vera20k_core::map::theater::TileKey {
                                tile_id: tile,
                                sub_tile: v.sub,
                                variant: 0,
                            };
                            let Some(image) = scene.palette.images.get(&key) else {
                                continue;
                            };
                            let (x, y) =
                                vera20k_core::map::terrain::iso_to_screen(at[0], at[1], v.level);
                            let origin = egui::pos2(
                                x + image.info.offset[0] as f32,
                                y + image.info.offset[1] as f32,
                            );
                            let target = egui::Rect::from_min_size(
                                rect.min + (origin - world.min) * camera.zoom,
                                egui::vec2(image.info.width as f32, image.info.height as f32)
                                    * camera.zoom,
                            );
                            if target.intersects(rect)
                                && let Some(texture) = terrain_ui::subtile_texture(
                                    &mut self.ui_state,
                                    painter.ctx(),
                                    scene,
                                    key,
                                )
                            {
                                painter.image(
                                    texture.id(),
                                    target,
                                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                                    Color32::from_white_alpha(180),
                                );
                            }
                            continue;
                        }
                        let Some(t) = scene.palette.templates.get(&(tile, 0)) else {
                            continue;
                        };
                        if t.width != 1 || t.height != 1 || stamped.contains(&(tile, at)) {
                            continue;
                        }
                        let Some(image) = scene.palette.previews.get(&(tile, 0)) else {
                            continue;
                        };
                        let origin = egui::pos2(
                            (f32::from(at[0]) - f32::from(at[1])) * 30.,
                            f32::from(at[0] + at[1]) * 15. - f32::from(v.level) * 15.,
                        ) + egui::vec2(
                            image.info.offset[0] as f32,
                            image.info.offset[1] as f32,
                        );
                        let target = egui::Rect::from_min_size(
                            rect.min + (origin - world.min) * camera.zoom,
                            egui::vec2(image.info.width as f32, image.info.height as f32)
                                * camera.zoom,
                        );
                        if target.intersects(rect)
                            && let Some(texture) = terrain_ui::template_texture(
                                &mut self.ui_state,
                                painter.ctx(),
                                scene,
                                vera20k_core::map::theater::TileKey {
                                    tile_id: tile,
                                    sub_tile: 0,
                                    variant: 0,
                                },
                            )
                        {
                            painter.image(
                                texture.id(),
                                target,
                                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                                Color32::from_white_alpha(180),
                            );
                        }
                    }
                }
                for (&at, v) in &plan.edits {
                    outline(painter, at, v.level);
                }
                if !self.flat_view && !self.framework && !replaces_terrain && !subtile_preview {
                    let mut stamps: Vec<_> = plan.cliffs.iter().collect();
                    stamps.sort_by_key(|s| {
                        (u32::from(s.origin[0]) + u32::from(s.origin[1]), s.origin[0])
                    });
                    for stamp in stamps {
                        let key = vera20k_core::map::theater::TileKey {
                            tile_id: stamp.tile,
                            sub_tile: 0,
                            variant: 0,
                        };
                        if let Some(texture) = terrain_ui::template_texture(
                            &mut self.ui_state,
                            painter.ctx(),
                            scene,
                            key,
                        ) {
                            let image = &scene.palette.previews[&(stamp.tile, 0)];
                            let origin = egui::pos2(
                                (f32::from(stamp.origin[0]) - f32::from(stamp.origin[1])) * 30.,
                                f32::from(stamp.origin[0] + stamp.origin[1]) * 15.
                                    - f32::from(stamp.base) * 15.,
                            ) + egui::vec2(
                                image.info.offset[0] as f32,
                                image.info.offset[1] as f32,
                            );
                            let target = egui::Rect::from_min_size(
                                rect.min + (origin - world.min) * camera.zoom,
                                egui::vec2(image.info.width as f32, image.info.height as f32)
                                    * camera.zoom,
                            );
                            if target.intersects(rect) {
                                painter.image(
                                    texture.id(),
                                    target,
                                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                                    Color32::from_white_alpha(180),
                                );
                            }
                        }
                    }
                }
                let mut overlays: Vec<_> = plan.overlays.iter().collect();
                overlays.sort_by_key(|(at, _)| (u32::from(at[0]) + u32::from(at[1]), at[0]));
                for (&at, &(id, frame)) in overlays {
                    let high = vera20k_core::rules::overlay_types::is_high_bridge_index(id);
                    let level = if high || error.is_some() {
                        self.gesture
                            .plateau
                            .preview
                            .as_ref()
                            .and_then(|p| p.bridge_levels.get(&at).copied())
                            .unwrap_or(plan.base)
                    } else {
                        plan.edits
                            .get(&at)
                            .copied()
                            .unwrap_or_else(|| terrain_tools::value(doc, scene, at))
                            .level
                    };
                    let lift = vera20k_core::util::lepton::BRIDGE_DECK_HEIGHT_LEVELS as u8;
                    outline(painter, at, level + if high { lift } else { 0 });
                    if self.flat_view {
                        continue;
                    }
                    if let Some(name) = scene.catalog.overlays.get(usize::from(id))
                        && let Some(im) = scene.sprites.overlay_frames.get(&(name.clone(), frame))
                    {
                        let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], level);
                        let bias = if high {
                            if frame >= 9 { -31. } else { -16. }
                        } else {
                            0.
                        };
                        let position =
                            ra2_map_scene::visual::sprite_position([x + 30., y + 15. + bias], im);
                        let target = egui::Rect::from_min_size(
                            rect.min + (position - world.min) * camera.zoom,
                            egui::vec2(im.info.width as f32, im.info.height as f32) * camera.zoom,
                        );
                        if target.intersects(rect) {
                            let texture = editing_ui::map_sprite_texture(
                                &mut self.ui_state.map_sprites,
                                painter.ctx(),
                                im,
                            );
                            painter.image(
                                texture,
                                target,
                                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                                if error.is_some() {
                                    Color32::from_rgba_unmultiplied(255, 160, 160, 180)
                                } else {
                                    Color32::from_white_alpha(180)
                                },
                            );
                        }
                    }
                }
                let g = self.gesture.plateau.gesture.as_ref().unwrap();
                let heights = if let Some(options) = g.ramp_options() {
                    let end = options
                        .end_level
                        .unwrap_or_else(|| terrain_tools::value(doc, scene, at).level);
                    let info = tr!(
                        terrain.ramp_profile,
                        start = g.base,
                        end = end,
                        width = options.width
                    );
                    if options.steep {
                        format!("{info} · {}", tr!(terrain.ramp_steep_active))
                    } else {
                        info
                    }
                } else if g.mode == TerrainMode::CliffHeightRepair {
                    tr!(
                        terrain.low_ground_level_preserve_existing_cliff,
                        arg0 = plan.base
                    )
                } else if g.mode == TerrainMode::HeightFill {
                    tr!(
                        terrain.target_level_preserve_existing_cliffs,
                        arg0 = plan.base
                    )
                } else if g.mode == TerrainMode::CliffPolyline && plan.base < g.base {
                    tr!(terrain.pit_exterior_floor, arg0 = g.base, arg1 = plan.base)
                } else if g.mode == TerrainMode::CliffPolyline && !plan.interior.is_empty() {
                    tr!(
                        terrain.plateau_exterior_interior,
                        arg0 = g.base,
                        arg1 = plan.base + 4
                    )
                } else if g.mode == TerrainMode::CliffRepair {
                    tr!(terrain.connect_gap_using_direction_height_adjacent).into()
                } else if g.mode == TerrainMode::ShoreRepair {
                    let adjusted = plan
                        .edits
                        .iter()
                        .filter(|(at, new)| {
                            use ra2_map_scene::shore_tools::wet;
                            wet(scene, **new) != wet(scene, terrain_tools::value(doc, scene, **at))
                        })
                        .count();
                    if adjusted == 0 {
                        tr!(terrain.preserves_shoreline).into()
                    } else {
                        tr!(terrain.adjusts_shoreline_cells, arg0 = adjusted)
                    }
                } else if g.mode.joining() {
                    tr!(terrain.connect_terrain_original_height).into()
                } else if g.mode == TerrainMode::Bridge && !g.bridge.high() {
                    tr!(terrain.deck_ground_level, arg0 = plan.base)
                } else {
                    tr!(
                        terrain.low_ground_high_ground_levels,
                        arg0 = plan.base,
                        arg1 = plan.base + 4
                    )
                };
                labels.terrain_hint(
                    painter,
                    &error
                        .as_ref()
                        .map(|e| {
                            if road_draft {
                                return e.clone();
                            }
                            tr!(
                                terrain.preview_deck_rows_e_red_blocks,
                                arg0 = plan.overlays.len() / 3,
                                e = e
                            )
                        })
                        .unwrap_or_else(|| {
                            if g.ramp.is_some() {
                                tr!(
                                    terrain.ramp_preview,
                                    profile = heights,
                                    count = plan.edits.len()
                                )
                            } else if g.cut.is_some() {
                                tr!(
                                    terrain.cut_level_cells_changed_click_second,
                                    arg0 = self.cliff_cut.height(plan.base),
                                    arg1 = plan.edits.len()
                                )
                            } else if g.mode == TerrainMode::CliffPolyline {
                                format!(
                                    "{heights} · {}",
                                    tr!(terrain.click_inside_outside_map_add_vertices)
                                )
                            } else if g.mode == TerrainMode::WaterPolyline {
                                tr!(terrain.click_add_vertices_click_start_press).into()
                            } else if g.mode == TerrainMode::RoadPolyline {
                                tr!(terrain.click_drag_add_road_segments_enter).into()
                            } else {
                                tr!(
                                    terrain.cells_changed_terrain_templates_release,
                                    arg0 = plan.edits.len() + plan.overlays.len(),
                                    arg1 = plan.cliffs.len(),
                                    arg2 = heights
                                )
                            }
                        }),
                    if error.is_some() {
                        Color32::LIGHT_RED
                    } else {
                        Color32::LIGHT_GREEN
                    },
                );
                if let Some(preview) = &self.gesture.plateau.preview
                    && !preview.bridge_repair_huts.is_empty()
                {
                    // Reserve both bridgeheads (and their mirrors) before placing captions.
                    let mut anchors = Vec::new();
                    for record in &preview.bridge_repair_huts {
                        let Some(at) = record.cell() else { continue };
                        let level = plan
                            .edits
                            .get(&at)
                            .copied()
                            .unwrap_or_else(|| terrain_tools::value(doc, scene, at))
                            .level;
                        let center = cell_center(at, level);
                        if rect.contains(center) {
                            let anchor =
                                egui::Rect::from_center_size(center, egui::Vec2::splat(12.));
                            labels.reserve(anchor);
                            anchors.push(anchor);
                        }
                    }
                    for anchor in anchors {
                        let center = anchor.center();
                        if let Some(bounds) = labels.place(anchor, egui::vec2(32., 22.), false) {
                            labels.leader(painter, center, bounds.center(), valid_color);
                            MarkerLabels::caption(
                                painter,
                                bounds,
                                egui::Align2::CENTER_CENTER,
                                tr!(terrain.r),
                                valid_color,
                            );
                        }
                        object_markers::preview_handle(painter, center, 1., valid_color);
                    }
                }
            }
            None => {
                let g = self.gesture.plateau.gesture.as_ref().unwrap();
                match g.mode {
                    TerrainMode::RampEntrance if g.ramp.is_some() => {}
                    // The cut tools draw their own guide on the original terrain below.
                    TerrainMode::PlateauCut => {}
                    TerrainMode::Plateau
                    | TerrainMode::CliffHeightRepair
                    | TerrainMode::Water
                    | TerrainMode::LandFill
                    | TerrainMode::CoastalCliff => {
                        for cell in cliff_tools::rectangle(g.start, at) {
                            outline(painter, cell, g.base);
                        }
                    }
                    TerrainMode::WaterPolyline
                    | TerrainMode::RoadPolyline
                    | TerrainMode::ShoreRepair
                    | TerrainMode::CliffRepair => {}
                    _ => {
                        for (a, b) in g
                            .path
                            .iter()
                            .chain(std::iter::once(&at))
                            .zip(g.path.iter().skip(1).chain(std::iter::once(&at)))
                        {
                            for cell in cell_line(*a, *b) {
                                outline(painter, cell, g.base);
                            }
                        }
                    }
                }
                labels.terrain_hint(
                    painter,
                    &error.unwrap_or_else(|| {
                        if starting_road {
                            tr!(terrain.click_drag_add_road_segments_enter).into()
                        } else {
                            tr!(terrain.cannot_generate_preview).into()
                        }
                    }),
                    guide_color,
                );
            }
        }
        if let Some(g) = self.gesture.plateau.gesture.as_ref()
            && let Some(options) = g.ramp
        {
            let end_level = options
                .end_level
                .unwrap_or_else(|| terrain_tools::value(doc, scene, at).level);
            let start = cell_center(g.start, g.base);
            let end = cell_center(at, end_level);
            let guide = egui::Stroke::new(2., guide_color);
            painter.extend(egui::Shape::dashed_line(&[start, end], guide, 6., 3.));
            for (cell, point) in [(g.start, start), (at, end)] {
                let surface = cell_center(cell, terrain_tools::value(doc, scene, cell).level);
                if surface != point {
                    painter.line_segment([surface, point], egui::Stroke::new(1., guide_color));
                    painter.circle_filled(surface, 2., guide_color);
                }
            }
            painter.circle_stroke(start, 5., guide);
            painter.circle_filled(end, 4., guide_color);
        }
        if let Some(g) = self.gesture.plateau.gesture.as_ref()
            && g.mode == TerrainMode::Road
        {
            let point = |at: Cell| {
                let level = if self.flat_view {
                    0
                } else {
                    terrain_tools::value(doc, scene, at).level
                };
                let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], level);
                rect.min + (egui::pos2(x + 30., y + 15.) - world.min) * camera.zoom
            };
            let end = if g.shift {
                road_tools::axis_endpoint(g.start, at)
            } else {
                at
            };
            painter.extend(egui::Shape::dashed_line(
                &[point(g.start), point(end)],
                egui::Stroke::new(1.5, color),
                6.,
                4.,
            ));
        }
        if let Some(g) = self.gesture.plateau.gesture.as_ref()
            && click_polyline(g.mode)
        {
            let water = g.mode == TerrainMode::WaterPolyline;
            let road = g.mode == TerrainMode::RoadPolyline;
            let at = if road { g.road_endpoint(at) } else { at };
            let position = |at: Cell| {
                let (x, y) = vera20k_core::map::terrain::iso_to_screen(
                    at[0],
                    at[1],
                    if self.flat_view {
                        0
                    } else if water || road {
                        terrain_tools::value(doc, scene, at).level
                    } else {
                        g.base
                    },
                );
                rect.min + (egui::pos2(x + 30., y + 15.) - world.min) * camera.zoom
            };
            let mut path = g.path.clone();
            if path.last() != Some(&at) {
                path.push(at);
            }
            if water && g.path.len() >= 3 {
                painter.extend(egui::Shape::dashed_line(
                    &[position(*g.path.last().unwrap()), position(g.start)],
                    egui::Stroke::new(2., color),
                    6.,
                    4.,
                ));
            }
            for (i, ab) in path.windows(2).enumerate() {
                let a = position(ab[0]);
                let b = position(ab[1]);
                if i + 1 < g.path.len() {
                    painter.line_segment([a, b], egui::Stroke::new(2., Color32::YELLOW));
                } else if !water || at != g.start || g.path.len() < 3 {
                    painter.extend(egui::Shape::dashed_line(
                        &[a, b],
                        egui::Stroke::new(2., if road { guide_color } else { Color32::YELLOW }),
                        6.,
                        4.,
                    ));
                }
                if !water && !road && a.distance(b) > 12. {
                    let d = (b - a).normalized();
                    let normal = egui::vec2(d.y, -d.x) * if g.high_left { 1. } else { -1. };
                    painter.arrow(
                        a + (b - a) * 0.5,
                        normal * 18.,
                        egui::Stroke::new(2., color),
                    );
                }
            }
            for (i, &vertex) in g.path.iter().enumerate() {
                painter.circle_stroke(
                    position(vertex),
                    if i == 0 { 6. } else { 3. },
                    egui::Stroke::new(2., Color32::YELLOW),
                );
            }
        }
        if let Some(rectangle_start) =
            self.gesture.plateau.gesture.as_ref().and_then(|g| {
                (g.mode == TerrainMode::PlateauCut && g.cut.is_none()).then_some(g.start)
            })
        {
            // The cut result is projected at its new heights. Keep the drag
            // rectangle on the unchanged surface so its corners track the mouse.
            let [min_x, min_y] = [rectangle_start[0].min(at[0]), rectangle_start[1].min(at[1])];
            let [max_x, max_y] = [rectangle_start[0].max(at[0]), rectangle_start[1].max(at[1])];
            let stroke = egui::Stroke::new(2., Color32::YELLOW);
            let surface_level = |cell| terrain_tools::value(doc, scene, cell).level;
            let edge = |cell, a: usize, b: usize| {
                if let Some((_, points)) = cell_points(cell, surface_level(cell)) {
                    painter.line_segment([points[a], points[b]], stroke);
                }
            };
            // Diamond vertices are ordered top, right, bottom, left.
            for x in min_x..=max_x {
                edge([x, min_y], 0, 1);
                edge([x, max_y], 2, 3);
            }
            for y in min_y..=max_y {
                edge([min_x, y], 3, 0);
                edge([max_x, y], 1, 2);
            }
            for cell in [rectangle_start, at] {
                let center = cell_center(cell, surface_level(cell));
                painter.circle_filled(center, 3., stroke.color);
            }
        }
        if let Some(g) = self.gesture.plateau.gesture.as_ref()
            && let Some(draft) = &g.cut
        {
            let level = draft.base().map_or(g.base, |base| base + 4);
            let start = cell_center(g.start, level);
            let end = cell_center(at, level);
            let guide = egui::Stroke::new(1.25, guide_color);
            let projection = egui::Stroke::new(1., guide_color.gamma_multiply(0.55));
            for (cell, point) in [(g.start, start), (at, end)] {
                let surface = cell_center(cell, terrain_tools::value(doc, scene, cell).level);
                painter.circle_filled(surface, 3., guide_color);
                if surface != point {
                    painter.extend(egui::Shape::dashed_line(
                        &[surface, point],
                        projection,
                        3.,
                        3.,
                    ));
                }
            }
            let direction = end - start;
            let length = direction.length();
            if length > 0. {
                painter.line_segment([start, end], guide);
                let along = direction / length;
                let right = egui::vec2(-along.y, along.x);
                let cut_normal = if self.cliff_cut.side == CutSide::Left {
                    -right
                } else {
                    right
                };
                let midpoint = start.lerp(end, 0.5);
                let tick = cut_normal * (length / 3.).min(6.);
                let offsets: &[f32] = if length >= 24. { &[-9., 0., 9.] } else { &[0.] };
                for &offset in offsets {
                    let mark = midpoint + along * offset;
                    painter.line_segment([mark, mark + tick], guide);
                }
            }
        }
    }

    pub(super) fn plateau_options(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        let mut configuration = self.terrain_configuration();
        self.plateau_options_controls(ui, scene, &mut configuration);
        self.publish_terrain_configuration(&configuration);
    }
    fn plateau_options_controls(
        &mut self,
        ui: &mut egui::Ui,
        scene: &MapScene,
        configuration: &mut ra2_map_mcp::contracts::TerrainConfiguration,
    ) {
        use ra2_map_mcp::contracts::{
            CutHeight, PlateauCutMethod as Method, RoadStyle as Style, TerrainSide,
        };
        if self.terrain_mode == TerrainMode::RampEntrance
            && self.ramp_controls(ui, scene, &mut configuration.ramp)
        {
            return;
        }
        if self.terrain_mode == TerrainMode::PlateauCut {
            ui.add_enabled_ui(!self.gesture_active(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr!(terrain.cut_method));
                    ui.selectable_value(
                        &mut configuration.plateau_cut_method,
                        Method::Rectangle,
                        tr!(terrain.drag_rectangle),
                    );
                    ui.selectable_value(
                        &mut configuration.plateau_cut_method,
                        Method::TwoPoint,
                        tr!(terrain.two_point_line),
                    );
                });
            });
        }
        if self.terrain_mode == TerrainMode::PlateauCut
            && configuration.plateau_cut_method == Method::TwoPoint
        {
            ui.horizontal_wrapped(|ui| {
                ui.label(tr!(terrain.cut_side));
                ui.selectable_value(
                    &mut configuration.cut_side,
                    TerrainSide::Left,
                    tr!(terrain.left),
                );
                ui.selectable_value(
                    &mut configuration.cut_side,
                    TerrainSide::Right,
                    tr!(terrain.right),
                );
            });
            let base = self
                .gesture
                .plateau
                .gesture
                .as_ref()
                .and_then(|g| g.cut.as_ref())
                .and_then(CutDraft::base);
            let mut target = match configuration.cut_height {
                CutHeight::Auto => None,
                CutHeight::Fixed { level } => Some(level),
            };
            let mut manual = target.is_some();
            if crate::ui_theme::check(ui, &mut manual, tr!(terrain.set_cut_height)).changed() {
                target = manual.then_some(base.unwrap_or(0));
            }
            if let Some(height) = &mut target {
                let bounds = base.map_or(0..=cliff_tools::MAX_CLIFF_LEVEL - 1, |b| b..=b + 3);
                ui.add(
                    egui::Slider::new(height, bounds)
                        .smart_aim(false)
                        .text(tr!(common.target_height)),
                );
            } else if let Some(base) = base {
                ui.small(tr!(
                    terrain.automatically_cut_down_cliff_base_level,
                    arg0 = base
                ));
            } else {
                ui.small(tr!(terrain.defaults_cliff_base));
            }
            configuration.cut_height =
                target.map_or(CutHeight::Auto, |level| CutHeight::Fixed { level });
            ui.small(tr!(terrain.start_low_ground_below_cliff_move));
            ui.small(tr!(terrain.cutting_base_rebuilds_cliff_intermediate));
            return;
        }
        if self.terrain_mode == TerrainMode::CliffPolyline {
            ui.add_enabled_ui(!self.gesture_active(), |ui| {
                let label = ui.label(tr!(terrain.high_side));
                egui::ComboBox::from_id_salt("cliff-polyline-high-side")
                    .selected_text(if configuration.cliff_high_side == TerrainSide::Left {
                        tr!(terrain.left_drawing_direction)
                    } else {
                        tr!(terrain.right_drawing_direction)
                    })
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut configuration.cliff_high_side,
                            TerrainSide::Left,
                            tr!(terrain.left_drawing_direction),
                        );
                        ui.selectable_value(
                            &mut configuration.cliff_high_side,
                            TerrainSide::Right,
                            tr!(terrain.right_drawing_direction),
                        );
                    })
                    .response
                    .labelled_by(label.id);
            });
            ui.small(tr!(terrain.arrows_always_point_selected_high_side));
        }
        if self.terrain_mode == TerrainMode::CliffRepair {
            ui.add_enabled(
                !self.gesture_active(),
                egui::Slider::new(&mut configuration.cliff_brush_width, 1..=MAX_BRUSH_SIZE)
                    .text(tr!(terrain.brush_width_cells)),
            );
            ui.small(tr!(terrain.brush_over_gap_misplaced_join_left));
            ui.small(tr!(terrain.repairs_whole_templates_misplaced_manual));
            return;
        }
        if self.terrain_mode == TerrainMode::CliffHeightRepair {
            ui.add(
                egui::Slider::new(&mut configuration.cliff_repair_base, 0..=123)
                    .text(tr!(terrain.low_ground_height)),
            );
            ui.small(tr!(terrain.drag_rectangle_over_existing_cliffs_restore));
            ui.small(tr!(terrain.cliffs_assembled_level_0_ground_set));
            return;
        }
        if self.terrain_mode == TerrainMode::HeightFill {
            self.height_pick_options(ui);
            ui.small(tr!(terrain.first_pick_height_cliff_ground_cell));
            ui.small(tr!(terrain.fill_connected_flat_ground_same_starting));
            return;
        }
        if self.terrain_mode.joining() {
            if matches!(
                self.terrain_mode,
                TerrainMode::Road | TerrainMode::RoadPolyline | TerrainMode::RoadCut
            ) {
                let styles: Vec<_> = Self::supported_road_styles(scene);
                let Some(&first) = styles.first() else {
                    ui.colored_label(
                        Color32::LIGHT_RED,
                        tr!(terrain.no_automatic_road_templates_available),
                    );
                    return;
                };
                if !styles.contains(&configuration.road_style) {
                    configuration.road_style = first;
                }
                let label = |style| match style {
                    Style::Paved => tr!(terrain.paved_road_3_cells_wide),
                    Style::Dirt => tr!(terrain.dirt_road_2_cells_wide),
                };
                ui.add_enabled_ui(self.gesture.plateau.road_draft_end().is_none(), |ui| {
                    egui::ComboBox::from_id_salt("road_style")
                        .selected_text(label(configuration.road_style))
                        .show_ui(ui, |ui| {
                            for style in styles {
                                ui.selectable_value(
                                    &mut configuration.road_style,
                                    style,
                                    label(style),
                                );
                            }
                        });
                });
            }
            let text = match self.terrain_mode {
                TerrainMode::Water => {
                    tr!(terrain.drag_rectangle_create_water_straight_shores)
                }
                TerrainMode::WaterOutline => {
                    tr!(terrain.drag_water_outline_release_close_fill)
                }
                TerrainMode::WaterPolyline => {
                    tr!(terrain.click_add_vertices_click_start_press)
                }
                TerrainMode::LandFill => {
                    tr!(terrain.drag_rectangle_reclaim_flat_land_removing)
                }
                TerrainMode::ShoreRepair => {
                    ui.add_enabled(
                        !self.gesture_active(),
                        egui::Slider::new(&mut configuration.shore_brush_width, 1..=MAX_BRUSH_SIZE)
                            .text(tr!(terrain.brush_width_cells)),
                    );
                    tr!(terrain.hold_left_mouse_button_brush_along)
                }
                TerrainMode::CoastalCliff => {
                    tr!(terrain.select_existing_front_cliffs_switch_between)
                }
                TerrainMode::Road => {
                    tr!(terrain.drag_line_release_lay_road_diagonal)
                }
                TerrainMode::RoadPolyline => {
                    tr!(terrain.click_drag_add_road_segments_enter)
                }
                TerrainMode::RoadCut => tr!(terrain.remove_flat_roads_selected_type_repair),
                _ => unreachable!("joining mode without sidebar instructions"),
            };
            ui.small(text);
            if self.terrain_mode == TerrainMode::WaterPolyline {
                ui.small(tr!(terrain.closure_joins_last_vertex_first_preserves));
            }
            if self.terrain_mode == TerrainMode::RoadPolyline {
                ui.small(tr!(terrain.hold_shift_lock_next_segment_map));
                let ready = self
                    .gesture
                    .plateau
                    .gesture
                    .as_ref()
                    .is_some_and(|g| g.path.len() >= 2);
                if ui
                    .add_enabled(ready, egui::Button::new(tr!(terrain.lay_road_route)))
                    .clicked()
                {
                    self.finish_plateau(scene);
                }
            }
            if matches!(
                self.terrain_mode,
                TerrainMode::Road | TerrainMode::RoadPolyline
            ) {
                ui.small(tr!(terrain.connect_roads_same_type_form_turns));
            } else if !matches!(
                self.terrain_mode,
                TerrainMode::RoadCut | TerrainMode::CoastalCliff
            ) {
                ui.small(tr!(terrain.waterways_land_least_2_cells_wide));
            }
            ui.small(tr!(terrain.selects_current_theater_assets_automatically));
            return;
        }
        let supported = scene
            .palette
            .tile_ids
            .is_some_and(|ids| ids.cliffs.cliff_set.is_some());
        if !supported {
            ui.colored_label(
                Color32::LIGHT_RED,
                tr!(terrain.theater_no_standard_land_cliffs_automatic),
            );
        }
        let mut fixed = self.template_level.is_some();
        let polyline = self.terrain_mode == TerrainMode::CliffPolyline;
        if crate::ui_theme::check(
            ui,
            &mut fixed,
            if polyline {
                tr!(terrain.specify_reference_ground_height)
            } else {
                tr!(terrain.set_low_ground_base_height)
            },
        )
        .changed()
        {
            self.template_level = fixed.then_some(0);
        }
        if let Some(level) = self.template_level.as_mut() {
            ui.add(
                egui::Slider::new(
                    level,
                    0..=if polyline {
                        cliff_tools::MAX_CLIFF_LEVEL
                    } else {
                        cliff_tools::MAX_CLIFF_BASE
                    },
                )
                .smart_aim(false)
                .drag_value_speed(1.)
                .text(if polyline {
                    tr!(terrain.reference_ground_height)
                } else {
                    tr!(terrain.low_ground_height)
                }),
            );
            if !polyline {
                ui.small(tr!(terrain.click_number_enter_height_high_ground));
            }
        } else {
            if !polyline {
                ui.small(tr!(terrain.detects_selected_plateau_low_ground));
            }
        }
        if polyline {
            ui.small(tr!(terrain.closed_paths_use_exterior_ground_their));
        }
        match self.terrain_mode {
            TerrainMode::CliffPolyline => {
                ui.small(tr!(terrain.click_inside_outside_map_add_vertices));
                ui.small(tr!(terrain.open_paths_place_single_cliff_face));
            }
            TerrainMode::Plateau => {
                ui.small(tr!(terrain.drag_opposite_corner_create_extend_merge));
            }
            TerrainMode::PlateauCut => {
                ui.small(tr!(terrain.drag_opposite_corner_cut_plateau_repair));
                ui.small(tr!(terrain.yellow_outline_shows_selection_green_preview));
            }
            TerrainMode::RampEntrance => {
                ui.small(tr!(terrain.left_drag_along_cliff_edge_widen));
            }
            _ => {
                ui.small(tr!(terrain.left_drag_plateau_outline_release_close));
            }
        }
        ui.small(tr!(terrain.uses_standard_land_cliffs_retains_unchanged));
        if self.terrain_mode != TerrainMode::CliffPolyline {
            ui.small(tr!(terrain.green_previews_generated_red_explains));
        }
    }
}
#[cfg(test)]
mod tests;
