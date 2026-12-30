//! Document candidates prepare off the UI thread and publish only after a baseline check.
use super::*;
use anyhow::Context as _;
use anyhow::{bail, ensure};
use ra2_map_mcp::{Mode, contracts::*};
use std::collections::VecDeque;

const MAX_CANDIDATES: usize = 2;
#[cfg(test)]
mod archive_tests;
mod continuations;
mod structure_report;
mod structures;
mod validation;

#[derive(Clone, PartialEq, Eq)]
struct Baseline {
    generation: u64,
    document: Option<(u64, u64)>,
    target: Option<PathBuf>,
    input: Option<ra2_map_document::source::MapInput>,
    resources: Option<String>,
    dirty: bool,
    unsaved_sketch: Option<String>,
    directory: PathBuf,
}
impl Baseline {
    fn current(view: &MapView) -> Self {
        Self {
            generation: view.generation,
            document: view.editor.document().map(|d| (d.id, d.edit_revision())),
            target: view.editor.target().cloned(),
            input: view.editor.source_input().cloned(),
            resources: view.scene.as_ref().map(|s| s.revision.id()),
            dirty: view.editor.dirty() || view.editor.sketch.dirty(),
            unsaved_sketch: view
                .editor
                .sketch_id()
                .filter(|_| view.editor.sketch.dirty()),
            directory: view.directory.clone(),
        }
    }
}
struct Context {
    id: String,
    client: String,
    baseline: Baseline,
}
struct Candidate {
    id: String,
    request: Call,
    baseline: Baseline,
    discard_dirty: bool,
    auto_apply: bool,
    status: &'static str,
    error: Option<String>,
    stage: &'static str,
    loader: Option<MapLoader>,
    prepared: Option<crate::map_loader::MapResult>,
    validation: Option<mpsc::Receiver<Result<()>>>,
    application: Option<Call>,
    applied_document: Option<String>,
    recovery_read: Option<mpsc::Receiver<Result<Recovery>>>,
    recovery: Option<Recovery>,
    structure_read: Option<mpsc::Receiver<Result<structures::Structure>>>,
    structure: Option<structures::Structure>,
    shadow: Option<continuations::Shadow>,
    promotion: Option<continuations::Promotion>,
}
#[derive(Clone)]
struct Recovery {
    path: PathBuf,
    meta: ra2_map_io::editor_io::RecoveryMeta,
    bytes: Arc<[u8]>,
    stamp: ra2_map_io::editor_io::Stamp,
    resources: Option<ra2_map_assets::map_resources::MapResources>,
}
#[derive(Default)]
pub(super) struct Documents {
    contexts: VecDeque<Context>,
    plans: VecDeque<Candidate>,
    completed: Vec<(Call, Value)>,
    pub gpu: Option<egui_wgpu::RenderState>,
}

impl Documents {
    /// Authenticate through existing root/shadow query routing, then capture
    /// that exact root's immutable palette (sparse descendants share resources).
    pub(super) fn terrain_atlas(
        &mut self,
        call: &Call,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Option<Result<ra2_map_scene::terrain_catalog::AtlasSnapshot>> {
        let context = call.arguments["context_id"].as_str().unwrap_or("");
        let index = call.arguments["candidate"]["plan_id"]
            .as_str()
            .and_then(|id| self.shadow_root(&call.client, id))
            .or_else(|| self.context_root(&call.client, context))?;
        Some((|| {
            let request: ra2_map_mcp::domains::EditorQuery =
                serde_json::from_value(call.arguments.clone())?;
            let ra2_map_mcp::domains::Query::TerrainAtlas { references, mode } = request.query
            else {
                anyhow::bail!("Expected terrain_atlas query")
            };
            let mut read = call.clone();
            read.tool = "editor_query".into();
            read.arguments["query"] = json!({"kind":"terrain_catalog"});
            read.arguments["offset"] = json!(0);
            read.arguments["limit"] = json!(1);
            let result = if self.handles_shadow(&read) {
                self.handle_shadow(&read, view, ctx)?
            } else {
                self.query_candidate(&read, view)?
            };
            ensure!(
                result.get("error").is_none(),
                "Candidate atlas query rejected: {result}"
            );
            let scene = self.plans[index]
                .prepared
                .as_ref()
                .context("Prepared scene unavailable")?
                .result
                .as_ref()
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
            ra2_map_scene::terrain_catalog::AtlasSnapshot::capture_mode(
                scene,
                &references,
                matches!(mode, ra2_map_mcp::domains::TerrainAtlasMode::Geometry),
            )
        })())
    }
    pub(super) fn job_id(&self, client: &str, reference: &str) -> Option<String> {
        self.plans
            .iter()
            .find(|p| {
                p.request.client == client
                    && (p.id == reference
                        || p.request.arguments["request_id"] == reference
                        || p.application
                            .as_ref()
                            .is_some_and(|call| call.arguments["request_id"] == reference))
            })
            .map(|p| p.id.clone())
            .or_else(|| self.nested_job(client, reference))
    }
    fn ready_candidate(
        &self,
        client: &str,
        context: &str,
        identity: &ra2_map_mcp::domains::PlanIdentity,
        view: &MapView,
    ) -> Result<&Candidate> {
        ensure!(identity.generation == 1, "Candidate generation mismatch");
        let plan = self
            .plans
            .iter()
            .find(|p| p.id == identity.plan_id && p.request.client == client)
            .context("Candidate expired or belongs to another client")?;
        ensure!(
            plan.request.arguments["context_id"] == context
                || plan
                    .shadow
                    .as_ref()
                    .is_some_and(|s| s.state.owns_context(client, context)),
            "Use the candidate's original application context"
        );
        ensure!(
            plan.status == "ready" && plan.baseline == Baseline::current(view),
            "Candidate is preparing, stale, committed or discarded; poll edit_status"
        );
        Ok(plan)
    }
    pub fn query_candidate(&mut self, call: &Call, view: &MapView) -> Result<Value> {
        if self.owns_nested(
            &call.client,
            call.arguments["candidate"]["plan_id"]
                .as_str()
                .unwrap_or(""),
        ) {
            return self.query_nested(call, view);
        }
        let request: ra2_map_mcp::domains::EditorQuery =
            serde_json::from_value(call.arguments.clone())?;
        let identity = request
            .candidate
            .as_ref()
            .context("Specify a prepared document candidate")?;
        let plan = self.ready_candidate(&call.client, &request.context_id, identity, view)?;
        let scene = plan
            .prepared
            .as_ref()
            .context("Close-document plans have no map to inspect")?
            .result
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error:#}"))?;
        Agent::query_prepared_scene(scene, &request)
    }
    pub fn picture(
        &self,
        call: &Call,
        view: &MapView,
    ) -> Result<(Picture, ra2_map_assets::preview::PreviewSource, Value)> {
        let request: EditorImage = serde_json::from_value(call.arguments.clone())?;
        let (scene, directory, resources, bytes) = if let Some(identity) = &request.candidate {
            let plan = self.ready_candidate(&call.client, &request.context_id, identity, view)?;
            let prepared = plan
                .prepared
                .as_ref()
                .context("Close-document candidates have no image")?;
            let scene = prepared
                .result
                .as_ref()
                .map_err(|error| anyhow::anyhow!("{error:#}"))?;
            (
                scene,
                prepared.directory.clone(),
                prepared.resources.clone(),
                scene.source.bytes().to_vec(),
            )
        } else {
            let context = self
                .contexts
                .iter()
                .find(|c| c.id == request.context_id && c.client == call.client)
                .context("Capture application_context_id using editor_get_state")?;
            ensure!(
                context.baseline == Baseline::current(view),
                "Application context changed; capture it again"
            );
            ensure!(
                !view.loading
                    && !view.sprite_library_pending
                    && !view.editor.refresh
                    && !view.editor.structural_refresh_pending(),
                "Wait for the current scene to finish loading"
            );
            let scene = view
                .scene
                .as_ref()
                .context("Open a map or specify a ready candidate")?;
            let document = view
                .editor
                .document()
                .context("Open an editable map first")?;
            (
                scene,
                view.preview_directory.clone(),
                view.preview_resources.clone(),
                document.snapshot().bytes()?,
            )
        };
        let [a, b] = request.rectangle;
        let min = [a[0].min(b[0]), a[1].min(b[1])];
        let max = [a[0].max(b[0]), a[1].max(b[1])];
        ensure!(
            max.iter().all(|v| *v < 1024),
            "Image logical coordinates must be in 0..1023"
        );
        ensure!(
            (usize::from(max[0] - min[0]) + 1) * (usize::from(max[1] - min[1]) + 1) <= 4096,
            "Image exceeds 4096 cells; choose a smaller rectangle"
        );
        let cells = (min[0]..=max[0])
            .flat_map(|x| (min[1]..=max[1]).map(move |y| [x, y]))
            .filter(|at| {
                vera20k_core::map::playfield::size_diamond_contains(
                    scene.source.header.width as i32,
                    scene.source.header.height as i32,
                    (at[0] as i16, at[1] as i16),
                )
            })
            .collect::<std::collections::BTreeSet<_>>();
        ensure!(
            !cells.is_empty(),
            "Image rectangle does not intersect the candidate's map"
        );
        let revision = scene.revision.id();
        let source = ra2_map_assets::preview::PreviewSource {
            directory,
            resources,
            theater: scene.source.header.theater.clone(),
            bundled_ice: scene.source.bundled_ice,
            revision: revision.clone(),
        };
        let result = json!({"preview_status":"pending","applied":false,"candidate_ref":request.candidate.as_ref().map(|p|p.plan_id.clone()),"generation":1,"review_kind":"document","context":{"context_ref":request.context_id},"resource_revision":revision});
        Ok((
            Picture {
                bytes,
                cells,
                resources: revision,
            },
            source,
            result,
        ))
    }
    pub fn recoveries(&self, call: &Call, view: &MapView) -> Result<Value> {
        let request: ra2_map_mcp::domains::EditorQuery =
            serde_json::from_value(call.arguments.clone())?;
        ensure!(
            matches!(request.query, ra2_map_mcp::domains::Query::Recoveries)
                && request.candidate.is_none(),
            "Recoveries are an application query"
        );
        let context = self
            .contexts
            .iter()
            .find(|c| c.id == request.context_id && c.client == call.client)
            .context("Capture an application_context_id using editor_get_state")?;
        ensure!(
            context.baseline == Baseline::current(view),
            "Application context changed; capture it again"
        );
        let total = view.editor.recoveries.len();
        let offset = request.offset as usize;
        let limit = usize::from(request.limit);
        let items=view.editor.recoveries.iter().skip(offset).take(limit).map(|entry|json!({"path":entry.path,"name":entry.meta.name,"directory":entry.meta.directory,"target":entry.meta.target,"expected":entry.meta.expected,"resource_revision":entry.meta.resource_profile,"reads_ares":entry.meta.reads_ares,"restore_tool":"document_edit","restore_operation":"restore_recovery","restored_dirty":true,"history_restored":false})).collect::<Vec<_>>();
        Ok(
            json!({"items":items,"total":total,"next_offset":(offset.saturating_add(limit)<total).then_some(offset.saturating_add(limit)),"source":"editor_recovery_scan","scan_limit":32}),
        )
    }
    pub fn capture(&mut self, client: &str, view: &MapView) -> Value {
        let id = identity("application-context");
        if self.contexts.len() == 48 {
            self.contexts.pop_front();
        }
        self.contexts.push_back(Context {
            id: id.clone(),
            client: client.into(),
            baseline: Baseline::current(view),
        });
        json!({"context_id":id,"kind":"application","document_id":view.editor.document().map(|d|d.id.to_string())})
    }
    pub(super) fn check_context(&self, client: &str, id: &str, view: &MapView) -> Result<()> {
        let context = self
            .contexts
            .iter()
            .find(|c| c.client == client && c.id == id)
            .context("Capture application_context_id using editor_get_state")?;
        ensure!(
            context.baseline == Baseline::current(view),
            "Application context changed; capture it again"
        );
        Ok(())
    }
    pub fn owns(&self, client: &str, id: &str) -> bool {
        self.plans
            .iter()
            .any(|p| p.id == id && p.request.client == client)
            || self.owns_nested(client, id)
    }
    pub fn status(&self, client: &str, id: &str, view: &MapView) -> Value {
        self.plans
            .iter()
            .find(|p| p.id == id && p.request.client == client)
            .map(|p| Self::describe(p, view))
            .or_else(|| self.nested_status(client, id, view))
            .unwrap_or_else(|| {
                failure(
                    "unknown_plan",
                    "Document plan expired or belongs to another client",
                )
            })
    }
    fn describe(plan: &Candidate, view: &MapView) -> Value {
        let status = if matches!(plan.status, "ready" | "preparing" | "validating")
            && plan.baseline != Baseline::current(view)
        {
            "stale"
        } else {
            plan.status
        };
        let mut map = plan.prepared.as_ref().and_then(|m|m.result.as_ref().ok()).map(|scene|json!({"name":plan.recovery.as_ref().map_or(scene.source.name.as_str(),|r|r.meta.name.as_str()),"source_name":scene.source.name,"title":scene.source.title,"theater":scene.source.header.theater,"width":scene.source.header.width,"height":scene.source.header.height,"resource_revision":scene.revision.id()}));
        if let (Some(map), Some(scene)) = (
            map.as_mut(),
            plan.prepared.as_ref().and_then(|m| m.result.as_ref().ok()),
        ) {
            let source = plan
                .promotion
                .as_ref()
                .and_then(|p| p.source.as_ref())
                .map(|(input, _, origin)| (Some(input), origin.as_str()))
                .unwrap_or((scene.source.input.as_ref(), scene.source.origin.as_str()));
            map["source"] = json!(source.0);
            map["source_origin"] = json!(source.1);
            map["source_stamp"] = json!(
                plan.promotion
                    .as_ref()
                    .and_then(|p| p.source.as_ref())
                    .map_or_else(
                        || ra2_map_io::editor_io::Stamp::bytes(scene.source.bytes()),
                        |(_, stamp, _)| *stamp
                    )
            );
            map["directory"] = json!(plan.prepared.as_ref().map(|m| &m.directory));
            map["target"] = json!(
                plan.recovery
                    .as_ref()
                    .and_then(|r| r.meta.target.as_deref())
                    .or_else(|| source.0.and_then(MapInput::disk_path))
            );
        }
        let mut result = json!({"plan_id":plan.id,"generation":1,"kind":if plan.request.tool=="map_structure_edit" {"map_structure"}else{"document_replacement"},"status":status,"applied":matches!(plan.status,"applied"|"included_in_commit"),"stage":plan.stage,"error_detail":plan.error,"map":map,"structure":plan.structure.as_ref().map(|structure| structure.describe(&plan.id)),"recovery":plan.recovery.as_ref().map(|r|json!({"path":r.path,"target":r.meta.target,"restored_dirty":true,"history_restored":false})),"document_id":plan.applied_document,"undo_policy":if plan.request.tool=="map_structure_edit" {"one_history_step"}else{"document_switch_starts_new_history"},"dirty_policy":if plan.request.tool=="map_structure_edit" {"edit_current_document"}else if plan.discard_dirty {"discard"} else {"reject"}});
        if let Some(promotion) = plan.promotion.as_ref() {
            result["kind"] = json!(if promotion.structural {
                "map_structure"
            } else {
                "document_replacement"
            });
            result["undo_policy"] = json!(if promotion.structural {
                "one_history_step"
            } else {
                "document_switch_starts_new_history"
            });
            result["root_plan_id"] = json!(promotion.root);
            result["results"] = json!(promotion.results);
            result["ancestors"] = json!(promotion.export.ancestors);
            result["transaction_ref"] = json!(promotion.transaction);
        }
        result
    }
    pub fn prepare(&mut self, call: &Call, view: &MapView, ctx: &egui::Context) -> Result<Value> {
        let request: DocumentEdit = serde_json::from_value(call.arguments.clone())?;
        let context = self
            .contexts
            .iter()
            .find(|c| c.id == request.context_id && c.client == call.client)
            .context("Application context expired; capture editor_get_state again")?;
        let baseline = Baseline::current(view);
        ensure!(
            context.baseline == baseline,
            "Document changed; capture a new application context"
        );
        ensure!(
            !view.loading
                && !view.sprite_library_pending
                && !view.editor.saving
                && !view.editor.gesture_active()
                && !view.editing_blocked(),
            "Finish the active edit, loading or dialog first"
        );
        ensure!(
            !baseline.dirty || matches!(request.dirty_policy, DirtyPolicy::Discard),
            "Current map or sketch has unsaved changes; save it or explicitly choose dirty_policy=discard"
        );
        ensure!(
            self.plans
                .iter()
                .filter(|p| matches!(p.status, "preparing" | "ready" | "validating"))
                .count()
                < MAX_CANDIDATES,
            "Two document candidates are retained; apply or discard one first"
        );
        let mut candidate = Candidate {
            id: identity("document-plan"),
            request: call.clone(),
            baseline,
            discard_dirty: matches!(request.dirty_policy, DirtyPolicy::Discard),
            auto_apply: matches!(request.mode, Mode::Apply),
            status: "preparing",
            error: None,
            stage: "Preparing document",
            loader: None,
            prepared: None,
            validation: None,
            application: None,
            applied_document: None,
            recovery_read: None,
            recovery: None,
            structure_read: None,
            structure: None,
            shadow: None,
            promotion: None,
        };
        let mut input = None;
        let (directory, name, new_map) = match request.operation {
            DocumentOperation::RestoreRecovery { path } => {
                let path = PathBuf::from(path);
                ensure!(
                    path.is_absolute(),
                    "Use an absolute recovery path from editor_query.recoveries"
                );
                let (send, receive) = mpsc::sync_channel(1);
                let wake = ctx.clone();
                std::thread::Builder::new()
                    .name("agent-recovery-read".into())
                    .spawn(move || {
                        let result = (|| -> Result<Recovery> {
                            let path = path.canonicalize()?;
                            let (meta, bytes, stamp) =
                                ra2_map_io::editor_io::read_recovery_stamped(&path)?;
                            ensure!(
                                meta.directory.is_absolute() && meta.directory.is_dir(),
                                "Recovery game directory is unavailable"
                            );
                            ensure!(
                                meta.target.as_ref().is_none_or(|p| p.is_absolute()),
                                "Recovery save target must be absolute"
                            );
                            let resources = meta
                                .target
                                .as_ref()
                                .map(|p| ra2_map_assets::map_resources::MapResources::read(p))
                                .transpose()?
                                .flatten();
                            Ok(Recovery {
                                path,
                                meta,
                                bytes: bytes.into(),
                                stamp,
                                resources,
                            })
                        })();
                        let _ = send.send(result);
                        wake.request_repaint();
                    })?;
                candidate.recovery_read = Some(receive);
                candidate.stage = "Reading recovery snapshot";
                let result = Self::describe(&candidate, view);
                self.retain(candidate);
                return Ok(result);
            }
            DocumentOperation::NewRandom { directory, options } => {
                let directory = absolute_directory(&directory)?;
                let options = random_options(options)?;
                (
                    directory,
                    "Untitled.yrm".into(),
                    Some(MapCreation::Random(options, None)),
                )
            }
            DocumentOperation::NewBlank { directory, options } => {
                let directory = absolute_directory(&directory)?;
                let options = crate::new_map::NewMapOptions {
                    title: options.title,
                    author: options.author,
                    theater: serde_json::to_value(options.theater)?
                        .as_str()
                        .unwrap()
                        .into(),
                    width: options.width,
                    height: options.height,
                    level: options.level,
                    players: options.players,
                };
                options.validate()?;
                (
                    directory,
                    "Untitled.yrm".into(),
                    Some(MapCreation::Blank(options, None)),
                )
            }
            DocumentOperation::Open {
                directory,
                path,
                source,
            } => {
                let directory = absolute_directory(&directory)?;
                let selected = match source {
                    DocumentSource::Disk => MapInput::Disk {
                        path: absolute_file(&path)?,
                    },
                    DocumentSource::Archive => MapInput::Archive { name: path },
                };
                selected.validate()?;
                let name = selected.name();
                input = Some(selected);
                (directory, name, None)
            }
            DocumentOperation::Reload => {
                let mut selected = view
                    .editor
                    .reload_input()
                    .context("Unsaved new map has no source to reload")?;
                if let MapInput::Disk { path } = &mut selected {
                    *path = absolute_file(&path.display().to_string())?;
                }
                selected.validate()?;
                let name = selected.name();
                input = Some(selected);
                (
                    absolute_directory(&view.preview_directory.display().to_string())?,
                    name,
                    None,
                )
            }
            DocumentOperation::Close => {
                candidate.status = "ready";
                candidate.stage = "Ready to close document";
                let result = Self::describe(&candidate, view);
                self.retain(candidate);
                return Ok(result);
            }
        };
        let loader = MapLoader::prepare(ctx.clone(), self.gpu.clone())?;
        if let Some(options) = new_map {
            loader.create(1, directory, name, options)?;
        } else {
            loader.request_input(1, directory, input.context("Document input is missing")?)?;
        }
        candidate.loader = Some(loader);
        let result = Self::describe(&candidate, view);
        self.retain(candidate);
        Ok(result)
    }
    fn retain(&mut self, candidate: Candidate) {
        // Bound completed metadata, but keep active candidates until they finish.
        if self.plans.len() >= 24
            && let Some(index) = self.plans.iter().position(|p| {
                !matches!(p.status, "preparing" | "ready" | "validating")
                    && !self
                        .plans
                        .iter()
                        .any(|child| child.promotion.as_ref().is_some_and(|c| c.root == p.id))
            })
        {
            self.plans.remove(index);
        }
        self.plans.push_back(candidate);
    }
    pub fn discard(&mut self, call: &Call, view: &MapView) -> Result<Value> {
        let request: EditDiscard = serde_json::from_value(call.arguments.clone())?;
        ensure!(request.generation == 1, "Candidate generation mismatch");
        if !self
            .plans
            .iter()
            .any(|p| p.id == request.plan_id && p.request.client == call.client)
        {
            return self.discard_nested(call, view);
        }
        let plan = self
            .plans
            .iter_mut()
            .find(|p| p.id == request.plan_id && p.request.client == call.client)
            .context("Unknown document plan")?;
        if !matches!(
            plan.status,
            "applied" | "included_in_commit" | "file_published" | "discarded"
        ) {
            plan.status = "discarded";
            plan.stage = "Discarded";
            plan.prepared = None;
            plan.loader = None;
            plan.validation = None;
            plan.recovery_read = None;
            plan.recovery = None;
            plan.structure_read = None;
            if let Some(structure) = &mut plan.structure {
                structure.release();
            }
            let result = Self::describe(plan, view);
            self.completed.push((plan.request.clone(), result.clone()));
            if let Some(application) = plan.application.take() {
                self.completed.push((application, result));
            }
        }
        let result = Self::describe(plan, view);
        if plan.promotion.is_some() && plan.status == "discarded" {
            self.discard_nested(call, view)?;
        }
        Ok(result)
    }
    pub fn apply(&mut self, call: &Call, view: &mut MapView, ctx: &egui::Context) -> Result<Value> {
        let request: EditApply = serde_json::from_value(call.arguments.clone())?;
        ensure!(request.generation == 1, "Candidate generation mismatch");
        if !self
            .plans
            .iter()
            .any(|p| p.id == request.plan_id && p.request.client == call.client)
        {
            return self.promote(call, &request.plan_id, view, ctx);
        }
        let plan = self
            .plans
            .iter_mut()
            .find(|p| p.id == request.plan_id && p.request.client == call.client)
            .context("Unknown document plan")?;
        ensure!(
            plan.status != "validating",
            "Application is already validating; poll edit_status or the original request"
        );
        let result = Self::start_apply(plan, view, ctx)?;
        if plan.status == "validating" {
            plan.application = Some(call.clone());
        }
        Ok(result)
    }
    fn check_application(plan: &Candidate, view: &mut MapView) -> Result<()> {
        ensure!(
            plan.baseline == Baseline::current(view),
            "Document changed after preparation; capture context and prepare again"
        );
        ensure!(
            !view.loading
                && !view.sprite_library_pending
                && !view.editor.saving
                && !view.editor.gesture_active()
                && !view.editing_blocked()
                && view.editor.check_property_draft(),
            "Finish the active edit, loading or dialog first"
        );
        ensure!(
            (!view.editor.dirty() && !view.editor.sketch.dirty())
                || plan.discard_dirty
                || plan.structure.is_some(),
            "Current map or sketch has unsaved changes"
        );
        Ok(())
    }
    fn start_apply(plan: &mut Candidate, view: &mut MapView, ctx: &egui::Context) -> Result<Value> {
        if matches!(plan.status, "applied" | "included_in_commit" | "validating") {
            return Ok(Self::describe(plan, view));
        }
        ensure!(
            plan.status == "ready",
            "Document candidate is not ready; poll edit_status"
        );
        Self::check_application(plan, view)?;
        let Some(message) = plan.prepared.as_ref() else {
            return Self::publish_candidate(plan, view);
        };
        let scene = message
            .result
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        ensure!(
            !scene.images.is_empty() && scene.source.edit_base.is_ok(),
            "Candidate is not an editable map"
        );
        let directory = message.directory.clone();
        let resources = message.resources.clone();
        let revision = scene.revision.id();
        let original = plan.promotion.as_ref().and_then(|p| p.source.clone());
        let source = original
            .as_ref()
            .map(|(input, _, _)| input.clone())
            .or_else(|| {
                (!message.created)
                    .then(|| scene.source.input.clone())
                    .flatten()
            });
        let origin = original.as_ref().map_or_else(
            || scene.source.origin.clone(),
            |(_, _, origin)| origin.clone(),
        );
        let expected = original.map_or_else(
            || ra2_map_io::editor_io::Stamp::bytes(scene.source.bytes()),
            |(_, stamp, _)| stamp,
        );
        let recovery = plan
            .recovery
            .as_ref()
            .map(|r| (r.path.clone(), r.stamp, r.meta.target.clone()));
        let structure_source = plan
            .structure
            .as_ref()
            .map(|_| plan.baseline.target.clone());
        let (send, receive) = mpsc::sync_channel(1);
        let wake = ctx.clone();
        std::thread::Builder::new()
            .name("agent-document-validation".into())
            .spawn(move || {
                let result = (|| -> Result<()> {
                    if let Some((path, stamp, target)) = recovery {
                        ensure!(
                            ra2_map_io::editor_io::Stamp::file(&path)? == Some(stamp),
                            "Recovery snapshot changed after preparation"
                        );
                        let current = target
                            .as_ref()
                            .map(|p| ra2_map_assets::map_resources::MapResources::read(p))
                            .transpose()?
                            .flatten();
                        ensure!(
                            current == resources,
                            "Recovery resource sidecar changed after preparation"
                        );
                    } else if let Some(target) = structure_source {
                        let current = target
                            .as_ref()
                            .map(|p| ra2_map_assets::map_resources::MapResources::read(p))
                            .transpose()?
                            .flatten();
                        ensure!(
                            current == resources,
                            "Structural source resource sidecar changed after preparation"
                        );
                    } else if let Some(source) = source {
                        if let Some(path) = source.disk_path() {
                            ensure!(
                                ra2_map_io::editor_io::Stamp::file(path)? == Some(expected),
                                "Map file changed after preparation"
                            );
                            ensure!(
                                ra2_map_assets::map_resources::MapResources::read(path)?
                                    == resources,
                                "Map resource sidecar changed after preparation"
                            );
                        } else {
                            let install = ra2_map_assets::assets::Install::open_with_resources(
                                &directory,
                                resources.clone(),
                                &|| false,
                            )?;
                            let (bytes, current_origin) =
                                ra2_map_scene::map::read_map_input(&install, &source, &|| false)?;
                            ensure!(
                                ra2_map_io::editor_io::Stamp::bytes(&bytes) == expected
                                    && current_origin == origin,
                                "Map archive source changed after preparation"
                            );
                        }
                    }
                    ra2_map_io::publication::Publisher::default().check_profile_with_resources(
                        &directory,
                        resources.as_ref(),
                        Some(&revision),
                    )?;
                    Ok(())
                })();
                let _ = send.send(result);
                wake.request_repaint();
            })?;
        plan.validation = Some(receive);
        plan.status = "validating";
        plan.stage = "Checking resources before publication";
        ctx.request_repaint_after(Duration::from_millis(16));
        Ok(Self::describe(plan, view))
    }
    fn publish_candidate(plan: &mut Candidate, view: &mut MapView) -> Result<Value> {
        if plan.status == "applied" {
            return Ok(Self::describe(plan, view));
        }
        ensure!(
            matches!(plan.status, "ready" | "validating"),
            "Document candidate is not ready; poll edit_status"
        );
        Self::check_application(plan, view)?;
        if let Some(message) = plan.prepared.as_ref() {
            let scene = message
                .result
                .as_ref()
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
            ensure!(
                !scene.images.is_empty() && scene.source.edit_base.is_ok(),
                "Candidate is not an editable map"
            );
        }
        if plan.structure.is_some() {
            Self::publish_structure(plan, view)?;
        } else if let Some(mut message) = plan.prepared.take() {
            if let Some(promotion) = plan.promotion.as_ref() {
                message.created = promotion.created;
                if let Some((input, _, origin)) = &promotion.source {
                    let scene = message.result.as_mut().unwrap();
                    scene.source.input = Some(input.clone());
                    scene.source.origin = origin.clone();
                }
            }
            let scene = message.result.as_ref().unwrap();
            let directory = message.directory.clone();
            let name = scene.source.name.clone();
            // Preparation already checked CPU decode, full sprites and GPU upload.
            view.editor.prepare_document_load(directory.clone());
            view.directory = directory;
            view.name = name;
            view.workbench.management = Default::default();
            view.workbench.flat_view.invalidate();
            view.workbench.size_guide.invalidate();
            view.create_save_path = None;
            view.error = None;
            view.publish_loaded_map(message);
            if let Some(recovery) = plan.recovery.as_ref() {
                let mut meta = recovery.meta.clone();
                let scene = view
                    .scene
                    .as_ref()
                    .context("Prepared recovery scene was not published")?;
                meta.resource_profile = Some(scene.revision.id());
                view.editor
                    .restore_prepared(scene, meta, recovery.path.clone())?;
                view.name = recovery.meta.name.clone();
            } else if let Some(promotion) = plan.promotion.as_ref()
                && let Some((input, stamp, _)) = promotion.source.as_ref()
            {
                view.editor.retain_loaded_source(
                    promotion.loaded_source.0.clone(),
                    promotion.loaded_source.1.clone(),
                    Some(input.clone()),
                );
                view.editor.adopt_prepared_origin(
                    input.disk_path().map(Path::to_path_buf),
                    input.disk_path().map(|_| *stamp),
                    promotion.export.changed_targets > 0,
                );
            }
        } else {
            view.editor.prepare_document_load(view.directory.clone());
            view.scene = None;
            view.gpu = None;
            view.target = None;
            view.selected = None;
            view.hover = None;
            view.name.clear();
            view.workbench.management = Default::default();
        }
        view.generation += 1;
        view.loader.cancel(view.generation);
        view.loading = false;
        view.sprite_library_pending = false;
        plan.loader = None;
        plan.validation = None;
        plan.status = "applied";
        plan.stage = "Applied";
        plan.applied_document = view.editor.document().map(|d| d.id.to_string());
        Ok(Self::describe(plan, view))
    }
    pub fn poll(&mut self, view: &mut MapView, ctx: &egui::Context) -> Vec<(Call, Value)> {
        self.invalidate_roots(view);
        self.invalidate_promotions(view);
        let mut completed = std::mem::take(&mut self.completed);
        for plan in &mut self.plans {
            if plan.status == "preparing" {
                if plan.structure_read.is_some()
                    && !Self::poll_structure_read(plan, view, ctx, self.gpu.clone(), &mut completed)
                {
                    continue;
                }
                if let Some(receive) = &plan.recovery_read {
                    let received = receive.try_recv();
                    let result = match received {
                        Ok(result) => Some(result),
                        Err(mpsc::TryRecvError::Disconnected) => {
                            Some(Err(anyhow::anyhow!("Recovery reader exited")))
                        }
                        Err(mpsc::TryRecvError::Empty) => None,
                    };
                    if let Some(result) = result {
                        plan.recovery_read = None;
                        let result = result.and_then(|mut recovery| {
                            let loader = MapLoader::prepare(ctx.clone(), self.gpu.clone())?;
                            let name = recovery
                                .meta
                                .target
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| recovery.meta.name.clone());
                            loader.create(
                                1,
                                recovery.meta.directory.clone(),
                                name,
                                MapCreation::PreparedSnapshot {
                                    bytes: recovery.bytes.clone(),
                                    resources: recovery.resources.clone(),
                                    reads_ares: recovery.meta.reads_ares,
                                },
                            )?;
                            recovery.bytes = Arc::from([]);
                            plan.loader = Some(loader);
                            plan.recovery = Some(recovery);
                            Ok(())
                        });
                        if let Err(error) = result {
                            plan.status = "failed";
                            plan.error = Some(format!("{error:#}"));
                            completed.push((plan.request.clone(), Self::describe(plan, view)));
                        }
                    }
                    if plan.loader.is_none() {
                        ctx.request_repaint_after(Duration::from_millis(16));
                        continue;
                    }
                }
                let loader = plan.loader.as_ref().unwrap();
                for progress in loader.progress.try_iter() {
                    plan.stage = progress.stage;
                }
                if let Ok(message) = loader.results.try_recv() {
                    let error = message
                        .result
                        .as_ref()
                        .err()
                        .map(|e| format!("{e:#}"))
                        .or_else(|| {
                            message
                                .gpu
                                .as_ref()
                                .and_then(|g| g.as_ref().err())
                                .map(|e| format!("{e:#}"))
                        })
                        .or_else(|| {
                            message
                                .result
                                .as_ref()
                                .ok()
                                .filter(|s| s.images.is_empty() || s.source.edit_base.is_err())
                                .map(|_| "Candidate is not an editable map".into())
                        });
                    if let Some(error) = error {
                        plan.status = "failed";
                        plan.error = Some(error);
                    } else {
                        plan.prepared = Some(message);
                    }
                }
                if let Some(message) = &mut plan.prepared {
                    let scene = message.result.as_mut().unwrap();
                    for sprites in loader.sprite_results.try_iter() {
                        if !Arc::ptr_eq(&sprites.catalog, &scene.catalog) {
                            continue;
                        }
                        match sprites.result {
                            Ok(sprites) => scene.sprites = sprites,
                            Err(error) => {
                                plan.status = "failed";
                                plan.error = Some(error);
                            }
                        }
                    }
                    if scene.sprites.complete && plan.status != "failed" {
                        if plan
                            .recovery
                            .as_ref()
                            .and_then(|r| r.meta.resource_profile.as_ref())
                            .is_some_and(|expected| *expected != scene.revision.id())
                            || plan
                                .promotion
                                .as_ref()
                                .is_some_and(|p| p.resource_revision != scene.revision.id())
                            || plan.structure.as_ref().is_some_and(|_| {
                                plan.baseline
                                    .resources
                                    .as_ref()
                                    .is_some_and(|expected| *expected != scene.revision.id())
                            })
                        {
                            plan.status = "failed";
                            plan.error = Some(
                                "Recovery resource revision differs from the prepared resources"
                                    .into(),
                            );
                        } else {
                            plan.status = "ready";
                            plan.stage = "Ready";
                        }
                    }
                }
                if plan.status != "preparing" {
                    completed.push((plan.request.clone(), Self::describe(plan, view)));
                }
                if plan.status == "failed" {
                    plan.loader = None;
                    plan.prepared = None;
                }
                ctx.request_repaint_after(Duration::from_millis(16));
            }
            if plan.status == "ready" && plan.auto_apply {
                plan.auto_apply = false;
                let result = Self::start_apply(plan, view, ctx).unwrap_or_else(|e| {
                    plan.status = "failed";
                    plan.error = Some(format!("{e:#}"));
                    plan.stage = "Publication rejected";
                    Self::describe(plan, view)
                });
                completed.push((plan.request.clone(), result));
            }
            if plan.status == "validating" {
                let validation = plan.validation.as_ref().unwrap().try_recv();
                let result = match validation {
                    Ok(Ok(())) => Some(Self::publish_candidate(plan, view)),
                    Ok(Err(e)) => Some(Err(e)),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        Some(Err(anyhow::anyhow!("Document validation worker exited")))
                    }
                    Err(mpsc::TryRecvError::Empty) => None,
                };
                if let Some(result) = result {
                    plan.validation = None;
                    if let Err(error) = result {
                        plan.status = "failed";
                        plan.error = Some(format!("{error:#}"));
                        plan.stage = "Publication rejected";
                    }
                    completed.push((
                        plan.application.as_ref().unwrap_or(&plan.request).clone(),
                        Self::describe(plan, view),
                    ));
                } else {
                    ctx.request_repaint_after(Duration::from_millis(16));
                }
            }
        }
        self.finalize_promotions(view, &mut completed);
        self.release_terminal_shadows(view);
        completed
    }
}
pub(super) fn random_options(
    input: RandomMap,
) -> Result<ra2_map_document::random_map::RandomMapOptions> {
    use vera20k_core::map::rmg::extras::Extra;
    let mut options = ra2_map_document::random_map::RandomMapOptions {
        title: input.title,
        ore: input.ore,
        gems: input.gems,
        tech_buildings: input.tech_buildings,
        use_default_lighting: input.default_lighting,
        ..Default::default()
    };
    let terrain = &mut options.terrain;
    terrain.theater = match input.environment {
        RandomEnvironment::Temperate => 0,
        RandomEnvironment::Snow => 1,
        RandomEnvironment::Urban => 2,
        RandomEnvironment::Desert => 3,
        RandomEnvironment::Newurban => 4,
    };
    terrain.map_type = match input.landscape {
        RandomLandscape::Archipelago => 0,
        RandomLandscape::Continent => 1,
        RandomLandscape::Islands => 2,
        RandomLandscape::InlandLakes => 3,
        RandomLandscape::Mountainous => 4,
    };
    terrain.width = i32::from(input.width_size);
    terrain.height = i32::from(input.height_size);
    terrain.num_players = i32::from(input.players);
    terrain.seed = i32::from(input.seed);
    terrain.time = i32::from(input.time);
    super::random::parameters(&mut options, input.parameters);
    let terrain = &mut options.terrain;
    let e = input.extras;
    for (extra, value) in [
        (Extra::OreVariant, e.ore_variant),
        (Extra::TownVariant, e.town_variant),
        (Extra::TownStyle, e.town_style),
        (Extra::Mood, e.mood),
        (Extra::Ruins, e.ruins),
        (Extra::Countryside, e.countryside),
        (Extra::Landmark, u8::from(e.landmark)),
        (Extra::Fences, u8::from(e.fences)),
        (Extra::CentreGems, e.centre_gems),
        (Extra::FairTech, u8::from(e.fair_tech)),
        (Extra::Roads, u8::from(e.roads)),
        (Extra::BaseRoom, u8::from(e.base_room)),
        (Extra::SeaAccess, u8::from(e.sea_access)),
    ] {
        ensure!(value < extra.choices(), "Invalid random-map extra value");
        terrain.extras.set(extra, value);
    }
    options.validate()?;
    Ok(options)
}
fn absolute_directory(value: &str) -> Result<PathBuf> {
    let path = PathBuf::from(value);
    ensure!(
        path.is_absolute() && path.is_dir(),
        "Use an existing absolute game directory"
    );
    Ok(path.canonicalize()?)
}
fn absolute_file(value: &str) -> Result<PathBuf> {
    let path = PathBuf::from(value);
    ensure!(
        path.is_absolute() && path.is_file(),
        "Use an existing absolute map path"
    );
    let metadata = path.metadata()?;
    if metadata.len() > 128 * 1024 * 1024 {
        bail!("Map file exceeds 128 MiB");
    }
    Ok(path.canonicalize()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recovery_file(fixture: &ra2_map_assets::test_support::Fixture, root: &Path) -> PathBuf {
        let bytes = crate::new_map::NewMapOptions {
            title: "Recovered map".into(),
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let path = root.join("recovery").join("prepared.yrrec");
        let meta = ra2_map_io::editor_io::RecoveryMeta {
            version: 1,
            name: "Recovered map".into(),
            directory: fixture.0.clone(),
            target: Some(root.join("original.map")),
            expected: Some(ra2_map_io::editor_io::Stamp::bytes(b"older original bytes")),
            resource_profile: None,
            reads_ares: None,
        };
        ra2_map_io::editor_io::write_recovery(&path, &meta, &bytes).unwrap();
        path
    }

    #[test]
    fn prepared_recovery_preserves_current_map_until_apply_and_restores_dirty_provenance() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, root) = super::super::super::test_support::view();
        let path = recovery_file(&fixture, &root);
        let (meta, _) = ra2_map_io::editor_io::read_recovery(&path).unwrap();
        view.editor
            .recoveries
            .push(ra2_map_io::editor_io::RecoveryEntry {
                path: path.clone(),
                meta: meta.clone(),
            });
        let mut documents = Documents::default();
        let ctx = egui::Context::default();
        let original = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let call = request(
            &mut documents,
            &view,
            json!({"op":"restore_recovery","path":path}),
            "preview",
        );
        let listing=documents.recoveries(&Call {client:call.client.clone(),tool:"editor_query".into(),arguments:json!({"context_id":call.arguments["context_id"],"query":{"kind":"recoveries"}})},&view).unwrap();
        assert_eq!(listing["total"], 1);
        let prepared = documents.prepare(&call, &view, &ctx).unwrap();
        let id = prepared["plan_id"].as_str().unwrap();
        let ready = wait(&mut documents, &mut view, id);
        assert_eq!(ready["status"], "ready", "{ready}");
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            original
        );
        let applied = apply(&mut documents, &mut view, id).unwrap();
        assert_eq!(applied["status"], "applied", "{applied}");
        assert_eq!(
            view.editor.document().unwrap().ini_text("Basic", "Name"),
            "Recovered map"
        );
        assert_eq!(view.editor.target(), meta.target.as_ref());
        assert_eq!(view.editor.document_name(), meta.name);
        assert_eq!(view.name, meta.name);
        assert_eq!(ready["map"]["name"], meta.name);
        let mut agent = ra2_map_editing::agent::Agent::default();
        let context = agent.handle(
            &Call {
                client: "recovery-context".into(),
                tool: "editor_get_context".into(),
                arguments: json!({"scope":{"kind":"document"}}),
            },
            &mut view.editor,
            view.scene.as_ref().unwrap(),
        );
        assert_eq!(context["map"]["name"], meta.name);
        assert_eq!(
            context["map"]["target"],
            serde_json::to_value(&meta.target).unwrap()
        );
        assert!(view.editor.dirty());
        assert!(!view.editor.refresh);
        assert!(
            view.editor
                .document()
                .unwrap()
                .history_token(false)
                .is_none()
        );
        assert!(view.editor.recoveries.is_empty());
        assert!(path.exists());
        assert!(!meta.target.unwrap().exists());
        drop(documents);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn changed_or_corrupt_recovery_never_replaces_the_current_document() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, root) = super::super::super::test_support::view();
        let path = recovery_file(&fixture, &root);
        let mut documents = Documents::default();
        let ctx = egui::Context::default();
        let original = view.editor.document().unwrap().id;
        let call = request(
            &mut documents,
            &view,
            json!({"op":"restore_recovery","path":path}),
            "preview",
        );
        let plan = documents.prepare(&call, &view, &ctx).unwrap();
        let id = plan["plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut documents, &mut view, id)["status"], "ready");
        std::fs::write(&path, b"corrupt snapshot").unwrap();
        let result = apply(&mut documents, &mut view, id).unwrap();
        assert_eq!(result["status"], "failed", "{result}");
        assert!(result["error_detail"].as_str().unwrap().contains("changed"));
        assert_eq!(view.editor.document().unwrap().id, original);
        let call = request(
            &mut documents,
            &view,
            json!({"op":"restore_recovery","path":path}),
            "apply",
        );
        let plan = documents.prepare(&call, &view, &ctx).unwrap();
        assert_eq!(
            wait(&mut documents, &mut view, plan["plan_id"].as_str().unwrap())["status"],
            "failed"
        );
        assert_eq!(view.editor.document().unwrap().id, original);
        drop(documents);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }

    pub(super) fn request(
        service: &mut Documents,
        view: &MapView,
        operation: Value,
        mode: &str,
    ) -> Call {
        let context = service.capture("documents-test", view);
        Call {
            client: "documents-test".into(),
            tool: "document_edit".into(),
            arguments: json!({"context_id":context["context_id"],"request_id":identity("request"),"mode":mode,"dirty_policy":"discard","operation":operation}),
        }
    }
    pub(super) fn wait(service: &mut Documents, view: &mut MapView, id: &str) -> Value {
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            service.poll(view, &ctx);
            let state = service.status("documents-test", id, view);
            if !matches!(state["status"].as_str(), Some("preparing" | "validating")) {
                return state;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!(
            "Document preparation timed out: {}",
            service.status("documents-test", id, view)
        );
    }
    pub(super) fn apply(service: &mut Documents, view: &mut MapView, id: &str) -> Result<Value> {
        let result = service.apply(
            &Call {
                client: "documents-test".into(),
                tool: "edit_apply".into(),
                arguments: json!({"plan_id":id,"generation":1,"request_id":identity("apply")}),
            },
            view,
            &egui::Context::default(),
        )?;
        if result["status"] == "validating" {
            Ok(wait(service, view, id))
        } else {
            Ok(result)
        }
    }
    pub(super) fn blank(directory: &Path, title: &str) -> Value {
        json!({"op":"new_blank","directory":directory,"options":{"title":title,"theater":"TEMPERATE","width":20,"height":20,"level":0,"players":2}})
    }
    #[test]
    fn sketch_prevents_unintended_agent_document_replacement() {
        let (mut view, root) = super::super::super::test_support::view();
        let mut documents = Documents::default();
        let ctx = egui::Context::default();
        let old = request(&mut documents, &view, json!({"op":"close"}), "preview");
        view.editor.sketch.active = true;
        view.editor.sketch_pointer(Some([2, 2]), true, true, false);
        view.editor.sketch_pointer(Some([2, 2]), false, false, true);
        assert!(view.editor.sketch.dirty() && !view.editor.dirty());
        assert!(
            documents
                .prepare(&old, &view, &ctx)
                .unwrap_err()
                .to_string()
                .contains("changed")
        );
        let mut close = request(&mut documents, &view, json!({"op":"close"}), "preview");
        close.arguments["dirty_policy"] = json!("reject");
        assert!(
            documents
                .prepare(&close, &view, &ctx)
                .unwrap_err()
                .to_string()
                .contains("unsaved")
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cancelled_validation_finishes_original_apply_receipt_and_never_publishes() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, root) = super::super::super::test_support::view();
        let ctx = egui::Context::default();
        let mut documents = Documents::default();
        let original = view.editor.document().unwrap().id;
        let call = request(
            &mut documents,
            &view,
            blank(&fixture.0, "Cancelled"),
            "preview",
        );
        let plan = documents.prepare(&call, &view, &ctx).unwrap();
        let id = plan["plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut documents, &mut view, id)["status"], "ready");
        let application = Call {
            client: call.client.clone(),
            tool: "edit_apply".into(),
            arguments: json!({"plan_id":id,"generation":1,"request_id":"original-apply"}),
        };
        assert_eq!(
            documents.apply(&application, &mut view, &ctx).unwrap()["status"],
            "validating"
        );
        let mut duplicate = application.clone();
        duplicate.arguments["request_id"] = json!("other-apply");
        assert!(
            documents
                .apply(&duplicate, &mut view, &ctx)
                .unwrap_err()
                .to_string()
                .contains("already validating")
        );
        documents
            .discard(
                &Call {
                    client: call.client.clone(),
                    tool: "edit_discard".into(),
                    arguments: json!({"plan_id":id,"generation":1,"request_id":"discard"}),
                },
                &view,
            )
            .unwrap();
        let completed = documents.poll(&mut view, &ctx);
        assert!(
            completed
                .iter()
                .any(|(c, r)| c.arguments["request_id"] == "original-apply"
                    && r["status"] == "discarded")
        );
        assert!(
            completed
                .iter()
                .any(|(c, r)| c.arguments == call.arguments && r["status"] == "discarded")
        );
        assert_eq!(view.editor.document().unwrap().id, original);
        assert!(documents.poll(&mut view, &ctx).is_empty());
        assert_eq!(
            documents.status(&call.client, id, &view)["status"],
            "discarded"
        );
        drop(documents);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn random_recipe_matches_engine_options_and_rejects_invalid_extras() {
        let recipe = json!({"title":"Seeded","environment":"snow","landscape":"mountainous","width_size":1,"height_size":3,"players":4,"seed":12345,"parameters":{"water":31,"ruggedness":42,"urban_enabled":false,"fair_starts":true},"extras":{"roads":true,"sea_access":true},"ore":false,"time":2});
        let options = random_options(serde_json::from_value(recipe.clone()).unwrap()).unwrap();
        assert_eq!(options.terrain.seed, 12345);
        assert_eq!(options.terrain.theater, 1);
        assert_eq!(options.terrain.map_type, 4);
        assert_eq!(options.terrain.water_amount, 31);
        assert_eq!(options.terrain.ruggedness, 42);
        assert!(!options.terrain.urban_enabled);
        assert!(options.terrain.fair_starts);
        assert!(!options.ore);
        assert_eq!(options.terrain.time, 2);
        use vera20k_core::map::rmg::extras::Extra;
        assert_eq!(options.terrain.extras.get(Extra::Roads), 1);
        let mut bad = recipe;
        bad["extras"]["mood"] = json!(255);
        assert!(random_options(serde_json::from_value(bad).unwrap()).is_err());
    }
    #[test]
    fn changed_resources_reject_publication_and_repeated_apply_never_closes_old_document() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, root) = super::super::super::test_support::view();
        let ctx = egui::Context::default();
        let mut documents = Documents::default();
        let original = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let original_id = view.editor.document().unwrap().id;
        let call = request(
            &mut documents,
            &view,
            blank(&fixture.0, "Candidate"),
            "preview",
        );
        let plan = documents.prepare(&call, &view, &ctx).unwrap();
        let id = plan["plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut documents, &mut view, id)["status"], "ready");
        std::fs::write(fixture.0.join("rulesmd.ini"), b"[General]\nCost=111\n").unwrap();
        assert_eq!(
            apply(&mut documents, &mut view, id).unwrap()["status"],
            "failed"
        );
        assert_eq!(view.editor.document().unwrap().id, original_id);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            original
        );
        assert!(apply(&mut documents, &mut view, id).is_err());
        assert_eq!(view.editor.document().unwrap().id, original_id);
        drop(documents);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn prepared_replacement_keeps_unsaved_map_checks_versions_and_starts_new_history() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, root) = super::super::super::test_support::view();
        let ctx = egui::Context::default();
        let mut documents = Documents::default();
        view.editor.replace_document_for_test(None);
        let call = request(&mut documents, &view, blank(&fixture.0, "First"), "apply");
        let first = documents.prepare(&call, &view, &ctx).unwrap();
        assert!(view.editor.document().is_none());
        assert_eq!(
            wait(
                &mut documents,
                &mut view,
                first["plan_id"].as_str().unwrap()
            )["status"],
            "applied"
        );
        assert!(view.editor.dirty());
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let old_id = view.editor.document().unwrap().id;
        let mut protected = request(
            &mut documents,
            &view,
            blank(&fixture.0, "Protected"),
            "preview",
        );
        protected.arguments["dirty_policy"] = json!("reject");
        assert!(
            documents
                .prepare(&protected, &view, &ctx)
                .unwrap_err()
                .to_string()
                .contains("unsaved")
        );
        let call = request(
            &mut documents,
            &view,
            blank(&fixture.0, "Second"),
            "preview",
        );
        let second = documents.prepare(&call, &view, &ctx).unwrap();
        let id = second["plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut documents, &mut view, id)["status"], "ready");
        assert_eq!(view.editor.document().unwrap().id, old_id);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        // A user edit after preview invalidates the complete replacement.
        view.editor
            .document_mut_for_test()
            .unwrap()
            .set_ini("Basic", "Author", Some(b"Manual edit".to_vec()))
            .unwrap();
        assert_eq!(
            documents.status("documents-test", id, &view)["status"],
            "stale"
        );
        assert!(apply(&mut documents, &mut view, id).is_err());
        assert_eq!(
            view.editor.document().unwrap().ini_text("Basic", "Author"),
            "Manual edit"
        );
        documents
            .discard(
                &Call {
                    client: "documents-test".into(),
                    tool: "edit_discard".into(),
                    arguments: json!({"plan_id":id,"generation":1,"request_id":"discard-stale"}),
                },
                &view,
            )
            .unwrap();
        let call = request(&mut documents, &view, blank(&fixture.0, "Final"), "preview");
        let final_plan = documents.prepare(&call, &view, &ctx).unwrap();
        let id = final_plan["plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut documents, &mut view, id)["status"], "ready");
        let result = apply(&mut documents, &mut view, id).unwrap();
        assert_eq!(result["status"], "applied");
        assert_ne!(view.editor.document().unwrap().id, old_id);
        assert_eq!(
            view.editor.document().unwrap().ini_text("Basic", "Name"),
            "Final"
        );
        assert!(
            view.editor
                .document()
                .unwrap()
                .history_token(false)
                .is_none()
        );
        let active = view.editor.document().unwrap().id;
        assert_eq!(
            apply(&mut documents, &mut view, id).unwrap()["status"],
            "applied"
        );
        assert_eq!(view.editor.document().unwrap().id, active);
        drop(documents);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn failed_load_discard_and_close_preserve_exact_document_until_application() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, root) = super::super::super::test_support::view();
        let ctx = egui::Context::default();
        let mut documents = Documents::default();
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let old_id = view.editor.document().unwrap().id;
        let invalid = fixture.0.join("broken.map");
        std::fs::write(&invalid, b"invalid map").unwrap();
        let call = request(
            &mut documents,
            &view,
            json!({"op":"open","directory":fixture.0,"path":invalid}),
            "apply",
        );
        let plan = documents.prepare(&call, &view, &ctx).unwrap();
        assert_eq!(
            wait(&mut documents, &mut view, plan["plan_id"].as_str().unwrap())["status"],
            "failed"
        );
        assert_eq!(view.editor.document().unwrap().id, old_id);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        let call = request(
            &mut documents,
            &view,
            blank(&fixture.0, "Cancelled"),
            "apply",
        );
        let plan = documents.prepare(&call, &view, &ctx).unwrap();
        let id = plan["plan_id"].as_str().unwrap();
        documents
            .discard(
                &Call {
                    client: "documents-test".into(),
                    tool: "edit_discard".into(),
                    arguments: json!({"plan_id":id,"generation":1,"request_id":"discard"}),
                },
                &view,
            )
            .unwrap();
        assert_eq!(wait(&mut documents, &mut view, id)["status"], "discarded");
        assert_eq!(view.editor.document().unwrap().id, old_id);
        let call = request(&mut documents, &view, json!({"op":"close"}), "preview");
        let plan = documents.prepare(&call, &view, &ctx).unwrap();
        assert_eq!(plan["status"], "ready");
        assert!(view.editor.document().is_some());
        apply(&mut documents, &mut view, plan["plan_id"].as_str().unwrap()).unwrap();
        assert!(view.editor.document().is_none());
        assert!(view.scene.is_none());
        drop(documents);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
}
