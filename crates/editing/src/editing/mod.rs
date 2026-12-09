//! Authoring tools and map object appearances with selection overlays.
use crate::i18n::tr;
use crate::{
    document::{Cell, MapDocument, Record, Target, TerrainValue, Value, cell_line},
    editor_io::{Done, EditorIo, Expected, Job, PlayProcess, RecoveryEntry, RecoveryMeta, Stamp},
    map::MapScene,
};
use anyhow::{Context, Result, ensure};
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

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum SymmetryMode {
    #[default]
    Off,
    Horizontal,
    Vertical,
}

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
#[derive(Clone, Copy)]
struct Stroke {
    tool: Tool,
    mode: TerrainMode,
    erase_layers: EraseLayers,
    brush: usize,
    radius: u16,
    lat: bool,
    smooth: bool,
    level: u8,
    height_change: terrain_tools::HeightChange,
    height_origin: Option<Cell>,
    height_connected: bool,
    height_steep: bool,
    height_vertices: bool,
    height_force: bool,
    walls: bool,
    overlay: u8,
    frame: u8,
    template_level: Option<u8>,
}
struct BrushSegment {
    document: crate::document::EditCheckpoint,
    cells: BTreeSet<Cell>,
    feedback: BTreeSet<Cell>,
}
mod erase_edit;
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
    document_name: String,
    pub doc: Option<MapDocument>,
    pub tool: Tool,
    pub symmetry: SymmetryMode,
    symmetry_offsets: [i16; 2],
    pending_symmetry: Option<(SymmetryMode, i16, Tool)>,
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
    brush_direction: crate::brush_direction::BrushDirection,
    brush_ctrl: bool,
    brush_shift: bool,
    brush_segment: Option<BrushSegment>,
    pub allow_overlap: bool,
    pub infantry_subcell: u8,
    property_extra: BTreeMap<usize, String>,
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
    pub auto_walls: bool,
    stroke: Option<Stroke>,
    stroke_cells: BTreeSet<Cell>,
    pub overlay_frame: u8,
    pub overlay_id: u8,
    pub section: String,
    pub type_id: String,
    pub owner: String,
    pub waypoint: u32,
    pub selected: Option<u64>,
    move_press: Option<Cell>,
    pub(crate) records: BTreeMap<u64, Record>,
    pub(super) marker_cache: object_markers::MarkerCache,
    pub(crate) visual_revision: u64,
    pub(crate) overlays: HashMap<Cell, (u8, u8)>,
    last: Option<Cell>,
    pub stroking: bool,
    pub feedback: BTreeSet<Cell>,
    pub refresh: bool,
    pub(crate) structural_refresh: bool,
    pub status: String,
    pub target: Option<PathBuf>,
    expected: Option<Stamp>,
    pub io: EditorIo,
    pub saving: bool,
    pub saved: bool,
    recovering: bool,
    last_edit: Instant,
    last_recovery: Option<(u64, u64)>,
    pub recovery: Option<PathBuf>,
    pub recoveries: Vec<RecoveryEntry>,
    pub restored: Option<(Arc<crate::document::Baseline>, RecoveryMeta, PathBuf)>,
    pub executable: String,
    pub process: Option<PlayProcess>,
    pub launching: bool,
    pub directory: PathBuf,
    property_owner: String,
    property_startup_owner: Option<u8>,
    property_startup_garrison: Option<String>,
    property_derelict: bool,
    property_type: String,
    property_waypoint: u32,
    property_health: u16,
    property_facing: u8,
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
        if self.tool == Tool::Erase { 50 } else { 5 }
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
            document_name: String::new(),
            doc: None,
            tool: Tool::Select,
            symmetry: SymmetryMode::Off,
            symmetry_offsets: [0; 2],
            pending_symmetry: None,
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
            brush_direction: Default::default(),
            brush_ctrl: false,
            brush_shift: false,
            brush_segment: None,
            allow_overlap: false,
            infantry_subcell: 0,
            property_extra: BTreeMap::new(),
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
            auto_walls: true,
            stroke: None,
            stroke_cells: BTreeSet::new(),
            overlay_frame: 11,
            overlay_id: 0,
            section: "Structures".into(),
            type_id: "GAPOWR".into(),
            owner: "Neutral".into(),
            waypoint: 0,
            selected: None,
            move_press: None,
            records: BTreeMap::new(),
            marker_cache: Default::default(),
            visual_revision: 0,
            overlays: HashMap::new(),
            last: None,
            stroking: false,
            feedback: BTreeSet::new(),
            refresh: false,
            structural_refresh: false,
            status: String::new(),
            target: None,
            expected: None,
            io: EditorIo::new(ctx, root)?,
            saving: false,
            saved: false,
            recovering: false,
            last_edit: Instant::now(),
            last_recovery: None,
            recovery: None,
            recoveries: vec![],
            restored: None,
            executable: String::new(),
            process: None,
            launching: false,
            directory: PathBuf::new(),
            property_owner: String::new(),
            property_startup_owner: None,
            property_startup_garrison: None,
            property_derelict: false,
            property_type: String::new(),
            property_waypoint: 0,
            property_health: 256,
            property_facing: 0,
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
        self.document_name = scene.source.name.clone();
        self.doc = if scene.images.is_empty() {
            None
        } else {
            scene
                .source
                .edit_base
                .as_ref()
                .ok()
                .map(|base| MapDocument::new(base.clone()))
        };
        if let Some(doc) = &mut self.doc {
            doc.resource_profile = Some(scene.revision.id());
        }
        self.target = Path::new(&scene.source.name)
            .is_file()
            .then(|| PathBuf::from(&scene.source.name));
        self.expected = self
            .target
            .as_ref()
            .map(|_| Stamp::bytes(scene.source.bytes()));
        self.selected = None;
        self.tool = Tool::Select;
        self.move_press = None;
        self.brush = 0;
        self.last = None;
        self.stroking = false;
        self.feedback.clear();
        self.stroke = None;
        self.brush_segment = None;
        self.stroke_cells.clear();
        self.refresh = false;
        self.status.clear();
        self.last_recovery = None;
        self.recovery = self
            .doc
            .as_ref()
            .map(|d| crate::editor_io::recovery_path(&self.io.root, d.id));
        if self.executable.is_empty() {
            self.executable = self.directory.join("vera20k.exe").display().to_string();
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
        self.document_name = meta.name.clone();
        let mut doc = MapDocument::new(base);
        doc.saved_state = None;
        doc.resource_profile = meta.resource_profile.clone();
        self.doc = Some(doc);
        self.directory = meta.directory;
        self.target = meta.target;
        self.expected = meta.expected;
        self.recovery = Some(path.clone());
        self.recoveries.retain(|e| e.path != path);
        self.last_recovery = None;
        self.selected = None;
        self.records.clear();
        self.move_press = None;
        self.marker_cache = Default::default();
        self.overlays.clear();
        self.stroking = false;
        self.feedback.clear();
        self.refresh = true;
        self.last_edit = Instant::now();
        self.status = tr!("已恢复快照；请确认后保存。恢复不包含崩溃前的撤销历史。").into();
    }
    pub fn mark_new(&mut self) {
        if let Some(doc) = &mut self.doc {
            doc.saved_state = None;
        }
        self.target = None;
        self.expected = None;
        self.last_edit = Instant::now();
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
            .doc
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
            object_markers::MarkerCache::new(scene, self.doc.as_ref(), &self.records);
        self.overlays.clear();
        if let Some(doc) = &self.doc {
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
        self.doc.as_ref().is_some_and(MapDocument::dirty)
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        loop {
            let done = match self.io.poll() {
                Ok(Some(done)) => done,
                Ok(None) => break,
                Err(error) => {
                    self.saving = false;
                    self.recovering = false;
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
                            if let Some(doc) = &mut self.doc
                                && doc.id == document
                            {
                                doc.saved_state = Some(state);
                                self.target = Some(path.clone());
                                self.document_name = path.display().to_string();
                                self.expected = Some(saved.stamp);
                                self.saved = true;
                                self.status = tr!(
                                    "已保存：{arg0}{arg1}",
                                    arg0 = path.display(),
                                    arg1 = if doc.dirty() {
                                        tr!("（仍有较新的修改）")
                                    } else {
                                        ""
                                    }
                                );
                                if let Some(warning) = saved.warning {
                                    self.status.push_str(&tr!("；{warning}", warning = warning));
                                }
                                self.last_recovery = None;
                                if let Some(path) = &self.recovery {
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
                } => {
                    self.recovering = false;
                    match result {
                        Ok(()) => {
                            if self
                                .doc
                                .as_ref()
                                .is_some_and(|doc| doc.id == document && doc.dirty())
                            {
                                self.last_recovery = Some((document, state));
                            } else {
                                let _ = self.io.send(Job::Discard(path));
                            }
                        }
                        Err(e) => {
                            self.status = tr!("自动恢复快照失败：{e}", e = format!("{:#}", e));
                            self.last_edit = Instant::now();
                        }
                    }
                }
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
        if !self.dirty() && self.last_recovery.take().is_some() {
            self.discard_recovery();
        }
        if self.dirty()
            && !self.io.is_disconnected()
            && !self.stroking
            && !self.recovering
            && self.last_edit.elapsed() > Duration::from_secs(3)
            && let Some(doc) = &self.doc
            && self.last_recovery != Some((doc.id, doc.state_id))
            && let Some(path) = &self.recovery
        {
            let meta = RecoveryMeta {
                version: 1,
                name: self.document_name.clone(),
                directory: self.directory.clone(),
                target: self.target.clone(),
                expected: self.expected,
                resource_profile: doc.resource_profile.clone(),
                reads_ares: Some(doc.base.reads_ares),
            };
            match self.io.send(Job::Recover {
                snapshot: doc.snapshot(),
                path: path.clone(),
                meta,
            }) {
                Ok(()) => self.recovering = true,
                Err(e) => self.status = e.to_string(),
            }
        }
        if self.dirty()
            || self.saving
            || self.recovering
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
        let ask = as_new || self.target.is_none();
        let path = if ask {
            rfd::FileDialog::new()
                .add_filter(tr!("YR 地图"), &["yrm", "map"])
                .set_file_name(
                    self.target
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .or_else(|| Path::new(&self.document_name).file_name())
                        .unwrap_or_default()
                        .to_string_lossy(),
                )
                .save_file()
        } else {
            self.target.clone()
        };
        if let Some(path) = path {
            self.save_to(path);
        }
    }

    pub fn save_to(&mut self, path: PathBuf) {
        if !self.check_property_draft() || self.saving || self.stroking {
            return;
        }
        let Some(doc) = &self.doc else { return };
        let expected = if self.target.as_ref() == Some(&path) {
            Expected::Exact(self.expected)
        } else {
            Expected::Capture
        };
        match self.io.send(Job::Save {
            directory: Some(self.directory.clone()),
            source: self.target.clone(),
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
        if let Some(doc) = &self.doc {
            match self.io.send(Job::Play {
                options: self.play_options.clone(),
                snapshot: doc.snapshot(),
                exe: PathBuf::from(&self.executable),
                directory: self.directory.clone(),
                source: self.target.clone(),
                root: self.io.root.clone(),
            }) {
                Ok(()) => self.launching = true,
                Err(e) => self.status = e.to_string(),
            }
        }
    }
    pub fn discard_recovery(&mut self) {
        if let Some(path) = &self.recovery {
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
        self.pending_symmetry = None;
        self.move_press = None;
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
        self.last = None;
        self.feedback.clear();
        self.stroke = None;
        self.brush_segment = None;
        self.stroke_cells.clear();
        if let Some(doc) = &mut self.doc {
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
        self.last_edit = Instant::now();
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
        self.last_edit = Instant::now();
    }
    pub fn commit(&mut self, scene: &MapScene, name: &str) {
        self.apply_pending_symmetry(scene);
        if let Some(doc) = &mut self.doc {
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
        if let (Some(doc), Some(id)) = (&mut self.doc, self.selected) {
            if self.records.get(&id).and_then(Record::cell).is_some() {
                self.pending_symmetry = Some((self.symmetry, offset, Tool::Erase));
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
                    self.pending_symmetry = None;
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
        let Some(doc) = &self.doc else { return };
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(tr!("PNG 图像"), &["png"])
            .set_file_name("map-preview-hd.png")
            .save_file()
        {
            match self.io.send(Job::ExportHdPreview {
                snapshot: doc.snapshot(),
                directory: self.directory.clone(),
                source: self.target.clone(),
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
    pub fn brush_modifiers(&mut self, modifiers: egui::Modifiers) {
        self.brush_ctrl = modifiers.ctrl || modifiers.command;
        self.brush_shift = modifiers.shift;
        let height =
            self.tool == Tool::Terrain && self.terrain_mode.edits_height() && self.smooth_heights;
        let axis_shift = modifiers.shift && (!height || modifiers.alt);
        self.brush_direction
            .set_modifiers(axis_shift, modifiers.alt);
        if !axis_shift && !modifiers.alt {
            self.flatten.finish_segment();
            self.brush_segment = None;
            self.object_brush.finish_segment();
        }
    }

    fn uses_brush_direction(&self) -> bool {
        if self.flatten.active() {
            return true;
        }
        if self.object_brush.active() {
            return true;
        }
        let (tool, mode) = if self.stroking {
            let Some(stroke) = self.stroke else {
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
        self.stroking && (self.tool.brush() || self.tool == Tool::Region)
    }

    pub fn projected_drag_cell(&self, world: egui::Pos2) -> Option<Cell> {
        let doc = self.doc.as_ref()?;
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
        if self.doc.is_none() {
            return;
        }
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
            if self.pending_symmetry.is_none() {
                self.pending_symmetry =
                    Some((self.symmetry, self.symmetry_offset(scene), self.tool));
            }
        } else if press {
            self.pending_symmetry = None;
        }
        if self.tool == Tool::Terrain
            && matches!(
                self.terrain_mode,
                TerrainMode::Flatten | TerrainMode::HeightFill
            )
            && self.picking_height
        {
            if press && let Some(at) = at {
                match ra2_map_scene::height_tools::sample(self.doc.as_ref().unwrap(), scene, at) {
                    Ok(level)
                        if self.terrain_mode == TerrainMode::HeightFill
                            || !self.smooth_heights
                            || level <= 12 =>
                    {
                        self.flatten_level = level;
                        if self.terrain_mode == TerrainMode::Flatten {
                            self.flatten_fixed = true;
                        }
                        self.picking_height = false;
                        self.status = tr!(
                            "已拾取 {arg0} 层；点击目标地表，按住预览，松开提交。",
                            arg0 = level
                        );
                    }
                    Ok(_) => {
                        self.status =
                            tr!("自动坡面支持 0～12 层；请先关闭自动坡面再拾取此高度。").into()
                    }
                    Err(e) => self.status = format!("{e:#}"),
                }
            }
            return;
        }
        if self.tool == Tool::Tunnel {
            if press && !self.check_property_draft() {
                return;
            }
            if press && !self.tunnel_edit.has_draft() {
                self.tunnel_edit.begin_new();
            }
            if (press || down || release)
                && let Some(at) = at
                && let Err(error) = self
                    .tunnel_edit
                    .append_pointer(self.doc.as_ref().unwrap(), at)
            {
                self.status = format!("{error:#}");
            }
            return;
        }
        if press && self.tool != Tool::Select && !self.check_property_draft() {
            return;
        }
        let at = if self.uses_brush_direction() && (press || down || release) {
            self.brush_direction.constrain(at, press)
        } else {
            at
        };
        if self.object_pointer(scene, at, press, down, release) {
            return;
        }
        if self.fill_pointer(scene, at, press, down, release) {
            return;
        }
        if self.plateau_pointer(scene, at, press, down, release) {
            return;
        }
        if self.flatten_pointer(scene, at, press, down, release) {
            return;
        }
        if self.region_pointer(scene, at, press, down, release) {
            return;
        }
        // A click picks up the object; dragging can also place it on release.
        // Releasing the initial click in the same cell keeps click-to-place active.
        let finish_move = release
            && self.tool == Tool::Move
            && self
                .move_press
                .take()
                .is_some_and(|start| at.is_some_and(|at| at != start));
        if press || finish_move {
            self.last = None;
            self.brush_segment = None;
            self.feedback.clear();
            self.stroke_cells.clear();
            self.stroke = Some(Stroke {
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
                lat: self.auto_lat && !(self.brush_ctrl && self.brush_shift),
                smooth: self.smooth_heights,
                level: self.flatten_level,
                height_change: self.height_change(),
                height_origin: at,
                height_connected: self.brush_ctrl,
                height_steep: self.brush_shift,
                height_vertices: self.height_vertices && self.smooth_heights,
                height_force: self.brush_ctrl && self.brush_shift && self.smooth_heights,
                walls: self.auto_walls,
                overlay: self.overlay_id,
                frame: self.overlay_frame,
                template_level: self.template_level,
            });
            if self.tool == Tool::Select {
                if self.select_from_canvas(marker)
                    && self
                        .selected
                        .and_then(|id| self.records.get(&id))
                        .and_then(Record::cell)
                        .is_some()
                {
                    self.activate_tool(Tool::Move);
                    if self.tool == Tool::Move {
                        self.move_press = at;
                        if self.pending_symmetry.is_none() {
                            self.pending_symmetry =
                                Some((self.symmetry, self.symmetry_offset(scene), Tool::Move));
                        }
                    }
                }
            } else if self.tool == Tool::Pick {
                if let Some(at) = at
                    && let Some(value) = self.doc.as_ref().and_then(|doc| doc.terrain(at))
                    && let Some(tile) = scene.palette.raw_ids.get(&value.tile)
                    && let Some(index) = scene
                        .brushes
                        .iter()
                        .position(|b| b.key.tile_id == *tile && b.key.sub_tile == value.sub)
                {
                    self.select_terrain_material(index, true);
                }
            } else if self.tool.brush() && at.is_some() {
                self.stroking = true;
            } else if let Some(at) = at {
                let result = (|| -> Result<()> {
                    let doc = self.doc.as_mut().unwrap();
                    match self.tool {
                        Tool::Waypoint => doc.waypoint(self.waypoint, at)?,
                        Tool::Move => {
                            let id = self.selected.context(tr!("请先选中对象或航点"))?;
                            let record = self
                                .records
                                .get(&id)
                                .context(tr!("选中对象已不存在"))?
                                .moved(at)?;
                            ra2_map_scene::placement::validate(
                                doc,
                                scene,
                                std::slice::from_ref(&record),
                                &BTreeSet::from([id]),
                                self.allow_overlap,
                                &BTreeMap::new(),
                            )?;
                            let mut cells = BTreeSet::new();
                            if self.auto_walls && record.section == "Structures" {
                                cells.extend(ra2_map_scene::placement::footprint(
                                    scene,
                                    self.records.get(&id).unwrap(),
                                )?);
                                cells.extend(ra2_map_scene::placement::footprint(scene, &record)?);
                            }
                            doc.atomic(|doc| {
                                doc.set(Target::Record(id), Some(Value::Record(record)))?;
                                if !cells.is_empty() {
                                    terrain_tools::connect_walls(doc, scene, &cells)?;
                                }
                                Ok(())
                            })?;
                        }
                        Tool::Clone => {
                            let id = self.selected.context(tr!("请先选择要克隆的对象"))?;
                            let record = self
                                .records
                                .get(&id)
                                .context(tr!("选中对象已不存在"))?
                                .moved(at)?;
                            ensure!(record.section != "Waypoints", tr!("航点请使用区域复制"));
                            ra2_map_scene::placement::validate(
                                doc,
                                scene,
                                std::slice::from_ref(&record),
                                &BTreeSet::new(),
                                self.allow_overlap,
                                &BTreeMap::new(),
                            )?;
                            let cells = if self.auto_walls && record.section == "Structures" {
                                ra2_map_scene::placement::footprint(scene, &record)?
                                    .into_iter()
                                    .collect()
                            } else {
                                BTreeSet::new()
                            };
                            self.selected = Some(doc.atomic(|doc| {
                                let new_id = doc.insert_record(record)?;
                                if !cells.is_empty() {
                                    terrain_tools::connect_walls(doc, scene, &cells)?;
                                }
                                Ok(new_id)
                            })?);
                        }
                        _ => {}
                    }
                    Ok(())
                })();
                match result {
                    Ok(()) => {
                        self.commit(scene, self.tool.name());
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
        if self.stroking && (down || press || release) {
            let stroke = self.stroke.expect("active stroke settings");
            if let Some(origin) = self.brush_direction.line_origin() {
                let segment = self.brush_segment.get_or_insert_with(|| BrushSegment {
                    document: self.doc.as_ref().unwrap().edit_checkpoint(),
                    cells: self.stroke_cells.clone(),
                    feedback: self.feedback.clone(),
                });
                if at.is_some() && self.last != at {
                    if let Err(e) = self.doc.as_mut().unwrap().restore_edit(&segment.document) {
                        self.abort_stroke(scene, e);
                        return;
                    }
                    self.stroke_cells = segment.cells.clone();
                    self.feedback = segment.feedback.clone();
                    self.last = Some(origin);
                    self.cache(scene);
                }
            } else {
                self.brush_segment = None;
            }
            if let Some(at) = at {
                let line = cell_line(self.last.unwrap_or(at), at);
                self.last = Some(at);
                let symmetry = self.pending_symmetry;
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
                            if !self.doc.as_ref().unwrap().contains_cell(cell) {
                                continue;
                            }
                            if stroke.tool == Tool::Terrain {
                                if stroke.mode.edits_height() {
                                    self.stroke_cells.insert(cell);
                                    self.feedback.insert(cell);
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
                                let doc = self.doc.as_mut().unwrap();
                                if doc.check_cell(cell).is_err() || !self.stroke_cells.insert(cell)
                                {
                                    continue;
                                }
                                if stroke.tool == Tool::Erase && !stroke.erase_layers.overlays {
                                    self.feedback.insert(cell);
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
                                                Some(Value::Overlay(255, 0)),
                                            )?;
                                            changed.push(cell);
                                            Ok(changed)
                                        }
                                        Tool::Ore | Tool::Gems | Tool::Overlay => {
                                            let id =
                                                match stroke.tool {
                                                    Tool::Ore => scene.catalog.ore.context(tr!(
                                                        "当前规则没有注册矿石覆盖物"
                                                    ))?,
                                                    Tool::Gems => scene.catalog.gems.context(
                                                        tr!("当前规则没有注册宝石覆盖物"),
                                                    )?,
                                                    _ => stroke.overlay,
                                                };
                                            doc.set(
                                                Target::Overlay(cell),
                                                Some(Value::Overlay(
                                                    id,
                                                    if id == 255 { 0 } else { stroke.frame },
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
                                            self.feedback.insert(changed);
                                            let v = doc.overlay(changed);
                                            if v.0 == 255 {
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
                self.last = None;
            }
        }
        if self.stroking && (release || !down) {
            let stroke = self.stroke.take().expect("active stroke settings");
            self.brush_segment = None;
            self.stroking = false;
            self.last = None;
            let result = (|| -> Result<()> {
                let doc = self.doc.as_mut().unwrap();
                if stroke.tool == Tool::Terrain {
                    let planned_height =
                        matches!(stroke.mode, TerrainMode::Raise | TerrainMode::Lower);
                    if planned_height {
                        let plan = self
                            .height_edit
                            .plan(doc, scene, &self.stroke_cells, stroke.into())
                            .map_err(anyhow::Error::msg)?;
                        self.feedback = plan.apply(doc)?.into_iter().collect();
                    } else if stroke.mode.edits_height() {
                        self.feedback = terrain_tools::height_with_change(
                            doc,
                            scene,
                            &self.stroke_cells,
                            stroke.mode,
                            stroke.level,
                            stroke.smooth,
                            stroke.height_change,
                        )?
                        .into_iter()
                        .collect();
                    }
                    if stroke.lat && !planned_height && !self.feedback.is_empty() {
                        self.feedback.extend(terrain_tools::recalculate(
                            doc,
                            scene,
                            &self.feedback,
                        )?);
                    }
                } else if stroke.tool == Tool::Erase {
                    let changed = stroke.erase_layers.finish(
                        doc,
                        scene,
                        &self.stroke_cells,
                        &self.feedback,
                        stroke.walls,
                    )?;
                    self.feedback.extend(changed);
                } else if stroke.walls {
                    self.feedback
                        .extend(terrain_tools::connect_walls(doc, scene, &self.feedback)?);
                }
                Ok(())
            })();
            match result {
                Ok(()) => {
                    let name = match stroke.tool {
                        Tool::Terrain => stroke.mode.name(),
                        tool => tool.name(),
                    };
                    if stroke.tool != Tool::Terrain || !stroke.mode.edits_height() {
                        // Both halves were edited during the drag, including
                        // LAT/wall/bridge repair work. Don't reflect them again.
                        self.pending_symmetry = None;
                    }
                    self.commit(scene, name);
                    self.status = tr!(
                        "{arg0} · {arg1} 格",
                        arg0 = name,
                        arg1 = self.feedback.len()
                    );
                    if stroke.tool == Tool::Erase {
                        self.feedback.clear();
                    }
                }
                Err(e) => self.abort_stroke(scene, e),
            }
            self.stroke_cells.clear();
        }
    }
    fn stamp_terrain_brush(&mut self, scene: &MapScene, stroke: Stroke, cell: Cell) -> Result<()> {
        let doc = self.doc.as_mut().unwrap();
        let brush = scene.brushes.get(stroke.brush).context(tr!("请选择地形"))?;
        let whole = stroke.mode == TerrainMode::Template;
        let symmetry = self.pending_symmetry.map(|(mode, axis, _)| (mode, axis));
        let mut edits: BTreeMap<Cell, TerrainValue> = if whole {
            let Some(footprint) = terrain_tools::drag_template_footprint(doc, scene, brush, cell)?
            else {
                return Ok(());
            };
            if footprint
                .iter()
                .any(|(at, _, _)| self.stroke_cells.contains(at))
            {
                return Ok(());
            }
            terrain_tools::template_placement(doc, scene, brush, cell, stroke.template_level)?
                .into_iter()
                .collect()
        } else {
            if self.stroke_cells.contains(&cell) {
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
                    self.stroke_cells.contains(at) || edits.get(at).is_some_and(|v| v != value)
                }) {
                    return Ok(());
                }
                edits.extend(reflected);
            }
        }
        for (at, value) in edits {
            if !self.stroke_cells.insert(at) {
                continue;
            }
            if doc.terrain(at) != Some(value) {
                doc.set(Target::Terrain(at), Some(Value::Terrain(value)))?;
                self.feedback.insert(at);
            }
        }
        Ok(())
    }
    fn symmetry_offset_slot(&self, scene: &MapScene) -> Option<(usize, i16)> {
        let header = &scene.source.header;
        match self.symmetry {
            SymmetryMode::Off => None,
            SymmetryMode::Horizontal => Some((0, (header.height as i16 - 1).max(0))),
            SymmetryMode::Vertical => Some((1, (header.width as i16 - 1).max(0))),
        }
    }

    pub fn symmetry_offset(&self, scene: &MapScene) -> i16 {
        self.symmetry_offset_slot(scene).map_or(0, |(slot, limit)| {
            self.symmetry_offsets[slot].clamp(-limit, limit)
        })
    }

    pub fn set_symmetry_offset(&mut self, scene: &MapScene, offset: i16) {
        if let Some((slot, limit)) = self.symmetry_offset_slot(scene) {
            self.symmetry_offsets[slot] = offset.clamp(-limit, limit);
        }
    }

    /// The same discrete axis coordinate drives both reflection and the canvas
    /// guide. Each step moves one projected row/column, preserving the grid.
    fn symmetry_axis_coordinate(scene: &MapScene, mode: SymmetryMode, offset: i16) -> Option<i32> {
        let header = &scene.source.header;
        match mode {
            SymmetryMode::Off => None,
            SymmetryMode::Horizontal => {
                Some(header.width as i32 + header.height as i32 + i32::from(offset))
            }
            SymmetryMode::Vertical => Some(i32::from(offset)),
        }
    }

    fn mirror_cell(
        scene: &MapScene,
        [x, y]: Cell,
        mode: SymmetryMode,
        offset: i16,
    ) -> Option<Cell> {
        let axis = Self::symmetry_axis_coordinate(scene, mode, offset)?;
        let (x, y) = (i32::from(x), i32::from(y));
        let (x, y) = match mode {
            SymmetryMode::Off => return None,
            SymmetryMode::Horizontal => (axis - y, axis - x),
            SymmetryMode::Vertical => (y + axis, x - axis),
        };
        Self::symmetry_grid_cell(scene, x, y)
    }

    fn symmetry_grid_cell(scene: &MapScene, x: i32, y: i32) -> Option<Cell> {
        let grid = 0..i32::from(scene.source.header.cell_grid().side());
        if !grid.contains(&x) || !grid.contains(&y) {
            return None;
        }
        vera20k_core::map::playfield::size_diamond_contains(
            scene.source.header.width as i32,
            scene.source.header.height as i32,
            (x as i16, y as i16),
        )
        .then_some([x as u16, y as u16])
    }

    fn directional_terrain(scene: &MapScene, tile: u16) -> bool {
        use ra2_map_assets::terrain_library::TerrainCategory;
        scene.palette.groups.get(&tile).is_some_and(|group| {
            matches!(
                group.category,
                TerrainCategory::Cliff
                    | TerrainCategory::Ramp
                    | TerrainCategory::Road
                    | TerrainCategory::Shore
                    | TerrainCategory::Bridge
                    | TerrainCategory::Tunnel
            )
        })
    }

    fn mirror_terrain_value(
        scene: &MapScene,
        value: ra2_map_document::document::TerrainValue,
        at: Cell,
        mirrored: Cell,
        symmetry: SymmetryMode,
        offset: i16,
    ) -> Option<ra2_map_document::document::TerrainValue> {
        let Some(&source_tile) = scene.palette.raw_ids.get(&value.tile) else {
            return Some(value);
        };
        let Some(source_group) = scene.palette.groups.get(&source_tile) else {
            return Some(value);
        };
        if !Self::directional_terrain(scene, source_tile) {
            return Some(value);
        }
        // Directional terrain is authored as tile templates. Reflect the full
        // occupied footprint, then find a template in the same tileset group
        // whose topology and per-cell heights match the reflected shape.
        let source_template = scene.palette.templates.get(&(source_tile, 0))?;
        let source_width = usize::from(source_template.width);
        if source_width == 0 || source_template.cells.len() % source_width != 0 {
            return None;
        }
        let source_sub = usize::from(value.sub);
        let Some(Some(source_part)) = source_template.cells.get(source_sub) else {
            return None;
        };
        let source_x = source_sub % source_width;
        let source_y = source_sub / source_width;
        let (origin_x, origin_y) = (
            at[0].checked_sub(source_x as u16)?,
            at[1].checked_sub(source_y as u16)?,
        );
        let mut reflected = Vec::new();
        for (sub, part) in source_template.cells.iter().enumerate() {
            let Some(part) = part else { continue };
            let source_at = [
                origin_x.checked_add((sub % source_width) as u16)?,
                origin_y.checked_add((sub / source_width) as u16)?,
            ];
            let target_at = Self::mirror_cell(scene, source_at, symmetry, offset)?;
            let side = scene.source.header.cell_grid().side();
            if target_at[0] >= side
                || target_at[1] >= side
                || !vera20k_core::map::playfield::size_diamond_contains(
                    scene.source.header.width as i32,
                    scene.source.header.height as i32,
                    (target_at[0] as i16, target_at[1] as i16),
                )
            {
                return None;
            }
            reflected.push((sub, part.height, target_at));
        }
        let min_x = reflected.iter().map(|(_, _, at)| at[0]).min()?;
        let min_y = reflected.iter().map(|(_, _, at)| at[1]).min()?;
        let max_x = reflected.iter().map(|(_, _, at)| at[0]).max()?;
        let max_y = reflected.iter().map(|(_, _, at)| at[1]).max()?;
        let target_width = usize::from(max_x - min_x) + 1;
        let target_height = usize::from(max_y - min_y) + 1;
        let mut mappings = Vec::with_capacity(reflected.len());
        let mut used_subtiles = BTreeSet::new();
        for (sub, source_height, target_at) in reflected {
            let target_sub = usize::from(target_at[1] - min_y) * target_width
                + usize::from(target_at[0] - min_x);
            if !used_subtiles.insert(target_sub) {
                return None;
            }
            mappings.push((sub, source_height, target_sub, target_at));
        }
        let source_occupancy = source_template
            .cells
            .iter()
            .filter(|cell| cell.is_some())
            .count();
        let mut candidates: Vec<_> = scene
            .palette
            .templates
            .iter()
            .filter_map(|(&(candidate_tile, variant), template)| {
                let group = scene.palette.groups.get(&candidate_tile)?;
                (variant == 0
                    && group.category == source_group.category
                    && group.id == source_group.id
                    && usize::from(template.width) == target_width
                    && template.width > 0
                    && template.cells.len() / usize::from(template.width) == target_height
                    && template.cells.iter().filter(|cell| cell.is_some()).count()
                        == source_occupancy
                    && mappings.iter().all(|(_, source_height, target_sub, _)| {
                        template
                            .cells
                            .get(*target_sub)
                            .and_then(|cell| *cell)
                            .is_some_and(|target_part| target_part.height == *source_height)
                    })
                    && scene
                        .palette
                        .raw_ids
                        .values()
                        .any(|&id| id == candidate_tile)
                    && mappings.iter().all(|(_, _, target_sub, _)| {
                        u8::try_from(*target_sub).ok().is_some_and(|sub_tile| {
                            scene.palette.images.contains_key(
                                &vera20k_core::map::theater::TileKey {
                                    tile_id: candidate_tile,
                                    sub_tile,
                                    variant: 0,
                                },
                            )
                        })
                    }))
                .then_some((candidate_tile, template))
            })
            .collect();
        candidates
            .sort_by_key(|(candidate_tile, _)| (*candidate_tile != source_tile, *candidate_tile));
        let (target_tile, target_template) = candidates.into_iter().next()?;
        let (target_sub, target_at) =
            mappings
                .iter()
                .find_map(|(sub, _, target_sub, target_at)| {
                    (*sub == source_sub).then_some((*target_sub, *target_at))
                })?;
        if target_at != mirrored {
            return None;
        }
        let raw_tile = scene
            .palette
            .raw_ids
            .iter()
            .find_map(|(&raw, &tile)| (tile == target_tile).then_some(raw))?;
        let target_part = target_template
            .cells
            .get(target_sub)
            .and_then(|part| *part)?;
        let level = value
            .level
            .checked_sub(source_part.height)?
            .checked_add(target_part.height)?;
        Some(ra2_map_document::document::TerrainValue {
            tile: raw_tile,
            sub: u8::try_from(target_sub).ok()?,
            level,
            ..value
        })
    }
    fn apply_pending_symmetry(&mut self, scene: &MapScene) {
        let Some((symmetry, offset, operation)) = self.pending_symmetry.take() else {
            return;
        };
        if symmetry == SymmetryMode::Off {
            return;
        }
        let targets: Vec<_> = self
            .doc
            .as_ref()
            .into_iter()
            .flat_map(MapDocument::pending_targets)
            .cloned()
            .collect();
        let route_result = self
            .doc
            .as_mut()
            .map(|doc| {
                tunnel_edit::mirror_created_routes(doc, &targets, |cell| {
                    Self::mirror_cell(scene, cell, symmetry, offset)
                })
            })
            .unwrap_or(Ok(()));
        if let Err(error) = route_result {
            self.status = tr!("对称隧道路径未能写入：{error}", error = error).into();
        }
        let mut wall_cells = BTreeSet::new();
        // Never overwrite another explicit edit from this same gesture. Its
        // value as authored, not a just-mirrored value, is the source.
        let authored: BTreeSet<_> = targets.iter().collect();
        for target in targets.iter().cloned() {
            match target {
                Target::Terrain(at) => {
                    let Some(mirrored) = Self::mirror_cell(scene, at, symmetry, offset) else {
                        continue;
                    };
                    if mirrored == at
                        || authored.contains(&Target::Terrain(mirrored))
                        || self
                            .doc
                            .as_ref()
                            .is_none_or(|doc| doc.check_cell(mirrored).is_err())
                    {
                        continue;
                    }
                    let Some(source_value) = self.doc.as_ref().and_then(|doc| doc.terrain(at))
                    else {
                        continue;
                    };
                    let Some(value) = Self::mirror_terrain_value(
                        scene,
                        source_value,
                        at,
                        mirrored,
                        symmetry,
                        offset,
                    )
                    .map(Value::Terrain) else {
                        self.status =
                            tr!("该方向性地形模板无法沿当前对称轴完整映射，已跳过以避免损坏模板。")
                                .into();
                        continue;
                    };
                    if let Some(doc) = &mut self.doc {
                        if let Err(error) = doc.set(Target::Terrain(mirrored), Some(value)) {
                            self.status = tr!("对称地形未能写入：{error}", error = error).into();
                        }
                    }
                }
                Target::Overlay(at) => {
                    let Some(mirrored) = Self::mirror_cell(scene, at, symmetry, offset) else {
                        continue;
                    };
                    if mirrored == at
                        || authored.contains(&Target::Overlay(mirrored))
                        || self
                            .doc
                            .as_ref()
                            .is_none_or(|doc| doc.check_cell(mirrored).is_err())
                    {
                        continue;
                    }
                    let value = self.doc.as_ref().map(|doc| {
                        let (id, frame) = doc.overlay(at);
                        Value::Overlay(id, frame)
                    });
                    if let Some(doc) = &mut self.doc {
                        if let Err(error) = doc.set(Target::Overlay(mirrored), value) {
                            self.status = tr!("对称覆盖物未能写入：{error}", error = error).into();
                        }
                    }
                }
                Target::Record(id) => {
                    if matches!(operation, Tool::Move | Tool::Waypoint)
                        && let Some(original) = self.records.get(&id)
                        && let Some(original_cell) = original.cell()
                        && let Some(mirrored_original_cell) =
                            Self::mirror_cell(scene, original_cell, symmetry, offset)
                        && let Some(current) = self.doc.as_ref().and_then(|doc| doc.record(id))
                        && let Some(current_cell) = current.cell()
                        && let Some(mirrored_current_cell) =
                            Self::mirror_cell(scene, current_cell, symmetry, offset)
                        && mirrored_original_cell != original_cell
                    {
                        let counterpart = self.records.iter().find_map(|(pair_id, candidate)| {
                            (*pair_id != id
                                && candidate.section == original.section
                                && (original.section == "Waypoints"
                                    || candidate.type_id() == original.type_id())
                                && candidate.cell() == Some(mirrored_original_cell))
                            .then_some(*pair_id)
                        });
                        let template = counterpart
                            .and_then(|pair_id| self.doc.as_ref()?.record(pair_id).cloned())
                            .or_else(|| Some(current.clone()));
                        if let Some(mirrored_record) = template
                            && let Ok(mirrored_record) =
                                mirrored_record.moved(mirrored_current_cell)
                        {
                            let valid = self.doc.as_ref().is_some_and(|doc| {
                                ra2_map_scene::placement::validate(
                                    doc,
                                    scene,
                                    std::slice::from_ref(&mirrored_record),
                                    &counterpart.into_iter().collect(),
                                    self.allow_overlap,
                                    &BTreeMap::new(),
                                )
                                .is_ok()
                            });
                            if valid {
                                if self.auto_walls && original.section == "Structures" {
                                    if let Ok(cells) =
                                        ra2_map_scene::placement::footprint(scene, original)
                                    {
                                        wall_cells.extend(cells);
                                    }
                                    if let Ok(cells) =
                                        ra2_map_scene::placement::footprint(scene, &mirrored_record)
                                    {
                                        wall_cells.extend(cells);
                                    }
                                }
                                if let Some(pair_id) = counterpart {
                                    if let Some(doc) = &mut self.doc {
                                        let _ = doc.set(
                                            Target::Record(pair_id),
                                            Some(Value::Record(mirrored_record)),
                                        );
                                    }
                                } else if let Some(doc) = &mut self.doc {
                                    let _ = doc.insert_record(mirrored_record);
                                }
                            }
                        }
                        continue;
                    }
                    if matches!(operation, Tool::RegionMove | Tool::Erase)
                        && self
                            .doc
                            .as_ref()
                            .is_some_and(|doc| doc.record(id).is_none())
                    {
                        if let Some(old) = self.records.get(&id)
                            && let Some(at) = old.cell()
                            && let Some(mirrored) = Self::mirror_cell(scene, at, symmetry, offset)
                            && mirrored != at
                            && let Some((pair_id, _)) =
                                self.records.iter().find(|(pair_id, candidate)| {
                                    **pair_id != id
                                        && candidate.section == old.section
                                        && candidate.type_id() == old.type_id()
                                        && candidate.cell() == Some(mirrored)
                                })
                            && let Some(doc) = &mut self.doc
                        {
                            if self.auto_walls
                                && old.section == "Structures"
                                && let Ok(cells) = ra2_map_scene::placement::footprint(scene, old)
                            {
                                wall_cells.extend(cells);
                            }
                            let _ = doc.set(Target::Record(*pair_id), None);
                        }
                        continue;
                    }
                    let Some((record, mirrored)) = self.doc.as_ref().and_then(|doc| {
                        if doc.base.records.contains_key(&id)
                            && !matches!(operation, Tool::Move | Tool::Waypoint)
                        {
                            return None;
                        }
                        let record = doc.record(id)?.clone();
                        let at = record.cell()?;
                        let mirrored = Self::mirror_cell(scene, at, symmetry, offset)?;
                        (mirrored != at).then_some((record, mirrored))
                    }) else {
                        continue;
                    };
                    let Ok(mut mirrored_record) = record.moved(mirrored) else {
                        continue;
                    };
                    if mirrored_record.section == "Waypoints" {
                        let Some(next_index) = self.doc.as_ref().and_then(|doc| {
                            let used: BTreeSet<u32> = doc
                                .record_iter()
                                .filter(|(_, row)| row.section == "Waypoints")
                                .filter_map(|(_, row)| row.key.parse().ok())
                                .collect();
                            (0..=ra2_map_document::mission::schema::MAX_WAYPOINT_INDEX)
                                .find(|index| !used.contains(index))
                        }) else {
                            continue;
                        };
                        mirrored_record.key = next_index.to_string();
                    }
                    let valid = mirrored_record.section == "Waypoints"
                        || self.doc.as_ref().is_some_and(|doc| {
                            ra2_map_scene::placement::validate(
                                doc,
                                scene,
                                std::slice::from_ref(&mirrored_record),
                                &BTreeSet::new(),
                                self.allow_overlap,
                                &BTreeMap::new(),
                            )
                            .is_ok()
                        });
                    if !valid {
                        continue;
                    }
                    if let Some(doc) = &mut self.doc
                        && let Ok(new_id) = doc.insert_record(mirrored_record.clone())
                        && self.auto_walls
                        && mirrored_record.section == "Structures"
                        && let Ok(cells) =
                            ra2_map_scene::placement::footprint(scene, &mirrored_record)
                    {
                        wall_cells.extend(cells);
                        let _ = new_id;
                    }
                }
                Target::IniLine(_) | Target::IniNew(_, _) => {}
            }
        }
        if self.auto_walls
            && !wall_cells.is_empty()
            && let Some(doc) = &mut self.doc
            && let Err(error) = terrain_tools::connect_walls(doc, scene, &wall_cells)
        {
            self.status = tr!("对称墙体连接未完成：{error}", error = error).into();
        }
    }
    fn abort_stroke(&mut self, scene: &MapScene, error: anyhow::Error) {
        self.height_edit.cancel();
        self.flatten.cancel();
        self.plateau.cancel();
        self.fill.cancel();
        self.object_brush.cancel();
        if let Some(doc) = &mut self.doc {
            doc.cancel();
        }
        self.stroking = false;
        self.last = None;
        self.stroke = None;
        self.brush_segment = None;
        self.stroke_cells.clear();
        self.feedback.clear();
        self.pending_symmetry = None;
        self.cache(scene);
        self.status = tr!("本笔未修改：{error}", error = format!("{:#}", error));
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

    fn paint_symmetry_axis(
        &self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
    ) {
        let (mode, offset) = if self.stroking {
            self.pending_symmetry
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
        self.set_framework(self.framework);
        self.terrain_hover = at;
        self.paint_symmetry_axis(painter, scene, rect, camera);
        if self.doc.is_some() && self.raise_lower_preview_active() {
            self.raise_lower_preview(painter, scene, rect, camera, at);
            return;
        }
        if self.tool == Tool::Erase {
            self.erase_preview(painter, scene, rect, camera, at);
            return;
        }
        if self.tool != Tool::Terrain {
            return;
        }
        if self.flatten.active() {
            self.flatten_preview(painter, scene, rect, camera);
            return;
        }
        if self.fill_active_or_requested() {
            self.fill_preview(painter, scene, rect, camera, at);
            return;
        }
        let at = if self.stroking && self.uses_brush_direction() {
            self.brush_direction.preview(at)
        } else {
            at
        };
        let (Some(at), Some(doc)) = (
            at.or_else(|| self.plateau.road_draft_end()),
            self.doc.as_ref(),
        ) else {
            return;
        };
        if self.terrain_mode.planned() {
            self.plateau_preview(painter, scene, rect, camera, at, replaces_terrain);
            return;
        }
        let mut valid = true;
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
                    valid = false;
                    painter.text(
                        rect.left_top() + egui::vec2(12., 12.),
                        egui::Align2::LEFT_TOP,
                        error.to_string(),
                        egui::FontId::proportional(13.),
                        Color32::LIGHT_RED,
                    );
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
                                valid = false;
                                painter.text(
                                    rect.left_top() + egui::vec2(12., 12.),
                                    egui::Align2::LEFT_TOP,
                                    error.to_string(),
                                    egui::FontId::proportional(13.),
                                    Color32::LIGHT_RED,
                                );
                            }
                        }
                    }
                    Some((cell, level))
                })
                .collect()
        };
        let color = if valid {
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
    }
    fn erase_preview(
        &self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
        at: Option<Cell>,
    ) {
        if !self.stroking && !self.erase_layers.any() {
            return;
        }
        let at = if self.stroking {
            self.brush_direction.preview(at)
        } else {
            at
        };
        let (Some(at), Some(doc)) = (at, self.doc.as_ref()) else {
            return;
        };
        let size = self
            .stroke
            .filter(|_| self.stroking)
            .map_or(self.erase_brush_size, |stroke| stroke.radius);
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
        let document = self.doc.as_ref();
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
