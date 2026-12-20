//! Whole-map interaction on the normal terrain canvas. The sidebar owns layers;
//! Immutable per-map art stays on the GPU; dragging changes only view transforms.
use super::*;
use crate::{document::MapDocument, i18n::tr, ui_theme as theme};
use ra2_map_document::region::Clipboard;
use ra2_map_document::{
    document::PreparedReplacement,
    stitch::{SourceProvenance, Workspace},
};
use std::collections::HashMap;
use std::sync::mpsc;
mod commands;
use commands::LayerCommand;
mod agent;

struct ResidentLayer {
    source: Arc<Clipboard>,
    scene: Arc<MapScene>,
    gpu: Option<Arc<TerrainGpu>>,
}

struct LayerCache {
    requests: mpsc::Sender<(Workspace, crate::i18n::Language)>,
    results: mpsc::Receiver<Result<Vec<Arc<ResidentLayer>>>>,
}
impl LayerCache {
    fn start(
        ctx: egui::Context,
        directory: PathBuf,
        gpu: Option<egui_wgpu::RenderState>,
    ) -> Result<Self> {
        let (requests, rx) = mpsc::channel::<(Workspace, crate::i18n::Language)>();
        let (tx, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("map-layers".into())
            .spawn(move || {
                let mut install = None;
                let mut pipelines = None;
                let mut cached: HashMap<usize, Arc<ResidentLayer>> = HashMap::new();
                while let Ok(mut request) = rx.recv() {
                    for newer in rx.try_iter() {
                        request = newer;
                    }
                    let (workspace, language) = request;
                    let _language = crate::i18n::enter(language);
                    let result = (|| -> Result<Vec<Arc<ResidentLayer>>> {
                        if install.is_none() {
                            install = Some(ra2_map_assets::assets::Install::open(&directory)?);
                        }
                        let mut layers = Vec::new();
                        for (index, piece) in workspace.pieces.iter().enumerate() {
                            let key = Arc::as_ptr(&piece.clip) as usize;
                            let layer = if let Some(layer) = cached.get(&key) {
                                layer.clone()
                            } else {
                                let bytes = workspace.layer_bytes(index)?;
                                let scene = Arc::new(ra2_map_scene::map::load_scene_bytes(
                                    install.as_mut().unwrap(),
                                    &piece.name,
                                    "map layer".into(),
                                    bytes,
                                    Instant::now(),
                                )?);
                                let prepared = if let Some(gpu) = &gpu {
                                    Some(TerrainGpu::new(
                                        &gpu.device,
                                        &gpu.queue,
                                        gpu.target_format,
                                        &scene,
                                        &mut pipelines,
                                    )?)
                                } else {
                                    None
                                };
                                let layer = Arc::new(ResidentLayer {
                                    source: piece.clip.clone(),
                                    scene,
                                    gpu: prepared,
                                });
                                cached.insert(key, layer.clone());
                                layer
                            };
                            layers.push(layer);
                        }
                        cached.retain(|key, _| {
                            workspace
                                .pieces
                                .iter()
                                .any(|p| Arc::as_ptr(&p.clip) as usize == *key)
                        });
                        if let Some(gpu) = &gpu {
                            gpu.queue.submit([]);
                        }
                        Ok(layers)
                    })();
                    if tx.send(result).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })?;
        Ok(Self { requests, results })
    }
}

struct Prepared {
    revision: u64,
    shift: [i32; 2],
    replacement: PreparedReplacement,
    id: String,
    output: serde_json::Value,
}

fn prepare_composition(
    workspace: Workspace,
    revision: u64,
    snapshot: ra2_map_document::document::Snapshot,
    edit_revision: u64,
    footprints: ra2_map_document::map_settings::Footprints,
) -> Result<Prepared> {
    let composition = workspace.compose(&footprints)?;
    let shift = composition.shift;
    let id = ra2_map_mcp::identity("composition-preparation");
    let output = serde_json::json!({"preparation_id":id,"size":composition.size,"shift":shift,
        "snapshot_sha256":vera20k_core::util::sha256::sha256_hex(&composition.bytes),
        "byte_length":composition.bytes.len(),"draft_revision":revision.to_string()});
    let replacement = PreparedReplacement::prepare(snapshot, edit_revision, composition.bytes)?;
    Ok(Prepared {
        revision,
        shift,
        replacement,
        id,
        output,
    })
}

fn read_import(path: &Path, reads_ares: bool) -> Result<(String, MapDocument, SourceProvenance)> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    anyhow::ensure!(
        file.metadata()?.is_file(),
        tr!(map.import_source_regular_file)
    );
    let mut bytes = Vec::new();
    file.take(ra2_map_document::source::MAX_SOURCE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() <= ra2_map_document::source::MAX_SOURCE_BYTES,
        tr!(map.imported_map_exceeds_file_size_limit)
    );
    let name = path
        .file_name()
        .context(tr!(map.imported_map_file_name))?
        .to_string_lossy()
        .into_owned();
    let provenance = SourceProvenance::new(path.display().to_string(), &bytes)?;
    let (source, _) = ra2_map_document::source::SourceMap::parse_with_ares(
        name.clone(),
        path.display().to_string(),
        bytes,
        reads_ares,
    )?;
    Ok((
        name,
        MapDocument::new(source.edit_base.map_err(anyhow::Error::msg)?),
        provenance,
    ))
}

#[derive(Default)]
pub(super) struct MapManagement {
    pub open: bool,
    workspace: Option<Workspace>,
    applied_layout: Vec<(Arc<Clipboard>, [i32; 2], String)>,
    selected: usize,
    drag: Option<(egui::Pos2, [i32; 2])>,
    revision: u64,
    dirty: bool,
    worker: Option<mpsc::Receiver<Result<Prepared>>>,
    ready: Option<Prepared>,
    import_requested: bool,
    apply_requested: bool,
    restore_requested: bool,
    document_shift: [i32; 2],
    pub(super) published_shift: [i32; 2],
    pub(super) preserve_view: bool,
    camera_shift: egui::Vec2,
    message: String,
    gpu_state: Option<egui_wgpu::RenderState>,
    layer_cache: Option<LayerCache>,
    layers: Vec<Arc<ResidentLayer>>,
    layer_targets: HashMap<usize, Arc<Target>>,
    layer_pending: bool,
    layer_failed: bool,
    layer_keys: Vec<usize>,
    draft_id: String,
    agent_entry: Option<Box<agent::Entry>>,
    agent_task: Option<agent::Task>,
    agent_jobs: std::collections::VecDeque<serde_json::Value>,
    ready_client: Option<String>,
    ready_resources: Option<serde_json::Value>,
    #[cfg(test)]
    composition_jobs: usize,
}

pub(super) fn translation(shift: [i32; 2]) -> egui::Vec2 {
    egui::vec2(
        (shift[0] - shift[1]) as f32 * 30.,
        (shift[0] + shift[1]) as f32 * 15.,
    )
}

impl MapManagement {
    fn apply_ready(&mut self, editor: &mut crate::editing::Editor) -> Result<bool> {
        let prepared = self
            .ready
            .as_ref()
            .context(tr!(map.prepare_current_map_composition_first))?;
        anyhow::ensure!(
            prepared.revision == self.revision
                && self
                    .workspace
                    .as_ref()
                    .is_some_and(|w| w.matches(editor.document().unwrap())),
            tr!(map.map_composition_changed_prepare_again)
        );
        let prepared = self.ready.take().unwrap();
        self.ready_client = None;
        self.ready_resources = None;
        let shift = prepared.shift;
        let workspace = self.workspace.as_mut().unwrap();
        let (changed, ()) = editor.replace_document_state(|doc| {
            workspace
                .apply_prepared(doc, prepared.replacement)
                .map(|changed| (changed, ()))
        })?;
        self.applied_layout = self
            .workspace
            .as_ref()
            .unwrap()
            .pieces
            .iter()
            .map(|p| (p.clip.clone(), p.offset, p.name.clone()))
            .collect();
        self.camera_shift += translation(shift);
        self.document_shift = shift;
        self.open = false;
        self.dirty = false;
        self.worker = None;
        self.restore_requested = true;
        self.preserve_view = true;
        self.apply_requested = false;
        self.agent_entry = None;
        self.message = tr!(map.map_layers_applied_undo_entire_change).into();
        Ok(changed)
    }
    pub(super) fn presenting_layers(&self) -> bool {
        self.open || self.preserve_view
    }

    /// While the composite loads, layers retain their free layout coordinates,
    /// but the editor camera has already moved to normalized map coordinates.
    pub(super) fn presentation_shift(&self) -> egui::Vec2 {
        if self.preserve_view && !self.open {
            translation(self.document_shift)
        } else {
            egui::Vec2::ZERO
        }
    }

    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub(super) fn prepare(&mut self, doc: &MapDocument, name: String) -> Result<()> {
        if self.workspace.as_ref().is_none_or(|w| !w.matches(doc)) {
            let (workspace, shift) = match Workspace::restore(doc)? {
                Some(restored) => restored,
                None => (Workspace::new(doc, name)?, [0, 0]),
            };
            let applied_layout = workspace
                .pieces
                .iter()
                .map(|p| (p.clip.clone(), p.offset, p.name.clone()))
                .collect();
            *self = Self {
                workspace: Some(workspace),
                applied_layout,
                document_shift: shift,
                gpu_state: self.gpu_state.clone(),
                draft_id: ra2_map_mcp::identity("composition"),
                ..Default::default()
            };
        }
        if !self.open {
            if self.layer_failed {
                // Re-entering the mode explicitly retries read-only layer loading.
                self.layer_cache = None;
                self.layer_keys.clear();
                self.layer_failed = false;
            }
            self.camera_shift -= translation(self.document_shift);
            self.published_shift = self.document_shift;
        }
        self.open = true;
        self.apply_requested = false;
        Ok(())
    }

    fn layout_unchanged(&self, doc: &MapDocument) -> bool {
        self.workspace.as_ref().is_some_and(|w| {
            w.matches(doc)
                && w.pieces.len() == self.applied_layout.len()
                && w.pieces
                    .iter()
                    .zip(&self.applied_layout)
                    .all(|(piece, (clip, offset, name))| {
                        Arc::ptr_eq(&piece.clip, clip)
                            && piece.offset == *offset
                            && piece.name == *name
                    })
        })
    }

    fn changed(&mut self) {
        self.revision += 1;
        self.dirty = true;
        self.ready = None;
        self.ready_client = None;
        self.ready_resources = None;
    }

    #[cfg(test)]
    fn import_document(&mut self, name: String, source: &MapDocument) -> Result<()> {
        self.workspace
            .as_mut()
            .context(tr!(common.no_editable_map))?
            .import(name, source)?;
        self.selected = self.workspace.as_ref().unwrap().pieces.len() - 1;
        self.changed();
        Ok(())
    }

    fn import_source(&mut self, path: &Path, reads_ares: bool) -> Result<()> {
        let (name, source, provenance) = read_import(path, reads_ares)?;
        self.workspace
            .as_mut()
            .context(tr!(common.no_editable_map))?
            .import_with_provenance(name, &source, provenance)?;
        self.selected = self.workspace.as_ref().unwrap().pieces.len() - 1;
        self.changed();
        Ok(())
    }

    fn import(&mut self, scene: &MapScene) {
        let Some(paths) = rfd::FileDialog::new()
            .add_filter(tr!(map.map_files), &["map", "mpr", "yrm"])
            .pick_files()
        else {
            return;
        };
        let mut errors = Vec::new();
        let reads_ares = scene
            .source
            .edit_base
            .as_ref()
            .map(|base| base.reads_ares)
            .unwrap_or(false);
        for path in paths {
            let result = self.import_source(&path, reads_ares);
            if let Err(error) = result {
                errors.push(tr!(
                    map.could_not_import_map_path_error,
                    path = path.display(),
                    error = format!("{error:#}")
                ));
            }
        }
        self.message = errors.join("\n");
    }

    fn cancel_drag(&mut self) -> bool {
        let Some((_, offset)) = self.drag.take() else {
            return false;
        };
        if let Err(error) = self.layer_commands(&[LayerCommand::Offset {
            index: self.selected,
            value: offset,
        }]) {
            self.message = format!("{error:#}");
        }
        true
    }

    fn poll(&mut self, ctx: &egui::Context, editor: &mut crate::editing::Editor, scene: &MapScene) {
        if self.open {
            let lost_focus = ctx.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::WindowFocused(false)))
            });
            let escape = !ctx.text_edit_focused()
                && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            if lost_focus || escape {
                self.cancel_drag();
            }
        }
        if let Some(rx) = &self.worker {
            match rx.try_recv() {
                Ok(Ok(prepared)) => {
                    self.worker = None;
                    self.ready = Some(prepared);
                }
                Ok(Err(error)) => {
                    self.worker = None;
                    self.message = format!("{error:#}");
                    self.apply_requested = false;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.apply_requested = false;
                    self.message = tr!(map.map_composition_did_not_complete_try).into();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(16));
                }
            }
        }
        if !self.open {
            return;
        }
        if self.import_requested {
            self.import_requested = false;
            self.import(scene);
        }
        // Entering the mode does not edit the document. Reuse its published
        // scene when the final layout is unchanged, including cancelled drags.
        if self.apply_requested && self.layout_unchanged(editor.document().unwrap()) {
            self.camera_shift += translation(self.document_shift);
            self.published_shift = [0, 0];
            self.open = false;
            self.dirty = false;
            self.worker = None;
            self.ready = None;
            self.apply_requested = false;
            self.agent_entry = None;
            return;
        }
        if self.apply_requested
            && self
                .ready
                .as_ref()
                .is_some_and(|p| p.revision == self.revision)
            && let Err(error) = self.apply_ready(editor)
        {
            self.apply_requested = false;
            self.message = format!("{error:#}");
        }
        if self.open
            && self.apply_requested
            && self.dirty
            && self.worker.is_none()
            && self.drag.is_none()
        {
            #[cfg(test)]
            {
                self.composition_jobs += 1;
            }
            self.dirty = false;
            let workspace = self.workspace.as_ref().unwrap().fork();
            let revision = self.revision;
            let doc = editor.document().unwrap();
            let snapshot = doc.snapshot();
            let edit_revision = doc.edit_revision();
            let footprints = workspace
                .pieces
                .iter()
                .flat_map(|p| p.clip.records.iter())
                .filter(|(_, r)| r.section == "Structures")
                .map(|(_, r)| {
                    (
                        r.type_id(),
                        ra2_map_scene::placement::offsets(scene, "Structures", &r.type_id()),
                    )
                })
                .collect();
            self.worker = match ra2_map_ui::background::spawn(ctx, "map-composition", move || {
                prepare_composition(workspace, revision, snapshot, edit_revision, footprints)
            }) {
                Ok(receiver) => Some(receiver),
                Err(error) => {
                    self.apply_requested = false;
                    self.message = format!("{error:#}");
                    None
                }
            };
        }
    }

    pub(super) fn poll_layers(&mut self, ctx: &egui::Context, directory: &Path) -> Result<()> {
        if self.layer_failed || (!self.presenting_layers() && !self.layer_pending) {
            return Ok(());
        }
        if self.layer_cache.is_none() {
            self.layer_cache = Some(
                match LayerCache::start(ctx.clone(), directory.into(), self.gpu_state.clone()) {
                    Ok(cache) => cache,
                    Err(error) => {
                        self.layer_pending = false;
                        self.layer_failed = true;
                        return Err(error).context(tr!(map.map_layer_worker_unavailable_re_enter));
                    }
                },
            );
        }
        let cache = self.layer_cache.as_ref().unwrap();
        if self.layer_pending {
            match cache.results.try_recv() {
                Ok(Ok(layers)) => {
                    // Targets bind a layer's GPU buffers, so a restarted cache
                    // must replace bindings even when its source is unchanged.
                    self.layer_targets.retain(|key, _| {
                        self.layers
                            .iter()
                            .find(|layer| Arc::as_ptr(&layer.source) as usize == *key)
                            .is_some_and(|old| layers.iter().any(|new| Arc::ptr_eq(old, new)))
                    });
                    self.layers = layers;
                    self.layer_pending = false;
                }
                Ok(Err(error)) => {
                    self.layer_pending = false;
                    return Err(error);
                }
                Err(error @ mpsc::TryRecvError::Disconnected) => {
                    self.layer_pending = false;
                    self.layer_failed = true;
                    return Err(error).context(tr!(map.map_layer_worker_unavailable_re_enter));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(16));
                }
            }
        }
        if !self.presenting_layers() {
            return Ok(());
        }
        let keys: Vec<_> = self
            .workspace
            .as_ref()
            .unwrap()
            .pieces
            .iter()
            .map(|p| Arc::as_ptr(&p.clip) as usize)
            .collect();
        if !self.layer_pending && keys != self.layer_keys {
            if let Err(error) = cache.requests.send((
                self.workspace.as_ref().unwrap().fork(),
                crate::i18n::selected_language(),
            )) {
                self.layer_failed = true;
                return Err(error).context(tr!(map.map_layer_worker_unavailable_re_enter));
            }
            self.layer_keys = keys;
            self.layer_pending = true;
        }
        Ok(())
    }

    pub(super) fn bind_gpu(&mut self, state: &egui_wgpu::RenderState) {
        if self.gpu_state.is_none() {
            self.gpu_state = Some(state.clone());
            self.layer_cache = None;
            self.layers.clear();
            self.layer_keys.clear();
            self.layer_pending = false;
            self.layer_failed = false;
        }
    }

    pub(super) fn draw_layers(
        &mut self,
        painter: &egui::Painter,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
        size: [u32; 2],
        options: ra2_map_scene::visual::ViewOptions,
    ) -> bool {
        let camera = crate::camera::MapCamera {
            center: camera.center - self.presentation_shift(),
            zoom: camera.zoom,
        };
        let Some(state) = &self.gpu_state else {
            return false;
        };
        let workspace = self.workspace.as_ref().unwrap();
        // Keep the resident layers on screen while a new import is loading.
        // Falling back to the saved composite would lose their current offsets.
        if !workspace.pieces.iter().any(|p| {
            self.layers
                .iter()
                .any(|l| Arc::ptr_eq(&l.source, &p.clip) && l.gpu.is_some())
        }) {
            return false;
        }
        painter.rect_filled(rect, 0., theme::BACKGROUND);
        for piece in &workspace.pieces {
            let Some(layer) = self
                .layers
                .iter()
                .find(|l| Arc::ptr_eq(&l.source, &piece.clip) && l.gpu.is_some())
            else {
                continue;
            };
            if !layer
                .scene
                .bounds
                .translate(translation(piece.offset))
                .intersects(camera.world_rect(rect))
            {
                continue;
            }
            let key = Arc::as_ptr(&piece.clip) as usize;
            let gpu = layer.gpu.as_ref().unwrap();
            let target = self
                .layer_targets
                .entry(key)
                .or_insert_with(|| gpu.target(&state.device, size));
            if target.size != size {
                *target = gpu.target(&state.device, size);
            }
            // Art stays on the GPU; dragging only changes this view transform.
            let world = camera
                .world_rect(rect)
                .translate(-translation(piece.offset));
            painter.add(gpu.layer_callback(rect, target.clone(), world, options));
        }
        true
    }

    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui) {
        theme::badge(ui, tr!(common.multiple_maps), theme::ACCENT);
        if ui.button(tr!(map.import_maps)).clicked() {
            self.import_requested = true;
        }
        if ui
            .add_enabled(
                !self.apply_requested && self.drag.is_none(),
                theme::primary(tr!(map.finish_return_editing)),
            )
            .clicked()
        {
            self.apply_requested = true;
            self.dirty = true;
        }
        // Keep the canvas origin fixed while background previews come and go.
        let (slot, _) = ui.allocate_exact_size(egui::vec2(20., 20.), egui::Sense::hover());
        if self.worker.is_some() || self.layer_pending {
            egui::Spinner::new().paint_at(ui, slot);
        }
    }

    pub(super) fn world_bounds(&self) -> egui::Rect {
        self.workspace
            .as_ref()
            .unwrap()
            .pieces
            .iter()
            .map(|p| {
                let [min, max] = p.projected_bounds();
                let level = p.max_level;
                egui::Rect::from_min_max(
                    egui::pos2(
                        min[0] as f32 * 30. - 30.,
                        min[1] as f32 * 15. + 15. - f32::from(level) * 15.,
                    ),
                    egui::pos2(max[0] as f32 * 30. - 30., max[1] as f32 * 15. + 30.),
                )
            })
            .reduce(|a, b| a.union(b))
            .unwrap()
    }

    pub(super) fn panel(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, tr!(map.map_layers), "");
        ui.small(tr!(map.hold_left_mouse_button_main_map));
        ui.add_enabled_ui(!self.apply_requested && self.drag.is_none(), |ui| {
            let mut commands = Vec::new();
            let workspace = self.workspace.as_ref().unwrap();
            for (index, piece) in workspace.pieces.iter().enumerate() {
                let hover = piece.provenance.as_ref().map_or_else(
                    || piece.name.clone(),
                    |p| {
                        tr!(
                            map.name_source_sha256_hash_size_bytes,
                            name = piece.name,
                            source = p.source,
                            hash = p.source_sha256,
                            size = p.byte_length
                        )
                    },
                );
                if ui
                    .add(
                        egui::Button::new(&piece.name)
                            .selected(self.selected == index)
                            .wrap_mode(egui::TextWrapMode::Truncate),
                    )
                    .on_hover_text(hover)
                    .clicked()
                {
                    commands.push(LayerCommand::Select(index));
                }
                ui.small(tr!(
                    map.theater_count_cells,
                    theater = theater_label(&piece.theater),
                    count = piece.clip.cells.len()
                ));
            }
            ui.separator();
            theme::section(ui, tr!(map.layer_position), "");
            let mut offset = workspace.pieces[self.selected].offset;
            let mut position_changed = false;
            for (axis, label) in [tr!(map.map_x_offset), tr!(map.map_y_offset)]
                .into_iter()
                .enumerate()
            {
                ui.horizontal(|ui| {
                    ui.label(label);
                    position_changed |= ui
                        .add(egui::DragValue::new(&mut offset[axis]).range(-1024..=1024))
                        .changed();
                });
            }
            if position_changed {
                commands.push(LayerCommand::Offset {
                    index: self.selected,
                    value: offset,
                });
            }
            if self.selected > 0 && ui.button(tr!(map.remove_selected_map)).clicked() {
                commands.push(LayerCommand::Remove(self.selected));
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        self.selected > 1,
                        egui::Button::new(tr!(map.move_down_one_layer)),
                    )
                    .clicked()
                {
                    commands.push(LayerCommand::Reorder {
                        index: self.selected,
                        to: self.selected - 1,
                    });
                }
                if ui
                    .add_enabled(
                        self.selected > 0 && self.selected + 1 < workspace.pieces.len(),
                        egui::Button::new(tr!(map.move_up_one_layer)),
                    )
                    .clicked()
                {
                    commands.push(LayerCommand::Reorder {
                        index: self.selected,
                        to: self.selected + 1,
                    });
                }
            });
            ui.small(tr!(map.maps_later_list_cover_earlier_maps));
            if !commands.is_empty()
                && let Err(error) = self.layer_commands(&commands)
            {
                self.message = format!("{error:#}");
            }
        });
        if !self.message.is_empty() {
            ui.colored_label(theme::ACCENT, &self.message);
        }
    }

    fn contains(&self, index: usize, at: [i32; 2]) -> bool {
        let p = &self.workspace.as_ref().unwrap().pieces[index];
        let source = [at[0] - p.offset[0], at[1] - p.offset[1]];
        if source.iter().any(|&v| !(0..1024).contains(&v)) {
            return false;
        }
        let at = [source[0] as u16, source[1] as u16];
        p.clip.cells.binary_search_by_key(&at, |c| c.at).is_ok()
    }

    pub(super) fn canvas(
        &mut self,
        ui: &egui::Ui,
        scene: &MapScene,
        rect: egui::Rect,
        response: &egui::Response,
        camera: &crate::camera::MapCamera,
        panning: bool,
    ) {
        let (press, down, release, secondary) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
                i.pointer.button_pressed(egui::PointerButton::Secondary),
            )
        });
        if secondary && self.drag.is_some() {
            self.cancel_drag();
        }
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let world = pointer.map(|p| camera.world_point(rect, p));
        if !self.apply_requested
            && !panning
            && press
            && response.contains_pointer()
            && let Some(world) = world
        {
            let hit = |index: usize| {
                let piece = &self.workspace.as_ref().unwrap().pieces[index];
                self.layers
                    .iter()
                    .find(|l| Arc::ptr_eq(&l.source, &piece.clip))
                    .and_then(|layer| {
                        layer
                            .scene
                            .pick(world - translation(piece.offset))
                            .map(|i| {
                                let c = &layer.scene.cells[i];
                                [
                                    i32::from(c.rx) + piece.offset[0],
                                    i32::from(c.ry) + piece.offset[1],
                                ]
                            })
                    })
            };
            let cached = hit(self.selected)
                .filter(|&at| self.contains(self.selected, at))
                .or_else(|| {
                    (0..self.workspace.as_ref().unwrap().pieces.len())
                        .rev()
                        .find_map(hit)
                });
            let sample = world + translation(self.published_shift);
            let at = cached.or_else(|| {
                scene.pick(sample).map(|i| {
                    let c = &scene.cells[i];
                    [
                        i32::from(c.rx) - self.published_shift[0],
                        i32::from(c.ry) - self.published_shift[1],
                    ]
                })
            });
            if let Some(at) = at {
                let selected = self
                    .contains(self.selected, at)
                    .then_some(self.selected)
                    .or_else(|| {
                        (0..self.workspace.as_ref().unwrap().pieces.len())
                            .rev()
                            .find(|&i| self.contains(i, at))
                    });
                if let Some(selected) = selected {
                    if let Err(error) = self.layer_commands(&[LayerCommand::Select(selected)]) {
                        self.message = format!("{error:#}");
                        return;
                    }
                    self.drag = Some((
                        world,
                        self.workspace.as_ref().unwrap().pieces[selected].offset,
                    ));
                }
            }
        }
        if !panning
            && (down || release)
            && let (Some((start, offset)), Some(world)) = (self.drag, world)
        {
            let d = world - start;
            let next = [
                (offset[0] + (d.x / 60. + d.y / 30.).round() as i32).clamp(-1024, 1024),
                (offset[1] + (d.y / 30. - d.x / 60.).round() as i32).clamp(-1024, 1024),
            ];
            if next != self.workspace.as_ref().unwrap().pieces[self.selected].offset
                && let Err(error) = self.layer_commands(&[LayerCommand::Offset {
                    index: self.selected,
                    value: next,
                }])
            {
                self.message = format!("{error:#}");
            }
        }
        if release || !down {
            self.drag = None;
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(if self.drag.is_some() || panning {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
    }

    pub(super) fn outline(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
    ) {
        use crate::editing::MarkerLabels;

        let p = &self.workspace.as_ref().unwrap().pieces[self.selected];
        let [min, max] = p.projected_bounds();
        let b = egui::Rect::from_min_max(
            egui::pos2(min[0] as f32 * 30. - 30., min[1] as f32 * 15. + 15.),
            egui::pos2(max[0] as f32 * 30. - 30., max[1] as f32 * 15. + 30.),
        );
        let project = |p: egui::Pos2| rect.center() + (p - camera.center) * camera.zoom;
        let outline = egui::Rect::from_min_max(project(b.min), project(b.max));
        painter.rect_stroke(
            outline,
            0.,
            egui::Stroke::new(2., theme::ACCENT),
            egui::StrokeKind::Inside,
        );
        // Keep the title and the drag instructions in separate rows, even
        // when only a corner of the selected layer is still on screen.
        let visible = rect.intersect(outline).is_positive();
        let mut area = rect.shrink(8.);
        let hint_area = if visible {
            area.with_min_y(area.top() + 28.)
        } else {
            area
        };
        if let Some(hint) = MarkerLabels::caption(
            painter,
            hint_area,
            egui::Align2::LEFT_BOTTOM,
            tr!(map.drag_whole_map_esc_right_click),
            theme::TEXT,
        ) {
            area.max.y = hint.top() - 5.;
        }
        if !visible || !area.is_positive() {
            return;
        }
        // The layer number still distinguishes names with identical prefixes.
        let title = format!("#{}  {}", self.selected + 1, p.name);
        let text =
            painter.layout_no_wrap(title.clone(), egui::FontId::proportional(12.), theme::TEXT);
        let size = (text.size() + egui::vec2(16., 8.))
            .min(egui::vec2(320., 28.))
            .min(area.size());
        let origin =
            (outline.min + egui::vec2(6., 6.)).clamp(area.min, (area.max - size).max(area.min));
        MarkerLabels::caption(
            painter,
            egui::Rect::from_min_size(origin, size),
            egui::Align2::LEFT_TOP,
            &title,
            theme::ACCENT,
        );
    }
}

impl MapView {
    pub(super) fn open_map_management(&mut self, _ctx: &egui::Context, import: bool) {
        if (!self.workbench.management.open && (self.loading || self.editing_blocked()))
            || self.editor.gesture_active()
            || !self.editor.check_property_draft()
        {
            return;
        }
        let Some(doc) = self.editor.document() else {
            return;
        };
        if let Err(error) = self.workbench.management.prepare(doc, self.name.clone()) {
            self.status = format!("{error:#}");
            return;
        }
        if let Some(scene) = &self.scene {
            crate::flat_view::set_enabled(&mut self.editor, scene, &mut self.center, false);
        }
        self.editor.set_framework(false);
        if import {
            self.workbench.management.import_requested = true;
        }
    }

    pub(super) fn poll_map_management(&mut self, ctx: &egui::Context) {
        self.poll_agent_composition(ctx);
        let Some(scene) = &self.scene else { return };
        self.workbench.management.poll(ctx, &mut self.editor, scene);
        if let Err(error) = self.workbench.management.poll_layers(ctx, &self.directory) {
            self.workbench.management.message = format!("{error:#}");
        }
        let m = &mut self.workbench.management;
        self.center += std::mem::take(&mut m.camera_shift);
        if m.restore_requested {
            m.restore_requested = false;
            self.generation += 1;
            self.loader.cancel(self.generation);
            self.loading = false;
            self.editor.refresh = true;
        }
    }
}

#[cfg(test)]
mod tests;
