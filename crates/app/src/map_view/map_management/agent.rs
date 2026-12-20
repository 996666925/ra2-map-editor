//! Application-facing composition commands, sharing the actual GUI workspace.
use super::*;
use anyhow::ensure;
use ra2_map_mcp::contracts::{
    CompositionLayerOperation as Layer, CompositionOperation as Op, CompositionSourcePage,
    EditorJob,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

enum Work {
    Imported(Workspace, Value),
    Preview(Prepared),
}
pub(super) struct Task {
    id: String,
    client: String,
    operation: &'static str,
    baseline: Value,
    started: Instant,
    result: mpsc::Receiver<Result<Work>>,
}
static ACTIVE_TASKS: AtomicUsize = AtomicUsize::new(0);
struct TaskLease;
impl Drop for TaskLease {
    fn drop(&mut self) {
        ACTIVE_TASKS.fetch_sub(1, Ordering::AcqRel);
    }
}

impl MapManagement {
    fn record_job(&mut self, client: &str, id: &str, operation: &str, status: &str, output: Value) {
        if self.agent_jobs.len() >= 24 {
            self.agent_jobs.pop_front();
        }
        self.agent_jobs.push_back(json!({"client":client,"job_id":id,"operation":operation,"status":status,"output":output}));
    }
}

pub(super) struct Entry {
    previous: MapManagement,
    center: egui::Pos2,
    zoom: f32,
    fit: bool,
    flat: bool,
    framework: bool,
    page: bool,
    client: String,
}

impl MapView {
    pub(crate) fn agent_composition_job(
        &mut self,
        request: &EditorJob,
        client: &str,
        ctx: &egui::Context,
    ) -> Result<Value> {
        let reference = match request {
            EditorJob::Get { reference }
            | EditorJob::Cancel { reference, .. }
            | EditorJob::Release { reference, .. } => reference,
        };
        let job = self.agent_composition_observation(client, Some(reference))?["last_job"].clone();
        match request {
            EditorJob::Get { .. } => {}
            EditorJob::Cancel { .. } => {
                ensure!(
                    job["status"] == "preparing",
                    "Only a preparing composition job can be cancelled; release a finished result instead"
                );
                let task = self
                    .workbench
                    .management
                    .agent_task
                    .take()
                    .context("Composition job is no longer preparing")?;
                // The client and exact task ID were checked by the observation lookup.
                self.workbench.management.record_job(
                    &task.client,
                    &task.id,
                    task.operation,
                    "cancelled",
                    json!({"late_result_discarded":true}),
                );
                ctx.request_repaint();
            }
            EditorJob::Release { .. } => {
                ensure!(
                    job["status"] != "preparing",
                    "Cancel the preparing composition job before releasing its result"
                );
                let m = &mut self.workbench.management;
                let prepared_id = job["output"]["preparation_id"].as_str();
                if m.ready_client.as_deref() == Some(client)
                    && m.ready
                        .as_ref()
                        .is_some_and(|ready| Some(ready.id.as_str()) == prepared_id)
                {
                    m.ready = None;
                    m.ready_client = None;
                    m.ready_resources = None;
                }
                let retained = m
                    .agent_jobs
                    .iter_mut()
                    .find(|entry| entry["client"] == client && entry["job_id"] == *reference)
                    .context("Composition result is no longer retained")?;
                retained["status"] = json!("released");
                retained["output"] = json!({});
                ctx.request_repaint();
            }
        }
        let mut result =
            self.agent_composition_observation(client, Some(reference))?["last_job"].clone();
        result["effect"] = json!("composition_job");
        result["undo_policy"] = json!("no_map_history");
        Ok(result)
    }

    fn composition_guard(&self, ctx: &egui::Context) -> Result<()> {
        ensure!(
            self.scene.is_some() && self.editor.document().is_some(),
            "Open an editable map first"
        );
        ensure!(
            !self.loading
                && !self.sprite_library_pending
                && !self.editor.refresh
                && !self.editor.structural_refresh_pending()
                && !self.resource_committing,
            "Wait for map and resource loading"
        );
        ensure!(
            !self.editor.gesture_active()
                && !self.editor.saving
                && !self.editor.object_properties_dirty()
                && !self.workbench.canvas_drag.active()
                && !self.workbench.management.dragging()
                && !ctx.text_edit_focused()
                && !ctx.input(|i| i.pointer.any_down())
                && !crate::form_edit::popup_open(ctx)
                && !crate::map_ui_layout::modal_open(ctx),
            "Finish active gesture, input or property draft"
        );
        ensure!(
            self.pending.is_none()
                && !self.workbench.new_map
                && !self.workbench.random_map
                && !self.workbench.settings
                && !self.workbench.playtest
                && !self.workbench.help
                && !self.workbench.wasm_mission.open
                && !self.workbench.mission.open
                && !self.workbench.mission.campaign.open
                && !self.workbench.map_settings.open
                && !self.workbench.map_settings.agent_view_blocked(),
            "Finish the current dialog or form"
        );
        ensure!(
            !self.workbench.management.apply_requested
                && !self.workbench.management.import_requested,
            "Wait for the current composition operation"
        );
        ensure!(
            !self.workbench.management.open
                || self
                    .workbench
                    .management
                    .workspace
                    .as_ref()
                    .is_some_and(|w| w.matches(self.editor.document().unwrap())),
            "Document changed since composition entry; finish the existing workspace in the GUI"
        );
        Ok(())
    }

    pub(crate) fn agent_composition_state(&self, ctx: &egui::Context) -> Value {
        let m = &self.workbench.management;
        json!({"document":self.editor.document().map(|d|json!({"id":d.id.to_string(),"revision":d.edit_revision().to_string()})),
            "resources":self.scene.as_ref().map(|s|s.revision.id()),
            "open":m.open,"draft_id":m.draft_id,"draft_revision":m.revision.to_string(),
            "layer_count":m.workspace.as_ref().map_or(0, |w|w.pieces.len()),"selected_index":m.workspace.as_ref().map(|_|m.selected),
            "cancel_available":m.open && m.agent_entry.is_some(),"available":self.composition_guard(ctx).is_ok(),
            "unavailable_reason":self.composition_guard(ctx).err().map(|e|e.to_string()),
            "camera":{"center_world":[self.center.x,self.center.y],"zoom":self.zoom,"fit_pending":self.fit},
            "mode":{"flat":self.editor.flat_view,"framework":self.editor.framework},
            "preparation":m.ready.as_ref().filter(|p|p.revision==m.revision).map(|p|&p.output)})
    }

    pub(crate) fn agent_composition_observation(
        &self,
        client: &str,
        job_id: Option<&str>,
    ) -> Result<Value> {
        let m = &self.workbench.management;
        let mut job = if let Some(task) = m
            .agent_task
            .as_ref()
            .filter(|t| t.client == client && job_id.is_none_or(|id| id == t.id))
        {
            Some(json!({"job_id":task.id,"operation":task.operation,"status":"preparing"}))
        } else {
            m.agent_jobs
                .iter()
                .rev()
                .find(|j| j["client"] == client && job_id.is_none_or(|id| j["job_id"] == id))
                .cloned()
        };
        ensure!(
            job_id.is_none() || job.is_some(),
            "Unknown composition job or another client's job; retained within current workspace only"
        );
        if let Some(object) = job.as_mut().and_then(Value::as_object_mut) {
            object.remove("client");
        }
        Ok(
            json!({"layer_pending":m.layer_pending,"layer_failed":m.layer_failed,
            "agent_busy":m.agent_task.is_some(),"last_job":job,
            "composition_preparing":m.worker.is_some(),"composition_ready":m.ready.as_ref().is_some_and(|p|p.revision==m.revision),
            "message":m.message.chars().take(600).collect::<String>()}),
        )
    }

    fn start_composition_task(
        &mut self,
        client: &str,
        operation: &'static str,
        ctx: &egui::Context,
        work: impl FnOnce() -> Result<Work> + Send + 'static,
    ) -> Result<()> {
        ensure!(
            ACTIVE_TASKS
                .try_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < 2)
                    .then_some(n + 1))
                .is_ok(),
            "Two composition workers are still active; wait before starting another"
        );
        let lease = TaskLease;
        let result = ra2_map_ui::background::spawn(ctx, "agent-composition", move || {
            let _lease = lease;
            work()
        })?;
        self.workbench.management.ready = None;
        self.workbench.management.ready_client = None;
        self.workbench.management.ready_resources = None;
        let baseline = self.agent_composition_state(ctx);
        self.workbench.management.agent_task = Some(Task {
            id: ra2_map_mcp::identity("composition-job"),
            client: client.into(),
            operation,
            baseline,
            started: Instant::now(),
            result,
        });
        Ok(())
    }

    pub(super) fn poll_agent_composition(&mut self, ctx: &egui::Context) {
        let Some(task) = self.workbench.management.agent_task.take() else {
            return;
        };
        let result = match task.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) if task.started.elapsed() < Duration::from_secs(120) => {
                self.workbench.management.agent_task = Some(task);
                ctx.request_repaint_after(Duration::from_millis(16));
                return;
            }
            Err(mpsc::TryRecvError::Empty) => Err(anyhow::anyhow!(
                "Composition worker timed out after 120 seconds; late result discarded"
            )),
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("Composition worker disconnected"))
            }
        };
        let result=result.and_then(|work| {
            ensure!(task.baseline==self.agent_composition_state(ctx),"Document, resources, draft or interaction changed during preparation; late result discarded");
            self.composition_guard(ctx)?;
            Ok(work)
        });
        let (status, output) = match result {
            Ok(Work::Imported(workspace, output)) => {
                let m = &mut self.workbench.management;
                m.selected = workspace.pieces.len() - 1;
                m.workspace = Some(workspace);
                m.changed();
                ("complete", output)
            }
            Ok(Work::Preview(prepared)) => {
                let output = prepared.output.clone();
                self.workbench.management.ready = Some(prepared);
                self.workbench.management.ready_client = Some(task.client.clone());
                self.workbench.management.ready_resources =
                    Some(json!(self.scene.as_ref().map(|s| s.revision.id())));
                ("complete", output)
            }
            Err(error) => (
                "failed",
                json!({"error_detail":format!("{error:#}").chars().take(1600).collect::<String>()}),
            ),
        };
        self.workbench.management.record_job(
            &task.client,
            &task.id,
            task.operation,
            status,
            output,
        );
    }

    pub(crate) fn agent_composition_page(&self, offset: usize, limit: usize) -> Result<Value> {
        ensure!((1..=10).contains(&limit), "Layer page limit must be 1..10");
        let m = &self.workbench.management;
        let pieces = m
            .workspace
            .as_ref()
            .map(|w| w.pieces.as_slice())
            .unwrap_or(&[]);
        ensure!(offset <= pieces.len(), "Layer page offset exceeds total");
        let mut items = Vec::new();
        let mut bytes = 0;
        for (index, p) in pieces.iter().enumerate().skip(offset).take(limit) {
            let provenance = p.provenance.as_ref().map(|source| {
                let content_id = vera20k_core::util::sha256::sha256_hex(source.source.as_bytes());
                json!({
                    "source":source.source.chars().take(240).collect::<String>(),
                    "source_truncated":source.source.chars().count()>240,
                    "source_sha256":source.source_sha256,"byte_length":source.byte_length,
                    "source_content_id":content_id,"source_total_utf8_bytes":source.source.len(),
                    "source_read":{"tool":"editor_composition_state","arguments":{"source_page":{
                        "layer_index":index,"content_id":content_id,"offset":0,"limit":1024
                    }}}
                })
            });
            let item = json!({"index":index,"name":p.name,"theater":p.theater,"offset":p.offset,
                "cells":p.clip.cells.len(),"records":p.clip.records.len(),"projected_bounds":p.projected_bounds(),
                "base":index==0,"provenance":provenance});
            let length = serde_json::to_vec(&item)?.len();
            if !items.is_empty() && bytes + length > 1800 {
                break;
            }
            bytes += length;
            items.push(item);
        }
        let next = offset + items.len();
        Ok(
            json!({"layers":{"items":items,"offset":offset,"total":pieces.len(),"next_offset":(next<pieces.len()).then_some(next)}}),
        )
    }

    pub(crate) fn agent_composition_source_page(
        &self,
        request: &CompositionSourcePage,
    ) -> Result<Value> {
        ensure!(
            (4..=2048).contains(&request.limit),
            "Composition source page limit must be 4..2048 UTF8 bytes"
        );
        let source = &self
            .workbench
            .management
            .workspace
            .as_ref()
            .and_then(|workspace| workspace.pieces.get(request.layer_index))
            .and_then(|piece| piece.provenance.as_ref())
            .context(
                "Layer has no retained source provenance; read editor_composition_state again",
            )?
            .source;
        let digest = vera20k_core::util::sha256::sha256_hex(source.as_bytes());
        ensure!(
            request.content_id == digest,
            "Composition source content or layer index changed; read editor_composition_state again"
        );
        let start = usize::try_from(request.offset).context("Source offset is out of range")?;
        ensure!(
            start <= source.len() && source.is_char_boundary(start),
            "Composition source offset must be a UTF8 boundary within the source text"
        );
        let mut end = start
            .saturating_add(usize::from(request.limit))
            .min(source.len());
        while !source.is_char_boundary(end) {
            end -= 1;
        }
        Ok(
            json!({"layer_index":request.layer_index,"content_id":digest,"full_sha256":digest,
            "offset":start,"offset_units":"utf8_bytes","limit":request.limit,
            "text":&source[start..end],"utf8_bytes":end-start,"total_utf8_bytes":source.len(),
            "next_offset":(end<source.len()).then_some(end),
            "next_arguments":(end<source.len()).then(||json!({"source_page":{
                "layer_index":request.layer_index,"content_id":digest,"offset":end,"limit":request.limit
            }}))}),
        )
    }

    pub(crate) fn agent_composition_edit(
        &mut self,
        op: &Op,
        client: &str,
        show_map: &mut bool,
        ctx: &egui::Context,
    ) -> Result<()> {
        self.composition_guard(ctx)?;
        ensure!(
            matches!(op, Op::Cancel) || self.workbench.management.agent_task.is_none(),
            "Wait for the current composition job or cancel this Agent workspace"
        );
        match op {
            Op::Begin => {
                ensure!(
                    !self.workbench.management.open,
                    "Composition workspace is already open"
                );
                let mut fresh = MapManagement {
                    gpu_state: self.workbench.management.gpu_state.clone(),
                    ..Default::default()
                };
                fresh.prepare(self.editor.document().unwrap(), self.name.clone())?;
                let entry = Entry {
                    center: self.center,
                    zoom: self.zoom,
                    fit: self.fit,
                    flat: self.editor.flat_view,
                    framework: self.editor.framework,
                    page: *show_map,
                    client: client.into(),
                    previous: std::mem::replace(&mut self.workbench.management, fresh),
                };
                self.open_map_management(ctx, false);
                self.center += std::mem::take(&mut self.workbench.management.camera_shift);
                self.fit = false;
                self.workbench.management.agent_entry = Some(Box::new(entry));
            }
            Op::Cancel => {
                let m = &self.workbench.management;
                ensure!(m.open, "No unapplied composition workspace");
                let entry = m
                    .agent_entry
                    .as_ref()
                    .context("This workspace was not opened by an Agent; finish it in the GUI")?;
                ensure!(
                    entry.client == client,
                    "Composition belongs to another client"
                );
                ensure!(
                    m.workspace
                        .as_ref()
                        .is_some_and(|w| w.matches(self.editor.document().unwrap())),
                    "Document changed since composition entry"
                );
                let mut entry = self.workbench.management.agent_entry.take().unwrap();
                if let Some(task) = self.workbench.management.agent_task.take() {
                    self.workbench.management.record_job(
                        &task.client,
                        &task.id,
                        task.operation,
                        "cancelled",
                        json!({"late_result_discarded":true}),
                    );
                }
                for job in std::mem::take(&mut self.workbench.management.agent_jobs) {
                    if entry.previous.agent_jobs.len() >= 24 {
                        entry.previous.agent_jobs.pop_front();
                    }
                    entry.previous.agent_jobs.push_back(job);
                }
                let scene = self.scene.as_ref().unwrap();
                crate::flat_view::set_enabled(
                    &mut self.editor,
                    scene,
                    &mut self.center,
                    entry.flat,
                );
                self.editor.set_framework(entry.framework);
                self.center = entry.center;
                self.zoom = entry.zoom;
                self.fit = entry.fit;
                *show_map = entry.page;
                self.workbench.management = entry.previous;
            }
            Op::Import { .. } | Op::ImportMany { .. } => {
                let m = &self.workbench.management;
                ensure!(m.open, "Begin a composition workspace first");
                let (paths, multiple) = match op {
                    Op::Import { path } => (vec![path.clone()], false),
                    Op::ImportMany { paths } => (paths.clone(), true),
                    _ => unreachable!(),
                };
                ensure!(
                    (1..=16).contains(&paths.len()),
                    "Import 1..16 maps per request"
                );
                ensure!(
                    m.workspace.as_ref().unwrap().pieces.len() + paths.len() <= 64,
                    "Composition supports at most 64 layers"
                );
                let paths = paths.into_iter().map(PathBuf::from).collect::<Vec<_>>();
                ensure!(
                    paths
                        .iter()
                        .all(|path| path.is_absolute() && path.as_os_str().len() <= 32767),
                    "Import source paths must be absolute and at most 32767 characters"
                );
                let reads_ares = self.editor.document().unwrap().base.reads_ares;
                let mut workspace = m.workspace.as_ref().unwrap().fork();
                self.start_composition_task(
                    client,
                    if multiple { "import_many" } else { "import" },
                    ctx,
                    move || {
                        let mut outputs = Vec::with_capacity(paths.len());
                        for path in paths {
                            let (name, source, provenance) = read_import(&path, reads_ares)
                                .with_context(|| format!("Read {}", path.display()))?;
                            let mut output = serde_json::to_value(&provenance)?;
                            workspace
                                .import_with_provenance(name, &source, provenance)
                                .with_context(|| format!("Import {}", path.display()))?;
                            let p = workspace.pieces.last().unwrap();
                            output["index"] = json!(workspace.pieces.len() - 1);
                            if multiple {
                                output.as_object_mut().unwrap().remove("source");
                            } else {
                                output["cells"] = json!(p.clip.cells.len());
                                output["records"] = json!(p.clip.records.len());
                                output["theater"] = json!(p.theater);
                                output["offset"] = json!(p.offset);
                            }
                            outputs.push(output);
                        }
                        let output = if multiple {
                            json!({"count":outputs.len(),"layers":outputs})
                        } else {
                            outputs.pop().unwrap()
                        };
                        Ok(Work::Imported(workspace, output))
                    },
                )?;
            }
            Op::Preview => {
                let m = &self.workbench.management;
                ensure!(
                    m.open && m.worker.is_none(),
                    "Open an idle composition workspace first"
                );
                let workspace = m.workspace.as_ref().unwrap().fork();
                let revision = m.revision;
                let doc = self.editor.document().unwrap();
                let snapshot = doc.snapshot();
                let edit_revision = doc.edit_revision();
                let scene = self.scene.as_ref().unwrap();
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
                self.start_composition_task(client, "preview", ctx, move || {
                    prepare_composition(workspace, revision, snapshot, edit_revision, footprints)
                        .map(Work::Preview)
                })?;
            }
            Op::Apply { preparation_id } => {
                let m = &mut self.workbench.management;
                ensure!(
                    m.open
                        && m.ready_client.as_deref() == Some(client)
                        && m.ready
                            .as_ref()
                            .is_some_and(|p| p.id == *preparation_id && p.revision == m.revision),
                    "Preparation expired, belongs to another client or is not ready; preview the current draft"
                );
                ensure!(
                    m.ready_resources.as_ref()
                        == Some(&json!(self.scene.as_ref().map(|s| s.revision.id()))),
                    "Resources changed since composition preparation; preview again"
                );
                let output = m.ready.as_ref().unwrap().output.clone();
                let changed = m.apply_ready(&mut self.editor)?;
                m.record_job(
                    client,
                    &ra2_map_mcp::identity("composition-apply"),
                    "apply",
                    "complete",
                    json!({"preparation":output,"changed":changed}),
                );
                self.center += std::mem::take(&mut m.camera_shift);
            }
            Op::Show => {
                ensure!(
                    self.workbench.management.open,
                    "Begin a composition workspace first"
                );
                *show_map = true;
            }
            Op::CameraSet { .. } | Op::CameraPan { .. } | Op::CameraZoom { .. } => {
                use ra2_map_mcp::contracts::MapViewOperation;
                ensure!(
                    self.workbench.management.open,
                    "Begin a composition workspace first"
                );
                let operation = match op {
                    Op::CameraSet { center_world, zoom } => MapViewOperation::CameraSet {
                        center_world: *center_world,
                        zoom: *zoom,
                    },
                    Op::CameraPan { delta_world } => MapViewOperation::CameraPan {
                        delta_world: *delta_world,
                    },
                    Op::CameraZoom { zoom, anchor_world } => MapViewOperation::CameraZoom {
                        zoom: *zoom,
                        anchor_world: *anchor_world,
                    },
                    _ => unreachable!(),
                };
                let mut camera = crate::camera::MapCamera {
                    center: self.center,
                    zoom: self.zoom,
                };
                super::super::presentation::camera_operation(&mut camera, &operation)?;
                self.center = camera.center;
                self.zoom = camera.zoom;
                self.fit = false;
            }
            Op::Layers { operations } => {
                let commands = operations
                    .iter()
                    .map(|op| match op {
                        Layer::Select { index } => LayerCommand::Select(*index),
                        Layer::Offset { index, value } => LayerCommand::Offset {
                            index: *index,
                            value: *value,
                        },
                        Layer::Rename { index, name } => LayerCommand::Rename {
                            index: *index,
                            name: name.clone(),
                        },
                        Layer::Remove { index } => LayerCommand::Remove(*index),
                        Layer::Reorder { index, to } => LayerCommand::Reorder {
                            index: *index,
                            to: *to,
                        },
                    })
                    .collect::<Vec<_>>();
                self.workbench.management.layer_commands(&commands)?;
            }
            Op::Fit | Op::Focus { .. } => {
                let m = &self.workbench.management;
                ensure!(m.open, "Begin a composition workspace first");
                let bounds = if let Op::Focus { index } = op {
                    let p = m
                        .workspace
                        .as_ref()
                        .unwrap()
                        .pieces
                        .get(*index)
                        .context("Layer index does not exist")?;
                    let [min, max] = p.projected_bounds();
                    egui::Rect::from_min_max(
                        egui::pos2(
                            min[0] as f32 * 30. - 30.,
                            min[1] as f32 * 15. + 15. - f32::from(p.max_level) * 15.,
                        ),
                        egui::pos2(max[0] as f32 * 30. - 30., max[1] as f32 * 15. + 30.),
                    )
                } else {
                    m.world_bounds()
                };
                let rect = self
                    .workbench
                    .canvas_rect
                    .context("Show a visible map canvas before fitting")?;
                ensure!(
                    *show_map && rect.is_finite() && rect.is_positive(),
                    "Show a visible map canvas before fitting"
                );
                let camera = crate::camera::MapCamera::fit(bounds, rect.size());
                self.center = camera.center;
                self.zoom = camera.zoom;
                self.fit = false;
            }
        }
        ctx.request_repaint();
        Ok(())
    }
}
