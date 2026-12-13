//! Authoring tools and map object appearances with selection overlays.
use crate::i18n::tr;
use crate::{
    document::{Cell, MapDocument, Record, Target, TerrainValue, Value, cell_line},
    editor_io::{Done, EditorIo, Expected, Job, PlayProcess, RecoveryEntry, RecoveryMeta, Stamp},
    map::MapScene,
};
use anyhow::{Context, Result, ensure};
use brush_stroke::{BrushStroke, StrokeSettings};
use eframe::egui::{self, Color32};
use erase_edit::EraseLayers;
use ra2_map_scene::terrain_tools::{self, TerrainMode};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use vera20k_core::map::cell_index::MAX_CELL_SIDE;

const MAX_BRUSH_SIZE: u16 = 50;

pub use symmetry::SymmetryMode;
mod symmetry;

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
        match self {
            Self::Select => tr!("选择"),
            Self::Region => tr!("区域选择"),
            Self::Paste => tr!("粘贴区域"),
            Self::RegionMove => tr!("移动区域"),
            Self::Clone => tr!("克隆对象"),
            Self::Terrain => tr!("地形"),
            Self::Ore => tr!("矿石"),
            Self::Gems => tr!("宝石"),
            Self::Overlay => tr!("覆盖物"),
            Self::Erase => tr!("擦除"),
            Self::Place => tr!("放置对象"),
            Self::Move => tr!("移动选中对象"),
            Self::Waypoint => tr!("起点 / 航点"),
            Self::Pick => tr!("吸取地形"),
            Self::Tunnel => tr!("隧道"),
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
mod erase_edit;
mod gesture;
mod persistence;
use symmetry::SymmetryOffsets;
pub mod interaction;
mod playtest_ui;
pub use playtest_ui::SPEEDS;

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
    region: region_edit::RegionEdit,
    tunnel_edit: tunnel_edit::TunnelEdit,
    plateau: cliff_edit::PlateauEdit,
    fill: fill_edit::FillEdit,
    fill_style: fill_edit::FillStyle,
    fill_brush_size: u16,
    flatten: flatten_edit::FlattenEdit,
    height_edit: height_edit::HeightEdit,
    object_brush: object_brush::ObjectBrush,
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
    picking_height: bool,
    pub template_level: Option<u8>,
    terrain_hover: Option<Cell>,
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
    pub overlay_id: u8,
    pub section: String,
    pub type_id: String,
    pub owner: String,
    pub waypoint: u32,
    pub selected: Option<u64>,
    pub(crate) records: BTreeMap<u64, Record>,
    pub(super) marker_cache: object_markers::MarkerCache,
    pub(crate) visual_revision: u64,
    pub(crate) overlays: HashMap<Cell, (u8, u8)>,
    pub stroking: bool,
    pub feedback: BTreeSet<Cell>,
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

    pub fn overlays(&self) -> &HashMap<Cell, (u8, u8)> {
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
            region: Default::default(),
            tunnel_edit: Default::default(),
            plateau: Default::default(),
            fill: Default::default(),
            fill_style: Default::default(),
            fill_brush_size: 3,
            flatten: Default::default(),
            height_edit: Default::default(),
            object_brush: Default::default(),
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
            picking_height: false,
            template_level: None,
            terrain_hover: None,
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
            stroking: false,
            feedback: BTreeSet::new(),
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
        })
    }
    pub fn attach(&mut self, scene: &MapScene) {
        self.height_edit.cancel();
        self.flatten.cancel();
        self.picking_height = false;
        self.plateau.cancel();
        self.fill.cancel();
        self.object_brush.cancel();
        self.region = Default::default();
        self.tunnel_edit = Default::default();
        self.ui_state.textures.clear();
        self.ui_state.template_textures.clear();
        self.ui_state.terrain_group = None;
        self.template_level = None;
        self.terrain_hover = None;
        self.cliff_repair_base = 0;
        self.plateau_cut_method = Default::default();
        self.cliff_cut = Default::default();
        self.session.name = scene.source.name.clone();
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
        self.session.target = Path::new(&scene.source.name)
            .is_file()
            .then(|| PathBuf::from(&scene.source.name));
        self.session.expected = self
            .session
            .target
            .as_ref()
            .map(|_| Stamp::bytes(scene.source.bytes()));
        self.selected = None;
        self.tool = Tool::Select;
        self.gesture.move_press = None;
        self.brush = 0;
        self.stroking = false;
        self.feedback.clear();
        self.gesture.stroke = None;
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
    pub fn restore(
        &mut self,
        base: Arc<crate::document::Baseline>,
        meta: RecoveryMeta,
        path: PathBuf,
    ) {
        self.plateau.cancel();
        self.fill.cancel();
        self.object_brush.cancel();
        self.region = Default::default();
        self.tunnel_edit = Default::default();
        self.session.name = meta.name.clone();
        let mut doc = MapDocument::new(base);
        doc.saved_state = None;
        doc.resource_profile = meta.resource_profile.clone();
        self.session.document = Some(doc);
        self.session.directory = meta.directory;
        self.session.target = meta.target;
        self.session.expected = meta.expected;
        self.session.recovery = Some(path.clone());
        self.recoveries.retain(|e| e.path != path);
        self.session.lifecycle.restored();
        self.selected = None;
        self.records.clear();
        self.gesture.move_press = None;
        self.marker_cache = Default::default();
        self.overlays.clear();
        self.stroking = false;
        self.feedback.clear();
        self.refresh = true;
        self.session.lifecycle.edited();
        self.status = tr!("已恢复快照；请确认后保存。恢复不包含崩溃前的撤销历史。").into();
    }
    pub fn mark_new(&mut self) {
        if let Some(doc) = &mut self.session.document {
            doc.saved_state = None;
        }
        self.session.target = None;
        self.session.expected = None;
        self.session.lifecycle.edited();
        self.status = tr!("已新建地图；Ctrl+S 选择保存位置。").into();
    }
    pub fn cache(&mut self, scene: &MapScene) {
        self.region.invalidate_preview();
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
                if value.0 != 255 {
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
        name: &str,
        edit: impl FnOnce(&mut MapDocument) -> Result<R>,
    ) -> Result<R> {
        let document = self
            .session
            .document
            .as_mut()
            .context(tr!("没有可编辑地图"))?;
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
        let (changed, value) = {
            let document = self
                .session
                .document
                .as_mut()
                .context(tr!("没有可编辑地图"))?;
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
                    self.status = tr!(
                        "后台文件任务意外结束；请检查目标文件并重启编辑器后重试：{error}",
                        error = format!("{error:#}")
                    );
                    break;
                }
            };
            match done {
                Done::Export { path, result } => {
                    self.exporting = false;
                    self.status = match result {
                        Ok(size) => tr!(
                            "已导出 {arg0}×{arg1}：{arg2}",
                            arg0 = size[0],
                            arg1 = size[1],
                            arg2 = path.display()
                        ),
                        Err(e) => tr!("导出失败：{e}", e = format!("{:#}", e)),
                    };
                }
                Done::Scan(result) => match result {
                    Ok(entries) => self.recoveries = entries,
                    Err(e) => self.status = tr!("扫描恢复快照失败：{e}", e = format!("{:#}", e)),
                },
                Done::Save {
                    document,
                    state,
                    path,
                    result,
                } => {
                    self.saving = false;
                    match result {
                        Ok(saved) => {
                            if self.session.lifecycle.saved(
                                self.session.document.as_mut(),
                                document,
                                state,
                            ) {
                                let still_dirty = self.dirty();
                                self.session.target = Some(path.clone());
                                self.session.name = path.display().to_string();
                                self.session.expected = Some(saved.stamp);
                                self.saved = true;
                                self.status = tr!(
                                    "已保存：{arg0}{arg1}",
                                    arg0 = path.display(),
                                    arg1 = if still_dirty {
                                        tr!("（仍有较新的修改）")
                                    } else {
                                        ""
                                    }
                                );
                                if let Some(warning) = saved.warning {
                                    self.status.push_str(&tr!("；{warning}", warning = warning));
                                }
                                if let Some(path) = &self.session.recovery {
                                    let _ = self.io.send(Job::Discard(path.clone()));
                                }
                            }
                        }
                        Err(e) => self.status = tr!("保存失败：{e}", e = format!("{:#}", e)),
                    }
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
                        self.status = tr!("自动恢复快照失败：{e}", e = format!("{:#}", e));
                    }
                },
                Done::Restore { path, result } => match result {
                    Ok((base, meta)) => self.restored = Some((base, meta, path)),
                    Err(e) => self.status = tr!("恢复失败：{e}", e = format!("{:#}", e)),
                },
                Done::Discard(result) => {
                    if let Err(e) = result {
                        self.status = tr!("删除恢复快照失败：{e}", e = format!("{:#}", e));
                    }
                }
                Done::Play(result) => {
                    self.launching = false;
                    match result {
                        Ok(process) => {
                            self.status =
                                tr!("试玩已启动；日志：{arg0}", arg0 = process.folder.display());
                            self.process = Some(process);
                        }
                        Err(e) => self.status = tr!("试玩失败：{e}", e = format!("{:#}", e)),
                    }
                }
            }
        }
        if let Some(process) = &mut self.process {
            match process.child.try_wait() {
                Ok(Some(code)) => {
                    self.status = tr!(
                        "试玩退出 {code}；日志：{arg0}",
                        code = code,
                        arg0 = process.folder.display()
                    );
                    self.process = None;
                }
                Err(e) => self.status = tr!("读取试玩进程状态失败：{e}", e = e),
                Ok(None) => {}
            }
        }
        if !self.dirty() && self.session.lifecycle.became_clean() {
            self.discard_recovery();
        }
        if let Some(doc) = self.session.document.as_ref().filter(|doc| {
            self.session.lifecycle.recovery_due(
                doc.id,
                doc.state_id,
                self.dirty(),
                self.stroking,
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
        if !self.check_property_draft() || self.saving || self.stroking {
            return;
        }
        let ask = as_new || self.session.target.is_none();
        let path = if ask {
            rfd::FileDialog::new()
                .add_filter(tr!("YR 地图"), &["yrm", "map"])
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

    pub fn save_to(&mut self, path: PathBuf) {
        if !self.check_property_draft() || self.saving || self.stroking {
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
                self.status = tr!("正在后台校验并保存…").into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    pub fn play(&mut self) {
        if !self.check_property_draft() {
            return;
        }
        if self.launching || self.process.is_some() || self.stroking {
            return;
        }
        if let Some(doc) = &self.session.document {
            match self.io.send(Job::Play {
                options: self.play_options.clone(),
                snapshot: doc.snapshot(),
                exe: PathBuf::from(&self.executable),
                directory: self.session.directory.clone(),
                source: self.session.target.clone(),
                root: self.io.root.clone(),
            }) {
                Ok(()) => self.launching = true,
                Err(e) => self.status = e.to_string(),
            }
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
        if self.stroking {
            if delete {
                self.status = tr!("请先完成或取消当前一笔，再删除选择。").into();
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
            if self.tool == Tool::Region && !self.region.cells.is_empty() {
                self.region_action(scene, region_edit::Action::Delete);
            } else {
                self.delete(scene);
            }
        }
    }
    pub fn history(&mut self, redo: bool, scene: &MapScene) {
        self.gesture.pending_symmetry = None;
        self.gesture.move_press = None;
        if self.cancel_active(scene) {
            return;
        }
        if self.object_properties_dirty() {
            self.select(self.selected);
            self.status = tr!("已取消当前属性输入；地图历史未改变。").into();
            return;
        }
        self.plateau.cancel();
        self.fill.cancel();
        self.object_brush.cancel();
        self.region.cancel();
        self.tunnel_edit.cancel_draft();
        self.stroking = false;
        self.feedback.clear();
        self.gesture.stroke = None;
        if let Some(doc) = &mut self.session.document {
            let name = if redo {
                doc.redo_name()
            } else {
                doc.undo_name()
            }
            .map(str::to_owned);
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
                self.status = tr!(
                    "已{arg0}：{arg1}",
                    arg0 = if redo { tr!("重做") } else { tr!("撤销") },
                    arg1 = name.unwrap_or_default()
                );
            } else {
                self.status = tr!(
                    "没有可{arg0}的操作。",
                    arg0 = if redo { tr!("重做") } else { tr!("撤销") }
                );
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
        self.region = Default::default();
        self.plateau.cancel();
        self.fill.cancel();
        self.object_brush.cancel();
        self.tunnel_edit = Default::default();
        self.select(None);
        self.refresh = true;
        self.session.lifecycle.edited();
    }
    pub fn commit(&mut self, scene: &MapScene, name: &str) {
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
            let result = (|| -> Result<()> {
                let cells = doc
                    .record(id)
                    .filter(|r| r.section == "Structures" && self.auto_walls)
                    .map(|r| ra2_map_scene::placement::footprint(scene, r))
                    .transpose()?;
                doc.atomic(|doc| {
                    doc.set(Target::Record(id), None)?;
                    if let Some(cells) = cells {
                        terrain_tools::connect_walls(doc, scene, &cells.into_iter().collect())?;
                    }
                    Ok(())
                })
            })();
            match result {
                Ok(()) => {
                    self.selected = None;
                    self.commit(scene, "删除对象 / 航点");
                }
                Err(e) => {
                    self.gesture.pending_symmetry = None;
                    self.status = e.to_string();
                }
            }
        }
    }
    pub fn export_preview_png(&mut self, bytes: &[u8]) {
        if self.exporting {
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(tr!("PNG 图像"), &["png"])
            .set_file_name("map-preview.png")
            .save_file()
        {
            match self.io.send(Job::ExportPreview {
                bytes: Arc::from(bytes),
                path,
            }) {
                Ok(()) => {
                    self.exporting = true;
                    self.status = tr!("正在后台导出地图预览小图…").into();
                }
                Err(e) => self.status = e.to_string(),
            }
        }
    }
    pub fn export_hd_preview_png(&mut self) {
        if !self.check_property_draft() {
            return;
        }
        if self.exporting || self.stroking {
            return;
        }
        let Some(doc) = &self.session.document else {
            return;
        };
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(tr!("PNG 图像"), &["png"])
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
                    self.status = tr!("正在后台渲染完整地图…").into();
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
        for &at in &self.feedback {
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
mod height_edit;
mod object_brush;
mod terrain_ui;
mod tool_palette;

mod region_edit;

mod object_edit;

mod object_markers;

mod tunnel_edit;
