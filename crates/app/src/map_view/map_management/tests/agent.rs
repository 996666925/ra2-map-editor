use super::*;
use ra2_map_mcp::contracts::{CompositionLayerOperation as Layer, CompositionOperation as Op};

#[test]
fn composition_many_imports_publish_together_in_order_with_actual_hashes_and_limits() {
    let _worker_test = composition_worker_test_lock();
    let (mut view, ctx, _fixture, root) = setup(None);
    view.editor.refresh = false;
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let mut page = false;
    let a = root.join("first.map");
    let b = root.join("second.map");
    let bytes_a = doc(20, 20, 1, "TEMPERATE").snapshot().bytes().unwrap();
    let bytes_b = doc(24, 24, 3, "SNOW").snapshot().bytes().unwrap();
    std::fs::write(&a, &bytes_a).unwrap();
    std::fs::write(&b, &bytes_b).unwrap();
    let original = view.agent_composition_state(&ctx);
    let layers = view.agent_composition_page(0, 10).unwrap();
    for paths in [
        vec![],
        vec!["relative.map".into()],
        vec![a.display().to_string(); 17],
    ] {
        assert!(
            view.agent_composition_edit(&Op::ImportMany { paths }, "alice", &mut page, &ctx)
                .is_err()
        );
        assert_eq!(view.agent_composition_state(&ctx), original);
    }
    view.agent_composition_edit(
        &Op::ImportMany {
            paths: vec![
                a.display().to_string(),
                root.join("missing.map").display().to_string(),
            ],
        },
        "alice",
        &mut page,
        &ctx,
    )
    .unwrap();
    let failed = await_job(&mut view, &ctx);
    assert_eq!(failed["status"], "failed");
    assert!(
        failed["output"]["error_detail"]
            .as_str()
            .unwrap()
            .contains("missing.map")
    );
    assert_eq!(view.agent_composition_state(&ctx), original);
    assert_eq!(view.agent_composition_page(0, 10).unwrap(), layers);
    view.agent_composition_edit(
        &Op::ImportMany {
            paths: vec![
                a.display().to_string(),
                b.display().to_string(),
                a.display().to_string(),
            ],
        },
        "alice",
        &mut page,
        &ctx,
    )
    .unwrap();
    let job = await_job(&mut view, &ctx);
    assert_eq!(job["status"], "complete", "{job}");
    assert_eq!(job["operation"], "import_many");
    assert_eq!(job["output"]["count"], 3);
    let outputs = job["output"]["layers"].as_array().unwrap();
    for (i, bytes) in [&bytes_a, &bytes_b, &bytes_a].into_iter().enumerate() {
        assert_eq!(outputs[i]["index"], i + 2);
        assert_eq!(
            outputs[i]["source_sha256"],
            vera20k_core::util::sha256::sha256_hex(bytes)
        );
        assert_eq!(outputs[i]["byte_length"], bytes.len());
        assert!(outputs[i].get("source").is_none());
    }
    let mut actual = Vec::new();
    let mut offset = 0;
    loop {
        let page = view.agent_composition_page(offset, 2).unwrap();
        assert_eq!(page["layers"]["total"], 5);
        assert!(serde_json::to_vec(&page).unwrap().len() <= 1800);
        actual.extend(page["layers"]["items"].as_array().unwrap().iter().cloned());
        let Some(next) = page["layers"]["next_offset"].as_u64() else {
            break;
        };
        assert!(next as usize > offset);
        offset = next as usize;
    }
    assert_eq!(actual.len(), 5);
    for (i, (name, bytes)) in [
        ("first.map", &bytes_a),
        ("second.map", &bytes_b),
        ("first.map", &bytes_a),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(actual[i + 2]["index"], i + 2);
        assert_eq!(actual[i + 2]["name"], name);
        assert_eq!(
            actual[i + 2]["provenance"]["source_sha256"],
            vera20k_core::util::sha256::sha256_hex(bytes)
        );
    }
    assert_eq!(
        view.workbench.management.revision,
        original["draft_revision"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            + 1
    );
    let workspace = view.workbench.management.workspace.as_mut().unwrap();
    let piece = workspace.pieces[0].clone();
    workspace.pieces.resize(64, piece);
    let at_limit = view.agent_composition_state(&ctx);
    assert!(
        view.agent_composition_edit(
            &Op::ImportMany {
                paths: vec![a.display().to_string()]
            },
            "alice",
            &mut page,
            &ctx
        )
        .is_err()
    );
    assert_eq!(view.agent_composition_state(&ctx), at_limit);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn composition_camera_uses_shared_math_checks_result_and_keeps_ready_preparation() {
    let _worker_test = composition_worker_test_lock();
    let (mut view, ctx, _fixture, root) = setup(None);
    view.editor.refresh = false;
    view.workbench.management.open = false;
    let original_center = view.center;
    let original_zoom = view.zoom;
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let mut page = false;
    view.agent_composition_edit(&Op::Begin, "alice", &mut page, &ctx)
        .unwrap();
    view.agent_composition_edit(&Op::Preview, "alice", &mut page, &ctx)
        .unwrap();
    assert_eq!(await_job(&mut view, &ctx)["status"], "complete");
    let prepared = view.agent_composition_state(&ctx)["preparation"].clone();
    let revision = view.workbench.management.revision;
    for op in [
        Op::CameraSet {
            center_world: [100., 200.],
            zoom: 2.,
        },
        Op::CameraPan {
            delta_world: [25., -50.],
        },
        Op::CameraZoom {
            zoom: 4.,
            anchor_world: Some([225., 250.]),
        },
    ] {
        view.agent_composition_edit(&op, "alice", &mut page, &ctx)
            .unwrap();
    }
    assert_eq!(view.center, egui::pos2(175., 200.));
    assert_eq!(view.zoom, 4.);
    assert_eq!(view.workbench.management.revision, revision);
    assert_eq!(view.agent_composition_state(&ctx)["preparation"], prepared);
    assert!(!page);
    let expected = view.agent_composition_state(&ctx);
    for op in [
        Op::CameraSet {
            center_world: [0., 0.],
            zoom: 0.,
        },
        Op::CameraSet {
            center_world: [f32::NAN, 0.],
            zoom: 1.,
        },
        Op::CameraPan {
            delta_world: [10_000_000., 0.],
        },
        Op::CameraZoom {
            zoom: 0.01,
            anchor_world: Some([10_000_000., 0.]),
        },
        Op::CameraZoom {
            zoom: 9.,
            anchor_world: None,
        },
    ] {
        assert!(
            view.agent_composition_edit(&op, "alice", &mut page, &ctx)
                .is_err()
        );
        assert_eq!(view.agent_composition_state(&ctx), expected);
    }
    view.agent_composition_edit(&Op::Cancel, "alice", &mut page, &ctx)
        .unwrap();
    assert_eq!(view.center, original_center);
    assert_eq!(view.zoom, original_zoom);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

fn await_job(view: &mut MapView, ctx: &egui::Context) -> serde_json::Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        view.poll_agent_composition(ctx);
        let state = view.agent_composition_observation("alice", None).unwrap();
        if state["agent_busy"] == false {
            return state["last_job"].clone();
        }
        assert!(Instant::now() < deadline, "{state}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn start_preview_after_worker_slot_is_available(
    view: &mut MapView,
    page: &mut bool,
    ctx: &egui::Context,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match view.agent_composition_edit(&Op::Preview, "alice", page, ctx) {
            Ok(()) => return,
            Err(error)
                if error
                    .to_string()
                    .contains("Two composition workers are still active") =>
            {
                assert!(
                    Instant::now() < deadline,
                    "cancelled worker did not finish: {error:#}"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("starting preview failed: {error:#}"),
        }
    }
}

#[test]
fn composition_jobs_are_client_owned_cancel_while_loading_and_release_only_their_own_preparation() {
    let _worker_test = composition_worker_test_lock();
    use ra2_map_mcp::contracts::EditorJob;
    let (mut view, ctx, _fixture, root) = setup(None);
    view.editor.refresh = false;
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let mut page = false;
    view.agent_composition_edit(&Op::Preview, "alice", &mut page, &ctx)
        .unwrap();
    let pending = view.agent_composition_observation("alice", None).unwrap()["last_job"].clone();
    let id = pending["job_id"].as_str().unwrap().to_owned();
    let get = EditorJob::Get {
        reference: id.clone(),
    };
    assert_eq!(
        view.agent_composition_job(&get, "alice", &ctx).unwrap()["status"],
        "preparing"
    );
    assert!(view.agent_composition_job(&get, "bob", &ctx).is_err());
    assert!(
        view.agent_composition_job(
            &EditorJob::Release {
                reference: id.clone(),
                request_id: "early".into()
            },
            "alice",
            &ctx
        )
        .is_err()
    );
    let draft = view.agent_composition_state(&ctx);
    let layers = view.agent_composition_page(0, 10).unwrap();
    view.loading = true;
    let cancelled = view
        .agent_composition_job(
            &EditorJob::Cancel {
                reference: id.clone(),
                request_id: "cancel".into(),
            },
            "alice",
            &ctx,
        )
        .unwrap();
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["output"]["late_result_discarded"], true);
    view.loading = false;
    assert_eq!(view.agent_composition_state(&ctx), draft);
    assert_eq!(view.agent_composition_page(0, 10).unwrap(), layers);
    assert_eq!(
        view.agent_composition_job(&get, "alice", &ctx).unwrap()["status"],
        "cancelled"
    );
    // Cancellation drops the client receipt immediately, while its worker keeps its
    // global slot until the closure exits. Admission is the authoritative completion
    // signal, so retry only the known capacity error with a bounded deadline.
    start_preview_after_worker_slot_is_available(&mut view, &mut page, &ctx);
    let first = await_job(&mut view, &ctx);
    assert_eq!(first["status"], "complete");
    let first_id = first["job_id"].as_str().unwrap().to_owned();
    let first_preparation = view.agent_composition_state(&ctx)["preparation"].clone();
    view.agent_composition_job(
        &EditorJob::Release {
            reference: id.clone(),
            request_id: "release-cancel".into(),
        },
        "alice",
        &ctx,
    )
    .unwrap();
    assert_eq!(
        view.agent_composition_state(&ctx)["preparation"],
        first_preparation
    );
    assert_eq!(
        view.agent_composition_job(&get, "alice", &ctx).unwrap()["status"],
        "released"
    );
    assert!(
        view.agent_composition_job(
            &EditorJob::Cancel {
                reference: first_id.clone(),
                request_id: "late-cancel".into()
            },
            "alice",
            &ctx
        )
        .is_err()
    );
    view.agent_composition_edit(&Op::Preview, "alice", &mut page, &ctx)
        .unwrap();
    let second = await_job(&mut view, &ctx);
    assert_eq!(second["status"], "complete");
    let second_id = second["job_id"].as_str().unwrap().to_owned();
    let second_preparation = view.agent_composition_state(&ctx)["preparation"].clone();
    assert_ne!(first_preparation, second_preparation);
    view.agent_composition_job(
        &EditorJob::Release {
            reference: first_id,
            request_id: "release-old".into(),
        },
        "alice",
        &ctx,
    )
    .unwrap();
    assert_eq!(
        view.agent_composition_state(&ctx)["preparation"],
        second_preparation
    );
    let release = EditorJob::Release {
        reference: second_id,
        request_id: "release-ready".into(),
    };
    assert!(view.agent_composition_job(&release, "bob", &ctx).is_err());
    assert_eq!(
        view.agent_composition_state(&ctx)["preparation"],
        second_preparation
    );
    assert_eq!(
        view.agent_composition_job(&release, "alice", &ctx).unwrap()["status"],
        "released"
    );
    assert!(view.agent_composition_state(&ctx)["preparation"].is_null());
    assert_eq!(view.agent_composition_page(0, 10).unwrap(), layers);
    let source = root.join("source.map");
    std::fs::write(
        &source,
        doc(20, 20, 0, "TEMPERATE").snapshot().bytes().unwrap(),
    )
    .unwrap();
    view.agent_composition_edit(
        &Op::Import {
            path: source.display().to_string(),
        },
        "alice",
        &mut page,
        &ctx,
    )
    .unwrap();
    let imported = await_job(&mut view, &ctx);
    assert_eq!(imported["status"], "complete");
    let imported_layers = view.agent_composition_page(0, 10).unwrap();
    view.agent_composition_job(
        &EditorJob::Release {
            reference: imported["job_id"].as_str().unwrap().into(),
            request_id: "release-import".into(),
        },
        "alice",
        &ctx,
    )
    .unwrap();
    assert_eq!(view.agent_composition_page(0, 10).unwrap(), imported_layers);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn composition_import_preview_stale_resource_guard_apply_and_single_undo_share_gui_pipeline() {
    let _worker_test = composition_worker_test_lock();
    let (mut view, ctx, _fixture, root) = setup(None);
    view.editor.refresh = false;
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let mut page = false;
    let source = root.join("source.map");
    let bytes = doc(20, 20, 2, "TEMPERATE").snapshot().bytes().unwrap();
    std::fs::write(&source, &bytes).unwrap();
    let op = Op::Import {
        path: source.display().to_string(),
    };
    view.agent_composition_edit(
        &Op::Import {
            path: root.join("missing.map").display().to_string(),
        },
        "alice",
        &mut page,
        &ctx,
    )
    .unwrap();
    let failed = await_job(&mut view, &ctx);
    assert_eq!(failed["status"], "failed");
    let job_id = failed["job_id"].as_str().unwrap();
    assert!(
        view.agent_composition_observation("bob", Some(job_id))
            .is_err()
    );
    assert_eq!(
        view.agent_composition_observation("alice", Some(job_id))
            .unwrap()["last_job"],
        failed
    );
    view.agent_composition_edit(&op, "alice", &mut page, &ctx)
        .unwrap();
    assert!(
        view.agent_composition_edit(&Op::Preview, "alice", &mut page, &ctx)
            .is_err()
    );
    let imported = await_job(&mut view, &ctx);
    assert_eq!(imported["status"], "complete");
    assert_eq!(
        imported["output"]["source_sha256"],
        vera20k_core::util::sha256::sha256_hex(&bytes)
    );
    let imported_index = imported["output"]["index"].as_u64().unwrap() as usize;
    let source_provenance = view.workbench.management.workspace.as_ref().unwrap().pieces
        [imported_index]
        .provenance
        .clone()
        .unwrap();
    assert_eq!(source_provenance.source, source.display().to_string());
    assert_eq!(
        source_provenance.source_sha256,
        imported["output"]["source_sha256"].as_str().unwrap()
    );
    assert_eq!(source_provenance.byte_length, bytes.len() as u64);
    assert_eq!(
        view.workbench
            .management
            .workspace
            .as_ref()
            .unwrap()
            .pieces
            .len(),
        3
    );
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    // A human changing the draft while the worker runs invalidates its whole result.
    view.agent_composition_edit(&op, "alice", &mut page, &ctx)
        .unwrap();
    view.workbench
        .management
        .layer_commands(&[LayerCommand::Offset {
            index: 0,
            value: [1, 1],
        }])
        .unwrap();
    assert_eq!(await_job(&mut view, &ctx)["status"], "failed");
    assert_eq!(
        view.workbench
            .management
            .workspace
            .as_ref()
            .unwrap()
            .pieces
            .len(),
        3
    );
    view.agent_composition_edit(&Op::Preview, "alice", &mut page, &ctx)
        .unwrap();
    let preview = await_job(&mut view, &ctx);
    assert_eq!(preview["status"], "complete", "{preview}");
    let old = preview["output"]["preparation_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    view.agent_composition_edit(
        &Op::Layers {
            operations: vec![Layer::Rename {
                index: 0,
                name: "准确合成".into(),
            }],
        },
        "alice",
        &mut page,
        &ctx,
    )
    .unwrap();
    assert!(
        view.agent_composition_edit(
            &Op::Apply {
                preparation_id: old
            },
            "alice",
            &mut page,
            &ctx
        )
        .is_err()
    );
    view.agent_composition_edit(&Op::Preview, "alice", &mut page, &ctx)
        .unwrap();
    let preview = await_job(&mut view, &ctx);
    assert_eq!(preview["status"], "complete");
    let id = preview["output"]["preparation_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        view.agent_composition_edit(
            &Op::Apply {
                preparation_id: id.clone()
            },
            "bob",
            &mut page,
            &ctx
        )
        .is_err()
    );
    view.workbench.management.ready_resources = Some(serde_json::json!("old resources"));
    assert!(
        view.agent_composition_edit(
            &Op::Apply {
                preparation_id: id.clone()
            },
            "alice",
            &mut page,
            &ctx
        )
        .is_err()
    );
    view.workbench.management.ready_resources = Some(serde_json::json!(
        view.scene.as_ref().map(|s| s.revision.id())
    ));
    view.agent_composition_edit(&Op::Apply { preparation_id: id }, "alice", &mut page, &ctx)
        .unwrap();
    let actual = view.editor.document().unwrap().snapshot().bytes().unwrap();
    assert_ne!(actual, before);
    assert_eq!(
        vera20k_core::util::sha256::sha256_hex(&actual),
        preview["output"]["snapshot_sha256"]
    );
    assert!(!view.workbench.management.open && view.workbench.management.agent_entry.is_none());
    std::fs::remove_file(&source).unwrap();
    let (restored, _) = Workspace::restore(view.editor.document().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        restored.pieces[imported_index].provenance.as_ref(),
        Some(&source_provenance)
    );
    assert!(view.editor.document_mut_for_test().unwrap().undo());
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn composition_pending_cancel_discards_late_results_and_retains_client_owned_receipt() {
    let _worker_test = composition_worker_test_lock();
    let (mut view, ctx, _fixture, root) = setup(None);
    view.workbench.management = Default::default();
    view.editor.refresh = false;
    let mut page = false;
    view.agent_composition_edit(&Op::Begin, "alice", &mut page, &ctx)
        .unwrap();
    view.agent_composition_edit(&Op::Preview, "alice", &mut page, &ctx)
        .unwrap();
    let pending = view.agent_composition_observation("alice", None).unwrap()["last_job"].clone();
    view.agent_composition_edit(&Op::Cancel, "alice", &mut page, &ctx)
        .unwrap();
    let result = view
        .agent_composition_observation("alice", pending["job_id"].as_str())
        .unwrap();
    assert_eq!(result["last_job"]["status"], "cancelled");
    view.poll_agent_composition(&ctx);
    assert!(view.workbench.management.workspace.is_none() && !view.workbench.management.open);
    // Start another preview to wait for the cancelled worker's TaskLease to release
    // its global slot before this test drops the fixture captured by that worker.
    view.agent_composition_edit(&Op::Begin, "alice", &mut page, &ctx)
        .unwrap();
    start_preview_after_worker_slot_is_available(&mut view, &mut page, &ctx);
    assert_eq!(await_job(&mut view, &ctx)["status"], "complete");
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn agent_composition_cancel_restores_exact_cached_workspace_mode_camera_page_and_history() {
    let (mut view, ctx, _fixture, root) = setup(None);
    // Keep a closed pre-existing cache with independent imported pieces.
    view.workbench.management.open = false;
    let previous_id = view.workbench.management.draft_id.clone();
    let previous_revision = view.workbench.management.revision;
    let previous_layers = view
        .workbench
        .management
        .workspace
        .as_ref()
        .unwrap()
        .pieces
        .iter()
        .map(|p| (Arc::as_ptr(&p.clip), p.name.clone(), p.offset))
        .collect::<Vec<_>>();
    view.editor.refresh = false;
    view.editor.set_framework(true);
    view.center = egui::pos2(100., 200.);
    view.zoom = 1.25;
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let revision = view.editor.document().unwrap().edit_revision();
    let dirty = view.editor.dirty();
    let mut page = false;
    view.agent_composition_edit(&Op::Begin, "alice", &mut page, &ctx)
        .unwrap();
    assert!(!page && !view.editor.framework && view.workbench.management.open);
    assert_eq!(
        view.workbench
            .management
            .workspace
            .as_ref()
            .unwrap()
            .pieces
            .len(),
        1
    );
    view.agent_composition_edit(
        &Op::Layers {
            operations: vec![
                Layer::Rename {
                    index: 0,
                    name: "新名称".into(),
                },
                Layer::Offset {
                    index: 0,
                    value: [12, -7],
                },
            ],
        },
        "alice",
        &mut page,
        &ctx,
    )
    .unwrap();
    view.agent_composition_edit(&Op::Show, "alice", &mut page, &ctx)
        .unwrap();
    assert!(page);
    let draft = view.agent_composition_state(&ctx);
    assert!(
        view.agent_composition_edit(&Op::Cancel, "bob", &mut page, &ctx)
            .is_err()
    );
    assert_eq!(draft, view.agent_composition_state(&ctx));
    view.agent_composition_edit(&Op::Cancel, "alice", &mut page, &ctx)
        .unwrap();
    assert!(!page && view.editor.framework && !view.workbench.management.open);
    assert_eq!(view.center, egui::pos2(100., 200.));
    assert_eq!(view.zoom, 1.25);
    assert_eq!(view.workbench.management.draft_id, previous_id);
    assert_eq!(view.workbench.management.revision, previous_revision);
    assert_eq!(
        view.workbench
            .management
            .workspace
            .as_ref()
            .unwrap()
            .pieces
            .iter()
            .map(|p| (Arc::as_ptr(&p.clip), p.name.clone(), p.offset))
            .collect::<Vec<_>>(),
        previous_layers
    );
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    assert_eq!(view.editor.document().unwrap().edit_revision(), revision);
    assert_eq!(view.editor.dirty(), dirty);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn composition_pages_do_not_create_workspace_and_invalid_batches_or_fit_have_no_effect() {
    let (mut view, ctx, _fixture, root) = setup(None);
    view.editor.refresh = false;
    let original = view.agent_composition_state(&ctx);
    let page = view.agent_composition_page(1, 1).unwrap();
    assert_eq!(page["layers"]["total"], 2);
    assert_eq!(page["layers"]["items"][0]["index"], 1);
    assert!(page["layers"]["next_offset"].is_null());
    assert_eq!(view.agent_composition_state(&ctx), original);
    assert!(view.agent_composition_page(3, 1).is_err());
    let mut page = false;
    for op in [
        Op::Layers {
            operations: vec![
                Layer::Offset {
                    index: 0,
                    value: [1, 2],
                },
                Layer::Remove { index: 0 },
            ],
        },
        Op::Fit,
        Op::Focus { index: 99 },
        Op::Cancel,
        Op::Begin,
    ] {
        assert!(
            view.agent_composition_edit(&op, "alice", &mut page, &ctx)
                .is_err()
        );
        assert_eq!(view.agent_composition_state(&ctx), original);
    }
    assert!(!page);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
