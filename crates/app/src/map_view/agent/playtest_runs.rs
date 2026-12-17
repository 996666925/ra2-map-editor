//! Process-local prepared sessions. Preparation never starts a game process.
use super::*;
use ra2_map_io::prepared_playtest::PreparedPlaytest;
use ra2_map_mcp::contracts::{EditorJob, PlaytestControl, PlaytestLaunch, PlaytestReport};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use vera20k_core::util::sha256::sha256_hex;
mod output;

struct Job {
    id: String,
    client: String,
    document_revision: String,
    status: &'static str,
    prepared: Option<PreparedPlaytest>,
    report: Option<String>,
    digest: Option<String>,
    last_error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovery_diagnostics_and_async_cleanup_preserve_outputs_and_original_receipts() {
        use ra2_map_io::playtest_recovery::{SavedLaunch, Store, Tracking};
        let (mut view, root) = crate::map_view::test_support::view();
        let ctx = egui::Context::default();
        let journal = ra2_map_mcp::journal::Journal::new(root.join("receipts"));
        let mut runs = Runs::default();
        let diagnostic = "路径\"\\读取失败".repeat(1000);
        view.editor
            .set_playtest_recovery_status(false, Some(diagnostic.clone()));
        let call = Call {
            client: "a".into(),
            tool: "editor_playtest_control".into(),
            arguments: json!({"op":"list"}),
        };
        let list = runs
            .control(
                &call,
                PlaytestControl::List {
                    offset: 0,
                    limit: 2,
                },
                &mut view,
                journal.clone(),
            )
            .unwrap();
        assert_eq!(list["recovery_error"]["truncated"], true);
        let mut rebuilt = String::new();
        let mut offset = 0;
        loop {
            let page = runs
                .control(
                    &call,
                    PlaytestControl::RecoveryError { offset },
                    &mut view,
                    journal.clone(),
                )
                .unwrap();
            assert!(serde_json::to_vec(&page).unwrap().len() < 7168);
            assert_eq!(page["page"]["sha256"], sha256_hex(diagnostic.as_bytes()));
            rebuilt.push_str(page["page"]["text"].as_str().unwrap());
            let Some(next) = page["page"]["next_offset"].as_u64() else {
                break;
            };
            offset = next as u32;
        }
        assert_eq!(rebuilt, diagnostic);
        view.editor.set_playtest_recovery_status(false, None);
        let original = Call {
            client: "a".into(),
            tool: "editor_playtest_launch".into(),
            arguments: json!({"job_id":"job","report_sha256":"a".repeat(64),"request_id":"original-launch"}),
        };
        let original_receipt = json!({"launch_id":"finished","status":"running"});
        journal.record(&original, original_receipt.clone()).unwrap();
        let store = Store::new(view.editor.io.root.join("playtest-records"));
        let tracking = Tracking::begin(
            store.clone(),
            SavedLaunch {
                version: 1,
                client: "a".into(),
                launch_id: "finished".into(),
                job_id: "job".into(),
                report_sha256: "a".repeat(64),
                request: serde_json::to_value(&original).unwrap(),
                inputs: json!({}),
                phase: "failed".into(),
                runtime: None,
                last_error: None,
            },
        )
        .unwrap();
        drop(tracking);
        let output = root.join("retained-stderr.log");
        std::fs::write(&output, b"retained output").unwrap();
        view.editor.recheck_playtests().unwrap();
        let timer = Instant::now();
        while view.editor.playtest_recovery_check_pending() {
            view.editor.poll(&ctx);
            assert!(timer.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        runs.poll_launches(&mut view, &ctx);
        let forget = Call {
            arguments: json!({"op":"forget","launch_id":"finished","request_id":"clear"}),
            ..call
        };
        let foreign = Call {
            client: "foreign".into(),
            ..forget.clone()
        };
        assert!(
            runs.control(
                &foreign,
                serde_json::from_value(foreign.arguments.clone()).unwrap(),
                &mut view,
                journal.clone()
            )
            .is_err()
        );
        let accepted = runs
            .control(
                &forget,
                serde_json::from_value(forget.arguments.clone()).unwrap(),
                &mut view,
                journal.clone(),
            )
            .unwrap();
        assert_eq!(accepted["status"], "forgetting");
        assert_eq!(accepted["durable_receipt_saved"], true);
        assert_eq!(
            runs.control(
                &forget,
                PlaytestControl::Get {
                    launch_id: "finished".into()
                },
                &mut view,
                journal.clone()
            )
            .unwrap()["forget_pending"],
            true
        );
        while view.editor.playtest_forget_status("finished").0 {
            view.editor.poll(&ctx);
            assert!(timer.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        runs.poll_launches(&mut view, &ctx);
        assert!(runs.launches.is_empty());
        assert!(store.load("a", "finished").unwrap().is_none());
        assert_eq!(std::fs::read(output).unwrap(), b"retained output");
        let restarted = ra2_map_mcp::journal::Journal::new(root.join("receipts"));
        assert_eq!(
            restarted
                .lookup("a", "original-launch", Some(&original))
                .unwrap(),
            Some(original_receipt)
        );
        assert_eq!(
            restarted.lookup("a", "clear", Some(&forget)).unwrap(),
            Some(accepted)
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn run_list_is_client_bound_bounded_and_stop_receipt_survives_a_new_journal() {
        let (mut view, root) = crate::map_view::test_support::view();
        view.editor.replace_document_for_test(None);
        let journal = ra2_map_mcp::journal::Journal::new(root.join("receipts"));
        let mut runs = Runs::default();
        for (client, id) in [
            ("a", "first"),
            ("b", "foreign"),
            ("a", "second"),
            ("a", "third"),
        ] {
            runs.launches.push_back(Launch {
                client: client.into(),
                id: id.into(),
                job_id: "job".into(),
                phase: "exited".into(),
                runtime: None,
                last_error: Some("长\"\\".repeat(1000)),
            });
        }
        let call = Call {
            client: "a".into(),
            tool: "editor_playtest_control".into(),
            arguments: json!({"op":"list"}),
        };
        let page = runs
            .control(
                &call,
                PlaytestControl::List {
                    offset: 0,
                    limit: 2,
                },
                &mut view,
                journal.clone(),
            )
            .unwrap();
        assert_eq!(page["total"], 3);
        assert_eq!(page["next_offset"], 2);
        assert_eq!(page["items"][0]["launch_id"], "first");
        assert_eq!(page["items"][1]["launch_id"], "second");
        assert!(serde_json::to_vec(&page).unwrap().len() < 7168);
        let page = runs
            .control(
                &call,
                PlaytestControl::List {
                    offset: 2,
                    limit: 2,
                },
                &mut view,
                journal.clone(),
            )
            .unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert_eq!(page["next_offset"], Value::Null);
        let get = PlaytestControl::Get {
            launch_id: "foreign".into(),
        };
        assert!(
            runs.control(&call, get, &mut view, journal.clone())
                .is_err()
        );
        let call = Call {
            arguments: json!({"op":"stop","launch_id":"first","request_id":"old-stop"}),
            ..call
        };
        let result = runs
            .control(
                &call,
                serde_json::from_value(call.arguments.clone()).unwrap(),
                &mut view,
                journal,
            )
            .unwrap();
        assert_eq!(result["durable_receipt_saved"], true);
        let restarted = ra2_map_mcp::journal::Journal::new(root.join("receipts"));
        assert_eq!(
            restarted.lookup("a", "old-stop", Some(&call)).unwrap(),
            Some(result)
        );
        runs.launches
            .iter_mut()
            .find(|run| run.id == "third")
            .unwrap()
            .phase = "running".into();
        let failed_call = Call {
            arguments: json!({"op":"stop","launch_id":"third","request_id":"failed-stop"}),
            ..call
        };
        let failed = runs
            .control(
                &failed_call,
                serde_json::from_value(failed_call.arguments.clone()).unwrap(),
                &mut view,
                restarted,
            )
            .unwrap();
        assert_eq!(failed["error"]["code"], "playtest_stop_failed");
        assert_eq!(failed["durable_receipt_saved"], true);
        let restarted = ra2_map_mcp::journal::Journal::new(root.join("receipts"));
        assert_eq!(
            restarted
                .lookup("a", "failed-stop", Some(&failed_call))
                .unwrap(),
            Some(failed)
        );
        assert!(view.editor.document().is_none());
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    fn job(id: &str, status: &'static str) -> Job {
        Job {
            id: id.into(),
            client: "a".into(),
            document_revision: "7".into(),
            status,
            prepared: None,
            report: None,
            digest: None,
            last_error: None,
        }
    }
    #[test]
    fn cancelled_worker_keeps_slot_until_exit_and_discards_late_result() {
        let ctx = egui::Context::default();
        let mut runs = Runs::default();
        let (sender, receiver) = mpsc::sync_channel(1);
        runs.jobs
            .push_back(job("playtest-prepare-one", "preparing"));
        runs.worker = Some(Worker {
            id: "playtest-prepare-one".into(),
            started: Instant::now(),
            receiver,
        });
        assert!(
            runs.job(
                "b",
                EditorJob::Get {
                    reference: "playtest-prepare-one".into()
                }
            )
            .is_err()
        );
        let cancel = EditorJob::Cancel {
            reference: "playtest-prepare-one".into(),
            request_id: "cancel".into(),
        };
        let result = runs.job("a", cancel).unwrap();
        assert_eq!(result["status"], "cancelled");
        assert_eq!(result["worker_occupied"], true);
        sender.send(Err(anyhow::anyhow!("late failure"))).unwrap();
        runs.poll(&ctx);
        assert!(runs.worker.is_none());
        assert_eq!(runs.jobs[0].status, "cancelled");
        assert!(runs.jobs[0].last_error.is_none());
    }
    #[test]
    fn timeout_retains_worker_and_reports_are_complete_scoped_and_bounded() {
        let ctx = egui::Context::default();
        let mut runs = Runs::default();
        let (_sender, receiver) = mpsc::sync_channel(1);
        runs.jobs
            .push_back(job("playtest-prepare-slow", "preparing"));
        runs.worker = Some(Worker {
            id: "playtest-prepare-slow".into(),
            started: Instant::now() - Duration::from_secs(121),
            receiver,
        });
        runs.poll(&ctx);
        assert_eq!(runs.jobs[0].status, "failed");
        assert!(runs.worker.is_some());
        let text = serde_json::to_string(&json!({"path":"试玩目录".repeat(1000)})).unwrap();
        let mut completed = job("playtest-prepare-done", "ready");
        completed.digest = Some(sha256_hex(text.as_bytes()));
        completed.report = Some(text.clone());
        runs.jobs.push_back(completed);
        let mut offset = 0;
        let mut rebuilt = String::new();
        loop {
            let response = runs
                .report(
                    "a",
                    PlaytestReport {
                        job_id: "playtest-prepare-done".into(),
                        offset,
                    },
                )
                .unwrap();
            assert!(!response.as_object().unwrap().contains_key("error"));
            assert!(serde_json::to_vec(&response).unwrap().len() < 6000);
            rebuilt.push_str(response["page"]["text"].as_str().unwrap());
            if let Some(next) = response["page"]["next_offset"].as_u64() {
                offset = next as u32;
            } else {
                break;
            }
        }
        assert_eq!(rebuilt, text);
        assert!(
            runs.report(
                "b",
                PlaytestReport {
                    job_id: "playtest-prepare-done".into(),
                    offset: 0
                }
            )
            .is_err()
        );
        runs.job(
            "a",
            EditorJob::Release {
                reference: "playtest-prepare-slow".into(),
                request_id: "release".into(),
            },
        )
        .unwrap();
        assert_eq!(runs.jobs[1].report.as_deref(), Some(text.as_str()));
    }
}
struct Worker {
    id: String,
    started: Instant,
    receiver: mpsc::Receiver<Result<PreparedPlaytest>>,
}
struct Launch {
    client: String,
    id: String,
    job_id: String,
    phase: String,
    runtime: Option<ra2_map_io::playtest_runtime::Runtime>,
    last_error: Option<String>,
}
struct Started {
    process: Result<ra2_map_io::editor_io::PlayProcess>,
    receipt: Value,
}
struct LaunchWorker {
    id: String,
    call: Call,
    receiver: mpsc::Receiver<Started>,
}
fn save_receipt(journal: &ra2_map_mcp::journal::Journal, call: &Call, mut result: Value) -> Value {
    result["durable_receipt_saved"] = json!(true);
    if let Err(error) = journal.record(call, result.clone()) {
        result["durable_receipt_saved"] = json!(false);
        result["receipt_error"] = json!(format!("{error:#}").chars().take(512).collect::<String>());
    }
    result
}
#[derive(Default)]
pub(super) struct Runs {
    jobs: VecDeque<Job>,
    worker: Option<Worker>,
    launches: VecDeque<Launch>,
    launch_worker: Option<LaunchWorker>,
    reads: output::Reads,
}
fn runtime_summary(runtime: &ra2_map_io::playtest_runtime::Runtime) -> Value {
    json!({"launch_id":runtime.launch_id,"pid":runtime.pid,"created_filetime":runtime.created_filetime.map(|value|value.to_string()),
        "phase":runtime.phase,"exit_code":runtime.exit_code,"stop_requested":runtime.stop_requested,
        "engine_path":super::playtest::path_preview(&runtime.engine_path.to_string_lossy()),
        "folder":super::playtest::path_preview(&runtime.folder.to_string_lossy()),
        "engine_sha256":runtime.engine_sha256,"snapshot_sha256":runtime.snapshot_sha256,
        "last_error":runtime.last_error.as_ref().map(|message|message.chars().take(512).collect::<String>())})
}
fn launch_summary(run: &Launch) -> Value {
    json!({"launch_id":run.id,"job_id":run.job_id,"operation":"playtest_launch","status":run.phase,
        "process":run.runtime.as_ref().map(runtime_summary),
        "last_error":run.last_error.as_ref().map(|message|message.chars().take(512).collect::<String>()),
        "effect":"game_process","undo_policy":"no_map_history","retention":"durable_launch_record_controller_lease"})
}
fn summary(job: &Job, occupied: bool) -> Value {
    let output = job.prepared.as_ref().map(|prepared| {
        let report = prepared.report();
        json!({"document_id":report["document_id"],"document_revision":job.document_revision,"snapshot_sha256":report["snapshot_sha256"],"byte_length":report["byte_length"],"engine_sha256":report["engine_sha256"],"resource_revision":report["resource_revision"],"file_count":report["files"].as_array().map(Vec::len),"process_started":false,"report_sha256":job.digest,"report_tool":"editor_playtest_report"})
    });
    let last_error = job.last_error.as_ref().map(|message| json!({"message":message.chars().take(512).collect::<String>(),"total_chars":message.chars().count(),"truncated":message.chars().count()>512}));
    let mut result = ra2_map_mcp::output::value(ra2_map_mcp::output::JobSummary {
        job_id: job.id.clone(),
        operation: ("playtest_prepare").into(),
        status: ra2_map_mcp::output::JobState::internal(job.status),
        worker_occupied: occupied,
        output: json!(output),
        last_error: json!(last_error),
        retention: "current_editor_process".into(),
    });
    result["effect"] = json!("private_preparation_files");
    result["undo_policy"] = json!("no_map_history");
    result
}
impl Runs {
    pub(super) fn read(&mut self, pending: Pending, ctx: &egui::Context) {
        let result = (|| -> Result<_> {
            ra2_map_mcp::tools::validate(&pending.call.tool, &pending.call.arguments)
                .map_err(|error| anyhow::anyhow!("Invalid playtest output arguments: {error}"))?;
            let request: PlaytestControl = serde_json::from_value(pending.call.arguments.clone())?;
            let launch_id = match &request {
                PlaytestControl::Log { launch_id, .. }
                | PlaytestControl::Artifacts { launch_id, .. }
                | PlaytestControl::ArtifactReport { launch_id, .. } => launch_id,
                _ => anyhow::bail!("Expected a playtest output query"),
            };
            let run = self
                .launches
                .iter()
                .find(|run| run.id == *launch_id && run.client == pending.call.client)
                .context("Unknown launch or it belongs to another client")?;
            let runtime = run
                .runtime
                .clone()
                .context("Launch has no output directory yet")?;
            Ok((request, runtime))
        })();
        match result {
            Ok((request, runtime)) => self.reads.request(pending, request, runtime, ctx),
            Err(error) => {
                let _ = pending
                    .reply
                    .send(failure("playtest_output_rejected", format!("{error:#}")));
            }
        }
    }
    pub(super) fn poll_launches(
        &mut self,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Vec<(Call, Value)> {
        self.reads.poll(ctx);
        for id in view.editor.take_forgotten_playtests() {
            self.launches.retain(|run| run.id != id);
            // A GUI cleanup can finish while a read already in progress completes.
            // Retain its worker slot, but release any completed inventory snapshot.
            self.reads.forget(&id);
        }
        let mut results = Vec::new();
        for saved in view.editor.playtest_records() {
            if let Some(run) = self
                .launches
                .iter_mut()
                .find(|run| run.id == saved.launch_id)
            {
                run.phase = saved.phase;
                run.runtime = saved.runtime;
                run.last_error = saved.last_error;
            } else {
                self.launches.push_back(Launch {
                    client: saved.client,
                    id: saved.launch_id,
                    job_id: saved.job_id,
                    phase: saved.phase,
                    runtime: saved.runtime,
                    last_error: saved.last_error,
                });
            }
        }
        for (saved, status, error) in view.editor.playtest_recovery_notices() {
            if let Some(run) = self
                .launches
                .iter_mut()
                .find(|run| run.id == saved.launch_id)
            {
                if matches!(
                    status.as_str(),
                    "uncertain" | "unavailable" | "other_editor" | "resolving"
                ) {
                    run.phase = status.clone();
                    run.last_error = error.clone();
                }
            } else {
                self.launches.push_back(Launch {
                    client: saved.client.clone(),
                    id: saved.launch_id.clone(),
                    job_id: saved.job_id.clone(),
                    phase: status.clone(),
                    runtime: saved.runtime.clone(),
                    last_error: error.clone(),
                });
            }
        }
        if let Some(worker) = &self.launch_worker {
            let done = match worker.receiver.try_recv() {
                Ok(done) => Some(done),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(25));
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => Some(Started {
                    process: Err(anyhow::anyhow!("Launch worker stopped without a result")),
                    receipt: failure(
                        "launch_uncertain",
                        "Launch worker stopped; inspect the durable receipt before another launch",
                    ),
                }),
            };
            if let Some(done) = done {
                let worker = self.launch_worker.take().unwrap();
                let run = self
                    .launches
                    .iter_mut()
                    .find(|run| run.id == worker.id)
                    .unwrap();
                match &done.process {
                    Ok(process) => {
                        run.phase = "running".into();
                        run.runtime = Some(process.runtime.clone());
                    }
                    Err(error) => {
                        run.phase = "failed".into();
                        run.last_error = Some(format!("{error:#}"));
                    }
                }
                view.editor.accept_playtest_result(done.process);
                results.push((worker.call, done.receipt));
            }
        }
        for runtime in view.editor.playtest_observations() {
            if let Some(run) = self
                .launches
                .iter_mut()
                .find(|run| run.id == runtime.launch_id)
            {
                run.phase = runtime.phase.clone();
                run.runtime = Some(runtime.clone());
            }
        }
        results
    }
    pub(super) fn launch(
        &mut self,
        call: &Call,
        request: PlaytestLaunch,
        view: &mut MapView,
        journal: ra2_map_mcp::journal::Journal,
        ctx: &egui::Context,
    ) -> Result<Value> {
        ensure!(self.launch_worker.is_none(), "Another playtest is starting");
        ensure!(
            !view.editor.gesture_active()
                && !view.editor.object_properties_dirty()
                && !view.workbench.canvas_pan
                && !view.workbench.management.dragging()
                && view.pending.is_none()
                && !ctx.text_edit_focused()
                && !ctx.input(|input| input.pointer.any_down())
                && !crate::form_edit::popup_open(ctx)
                && !crate::map_ui_layout::modal_open(ctx),
            "Finish active input or dialogs before launching"
        );
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == request.job_id && job.client == call.client)
            .context("Unknown playtest preparation or it belongs to another client")?;
        ensure!(
            job.status == "ready" && job.digest.as_deref() == Some(request.report_sha256.as_str()),
            "Preparation is not ready or report_sha256 differs"
        );
        ensure!(job.prepared.is_some(), "Preparation is no longer available");
        let evict = if self.launches.len() >= 24 {
            Some(
                self.launches
                    .iter()
                    .position(|run| matches!(run.phase.as_str(), "exited" | "failed"))
                    .context(
                        "Retained launch limit reached; finish or resolve old launches first",
                    )?,
            )
        } else {
            None
        };
        view.editor.reserve_playtest()?;
        let prepared = job
            .prepared
            .take()
            .context("Preparation is no longer available")?;
        let id = identity("playtest-run");
        let committing = json!({"status":"committing","launch_id":id,"job_id":job.id,"report_sha256":job.digest,"operation":"playtest_launch",
            "snapshot_sha256":prepared.report()["snapshot_sha256"],"engine_sha256":prepared.report()["engine_sha256"],
            "engine_path":prepared.report()["engine_path"],"folder":prepared.report()["folder"]});
        if let Err(error) = journal.record(call, committing) {
            job.prepared = Some(prepared);
            view.editor.accept_playtest_result(Err(anyhow::anyhow!(
                "Could not reserve launch receipt: {error:#}"
            )));
            return Err(error);
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        let launch_id = id.clone();
        let worker_call = call.clone();
        let job_id = job.id.clone();
        let recovery_store =
            ra2_map_io::playtest_recovery::Store::new(view.editor.io.root.join("playtest-records"));
        let saved_launch = ra2_map_io::playtest_recovery::SavedLaunch {
            version: 1,
            client: call.client.clone(),
            launch_id: id.clone(),
            job_id: job.id.clone(),
            report_sha256: request.report_sha256.clone(),
            request: serde_json::to_value(call)?,
            inputs: prepared.report().clone(),
            phase: "starting".into(),
            runtime: None,
            last_error: None,
        };
        let context = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("playtest-launch".into())
            .spawn(move || {
                let process = prepared.launch_tracked(recovery_store, saved_launch);
                let mut receipt = match &process {
                    Ok(process) => launch_summary(&Launch {
                        client: worker_call.client.clone(),
                        id: launch_id,
                        job_id,
                        phase: "running".into(),
                        runtime: Some(process.runtime.clone()),
                        last_error: None,
                    }),
                    Err(error) => launch_summary(&Launch {
                        client: worker_call.client.clone(),
                        id: launch_id,
                        job_id,
                        phase: "failed".into(),
                        runtime: None,
                        last_error: Some(format!("{error:#}")),
                    }),
                };
                if let Ok(process) = &process
                    && let Some(tracking) = &process.tracking
                {
                    receipt["recovery_record_saved"] = json!(tracking.is_saved());
                    receipt["recovery_error"] = json!(tracking.error());
                }
                let receipt = save_receipt(&journal, &worker_call, receipt);
                let _ = sender.send(Started { process, receipt });
                context.request_repaint();
            });
        if let Err(error) = spawn {
            job.status = "failed";
            job.last_error = Some(error.to_string());
            view.editor
                .accept_playtest_result(Err(anyhow::anyhow!("Launch worker could not start")));
            return Err(error.into());
        }
        job.status = "launched";
        if let Some(index) = evict {
            self.launches.remove(index);
        }
        self.launches.push_back(Launch {
            client: call.client.clone(),
            id: id.clone(),
            job_id: job.id.clone(),
            phase: "starting".into(),
            runtime: None,
            last_error: None,
        });
        self.launch_worker = Some(LaunchWorker {
            id,
            call: call.clone(),
            receiver,
        });
        Ok(launch_summary(self.launches.back().unwrap()))
    }
    pub(super) fn control(
        &mut self,
        call: &Call,
        request: PlaytestControl,
        view: &mut MapView,
        journal: ra2_map_mcp::journal::Journal,
    ) -> Result<Value> {
        let client = &call.client;
        if let PlaytestControl::RecoveryError { offset } = &request {
            let message = view.editor.playtest_recovery_error().unwrap_or_default();
            let total = message.chars().count();
            ensure!(
                *offset as usize <= total,
                "Recovery error offset is out of range"
            );
            let text: String = message.chars().skip(*offset as usize).take(768).collect();
            let end = *offset as usize + text.chars().count();
            return Ok(
                json!({"page":{"text":text,"offset":offset,"total_chars":total,
                "next_offset":(end<total).then_some(end),"sha256":sha256_hex(message.as_bytes())}}),
            );
        }
        if let PlaytestControl::List { offset, limit } = &request {
            ensure!(
                (1..=2).contains(limit),
                "Run page must contain 1..2 entries"
            );
            let rows: Vec<_> = self
                .launches
                .iter()
                .filter(|run| run.client == *client)
                .collect();
            ensure!(
                *offset as usize <= rows.len(),
                "Run offset exceeds the list"
            );
            let mut items = Vec::new();
            let mut bytes = 0;
            for run in rows.iter().skip(*offset as usize).take(*limit as usize) {
                let mut value = launch_summary(run);
                let (pending, error) = view.editor.playtest_forget_status(&run.id);
                value["forget_pending"] = json!(pending);
                value["forget_error"] =
                    json!(error.map(|error| error.chars().take(256).collect::<String>()));
                let size = serde_json::to_vec(&value)?.len();
                if bytes + size > 4200 {
                    break;
                }
                bytes += size;
                items.push(value);
            }
            ensure!(
                *offset as usize == rows.len() || !items.is_empty(),
                "Launch summary exceeds page budget"
            );
            let end = *offset as usize + items.len();
            let diagnostic = view.editor.playtest_recovery_error().map(|message| json!({
                "message":message.chars().take(256).collect::<String>(),"total_chars":message.chars().count(),
                "truncated":message.chars().count()>256,"full_tool":"editor_playtest_control","full_op":"recovery_error"}));
            return Ok(
                json!({"items":items,"offset":offset,"total":rows.len(),"next_offset":(end<rows.len()).then_some(end),
                    "recovery_pending":view.editor.playtest_recovery_check_pending(),"recovery_error":diagnostic}),
            );
        }
        if let PlaytestControl::Forget { launch_id, .. } = &request {
            ensure!(
                self.launches
                    .iter()
                    .any(|run| run.id == *launch_id && run.client == *client),
                "Unknown launch or it belongs to another client"
            );
            self.reads.check_forget(launch_id)?;
            view.editor.forget_playtest(client, launch_id)?;
            return Ok(save_receipt(
                &journal,
                call,
                json!({"launch_id":launch_id,"status":"forgetting",
                "effect":"recovery_record_only","outputs_preserved":true,"receipts_preserved":true}),
            ));
        }
        if matches!(request, PlaytestControl::Recheck { .. }) {
            view.editor.retry_playtest_records();
            view.editor.recheck_playtests()?;
            return Ok(json!({"status":"recovering"}));
        }
        if let PlaytestControl::Dismiss { launch_id, .. } = &request {
            // The shared operation only updates a leased unresolved record, never a process.
            view.editor.dismiss_uncertain_playtest(client, launch_id)?;
            return Ok(save_receipt(
                &journal,
                call,
                json!({"launch_id":launch_id,"status":"resolving","effect":"recovery_record_only"}),
            ));
        }
        let (id, stop) = match request {
            PlaytestControl::Get { launch_id } => (launch_id, false),
            PlaytestControl::Stop { launch_id, .. } => (launch_id, true),
            _ => anyhow::bail!("Output queries use the background reader"),
        };
        let run = self
            .launches
            .iter_mut()
            .find(|run| run.id == id && run.client == *client)
            .context("Unknown launch or it belongs to another client")?;
        if stop {
            ensure!(
                run.phase != "starting",
                "Wait for launch to finish starting before stopping"
            );
            if run.phase == "running" {
                journal.record(
                    call,
                    json!({"status":"committing","operation":"playtest_stop","launch_id":id}),
                )?;
                if let Err(error) = view.editor.stop_playtest(&id) {
                    let mut result = failure("playtest_stop_failed", format!("{error:#}"));
                    result["launch_id"] = json!(id);
                    return Ok(save_receipt(&journal, call, result));
                }
                if let Some(runtime) = view
                    .editor
                    .playtest_observations()
                    .into_iter()
                    .find(|runtime| runtime.launch_id == id)
                {
                    run.phase = runtime.phase.clone();
                    run.runtime = Some(runtime.clone());
                }
            }
            ensure!(
                matches!(run.phase.as_str(), "running" | "exited" | "failed"),
                "This launch cannot be stopped until recovery is resolved"
            );
        }
        let mut result = launch_summary(run);
        let (pending, error) = view.editor.playtest_forget_status(&id);
        result["forget_pending"] = json!(pending);
        result["forget_error"] =
            json!(error.map(|message| message.chars().take(512).collect::<String>()));
        if let Some((saved, error)) = view.editor.playtest_record_status(&id) {
            result["recovery_record_saved"] = json!(saved);
            result["recovery_error"] = json!(error);
        }
        if stop {
            result = save_receipt(&journal, call, result);
        }
        Ok(result)
    }
    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        let Some(worker) = &self.worker else {
            return;
        };
        if worker.started.elapsed() > Duration::from_secs(120) {
            if let Some(job) = self
                .jobs
                .iter_mut()
                .find(|job| job.id == worker.id && job.status == "preparing")
            {
                job.status = "failed";
                job.last_error =
                    Some("Preparation exceeded 120 seconds; late result will be discarded".into());
            }
        }
        let result = match worker.receiver.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(25));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("Playtest worker stopped without a result"))
            }
        };
        let worker = self.worker.take().unwrap();
        let Some(job) = self
            .jobs
            .iter_mut()
            .find(|job| job.id == worker.id && job.status == "preparing")
        else {
            return;
        };
        match result.and_then(|prepared| {
            let mut report = prepared.report().clone();
            report["document_revision"] = json!(job.document_revision);
            let text = serde_json::to_string(&report)?;
            ensure!(
                text.len() <= 128 * 1024,
                "Preparation report exceeds 128 KiB"
            );
            Ok((prepared, text))
        }) {
            Ok((prepared, text)) => {
                job.status = "ready";
                job.digest = Some(sha256_hex(text.as_bytes()));
                job.report = Some(text);
                job.prepared = Some(prepared);
            }
            Err(error) => {
                job.status = "failed";
                job.last_error = Some(format!("{error:#}"));
            }
        }
    }
    pub(super) fn start(
        &mut self,
        call: &Call,
        view: &MapView,
        root: PathBuf,
        ctx: &egui::Context,
    ) -> Result<Value> {
        ensure!(
            self.worker.is_none(),
            "Playtest preparation worker is still running"
        );
        ensure!(
            self.jobs
                .iter()
                .filter(|job| matches!(job.status, "preparing" | "ready"))
                .count()
                < 2,
            "Two playtest preparations are retained; release one first"
        );
        ensure!(
            !view.loading
                && !view.sprite_library_pending
                && !view.editor.refresh
                && !view.editor.structural_refresh_pending()
                && !view.editing_blocked()
                && !view.editor.gesture_active()
                && !view.editor.object_properties_dirty()
                && !view.workbench.canvas_pan
                && !view.workbench.management.dragging()
                && view.pending.is_none()
                && !ctx.text_edit_focused()
                && !ctx.input(|input| input.pointer.any_down())
                && !crate::form_edit::popup_open(ctx)
                && !crate::map_ui_layout::modal_open(ctx),
            "Finish active edits or wait for loading before preparing a playtest"
        );
        let document = view
            .editor
            .document()
            .context("Open an editable map first")?;
        let snapshot = document.snapshot();
        let revision = document.edit_revision().to_string();
        let engine = PathBuf::from(&view.editor.executable);
        ensure!(
            engine.is_absolute(),
            "Game executable must be an absolute path"
        );
        let directory = view.editor.directory().to_owned();
        let source = view.editor.target().cloned();
        let options = view.editor.play_options.clone();
        let id = identity("playtest-prepare");
        let (sender, receiver) = mpsc::sync_channel(1);
        let context = ctx.clone();
        std::thread::Builder::new()
            .name("playtest-prepare".into())
            .spawn(move || {
                let result = ra2_map_io::prepared_playtest::prepare(
                    snapshot, engine, directory, source, root, options,
                );
                // A dropped receiver drops the temporary directory along with the result.
                let _ = sender.send(result);
                context.request_repaint();
            })?;
        // The worker receives immutable metadata with the captured map; publication does not
        // require the user to keep that document/settings open during preparation.
        if self.jobs.len() >= 24 {
            let index = self
                .jobs
                .iter()
                .position(|job| !matches!(job.status, "preparing" | "ready"))
                .context("Release old preparations first")?;
            self.jobs.remove(index);
        }
        self.jobs.push_back(Job {
            id: id.clone(),
            client: call.client.clone(),
            document_revision: revision,
            status: "preparing",
            prepared: None,
            report: None,
            digest: None,
            last_error: None,
        });
        self.worker = Some(Worker {
            id,
            started: Instant::now(),
            receiver,
        });
        Ok(summary(self.jobs.back().unwrap(), true))
    }
    pub(super) fn job(&mut self, client: &str, request: EditorJob) -> Result<Value> {
        let (id, op) = match &request {
            EditorJob::Get { reference } => (reference, "get"),
            EditorJob::Cancel { reference, .. } => (reference, "cancel"),
            EditorJob::Release { reference, .. } => (reference, "release"),
        };
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == *id && job.client == client)
            .context("Unknown playtest preparation or it belongs to another client")?;
        if op == "cancel" {
            ensure!(
                matches!(job.status, "preparing" | "ready"),
                "Only an unlaunched preparation can be cancelled"
            );
            job.status = "cancelled";
            job.prepared = None;
            job.report = None;
            job.digest = None;
        } else if op == "release" {
            ensure!(
                job.status != "preparing",
                "Cancel preparation before releasing it"
            );
            job.status = "released";
            job.prepared = None;
            job.report = None;
            job.digest = None;
            job.last_error = None;
        }
        Ok(summary(job, self.worker.is_some()))
    }
    pub(super) fn report(&self, client: &str, request: PlaytestReport) -> Result<Value> {
        let job = self
            .jobs
            .iter()
            .find(|job| job.id == request.job_id && job.client == client)
            .context("Unknown playtest preparation or it belongs to another client")?;
        let report = job
            .report
            .as_ref()
            .context("No retained preparation report; query editor_job")?;
        let offset = request.offset as usize;
        let total = report.chars().count();
        ensure!(offset <= total, "Report character offset is out of range");
        let text: String = report.chars().skip(offset).take(768).collect();
        let end = offset + text.chars().count();
        let mut value = summary(job, self.worker.is_some());
        value["page"] = json!({"offset":offset,"total_chars":total,"next_offset":(end<total).then_some(end),"text":text,"report_sha256":job.digest});
        Ok(value)
    }
}
