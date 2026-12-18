use super::*;
use ra2_map_io::wasm_mission;
use std::{path::Path, sync::mpsc};

fn module(version: u8) -> Vec<u8> {
    let mut bytes = b"\0asm\x01\0\0\0".to_vec();
    bytes.extend([0, 2, 1, version]); // A one-character custom-section name.
    bytes
}

fn bind(watch: &mut SourceWatch, doc: &mut MapDocument, dir: &Path, kind: ModuleKind) -> PathBuf {
    let bytes = module(b'a');
    wasm_mission::apply_kind(kind, doc, Some(&bytes)).unwrap();
    let path = dir.join(kind.file_name());
    std::fs::write(&path, &bytes).unwrap();
    watch.imported(
        doc,
        kind,
        Some(Source {
            kind,
            path: path.clone(),
            bytes: bytes.into(),
        }),
    );
    path
}

fn wait_until(watch: &mut SourceWatch, ready: impl Fn(&SourceWatch) -> bool) {
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        watch.poll(&ctx);
        if ready(watch) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Timed out: {}",
            watch.agent_state()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_pending(watch: &mut SourceWatch, kind: ModuleKind, version: u8) {
    wait_until(watch, |watch| {
        watch
            .pending_kind(kind)
            .is_some_and(|source| source.bytes.as_ref() == module(version))
    });
}

#[test]
fn continuous_writes_prompt_for_the_final_version_and_dismissal_is_per_version() {
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        let dir = tempfile::tempdir().unwrap();
        let mut doc = ra2_map_document::test_support::document();
        let mut watch = SourceWatch::default();
        let path = bind(&mut watch, &mut doc, dir.path(), kind);
        std::fs::write(&path, module(b'b')).unwrap();
        wait_pending(&mut watch, kind, b'b');
        watch.dismiss(kind);
        for version in b'b'..=b'h' {
            std::fs::write(&path, module(version)).unwrap();
            std::thread::sleep(Duration::from_millis(15));
            watch.poll(&egui::Context::default());
            assert!(watch.pending().is_none());
        }
        wait_pending(&mut watch, kind, b'h');
        assert_eq!(
            wasm_mission::extract_kind(kind, &doc.snapshot().bytes().unwrap())
                .unwrap()
                .unwrap(),
            module(b'a')
        );
    }
}

#[test]
fn incomplete_invalid_and_temporarily_missing_outputs_wait_for_a_valid_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = ra2_map_document::test_support::document();
    let mut watch = SourceWatch::default();
    let path = bind(&mut watch, &mut doc, dir.path(), ModuleKind::Ui);
    for bytes in [b"\0as".as_slice(), b"not wasm"] {
        std::fs::write(&path, bytes).unwrap();
        wait_until(&mut watch, |w| {
            w.sources[0].invalid.as_deref() == Some(bytes)
        });
        assert!(watch.pending().is_none());
    }
    let temp = dir.path().join("ui.wasm.tmp");
    for version in b'b'..=b'c' {
        std::fs::write(&temp, module(version)).unwrap();
        std::fs::rename(&temp, &path).unwrap();
        wait_pending(&mut watch, ModuleKind::Ui, version);
        assert!(watch.sources[0].invalid.is_none());
    }
    std::fs::remove_file(&path).unwrap();
    wait_until(&mut watch, |w| w.pending().is_none());
    std::fs::write(path, module(b'd')).unwrap();
    wait_pending(&mut watch, ModuleKind::Ui, b'd');
}

#[test]
fn replacing_the_build_directory_does_not_leave_a_stale_listener() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("build");
    std::fs::create_dir(&parent).unwrap();
    let mut doc = ra2_map_document::test_support::document();
    let mut watch = SourceWatch::default();
    let path = bind(&mut watch, &mut doc, &parent, ModuleKind::Rules);
    std::fs::write(&path, module(b'b')).unwrap();
    wait_pending(&mut watch, ModuleKind::Rules, b'b');
    std::fs::remove_file(&path).unwrap();
    wait_until(&mut watch, |w| w.pending().is_none());
    std::fs::rename(&parent, dir.path().join("old")).unwrap();
    std::fs::create_dir(&parent).unwrap();
    std::fs::write(&path, module(b'c')).unwrap();
    wait_pending(&mut watch, ModuleKind::Rules, b'c');
    // The first read after recovery can come from polling. The next write must
    // still be detected before the five-second safety scan.
    std::fs::write(&path, module(b'd')).unwrap();
    wait_pending(&mut watch, ModuleKind::Rules, b'd');
}

#[test]
fn missing_parent_at_registration_falls_back_to_polling() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = ra2_map_document::test_support::document();
    let mut watch = SourceWatch::default();
    let parent = dir.path().join("build");
    std::fs::create_dir(&parent).unwrap();
    let path = bind(&mut watch, &mut doc, &parent, ModuleKind::Rules);
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&parent).unwrap();
    let ctx = egui::Context::default();
    watch.poll(&ctx);
    let monitor = watch.sources[0].monitor.as_ref().unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    while !matches!(monitor.take(), Some(Reading::Unavailable)) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    std::fs::create_dir(&parent).unwrap();
    // A build can emit several valid intermediate modules across a poll.
    for version in b'd'..=b'z' {
        std::fs::write(&path, module(version)).unwrap();
        std::thread::sleep(Duration::from_millis(35));
        watch.poll(&ctx);
        assert!(watch.pending().is_none(), "published a transient module");
    }
    std::fs::write(&path, module(b'b')).unwrap();
    wait_pending(&mut watch, ModuleKind::Rules, b'b');
    std::fs::write(path, module(b'c')).unwrap();
    wait_pending(&mut watch, ModuleKind::Rules, b'c');
}

#[test]
fn simultaneous_changes_and_removal_are_independent() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = ra2_map_document::test_support::document();
    let mut watch = SourceWatch::default();
    let rules = bind(&mut watch, &mut doc, dir.path(), ModuleKind::Rules);
    let ui = bind(&mut watch, &mut doc, dir.path(), ModuleKind::Ui);
    std::fs::write(rules, module(b'b')).unwrap();
    std::fs::write(ui, module(b'c')).unwrap();
    wait_pending(&mut watch, ModuleKind::Rules, b'b');
    wait_pending(&mut watch, ModuleKind::Ui, b'c');
    assert_eq!(watch.pending().unwrap().kind, ModuleKind::Rules);
    watch.dismiss(ModuleKind::Rules);
    assert_eq!(watch.pending().unwrap().kind, ModuleKind::Ui);
    wasm_mission::apply_kind(ModuleKind::Ui, &mut doc, None).unwrap();
    watch.sync_document(Some(&doc));
    assert!(watch.pending().is_none());
    assert_eq!(watch.sources.len(), 1);
    assert_eq!(watch.sources[0].acknowledged.kind, ModuleKind::Rules);
}

#[test]
fn undo_import_or_switching_or_closing_maps_discards_watches_and_late_readings() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = ra2_map_document::test_support::document();
    let mut watch = SourceWatch::default();
    bind(&mut watch, &mut doc, dir.path(), ModuleKind::Rules);
    watch.poll(&egui::Context::default());
    assert!(watch.sources[0].monitor.is_some());
    assert!(doc.undo());
    watch.sync_document(Some(&doc));
    assert!(watch.sources.is_empty());
    watch.poll(&egui::Context::default());
    assert!(watch.pending().is_none());
    assert!(doc.redo());
    watch.sync_document(Some(&doc));
    assert!(watch.sources.is_empty());
    bind(&mut watch, &mut doc, dir.path(), ModuleKind::Rules);
    let other = ra2_map_document::test_support::document();
    watch.sync_document(Some(&other));
    assert!(watch.sources.is_empty());
    bind(&mut watch, &mut doc, dir.path(), ModuleKind::Ui);
    watch.sync_document(None);
    assert!(watch.sources.is_empty());
    assert!(watch.document_id.is_none());
}

#[test]
fn rebinding_identical_bytes_discards_old_paths_and_inflight_scans() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = ra2_map_document::test_support::document();
    let mut watch = SourceWatch::default();
    let old = bind(&mut watch, &mut doc, dir.path(), ModuleKind::Rules);
    watch.poll(&egui::Context::default());
    assert!(watch.sources[0].monitor.is_some());
    let path = dir.path().join("other.wasm");
    std::fs::write(&path, module(b'a')).unwrap();
    watch.imported(
        &doc,
        ModuleKind::Rules,
        Some(Source {
            kind: ModuleKind::Rules,
            path: path.clone(),
            bytes: module(b'a').into(),
        }),
    );
    watch.poll(&egui::Context::default());
    assert!(watch.pending().is_none());
    std::fs::write(old, module(b'b')).unwrap();
    std::fs::write(&path, module(b'c')).unwrap();
    wait_pending(&mut watch, ModuleKind::Rules, b'c');
    assert_eq!(watch.pending().unwrap().path, path);
}

#[test]
fn undo_overwriting_an_existing_module_drops_the_new_files_binding() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = ra2_map_document::test_support::document();
    let mut watch = SourceWatch::default();
    bind(&mut watch, &mut doc, dir.path(), ModuleKind::Rules);
    let path = dir.path().join("replacement.wasm");
    let bytes = module(b'b');
    std::fs::write(&path, &bytes).unwrap();
    wasm_mission::apply_kind(ModuleKind::Rules, &mut doc, Some(&bytes)).unwrap();
    watch.imported(
        &doc,
        ModuleKind::Rules,
        Some(Source {
            kind: ModuleKind::Rules,
            path: path.clone(),
            bytes: bytes.into(),
        }),
    );
    assert_eq!(watch.sources.len(), 1);
    assert!(doc.undo());
    watch.sync_document(Some(&doc));
    assert!(watch.sources.is_empty());
    std::fs::write(path, module(b'c')).unwrap();
    watch.poll(&egui::Context::default());
    assert!(watch.pending().is_none());
    assert_eq!(
        wasm_mission::extract(&doc.snapshot().bytes().unwrap())
            .unwrap()
            .unwrap(),
        module(b'a')
    );
}

#[test]
fn stopping_one_module_keeps_the_other_listener_active() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = ra2_map_document::test_support::document();
    let mut watch = SourceWatch::default();
    let rules = bind(&mut watch, &mut doc, dir.path(), ModuleKind::Rules);
    let ui = bind(&mut watch, &mut doc, dir.path(), ModuleKind::Ui);
    watch.poll(&egui::Context::default());
    watch.stop(Some(ModuleKind::Rules));
    std::fs::write(rules, module(b'b')).unwrap();
    std::fs::write(ui, module(b'c')).unwrap();
    wait_pending(&mut watch, ModuleKind::Ui, b'c');
    assert!(watch.source_path(ModuleKind::Rules).is_none());
    watch.stop(None);
    assert!(watch.sources.is_empty());
}

fn finish_import(
    state: &mut super::super::WasmMissionUi,
    editor: &mut crate::editing::Editor,
    scene: &ra2_map_scene::map::MapScene,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.worker.is_some() && Instant::now() < deadline {
        state.poll(editor, Some(scene));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(state.worker.is_none());
}

#[test]
fn failed_or_stale_imports_preserve_the_last_successful_binding() {
    use super::super::WasmMissionUi;
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut state = WasmMissionUi::default();
    let missing = root.join("missing.wasm");
    state.begin(
        &ctx,
        editor.document().unwrap(),
        ModuleKind::Rules,
        Some(missing),
    );
    finish_import(&mut state, &mut editor, &scene);
    assert!(state.sources.sources.is_empty());
    let path = root.join("rules.wasm");
    std::fs::write(&path, module(b'a')).unwrap();
    state.begin(
        &ctx,
        editor.document().unwrap(),
        ModuleKind::Rules,
        Some(path.clone()),
    );
    finish_import(&mut state, &mut editor, &scene);
    assert_eq!(state.sources.sources.len(), 1);
    let bad = root.join("invalid.wasm");
    std::fs::write(&bad, b"invalid").unwrap();
    state.begin(
        &ctx,
        editor.document().unwrap(),
        ModuleKind::Rules,
        Some(bad),
    );
    finish_import(&mut state, &mut editor, &scene);
    assert_eq!(state.sources.sources[0].acknowledged.path, path);
    let new_path = root.join("other.wasm");
    std::fs::write(&new_path, module(b'b')).unwrap();
    state.begin(
        &ctx,
        editor.document().unwrap(),
        ModuleKind::Rules,
        Some(new_path.clone()),
    );
    let doc = editor.document_mut_for_test().unwrap();
    doc.set_ini("Basic", "Name", Some(b"Keep concurrent edit".to_vec()))
        .unwrap();
    doc.commit("concurrent edit");
    finish_import(&mut state, &mut editor, &scene);
    assert_eq!(state.sources.sources[0].acknowledged.path, path);
    assert_eq!(
        editor.document().unwrap().ini_text("Basic", "Name"),
        "Keep concurrent edit"
    );
    // An unchanged successful import still rebinds to the newly selected path.
    std::fs::write(&new_path, module(b'a')).unwrap();
    state.begin(
        &ctx,
        editor.document().unwrap(),
        ModuleKind::Rules,
        Some(new_path.clone()),
    );
    finish_import(&mut state, &mut editor, &scene);
    assert_eq!(state.sources.sources[0].acknowledged.path, new_path);
    // Successful removal also releases the binding.
    state.begin(&ctx, editor.document().unwrap(), ModuleKind::Rules, None);
    finish_import(&mut state, &mut editor, &scene);
    assert!(state.sources.sources.is_empty());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn confirmed_bytes_are_used_even_if_the_file_changes_again_and_imports_are_serialized() {
    use super::super::{ModuleUpdate, WasmMissionUi};
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut state = WasmMissionUi::default();
    let path = bind(
        &mut state.sources,
        editor.document_mut_for_test().unwrap(),
        &root,
        ModuleKind::Rules,
    );
    std::fs::write(&path, module(b'b')).unwrap();
    wait_pending(&mut state.sources, ModuleKind::Rules, b'b');
    let confirmed = state.sources.pending().unwrap();
    std::fs::write(&path, module(b'c')).unwrap();
    state.begin_update(
        &ctx,
        editor.document().unwrap(),
        ModuleKind::Rules,
        ModuleUpdate::Reload(confirmed),
    );
    // A second operation must not replace the in-flight worker.
    state.begin(&ctx, editor.document().unwrap(), ModuleKind::Rules, None);
    finish_import(&mut state, &mut editor, &scene);
    assert_eq!(
        wasm_mission::extract(&editor.document().unwrap().snapshot().bytes().unwrap())
            .unwrap()
            .unwrap(),
        module(b'b')
    );
    wait_pending(&mut state.sources, ModuleKind::Rules, b'c');
    assert_eq!(
        state.sources.pending().unwrap().bytes.as_ref(),
        module(b'c')
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn failed_reimport_remains_pending_and_switching_maps_cannot_apply_it() {
    use super::super::{ModuleUpdate, WasmMissionUi};
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut state = WasmMissionUi::default();
    let path = bind(
        &mut state.sources,
        editor.document_mut_for_test().unwrap(),
        &root,
        ModuleKind::Rules,
    );
    std::fs::write(&path, module(b'b')).unwrap();
    wait_pending(&mut state.sources, ModuleKind::Rules, b'b');
    let confirmed = state.sources.pending().unwrap();
    state.begin_update(
        &ctx,
        editor.document().unwrap(),
        ModuleKind::Rules,
        ModuleUpdate::Reload(confirmed.clone()),
    );
    let doc = editor.document_mut_for_test().unwrap();
    doc.set_ini("Basic", "Name", Some(b"Keep".to_vec()))
        .unwrap();
    doc.commit("concurrent edit");
    finish_import(&mut state, &mut editor, &scene);
    assert!(!state.reload_error.is_empty());
    assert_eq!(
        state.sources.pending().unwrap().bytes.as_ref(),
        module(b'b')
    );
    state.begin_update(
        &ctx,
        editor.document().unwrap(),
        ModuleKind::Rules,
        ModuleUpdate::Reload(confirmed),
    );
    editor.install_document_for_test(ra2_map_document::test_support::document());
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    finish_import(&mut state, &mut editor, &scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    state.sources.sync_document(editor.document());
    assert!(state.sources.sources.is_empty());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn closed_panel_prompts_for_rules_source_changes_and_reimports_only_after_confirmation() {
    check_closed_panel_prompt(ModuleKind::Rules, ModuleKind::Ui);
}

#[test]
fn closed_panel_prompts_for_ui_source_changes_and_reimports_only_after_confirmation() {
    check_closed_panel_prompt(ModuleKind::Ui, ModuleKind::Rules);
}

#[test]
fn completed_build_waits_for_an_existing_import_and_watches_its_own_output() {
    use super::super::WasmMissionUi;
    use ra2_map_io::mission_project::BuiltModule;
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut state = WasmMissionUi::default();
    let rules = root.join("rules.wasm");
    let ui = root.join("ui.wasm");
    std::fs::write(&rules, module(b'a')).unwrap();
    std::fs::write(&ui, module(b'b')).unwrap();
    state.begin(
        &ctx,
        editor.document().unwrap(),
        ModuleKind::Rules,
        Some(rules.clone()),
    );
    let (send, receive) = mpsc::channel();
    state.build_worker = Some(receive);
    state.embed_after_build = Some(editor.document().unwrap().id);
    send.send(Ok(vec![BuiltModule {
        kind: ModuleKind::Ui,
        path: ui.clone(),
    }]))
    .unwrap();
    state.poll_build(&ctx, &editor, Some(&scene));
    assert!(state.build_worker.is_some());
    finish_import(&mut state, &mut editor, &scene);
    assert_eq!(state.sources.sources[0].acknowledged.path, rules);
    state.poll_build(&ctx, &editor, Some(&scene));
    finish_import(&mut state, &mut editor, &scene);
    assert_eq!(state.sources.sources.len(), 2);
    assert_eq!(state.sources.sources[1].acknowledged.path, ui);
    let bytes = editor.document().unwrap().snapshot().bytes().unwrap();
    assert_eq!(
        wasm_mission::extract_kind(ModuleKind::Rules, &bytes)
            .unwrap()
            .unwrap(),
        module(b'a')
    );
    assert_eq!(
        wasm_mission::extract_kind(ModuleKind::Ui, &bytes)
            .unwrap()
            .unwrap(),
        module(b'b')
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

fn check_closed_panel_prompt(kind: ModuleKind, other: ModuleKind) {
    use super::super::WasmMissionUi;
    use egui_kittest::kittest::Queryable as _;
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    wasm_mission::apply_kind(
        other,
        editor.document_mut_for_test().unwrap(),
        Some(&module(b'z')),
    )
    .unwrap();
    let mut initial = WasmMissionUi::default();
    let path = root.join(kind.file_name());
    std::fs::write(&path, module(b'a')).unwrap();
    initial.begin(&ctx, editor.document().unwrap(), kind, Some(path.clone()));
    finish_import(&mut initial, &mut editor, &scene);
    assert_eq!(initial.sources.sources.len(), 1);
    assert!(!initial.open);
    let state = std::cell::RefCell::new(initial);
    let mut harness = crate::test_support::harness()
        .with_size([800., 600.])
        .with_accessibility_check(false)
        .build_ui(|ui| state.borrow_mut().show(ui.ctx(), &mut editor, Some(&scene)));
    harness.run();
    assert!(harness.query_by_label("Extension System").is_none());
    std::fs::write(&path, module(b'b')).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.borrow().sources.pending().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        harness.run();
    }
    harness.get_by_label("Extension file changed");
    assert!(state.borrow().worker.is_none());
    harness.get_by_label("Not now").click();
    harness.run();
    assert!(state.borrow().sources.pending().is_none());
    assert!(state.borrow().worker.is_none());
    assert!(harness.query_by_label("Reimport").is_none());
    std::fs::write(&path, module(b'c')).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.borrow().sources.pending().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        harness.run();
    }
    harness.get_by_label("Reimport").click();
    harness.run();
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.borrow().worker.is_some() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
        harness.run();
    }
    assert!(state.borrow().worker.is_none());
    assert!(state.borrow().sources.pending().is_none());
    assert!(harness.query_by_label("Reimport").is_none());
    drop(harness);
    let doc = editor.document_mut_for_test().unwrap();
    let bytes = doc.snapshot().bytes().unwrap();
    assert_eq!(
        wasm_mission::extract_kind(kind, &bytes).unwrap().unwrap(),
        module(b'c')
    );
    assert_eq!(
        wasm_mission::extract_kind(other, &bytes).unwrap().unwrap(),
        module(b'z')
    );
    assert!(doc.undo());
    let bytes = doc.snapshot().bytes().unwrap();
    assert_eq!(
        wasm_mission::extract_kind(kind, &bytes).unwrap().unwrap(),
        module(b'a')
    );
    assert_eq!(
        wasm_mission::extract_kind(other, &bytes).unwrap().unwrap(),
        module(b'z')
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn combined_build_binds_both_outputs_and_one_undo_stops_both_watches() {
    use super::super::WasmMissionUi;
    use ra2_map_io::mission_project::BuiltModule;
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut modules = Vec::new();
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        let path = root.join(kind.file_name());
        std::fs::write(&path, module(b'a')).unwrap();
        modules.push(BuiltModule { kind, path });
    }
    let (send, receive) = mpsc::channel();
    let mut state = WasmMissionUi {
        build_worker: Some(receive),
        embed_after_build: Some(editor.document().unwrap().id),
        ..Default::default()
    };
    send.send(Ok(modules)).unwrap();
    state.poll_build(&ctx, &editor, Some(&scene));
    finish_import(&mut state, &mut editor, &scene);
    assert_eq!(state.sources.sources.len(), 2);
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        std::fs::write(root.join(kind.file_name()), module(b'b')).unwrap();
    }
    wait_pending(&mut state.sources, ModuleKind::Rules, b'b');
    wait_pending(&mut state.sources, ModuleKind::Ui, b'b');
    assert_eq!(state.sources.pending().unwrap().kind, ModuleKind::Rules);
    state.sources.dismiss(ModuleKind::Rules);
    assert_eq!(state.sources.pending().unwrap().kind, ModuleKind::Ui);
    let doc = editor.document_mut_for_test().unwrap();
    assert!(doc.undo());
    state.sources.sync_document(Some(doc));
    assert!(state.sources.sources.is_empty());
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        assert!(
            wasm_mission::extract_kind(kind, &doc.snapshot().bytes().unwrap())
                .unwrap()
                .is_none()
        );
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
