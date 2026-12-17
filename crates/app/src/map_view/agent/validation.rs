use super::*;
use ra2_map_io::batch_validation::{FrozenBytes, FrozenMap};
use ra2_map_mcp::contracts::EditorValidate;

impl AgentUi {
    pub(super) fn validate_snapshot(
        &mut self,
        call: &Call,
        view: &MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        ra2_map_mcp::tools::validate(&call.tool, &call.arguments)
            .map_err(|error| anyhow::anyhow!("Invalid validation arguments: {error}"))?;
        let request: EditorValidate = serde_json::from_value(call.arguments.clone())?;
        let frozen = match self.documents.capture_validation(call, &request, view) {
            Some(result) => result?,
            None => {
                ensure!(
                    !view.loading
                        && !view.sprite_library_pending
                        && !view.editor.refresh
                        && !view.editor.structural_refresh_pending()
                        && (!view.editor.gesture_active()
                            || (request.candidate.is_some()
                                && view.editor.terrain_path_candidate_allowed()))
                        && view.pending.is_none(),
                    "Finish the active edit or wait for map loading, then validate again"
                );
                let scene = view.scene.as_ref().context("Open an editable map first")?;
                let document = view
                    .editor
                    .document()
                    .context("Open an editable map first")?;
                if self
                    .documents
                    .check_context(&call.client, &request.context_id, view)
                    .is_err()
                {
                    self.state.check_context(
                        &call.client,
                        &request.context_id,
                        &view.editor,
                        scene,
                    )?;
                }
                let (bytes, source) = if let Some(candidate) = &request.candidate {
                    ensure!(candidate.generation == 1, "Candidate generation mismatch");
                    let exported = self.state.export_candidate(
                        &call.client,
                        &candidate.plan_id,
                        &view.editor,
                        scene,
                    )?;
                    (
                        FrozenBytes::Candidate(exported.bytes),
                        json!({"kind":"candidate","plan_id":candidate.plan_id,"generation":candidate.generation,"document_id":document.id.to_string(),"document_revision":document.edit_revision().to_string(),"resource_revision":scene.revision.id()}),
                    )
                } else {
                    (
                        FrozenBytes::Document(document.snapshot()),
                        json!({"kind":"current_document","document_id":document.id.to_string(),"document_revision":document.edit_revision().to_string(),"target":view.editor.target(),"dirty":view.editor.dirty(),"resource_revision":scene.revision.id()}),
                    )
                };
                FrozenMap {
                    bytes,
                    directory: view.preview_directory.clone(),
                    resources: view.preview_resources.clone(),
                    expected_revision: scene.revision.id(),
                    reads_ares: document.base.reads_ares,
                    name: scene.source.name.clone(),
                    origin: scene.source.origin.clone(),
                    source,
                }
            }
        };
        self.batches
            .start_snapshot(call, frozen, request.strict, request.dependencies, ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ra2_map_mcp::contracts::{EditorJob, ValidationReport, ValidationSection};
    use vera20k_core::util::sha256::sha256_hex;

    fn context(agent: &mut AgentUi, view: &mut MapView) -> String {
        let value = agent.state.handle(
            &Call {
                client: "validation-test".into(),
                tool: "editor_get_context".into(),
                arguments: json!({"scope":{"kind":"document"}}),
            },
            &mut view.editor,
            view.scene.as_ref().unwrap(),
        );
        assert!(value.get("error").is_none(), "{value}");
        value["context_ref"].as_str().unwrap().into()
    }
    fn run(agent: &mut AgentUi, call: &Call, view: &MapView, ctx: &egui::Context) -> String {
        let result = agent.validate_snapshot(call, view, ctx).unwrap();
        ra2_map_mcp::tools::validate_output(&call.tool, &result).unwrap();
        agent.record_result(call, result.clone());
        result["job_id"].as_str().unwrap().into()
    }
    fn report(agent: &mut AgentUi, id: &str, ctx: &egui::Context) -> Value {
        let timer = Instant::now();
        loop {
            agent.batches.poll(ctx);
            let status = agent
                .batches
                .job(
                    "validation-test",
                    EditorJob::Get {
                        reference: id.into(),
                    },
                )
                .unwrap();
            if status["status"] != "preparing" {
                assert_eq!(status["status"], "complete", "{status}");
                break;
            }
            assert!(timer.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut text = String::new();
        let mut offset = 0;
        loop {
            let page = agent
                .batches
                .report(
                    "validation-test",
                    ValidationReport {
                        job_id: id.into(),
                        section: ValidationSection::Json,
                        map_index: 0,
                        offset,
                        limit: 10,
                    },
                )
                .unwrap();
            text.push_str(page["page"]["text"].as_str().unwrap());
            match page["page"]["next_offset"].as_u64() {
                Some(next) => offset = next as u32,
                None => break,
            }
        }
        serde_json::from_str(&text).unwrap()
    }
    #[test]
    fn snapshot_validation_freezes_unsaved_current_and_normal_candidate_without_history_changes() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let mut install =
            ra2_map_assets::assets::Install::open_controlled(&fixture.0, &|| false).unwrap();
        let scene = ra2_map_scene::map::load_scene_bytes_controlled(
            &mut install,
            "Unsaved.yrm",
            "Current document".into(),
            crate::new_map::NewMapOptions {
                width: 20,
                height: 20,
                ..Default::default()
            }
            .bytes()
            .unwrap(),
            Instant::now(),
            Default::default(),
            &|| false,
        )
        .unwrap();
        let (mut view, root) = super::super::super::test_support::view();
        view.directory = fixture.0.clone();
        view.preview_directory = fixture.0.clone();
        view.editor.prepare_document_load(fixture.0.clone());
        view.editor.attach(&scene);
        view.editor.mark_new();
        view.scene = Some(scene);
        let ctx = egui::Context::default();
        let mut agent = AgentUi::default();
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let identity = view.editor.document().unwrap().id;
        let revision = view.editor.document().unwrap().edit_revision();
        let undo = view.editor.document().unwrap().history_token(false);
        let dirty = view.editor.dirty();
        let target = view.editor.target().cloned();
        let context = context(&mut agent, &mut view);
        let call = Call {
            client: "validation-test".into(),
            tool: "editor_validate".into(),
            arguments: json!({"context_id":context,"request_id":"current","dependencies":false}),
        };
        let job = run(&mut agent, &call, &view, &ctx);
        assert_eq!(view.editor.document().unwrap().edit_revision(), revision);
        assert_eq!(view.editor.document().unwrap().history_token(false), undo);
        assert_eq!(view.editor.dirty(), dirty);
        assert_eq!(view.editor.target(), target.as_ref());
        view.editor
            .document_mut_for_test()
            .unwrap()
            .set_ini("Basic", "Author", Some(b"Later edit".to_vec()))
            .unwrap();
        let current = report(&mut agent, &job, &ctx);
        let job_query = |reference: &str| Call {
            client: call.client.clone(),
            tool: "editor_job".into(),
            arguments: json!({"op":"get","reference":reference}),
        };
        let by_request = agent.handle_job(&job_query("current"), &mut view, &ctx);
        let by_job = agent.handle_job(&job_query(&job), &mut view, &ctx);
        assert_eq!(by_request, by_job);
        assert_eq!(by_request["status"], "complete");
        assert_eq!(agent.state.retained(&call).unwrap()["status"], "preparing");
        assert_eq!(current["passed"], true, "{current}");
        assert_eq!(current["maps"][0]["source_sha256"], sha256_hex(&before));
        assert_eq!(
            current["maps"][0]["source"]["document_id"],
            identity.to_string()
        );
        assert_eq!(
            current["maps"][0]["source"]["document_revision"],
            revision.to_string()
        );
        assert_eq!(
            view.editor.document().unwrap().ini_text("Basic", "Author"),
            "Later edit"
        );
        assert!(agent.validate_snapshot(&call, &view, &ctx).is_err());
        let context = self::context(&mut agent, &mut view);
        let candidate = agent.state.handle(&Call { client: "validation-test".into(), tool: "map_settings_edit".into(),
            arguments: json!({"context_id":context,"request_id":"candidate","mode":"preview","operations":[{"op":"author","author":"Candidate only"}]}) },
            &mut view.editor, view.scene.as_ref().unwrap());
        assert!(candidate.get("error").is_none(), "{candidate}");
        let id = candidate["plan_id"].as_str().unwrap();
        let exact = agent
            .state
            .export_candidate(
                "validation-test",
                id,
                &view.editor,
                view.scene.as_ref().unwrap(),
            )
            .unwrap();
        let live = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let call = Call {
            client: "validation-test".into(),
            tool: "editor_validate".into(),
            arguments: json!({"context_id":context,"request_id":"candidate-validate","candidate":{"plan_id":id,"generation":1},"dependencies":false}),
        };
        let job = run(&mut agent, &call, &view, &ctx);
        let candidate_report = report(&mut agent, &job, &ctx);
        assert_eq!(candidate_report["passed"], true, "{candidate_report}");
        assert_eq!(
            candidate_report["maps"][0]["source_sha256"],
            sha256_hex(&exact.bytes)
        );
        assert_ne!(
            candidate_report["maps"][0]["source_sha256"],
            sha256_hex(&live)
        );
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            live
        );
        assert_eq!(view.editor.document().unwrap().history_token(false), undo);
        assert_eq!(view.editor.target(), target.as_ref());
        assert_eq!(view.editor.dirty(), dirty);
        assert_eq!(
            agent.state.plan_status(
                "validation-test",
                id,
                view.editor.document(),
                view.scene.as_ref()
            )["status"],
            "ready"
        );
        drop(agent);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
}
