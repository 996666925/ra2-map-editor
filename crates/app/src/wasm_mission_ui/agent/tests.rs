use super::*;
use std::fs;

fn call(tool: &str, arguments: Value) -> Call {
    Call {
        client: "extension-test".into(),
        tool: tool.into(),
        arguments,
    }
}
fn context(state: &mut WasmMissionUi, editor: &Editor, scene: Option<&MapScene>) -> String {
    state
        .state(
            &call("editor_extension_state", json!({})),
            ExtensionState::default(),
            editor,
            scene,
        )
        .unwrap()["extension_context_id"]
        .as_str()
        .unwrap()
        .into()
}
fn finish(
    state: &mut WasmMissionUi,
    ctx: &egui::Context,
    editor: &mut Editor,
    scene: Option<&MapScene>,
) -> Value {
    let result = state
        .agent
        .worker
        .as_ref()
        .unwrap()
        .receiver
        .recv_timeout(Duration::from_secs(15))
        .unwrap();
    let (send, receive) = mpsc::channel();
    assert!(send.send(result).is_ok());
    state.agent.worker.as_mut().unwrap().receiver = receive;
    state.agent_poll(ctx, editor, scene).pop().unwrap().1
}
fn module(version: u8) -> Vec<u8> {
    let mut bytes = b"\0asm\x01\0\0\0".to_vec();
    bytes.extend([0, 2, 1, version]);
    bytes
}

#[test]
fn project_commands_work_without_a_map_and_completed_request_retries_do_not_repeat_open() {
    let root = tempfile::tempdir().unwrap();
    let (mut editor, ctx, _editor_root) = ra2_map_editing::test_support::editor();
    editor.replace_document_for_test(None);
    let journal = Journal::new(root.path().join("receipts"));
    let project = root.path().join("测试项目");
    fs::create_dir_all(project.join("Rules")).unwrap();
    fs::create_dir_all(project.join("Ui")).unwrap();
    fs::write(project.join("Mod.slnx"), b"fixture").unwrap();
    let mut state = WasmMissionUi::default();
    let context = context(&mut state, &editor, None);
    let request = call(
        "editor_extension_edit",
        json!({"context_id":context,"request_id":"open-one","operation":{"op":"project_open","path":project}}),
    );
    assert_eq!(
        state
            .agent_handle(&request, &journal, &ctx, &mut editor, None)
            .unwrap()["status"],
        "running"
    );
    let completed = finish(&mut state, &ctx, &mut editor, None);
    assert_eq!(completed["status"], "complete");
    assert!(project.join("Mod.slnx").is_file());
    assert_eq!(
        state
            .agent_handle(&request, &journal, &ctx, &mut editor, None)
            .unwrap(),
        completed
    );
    assert_eq!(state.selected_project.as_ref(), Some(&project));
    let page = state
        .report(
            &request.client,
            ExtensionReport {
                job_id: completed["job_id"].as_str().unwrap().into(),
                offset: 0,
            },
            &journal,
        )
        .unwrap();
    assert!(page["page"]["text"].as_str().unwrap().chars().count() <= 768);
    assert!(
        state
            .report(
                "another-client",
                ExtensionReport {
                    job_id: completed["job_id"].as_str().unwrap().into(),
                    offset: 0
                },
                &journal,
            )
            .is_err()
    );
    let restarted = WasmMissionUi::default();
    let restarted_journal = Journal::new(root.path().join("receipts"));
    let mut offset = 0;
    let mut complete = String::new();
    loop {
        let query = ExtensionReport {
            job_id: completed["job_id"].as_str().unwrap().into(),
            offset,
        };
        let live = state
            .report(&request.client, query.clone(), &journal)
            .unwrap();
        let restored = restarted
            .report(&request.client, query, &restarted_journal)
            .unwrap();
        assert_eq!(live, restored);
        complete.push_str(live["page"]["text"].as_str().unwrap());
        if let Some(next) = live["page"]["next_offset"].as_u64() {
            offset = next as u32;
        } else {
            break;
        }
    }
    assert!(complete.chars().count() > 768);
    assert_eq!(sha256_hex(complete.as_bytes()), completed["report_sha256"]);
    let alias = restarted
        .report(
            &request.client,
            ExtensionReport {
                job_id: "open-one".into(),
                offset: 0,
            },
            &restarted_journal,
        )
        .unwrap();
    assert_eq!(alias["page"], page["page"]);
    assert!(
        restarted
            .report(
                "another-client",
                ExtensionReport {
                    job_id: completed["job_id"].as_str().unwrap().into(),
                    offset: 0
                },
                &restarted_journal
            )
            .is_err()
    );
}

#[test]
fn extension_context_rejects_another_client_and_changed_selection() {
    let root = tempfile::tempdir().unwrap();
    let (mut editor, ctx, _) = ra2_map_editing::test_support::editor();
    let journal = Journal::new(root.path().join("receipts"));
    let mut state = WasmMissionUi::default();
    let context = context(&mut state, &editor, None);
    let mut request = call(
        "editor_extension_edit",
        json!({"context_id":context,"request_id":"context-one","operation":{"op":"watch_stop","kind":null}}),
    );
    request.client = "another-client".into();
    assert!(
        state
            .agent_handle(&request, &journal, &ctx, &mut editor, None)
            .is_err()
    );
    request.client = "extension-test".into();
    state.selected_project = Some(root.path().join("changed-selection"));
    assert!(
        state
            .agent_handle(&request, &journal, &ctx, &mut editor, None)
            .is_err()
    );
}

#[test]
fn module_import_removal_and_export_use_frozen_bytes_and_map_replacement() {
    let root = tempfile::tempdir().unwrap();
    let (mut editor, ctx, _) = ra2_map_editing::test_support::editor();
    let scene = ra2_map_editing::test_support::terrain_scene();
    let journal = Journal::new(root.path().join("receipts"));
    let mut state = WasmMissionUi::default();
    let source = root.path().join("rules.wasm");
    std::fs::write(&source, module(b'a')).unwrap();
    let id = context(&mut state, &editor, Some(&scene));
    let request = call(
        "editor_extension_edit",
        json!({"context_id":id,"request_id":"import-one","operation":{"op":"module_import","modules":[{"kind":"rules","path":source}]}}),
    );
    state
        .agent_handle(&request, &journal, &ctx, &mut editor, Some(&scene))
        .unwrap();
    assert_eq!(
        finish(&mut state, &ctx, &mut editor, Some(&scene))["status"],
        "complete"
    );
    let bytes = editor.document().unwrap().snapshot().bytes().unwrap();
    assert_eq!(
        wasm_mission::extract_kind(ModuleKind::Rules, &bytes).unwrap(),
        Some(module(b'a'))
    );
    let target = root.path().join("export.wasm");
    let id = context(&mut state, &editor, Some(&scene));
    let request = call(
        "editor_extension_edit",
        json!({"context_id":id,"request_id":"export-one","operation":{"op":"module_export","kind":"rules","path":target,"overwrite":"never"}}),
    );
    state
        .agent_handle(&request, &journal, &ctx, &mut editor, Some(&scene))
        .unwrap();
    assert_eq!(
        finish(&mut state, &ctx, &mut editor, Some(&scene))["status"],
        "complete"
    );
    assert_eq!(std::fs::read(target).unwrap(), module(b'a'));
    let id = context(&mut state, &editor, Some(&scene));
    let request = call(
        "editor_extension_edit",
        json!({"context_id":id,"request_id":"remove-one","operation":{"op":"module_remove","kinds":["rules"]}}),
    );
    state
        .agent_handle(&request, &journal, &ctx, &mut editor, Some(&scene))
        .unwrap();
    assert_eq!(
        finish(&mut state, &ctx, &mut editor, Some(&scene))["status"],
        "complete"
    );
    assert!(
        wasm_mission::extract_kind(
            ModuleKind::Rules,
            &editor.document().unwrap().snapshot().bytes().unwrap()
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn cancellation_keeps_thread_slot_and_discards_prepared_map_result() {
    let root = tempfile::tempdir().unwrap();
    let (mut editor, ctx, _) = ra2_map_editing::test_support::editor();
    let scene = ra2_map_editing::test_support::terrain_scene();
    let journal = Journal::new(root.path().join("receipts"));
    let mut state = WasmMissionUi::default();
    let original = editor.document().unwrap().snapshot().bytes().unwrap();
    let source = root.path().join("rules.wasm");
    std::fs::write(&source, module(b'a')).unwrap();
    let id = context(&mut state, &editor, Some(&scene));
    let request = call(
        "editor_extension_edit",
        json!({"context_id":id,"request_id":"cancel-target","operation":{"op":"module_import","modules":[{"kind":"rules","path":source}]}}),
    );
    let running = state
        .agent_handle(&request, &journal, &ctx, &mut editor, Some(&scene))
        .unwrap();
    let cancel = call(
        "editor_job",
        json!({"op":"cancel","reference":running["job_id"],"request_id":"cancel-one"}),
    );
    let first = state
        .agent_job(
            &cancel,
            serde_json::from_value(cancel.arguments.clone()).unwrap(),
        )
        .unwrap();
    assert_eq!(first["status"], "cancelling");
    assert!(state.agent_busy());
    assert_eq!(
        finish(&mut state, &ctx, &mut editor, Some(&scene))["status"],
        "cancelled"
    );
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        original
    );
    assert_eq!(
        state
            .agent_job(
                &cancel,
                serde_json::from_value(cancel.arguments.clone()).unwrap()
            )
            .unwrap(),
        first
    );
}

#[test]
fn export_never_overwrites_and_unicode_paths_are_supported() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("扩展.wasm");
    export_module(b"first", &target, false).unwrap();
    assert!(export_module(b"second", &target, false).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"first");
    export_module(b"second", &target, true).unwrap();
    assert_eq!(std::fs::read(target).unwrap(), b"second");
}

#[test]
fn export_rejects_a_target_changed_after_the_request_was_prepared() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("扩展.wasm");
    std::fs::write(&target, b"before request").unwrap();
    let captured = Stamp::file(&target).unwrap();
    std::fs::write(&target, b"user edit after request").unwrap();

    let result = export_module_expected(b"module", &target, true, captured);

    assert!(result.is_err());
    assert_eq!(std::fs::read(target).unwrap(), b"user edit after request");
}

#[test]
fn restart_receipt_retains_actual_export_hash_stamp_and_target_after_reports_are_gone() {
    let root = tempfile::tempdir().unwrap();
    let (mut editor, ctx, _) = ra2_map_editing::test_support::editor();
    let journal = Journal::new(root.path().join("receipts"));
    let bytes = module(b'a');
    let target = root.path().join("准确产物.wasm");
    let mut state = WasmMissionUi::default();
    let original = call(
        "editor_extension_edit",
        json!({"context_id":"old-context","request_id":"durable-export","operation":{"op":"module_export","kind":"rules","path":target,"overwrite":"never"}}),
    );
    state
        .start(
            &original,
            &journal,
            &ctx,
            Work::Export {
                kind: ModuleKind::Rules,
                bytes: bytes.clone(),
                path: target.clone(),
                overwrite: false,
                expected_target: None,
            },
            None,
            None,
        )
        .unwrap();
    let completed = finish(&mut state, &ctx, &mut editor, None);
    assert_eq!(
        completed["output"]["actual_result"]["export"]["module"]["sha256"],
        sha256_hex(&bytes)
    );
    assert_eq!(
        completed["output"]["actual_result"]["export"]["stamp"],
        serde_json::to_value(Stamp::bytes(&bytes)).unwrap()
    );
    assert_eq!(
        completed["output"]["actual_result"]["export"]["path"]["sha256"],
        sha256_hex(target.to_string_lossy().as_bytes())
    );
    let mut restarted = WasmMissionUi::default();
    let restarted_journal = Journal::new(root.path().join("receipts"));
    assert_eq!(
        restarted
            .agent_handle(&original, &restarted_journal, &ctx, &mut editor, None)
            .unwrap(),
        completed
    );
    assert!(restarted.agent.jobs.is_empty());
    let report = restarted
        .report(
            &original.client,
            ExtensionReport {
                job_id: completed["job_id"].as_str().unwrap().into(),
                offset: 0,
            },
            &restarted_journal,
        )
        .unwrap();
    assert_eq!(report["page"]["report_sha256"], completed["report_sha256"]);
    let full = restarted_journal
        .report(&original.client, completed["job_id"].as_str().unwrap())
        .unwrap()
        .unwrap();
    let actual: Value = serde_json::from_str(full.as_str().unwrap()).unwrap();
    assert_eq!(
        actual["output"]["path"],
        serde_json::to_value(&target).unwrap()
    );
    assert_eq!(std::fs::read(target).unwrap(), bytes);
}

#[test]
fn completed_result_summary_excludes_unbounded_source_lists_and_binds_actual_build_outputs() {
    let report = json!({"build":{"project":{"project":"D:/project","language":"csharp","kind":"extension","inputs":{"sha256":"input-hash","bytes":42,"files":[{"path":"large listing","contents":"x".repeat(1024*1024)}]}},"outputs":[{"kind":"rules","path":"D:/project/build/rules.wasm","bytes":12,"sha256":"actual-rules"},{"kind":"ui","path":"D:/project/build/ui.wasm","bytes":13,"sha256":"actual-ui"}],"all_modules_verified":true},"embedding":{"modules":[{"kind":"rules","sha256":"actual-rules","bytes":12}]}});
    let result = actual_result(&report);
    assert_eq!(result["built_modules"][0]["sha256"], "actual-rules");
    assert_eq!(result["built_modules"][1]["sha256"], "actual-ui");
    assert_eq!(result["project"]["input_files"], 1);
    assert!(serde_json::to_vec(&result).unwrap().len() < 4096);
}
