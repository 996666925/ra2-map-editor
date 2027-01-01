//! Cloneable continuation of the actual deferred GUI path and accepted road route.
use super::*;
use ra2_map_mcp::contracts::{
    EditorTerrainMode, RoadStyle as AgentRoadStyle, SymmetryMode as AgentSymmetryMode,
    TerrainPathConfiguration, TerrainPathDraftOperation as Operation, TerrainPathMode,
    TerrainPathReadPart, TerrainSide,
};
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

#[derive(Clone)]
struct Path {
    id: String,
    change_id: String,
    configuration: TerrainPathConfiguration,
    base: u8,
    points: Vec<Cell>,
}

/// A private copy of confirmed vertices and accepted road routing. Planning this
/// value never mutates the editor or the document.
#[derive(Clone, Default)]
pub struct TerrainPathDraft {
    path: Option<Path>,
    road: road_route::Draft,
}

#[derive(Clone)]
pub(crate) struct TerrainPathCompletion {
    document: u64,
    original: TerrainPathDraft,
    values: Vec<(Target, Option<Value>)>,
}

#[derive(Clone)]
pub(crate) struct PreparedTerrainPath {
    pub(crate) completion: TerrainPathCompletion,
    summary: Json,
}

fn mode(mode: TerrainPathMode) -> TerrainMode {
    match mode {
        TerrainPathMode::CliffPolyline => TerrainMode::CliffPolyline,
        TerrainPathMode::WaterPolyline => TerrainMode::WaterPolyline,
        TerrainPathMode::RoadPolyline => TerrainMode::RoadPolyline,
    }
}

fn path_mode(mode: TerrainMode) -> TerrainPathMode {
    match mode {
        TerrainMode::CliffPolyline => TerrainPathMode::CliffPolyline,
        TerrainMode::WaterPolyline => TerrainPathMode::WaterPolyline,
        TerrainMode::RoadPolyline => TerrainPathMode::RoadPolyline,
        _ => unreachable!("only click paths have terrain-path configurations"),
    }
}

pub(super) fn gui_configuration(editor: &Editor, scene: &MapScene) -> TerrainPathConfiguration {
    TerrainPathConfiguration {
        mode: path_mode(editor.terrain_mode),
        base: editor.template_level,
        high_side: if editor.cliff_high_left {
            TerrainSide::Left
        } else {
            TerrainSide::Right
        },
        road_style: if editor.road_style == RoadStyle::Paved {
            AgentRoadStyle::Paved
        } else {
            AgentRoadStyle::Dirt
        },
        symmetry: editor.symmetry_configuration(scene),
    }
}

fn symmetry(configuration: &TerrainPathConfiguration) -> (SymmetryMode, i16) {
    match configuration.symmetry.mode {
        AgentSymmetryMode::Off => (SymmetryMode::Off, 0),
        AgentSymmetryMode::Horizontal => (
            SymmetryMode::Horizontal,
            configuration.symmetry.horizontal_offset,
        ),
        AgentSymmetryMode::Vertical => (
            SymmetryMode::Vertical,
            configuration.symmetry.vertical_offset,
        ),
    }
}

pub(super) fn reference_level(doc: &MapDocument, scene: &MapScene, at: Cell) -> u8 {
    if doc.contains_cell(at) {
        return terrain_tools::value(doc, scene, at).level;
    }
    let width = doc.base.header.width as i32;
    let height = doc.base.header.height as i32;
    if width <= 0 || height <= 0 {
        return scene.source.header.level as u8;
    }
    let [x, y] = at.map(i32::from);
    let column = (x - y).clamp(1 - width, width - 1);
    let last_row = width + 2 * height;
    let mut row = (x + y).clamp(width + 1, last_row);
    if (row - column) % 2 != 0 {
        row += if row == last_row { -1 } else { 1 };
    }
    terrain_tools::value(
        doc,
        scene,
        [((row + column) / 2) as u16, ((row - column) / 2) as u16],
    )
    .level
}

impl Path {
    fn content_id(&self) -> String {
        let input = json!({"id":self.id,"change_id":self.change_id,
            "configuration":self.configuration,"base":self.base,"path":self.points});
        format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&input).expect("path state serialization"))
        )
    }

    fn gesture(&self) -> Gesture {
        Gesture {
            interaction_id: self.id.clone(),
            path_change_id: self.change_id.clone(),
            path_configuration: Some(self.configuration.clone()),
            mode: mode(self.configuration.mode),
            symmetry: symmetry(&self.configuration),
            start: self.points[0],
            path: self.points.clone(),
            base: self.base,
            cut_base: None,
            ramp: None,
            high_left: self.configuration.high_side == TerrainSide::Left,
            bridge: ra2_map_scene::bridge_tools::BridgeKind::HighConcrete,
            bridge_repair_huts: false,
            road: match self.configuration.road_style {
                AgentRoadStyle::Paved => RoadStyle::Paved,
                AgentRoadStyle::Dirt => RoadStyle::Dirt,
            },
            shift: false,
            road_leg_pressed: false,
            repair_brush: None,
            cut: None,
        }
    }
}

impl TerrainPathDraft {
    /// Materialize lazy confirmed road checkpoints in a private copy so state,
    /// paging and candidate binding share one deterministic content identity.
    pub fn settled(&self, doc: &MapDocument, scene: &MapScene) -> Self {
        let mut settled = self.clone();
        let _ = settled.generate(doc, scene);
        settled
    }

    pub fn read_page(
        &self,
        content_id: &str,
        part: TerrainPathReadPart,
        offset: u32,
        limit: u16,
    ) -> Result<Json> {
        ensure!(
            (1..=256).contains(&limit),
            "Terrain path page limit must be 1..256"
        );
        ensure!(
            self.content_id().as_deref() == Some(content_id),
            "Terrain path changed; read editor_map_view_state again"
        );
        let path = self.path.as_ref().context("No terrain path draft exists")?;
        let cells = match part {
            TerrainPathReadPart::Path => path.points.as_slice(),
            TerrainPathReadPart::AcceptedRoadPath => {
                self.road.accepted_centerline().unwrap_or_default()
            }
        };
        let start = usize::try_from(offset).context("Terrain path offset exceeds this platform")?;
        ensure!(
            start <= cells.len(),
            "Terrain path page offset exceeds its total"
        );
        let end = start.saturating_add(usize::from(limit)).min(cells.len());
        Ok(
            json!({"content_id":content_id,"part":part,"offset":offset,"total":cells.len(),"cells":&cells[start..end],"next_offset":(end<cells.len()).then_some(end)}),
        )
    }

    fn content_id(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        let input =
            json!({"path":path.content_id(),"accepted_road_path":self.road.accepted_centerline()});
        Some(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&input).expect("path signature serialization"))
        ))
    }

    pub fn mode(&self) -> Option<EditorTerrainMode> {
        self.path
            .as_ref()
            .map(|path| Editor::terrain_mode_identity(mode(path.configuration.mode)))
    }

    fn validate_points(points: &[Cell]) -> Result<()> {
        ensure!(
            (1..=256).contains(&points.len()),
            "Terrain path requires 1..256 confirmed vertices"
        );
        ensure!(
            points
                .iter()
                .flatten()
                .all(|value| *value <= cliff_tools::MAX_DRAG_COORD),
            "Terrain path coordinates exceed the bounded virtual grid"
        );
        Ok(())
    }

    fn configure(
        path: &mut Path,
        doc: &MapDocument,
        scene: &MapScene,
        configuration: &TerrainPathConfiguration,
    ) -> Result<()> {
        Editor::validate_symmetry_configuration(scene, configuration.symmetry)?;
        ensure!(
            configuration.base.is_none_or(|base| base <= 127),
            "Terrain path base must be 0..127"
        );
        path.configuration = configuration.clone();
        path.base = configuration
            .base
            .unwrap_or_else(|| reference_level(doc, scene, path.points[0]));
        Ok(())
    }

    pub fn plan_operation(
        &mut self,
        doc: &MapDocument,
        scene: &MapScene,
        operation: &Operation,
    ) -> Result<bool> {
        let mut next = self.clone();
        match operation {
            Operation::New {
                start,
                configuration,
            } => {
                ensure!(
                    next.path.is_none(),
                    "Cancel the existing terrain path before starting a new one"
                );
                Self::validate_points(&[*start])?;
                let mut path = Path {
                    id: ra2_map_mcp::identity("terrain-path"),
                    change_id: ra2_map_mcp::identity("terrain-path-change"),
                    configuration: configuration.clone(),
                    base: 0,
                    points: vec![*start],
                };
                Self::configure(&mut path, doc, scene, configuration)?;
                next.path = Some(path);
                next.road = road_route::Draft::default();
            }
            Operation::Configuration { configuration } => {
                let path = next.path.as_mut().context("No terrain path draft exists")?;
                ensure!(
                    path.configuration.mode == configuration.mode,
                    "Changing terrain path mode requires a new draft"
                );
                if path.configuration != *configuration {
                    Self::configure(path, doc, scene, configuration)?;
                    path.change_id = ra2_map_mcp::identity("terrain-path-change");
                    next.road = road_route::Draft::default();
                }
            }
            Operation::Path { points } => {
                Self::validate_points(points)?;
                let path = next.path.as_mut().context("No terrain path draft exists")?;
                if path.points != *points {
                    let prefix = path
                        .points
                        .iter()
                        .zip(points)
                        .take_while(|(a, b)| a == b)
                        .count();
                    next.road.truncate(prefix);
                    path.points = points.clone();
                    if prefix == 0 && path.configuration.base.is_none() {
                        path.base = reference_level(doc, scene, path.points[0]);
                    }
                    path.change_id = ra2_map_mcp::identity("terrain-path-change");
                }
            }
            Operation::Append { points } => {
                ensure!(
                    (1..=255).contains(&points.len()),
                    "Append requires 1..255 vertices"
                );
                let path = next.path.as_mut().context("No terrain path draft exists")?;
                let mut combined = path.points.clone();
                combined.extend(points);
                Self::validate_points(&combined)?;
                path.points = combined;
                path.change_id = ra2_map_mcp::identity("terrain-path-change");
            }
            Operation::Truncate { keep } => {
                let path = next.path.as_mut().context("No terrain path draft exists")?;
                let keep = usize::from(*keep);
                ensure!(
                    keep > 0 && keep <= 256 && keep <= path.points.len(),
                    "Keep an existing nonempty terrain path prefix"
                );
                if keep != path.points.len() {
                    path.points.truncate(keep);
                    next.road.truncate(keep);
                    path.change_id = ra2_map_mcp::identity("terrain-path-change");
                }
            }
        }
        // Resolve confirmed road checkpoints in the private copy. Invalid geometry
        // is an editable draft; its most recent accepted prefix remains available.
        let _ = next.generate(doc, scene);
        *self = next;
        Ok(true)
    }

    fn generate(&mut self, doc: &MapDocument, scene: &MapScene) -> Result<Arc<PlateauPlan>> {
        let path = self.path.as_ref().context("No terrain path draft exists")?;
        let mut cache = PlanCache {
            road_draft: std::mem::take(&mut self.road),
            ..Default::default()
        };
        let result = cache
            .generate(
                &mut path.gesture(),
                doc,
                scene,
                *path.points.last().unwrap(),
                CutOptions::default(),
            )
            .map_err(anyhow::Error::msg);
        self.road = cache.road_draft;
        result
    }

    pub fn state(&self, doc: &MapDocument, scene: &MapScene) -> Json {
        let mut settled = self.clone();
        let result = settled.generate(doc, scene);
        let Some(path) = settled.path.as_ref() else {
            return json!({"draft":null,"max_points":256});
        };
        let (valid, error, preview) = match result {
            Ok(plan) => (
                true,
                None,
                json!({"terrain_cells":plan.edits.len(),"overlay_cells":plan.overlays.len(),"cliff_templates":plan.cliffs.len()}),
            ),
            Err(error) => (false, Some(format!("{error:#}")), Json::Null),
        };
        let accepted = settled.road.accepted_centerline().map(|cells|json!({"count":cells.len(),"total":cells.len(),
            "content_id":super::super::gesture::interaction_cells(cells.iter().copied()),
            "cells":cells.iter().take(128).collect::<Vec<_>>(),"truncated":cells.len()>128,"next_offset":(cells.len()>128).then_some(128)}));
        json!({"draft":{"id":path.id,"content_id":settled.content_id(),"change_id":path.change_id,
            "mode":path.configuration.mode,"path":path.points.iter().take(256).collect::<Vec<_>>(),"path_total":path.points.len(),"path_truncated":path.points.len()>256,"path_next_offset":(path.points.len()>256).then_some(256),"configuration":path.configuration,
            "resolved_base":path.base,"valid":valid,"error":error,"preview":preview,"accepted_road_path":accepted},"max_points":256})
    }

    pub(crate) fn prepare(
        &self,
        doc: &MapDocument,
        scene: &MapScene,
        id: &str,
        content_id: &str,
    ) -> Result<PreparedTerrainPath> {
        let mut settled = self.clone();
        let plan = settled.generate(doc, scene)?;
        let path = settled
            .path
            .as_ref()
            .context("The source terrain path no longer exists")?;
        ensure!(
            path.id == id && settled.content_id().as_deref() == Some(content_id),
            "Terrain path changed; read editor_map_view_state again"
        );
        let mut scratch = doc.fork();
        plan.apply(&mut scratch)?;
        let mut targets: BTreeSet<Target> = plan
            .edits
            .keys()
            .map(|at| Target::Terrain(*at))
            .chain(plan.overlays.keys().map(|at| Target::Overlay(*at)))
            .collect();
        let gesture = path.gesture();
        let warning = if !plans_both_sides(gesture.mode)
            && !closed_high_cliff(gesture.mode, &gesture.path, gesture.high_left)
        {
            super::super::symmetry::apply_pending(super::super::symmetry::ApplyContext {
                document: &mut scratch,
                scene,
                records: &BTreeMap::new(),
                mode: gesture.symmetry.0,
                offset: gesture.symmetry.1,
                operation: Tool::Terrain,
                allow_overlap: false,
                auto_walls: true,
            })
        } else {
            None
        };
        targets.extend(scratch.pending_targets().cloned());
        let values = targets
            .into_iter()
            .map(|target| {
                let value = scratch.value(&target);
                (target, value)
            })
            .collect();
        Ok(PreparedTerrainPath {
            completion: TerrainPathCompletion {
                document: doc.id,
                original: settled.clone(),
                values,
            },
            summary: json!({"source_draft_id":id,"source_content_id":content_id,"mode":path.configuration.mode,"points":path.points.len(),"warning":warning}),
        })
    }
}

impl PreparedTerrainPath {
    pub(crate) fn apply(&self, doc: &mut MapDocument) -> Result<Json> {
        for (target, value) in &self.completion.values {
            doc.set(target.clone(), value.clone())?;
        }
        Ok(self.summary.clone())
    }
}

impl TerrainPathCompletion {
    pub(crate) fn unchanged(&self, editor: &Editor, scene: &MapScene) -> bool {
        editor.document().is_some_and(|doc| {
            doc.id == self.document
                && editor.terrain_path_draft().settled(doc, scene).content_id()
                    == self.original.content_id()
        })
    }

    pub(crate) fn complete(&self, editor: &mut Editor, unchanged_before_publication: bool) -> Json {
        let original = self.original.path.as_ref().unwrap();
        let current = editor.terrain_path_draft();
        let unchanged = unchanged_before_publication
            && current
                .path
                .as_ref()
                .is_some_and(|path| path.id == original.id && path.change_id == original.change_id)
            && current
                .path
                .as_ref()
                .is_some_and(|path| path.content_id() == original.content_id());
        let published = editor.document().is_some_and(|doc| {
            doc.id == self.document
                && self
                    .values
                    .iter()
                    .all(|(target, value)| doc.value(target) == *value)
        });
        let completed = unchanged && published;
        if completed {
            editor.gesture.plateau.cancel();
            editor.gesture.pending_symmetry = None;
        }
        json!({"source_draft_id":original.id,"source_content_id":self.original.content_id(),"completed":completed,
            "reason":if completed {"published_exact_draft"} else if !unchanged {"draft_changed_or_replaced"} else {"terrain_changed_in_descendant"}})
    }
}

impl Editor {
    pub fn terrain_path_draft(&self) -> TerrainPathDraft {
        let Some(gesture) = self
            .gesture
            .plateau
            .gesture
            .as_ref()
            .filter(|g| click_polyline(g.mode))
        else {
            return TerrainPathDraft::default();
        };
        let configuration = gesture
            .path_configuration
            .clone()
            .expect("click path has frozen configuration");
        TerrainPathDraft {
            path: Some(Path {
                id: gesture.interaction_id.clone(),
                change_id: gesture.path_change_id.clone(),
                configuration,
                base: gesture.base,
                points: gesture.path.clone(),
            }),
            road: self.gesture.plateau.cache.road_draft.clone(),
        }
    }

    pub fn publish_terrain_path_draft(&mut self, draft: TerrainPathDraft) {
        if let Some(path) = draft.path {
            self.tool = Tool::Terrain;
            self.terrain_mode = mode(path.configuration.mode);
            self.gesture.plateau = PlateauEdit {
                gesture: Some(path.gesture()),
                cache: PlanCache {
                    road_draft: draft.road,
                    ..Default::default()
                },
                ..PlateauEdit::default()
            };
            let (mode, offset) = symmetry(&path.configuration);
            self.gesture.pending_symmetry = Some((mode, offset, Tool::Terrain));
        }
    }

    pub fn terrain_path_candidate_allowed(&self) -> bool {
        self.has_polyline_draft()
            && !self.sketch.drawing()
            && self.tool == Tool::Terrain
            && !self.gesture.picking_height
            && self
                .gesture
                .plateau
                .gesture
                .as_ref()
                .is_some_and(|g| !g.road_leg_pressed)
            && self.gesture.stroke.is_none()
            && !self.gesture.object_brush.active()
            && !self.gesture.fill.active()
            && !self.gesture.flatten.active()
            && !self.gesture.region.active()
            && self
                .document()
                .is_some_and(|doc| doc.pending_targets().next().is_none())
    }

    pub(crate) fn edit_document_with_terrain_path<R>(
        &mut self,
        scene: &MapScene,
        name: HistoryName,
        edit: impl FnOnce(&mut MapDocument) -> Result<R>,
    ) -> Result<R> {
        ensure!(
            !self.gesture_active() || self.terrain_path_candidate_allowed(),
            "Finish the active editor operation first"
        );
        let pending = self.gesture.pending_symmetry.take();
        let result = self
            .session
            .document
            .as_mut()
            .context("No editable map")?
            .atomic(edit);
        match result {
            Ok(value) => {
                self.commit(scene, name);
                self.gesture.pending_symmetry = pending;
                Ok(value)
            }
            Err(error) => {
                self.gesture.pending_symmetry = pending;
                Err(error)
            }
        }
    }
}
