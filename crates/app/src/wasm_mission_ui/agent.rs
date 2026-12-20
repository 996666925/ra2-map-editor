//! Typed external commands use the extension window's project, module and watch state.
use super::*;
use anyhow::ensure;
use ra2_map_document::document::Snapshot;
use ra2_map_io::editor_io::{Stamp, same_destination};
use ra2_map_mcp::{Call, contracts::*, failure, identity, journal::Journal};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    io::Write,
    time::{Duration, Instant},
};
use vera20k_core::util::sha256::sha256_hex;

struct Captured {
    client: String,
    id: String,
    state: Value,
}

#[cfg(test)]
mod tests;
struct Job {
    id: String,
    call: Call,
    journal: Journal,
    status: &'static str,
    report: Option<String>,
    digest: Option<String>,
    error: Option<String>,
    output: Value,
}
struct Worker {
    id: String,
    receiver: mpsc::Receiver<Result<Outcome>>,
    started: Instant,
    document: Option<(u64, u64)>,
    resources: Option<String>,
    cancelled: bool,
    timed_out: bool,
    control: mission_project::TaskControl,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.control.cancel();
    }
}
pub(super) enum Work {
    Create {
        path: PathBuf,
        language: mission_project::ProjectLanguage,
    },
    Open(PathBuf),
    Check(PathBuf),
    Build {
        path: PathBuf,
        embed: Option<(Snapshot, u64)>,
    },
    Validate {
        kind: ModuleKind,
        source: Validation,
    },
    Update {
        snapshot: Snapshot,
        revision: u64,
        modules: Vec<(ModuleKind, ModuleUpdate)>,
    },
    Export {
        kind: ModuleKind,
        bytes: Vec<u8>,
        path: PathBuf,
        overwrite: bool,
        expected_target: Option<Stamp>,
    },
    Watch {
        kind: ModuleKind,
        path: PathBuf,
        embedded: Vec<u8>,
    },
}
pub(super) enum Validation {
    Embedded(Vec<u8>),
    File(PathBuf),
}
struct Outcome {
    report: Value,
    project: Option<(PathBuf, ProjectKind)>,
    prepared: Option<PreparedModule>,
    watch: Option<Source>,
}
impl Outcome {
    fn report(report: Value) -> Self {
        Self {
            report,
            project: None,
            prepared: None,
            watch: None,
        }
    }
}
#[derive(Default)]
pub(super) struct Control {
    contexts: VecDeque<Captured>,
    jobs: VecDeque<Job>,
    worker: Option<Worker>,
    completed: Vec<(Call, Value)>,
}
pub(super) fn kind(value: ExtensionModuleKind) -> ModuleKind {
    match value {
        ExtensionModuleKind::Rules => ModuleKind::Rules,
        ExtensionModuleKind::Ui => ModuleKind::Ui,
    }
}
fn path(value: &str) -> Result<PathBuf> {
    ensure!(
        !value.is_empty() && value.chars().count() <= 4096 && !value.chars().any(char::is_control),
        "Use a printable path of at most 4096 characters"
    );
    let path = PathBuf::from(value);
    ensure!(path.is_absolute(), "Use an absolute path");
    Ok(path)
}
fn preview(value: &str) -> Value {
    json!({"value":value.chars().take(96).collect::<String>(),"total_chars":value.chars().count(),"truncated":value.chars().count()>96,"sha256":sha256_hex(value.as_bytes())})
}
fn project_kind(value: &Value) -> Result<ProjectKind> {
    match value["kind"].as_str() {
        Some("extension") => Ok(ProjectKind::Extension),
        Some("rules") => Ok(ProjectKind::Rules),
        Some("ui") => Ok(ProjectKind::Ui),
        _ => anyhow::bail!("Unknown project kind"),
    }
}
fn module_report(kind: ModuleKind, bytes: &[u8], path: Option<&Path>) -> Value {
    json!({"kind":kind.as_str(),"path":path,"bytes":bytes.len(),"sha256":sha256_hex(bytes),"validation":"actual_engine_map_module_sandbox"})
}
fn prepare_updates(
    snapshot: Snapshot,
    revision: u64,
    updates: Vec<(ModuleKind, ModuleUpdate)>,
) -> Result<Outcome> {
    let mut sources = Vec::new();
    let mut reports = Vec::new();
    for (kind, update) in updates {
        let source = match update {
            ModuleUpdate::Import(path) => {
                let bytes = wasm_mission::read_module(&path)?;
                wasm_mission::verify_kind(kind, &bytes)?;
                Some(Source {
                    kind,
                    path,
                    bytes: bytes.into(),
                })
            }
            ModuleUpdate::Reload(source) => {
                wasm_mission::verify_kind(kind, &source.bytes)?;
                Some(source)
            }
            ModuleUpdate::Remove => None,
        };
        reports.push(source.as_ref().map_or_else(
            || json!({"kind":kind.as_str(),"removed":true}),
            |source| module_report(kind, &source.bytes, Some(&source.path)),
        ));
        sources.push((kind, source));
    }
    let modules: Vec<_> = sources
        .iter()
        .map(|(kind, source)| (*kind, source.as_ref().map(|source| source.bytes.as_ref())))
        .collect();
    let replacement = wasm_mission::prepare_modules(snapshot, revision, &modules)?;
    Ok(Outcome {
        report: json!({"modules":reports,"all_modules_verified":true}),
        project: None,
        prepared: Some(PreparedModule {
            replacement,
            sources,
        }),
        watch: None,
    })
}
fn run(work: Work) -> Result<Outcome> {
    match work {
        Work::Create { path, language } => {
            mission_project::create_project_with_language(&path, language)?;
            let report = mission_project::inspect_project(&path)?;
            let project_kind = project_kind(&report)?;
            Ok(Outcome {
                report,
                project: Some((path, project_kind)),
                prepared: None,
                watch: None,
            })
        }
        Work::Open(path) => {
            let report = mission_project::inspect_project(&path)?;
            let project_kind = project_kind(&report)?;
            Ok(Outcome {
                report,
                project: Some((path, project_kind)),
                prepared: None,
                watch: None,
            })
        }
        Work::Check(path) => Ok(Outcome::report(mission_project::inspect_project(&path)?)),
        Work::Build { path, embed } => {
            let built = mission_project::build_snapshot(&path)?;
            let mut result = if let Some((snapshot, revision)) = embed {
                prepare_updates(
                    snapshot,
                    revision,
                    built
                        .modules
                        .into_iter()
                        .map(|module| {
                            (
                                module.kind,
                                ModuleUpdate::Reload(Source {
                                    kind: module.kind,
                                    path: module.path,
                                    bytes: module.bytes.into(),
                                }),
                            )
                        })
                        .collect(),
                )?
            } else {
                Outcome::report(json!({}))
            };
            result.report = json!({"build":built.report,"embedding":result.report});
            Ok(result)
        }
        Work::Validate { kind, source } => {
            let (bytes, path) = match source {
                Validation::Embedded(bytes) => (bytes, None),
                Validation::File(path) => (wasm_mission::read_module(&path)?, Some(path)),
            };
            wasm_mission::verify_kind(kind, &bytes)?;
            Ok(Outcome::report(module_report(
                kind,
                &bytes,
                path.as_deref(),
            )))
        }
        Work::Update {
            snapshot,
            revision,
            modules,
        } => prepare_updates(snapshot, revision, modules),
        Work::Export {
            kind,
            bytes,
            path,
            overwrite,
            expected_target,
        } => {
            let stamp = export_module_expected(&bytes, &path, overwrite, expected_target)?;
            Ok(Outcome::report(
                json!({"module":module_report(kind,&bytes,None),"output":{"path":path,"stamp":stamp},"published":true}),
            ))
        }
        Work::Watch {
            kind,
            path,
            embedded,
        } => {
            let bytes = wasm_mission::read_module(&path)?;
            wasm_mission::verify_kind(kind, &bytes)?;
            ensure!(
                bytes == embedded,
                "The watch source differs from the embedded module; import it first"
            );
            Ok(Outcome {
                report: module_report(kind, &bytes, Some(&path)),
                project: None,
                prepared: None,
                watch: Some(Source {
                    kind,
                    path,
                    bytes: bytes.into(),
                }),
            })
        }
    }
}
/// GUI export and Agent export freeze the same bytes and use the same publication checks.
pub(super) fn export_module(bytes: &[u8], path: &Path, overwrite: bool) -> Result<Stamp> {
    let expected = Stamp::file(path)?;
    export_module_expected(bytes, path, overwrite, expected)
}

fn export_module_expected(
    bytes: &[u8],
    path: &Path,
    overwrite: bool,
    expected: Option<Stamp>,
) -> Result<Stamp> {
    ensure!(
        overwrite || expected.is_none(),
        "Target exists; choose overwrite=if_unchanged"
    );
    ensure!(
        Stamp::file(path)? == expected,
        tr!(scripting.destination_file_changed_after_export)
    );
    let parent = path
        .parent()
        .context(tr!(scripting.export_path_no_parent_directory))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    ensure!(
        Stamp::file(path)? == expected,
        tr!(scripting.destination_file_changed_before_could)
    );
    if expected.is_none() {
        temporary
            .persist_noclobber(path)
            .map_err(|error| error.error)?;
    } else {
        temporary.persist(path).map_err(|error| error.error)?;
    }
    Ok(Stamp::bytes(bytes))
}
fn summary(job: &Job, occupied: bool) -> Value {
    let mut result = ra2_map_mcp::output::value(ra2_map_mcp::output::JobSummary {
        job_id:job.id.clone(),operation:("extension").into(),status:ra2_map_mcp::output::JobState::internal(job.status),
        worker_occupied:occupied,output:job.output.clone(),last_error:json!(job.error.as_ref().map(|message|json!({"message":message.chars().take(384).collect::<String>(),"total_chars":message.chars().count(),"truncated":message.chars().count()>384}))),retention:"live job state in current editor process; original request receipt and full report are durable".into(),
    });
    result["report_sha256"] = json!(job.digest);
    result["report_tool"] = json!("editor_extension_report");
    result
}
fn result_path(value: &Value) -> Value {
    value.as_str().map(preview).unwrap_or(Value::Null)
}
fn result_module(value: &Value) -> Value {
    json!({"kind":value["kind"],"path":result_path(&value["path"]),"bytes":value["bytes"],"sha256":value["sha256"],"removed":value["removed"]})
}
fn result_modules(value: &Value) -> Value {
    Value::Array(
        value
            .as_array()
            .into_iter()
            .flatten()
            .take(2)
            .map(result_module)
            .collect(),
    )
}
/// Keep completed file evidence in durable receipts without retaining a full source listing.
fn actual_result(report: &Value) -> Value {
    let project = if report["build"].is_object() {
        &report["build"]["project"]
    } else {
        report
    };
    let mut value = json!({});
    if project["project"].is_string() {
        value["project"] = json!({"path":result_path(&project["project"]),"language":project["language"],"kind":project["kind"],"input_sha256":project["inputs"]["sha256"],"input_bytes":project["inputs"]["bytes"],"input_files":project["inputs"]["files"].as_array().map(Vec::len)});
    }
    if report["build"].is_object() {
        value["built_modules"] = result_modules(&report["build"]["outputs"]);
        value["prepared_modules"] = result_modules(&report["embedding"]["modules"]);
        value["all_modules_verified"] = report["build"]["all_modules_verified"].clone();
    } else if report["modules"].is_array() && report["all_modules_verified"] == true {
        value["prepared_modules"] = result_modules(&report["modules"]);
        value["all_modules_verified"] = json!(true);
    }
    if report["published"] == true {
        value["export"] = json!({"path":result_path(&report["output"]["path"]),"stamp":report["output"]["stamp"],"module":result_module(&report["module"]),"published":true});
    }
    if report["kind"].is_string() && report["sha256"].is_string() {
        value["verified_module"] = result_module(report);
    }
    value
}
impl WasmMissionUi {
    pub(crate) fn agent_busy(&self) -> bool {
        self.agent.worker.is_some()
    }
    pub(crate) fn shared_busy(&self) -> bool {
        self.agent_busy()
            || self.create_worker.is_some()
            || self.build_worker.is_some()
            || self.worker.is_some()
            || self.embed_after_build.is_some()
    }
    fn baseline(&self, editor: &Editor, scene: Option<&MapScene>) -> Result<Value> {
        let modules = if let Some(doc) = editor.document().filter(|_| scene.is_some()) {
            let bytes = doc.snapshot().bytes()?;
            [ModuleKind::Rules,ModuleKind::Ui].into_iter().map(|kind|{
                match wasm_mission::extract_kind(kind,&bytes) {Ok(Some(module))=>json!({"kind":kind.as_str(),"embedded":true,"bytes":module.len(),"sha256":sha256_hex(&module)}),Ok(None)=>json!({"kind":kind.as_str(),"embedded":false}),Err(error)=>json!({"kind":kind.as_str(),"error":format!("{error:#}").chars().take(256).collect::<String>()})}
            }).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        Ok(
            json!({"project":self.selected_project.as_ref().map(|path|preview(&path.to_string_lossy())),"project_kind":self.selected_project_kind.map(|kind|match kind{ProjectKind::Extension=>"extension",ProjectKind::Rules=>"rules",ProjectKind::Ui=>"ui"}),
            "document":editor.document().map(|doc|json!({"id":doc.id.to_string(),"revision":doc.edit_revision().to_string()})),"resource_revision":scene.map(|scene|scene.revision.id()),
            "modules":modules,"watch":self.sources.agent_state(),"worker_occupied":self.shared_busy()}),
        )
    }
    fn state(
        &mut self,
        call: &Call,
        request: ExtensionState,
        editor: &Editor,
        scene: Option<&MapScene>,
    ) -> Result<Value> {
        let state = self.baseline(editor, scene)?;
        let id = if let Some(index) = self
            .agent
            .contexts
            .iter()
            .position(|captured| captured.client == call.client && captured.state == state)
        {
            let captured = self.agent.contexts.remove(index).unwrap();
            let id = captured.id.clone();
            self.agent.contexts.push_back(captured);
            id
        } else {
            let id = identity("extension-context");
            if self.agent.contexts.len() >= 48 {
                self.agent.contexts.pop_front();
            }
            self.agent.contexts.push_back(Captured {
                client: call.client.clone(),
                id: id.clone(),
                state: state.clone(),
            });
            id
        };
        let job = match request.job_id {
            Some(id) => Some(
                self.agent
                    .jobs
                    .iter()
                    .find(|job| job.id == id && job.call.client == call.client)
                    .context("Unknown extension job or it belongs to another client")?,
            ),
            None => self
                .agent
                .jobs
                .iter()
                .rev()
                .find(|job| job.call.client == call.client),
        };
        let mut response = json!({"extension_context_id":id,"state":state,"job":job.map(|job|summary(job,self.agent.worker.as_ref().is_some_and(|worker|worker.id==job.id))),"edit_tool":"editor_extension_edit","job_tool":"editor_job"});
        if let Some(field) = request.path {
            let path = match field {
                ExtensionPath::Project => self.selected_project.as_deref(),
                ExtensionPath::RulesSource => self.sources.source_path(ModuleKind::Rules),
                ExtensionPath::UiSource => self.sources.source_path(ModuleKind::Ui),
            };
            let value = path
                .map(|path| path.to_string_lossy().to_string())
                .unwrap_or_default();
            let total = value.chars().count();
            ensure!(
                request.path_offset as usize <= total,
                "Path offset is out of range"
            );
            let text: String = value
                .chars()
                .skip(request.path_offset as usize)
                .take(256)
                .collect();
            let end = request.path_offset as usize + text.chars().count();
            response["path"] = json!({"field":field,"text":text,"offset":request.path_offset,"total_chars":total,"next_offset":(end<total).then_some(end),"sha256":sha256_hex(value.as_bytes())});
        } else {
            ensure!(
                request.path_offset == 0,
                "Select a path before using path_offset"
            );
        }
        Ok(response)
    }
    fn report(&self, client: &str, request: ExtensionReport, journal: &Journal) -> Result<Value> {
        let local = self
            .agent
            .jobs
            .iter()
            .find(|job| job.id == request.job_id && job.call.client == client)
            .and_then(|job| job.report.as_ref());
        let saved = if local.is_none() {
            journal.report(client, &request.job_id)?
        } else {
            None
        };
        let report = local
            .map(String::as_str)
            .or_else(|| saved.as_ref().and_then(Value::as_str))
            .context("Extension report is not ready or does not belong to this client")?;
        let total = report.chars().count();
        ensure!(
            request.offset as usize <= total,
            "Report offset is out of range"
        );
        let text: String = report
            .chars()
            .skip(request.offset as usize)
            .take(768)
            .collect();
        let end = request.offset as usize + text.chars().count();
        Ok(
            json!({"job_id":request.job_id,"page":{"text":text,"offset":request.offset,"total_chars":total,"next_offset":(end<total).then_some(end),"report_sha256":sha256_hex(report.as_bytes())}}),
        )
    }
    pub(crate) fn agent_job(&mut self, call: &Call, request: EditorJob) -> Result<Value> {
        let (id, action) = match request {
            EditorJob::Get { reference } => (reference, "get"),
            EditorJob::Cancel { reference, .. } => (reference, "cancel"),
            EditorJob::Release { reference, .. } => (reference, "release"),
        };
        let job = self
            .agent
            .jobs
            .iter_mut()
            .find(|job| job.id == id && job.call.client == call.client)
            .context("Unknown extension job or it belongs to another client")?;
        if action != "get" {
            let request = call.arguments["request_id"]
                .as_str()
                .context("Job change requires request_id")?;
            if let Some(receipt) = job.journal.lookup(&call.client, request, Some(call))? {
                return Ok(receipt);
            }
        }
        let occupied = self
            .agent
            .worker
            .as_ref()
            .is_some_and(|worker| worker.id == id);
        if action == "cancel" && occupied {
            let worker = self.agent.worker.as_mut().unwrap();
            worker.cancelled = true;
            worker.control.cancel();
            job.status = "cancelling";
            job.output = json!({"cancellation_requested":true,"external_file_effects_may_continue":true,"map_result_will_be_discarded":true});
        } else if action == "release" {
            ensure!(
                !occupied,
                "Wait for the extension worker to finish before releasing its report"
            );
            job.report = None;
            job.digest = None;
            job.status = "released";
        }
        let value = summary(job, occupied);
        Ok(if action == "get" {
            value
        } else {
            Self::finish_receipt(&job.journal, call, value)
        })
    }
    fn finish_receipt(journal: &Journal, call: &Call, mut value: Value) -> Value {
        value["durable_receipt_saved"] = json!(true);
        if let Err(error) = journal.record(call, value.clone()) {
            value["durable_receipt_saved"] = json!(false);
            value["receipt_error"] =
                json!(format!("{error:#}").chars().take(384).collect::<String>());
        }
        value
    }
    fn start(
        &mut self,
        call: &Call,
        journal: &Journal,
        ctx: &egui::Context,
        work: Work,
        document: Option<(u64, u64)>,
        resources: Option<String>,
    ) -> Result<Value> {
        ensure!(
            !self.shared_busy(),
            "Wait for the current extension task to finish"
        );
        if self.agent.jobs.len() >= 24 {
            let index = self
                .agent
                .jobs
                .iter()
                .position(|job| !matches!(job.status, "running" | "cancelling"))
                .context("Release a completed extension job first")?;
            self.agent.jobs.remove(index);
        }
        let id = identity("extension-job");
        journal.record(call,json!({"status":"committing","operation":"extension","job_id":id,"original_operation":call.arguments}))?;
        let control = mission_project::TaskControl::new(Duration::from_secs(120));
        let task_control = control.clone();
        let receiver = match ra2_map_ui::background::spawn(ctx, "extension-command", move || {
            task_control.run(|| {
                task_control.check()?;
                let result = run(work)?;
                task_control.check()?;
                Ok(result)
            })
        }) {
            Ok(receiver) => receiver,
            Err(error) => {
                return Ok(Self::finish_receipt(
                    journal,
                    call,
                    failure("extension_start_failed", format!("{error:#}")),
                ));
            }
        };
        self.agent.jobs.push_back(Job {
            id: id.clone(),
            call: call.clone(),
            journal: journal.clone(),
            status: "running",
            report: None,
            digest: None,
            error: None,
            output: json!({"effect":"extension_task","result_not_yet_available":true}),
        });
        self.agent.worker = Some(Worker {
            id: id.clone(),
            receiver,
            started: Instant::now(),
            document,
            resources,
            cancelled: false,
            timed_out: false,
            control,
        });
        Ok(
            json!({"job_id":id,"status":"running","worker_occupied":true,"operation":"extension","query_tool":"editor_job","durable_operation_started":true}),
        )
    }
    pub(crate) fn agent_handle(
        &mut self,
        call: &Call,
        journal: &Journal,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: Option<&MapScene>,
    ) -> Result<Value> {
        if call.tool == "editor_extension_state" {
            return self.state(
                call,
                serde_json::from_value(call.arguments.clone())?,
                editor,
                scene,
            );
        }
        if call.tool == "editor_extension_report" {
            return self.report(
                &call.client,
                serde_json::from_value(call.arguments.clone())?,
                journal,
            );
        }
        let request: ExtensionEdit = serde_json::from_value(call.arguments.clone())?;
        if let Some(receipt) = journal.lookup(&call.client, &request.request_id, Some(call))? {
            return Ok(receipt);
        }
        let baseline = self.baseline(editor, scene)?;
        ensure!(
            self.agent
                .contexts
                .iter()
                .any(|captured| captured.client == call.client
                    && captured.id == request.context_id
                    && captured.state == baseline),
            "Extension state changed or context belongs to another client; read editor_extension_state"
        );
        ensure!(
            !self.shared_busy(),
            "Wait for the current extension task to finish"
        );
        ensure!(
            !self.creating_project,
            "Finish or discard the new-project form first"
        );
        ensure!(
            !editor.gesture_active()
                && !editor.object_properties_dirty()
                && !ctx.text_edit_focused()
                && !ctx.input(|input| input.pointer.any_down()),
            "Finish active input or gestures first"
        );
        self.execute(call, journal, ctx, editor, scene, request.operation)
    }
    fn execute(
        &mut self,
        call: &Call,
        journal: &Journal,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: Option<&MapScene>,
        operation: ExtensionOperation,
    ) -> Result<Value> {
        let document = editor
            .document()
            .filter(|_| scene.is_some())
            .map(|doc| (doc.id, doc.edit_revision()));
        let resources = scene.map(|scene| scene.revision.id());
        let project = || {
            self.selected_project
                .clone()
                .context("Select an extension project first")
        };
        let embedded = |kind: ModuleKind| -> Result<Vec<u8>> {
            let doc = editor
                .document()
                .filter(|_| scene.is_some())
                .context("Open an editable map first")?;
            wasm_mission::extract_kind(kind, &doc.snapshot().bytes()?)?
                .context("This module is not embedded")
        };
        let snapshot = || -> Result<(Snapshot, u64)> {
            let doc = editor
                .document()
                .filter(|_| scene.is_some())
                .context("Open an editable map first")?;
            Ok((doc.snapshot(), doc.edit_revision()))
        };
        let mut binds_map = false;
        let work = match operation {
            ExtensionOperation::ProjectCreate {
                path: value,
                language,
            } => Work::Create {
                path: path(&value)?,
                language: match language {
                    ExtensionLanguage::Csharp => mission_project::ProjectLanguage::CSharp,
                    ExtensionLanguage::Typescript => mission_project::ProjectLanguage::TypeScript,
                },
            },
            ExtensionOperation::ProjectOpen { path: value } => Work::Open(path(&value)?),
            ExtensionOperation::ProjectCheck => Work::Check(project()?),
            ExtensionOperation::ProjectBuild { embed } => {
                binds_map = embed;
                Work::Build {
                    path: project()?,
                    embed: if embed { Some(snapshot()?) } else { None },
                }
            }
            ExtensionOperation::ProjectOpenVscode => {
                let project = project()?;
                journal.record(call,json!({"status":"committing","operation":"extension_open_vscode","project":project}))?;
                let result=vscode::open_project(&project).map(|()|json!({"status":"complete","project":preview(&project.to_string_lossy()),"launcher_started":true,"effect":"desktop_application"})).unwrap_or_else(|error|failure("extension_open_vscode_failed",format!("{error:#}")));
                return Ok(Self::finish_receipt(journal, call, result));
            }
            ExtensionOperation::ModuleValidate {
                kind: module,
                source,
            } => {
                let kind = kind(module);
                Work::Validate {
                    kind,
                    source: match source {
                        ExtensionModuleSource::Embedded => Validation::Embedded(embedded(kind)?),
                        ExtensionModuleSource::File { path: value } => {
                            Validation::File(path(&value)?)
                        }
                    },
                }
            }
            ExtensionOperation::ModuleImport { modules } => {
                ensure!(
                    (1..=2).contains(&modules.len()),
                    "Choose one or two modules"
                );
                if modules.len() == 2 {
                    ensure!(
                        modules[0].kind != modules[1].kind,
                        "Each module kind can appear only once"
                    );
                }
                let (snapshot, revision) = snapshot()?;
                binds_map = true;
                Work::Update {
                    snapshot,
                    revision,
                    modules: modules
                        .into_iter()
                        .map(|module| {
                            Ok((kind(module.kind), ModuleUpdate::Import(path(&module.path)?)))
                        })
                        .collect::<Result<_>>()?,
                }
            }
            ExtensionOperation::ModuleRemove { kinds } => {
                ensure!(
                    (1..=2).contains(&kinds.len()),
                    "Choose one or two module kinds"
                );
                if kinds.len() == 2 {
                    ensure!(
                        kinds[0] != kinds[1],
                        "Each module kind can appear only once"
                    );
                }
                let (snapshot, revision) = snapshot()?;
                binds_map = true;
                Work::Update {
                    snapshot,
                    revision,
                    modules: kinds
                        .into_iter()
                        .map(|module| (kind(module), ModuleUpdate::Remove))
                        .collect(),
                }
            }
            ExtensionOperation::ModuleExport {
                kind: module,
                path: value,
                overwrite,
            } => {
                let kind = kind(module);
                let target = path(&value)?;
                let expected_target = Stamp::file(&target)?;
                ensure!(
                    matches!(overwrite, ExtensionOverwrite::IfUnchanged)
                        || expected_target.is_none(),
                    "Target exists; choose overwrite=if_unchanged"
                );
                for source in editor
                    .target()
                    .map(PathBuf::as_path)
                    .into_iter()
                    .chain(self.sources.source_path(ModuleKind::Rules))
                    .chain(self.sources.source_path(ModuleKind::Ui))
                {
                    ensure!(
                        !same_destination(source, &target),
                        "Module export cannot replace the current map or a watched source"
                    );
                }
                Work::Export {
                    kind,
                    bytes: embedded(kind)?,
                    path: target,
                    overwrite: matches!(overwrite, ExtensionOverwrite::IfUnchanged),
                    expected_target,
                }
            }
            ExtensionOperation::WatchStart {
                kind: module,
                path: value,
            } => {
                let kind = kind(module);
                binds_map = true;
                Work::Watch {
                    kind,
                    path: path(&value)?,
                    embedded: embedded(kind)?,
                }
            }
            ExtensionOperation::WatchStop { kind: module } => {
                self.sources.stop(module.map(kind));
                return Ok(Self::finish_receipt(
                    journal,
                    call,
                    json!({"status":"complete","effect":"session_watch_only","map_changed":false}),
                ));
            }
            ExtensionOperation::WatchDismiss {
                kind: module,
                expected_sha256,
            } => {
                let kind = kind(module);
                let source = self
                    .sources
                    .pending_kind(kind)
                    .context("No stable pending version for this module")?;
                ensure!(
                    sha256_hex(&source.bytes) == expected_sha256,
                    "Pending source version changed; read extension state"
                );
                self.sources.dismiss(kind);
                return Ok(Self::finish_receipt(
                    journal,
                    call,
                    json!({"status":"complete","effect":"session_watch_only","map_changed":false,"dismissed_sha256":expected_sha256}),
                ));
            }
            ExtensionOperation::WatchReimport {
                kind: module,
                expected_sha256,
            } => {
                let kind = kind(module);
                let source = self
                    .sources
                    .pending_kind(kind)
                    .context("No stable pending version for this module")?;
                ensure!(
                    sha256_hex(&source.bytes) == expected_sha256,
                    "Pending source version changed; read extension state"
                );
                let (snapshot, revision) = snapshot()?;
                binds_map = true;
                Work::Update {
                    snapshot,
                    revision,
                    modules: vec![(kind, ModuleUpdate::Reload(source))],
                }
            }
        };
        self.start(
            call,
            journal,
            ctx,
            work,
            if binds_map {
                Some(document.context("Open an editable map first")?)
            } else {
                None
            },
            if binds_map { resources } else { None },
        )
    }
    pub(crate) fn agent_poll(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: Option<&MapScene>,
    ) -> Vec<(Call, Value)> {
        self.poll_create();
        self.poll(editor, scene);
        self.poll_build(ctx, editor, scene);
        self.sources
            .sync_document(editor.document().filter(|_| scene.is_some()));
        self.sources.poll(ctx);
        if let Some(worker) = &mut self.agent.worker {
            if worker.started.elapsed() > Duration::from_secs(120) && !worker.timed_out {
                worker.timed_out = true;
                worker.control.cancel();
                if let Some(job) = self.agent.jobs.iter_mut().find(|job| job.id == worker.id) {
                    job.status = "failed";
                    job.error=Some("Extension task exceeded 120 seconds; stopping its compiler processes and discarding its map result".into());
                }
            }
            let result = match worker.receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!(
                    "Extension worker stopped without a result"
                ))),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                let worker = self.agent.worker.take().unwrap();
                let mut report = json!({});
                let mut output = json!({"map_applied":false});
                let result=result.and_then(|mut outcome|{
                    report=outcome.report;
                    output["actual_result"]=actual_result(&report);
                    if worker.cancelled||worker.timed_out {report["result_discarded"]=json!(true);report["external_file_effects_may_have_completed"]=json!(true);return Ok(false);}
                    if let Some(expected)=worker.document {
                        ensure!(editor.document().map(|doc|(doc.id,doc.edit_revision()))==Some(expected)&&scene.map(|scene|scene.revision.id())==worker.resources,"Target map or resources changed while preparing the extension operation");
                        ensure!(!editor.gesture_active()&&!editor.object_properties_dirty(),"Finish map input before applying an extension result");
                    }
                    if let Some((path,kind))=outcome.project.take(){self.select_project(path,kind);}
                    if let Some(prepared)=outcome.prepared.take(){let changed=self.apply_prepared(editor,scene,prepared)?;output["map_applied"]=json!(changed);}
                    if let Some(source)=outcome.watch.take(){let doc=editor.document().context("Target map was closed")?;self.sources.imported(doc,source.kind,Some(source));output["watch_started"]=json!(true);}
                    Ok(true)
                });
                let job = self
                    .agent
                    .jobs
                    .iter_mut()
                    .find(|job| job.id == worker.id)
                    .unwrap();
                job.status = if worker.timed_out {
                    "failed"
                } else if worker.cancelled {
                    "cancelled"
                } else if result.is_ok() {
                    "complete"
                } else {
                    "failed"
                };
                if let Err(error) = result {
                    job.error = Some(format!("{error:#}"));
                }
                report["error"] = json!(job.error);
                report["application_result"] = output.clone();
                match serde_json::to_string(&report) {
                    Ok(text) if text.len() <= 8 * 1024 * 1024 => {
                        job.digest = Some(sha256_hex(text.as_bytes()));
                        job.report = Some(text);
                    }
                    Ok(_) => {
                        job.status = "failed";
                        job.error = Some("Extension report exceeds 8 MiB".into());
                    }
                    Err(error) => {
                        job.status = "failed";
                        job.error = Some(error.to_string());
                    }
                }
                job.output = output;
                let mut value = summary(job, false);
                if let Some(report) = &job.report {
                    value["durable_receipt_saved"] = json!(true);
                    value["durable_report_saved"] = json!(true);
                    if let Err(error) = job.journal.record_report(
                        &job.call,
                        value.clone(),
                        Value::String(report.clone()),
                        &job.id,
                    ) {
                        value["durable_report_saved"] = json!(false);
                        value["report_storage_error"] =
                            json!(format!("{error:#}").chars().take(384).collect::<String>());
                        value = Self::finish_receipt(&job.journal, &job.call, value);
                    }
                } else {
                    value = Self::finish_receipt(&job.journal, &job.call, value);
                }
                self.agent.completed.push((job.call.clone(), value));
            } else {
                ctx.request_repaint_after(Duration::from_millis(25));
            }
        }
        std::mem::take(&mut self.agent.completed)
    }
}
