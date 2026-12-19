use super::*;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

#[test]
fn bot_controls_validate_without_a_map_and_can_return_to_native_ai() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("bot.wasm");
    std::fs::write(&file, b"\0asm\x01\0\0\0").unwrap();
    let mut editor = Editor::new(egui::Context::default(), root.path().to_owned()).unwrap();
    editor.play_options.ai_bot = file.display().to_string();
    let mut harness = egui_kittest::Harness::<(WasmMissionUi, Editor)>::builder()
        .with_context_setup(crate::ui_theme::install)
        .with_size([850., 1000.])
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, (panel, editor)| panel.show(ui.ctx(), editor, None),
            (
                WasmMissionUi {
                    open: true,
                    ..Default::default()
                },
                editor,
            ),
        );
    harness.run();
    harness.get_by_label("AI extension");
    harness.get_by_label("rules.wasm");
    harness.get_by_label("ui.wasm");
    assert!(harness.query_by_label("Playtest AI extension").is_none());
    assert!(harness.query_by_label("Map extension").is_none());
    assert!(harness.state().1.document().is_none());
    let imports: Vec<_> = harness.get_all_by_label("Import…").collect();
    assert_eq!(imports.len(), 3);
    assert!(
        imports[..2]
            .iter()
            .all(|node| node.accesskit_node().is_disabled())
    );
    assert!(!imports[2].accesskit_node().is_disabled());
    harness.get_by_label("Validate AI module").click();
    harness.run_steps(1);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while harness.state().0.bot_check.worker.is_some() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(2));
        harness.run_steps(1);
    }
    assert!(harness.state().0.bot_check.worker.is_none());
    harness.run();
    harness.get_by_label(
        "AI module validated; the file will be checked again when starting a playtest.",
    );
    harness.get_by_label("Remove").click();
    harness.run();
    assert!(harness.state().1.play_options.ai_bot.is_empty());
    assert!(harness.query_by_label("Use native AI").is_none());
    assert!(
        harness
            .get_by_label("Validate AI module")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        harness
            .query_by_label(
                "AI module validated; the file will be checked again when starting a playtest."
            )
            .is_none()
    );
    assert!(harness.state().1.document().is_none());
}

#[test]
fn invalid_bot_is_reported_and_a_stale_result_cannot_validate_another_path() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("bad.wasm");
    std::fs::write(&file, b"not wasm").unwrap();
    let ctx = egui::Context::default();
    let mut check = BotCheck::default();
    let path = file.display().to_string();
    check.begin(&ctx, path.clone());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while check.worker.is_some() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(2));
        check.poll(&ctx, &path);
    }
    assert!(check.worker.is_none());
    assert!(!check.message.is_empty());
    assert!(!check.message.contains("AI module validated"));
    let (send, receive) = mpsc::channel();
    check.worker = Some(receive);
    send.send(BotResult {
        path,
        generation: check.generation,
        digest: None,
        bytes: None,
        result: Ok(()),
    })
    .unwrap();
    check.poll(&ctx, "different.wasm");
    assert!(check.message.is_empty());
}

#[test]
fn ai_shares_the_module_list_and_removal_preserves_embedded_modules() {
    use crate::i18n::Language;
    for language in [Language::Chinese, Language::English] {
        let _language = crate::i18n::enter(language);
        for size in [[800., 600.], [380., 520.]] {
            let root = tempfile::tempdir().unwrap();
            let file = root
                .path()
                .join("an-external-ai-module-with-a-long-filename.wasm");
            let module = b"\0asm\x01\0\0\0";
            std::fs::write(&file, module).unwrap();
            let (mut editor, _, editor_root) = crate::test_support::editor();
            let scene = crate::test_support::terrain_scene();
            editor.attach(&scene);
            editor.play_options.ai_bot = file.display().to_string();
            for kind in [ModuleKind::Rules, ModuleKind::Ui] {
                wasm_mission::apply_kind(
                    kind,
                    editor.document_mut_for_test().unwrap(),
                    Some(module),
                )
                .unwrap();
            }
            let before = editor.document().unwrap().snapshot().bytes().unwrap();
            let mut harness = egui_kittest::Harness::<(WasmMissionUi, Editor)>::builder()
                .with_context_setup(crate::ui_theme::install)
                .with_context_setup(|ctx| {
                    ctx.add_font_provider(Arc::new(
                        egui_system_font_provider::SystemFontProvider::new(),
                    ));
                })
                .with_size(size)
                .with_accessibility_check(false)
                .build_ui_state(
                    |ui, (panel, editor)| panel.show(ui.ctx(), editor, Some(&scene)),
                    (
                        WasmMissionUi {
                            open: true,
                            ..Default::default()
                        },
                        editor,
                    ),
                );
            harness.run();
            let rules = harness.get_by_label("rules.wasm").rect();
            let ui_module = harness.get_by_label("ui.wasm").rect();
            let ai = harness.get_by_label(tr!(scripting.ai_extension)).rect();
            assert!(rules.top() < ui_module.top() && ui_module.top() < ai.top());
            assert!(
                (rules.left() - ai.left()).abs() < 1.,
                "all modules share one list"
            );
            let imports: Vec<_> = harness.get_all_by_label(tr!(scripting.import)).collect();
            assert_eq!(imports.len(), 3);
            assert!(
                imports
                    .iter()
                    .all(|node| !node.accesskit_node().is_disabled())
            );
            assert_eq!(harness.get_all_by_label(tr!(scripting.export)).count(), 2);
            let removes: Vec<_> = harness.get_all_by_label(tr!(common.remove)).collect();
            assert_eq!(removes.len(), 3);
            let ai_remove = removes[2].rect();
            let window = harness
                .ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("wasm-mission")))
                .unwrap();
            assert!(
                ai_remove.bottom() <= window.bottom(),
                "AI actions must stay visible"
            );
            assert!(ai_remove.right() <= size[0], "AI actions must not overflow");
            #[cfg(feature = "ui-test-video")]
            {
                let output = Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target/extension-module-list");
                std::fs::create_dir_all(&output).unwrap();
                harness
                    .render()
                    .unwrap()
                    .save(output.join(format!("{language:?}-{}.png", size[0])))
                    .unwrap();
            }
            harness
                .get_all_by_label(tr!(common.remove))
                .nth(2)
                .unwrap()
                .click();
            harness.run();
            assert!(harness.state().1.play_options.ai_bot.is_empty());
            let removed_label = match language {
                Language::Chinese => "使用原生 AI",
                Language::English => "Use native AI",
            };
            assert!(harness.query_by_label(removed_label).is_none());
            assert!(harness.state().0.worker.is_none());
            assert_eq!(
                harness
                    .state()
                    .1
                    .document()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                before
            );
            assert_eq!(std::fs::read(&file).unwrap(), module);
            assert_eq!(harness.get_all_by_label(tr!(common.remove)).count(), 2);
            drop(harness);
            std::fs::remove_dir_all(editor_root).unwrap();
        }
    }
}

#[test]
fn a_to_b_to_a_does_not_publish_an_old_validation() {
    let ctx = egui::Context::default();
    let mut check = BotCheck::default();
    let mut path = "a.wasm".to_owned();
    check.sync(&path);
    let old_generation = check.generation;
    let (send, receive) = mpsc::channel();
    check.worker = Some(receive);
    check.select(&mut path, "b.wasm".into());
    check.select(&mut path, "a.wasm".into());
    send.send(BotResult {
        path: path.clone(),
        generation: old_generation,
        digest: Some("old".into()),
        bytes: Some(8),
        result: Ok(()),
    })
    .unwrap();
    check.poll(&ctx, &path);
    assert!(check.worker.is_none());
    assert_eq!(check.status, "unchecked");
    assert!(check.digest.is_none());
    assert!(check.bytes.is_none());
    assert!(check.message.is_empty());
}
