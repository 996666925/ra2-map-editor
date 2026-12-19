use super::*;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

#[test]
fn wasm_panel_creates_an_extension_project_without_an_open_map() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let parent = tempfile::tempdir().unwrap();
    let state = std::cell::RefCell::new(WasmMissionUi {
        open: true,
        project_name: "Test Mission".into(),
        project_parent: Some(parent.path().to_owned()),
        ..Default::default()
    });
    let mut editor = Editor::new(egui::Context::default(), parent.path().to_owned()).unwrap();
    let mut harness = crate::test_support::harness()
        .with_size([800., 600.])
        .with_accessibility_check(false)
        .build_ui(|ui| state.borrow_mut().show(ui.ctx(), &mut editor, None));
    harness.run();
    assert!(harness.query_by_label("Extension System").is_some());
    assert!(harness.query_by_label("Project name").is_none());
    assert!(
        harness
            .get_by_label("Open VS Code")
            .accesskit_node()
            .is_disabled()
    );
    assert!(harness.get_by_label("Build").accesskit_node().is_disabled());
    assert!(
        harness
            .get_by_label("Build and embed")
            .accesskit_node()
            .is_disabled()
    );
    assert!(harness.query_by_label("No map open").is_some());
    harness.get_by_label("New project…").click();
    harness.run();
    assert_eq!(state.borrow().project_language, ProjectLanguage::CSharp);
    harness.get_by_label("Project language").click();
    harness.run();
    harness.get_by_label("TS").click();
    harness.run();
    assert_eq!(state.borrow().project_language, ProjectLanguage::TypeScript);
    assert!(harness.query_by_label("Module type").is_none());
    assert!(harness.query_by_label("Rules + UI").is_none());
    harness.get_by_label("Create project").click();
    // The worker requests repaints while it runs. Wait for completion before
    // asking the harness to settle the newly opened project.
    harness.step();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while state.borrow().create_worker.is_some() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(2));
        harness.step();
    }
    assert!(state.borrow().create_worker.is_none());
    harness.run();
    assert!(harness.query_by_label("Project name").is_none());
    assert!(!harness.get_by_label("Build").accesskit_node().is_disabled());
    assert!(
        harness
            .get_by_label("Build and embed")
            .accesskit_node()
            .is_disabled()
    );
    assert!(harness.query_by_label("Test Mission").is_some());
    assert!(
        !harness
            .get_by_label("Open VS Code")
            .accesskit_node()
            .is_disabled()
    );
    let project = parent.path().join("Test Mission");
    assert!(project.join("rules/src/main.ts").is_file());
    assert!(project.join("ui/src/main.ts").is_file());
    assert!(project.join(".vscode/settings.json").is_file());
    assert_eq!(
        mission_project::project_type(&project).unwrap(),
        ProjectKind::Extension
    );
    let package: serde_json::Value =
        serde_json::from_slice(&std::fs::read(project.join("package.json")).unwrap()).unwrap();
    assert_eq!(
        package["dependencies"]["@ra2-map-editor/mission-sdk"],
        "^0.1.4"
    );
    assert_eq!(package["vera"], serde_json::json!({"kind": "extension"}));
    assert!(!project.join("vera-mission.json").exists());
    assert!(!project.join("rules/vera-mission.json").exists());
    assert!(!project.join("ui/vera-mission.json").exists());
    assert!(!project.join("vera.json").exists());
    assert!(!project.join("vendor").exists());
    assert_eq!(package["scripts"]["build"], "ra2-mission-project .");
    assert_eq!(
        state.borrow().selected_project_kind,
        Some(ProjectKind::Extension)
    );
    assert_eq!(
        state.borrow().selected_project.as_deref(),
        Some(project.as_path())
    );
}

#[test]
fn completed_build_keeps_its_original_map_target() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let original_id = editor.document().unwrap().id;
    let (send, receive) = mpsc::channel();
    let mut state = WasmMissionUi {
        build_worker: Some(receive),
        embed_after_build: Some(original_id),
        ..Default::default()
    };
    editor.install_document_for_test(ra2_map_document::test_support::document());
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    send.send(Ok(vec![BuiltModule {
        kind: ModuleKind::Rules,
        path: root.join("rules.wasm"),
    }]))
    .unwrap();
    state.poll_build(&ctx, &editor, Some(&scene));
    assert!(state.worker.is_none());
    assert!(state.build_worker.is_none());
    assert!(state.embed_after_build.is_none());
    assert_eq!(
        state.project_message,
        "Build complete, but the target map was switched or closed."
    );
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn completed_build_preserves_edits_to_the_same_map() {
    check_completed_build(ModuleKind::Rules, ModuleKind::Ui);
}

#[test]
fn completed_ui_build_uses_its_kind_and_preserves_the_rules_module() {
    check_completed_build(ModuleKind::Ui, ModuleKind::Rules);
}

fn check_completed_build(kind: ModuleKind, other: ModuleKind) {
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let module = b"\0asm\x01\0\0\0";
    wasm_mission::apply_kind(other, editor.document_mut_for_test().unwrap(), Some(module)).unwrap();
    let output = root.join(kind.file_name());
    std::fs::write(&output, module).unwrap();
    let (send, receive) = mpsc::channel();
    let mut state = WasmMissionUi {
        build_worker: Some(receive),
        embed_after_build: Some(editor.document().unwrap().id),
        ..Default::default()
    };
    let doc = editor.document_mut_for_test().unwrap();
    doc.set_ini("Basic", "Name", Some(b"Edited while building".to_vec()))
        .unwrap();
    doc.commit("concurrent edit");
    send.send(Ok(vec![BuiltModule { kind, path: output }]))
        .unwrap();
    state.poll_build(&ctx, &editor, Some(&scene));
    assert!(state.worker.is_some());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while state.worker.is_some() && std::time::Instant::now() < deadline {
        state.poll(&mut editor, Some(&scene));
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(state.worker.is_none());
    let doc = editor.document_mut_for_test().unwrap();
    assert_eq!(doc.ini_text("Basic", "Name"), "Edited while building");
    assert_eq!(
        wasm_mission::extract_kind(kind, &doc.snapshot().bytes().unwrap())
            .unwrap()
            .as_deref(),
        Some(module.as_slice())
    );
    assert_eq!(
        wasm_mission::extract_kind(other, &doc.snapshot().bytes().unwrap())
            .unwrap()
            .as_deref(),
        Some(module.as_slice())
    );
    assert!(doc.undo());
    assert!(
        wasm_mission::extract_kind(kind, &doc.snapshot().bytes().unwrap())
            .unwrap()
            .is_none()
    );
    assert_eq!(doc.ini_text("Basic", "Name"), "Edited while building");
    assert_eq!(
        wasm_mission::extract_kind(other, &doc.snapshot().bytes().unwrap())
            .unwrap()
            .as_deref(),
        Some(module.as_slice())
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn wasm_panel_lists_both_modules_and_removes_only_the_selected_one() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let module = b"\0asm\x01\0\0\0";
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        wasm_mission::apply_kind(kind, editor.document_mut_for_test().unwrap(), Some(module))
            .unwrap();
    }
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    let state = std::cell::RefCell::new(WasmMissionUi {
        open: true,
        ..Default::default()
    });
    let mut harness = crate::test_support::harness()
        .with_size([800., 600.])
        .with_accessibility_check(false)
        .build_ui(|ui| state.borrow_mut().show(ui.ctx(), &mut editor, Some(&scene)));
    harness.run();
    assert!(harness.query_by_label("rules.wasm").is_some());
    assert!(harness.query_by_label("ui.wasm").is_some());
    assert_eq!(harness.get_all_by_label("Export…").count(), 2);
    let removes: Vec<_> = harness.get_all_by_label("Remove").collect();
    assert_eq!(removes.len(), 2);
    removes[1].click();
    harness.run();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while state.borrow().worker.is_some() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(2));
        harness.run();
    }
    assert!(state.borrow().worker.is_none());
    assert_eq!(harness.get_all_by_label("Export…").count(), 1);
    drop(harness);
    let doc = editor.document_mut_for_test().unwrap();
    let after = doc.snapshot().bytes().unwrap();
    assert!(
        wasm_mission::extract_kind(ModuleKind::Ui, &after)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        wasm_mission::extract(&after).unwrap().as_deref(),
        Some(module.as_slice())
    );
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn pending_extension_writes_cannot_replace_each_other() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    wasm_mission::apply(
        editor.document_mut_for_test().unwrap(),
        Some(b"\0asm\x01\0\0\0"),
    )
    .unwrap();
    // Keep both fake operations genuinely in flight. Dropping a sender makes
    // its receiver disconnected, so the next UI poll may finish the worker.
    let (_build_send, build_receive) = mpsc::channel();
    let (_write_send, write_receive) = mpsc::channel();
    let state = std::cell::RefCell::new(WasmMissionUi {
        open: true,
        selected_project: Some(root.clone()),
        build_worker: Some(build_receive),
        embed_after_build: Some(editor.document().unwrap().id),
        ..Default::default()
    });
    let mut harness = crate::test_support::harness()
        .with_size([800., 600.])
        .with_accessibility_check(false)
        .build_ui(|ui| state.borrow_mut().show(ui.ctx(), &mut editor, Some(&scene)));
    harness.run();
    let imports: Vec<_> = harness.get_all_by_label("Import\u{2026}").collect();
    assert_eq!(imports.len(), 3);
    assert!(
        imports[..2]
            .iter()
            .all(|node| node.accesskit_node().is_disabled())
    );
    assert!(
        !imports[2].accesskit_node().is_disabled(),
        "external AI does not write the map"
    );
    assert!(
        harness
            .get_by_label("Remove")
            .accesskit_node()
            .is_disabled()
    );
    {
        let mut state = state.borrow_mut();
        state.build_worker = None;
        state.embed_after_build = None;
        state.worker = Some(write_receive);
    }
    harness.run();
    assert!(
        harness
            .get_by_label("Build and embed")
            .accesskit_node()
            .is_disabled()
    );
    assert!(harness.get_by_label("Build").accesskit_node().is_disabled());
    assert!(state.borrow().worker.is_some());
    assert!(state.borrow().build_worker.is_none());
    drop(harness);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn wasm_panel_defaults_to_csharp_without_an_open_map() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let parent = tempfile::tempdir().unwrap();
    let state = std::cell::RefCell::new(WasmMissionUi {
        open: true,
        project_name: "Combined Extension".into(),
        project_parent: Some(parent.path().to_owned()),
        ..Default::default()
    });
    let mut editor = Editor::new(egui::Context::default(), parent.path().to_owned()).unwrap();
    let mut harness = crate::test_support::harness()
        .with_size([800., 600.])
        .with_accessibility_check(false)
        .build_ui(|ui| state.borrow_mut().show(ui.ctx(), &mut editor, None));
    harness.run();
    harness.get_by_label("New project…").click();
    harness.run();
    assert_eq!(
        harness
            .get_by_label("Project language")
            .accesskit_node()
            .value(),
        Some("C#".to_owned())
    );
    assert_eq!(state.borrow().project_language, ProjectLanguage::CSharp);
    assert!(
        !harness
            .get_by_label("Create project")
            .accesskit_node()
            .is_disabled()
    );
    assert!(state.borrow().selected_project.is_none());
    // A pending create prevents a second create, switching projects or building.
    let (send, receive) = mpsc::channel();
    state.borrow_mut().create_worker = Some(receive);
    harness.run();
    for label in ["New project…", "Open project…", "Create project", "Build"] {
        assert!(
            harness.get_by_label(label).accesskit_node().is_disabled(),
            "{label}"
        );
    }
    drop(send);
}

fn select_unit_for_property_draft(editor: &mut Editor, scene: &MapScene) -> u64 {
    let doc = editor.document_mut_for_test().unwrap();
    let id = doc
        .add_record("Units", [20, 20], "Neutral", "HTNK")
        .unwrap();
    doc.commit("unit for property input");
    editor.cache(scene);
    editor.select(Some(id));
    id
}

fn wait_for_prepared_extension(state: &mut WasmMissionUi) {
    // Make completion deterministic without applying it: put the real
    // worker's prepared result back in a ready channel for poll to consume.
    let prepared = state
        .worker
        .take()
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap()
        .unwrap();
    let (send, receive) = mpsc::channel();
    assert!(send.send(Ok(prepared)).is_ok());
    state.worker = Some(receive);
}

fn initial_mission_input(
    editor: &mut Editor,
    scene: &MapScene,
    replacement: Option<&str>,
) -> String {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let mut harness = crate::test_support::harness()
        .with_size([640., 1000.])
        .with_accessibility_check(false)
        .build_ui(|ui| editor.selection_properties(ui, scene));
    harness.run();
    if let Some(value) = replacement {
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "Initial mission")
            .focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "Initial mission")
            .type_text(value);
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
    }
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "Initial mission")
        .value()
        .unwrap()
}

fn assert_prepared_extension_waits_for_invalid_property_draft(
    state: &mut WasmMissionUi,
    editor: &mut Editor,
    scene: &MapScene,
    ctx: &egui::Context,
) -> Vec<u8> {
    assert!(!state.open);
    let selected = editor.selected;
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    assert_eq!(
        initial_mission_input(editor, scene, Some("INVALID")),
        "INVALID"
    );
    editor.finish_property_for_save(ctx, scene);
    assert!(editor.object_properties_dirty());
    assert!(!editor.status.is_empty());
    let error = editor.status.clone();
    let reimporting = state.reimporting;
    for _ in 0..2 {
        editor.status.clear();
        state.poll(editor, Some(scene));
        assert!(state.worker.is_some(), "the ready result must stay queued");
        assert_eq!(state.reimporting, reimporting);
        assert_eq!(editor.selected, selected);
        assert!(editor.object_properties_dirty());
        assert_eq!(editor.status, error);
        assert_eq!(state.message, error);
        assert!(!editor.structural_refresh_pending());
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
    }
    assert_eq!(initial_mission_input(editor, scene, None), "INVALID");
    before
}

#[test]
fn prepared_import_and_reimport_wait_for_invalid_property_drafts() {
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        for reload in [false, true] {
            let (mut editor, ctx, root) = crate::test_support::editor();
            let scene = crate::test_support::terrain_scene();
            editor.attach(&scene);
            let id = select_unit_for_property_draft(&mut editor, &scene);
            let module = b"\0asm\x01\0\0\0";
            let path = root.join(kind.file_name());
            std::fs::write(&path, module).unwrap();
            let update = if reload {
                ModuleUpdate::Reload(Source {
                    kind,
                    path,
                    bytes: module.as_slice().into(),
                })
            } else {
                ModuleUpdate::Import(path)
            };
            let mut state = WasmMissionUi::default();
            state.begin_update(&ctx, editor.document().unwrap(), kind, update);
            wait_for_prepared_extension(&mut state);
            let before = assert_prepared_extension_waits_for_invalid_property_draft(
                &mut state,
                &mut editor,
                &scene,
                &ctx,
            );
            editor.select(Some(id)); // Cancel the invalid input without editing the map.
            assert!(!editor.object_properties_dirty());
            state.poll(&mut editor, Some(&scene));
            assert!(state.worker.is_none());
            assert!(!state.reimporting);
            let doc = editor.document_mut_for_test().unwrap();
            assert_eq!(
                wasm_mission::extract_kind(kind, &doc.snapshot().bytes().unwrap())
                    .unwrap()
                    .as_deref(),
                Some(module.as_slice())
            );
            assert!(doc.undo());
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            drop(state);
            drop(editor);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}

#[test]
fn completed_build_waits_for_invalid_property_draft_then_embeds_after_cancel() {
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let id = select_unit_for_property_draft(&mut editor, &scene);
    let module = b"\0asm\x01\0\0\0";
    let modules = [ModuleKind::Rules, ModuleKind::Ui]
        .map(|kind| {
            let path = root.join(kind.file_name());
            std::fs::write(&path, module).unwrap();
            BuiltModule { kind, path }
        })
        .into_iter()
        .collect();
    let (send, receive) = mpsc::channel();
    let mut state = WasmMissionUi {
        build_worker: Some(receive),
        embed_after_build: Some(editor.document().unwrap().id),
        ..Default::default()
    };
    send.send(Ok(modules)).unwrap();
    state.poll_build(&ctx, &editor, Some(&scene));
    wait_for_prepared_extension(&mut state);
    let before = assert_prepared_extension_waits_for_invalid_property_draft(
        &mut state,
        &mut editor,
        &scene,
        &ctx,
    );
    editor.select(Some(id));
    state.poll(&mut editor, Some(&scene));
    assert!(state.worker.is_none());
    let doc = editor.document_mut_for_test().unwrap();
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        assert_eq!(
            wasm_mission::extract_kind(kind, &doc.snapshot().bytes().unwrap())
                .unwrap()
                .as_deref(),
            Some(module.as_slice())
        );
    }
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    drop(state);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn deferred_extension_rejects_a_committed_property_correction_and_reports_it() {
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let id = select_unit_for_property_draft(&mut editor, &scene);
    let path = root.join("rules.wasm");
    std::fs::write(&path, b"\0asm\x01\0\0\0").unwrap();
    let mut state = WasmMissionUi::default();
    state.begin(
        &ctx,
        editor.document().unwrap(),
        ModuleKind::Rules,
        Some(path),
    );
    wait_for_prepared_extension(&mut state);
    assert_prepared_extension_waits_for_invalid_property_draft(
        &mut state,
        &mut editor,
        &scene,
        &ctx,
    );
    editor.select(Some(id));
    assert_eq!(
        initial_mission_input(&mut editor, &scene, Some("Hunt")),
        "Hunt"
    );
    editor.finish_property_for_save(&ctx, &scene);
    assert!(!editor.object_properties_dirty());
    let corrected = editor.document().unwrap().snapshot().bytes().unwrap();
    editor.status.clear();
    state.poll(&mut editor, Some(&scene));
    assert!(state.worker.is_none());
    assert_eq!(editor.selected, Some(id));
    assert_eq!(editor.records()[&id].fields()[6], "Hunt");
    assert!(!editor.structural_refresh_pending());
    assert!(!state.message.is_empty());
    assert_eq!(editor.status, state.message);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        corrected
    );
    assert!(wasm_mission::extract(&corrected).unwrap().is_none());
    drop(state);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn combined_build_is_embedded_as_one_undoable_transaction_or_not_at_all() {
    for valid_ui in [true, false] {
        let (mut editor, ctx, root) = crate::test_support::editor();
        let scene = crate::test_support::terrain_scene();
        editor.attach(&scene);
        let doc = editor.document_mut_for_test().unwrap();
        doc.set_ini("Basic", "Name", Some(b"Keep edits".to_vec()))
            .unwrap();
        doc.commit("user edit");
        let before = doc.snapshot().bytes().unwrap();
        let rules = root.join("rules.wasm");
        let ui = root.join("ui.wasm");
        let module = b"\0asm\x01\0\0\0";
        std::fs::write(&rules, module).unwrap();
        std::fs::write(
            &ui,
            if valid_ui {
                module.as_slice()
            } else {
                b"invalid"
            },
        )
        .unwrap();
        let (send, receive) = mpsc::channel();
        let mut state = WasmMissionUi {
            build_worker: Some(receive),
            embed_after_build: Some(editor.document().unwrap().id),
            ..Default::default()
        };
        send.send(Ok(vec![
            BuiltModule {
                kind: ModuleKind::Rules,
                path: rules,
            },
            BuiltModule {
                kind: ModuleKind::Ui,
                path: ui,
            },
        ]))
        .unwrap();
        state.poll_build(&ctx, &editor, Some(&scene));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while state.worker.is_some() && std::time::Instant::now() < deadline {
            state.poll(&mut editor, Some(&scene));
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(state.worker.is_none());
        let doc = editor.document_mut_for_test().unwrap();
        assert_eq!(doc.ini_text("Basic", "Name"), "Keep edits");
        if valid_ui {
            for kind in [ModuleKind::Rules, ModuleKind::Ui] {
                assert_eq!(
                    wasm_mission::extract_kind(kind, &doc.snapshot().bytes().unwrap())
                        .unwrap()
                        .as_deref(),
                    Some(module.as_slice())
                );
            }
            assert!(doc.undo());
        }
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn wasm_panel_reports_when_the_vscode_project_was_removed() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let parent = tempfile::tempdir().unwrap();
    let state = std::cell::RefCell::new(WasmMissionUi {
        open: true,
        selected_project: Some(parent.path().join("missing")),
        ..Default::default()
    });
    let mut editor = Editor::new(egui::Context::default(), parent.path().to_owned()).unwrap();
    let opened_urls = std::cell::RefCell::new(Vec::new());
    let mut harness = crate::test_support::harness()
        .with_size([800., 600.])
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_accessibility_check(false)
        .build_ui(|ui| {
            state.borrow_mut().show(ui.ctx(), &mut editor, None);
            ui.ctx().output(|output| {
                for command in &output.commands {
                    if let egui::OutputCommand::OpenUrl(url) = command {
                        opened_urls.borrow_mut().push(url.url.clone());
                    }
                }
            });
        });
    harness.run();
    harness.get_by_label("Open VS Code").click();
    harness.run();
    assert!(
        state
            .borrow()
            .project_message
            .starts_with("Could not open VS Code:")
    );
    assert!(
        opened_urls.borrow().is_empty(),
        "never fall back to a browser"
    );
}

#[test]
fn completed_csharp_creation_selects_project_without_npm_instructions() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let (send, receive) = mpsc::channel();
    let mut state = WasmMissionUi {
        creating_project: true,
        create_worker: Some(receive),
        ..Default::default()
    };
    assert_eq!(state.project_language, ProjectLanguage::CSharp);
    state.poll_create();
    assert!(state.create_worker.is_some());
    let target = PathBuf::from("C# extension");
    send.send(Ok((target.clone(), ProjectLanguage::CSharp)))
        .unwrap();
    state.poll_create();
    assert!(state.create_worker.is_none());
    assert!(!state.creating_project);
    assert_eq!(state.selected_project, Some(target));
    assert_eq!(state.selected_project_kind, Some(ProjectKind::Extension));
    assert_eq!(state.project_message, "Project created.");
}

#[test]
fn failed_creation_keeps_previous_project_and_allows_retry() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let (send, receive) = mpsc::channel();
    let previous = PathBuf::from("previous extension");
    let mut state = WasmMissionUi {
        creating_project: true,
        selected_project: Some(previous.clone()),
        selected_project_kind: Some(ProjectKind::Extension),
        create_worker: Some(receive),
        ..Default::default()
    };
    send.send(Err(anyhow::anyhow!(
        "Automatically install the C# extension template"
    )))
    .unwrap();
    state.poll_create();
    assert!(state.create_worker.is_none());
    assert!(state.creating_project);
    assert_eq!(state.selected_project, Some(previous));
    assert!(
        state
            .project_message
            .contains("Automatically install the C# extension template")
    );
}

#[test]
fn create_form_keeps_fields_aligned_and_paths_within_the_window() {
    use crate::i18n::Language;
    for language in [Language::Chinese, Language::English] {
        let _language = crate::i18n::enter(language);
        for size in [[640., 480.], [380., 520.]] {
            for selected in [false, true] {
                let root = tempfile::tempdir().unwrap();
                let state = std::cell::RefCell::new(WasmMissionUi {
                    open: true,
                    creating_project: true,
                    project_name: "NewExtension".into(),
                    project_parent: selected.then(|| PathBuf::from(
                        r"H:\Projects\非常长的项目目录名称\extensions\another-long-directory\workspace"
                    )),
                    ..Default::default()
                });
                let mut editor =
                    Editor::new(egui::Context::default(), root.path().to_owned()).unwrap();
                let mut harness = crate::test_support::harness()
                    .with_context_setup(|ctx| {
                        crate::ui_theme::install(ctx);
                        ctx.add_font_provider(Arc::new(
                            egui_system_font_provider::SystemFontProvider::new(),
                        ));
                    })
                    .with_size(size)
                    .with_accessibility_check(false)
                    .build_ui(|ui| state.borrow_mut().show(ui.ctx(), &mut editor, None));
                harness.run();
                let language_rect = harness
                    .get_by_role_and_label(
                        egui::accesskit::Role::ComboBox,
                        tr!(scripting.project_language),
                    )
                    .rect();
                let name_rect = harness
                    .get_by_role_and_label(
                        egui::accesskit::Role::TextInput,
                        tr!(scripting.project_name),
                    )
                    .rect();
                let location_rect = harness.get_by_label(tr!(scripting.choose_location)).rect();
                let create = harness.get_by_label(tr!(scripting.create_project));
                let create_rect = create.rect();
                let cancel_rect = harness.get_by_label(tr!(common.cancel)).rect();
                assert_eq!(create.accesskit_node().is_disabled(), !selected);
                assert!(
                    (language_rect.left() - name_rect.left()).abs() < 1.,
                    "{language_rect:?} / {name_rect:?}"
                );
                assert!(
                    (language_rect.right() - name_rect.right()).abs() < 2.,
                    "{language_rect:?} / {name_rect:?}"
                );
                assert!(
                    (location_rect.right() - name_rect.right()).abs() < 2.,
                    "{location_rect:?} / {name_rect:?}"
                );
                assert!(name_rect.top() >= language_rect.bottom());
                assert!(location_rect.top() >= name_rect.bottom());
                assert!(cancel_rect.right() < create_rect.left());
                assert!(create_rect.top() >= location_rect.bottom());
                let window_rect = harness
                    .ctx
                    .memory(|memory| memory.area_rect(egui::Id::unique("wasm-mission")))
                    .unwrap();
                assert!(
                    create_rect.bottom() <= window_rect.bottom() - 10.,
                    "footer clipped: {create_rect:?} / {window_rect:?}"
                );
                for rect in [
                    language_rect,
                    name_rect,
                    location_rect,
                    create_rect,
                    cancel_rect,
                ] {
                    assert!(
                        rect.left() >= 0. && rect.right() <= size[0],
                        "overflow: {rect:?} at {size:?}"
                    );
                }
                #[cfg(feature = "ui-test-video")]
                {
                    let output = Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../target/extension-create-form");
                    std::fs::create_dir_all(&output).unwrap();
                    harness
                        .render()
                        .unwrap()
                        .save(output.join(format!("{language:?}-{}-{selected}.png", size[0])))
                        .unwrap();
                }
            }
        }
    }
}
