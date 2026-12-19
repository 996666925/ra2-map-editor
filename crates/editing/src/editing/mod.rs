//! Authoring tools and map object appearances with selection overlays.
use crate::i18n::tr;
use crate::{
    document::{Cell, HistoryName, MapDocument, Record, Target, TerrainValue, Value, cell_line},
    editor_io::{Done, EditorIo, Expected, Job, PlayProcess, RecoveryEntry, RecoveryMeta, Stamp},
    map::MapScene,
};
use anyhow::{Context, Result, ensure};
use brush_stroke::{BrushStroke, StrokeSettings};
use eframe::egui::{self, Color32};
use erase_edit::EraseLayers;
use ra2_map_scene::terrain_tools::{self, TerrainMode};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use vera20k_core::map::cell_index::MAX_CELL_SIDE;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

const MAX_BRUSH_SIZE: u16 = 50;

pub use symmetry::SymmetryMode;
pub(crate) mod symmetry;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Region,
    Paste,
    RegionMove,
    Clone,
    Terrain,
    Ore,
    Gems,
    Overlay,
    Erase,
    Place,
    Move,
    Waypoint,
    Pick,
    Tunnel,
}
#[cfg(test)]
mod tests;
impl Tool {
    pub fn name(self) -> &'static str {
        crate::i18n::text(self.name_key())
    }

    // History stores the source key so its label follows later language changes.
    fn name_key(self) -> &'static str {
        match self {
            Self::Select => crate::i18n::source!(common.select),
            Self::Region => crate::i18n::source!(editing.select_region),
            Self::Paste => crate::i18n::source!(editing.paste_region),
            Self::RegionMove => crate::i18n::source!(editing.move_region),
            Self::Clone => crate::i18n::source!(editing.clone_object),
            Self::Terrain => crate::i18n::source!(common.terrain),
            Self::Ore => crate::i18n::source!(common.ore),
            Self::Gems => crate::i18n::source!(common.gems),
            Self::Overlay => crate::i18n::source!(editing.overlay),
            Self::Erase => crate::i18n::source!(common.erase),
            Self::Place => crate::i18n::source!(editing.place_object),
            Self::Move => crate::i18n::source!(editing.move_selected_object),
            Self::Waypoint => crate::i18n::source!(editing.start_waypoint),
            Self::Pick => crate::i18n::source!(editing.pick_terrain),
            Self::Tunnel => crate::i18n::source!(common.tunnel),
        }
    }
    fn brush(self) -> bool {
        matches!(
            self,
            Self::Terrain | Self::Ore | Self::Gems | Self::Overlay | Self::Erase
        )
    }
}
mod brush_stroke;
mod document_session;
pub(crate) mod erase_edit;
mod gesture;
mod persistence;
use symmetry::SymmetryOffsets;
pub mod interaction;
mod playtest_ui;
mod tool_state;
pub use cliff_edit::TerrainPathDraft;
pub(crate) use cliff_edit::{PreparedTerrainPath, TerrainPathCompletion};
pub use playtest_ui::SPEEDS;
pub use tunnel_edit::TunnelEdit;

pub struct Editor {
    pub play_options: ra2_map_io::playtest::PlayOptions,
    play_displays: Vec<playtest_ui::PlayDisplay>,
    pub exporting: bool,
    pub lighting: bool,
    pub flat_view: bool,
    pub framework: bool,
    pub task_labels: bool,
    pub base_nodes_visible: bool,
    pub tunnels_visible: bool,
    pub map_boundaries: bool,
    pub remap: bool,
    pub layers: [bool; 3],
    ui_state: editing_ui::EditorUi,
    session: document_session::DocumentSession,
    gesture: gesture::GestureState,
    pub tool: Tool,
    pub symmetry: SymmetryMode,
    symmetry_offsets: SymmetryOffsets,
    pub brush: usize,
    pub radius: u16,
    erase_layers: EraseLayers,
    erase_brush_size: u16,
    fill_style: fill_edit::FillStyle,
    fill_brush_size: u16,
    pub allow_overlap: bool,
    pub infantry_subcell: u8,
    property_draft: object_edit::Draft,
    pub terrain_mode: TerrainMode,
    pub auto_lat: bool,
    ice_fill_growth: bool,
    ice_soften_shore: bool,
    pub smooth_heights: bool,
    pub flatten_level: u8,
    pub height_absolute: bool,
    pub height_step: u8,
    pub height_target: u8,
    pub height_vertices: bool,
    pub flatten_fixed: bool,
    pub template_level: Option<u8>,
    cliff_repair_base: u8,
    cliff_brush_width: u16,
    shore_brush_width: u16,
    cliff_high_left: bool,
    plateau_cut_method: cliff_edit::PlateauCutMethod,
    cliff_cut: cliff_edit::CutOptions,
    road_style: ra2_map_scene::road_tools::RoadStyle,
    pub bridge_kind: ra2_map_scene::bridge_tools::BridgeKind,
    bridge_repair_huts: bool,
    pub auto_walls: bool,
    pub overlay_frame: u8,
    pub overlay_id: u16,
    pub section: String,
    pub type_id: String,
    pub owner: String,
    pub waypoint: u32,
    pub selected: Option<u64>,
    pub(crate) records: BTreeMap<u64, Record>,
    pub(super) marker_cache: object_markers::MarkerCache,
    pub(crate) visual_revision: u64,
    pub(crate) overlays: HashMap<Cell, (u16, u8)>,
    pub refresh: bool,
    pub(crate) structural_refresh: bool,
    pub status: String,
    pub io: EditorIo,
    pub saving: bool,
    pub saved: bool,
    pub recoveries: Vec<RecoveryEntry>,
    pub restored: Option<(Arc<crate::document::Baseline>, RecoveryMeta, PathBuf)>,
    pub executable: String,
    pub process: Option<PlayProcess>,
    pub launching: bool,
    playtest_status: String,
    last_playtest: Option<ra2_map_io::playtest_runtime::Runtime>,
    playtest_history: VecDeque<ra2_map_io::playtest_runtime::Runtime>,
    playtest_tracking: BTreeMap<String, ra2_map_io::playtest_recovery::Tracking>,
    playtest_forgetting: BTreeMap<String, Option<String>>,
    playtest_forgotten: Vec<String>,
    playtest_recovery_notices: Vec<(
        ra2_map_io::playtest_recovery::SavedLaunch,
        String,
        Option<String>,
    )>,
    #[cfg(windows)]
    recovered_playtests: Vec<(
        ra2_map_io::playtest_runtime::Runtime,
        ra2_map_io::playtest_runtime::RecoveredProcess,
    )>,
    playtest_recovery_pending: bool,
    playtest_recovery_error: Option<String>,
    playtest_scan_error: Option<String>,
    playtest_recovery_retry: bool,
    property_completion: crate::form_edit::EditCompletion,
    pub(crate) save_requested: Option<bool>,
    property_error: String,
}
pub use object_markers::Marker;

impl Editor {
    /// Cached records matching the current document and scene.
    pub fn records(&self) -> &BTreeMap<u64, Record> {
        &self.records
    }

    /// Parsed marker geometry shared with viewport and navigator consumers.
    pub fn marker_geometry(&self) -> &[Marker] {
        &self.marker_cache.markers
    }

    pub fn overlays(&self) -> &HashMap<Cell, (u16, u8)> {
        &self.overlays
    }

    pub fn visual_revision(&self) -> u64 {
        self.visual_revision
    }

    pub fn structural_refresh_pending(&self) -> bool {
        self.structural_refresh
    }

    /// Gate authoring while the application replaces scene geometry.
    pub fn require_structural_refresh(&mut self) {
        self.structural_refresh = true;
    }

    /// Called after the application publishes the matching scene and caches.
    pub fn finish_structural_refresh(&mut self) {
        self.structural_refresh = false;
    }

    pub fn request_save(&mut self, as_new: bool) {
        self.save_requested = Some(as_new);
    }

    pub fn save_request(&self) -> Option<bool> {
        self.save_requested
    }

    pub fn take_save_request(&mut self) -> Option<bool> {
        self.save_requested.take()
    }

    fn brush_size(&self) -> u16 {
        if self.tool == Tool::Erase {
            self.erase_brush_size
        } else {
            self.radius
        }
    }

    fn max_brush_size(&self) -> u16 {
        MAX_BRUSH_SIZE
    }

    pub(crate) fn brush_size_mut(&mut self) -> &mut u16 {
        if self.tool == Tool::Erase {
            &mut self.erase_brush_size
        } else {
            &mut self.radius
        }
    }

    pub fn view_options(&self) -> ra2_map_scene::visual::ViewOptions {
        ra2_map_scene::visual::ViewOptions {
            overlays: self.layers[0],
            objects: self.layers[1],
            lighting: self.lighting,
            remap: self.remap,
            framework: self.framework,
        }
    }
    pub fn new(ctx: egui::Context, root: PathBuf) -> Result<Self> {
        Ok(Self {
            layers: [true; 3],
            play_options: Default::default(),
            play_displays: Vec::new(),
            exporting: false,
            lighting: true,
            flat_view: false,
            framework: false,
            task_labels: true,
            base_nodes_visible: true,
            tunnels_visible: true,
            map_boundaries: true,
            remap: true,
            ui_state: Default::default(),
            session: document_session::DocumentSession::default(),
            gesture: Default::default(),
            tool: Tool::Select,
            symmetry: SymmetryMode::Off,
            symmetry_offsets: SymmetryOffsets::default(),
            brush: 0,
            radius: 1,
            erase_layers: EraseLayers::default(),
            erase_brush_size: 5,
            fill_style: Default::default(),
            fill_brush_size: 3,
            allow_overlap: false,
            infantry_subcell: 0,
            property_draft: Default::default(),
            property_completion: Default::default(),
            save_requested: None,
            property_error: String::new(),
            terrain_mode: TerrainMode::Template,
            auto_lat: true,
            ice_fill_growth: true,
            ice_soften_shore: true,
            smooth_heights: true,
            flatten_level: 0,
            height_absolute: false,
            height_step: 1,
            height_target: 4,
            height_vertices: false,
            flatten_fixed: false,
            template_level: None,
            cliff_repair_base: 0,
            cliff_brush_width: 7,
            shore_brush_width: 7,
            cliff_high_left: true,
            plateau_cut_method: Default::default(),
            cliff_cut: Default::default(),
            road_style: Default::default(),
            bridge_kind: Default::default(),
            bridge_repair_huts: false,
            auto_walls: true,
            overlay_frame: 11,
            overlay_id: 0,
            section: "Structures".into(),
            type_id: "GAPOWR".into(),
            owner: "Neutral".into(),
            waypoint: 0,
            selected: None,
            records: BTreeMap::new(),
            marker_cache: Default::default(),
            visual_revision: 0,
            overlays: HashMap::new(),
            refresh: false,
            structural_refresh: false,
            status: String::new(),
            io: EditorIo::new(ctx, root)?,
            saving: false,
            saved: false,
            recoveries: vec![],
            restored: None,
            executable: String::new(),
            process: None,
            launching: false,
            playtest_status: String::new(),
            last_playtest: None,
            playtest_history: Default::default(),
            playtest_tracking: Default::default(),
            playtest_forgetting: Default::default(),
            playtest_forgotten: Default::default(),
            playtest_recovery_notices: Default::default(),
            #[cfg(windows)]
            recovered_playtests: Vec::new(),
            playtest_recovery_pending: true,
            playtest_recovery_error: None,
            playtest_scan_error: None,
            playtest_recovery_retry: false,
        })
    }
    pub fn attach(&mut self, scene: &MapScene) {
        self.gesture.reset_document();
        self.ui_state.textures.clear();
        self.ui_state.template_textures.clear();
        self.ui_state.terrain_group = None;
        self.template_level = None;
        self.cliff_repair_base = 0;
        self.plateau_cut_method = Default::default();
        self.cliff_cut = Default::default();
        self.session.name = scene.source.name.clone();
        self.session.loaded_source = Some((scene.source.name.clone(), scene.source.shared_bytes()));
        self.session.input = scene.source.input.clone();
        self.session.document = if scene.images.is_empty() {
            None
        } else {
            scene
                .source
                .edit_base
                .as_ref()
                .ok()
                .map(|base| MapDocument::new(base.clone()))
        };
        if let Some(doc) = &mut self.session.document {
            doc.resource_profile = Some(scene.revision.id());
        }
        self.session.target = scene
            .source
            .input
            .as_ref()
            .and_then(ra2_map_document::source::MapInput::disk_path)
            .map(Path::to_path_buf);
        self.session.expected = self
            .session
            .target
            .as_ref()
            .map(|_| Stamp::bytes(scene.source.bytes()));
        self.selected = None;
        self.tool = Tool::Select;
        self.brush = 0;
        self.refresh = false;
        self.status.clear();
        self.session.lifecycle.attached();
        self.session.recovery = self
            .session
            .document
            .as_ref()
            .map(|d| crate::editor_io::recovery_path(&self.io.root, d.id));
        if self.executable.is_empty() {
            self.executable = self
                .session
                .directory
                .join("vera20k.exe")
                .display()
                .to_string();
        }
        self.cache(scene);
    }
    /// Isolated planning session for an unpublished document, using its own scene.
    /// Its IO worker is never polled and planning never writes or commits its document.
    pub fn candidate_editor(
        &self,
        ctx: egui::Context,
        directory: PathBuf,
        scene: &MapScene,
    ) -> Result<Self> {
        let mut candidate = Self::new(ctx, self.io.root.join("agent-candidates"))?;
        candidate.prepare_document_load(directory);
        candidate.attach(scene);
        candidate.session.target = None;
        candidate.session.expected = None;
        Ok(candidate)
    }
    /// Drop an isolated planner's document and resource caches while keeping its IO owner.
    /// No persistence job is submitted; terminal plan metadata lives in Agent.
    pub fn release_candidate_resources(&mut self) {
        if self.session.document.is_none() {
            return;
        }
        self.prepare_document_load(self.session.directory.clone());
        self.ui_state = Default::default();
        self.restored = None;
    }
    /// Preserve the original file baseline after activating edited prepared bytes.
    /// This starts no history step: document-switch candidates start a new document.
    pub fn adopt_prepared_origin(
        &mut self,
        target: Option<PathBuf>,
        expected: Option<Stamp>,
        dirty: bool,
    ) {
        let document = self
            .session
            .document
            .as_mut()
            .expect("editable prepared document");
        document.saved_state = (!dirty).then_some(document.state_id);
        self.session.target = target;
        self.session.expected = expected;
        self.session.lifecycle.attached();
        if dirty {
            self.session.lifecycle.edited();
        }
    }
    /// The original source survives scene refreshes, saves and structural history.
    pub fn loaded_source(&self) -> Option<(&str, Arc<[u8]>)> {
        self.session
            .loaded_source
            .as_ref()
            .map(|(name, bytes)| (name.as_str(), bytes.clone()))
    }
    pub fn retain_loaded_source(
        &mut self,
        name: String,
        bytes: Arc<[u8]>,
        input: Option<ra2_map_document::source::MapInput>,
    ) {
        self.session.loaded_source = Some((name, bytes));
        self.session.input = input;
    }
    pub fn source_input(&self) -> Option<&ra2_map_document::source::MapInput> {
        self.session.input.as_ref()
    }
    pub fn reload_input(&self) -> Option<ra2_map_document::source::MapInput> {
        self.session
            .target
            .as_ref()
            .map(|path| ra2_map_document::source::MapInput::Disk { path: path.clone() })
            .or_else(|| self.session.input.clone())
    }
    pub fn restore(
        &mut self,
        base: Arc<crate::document::Baseline>,
        meta: RecoveryMeta,
        path: PathBuf,
    ) {
        self.gesture.reset_document();
        self.session.name = meta.name.clone();
        self.session.loaded_source = Some((meta.name.clone(), base.raw.bytes.clone()));
        let mut doc = MapDocument::new(base);
        doc.saved_state = None;
        doc.resource_profile = meta.resource_profile.clone();
        self.session.document = Some(doc);
        self.session.directory = meta.directory;
        self.session.target = meta.target;
        self.session.input = self
            .session
            .target
            .as_ref()
            .map(|path| ra2_map_document::source::MapInput::Disk { path: path.clone() });
        self.session.expected = meta.expected;
        self.session.recovery = Some(path.clone());
        self.recoveries
            .retain(|e| !crate::editor_io::same_destination(&e.path, &path));
        self.session.lifecycle.restored();
        self.selected = None;
        self.records.clear();
        self.marker_cache = Default::default();
        self.overlays.clear();

        self.refresh = true;
        self.session.lifecycle.edited();
        self.status = tr!(editing.snapshot_restored_review_save_undo_history).into();
    }
    /// Activate a recovery only after its complete scene has been prepared successfully.
    pub fn restore_prepared(
        &mut self,
        scene: &MapScene,
        meta: RecoveryMeta,
        path: PathBuf,
    ) -> Result<()> {
        let base = scene
            .source
            .edit_base
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?
            .clone();
        self.restore(base, meta, path);
        self.cache(scene);
        self.refresh = false;
        Ok(())
    }
    pub fn mark_new(&mut self) {
        if let Some(doc) = &mut self.session.document {
            doc.saved_state = None;
        }
        self.session.target = None;
        self.session.input = None;
        self.session.expected = None;
        self.session.lifecycle.edited();
        self.status = tr!(editing.map_created_ctrl_choose_save).into();
    }
    pub fn cache(&mut self, scene: &MapScene) {
        self.gesture.region.invalidate_preview();
        self.visual_revision = self.visual_revision.wrapping_add(1);
        if self
            .ui_state
            .sprite_source
            .as_ref()
            .is_none_or(|p| !Arc::ptr_eq(p, &scene.sprites))
        {
            self.ui_state.sprites.clear();
            self.ui_state.map_sprites.clear();
            self.ui_state.sprite_source = Some(scene.sprites.clone());
        }
        self.records = self
            .session
            .document
            .as_ref()
            .map(MapDocument::records)
            .unwrap_or_default();
        if self
            .selected
            .is_some_and(|id| !self.records.contains_key(&id))
        {
            self.select(None);
        }
        self.marker_cache =
            object_markers::MarkerCache::new(scene, self.session.document.as_ref(), &self.records);
        self.overlays.clear();
        if let Some(doc) = &self.session.document {
            for cell in &scene.cells {
                let at = [cell.rx, cell.ry];
                let value = doc.overlay(at);
                if value.0 != NO_OVERLAY_ID {
                    self.overlays.insert(at, value);
                }
            }
        }
    }
    pub fn dirty(&self) -> bool {
        self.session
            .document
            .as_ref()
            .is_some_and(MapDocument::dirty)
    }

    /// Read-only view of the active document for application panels.
    pub fn document(&self) -> Option<&MapDocument> {
        self.session.document.as_ref()
    }
    /// Stable document label. A renderer's snapshot source name may change after refresh.
    pub fn document_name(&self) -> &str {
        &self.session.name
    }
    /// Snapshot selection without exposing mutable gesture state to external tools.
    pub fn agent_selection(&self) -> BTreeSet<Cell> {
        self.gesture.region.cells.clone()
    }

    /// Publish a fully validated selection without creating a document transaction.
    pub fn set_view_selection(
        &mut self,
        cells: BTreeSet<Cell>,
        selected: Option<u64>,
    ) -> Result<()> {
        ensure!(
            !self.gesture_active(),
            tr!(editing.finish_current_gesture_before_changing)
        );
        ensure!(
            !self.object_properties_dirty(),
            tr!(editing.finish_editing_object_properties_before)
        );
        let document = self.document().context(tr!(common.no_editable_map))?;
        ensure!(
            cells.iter().all(|&cell| document.contains_cell(cell)),
            tr!(editing.selection_includes_cells_outside_map)
        );
        ensure!(
            selected.is_none_or(|id| self
                .records
                .get(&id)
                .is_some_and(|record| record.cell().is_some())),
            tr!(editing.selected_object_missing_no_map_position)
        );
        if self.gesture.region.cells != cells {
            self.gesture.region.cells = cells;
            self.gesture.region.invalidate_preview();
        }
        if self.selected != selected {
            self.select_from_canvas(selected);
        }
        Ok(())
    }

    pub fn target(&self) -> Option<&PathBuf> {
        self.session.target.as_ref()
    }

    pub fn directory(&self) -> &Path {
        &self.session.directory
    }

    pub fn set_directory(&mut self, directory: PathBuf) {
        self.session.directory = directory;
    }

    /// Apply one application-level edit through the editor's history and cache lifecycle.
    pub fn edit_document<R>(
        &mut self,
        scene: &MapScene,
        name: impl Into<HistoryName>,
        edit: impl FnOnce(&mut MapDocument) -> Result<R>,
    ) -> Result<R> {
        anyhow::ensure!(
            !self.gesture_active(),
            tr!(editing.finish_cancel_current_gesture_before_editing)
        );
        let document = self
            .session
            .document
            .as_mut()
            .context(tr!(common.no_editable_map))?;
        let value = document.atomic(edit)?;
        self.commit(scene, name);
        Ok(value)
    }

    /// Apply a document replacement whose implementation creates its own history entry.
    /// Structural edits invalidate scene-derived state without rebuilding it against old geometry.
    pub fn replace_document_state<R>(
        &mut self,
        replace: impl FnOnce(&mut MapDocument) -> Result<(bool, R)>,
    ) -> Result<(bool, R)> {
        anyhow::ensure!(
            !self.gesture_active(),
            tr!(editing.finish_cancel_current_gesture_before)
        );
        let (changed, value) = {
            let document = self
                .session
                .document
                .as_mut()
                .context(tr!(common.no_editable_map))?;
            replace(document)?
        };
        if changed {
            self.queue_structural_refresh();
        }
        Ok((changed, value))
    }

    /// Update scene provenance after a resource reload without creating map history.
    pub fn update_resource_profile(&mut self, profile: Option<String>) {
        if let Some(document) = &mut self.session.document {
            document.resource_profile = profile;
        }
    }

    /// Reset document identity and derived selections before an asynchronous map load.
    pub fn prepare_document_load(&mut self, directory: PathBuf) {
        self.gesture.reset_document();
        self.session.begin_load(directory);
        self.selected = None;
        self.records.clear();
        self.marker_cache = Default::default();
        self.overlays.clear();
        self.refresh = false;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn document_mut_for_test(&mut self) -> Option<&mut MapDocument> {
        self.session.document.as_mut()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn replace_document_for_test(&mut self, document: Option<MapDocument>) {
        self.session.document = document;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn install_document_for_test(&mut self, document: MapDocument) {
        self.session.document = Some(document);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_recovery_path_for_test(&mut self, path: Option<PathBuf>) {
        self.session.recovery = path;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn recovery_path_for_test(&self) -> Option<&PathBuf> {
        self.session.recovery.as_ref()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn recovery_is_current_for_test(&self) -> bool {
        self.document()
            .is_some_and(|doc| self.session.lifecycle.recovered_current(doc))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_target_for_test(&mut self, path: Option<PathBuf>) {
        self.session.target = path;
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        loop {
            let done = match self.io.poll() {
                Ok(Some(done)) => done,
                Ok(None) => break,
                Err(error) => {
                    self.saving = false;
                    self.session.lifecycle.worker_disconnected();
                    self.exporting = false;
                    self.launching = false;
                    self.playtest_recovery_pending = false;
                    self.playtest_scan_error = Some(format!("{error:#}"));
                    self.update_playtest_recovery_warning();
                    self.status = tr!(
                        editing.background_file_worker_ended_unexpectedly,
                        error = format!("{error:#}")
                    );
                    break;
                }
            };
            match done {
                Done::PublishZip { path, result } => {
                    self.exporting = false;
                    self.status = match result {
                        Ok(count) => tr!(
                            editing.published_map_count_resource_files_path,
                            count = count,
                            path = path.display()
                        ),
                        Err(e) => tr!(editing.failed_publish_map_error, error = format!("{e:#}")),
                    };
                }
                Done::Export { path, result } => {
                    self.exporting = false;
                    self.status = match result {
                        Ok(size) => tr!(
                            editing.exported,
                            arg0 = size[0],
                            arg1 = size[1],
                            arg2 = path.display()
                        ),
                        Err(e) => tr!(common.export_failed, error = format!("{:#}", e)),
                    };
                }
                Done::Scan(result) => match result {
                    Ok(entries) => self.recoveries = entries,
                    Err(e) => {
                        self.status = tr!(
                            editing.recovery_snapshot_scan_failed_e,
                            e = format!("{:#}", e)
                        )
                    }
                },
                Done::Save {
                    document,
                    state,
                    path,
                    result,
                } => {
                    self.complete_save(document, state, path, result);
                }
                Done::Recover {
                    document,
                    state,
                    path,
                    result,
                } => match result {
                    Ok(()) => {
                        if self.session.lifecycle.recovered(
                            document,
                            self.session
                                .document
                                .as_ref()
                                .map(|doc| (doc.id, doc.dirty())),
                            state,
                        ) == persistence::RecoveryDisposition::Discard
                        {
                            let _ = self.io.send(Job::Discard(path));
                        }
                    }
                    Err(e) => {
                        self.session.lifecycle.recovery_failed();
                        self.status = tr!(
                            editing.automatic_recovery_snapshot_failed_e,
                            e = format!("{:#}", e)
                        );
                    }
                },
                Done::Restore { path, result } => match result {
                    Ok((base, meta)) => self.restored = Some((base, meta, path)),
                    Err(e) => self.status = tr!(editing.recovery_failed_e, e = format!("{:#}", e)),
                },
                Done::Discard(result) => {
                    if let Err(e) = result {
                        self.status = tr!(
                            editing.failed_delete_recovery_snapshot_e,
                            e = format!("{:#}", e)
                        );
                    }
                }
                Done::Play(result) => {
                    self.accept_playtest_result(result.map(|process| *process));
                }
                Done::PlaytestCheckpoint {
                    launch_id,
                    revision,
                    result,
                } => {
                    if let Some(tracking) = self.playtest_tracking.get_mut(&launch_id) {
                        tracking.acknowledge(revision, result);
                        if tracking.is_saved() && tracking.saved().phase == "failed" {
                            for (saved, status, error) in &mut self.playtest_recovery_notices {
                                if saved.launch_id == launch_id && status == "resolving" {
                                    *saved = tracking.saved().clone();
                                    *status = "failed".into();
                                    *error = None;
                                }
                            }
                        }
                    }
                    self.update_playtest_recovery_warning();
                }
                Done::PlaytestScan(result) => {
                    self.playtest_recovery_pending = false;
                    match result {
                        Ok(rows) => self.accept_recovered_playtests(rows),
                        Err(error) => {
                            self.playtest_scan_error = Some(format!("{error:#}"));
                            self.update_playtest_recovery_warning();
                        }
                    }
                }
                Done::PlaytestForget { launch_id, result } => {
                    match result {
                        Ok(()) => {
                            self.playtest_forgetting.remove(&launch_id);
                            self.playtest_tracking.remove(&launch_id);
                            self.playtest_recovery_notices
                                .retain(|(saved, _, _)| saved.launch_id != launch_id);
                            self.playtest_history
                                .retain(|runtime| runtime.launch_id != launch_id);
                            if self
                                .last_playtest
                                .as_ref()
                                .is_some_and(|runtime| runtime.launch_id == launch_id)
                            {
                                self.last_playtest = self.playtest_history.back().cloned();
                            }
                            self.playtest_forgotten.push(launch_id);
                        }
                        Err(error) => {
                            self.status = tr!(
                                editing.failed_clear_playtest_record_error,
                                error = format!("{error:#}")
                            );
                            self.playtest_forgetting
                                .insert(launch_id, Some(format!("{error:#}")));
                        }
                    }
                    self.update_playtest_recovery_warning();
                }
            }
        }
        let mut completed_playtest = None;
        if let Some(process) = &mut self.process {
            match process.child.try_wait() {
                Ok(Some(code)) => {
                    process.runtime.phase = "exited".into();
                    process.runtime.exit_code = code.code();
                    process.runtime.last_error = None;
                    self.last_playtest = Some(process.runtime.clone());
                    completed_playtest = Some(process.runtime.clone());
                    let message = tr!(
                        editing.playtest_exited_code_log,
                        code = code,
                        arg0 = process.folder.display()
                    );
                    self.process = None;
                    self.set_playtest_status(message);
                }
                Err(e) => {
                    process.runtime.last_error = Some(e.to_string());
                    self.set_playtest_status(tr!(
                        editing.failed_read_playtest_process_status_e,
                        e = e
                    ));
                }
                Ok(None) => {}
            }
        }
        if let Some(runtime) = completed_playtest {
            self.remember_playtest(runtime);
        }
        #[cfg(windows)]
        {
            let mut index = 0;
            while index < self.recovered_playtests.len() {
                let (runtime, process) = &mut self.recovered_playtests[index];
                runtime.observe(process);
                if runtime.phase == "exited" {
                    let (runtime, _) = self.recovered_playtests.remove(index);
                    self.remember_playtest(runtime);
                } else {
                    index += 1;
                }
            }
        }
        if !self.dirty() && self.session.lifecycle.became_clean() {
            self.discard_recovery();
        }
        self.checkpoint_playtests(ctx);
        if self.take_playtest_recovery_retry() {
            self.retry_playtest_records();
            if let Err(error) = self.recheck_playtests() {
                self.playtest_recovery_error = Some(format!("{error:#}"));
            }
        }
        if let Some(doc) = self.session.document.as_ref().filter(|doc| {
            self.session.lifecycle.recovery_due(
                doc.id,
                doc.state_id,
                self.dirty(),
                self.gesture_active(),
                self.io.is_disconnected(),
                Instant::now(),
            )
        }) && let Some(path) = &self.session.recovery
        {
            let meta = RecoveryMeta {
                version: 1,
                name: self.session.name.clone(),
                directory: self.session.directory.clone(),
                target: self.session.target.clone(),
                expected: self.session.expected,
                resource_profile: doc.resource_profile.clone(),
                reads_ares: Some(doc.base.reads_ares),
            };
            match self.io.send(Job::Recover {
                snapshot: doc.snapshot(),
                path: path.clone(),
                meta,
            }) {
                Ok(()) => self.session.lifecycle.begin_recovery(),
                Err(e) => self.status = e.to_string(),
            }
        }
        if self.dirty()
            || self.saving
            || self.session.lifecycle.recovering()
            || self.exporting
            || self.process.is_some()
            || self.launching
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
    pub fn save(&mut self, as_new: bool) {
        if !self.check_property_draft() || self.saving || self.gesture_active() {
            return;
        }
        let ask = as_new || self.session.target.is_none();
        let path = if ask {
            rfd::FileDialog::new()
                .add_filter(tr!(common.yr_map), &["yrm", "map"])
                .set_file_name(
                    self.session
                        .target
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .or_else(|| Path::new(&self.session.name).file_name())
                        .unwrap_or_default()
                        .to_string_lossy(),
                )
                .save_file()
        } else {
            self.session.target.clone()
        };
        if let Some(path) = path {
            self.save_to(path);
        }
    }

    /// Shared completion path for UI saves and prepared Agent file plans.
    pub fn complete_save(
        &mut self,
        document: u64,
        state: u64,
        path: PathBuf,
        result: Result<crate::editor_io::Saved>,
    ) {
        self.saving = false;
        match result {
            Ok(saved) => {
                if self
                    .session
                    .lifecycle
                    .saved(self.session.document.as_mut(), document, state)
                {
                    let still_dirty = self.dirty();
                    self.session.target = Some(path.clone());
                    self.session.name = path.display().to_string();
                    self.session.expected = Some(saved.stamp);
                    self.saved = true;
                    self.status = tr!(
                        editing.saved,
                        arg0 = path.display(),
                        arg1 = if still_dirty {
                            tr!(editing.newer_changes_remain)
                        } else {
                            ""
                        }
                    );
                    if let Some(warning) = saved.warning {
                        self.status
                            .push_str(&tr!(editing.warning, warning = warning));
                    }
                    if let Some(path) = &self.session.recovery {
                        let _ = self.io.send(Job::Discard(path.clone()));
                    }
                }
            }
            Err(e) => self.status = tr!(editing.save_failed_e, e = format!("{:#}", e)),
        }
    }
    pub fn save_to(&mut self, path: PathBuf) {
        if !self.check_property_draft() || self.saving || self.gesture_active() {
            return;
        }
        let Some(doc) = &self.session.document else {
            return;
        };
        let expected = if self.session.target.as_ref() == Some(&path) {
            Expected::Exact(self.session.expected)
        } else {
            Expected::Capture
        };
        match self.io.send(Job::Save {
            directory: Some(self.session.directory.clone()),
            source: self.session.target.clone(),
            snapshot: doc.snapshot(),
            path,
            expected,
        }) {
            Ok(()) => {
                self.saving = true;
                self.saved = false;
                self.status = tr!(editing.validating_saving_background).into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    pub fn save_expectation(&self, path: &Path) -> Expected {
        if self
            .session
            .target
            .as_deref()
            .is_some_and(|target| ra2_map_io::editor_io::same_destination(target, path))
        {
            Expected::Exact(self.session.expected)
        } else {
            Expected::Capture
        }
    }
    fn set_playtest_status(&mut self, message: String) {
        self.playtest_status.clone_from(&message);
        self.status = message;
    }
    pub fn play(&mut self) {
        if !self.check_property_draft() {
            self.playtest_status.clone_from(&self.status);
            return;
        }
        if !self.can_start_playtest() || self.gesture_active() {
            return;
        }
        if let Some(doc) = &self.session.document {
            let job = Job::Play {
                options: self.play_options.clone(),
                snapshot: doc.snapshot(),
                exe: PathBuf::from(&self.executable),
                directory: self.session.directory.clone(),
                source: self.session.target.clone(),
                root: self.io.root.clone(),
            };
            if let Err(error) = self.reserve_playtest() {
                self.set_playtest_status(error.to_string());
                return;
            }
            if let Err(error) = self.io.send(job) {
                self.accept_playtest_result(Err(error));
            }
        }
    }
    pub fn reserve_playtest(&mut self) -> Result<()> {
        ensure!(
            self.playtest_tracking.len() < 200,
            tr!(editing.playtest_history_full_clear_finished_records)
        );
        ensure!(
            !self.playtest_recovery_pending,
            tr!(editing.wait_playtest_recovery_check_finish)
        );
        if let Some(error) = &self.playtest_recovery_error {
            anyhow::bail!(tr!(
                editing.playtest_recovery_needs_attention_error,
                error = error
            ));
        }
        ensure!(
            !self.launching && !self.has_active_playtest(),
            tr!(editing.playtest_starting_running)
        );
        self.launching = true;
        self.playtest_status.clear();
        Ok(())
    }
    pub fn accept_playtest_result(&mut self, result: Result<PlayProcess>) {
        self.launching = false;
        match result {
            Ok(mut process) => {
                if let Some(tracking) = process.tracking.take() {
                    self.playtest_tracking
                        .insert(process.runtime.launch_id.clone(), tracking);
                }
                self.set_playtest_status(tr!(
                    editing.playtest_launched_log,
                    arg0 = process.folder.display()
                ));
                self.last_playtest = Some(process.runtime.clone());
                self.process = Some(process);
            }
            Err(error) => {
                self.set_playtest_status(tr!(editing.playtest_failed_e, e = format!("{error:#}")));
                // A spawn failure can still leave a durable terminal record.
                // Bring it back into the same GUI and MCP cleanup list.
                if !self.playtest_recovery_pending
                    && let Err(error) = self.recheck_playtests()
                {
                    self.playtest_scan_error = Some(format!("{error:#}"));
                    self.update_playtest_recovery_warning();
                }
            }
        }
    }
    pub fn playtest_runtime(&self) -> Option<&ra2_map_io::playtest_runtime::Runtime> {
        let current = self.process.as_ref().map(|process| &process.runtime);
        #[cfg(windows)]
        let current =
            current.or_else(|| self.recovered_playtests.first().map(|(runtime, _)| runtime));
        current.or(self.last_playtest.as_ref())
    }
    pub fn has_active_playtest(&self) -> bool {
        let active = self.process.is_some();
        #[cfg(windows)]
        let active = active || !self.recovered_playtests.is_empty();
        active
    }
    pub fn can_start_playtest(&self) -> bool {
        self.playtest_tracking.len() < 200
            && !self.launching
            && !self.has_active_playtest()
            && !self.playtest_recovery_pending
            && self.playtest_recovery_error.is_none()
    }
    pub fn set_playtest_recovery_status(&mut self, pending: bool, error: Option<String>) {
        self.playtest_recovery_pending = pending;
        self.playtest_recovery_error = error;
    }
    pub fn take_playtest_recovery_retry(&mut self) -> bool {
        std::mem::take(&mut self.playtest_recovery_retry)
    }
    pub fn playtest_records(&self) -> Vec<ra2_map_io::playtest_recovery::SavedLaunch> {
        self.playtest_tracking
            .values()
            .map(|tracking| tracking.saved().clone())
            .collect()
    }
    pub fn playtest_record_status(&self, launch_id: &str) -> Option<(bool, Option<&str>)> {
        let observed = self
            .playtest_observations()
            .into_iter()
            .find(|runtime| runtime.launch_id == launch_id);
        self.playtest_tracking.get(launch_id).map(|tracking| {
            (
                tracking.is_saved()
                    && observed
                        .as_ref()
                        .is_none_or(|runtime| tracking.saved().runtime.as_ref() == Some(runtime)),
                tracking.error(),
            )
        })
    }
    pub fn playtest_recovery_check_pending(&self) -> bool {
        self.playtest_recovery_pending
    }
    pub fn playtest_recovery_error(&self) -> Option<&str> {
        self.playtest_recovery_error.as_deref()
    }
    pub fn playtest_forget_status(&self, launch_id: &str) -> (bool, Option<&str>) {
        match self.playtest_forgetting.get(launch_id) {
            Some(error) => (error.is_none(), error.as_deref()),
            None => (false, None),
        }
    }
    pub fn take_forgotten_playtests(&mut self) -> Vec<String> {
        std::mem::take(&mut self.playtest_forgotten)
    }
    pub fn forget_playtest(&mut self, client: &str, launch_id: &str) -> Result<()> {
        ensure!(
            !self.playtest_recovery_pending,
            tr!(editing.wait_playtest_recovery_check_finish)
        );
        ensure!(
            !self.playtest_forget_status(launch_id).0,
            tr!(editing.playtest_record_being_cleared)
        );
        let tracking = self
            .playtest_tracking
            .get(launch_id)
            .filter(|tracking| tracking.saved().client == client)
            .context(tr!(editing.playtest_record_missing_belongs_another))?;
        ensure!(
            self.playtest_record_status(launch_id)
                .is_some_and(|(saved, _)| saved),
            tr!(editing.wait_final_playtest_status_saved)
        );
        let removal = tracking.removal()?;
        self.io.send(Job::PlaytestForget(removal))?;
        self.playtest_forgetting.insert(launch_id.into(), None);
        Ok(())
    }
    pub fn dismiss_uncertain_playtest(&mut self, client: &str, launch_id: &str) -> Result<()> {
        ensure!(
            !self.playtest_recovery_pending && self.playtest_scan_error.is_none(),
            tr!(editing.finish_recovery_check_before_resolving)
        );
        let row = self
            .playtest_recovery_notices
            .iter_mut()
            .find(|(saved, status, _)| {
                saved.client == client && saved.launch_id == launch_id && status == "uncertain"
            })
            .context(tr!(editing.no_matching_unresolved_launch_record))?;
        self.playtest_tracking
            .get_mut(launch_id)
            .context(tr!(editing.editor_does_not_hold_lock_record))?
            .dismiss_uncertain()?;
        row.1 = "resolving".into();
        row.2 = Some(tr!(editing.saving_resolution).into());
        self.update_playtest_recovery_warning();
        Ok(())
    }
    fn update_playtest_recovery_warning(&mut self) {
        self.playtest_recovery_error = self.playtest_scan_error.clone().or_else(|| {
            self.playtest_recovery_notices
                .iter()
                .find(|(_, status, _)| {
                    matches!(status.as_str(), "uncertain" | "unavailable" | "resolving")
                })
                .map(|(_, _, error)| {
                    error
                        .clone()
                        .unwrap_or_else(|| tr!(editing.previous_playtest_needs_review).into())
                })
        });
    }
    pub fn retry_playtest_records(&mut self) {
        for tracking in self.playtest_tracking.values_mut() {
            tracking.retry();
        }
    }
    pub fn playtest_recovery_notices(
        &self,
    ) -> &[(
        ra2_map_io::playtest_recovery::SavedLaunch,
        String,
        Option<String>,
    )] {
        &self.playtest_recovery_notices
    }
    pub fn recheck_playtests(&mut self) -> Result<()> {
        ensure!(
            !self.playtest_forgetting.values().any(Option::is_none),
            tr!(editing.wait_playtest_record_cleanup_finish)
        );
        ensure!(
            !self.playtest_recovery_pending,
            tr!(editing.playtest_recovery_check_progress)
        );
        ensure!(
            !self
                .playtest_recovery_notices
                .iter()
                .any(|(_, status, _)| status == "resolving"),
            tr!(editing.wait_playtest_record_resolution_saved)
        );
        for (saved, status, _) in &self.playtest_recovery_notices {
            if matches!(status.as_str(), "uncertain" | "unavailable") {
                self.playtest_tracking.remove(&saved.launch_id);
            }
        }
        let retained = self
            .playtest_tracking
            .values()
            .map(|tracking| {
                (
                    tracking.saved().client.clone(),
                    tracking.saved().launch_id.clone(),
                )
            })
            .collect();
        self.io.send(Job::PlaytestScan { retained })?;
        self.playtest_recovery_pending = true;
        Ok(())
    }
    fn accept_recovered_playtests(
        &mut self,
        rows: Vec<ra2_map_io::playtest_recovery::RecoveredLaunch>,
    ) {
        self.playtest_scan_error = None;
        self.playtest_recovery_notices.clear();
        for mut row in rows {
            if let Some(tracking) = row.tracking.take() {
                self.playtest_tracking
                    .insert(row.saved.launch_id.clone(), tracking);
            }
            #[cfg(windows)]
            if let Some(process) = row.process.take()
                && let Some(runtime) = row.saved.runtime.clone()
                && let Err(error) = self.adopt_playtest(runtime, process)
            {
                row.status = "unavailable".into();
                row.error = Some(format!("{error:#}"));
            }
            if matches!(row.status.as_str(), "exited" | "failed")
                && let Some(runtime) = row.saved.runtime.clone()
            {
                self.remember_playtest(runtime);
            }
            self.playtest_recovery_notices
                .push((row.saved, row.status, row.error));
        }
        self.update_playtest_recovery_warning();
    }
    fn checkpoint_playtests(&mut self, ctx: &egui::Context) {
        for runtime in self.playtest_observations() {
            if let Some(tracking) = self.playtest_tracking.get_mut(&runtime.launch_id) {
                tracking.observe(&runtime);
            }
        }
        for (id, tracking) in &mut self.playtest_tracking {
            if let Some(checkpoint) = tracking.checkpoint() {
                let revision = checkpoint.revision;
                if let Err(error) = self.io.send(Job::PlaytestCheckpoint(checkpoint)) {
                    tracking.acknowledge(revision, Err(error));
                    self.status = tr!(editing.failed_save_playtest_record_id, id = id);
                }
            }
            if !tracking.is_saved() && tracking.error().is_none() {
                ctx.request_repaint_after(Duration::from_millis(25));
            }
        }
    }
    pub fn playtest_observations(&self) -> Vec<ra2_map_io::playtest_runtime::Runtime> {
        let mut values: Vec<_> = self
            .process
            .iter()
            .map(|process| process.runtime.clone())
            .collect();
        #[cfg(windows)]
        values.extend(
            self.recovered_playtests
                .iter()
                .map(|(runtime, _)| runtime.clone()),
        );
        values.extend(self.playtest_history.iter().cloned());
        values
    }
    fn remember_playtest(&mut self, runtime: ra2_map_io::playtest_runtime::Runtime) {
        self.last_playtest = Some(runtime.clone());
        self.playtest_history
            .retain(|previous| previous.launch_id != runtime.launch_id);
        if self.playtest_history.len() >= 24 {
            self.playtest_history.pop_front();
        }
        self.playtest_history.push_back(runtime);
    }
    #[cfg(windows)]
    pub fn adopt_playtest(
        &mut self,
        runtime: ra2_map_io::playtest_runtime::Runtime,
        process: ra2_map_io::playtest_runtime::RecoveredProcess,
    ) -> Result<()> {
        ensure!(
            self.recovered_playtests.len() < 24,
            tr!(editing.too_many_recovered_playtest_process_handles)
        );
        ensure!(
            !self
                .playtest_observations()
                .iter()
                .any(|other| other.launch_id == runtime.launch_id),
            tr!(editing.playtest_being_tracked)
        );
        self.recovered_playtests.push((runtime, process));
        Ok(())
    }
    pub fn stop_playtest(&mut self, launch_id: &str) -> Result<()> {
        if let Some(process) = self
            .process
            .as_mut()
            .filter(|process| process.runtime.launch_id == launch_id)
        {
            process.runtime.stop(&mut process.child)?;
            self.last_playtest = Some(process.runtime.clone());
            Ok(())
        } else {
            #[cfg(windows)]
            if let Some((runtime, process)) = self
                .recovered_playtests
                .iter_mut()
                .find(|(runtime, _)| runtime.launch_id == launch_id)
            {
                runtime.stop(process)?;
                self.last_playtest = Some(runtime.clone());
                return Ok(());
            }
            ensure!(
                self.playtest_history
                    .iter()
                    .chain(self.last_playtest.iter())
                    .any(|runtime| runtime.launch_id == launch_id && runtime.phase == "exited"),
                tr!(editing.no_matching_playtest_launched_editor)
            );
            Ok(())
        }
    }
    pub fn discard_recovery(&mut self) {
        if let Some(path) = &self.session.recovery {
            let _ = self.io.send(Job::Discard(path.clone()));
        }
    }
    pub fn shortcuts(&mut self, ctx: &egui::Context, scene: &MapScene) {
        if ctx.text_edit_focused() || crate::form_edit::popup_open(ctx) {
            return;
        }
        let (undo, redo, cancel, delete) = ctx.input(|i| {
            (
                i.modifiers.command && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                i.modifiers.command
                    && (i.key_pressed(egui::Key::Y)
                        || (i.modifiers.shift && i.key_pressed(egui::Key::Z))),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Delete),
            )
        });
        if cancel {
            self.cancel_operation(scene);
            return;
        }
        if undo || redo {
            self.history(redo, scene);
        }
        self.polyline_shortcuts(ctx, scene);
        self.tool_shortcuts(ctx);
        self.terrain_placement_shortcuts(ctx, scene);
        if self.gesture_active() {
            if delete {
                self.status = tr!(editing.finish_cancel_current_stroke_before_deleting).into();
            }
            return;
        }
        let region_action = ctx.input(|i| {
            if i.events.iter().any(|e| matches!(e, egui::Event::Copy))
                || i.modifiers.command && i.key_pressed(egui::Key::C)
            {
                Some(region_edit::Action::Copy)
            } else if i.events.iter().any(|e| matches!(e, egui::Event::Cut))
                || i.modifiers.command && i.key_pressed(egui::Key::X)
            {
                Some(region_edit::Action::Cut)
            } else if i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)))
                || i.modifiers.command && i.key_pressed(egui::Key::V)
            {
                Some(region_edit::Action::Paste)
            } else if i.modifiers.command && i.key_pressed(egui::Key::D) {
                Some(region_edit::Action::Clone)
            } else {
                None
            }
        });
        if let Some(action) = region_action {
            let pasted = ctx.input(|i| {
                i.events.iter().find_map(|e| {
                    if let egui::Event::Paste(text) = e {
                        Some(text.clone())
                    } else {
                        None
                    }
                })
            });
            if let Some(text) = pasted
                && let Err(e) = self.import_region_clipboard(&text)
            {
                self.status = e.to_string();
                return;
            }
            self.region_action(scene, action);
            if matches!(action, region_edit::Action::Copy | region_edit::Action::Cut) {
                self.export_region_clipboard(ctx);
            }
        }
        if delete {
            if self.tool == Tool::Region && !self.gesture.region.cells.is_empty() {
                self.region_action(scene, region_edit::Action::Delete);
            } else {
                self.delete(scene);
            }
        }
    }
    pub fn history(&mut self, redo: bool, scene: &MapScene) {
        if self.cancel_active(scene) {
            return;
        }
        if self.object_properties_dirty() {
            self.select(self.selected);
            self.status = tr!(editing.property_input_canceled_map_history).into();
            return;
        }
        self.gesture.cancel();
        if let Some(doc) = &mut self.session.document {
            let action = doc
                .history_display_name(redo)
                .unwrap_or_default()
                .to_owned();
            let spatial = doc
                .pending_targets()
                .chain(doc.history_targets(redo))
                .any(|target| {
                    matches!(
                        target,
                        Target::Record(_) | Target::Terrain(_) | Target::Overlay(_)
                    )
                });
            let baseline = doc.base.clone();
            let changed = if redo { doc.redo() } else { doc.undo() };
            let structural = !Arc::ptr_eq(&baseline, &doc.base);
            if changed {
                if structural {
                    self.structural_changed(scene);
                } else {
                    self.changed(scene, spatial);
                }
                self.select(self.selected);
                self.status = if redo {
                    tr!(editing.redone_action, action = action)
                } else {
                    tr!(editing.undone_action, action = action)
                };
            } else {
                self.status = if redo {
                    tr!(editing.nothing_redo)
                } else {
                    tr!(editing.nothing_undo)
                }
                .into();
            }
        }
    }
    fn changed(&mut self, scene: &MapScene, spatial: bool) {
        self.refresh = true;
        self.session.lifecycle.edited();
        if spatial {
            self.cache(scene);
        }
    }
    pub fn structural_changed(&mut self, scene: &MapScene) {
        self.queue_structural_refresh();
        self.cache(scene);
    }
    /// Structural replacement blocks tools until its new scene is published.
    /// Let that publication rebuild caches against the matching geometry once.
    pub fn queue_structural_refresh(&mut self) {
        self.structural_refresh = true;
        self.gesture.reset_document();
        self.select(None);
        self.refresh = true;
        self.session.lifecycle.edited();
    }
    pub fn commit(&mut self, scene: &MapScene, name: impl Into<HistoryName>) {
        self.apply_pending_symmetry(scene);
        if let Some(doc) = &mut self.session.document {
            let spatial = doc.pending_targets().any(|target| {
                matches!(
                    target,
                    Target::Record(_) | Target::Terrain(_) | Target::Overlay(_)
                )
            });
            if doc.commit(name) {
                self.changed(scene, spatial);
            }
        }
    }
    fn delete(&mut self, scene: &MapScene) {
        if !self.check_property_draft() {
            return;
        }
        let offset = self.symmetry_offset(scene);
        if let (Some(doc), Some(id)) = (&mut self.session.document, self.selected) {
            if self.records.get(&id).and_then(Record::cell).is_some() {
                self.gesture.pending_symmetry = Some((self.symmetry, offset, Tool::Erase));
            }
            let result =
                object_commands::delete_records(doc, scene, &BTreeSet::from([id]), self.auto_walls);
            match result {
                Ok(()) => {
                    self.selected = None;
                    self.commit(scene, crate::i18n::source!(editing.delete_object_waypoint));
                }
                Err(e) => {
                    self.gesture.pending_symmetry = None;
                    self.status = e.to_string();
                }
            }
        }
    }
    pub fn publish_map(&mut self) {
        if self.saving || self.exporting || self.gesture_active() || !self.check_property_draft() {
            return;
        }
        let Some(doc) = &self.session.document else {
            return;
        };
        let stem = self
            .session
            .target
            .as_deref()
            .unwrap_or_else(|| Path::new(&self.session.name))
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("map");
        let Some(mut path) = rfd::FileDialog::new()
            .set_title(tr!(common.publish_map))
            .add_filter(tr!(editing.zip_archive), &["zip"])
            .set_file_name(format!("{stem}.zip"))
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("zip");
            if path.exists() {
                self.status = tr!(editing.zip_exists_select_full_filename_replace).into();
                return;
            }
        }
        match self.io.send(Job::PublishZip {
            snapshot: doc.snapshot(),
            directory: self.session.directory.clone(),
            source: self.session.target.clone(),
            path,
        }) {
            Ok(()) => {
                self.exporting = true;
                self.status = tr!(editing.packaging_map_additional_assets).into();
            }
            Err(error) => self.status = error.to_string(),
        }
    }
    pub fn export_preview_png(&mut self, bytes: &[u8]) {
        if self.exporting {
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(tr!(editing.png_image), &["png"])
            .set_file_name("map-preview.png")
            .save_file()
        {
            match self.io.send(Job::ExportPreview {
                bytes: Arc::from(bytes),
                path,
            }) {
                Ok(()) => {
                    self.exporting = true;
                    self.status = tr!(editing.exporting_map_thumbnail_background).into();
                }
                Err(e) => self.status = e.to_string(),
            }
        }
    }
    pub fn export_hd_preview_png(&mut self) {
        if !self.check_property_draft() {
            return;
        }
        if self.exporting || self.gesture_active() {
            return;
        }
        let Some(doc) = &self.session.document else {
            return;
        };
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(tr!(editing.png_image), &["png"])
            .set_file_name("map-preview-hd.png")
            .save_file()
        {
            match self.io.send(Job::ExportHdPreview {
                snapshot: doc.snapshot(),
                directory: self.session.directory.clone(),
                source: self.session.target.clone(),
                path,
                exe: PathBuf::from(&self.executable),
            }) {
                Ok(()) => {
                    self.exporting = true;
                    self.status = tr!(editing.rendering_full_map_background).into();
                }
                Err(e) => self.status = e.to_string(),
            }
        }
    }
    pub fn markers(
        &mut self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
        pointer: Option<egui::Pos2>,
    ) -> Option<u64> {
        let world = camera.world_rect(rect);
        let zoom = camera.zoom;
        let document = self.session.document.as_ref();
        let project = |at: Cell| {
            let level = document
                .and_then(|d| d.terrain(at))
                .map_or(scene.source.header.level as u8, |v| v.level) as i8;
            let p = egui::pos2(
                (f32::from(at[0]) - f32::from(at[1])) * 30.,
                (f32::from(at[0]) + f32::from(at[1])) * 15. + 30. - f32::from(level) * 15.,
            );
            rect.min + (p - world.min) * zoom
        };
        for &at in &self.gesture.feedback {
            let p = project(at);
            if rect.expand(50.).contains(p) {
                let points = vec![
                    p + egui::vec2(0., -15.) * zoom,
                    p + egui::vec2(30., 0.) * zoom,
                    p + egui::vec2(0., 15.) * zoom,
                    p + egui::vec2(-30., 0.) * zoom,
                ];
                painter.add(egui::Shape::convex_polygon(
                    points,
                    Color32::from_rgba_unmultiplied(70, 220, 180, 55),
                    egui::Stroke::new(1., Color32::LIGHT_GREEN),
                ));
            }
        }
        let mut hit = None;
        let mut distance = 18. * 18.;
        let mut waypoint_hit = None;
        let mut waypoint_distance = 18. * 18.;
        for marker in &self.marker_cache.markers {
            let waypoint = marker.waypoint;
            if (waypoint && !self.layers[2]) || (!waypoint && !self.layers[1]) {
                continue;
            }
            let id = marker.id;
            let origin = rect.min + (marker.origin - world.min) * zoom;
            let slot = usize::from(self.layers[1]) * marker.slots[0]
                + usize::from(self.layers[2]) * marker.slots[1];
            let p = origin - egui::vec2(0., slot as f32 * 18.);
            let image = marker.image.as_ref();
            let image_rect = marker.image_rect.map(|bounds| {
                egui::Rect::from_min_size(
                    rect.min + (bounds.min - world.min) * zoom,
                    bounds.size() * zoom,
                )
            });
            if !rect.expand(30.).contains(p)
                && image_rect.is_none_or(|image| !image.intersects(rect))
            {
                continue;
            }
            let selected = self.selected == Some(id);
            let color = if selected {
                Color32::WHITE
            } else if waypoint {
                Color32::from_rgb(90, 225, 255)
            } else {
                Color32::from_rgb(255, 160, 70)
            };
            let r = if waypoint { 8. } else { 5. };
            if p != origin {
                painter.line_segment(
                    [origin, p],
                    egui::Stroke::new(0.7, color.gamma_multiply(0.5)),
                );
            }
            if !waypoint
                && let (Some(image), Some(target)) = (image, image_rect)
                && let Some(pointer) = pointer.filter(|p| target.contains(*p))
            {
                let pixel = (pointer - target.min) / zoom;
                let offset =
                    ((pixel.y as usize * image.info.width as usize + pixel.x as usize) * 4) + 3;
                if image.rgba.get(offset).is_some_and(|a| *a != 0) {
                    hit = Some(id);
                    distance = 0.;
                }
            }
            let hovered = hit == Some(id)
                || pointer.is_some_and(|pointer| pointer.distance_sq(p) < 18. * 18.);
            if waypoint || image.is_none() || selected || hovered {
                painter.circle_filled(p, r, Color32::from_black_alpha(210));
                painter.circle_stroke(p, r, egui::Stroke::new(1.5, color));
            }
            if waypoint || selected || hovered || image.is_none() && zoom > 0.30 {
                painter.text(
                    p + egui::vec2(9., -3.),
                    egui::Align2::LEFT_BOTTOM,
                    &marker.label,
                    egui::FontId::proportional(11.),
                    color,
                );
            }
            if let Some(pointer) = pointer {
                let d = pointer.distance_sq(p);
                if waypoint && (d < waypoint_distance || (d == waypoint_distance && selected)) {
                    waypoint_distance = d;
                    waypoint_hit = Some(id);
                }
                if d < distance || (d == distance && selected) {
                    distance = d;
                    hit = Some(id);
                }
            }
        }
        // Waypoint handles are drawn over sprites and must remain clickable
        // when a unit or building occupies the same screen position.
        if waypoint_hit.is_some() {
            return waypoint_hit;
        }
        if let Some(pointer) = pointer {
            if let Some(id) = scene
                .visual
                .sample(camera.world_point(rect, pointer), self.view_options())
                .1
            {
                hit = self.marker_cache.owners.get(&id).copied();
            } else if distance == 0. {
                hit = None;
            }
        }
        hit
    }
}
mod cliff_edit;
mod editing_ui;
mod fill_edit;
mod flatten_edit;
pub(crate) mod height_edit;
mod object_brush;
pub(crate) use object_brush::{BrushVisit, brush_segment, brush_visit};
mod terrain_ui;
mod tool_palette;

pub(crate) mod region_edit;

pub(crate) mod object_commands;
pub(crate) mod object_edit;

mod object_markers;

pub(crate) mod tunnel_edit;
