use super::*;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
#[cfg(feature = "ui-test-video")]
use std::path::Path;
use std::path::PathBuf;

type WorkspaceHarness = egui_kittest::Harness<'static, Workspace>;

struct Workspace {
    form: MapSettingsUi,
    editor: Editor,
    scene: MapScene,
    root: PathBuf,
}

fn workspace(template: bool) -> WorkspaceHarness {
    let (mut editor, _, root) = crate::editing::tests::editor();
    let scene = crate::editing::tests::terrain_scene();
    editor.attach(&scene);
    if template {
        // A real layout, including all five supported flow children. Unknown
        // fields and obsolete Value entries must survive unrelated UI edits.
        let sections: &[(&str, &[(&str, &str)])] = &[
            ("VeraUI", &[("Parts", "Card,Summary,Metrics")]),
            (
                "VeraUI.Card",
                &[
                    ("Type", "Button"),
                    ("Label", "部署增援"),
                    ("Hold", "TopLeft"),
                    ("X", "80"),
                    ("Y", "64"),
                    ("Width", "160"),
                    ("Height", "64"),
                    ("FutureField", "keep"),
                    ("Color", "9,8,7"),
                ],
            ),
            (
                "VeraUI.Summary",
                &[
                    ("Type", "Text"),
                    ("Label", "任务目标：守住基地"),
                    ("X", "80"),
                    ("Y", "160"),
                    ("Width", "250"),
                    ("Height", "24"),
                ],
            ),
            (
                "VeraUI.Metrics",
                &[
                    ("Type", "Row"),
                    ("X", "80"),
                    ("Y", "220"),
                    ("Width", "520"),
                    ("Gap", "12"),
                    ("Parts", "Badge,Progress,Entries,QuickAction,Counter"),
                ],
            ),
            (
                "VeraUI.Badge",
                &[
                    ("Type", "Image"),
                    ("Art", "UI_BADGE.SHP"),
                    ("Width", "48"),
                    ("Height", "48"),
                ],
            ),
            (
                "VeraUI.Progress",
                &[
                    ("Type", "Bar"),
                    ("Width", "120"),
                    ("Height", "16"),
                    ("Value", "LegacyFill"),
                ],
            ),
            (
                "VeraUI.Entries",
                &[
                    ("Type", "List"),
                    ("Width", "160"),
                    ("Height", "72"),
                    ("Value", "LegacyItems"),
                ],
            ),
            (
                "VeraUI.QuickAction",
                &[
                    ("Type", "Button"),
                    ("Label", "增援"),
                    ("Width", "110"),
                    ("Height", "24"),
                ],
            ),
            (
                "VeraUI.Counter",
                &[
                    ("Type", "Text"),
                    ("Value", "Power"),
                    ("Width", "100"),
                    ("Height", "24"),
                ],
            ),
        ];
        let doc = editor.doc.as_mut().unwrap();
        for &(section, fields) in sections {
            for &(key, value) in fields {
                doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
                    .unwrap();
            }
        }
    }
    // Start from a saved baseline, rather than hiding fixture edits in the
    // history whose transaction boundaries these tests are checking.
    let bytes = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    let map = ra2_map_io::editor_io::validate(&bytes).unwrap();
    let base = ra2_map_document::document::Baseline::parse(bytes.into(), &map).unwrap();
    editor.doc = Some(MapDocument::new(base));
    let mut form = MapSettingsUi::default();
    form.enter_layout_workspace(editor.doc.as_ref().unwrap());
    form.ui_layout.as_ref().unwrap().validate().unwrap();

    egui_kittest::Harness::<Workspace>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
            ctx.data_mut(|data| {
                data.insert_temp(egui::Id::unique("map-interface-preview-snap"), false);
            });
        })
        .with_accessibility_check(false)
        // Filtering changes panel/scrollbar layout over several animation frames.
        .with_max_steps(16)
        .with_size([1280., 800.])
        .build_ui_state(
            |ui, state| {
                let Workspace {
                    form,
                    editor,
                    scene,
                    ..
                } = state;
                // Match the application: inspector before canvas, actual panel
                // frames, and no columns pretending to be docking panels.
                egui::Panel::top("workspace-test-actions")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 6)))
                    .show(ui, |ui| form.show_layout_toolbar(ui, editor));
                egui::Panel::left("workspace-test-hierarchy")
                    .default_size(260.)
                    .min_size(210.)
                    .max_size(320.)
                    .resizable(true)
                    .frame(crate::ui_theme::panel_frame())
                    .show(ui, |ui| form.show_layout_components(ui));
                egui::Panel::right("workspace-test-inspector")
                    .default_size(300.)
                    .min_size(220.)
                    .max_size(350.)
                    .resizable(true)
                    .frame(crate::ui_theme::panel_frame())
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("map-interface-properties-scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                form.show_layout_properties(ui, Some(&scene.mission_resources))
                            });
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(crate::ui_theme::BACKGROUND))
                    .show(ui, |ui| {
                        let ctx = ui.ctx().clone();
                        form.show_layout_workspace(ui, &ctx, editor, scene);
                    });
            },
            Workspace {
                form,
                editor,
                scene,
                root,
            },
        )
}

fn doc(harness: &WorkspaceHarness) -> &MapDocument {
    harness.state().editor.doc.as_ref().unwrap()
}

fn bytes(harness: &WorkspaceHarness) -> Vec<u8> {
    doc(harness).snapshot().bytes().unwrap()
}

fn finish(harness: WorkspaceHarness) {
    let state = harness.into_state();
    let root = state.root.clone();
    drop(state);
    std::fs::remove_dir_all(root).unwrap();
}

fn select(harness: &mut WorkspaceHarness, name: &str) {
    harness.get_by_label(&format!("选择组件 {name}")).click();
    harness.run();
}

fn toolbar(harness: &mut WorkspaceHarness, name: &str) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, name)
        .click();
    harness.run();
}

fn replace_input(harness: &mut WorkspaceHarness, label: &str, value: &str) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, label)
        .focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, label)
        .type_text(value);
    harness.run();
    assert!(harness.ctx.text_edit_focused());
}

fn blur(harness: &mut WorkspaceHarness) {
    harness.get_by_label("地图界面编辑").click();
    harness.run();
    assert!(!harness.ctx.text_edit_focused());
}

fn draft_number(harness: &WorkspaceHarness, key: &str) -> i32 {
    harness.state().form.ui_layout.as_ref().unwrap().parts[0]
        .fields
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .unwrap()
        .1
        .parse()
        .unwrap()
}

fn pointer(harness: &mut WorkspaceHarness, pos: egui::Pos2, pressed: bool) {
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
}

fn response_rect(harness: &WorkspaceHarness, id: egui::Id) -> egui::Rect {
    let rect = harness
        .ctx
        .read_response(id)
        .expect("canvas response must exist")
        .rect;
    assert!(
        rect.is_positive(),
        "canvas target must not be clipped: {rect:?}"
    );
    rect
}

fn assert_unknown_fields(doc: &MapDocument) {
    assert_eq!(doc.ini_text("VeraUI.Card", "FutureField"), "keep");
    assert_eq!(doc.ini_text("VeraUI.Card", "Color"), "9,8,7");
    assert_eq!(doc.ini_text("VeraUI.Progress", "Value"), "LegacyFill");
    assert_eq!(doc.ini_text("VeraUI.Entries", "Value"), "LegacyItems");
}

#[test]
fn creation_auto_commits_without_apply_and_native_history_restores_selection() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(false);
    harness.run();
    let before = bytes(&harness);
    assert_eq!(doc(&harness).undo_name(), None);
    for label in ["应用", "应用更改", "应用并返回"] {
        assert!(
            harness.query_by_label(label).is_none(),
            "unexpected Apply control: {label}"
        );
    }
    harness.get_by_label("添加组件").click();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "文本")
        .click();
    harness.run();
    assert_eq!(doc(&harness).ini_text("VeraUI", "Parts"), "Part1");
    assert_eq!(doc(&harness).ini_text("VeraUI.Part1", "Type"), "Text");
    assert_eq!(doc(&harness).undo_name(), Some("地图界面布局"));
    assert!(doc(&harness).dirty());
    assert_eq!(
        harness.state().form.ui_layout,
        harness.state().form.original_ui_layout
    );
    let after = bytes(&harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    assert!(!doc(&harness).dirty());
    // Undo removed the selected last item: another frame must not index it.
    harness.run();
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), after);
    select(&mut harness, "Part1");
    harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "组件名称");
    finish(harness);
}

#[test]
fn adding_to_selected_containers_preserves_roots_and_native_history() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    for (label, kind) in [("行容器", "Row"), ("列容器", "Column")] {
        let mut harness = workspace(true);
        harness.run();
        // Selecting a leaf still creates at the root, including new containers.
        select(&mut harness, "Summary");
        harness.get_by_label("添加组件").click();
        harness.run();
        toolbar(&mut harness, label);
        assert_eq!(doc(&harness).ini_text("VeraUI.Part1", "Type"), kind);
        assert_eq!(
            doc(&harness).ini_text("VeraUI", "Parts"),
            "Card,Summary,Metrics,Part1"
        );
        select(&mut harness, "Part1");
        harness.get_by_label("折叠组件 Part1").click();
        harness.run();
        let before = bytes(&harness);
        harness.get_by_label("添加组件").click();
        harness.run();
        // Containers cannot be nested; only one set of leaf choices is offered.
        assert!(harness.query_by_label("行容器").is_none());
        assert!(harness.query_by_label("列容器").is_none());
        toolbar(&mut harness, "文本");
        assert_eq!(
            doc(&harness).ini_text("VeraUI", "Parts"),
            "Card,Summary,Metrics,Part1"
        );
        assert_eq!(doc(&harness).ini_text("VeraUI.Part1", "Parts"), "Part2");
        assert_eq!(doc(&harness).ini_text("VeraUI.Part2", "Type"), "Text");
        let draft = harness.state().form.ui_layout.as_ref().unwrap();
        let child = harness
            .ctx
            .data(|data| data.get_temp::<usize>(egui::Id::unique("map-interface-selected-part")))
            .expect("new child is selected");
        assert_eq!(draft.parts[child].name, "Part2");
        assert_eq!(draft.parts[child].parent.as_deref(), Some("Part1"));
        harness.get_by_label("折叠组件 Part1");
        harness.get_by_label("选择组件 Part2");
        assert_unknown_fields(doc(&harness));
        let after = bytes(&harness);
        toolbar(&mut harness, "撤销");
        assert_eq!(bytes(&harness), before);
        toolbar(&mut harness, "重做");
        assert_eq!(bytes(&harness), after);
        // Existing containers append children without disturbing their siblings.
        select(&mut harness, "Metrics");
        let selected = harness
            .ctx
            .data(|data| data.get_temp::<usize>(egui::Id::unique("map-interface-selected-part")))
            .unwrap();
        assert_eq!(
            harness.state().form.ui_layout.as_ref().unwrap().parts[selected].name,
            "Metrics"
        );
        harness.get_by_label("添加组件").click();
        harness.run();
        toolbar(&mut harness, "按钮");
        assert_eq!(
            doc(&harness).ini_text("VeraUI.Metrics", "Parts"),
            "Badge,Progress,Entries,QuickAction,Counter,Part3"
        );
        assert_eq!(
            doc(&harness).ini_text("VeraUI", "Parts"),
            "Card,Summary,Metrics,Part1"
        );
        assert_eq!(doc(&harness).ini_text("VeraUI.Part3", "Type"), "Button");
        toolbar(&mut harness, "撤销");
        assert_eq!(bytes(&harness), after);
        finish(harness);
    }
}

#[test]
fn inspector_focus_and_invalid_names_stay_in_draft_then_renames_use_native_history() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    replace_input(&mut harness, "组件名称", "bad name");
    assert_eq!(bytes(&harness), before);
    blur(&mut harness);
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    assert!(!harness.state().form.message.is_empty());

    replace_input(&mut harness, "组件名称", "Renamed");
    assert_eq!(bytes(&harness), before);
    blur(&mut harness);
    assert_eq!(
        doc(&harness).ini_text("VeraUI", "Parts"),
        "Renamed,Summary,Metrics"
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Type"), "");
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Renamed", "FutureField"),
        "keep"
    );
    let first = bytes(&harness);
    replace_input(&mut harness, "组件名称", "Final");
    assert_eq!(bytes(&harness), first);
    blur(&mut harness);
    assert_eq!(
        doc(&harness).ini_text("VeraUI", "Parts"),
        "Final,Summary,Metrics"
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Renamed", "Type"), "");
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Final", "FutureField"),
        "keep"
    );
    assert_eq!(
        harness.state().form.ui_layout.as_ref().unwrap().parts[0]
            .source_name
            .as_deref(),
        Some("Final")
    );
    let final_bytes = bytes(&harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), first);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    toolbar(&mut harness, "重做");
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), final_bytes);
    finish(harness);
}

#[test]
fn real_canvas_drag_auto_commits_once_on_release_and_keyboard_history_round_trips() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    let state = doc(&harness).state_id;
    let start = response_rect(
        &harness,
        egui::Id::unique(("map-interface-preview-part", 0usize)),
    )
    .center();
    let scale = harness
        .ctx
        .data(|data| data.get_temp::<f32>(egui::Id::unique("map-interface-canvas-scale")))
        .unwrap();
    assert!(scale > 0.0);
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    pointer(&mut harness, start, true);
    let delta = egui::vec2(56., 28.);
    for movement in [egui::vec2(24., 12.), delta, delta] {
        harness.event(egui::Event::PointerMoved(start + movement));
        harness.step();
        assert_eq!(
            draft_number(&harness, "X"),
            (80. + movement.x / scale).round() as i32
        );
        assert_eq!(
            draft_number(&harness, "Y"),
            (64. + movement.y / scale).round() as i32
        );
        assert_eq!(
            bytes(&harness),
            before,
            "pointer-down edits must remain a draft"
        );
        assert_eq!(doc(&harness).state_id, state);
        assert_eq!(doc(&harness).undo_name(), None);
    }
    pointer(&mut harness, start + delta, false);
    harness.run();
    let after = bytes(&harness);
    assert_ne!(after, before);
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "X"),
        draft_number(&harness, "X").to_string()
    );
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Y"),
        draft_number(&harness, "Y").to_string()
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Width"), "160");
    assert_unknown_fields(doc(&harness));
    let committed_state = doc(&harness).state_id;
    harness.run();
    harness.run();
    assert_eq!(doc(&harness).state_id, committed_state);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(bytes(&harness), before);
    assert_eq!(
        doc(&harness).undo_name(),
        None,
        "one drag must be one native transaction"
    );
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Y);
    harness.run();
    assert_eq!(bytes(&harness), after);
    finish(harness);
}

#[test]
fn real_resize_handle_auto_commits_once_and_toolbar_history_restores_geometry() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    let state = doc(&harness).state_id;
    let start = response_rect(
        &harness,
        egui::Id::unique(("map-interface-preview-resize", 0usize, 4usize)),
    )
    .center();
    let scale = harness
        .ctx
        .data(|data| data.get_temp::<f32>(egui::Id::unique("map-interface-canvas-scale")))
        .unwrap();
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    pointer(&mut harness, start, true);
    let delta = egui::vec2(48., 24.);
    for movement in [egui::vec2(20., 10.), delta, delta] {
        harness.event(egui::Event::PointerMoved(start + movement));
        harness.step();
        assert!(
            (draft_number(&harness, "Width") as f32 - (160. + movement.x / scale)).abs() <= 1.0
        );
        assert!(
            (draft_number(&harness, "Height") as f32 - (64. + movement.y / scale)).abs() <= 1.0
        );
        assert_eq!(draft_number(&harness, "X"), 80);
        assert_eq!(draft_number(&harness, "Y"), 64);
        assert_eq!(bytes(&harness), before);
        assert_eq!(doc(&harness).state_id, state);
    }
    pointer(&mut harness, start + delta, false);
    harness.run();
    let after = bytes(&harness);
    assert_ne!(after, before);
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Width"),
        draft_number(&harness, "Width").to_string()
    );
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Height"),
        draft_number(&harness, "Height").to_string()
    );
    assert_unknown_fields(doc(&harness));
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(
        doc(&harness).undo_name(),
        None,
        "one resize must be one native transaction"
    );
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), after);
    finish(harness);
}

#[test]
fn focused_save_flushes_to_document_and_disk_with_multicomponent_workspace_captures() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    assert_eq!(
        harness.state().form.ui_layout.as_ref().unwrap().parts.len(),
        8
    );
    let before = bytes(&harness);
    for (size, filename) in [
        ([1280., 800.], "workspace-template-1280x800.png"),
        ([900., 600.], "workspace-template-900x600.png"),
    ] {
        harness.set_size(size.into());
        harness.run();
        for label in [
            "组件层级",
            "属性",
            "保存地图",
            "选择组件 Card",
            "选择组件 Metrics",
        ] {
            assert!(
                harness.query_by_label(label).is_some(),
                "missing {label} at {size:?}"
            );
        }
        let canvas = response_rect(
            &harness,
            egui::Id::unique(("map-interface-preview-part", 0usize)),
        );
        let name = harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "组件名称")
            .rect();
        let search = harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "搜索组件")
            .rect();
        assert!(
            search.right() < canvas.left(),
            "tree must remain left of canvas at {size:?}"
        );
        assert!(
            canvas.right() < name.left(),
            "inspector must remain right of canvas at {size:?}"
        );
        assert!(
            name.right() <= size[0] && name.width() > 100.,
            "inspector field clipped at {size:?}"
        );
        #[cfg(feature = "ui-test-video")]
        {
            let output =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
            std::fs::create_dir_all(&output).unwrap();
            harness
                .render()
                .unwrap()
                .save(output.join(filename))
                .unwrap();
        }
        #[cfg(not(feature = "ui-test-video"))]
        let _ = filename;
        assert_eq!(
            bytes(&harness),
            before,
            "window resizing must not edit the document"
        );
    }
    harness.set_size([1280., 800.].into());
    harness.run();
    replace_input(&mut harness, "按钮文字", "部署增援：准备就绪");
    assert_eq!(bytes(&harness), before);
    assert_eq!(harness.state().editor.save_requested, None);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert_eq!(
        harness.state_mut().editor.save_requested.take(),
        Some(false)
    );
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Label"),
        "部署增援：准备就绪"
    );
    assert_eq!(
        harness.state().form.ui_layout,
        harness.state().form.original_ui_layout
    );
    assert_unknown_fields(doc(&harness));
    let saved_bytes = bytes(&harness);
    let path = harness.state().root.join("workspace-template.map");
    let ctx = harness.ctx.clone();
    // This fixture has no installed game resources for the preview publisher.
    // Exercise the real snapshot validator and background disk writer directly.
    harness
        .state()
        .editor
        .io
        .send(ra2_map_io::editor_io::Job::Save {
            directory: None,
            source: None,
            snapshot: doc(&harness).snapshot(),
            path: path.clone(),
            expected: ra2_map_io::editor_io::Expected::Exact(None),
        })
        .unwrap();
    harness.state_mut().editor.saving = true;
    assert!(harness.state().editor.saving);
    let deadline = Instant::now() + Duration::from_secs(10);
    while harness.state().editor.saving {
        harness.state_mut().editor.poll(&ctx);
        assert!(
            Instant::now() < deadline,
            "save timed out: {}",
            harness.state().editor.status
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        harness.state().editor.saved,
        "save failed: {}",
        harness.state().editor.status
    );
    let disk = std::fs::read(&path).unwrap();
    assert_eq!(disk, saved_bytes);
    let map = ra2_map_io::editor_io::validate(&disk).unwrap();
    let reopened =
        MapDocument::new(ra2_map_document::document::Baseline::parse(disk.into(), &map).unwrap());
    assert_eq!(
        reopened.ini_text("VeraUI.Card", "Label"),
        "部署增援：准备就绪"
    );
    assert_eq!(
        reopened.ini_text("VeraUI.Metrics", "Parts"),
        "Badge,Progress,Entries,QuickAction,Counter"
    );
    assert_unknown_fields(&reopened);
    assert!(!doc(&harness).dirty());
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert!(
        doc(&harness).dirty(),
        "undo must move away from the saved native state"
    );
    assert_eq!(std::fs::read(&path).unwrap(), saved_bytes);
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), saved_bytes);
    assert!(!doc(&harness).dirty());
    finish(harness);
}

#[test]
fn field_completion_and_subsequent_drag_are_separate_and_shift_z_redoes() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    replace_input(&mut harness, "按钮文字", "新的按钮文字");
    let start = response_rect(
        &harness,
        egui::Id::unique(("map-interface-preview-part", 0usize)),
    )
    .center();
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    pointer(&mut harness, start, true);
    let text_only = bytes(&harness);
    assert!(
        text_only != before,
        "the finished text edit must commit before moving"
    );
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Label"),
        "新的按钮文字"
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "X"), "80");
    for delta in [egui::vec2(16., 8.), egui::vec2(32., 16.)] {
        harness.event(egui::Event::PointerMoved(start + delta));
        harness.step();
        assert_eq!(bytes(&harness), text_only);
    }
    pointer(&mut harness, start + egui::vec2(32., 16.), false);
    harness.run();
    let moved = bytes(&harness);
    assert_ne!(moved, text_only);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), text_only);
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::Z,
    );
    harness.run();
    assert_eq!(bytes(&harness), moved, "Ctrl+Shift+Z must redo, not undo");
    toolbar(&mut harness, "撤销");
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    finish(harness);
}

#[test]
fn final_text_and_save_in_one_frame_keeps_the_final_input() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    replace_input(&mut harness, "按钮文字", "部署");
    harness.event(egui::Event::Text("：已就绪".into()));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Label"),
        "部署：已就绪"
    );
    assert_eq!(harness.state().editor.save_requested, Some(false));
    finish(harness);
}

#[test]
fn keyboard_history_does_not_interrupt_a_pointer_gesture() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    let start = response_rect(
        &harness,
        egui::Id::unique(("map-interface-preview-part", 0usize)),
    )
    .center();
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    pointer(&mut harness, start, true);
    harness.event(egui::Event::PointerMoved(start + egui::vec2(20., 10.)));
    harness.step();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.step();
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    harness.key_press(egui::Key::Escape);
    harness.step();
    assert!(harness.state().form.layout_workspace_active());
    harness.event(egui::Event::PointerMoved(start + egui::vec2(40., 20.)));
    pointer(&mut harness, start + egui::vec2(40., 20.), false);
    harness.run();
    assert_ne!(bytes(&harness), before);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    finish(harness);
}

#[test]
fn pending_edits_disable_redo_without_committing_over_the_redo_stack() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    replace_input(&mut harness, "按钮文字", "第一次修改");
    blur(&mut harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert!(doc(&harness).redo_name().is_some());
    replace_input(&mut harness, "按钮文字", "尚在输入");
    assert!(harness.get_by_label("重做").accesskit_node().is_disabled());
    harness.state_mut().form.layout_command = Some(LayoutCommand::Redo);
    harness.step();
    assert_eq!(bytes(&harness), before);
    assert!(doc(&harness).redo_name().is_some());
    finish(harness);
}

fn tree_rect(harness: &WorkspaceHarness, name: &str) -> egui::Rect {
    harness.get_by_label(&format!("选择组件 {name}")).rect()
}

fn drag_tree(harness: &mut WorkspaceHarness, name: &str, target: egui::Pos2) {
    let before = bytes(harness);
    let start = tree_rect(harness, name).center();
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    pointer(harness, start, true);
    for pos in [start + egui::vec2(10., 0.), target, target] {
        harness.event(egui::Event::PointerMoved(pos));
        harness.step();
        assert_eq!(
            bytes(harness),
            before,
            "tree drags must commit only on release"
        );
    }
    pointer(harness, target, false);
    harness.run();
}

#[test]
fn tree_drag_reorders_roots_and_whole_subtrees_in_one_native_transaction() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    // Reordering is on the tree itself, not a pair of footer buttons.
    assert!(harness.query_by_label("上移组件").is_none());
    assert!(harness.query_by_label("下移组件").is_none());
    let before = bytes(&harness);
    let card = tree_rect(&harness, "Card");
    drag_tree(
        &mut harness,
        "Metrics",
        egui::pos2(card.center().x, card.top() + 2.),
    );
    assert_eq!(
        doc(&harness).ini_text("VeraUI", "Parts"),
        "Metrics,Card,Summary"
    );
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Metrics", "Parts"),
        "Badge,Progress,Entries,QuickAction,Counter"
    );
    assert_unknown_fields(doc(&harness));
    let after = bytes(&harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), after);
    // Dropping immediately before the next sibling is a no-op.
    let state = doc(&harness).state_id;
    let summary = tree_rect(&harness, "Summary");
    drag_tree(
        &mut harness,
        "Card",
        egui::pos2(summary.center().x, summary.top() + 2.),
    );
    assert_eq!(doc(&harness).state_id, state);
    finish(harness);
}

#[test]
fn tree_drag_moves_into_container_reorders_children_and_detaches_to_root() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    let initial = bytes(&harness);
    // A collapsed container is also a drop target and expands while carrying.
    harness.get_by_label("折叠组件 Metrics").click();
    harness.run();
    let target = tree_rect(&harness, "Metrics").center();
    drag_tree(&mut harness, "Card", target);
    assert_eq!(doc(&harness).ini_text("VeraUI", "Parts"), "Summary,Metrics");
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Metrics", "Parts"),
        "Badge,Progress,Entries,QuickAction,Counter,Card"
    );
    let nested = bytes(&harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), initial);
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), nested);
    let badge = tree_rect(&harness, "Badge");
    drag_tree(
        &mut harness,
        "Card",
        egui::pos2(badge.center().x, badge.top() + 2.),
    );
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Metrics", "Parts"),
        "Card,Badge,Progress,Entries,QuickAction,Counter"
    );
    let blank = response_rect(&harness, egui::Id::unique("map-interface-tree-root-drop"));
    drag_tree(&mut harness, "Card", blank.center());
    assert_eq!(
        doc(&harness).ini_text("VeraUI", "Parts"),
        "Summary,Metrics,Card"
    );
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Metrics", "Parts"),
        "Badge,Progress,Entries,QuickAction,Counter"
    );
    assert_unknown_fields(doc(&harness));
    let saved = bytes(&harness);
    let map = ra2_map_io::editor_io::validate(&saved).unwrap();
    let baseline = ra2_map_document::document::Baseline::parse(saved.into(), &map).unwrap();
    let reloaded = MapDocument::new(baseline);
    let draft = crate::map_ui_layout::Draft::read(&reloaded);
    draft.validate().unwrap();
    assert_eq!(draft.roots, ["Summary", "Metrics", "Card"]);
    assert!(
        draft
            .parts
            .iter()
            .find(|part| part.name == "Card")
            .unwrap()
            .parent
            .is_none()
    );
    finish(harness);
}

#[test]
fn tree_drag_rejects_cycles_and_escape_or_outside_release_does_not_modify_map() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    let before = bytes(&harness);
    let child = tree_rect(&harness, "Badge");
    drag_tree(
        &mut harness,
        "Metrics",
        egui::pos2(child.center().x, child.top() + 2.),
    );
    assert_eq!(bytes(&harness), before);
    let outside = egui::pos2(600., 20.);
    drag_tree(&mut harness, "Card", outside);
    assert_eq!(bytes(&harness), before);
    let start = tree_rect(&harness, "Card").center();
    let target = tree_rect(&harness, "Metrics").center();
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    pointer(&mut harness, start, true);
    harness.event(egui::Event::PointerMoved(start + egui::vec2(12., 0.)));
    harness.step();
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.event(egui::Event::PointerMoved(target));
    harness.step();
    pointer(&mut harness, target, false);
    harness.run();
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    finish(harness);
}

#[test]
fn canvas_drag_then_anchor_switch_preserves_rect_and_native_history() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let id = egui::Id::unique(("map-interface-preview-part", 0usize));
    let start = response_rect(&harness, id).center();
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    pointer(&mut harness, start, true);
    harness.event(egui::Event::PointerMoved(start + egui::vec2(36., 23.)));
    harness.step();
    pointer(&mut harness, start + egui::vec2(36., 23.), false);
    harness.run();
    let rect = response_rect(&harness, id);
    for anchor in [
        "右下锚点",
        "中心锚点",
        "右侧锚点",
        "下方锚点",
        "上方锚点",
        "左下锚点",
        "左侧锚点",
        "右上锚点",
        "左上锚点",
    ] {
        let before = bytes(&harness);
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, anchor)
            .click();
        harness.run();
        assert!(
            (response_rect(&harness, id).min - rect.min).length() < 0.01,
            "jumped at {anchor}"
        );
        let after = bytes(&harness);
        let state = doc(&harness).state_id;
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, anchor)
            .click();
        harness.run();
        assert_eq!(
            doc(&harness).state_id,
            state,
            "same anchor must not create history"
        );
        toolbar(&mut harness, "撤销");
        assert_eq!(bytes(&harness), before);
        toolbar(&mut harness, "重做");
        assert_eq!(bytes(&harness), after);
    }
    harness.get_by_label("组件屏幕居中").click();
    harness.run();
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Hold"), "Middle");
    assert_eq!(draft_number(&harness, "X"), 0);
    assert_eq!(draft_number(&harness, "Y"), 0);
    assert_unknown_fields(doc(&harness));
    finish(harness);
}

#[test]
fn filtered_tree_drag_uses_real_sibling_order_including_hidden_nodes() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    replace_input(&mut harness, "搜索组件", "文本");
    assert!(harness.query_by_label("选择组件 Card").is_none());
    let summary = tree_rect(&harness, "Summary");
    // The exact gap between rows must accept drops too.
    drag_tree(
        &mut harness,
        "Counter",
        egui::pos2(summary.center().x, summary.top() - 2.),
    );
    assert_eq!(
        doc(&harness).ini_text("VeraUI", "Parts"),
        "Card,Counter,Summary,Metrics"
    );
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Metrics", "Parts"),
        "Badge,Progress,Entries,QuickAction"
    );
    assert_unknown_fields(doc(&harness));
    finish(harness);
}

#[test]
fn long_component_tree_scrolls_while_dragging_and_outside_release_is_harmless() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    {
        let draft = harness.state_mut().form.ui_layout.as_mut().unwrap();
        for n in 0..35 {
            let name = format!("Extra{n}");
            draft.roots.push(name.clone());
            draft.parts.push(crate::map_ui_layout::Part {
                name,
                fields: vec![
                    ("Type".into(), "Text".into()),
                    ("Label".into(), "item".into()),
                ],
                ..Default::default()
            });
        }
    }
    harness.run();
    let before = bytes(&harness);
    let original = tree_rect(&harness, "Card");
    let start = original.center();
    let bottom = harness.get_by_label("复制组件").rect().top() - 18.;
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    pointer(&mut harness, start, true);
    harness.event(egui::Event::PointerMoved(start + egui::vec2(10., 0.)));
    harness.step();
    harness.event(egui::Event::PointerMoved(egui::pos2(start.x, bottom)));
    for _ in 0..20 {
        harness.step();
    }
    let scrolled = response_rect(
        &harness,
        egui::Id::unique(("map-interface-tree-row", "card")),
    );
    assert!(
        scrolled.top() < original.top() - 50.,
        "tree did not autoscroll: {original:?}, {scrolled:?}"
    );
    assert_eq!(bytes(&harness), before);
    let outside = egui::pos2(600., 20.);
    harness.event(egui::Event::PointerMoved(outside));
    harness.step();
    pointer(&mut harness, outside, false);
    harness.run();
    assert_eq!(bytes(&harness), before);
    finish(harness);
}

fn art_choices(harness: &mut WorkspaceHarness, choices: Vec<(String, String)>) {
    let mut resources = ra2_map_assets::mission_resources::MissionResources::default();
    resources.choices.insert("UiArt".into(), choices);
    harness.state_mut().scene.mission_resources = std::sync::Arc::new(resources);
    harness.run();
}

fn open_art_picker(harness: &mut WorkspaceHarness) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "图像资源")
        .scroll_to_me();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "图像资源")
        .click();
    harness.run();
}

#[test]
fn art_picker_searches_full_resource_list_and_commits_one_undoable_edit() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    art_choices(
        &mut harness,
        (0..400)
            .map(|n| {
                (
                    format!("mod_button_{n:03}.shp"),
                    "H:/mod/RedOpenSource/expandmd99.mix".to_owned(),
                )
            })
            .collect(),
    );
    select(&mut harness, "Card");
    let before = bytes(&harness);
    open_art_picker(&mut harness);
    // Clicking the search field must keep the popup open.
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "搜索图像资源")
        .click();
    harness.run();
    replace_input(&mut harness, "搜索图像资源", "mod_button_399");
    assert_eq!(bytes(&harness), before, "browsing must not edit the map");
    assert!(
        harness
            .query_by_label("选择图像 mod_button_000.shp")
            .is_none()
    );
    harness.get_by_label("选择图像 mod_button_399.shp").click();
    harness.run();
    assert!(!harness.ctx.text_edit_focused());
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Art"),
        "mod_button_399.shp"
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Width"), "160");
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Height"), "64");
    assert_unknown_fields(doc(&harness));
    let after = bytes(&harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), after);
    finish(harness);
}

#[test]
fn art_picker_preserves_unknown_names_until_selected_and_supports_pcx() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    art_choices(
        &mut harness,
        vec![
            ("badge.pcx".into(), "custom-ui.mix".into()),
            ("ui_badge.shp".into(), "base.mix".into()),
        ],
    );
    select(&mut harness, "Badge");
    let before = bytes(&harness);
    open_art_picker(&mut harness);
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(bytes(&harness), before);
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Badge", "Art"),
        "UI_BADGE.SHP"
    );
    open_art_picker(&mut harness);
    harness.get_by_label("选择图像 ui_badge.shp").click();
    harness.run();
    assert_eq!(
        bytes(&harness),
        before,
        "case-only selection must not create history"
    );
    assert_eq!(doc(&harness).undo_name(), None);
    open_art_picker(&mut harness);
    replace_input(&mut harness, "搜索图像资源", "custom-ui");
    harness.get_by_label("选择图像 badge.pcx").click();
    harness.run();
    assert_eq!(doc(&harness).ini_text("VeraUI.Badge", "Art"), "badge.pcx");
    let after = bytes(&harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), after);
    finish(harness);
}

#[test]
fn art_picker_allows_custom_names_and_clearing_button_art_without_resources() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    art_choices(&mut harness, vec![]);
    select(&mut harness, "Card");
    let before = bytes(&harness);
    open_art_picker(&mut harness);
    assert!(harness.query_by_label("没有可选的图像资源").is_some());
    harness.get_by_label("手动输入…").click();
    harness.run();
    assert!(harness.ctx.text_edit_focused());
    replace_input(&mut harness, "图像文件名", "MY_CUSTOM.SHP");
    blur(&mut harness);
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Art"),
        "MY_CUSTOM.SHP"
    );
    open_art_picker(&mut harness);
    harness.get_by_label("清除图像").click();
    harness.run();
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Art"), "");
    assert_eq!(bytes(&harness), before);
    toolbar(&mut harness, "撤销");
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Art"),
        "MY_CUSTOM.SHP"
    );
    finish(harness);
}

#[test]
fn art_picker_popup_fits_narrow_workspace_and_shows_resource_names() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.set_size(egui::vec2(900., 600.));
    art_choices(
        &mut harness,
        vec![
            (
                "mod_reinforcements_button.shp".into(),
                "H:/mod/RedOpenSource/very-long-source-name-for-the-interface-resources.mix".into(),
            ),
            ("badge.pcx".into(), "custom-ui.mix".into()),
        ],
    );
    select(&mut harness, "Card");
    open_art_picker(&mut harness);
    let search = harness.get_by_label("搜索图像资源").rect();
    let row = harness
        .get_by_label("选择图像 mod_reinforcements_button.shp")
        .rect();
    assert!(search.left() >= 0. && search.right() <= 900., "{search:?}");
    assert!(row.left() >= 0. && row.right() <= 900., "{row:?}");
    assert!(row.bottom() <= 600., "{row:?}");
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
        std::fs::create_dir_all(&output).unwrap();
        harness
            .render()
            .unwrap()
            .save(output.join("art-picker-narrow.png"))
            .unwrap();
    }
    finish(harness);
}

fn ui_art_fixture() -> ra2_map_assets::test_support::Fixture {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let mut palette = vec![0u8; 768];
    for (index, color) in [
        [0, 0, 0],
        [14, 30, 48],
        [42, 52, 60],
        [56, 42, 18],
        [60, 60, 60],
    ]
    .iter()
    .enumerate()
    {
        palette[index * 3..index * 3 + 3].copy_from_slice(color);
    }
    std::fs::write(fixture.0.join("sidebar.pal"), palette).unwrap();
    let mut shp = Vec::new();
    for value in [0u16, 96, 40, 2] {
        shp.extend(value.to_le_bytes());
    }
    shp.resize(56, 0);
    for frame in 0..2 {
        let start = 8 + frame * 24;
        shp[start + 4..start + 6].copy_from_slice(&96u16.to_le_bytes());
        shp[start + 6..start + 8].copy_from_slice(&40u16.to_le_bytes());
        let offset = shp.len() as u32;
        shp[start + 20..start + 24].copy_from_slice(&offset.to_le_bytes());
        for y in 0..40 {
            for x in 0..96 {
                shp.push(if x == 0 || x == 95 || y == 0 || y == 39 {
                    2
                } else if (x > 43 && x < 52) || (y > 16 && y < 24 && x > 34 && x < 62) {
                    4
                } else if frame == 0 {
                    1
                } else {
                    3
                });
            }
        }
    }
    std::fs::write(fixture.0.join("command_button.shp"), shp).unwrap();
    for (name, color) in [
        ("faction_blue.pcx", [55u8, 130, 205]),
        ("faction_gold.pcx", [220, 165, 55]),
        ("faction_green.pcx", [65, 175, 125]),
        ("faction_red.pcx", [210, 85, 75]),
        ("faction_violet.pcx", [160, 100, 210]),
        ("faction_silver.pcx", [150, 170, 190]),
    ] {
        let mut rgb = Vec::new();
        for y in 0i32..96 {
            for x in 0i32..144 {
                let dx = x - 72;
                let dy = y - 48;
                rgb.extend(if dx.abs() + dy.abs() > 42 {
                    [255, 0, 255]
                } else if dx.abs() + dy.abs() > 36
                    || (dx.abs() < 5 && dy.abs() < 22)
                    || (dy.abs() < 5 && dx.abs() < 22)
                {
                    [235, 240, 245]
                } else {
                    color
                });
            }
        }
        let pcx = vera20k_core::assets::pcx_file::encode_direct_rgb(144, 96, &rgb).unwrap();
        std::fs::write(fixture.0.join(name), pcx).unwrap();
    }
    fixture
}

#[test]
fn art_picker_draws_real_shp_and_pcx_thumbnails_and_keeps_selection_undoable() {
    use ra2_map_assets::ui_art::ArtPreview;
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let fixture = ui_art_fixture();
    let install = fixture.install();
    let resources = install.mission_resources();
    let mut harness = workspace(true);
    // Wait for the actual decoder worker, then exercise the production browser
    // and texture upload using SHP/PCX bytes rather than injected UI textures.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    for (name, _) in &resources.choices["UiArt"] {
        loop {
            match resources.ui_art.request(name, &harness.ctx) {
                ArtPreview::Ready(_) => break,
                ArtPreview::Unavailable => panic!("preview failed: {name}"),
                ArtPreview::Pending => {
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
        }
    }
    harness.state_mut().scene.mission_resources = resources;
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    open_art_picker(&mut harness);
    for (size, filename) in [
        ([1280., 800.], "art-browser-1280.png"),
        ([900., 600.], "art-browser-900.png"),
    ] {
        harness.set_size(size.into());
        harness.run();
        let search = harness.get_by_label("搜索图像资源").rect();
        let close = harness.get_by_label("关闭素材选择").rect();
        let tile = harness.get_by_label("选择图像 command_button.shp").rect();
        assert!(
            search.width() >= 500. && search.left() > 0. && search.right() < size[0],
            "{size:?}: {search:?}"
        );
        assert!(close.top() >= 0. && close.bottom() < search.top());
        assert!(tile.width() >= 120. && tile.height() >= 130.);
        assert!(
            harness
                .query_by_label("图像预览 command_button.shp")
                .is_some()
        );
        assert!(
            harness
                .query_by_label("图像预览 faction_blue.pcx")
                .is_some()
        );
        assert_eq!(bytes(&harness), before);
        #[cfg(feature = "ui-test-video")]
        {
            let output =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
            std::fs::create_dir_all(&output).unwrap();
            harness
                .render()
                .unwrap()
                .save(output.join(filename))
                .unwrap();
        }
        #[cfg(not(feature = "ui-test-video"))]
        let _ = filename;
    }
    harness.get_by_label("选择图像 command_button.shp").click();
    harness.run();
    assert!(harness.query_by_label("搜索图像资源").is_none());
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Art"),
        "command_button.shp"
    );
    assert!(
        harness
            .query_by_label("图像预览 command_button.shp")
            .is_some()
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Width"), "160");
    assert_unknown_fields(doc(&harness));
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    finish(harness);
}

#[test]
fn canvas_loads_real_art_and_keeps_intrinsic_sizes_flow_and_anchors_consistent() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let fixture = ui_art_fixture();
    // Larger than the browser thumbnail: layout must use the original size.
    let rgb = [55u8, 130, 205].repeat(320 * 128);
    let pcx = vera20k_core::assets::pcx_file::encode_direct_rgb(320, 128, &rgb).unwrap();
    std::fs::write(fixture.0.join("large_logo.pcx"), pcx).unwrap();
    let install = fixture.install();
    let mut harness = workspace(false);
    {
        let state = harness.state_mut();
        let doc = state.editor.doc.as_mut().unwrap();
        let sections: &[(&str, &[(&str, &str)])] = &[
            ("VeraUI", &[("Parts", "Logo,Go,Metrics")]),
            (
                "VeraUI.Logo",
                &[
                    ("Type", "Image"),
                    ("Art", "LARGE_LOGO.PCX"),
                    ("X", "80"),
                    ("Y", "64"),
                ],
            ),
            (
                "VeraUI.Go",
                &[
                    ("Type", "Button"),
                    ("Art", "command_button.shp"),
                    ("Label", "部署"),
                    ("X", "440"),
                    ("Y", "64"),
                ],
            ),
            (
                "VeraUI.Metrics",
                &[
                    ("Type", "Row"),
                    ("Parts", "Badge,Start"),
                    ("Gap", "12"),
                    ("X", "80"),
                    ("Y", "240"),
                ],
            ),
            (
                "VeraUI.Badge",
                &[("Type", "Image"), ("Art", "faction_blue.pcx")],
            ),
            (
                "VeraUI.Start",
                &[
                    ("Type", "Button"),
                    ("Art", "command_button.shp"),
                    ("Label", "出发"),
                ],
            ),
        ];
        for (section, fields) in sections {
            for (key, value) in *fields {
                doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
                    .unwrap();
            }
        }
        let bytes = doc.snapshot().bytes().unwrap();
        let map = ra2_map_io::editor_io::validate(&bytes).unwrap();
        let base = ra2_map_document::document::Baseline::parse(bytes.into(), &map).unwrap();
        state.editor.doc = Some(MapDocument::new(base));
        state.form = MapSettingsUi::default();
        state
            .form
            .enter_layout_workspace(state.editor.doc.as_ref().unwrap());
        state.scene.mission_resources = install.mission_resources();
    }
    let before = bytes(&harness);
    // Do not open the picker or explicitly request any thumbnails: the canvas
    // must initiate decoding itself and redraw when the worker finishes.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        harness.run();
        let scale = harness
            .ctx
            .data(|data| data.get_temp::<f32>(egui::Id::unique("map-interface-canvas-scale")))
            .unwrap();
        let rect = response_rect(
            &harness,
            egui::Id::unique(("map-interface-preview-part", 0usize)),
        );
        let button = response_rect(
            &harness,
            egui::Id::unique(("map-interface-preview-part", 1usize)),
        );
        let badge = response_rect(
            &harness,
            egui::Id::unique(("map-interface-preview-part", 3usize)),
        );
        if (rect.width() / scale - 320.).abs() < 0.1
            && (button.width() / scale - 96.).abs() < 0.1
            && (badge.width() / scale - 144.).abs() < 0.1
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "canvas never resolved art sizes"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let scale = harness
        .ctx
        .data(|data| data.get_temp::<f32>(egui::Id::unique("map-interface-canvas-scale")))
        .unwrap();
    let rect_for = |h: &WorkspaceHarness, index: usize| {
        response_rect(h, egui::Id::unique(("map-interface-preview-part", index)))
    };
    for (index, size) in [
        (0, [320., 128.]),
        (1, [96., 40.]),
        (2, [252., 96.]),
        (3, [144., 96.]),
        (4, [96., 40.]),
    ] {
        let rect = rect_for(&harness, index);
        assert!(
            (rect.size() / scale - egui::Vec2::from(size)).length() < 0.1,
            "index {index}: {rect:?}"
        );
        if index != 2 {
            assert!(
                harness
                    .output()
                    .shapes
                    .iter()
                    .any(|shape| matches!(&shape.shape,
                        egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default()
                            && (mesh.calc_bounds().min - rect.min).length() < 0.1
                            && (mesh.calc_bounds().size() - rect.size()).length() < 0.1
                    )),
                "canvas image mesh missing for {index}"
            );
        }
    }
    assert!(
        (rect_for(&harness, 4).left() - rect_for(&harness, 3).right() - 12. * scale).abs() < 0.1
    );
    assert_eq!(
        bytes(&harness),
        before,
        "decoding must not write dimensions or history"
    );
    assert_eq!(doc(&harness).undo_name(), None);
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
        std::fs::create_dir_all(&output).unwrap();
        harness
            .render()
            .unwrap()
            .save(output.join("canvas-loaded-art.png"))
            .unwrap();
    }
    select(&mut harness, "Logo");
    let original = rect_for(&harness, 0);
    harness.get_by_label("右下锚点").click();
    harness.run();
    assert!((rect_for(&harness, 0).min - original.min).length() <= scale);
    assert_eq!(rect_for(&harness, 0).size(), original.size());
    assert!(doc(&harness).ini_text("VeraUI.Logo", "Width").is_empty());
    assert!(doc(&harness).ini_text("VeraUI.Logo", "Height").is_empty());
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    toolbar(&mut harness, "重做");
    assert!((rect_for(&harness, 0).min - original.min).length() <= scale);
    harness.get_by_label("预览").click();
    harness.run();
    assert!(
        harness
            .output()
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape,
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default()
                    && (mesh.calc_bounds().min - original.min).length() < 0.1
            )),
        "images must remain visible without edit adornments"
    );
    finish(harness);
}

#[test]
fn png_import_registers_map_resources_selects_art_and_preserves_native_history() {
    use crate::map_ui_layout::art_import;
    use ra2_map_assets::{assets::Install, map_resources::MapResources, ui_art::ArtPreview};
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    open_art_picker(&mut harness);
    assert!(
        harness
            .get_by_label("导入 PNG…")
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label("关闭素材选择").click();
    harness.run();
    let root = harness.state().root.clone();
    let map = root.join("mission.yrm");
    let before = bytes(&harness);
    std::fs::write(&map, &before).unwrap();
    harness.state_mut().editor.target = Some(map.clone());
    let source = root.join("透明图标.png");
    let mut rgba = Vec::new();
    for y in 0..40 {
        for x in 0..96 {
            rgba.extend(if x < 4 || y < 4 {
                [0, 0, 0, 0]
            } else {
                [55, 130, 205, 255]
            });
        }
    }
    image::save_buffer_with_format(
        &source,
        &rgba,
        96,
        40,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .unwrap();
    let original_png = std::fs::read(&source).unwrap();
    harness.run();
    open_art_picker(&mut harness);
    assert!(
        !harness
            .get_by_label("导入 PNG…")
            .accesskit_node()
            .is_disabled()
    );
    let button = harness.get_by_label("导入 PNG…").rect();
    assert!(button.left() >= 0. && button.right() <= 1280.);
    harness.get_by_label("关闭素材选择").click();
    harness.run();
    // Simulate the native file chooser result, through the same request boundary.
    let part = harness.state().form.ui_layout.as_ref().unwrap().parts[0].clone();
    assert!(art_import::queue(&harness.ctx, &part, source.clone()));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        harness.step();
        if !doc(&harness).ini_text("VeraUI.Card", "Art").is_empty() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "import never completed"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    harness.run();
    let imported = doc(&harness).ini_text("VeraUI.Card", "Art");
    assert!(imported.ends_with(".pcx") && imported.is_ascii());
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Width"), "160");
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Height"), "64");
    let folder = harness
        .state_mut()
        .form
        .take_layout_art_resources()
        .expect("resource refresh requested");
    assert!(folder.join(&imported).is_file());
    assert!(
        harness
            .state_mut()
            .form
            .take_layout_art_resources()
            .is_none()
    );
    assert_eq!(
        std::fs::read(&map).unwrap(),
        before,
        "only explicit Save writes the map"
    );
    assert_eq!(std::fs::read(&source).unwrap(), original_png);
    assert_unknown_fields(doc(&harness));
    assert_eq!(doc(&harness).undo_name(), Some("地图界面布局"));
    let after = bytes(&harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    assert!(
        folder.join(&imported).exists(),
        "undoing Art must not delete shared resources"
    );
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), after);
    // Mirror the production resource refresh and verify browser + canvas use
    // the imported PCX from the saved sidecar, without an editor-only overlay.
    let game = ra2_map_assets::test_support::Fixture::new();
    // Empty, valid MIX headers provide the stock archive chain while loose
    // synthetic theater files supply the real resource loader's inputs.
    for name in [
        "ra2md.mix",
        "ra2.mix",
        "cachemd.mix",
        "cache.mix",
        "localmd.mix",
        "local.mix",
        "conqmd.mix",
        "conquer.mix",
        "cameomd.mix",
        "cameo.mix",
    ] {
        std::fs::write(game.0.join(name), [0u8; 10]).unwrap();
    }
    let install =
        Install::open_with_resources(&game.0, MapResources::read(&map).unwrap(), &|| false)
            .unwrap();
    let resources = install.mission_resources();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        match resources.ui_art.request(&imported, &harness.ctx) {
            ArtPreview::Ready(image) => {
                assert_eq!(image.original_size, [96, 40]);
                assert_eq!(image.image.pixels[0].a(), 0);
                break;
            }
            ArtPreview::Unavailable => panic!("imported PCX missing"),
            ArtPreview::Pending => {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }
    harness.state_mut().scene.mission_resources = resources;
    harness.run();
    select(&mut harness, "Card");
    assert!(
        harness
            .query_by_label(&format!("图像预览 {imported}"))
            .is_some()
    );
    let rect = response_rect(
        &harness,
        egui::Id::unique(("map-interface-preview-part", 0usize)),
    );
    assert!(harness.output().shapes.iter().any(|shape| matches!(
        &shape.shape,
        egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default()
            && (mesh.calc_bounds().min - rect.min).length() < 0.1
    )));
    open_art_picker(&mut harness);
    harness.get_by_label(&format!("选择图像 {imported}"));
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
        std::fs::create_dir_all(&output).unwrap();
        harness
            .render()
            .unwrap()
            .save(output.join("png-import-picker.png"))
            .unwrap();
    }
    finish(harness);
}

#[test]
fn invalid_png_reports_an_error_without_changing_map_or_history() {
    use crate::map_ui_layout::art_import;
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    let root = harness.state().root.clone();
    let map = root.join("mission.yrm");
    let before = bytes(&harness);
    std::fs::write(&map, &before).unwrap();
    harness.state_mut().editor.target = Some(map.clone());
    let source = root.join("broken.png");
    std::fs::write(&source, b"broken PNG").unwrap();
    harness.run();
    let part = harness.state().form.ui_layout.as_ref().unwrap().parts[0].clone();
    assert!(art_import::queue(&harness.ctx, &part, source));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        harness.step();
        if harness.query_by_label("导入图片失败").is_some() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "import error never appeared"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    harness.run();
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    assert!(!ra2_map_assets::map_resources::MapResources::sidecar(&map).exists());
    assert!(
        harness
            .state_mut()
            .form
            .take_layout_art_resources()
            .is_none()
    );
    harness.get_by_label("关闭").click();
    harness.run();
    assert!(harness.query_by_label("导入图片失败").is_none());
    finish(harness);
}

#[test]
fn invalid_properties_do_not_add_an_error_row_to_the_workspace_toolbar() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    let hierarchy_top = harness.get_by_label("组件层级").rect().top();
    let draft = harness.state_mut().form.ui_layout.as_mut().unwrap();
    let part = &mut draft.parts[0];
    part.fields
        .iter_mut()
        .find(|(key, _)| key == "Type")
        .unwrap()
        .1 = "Image".into();
    harness.run();
    assert!(
        (harness.get_by_label("组件层级").rect().top() - hierarchy_top).abs() < 0.1,
        "invalid properties must not increase toolbar height"
    );
    let error = harness.get_by_label("图片 Card 需要 Art");
    assert!(
        error.rect().left() >= 900.,
        "details belong only in the property inspector"
    );
    assert!(
        harness
            .get_by_label("保存地图")
            .accesskit_node()
            .is_disabled()
    );
    assert!(harness.get_by_label("试玩").accesskit_node().is_disabled());
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    finish(harness);
}

#[test]
fn pending_png_import_blocks_save_as_navigation_and_queued_history_commands() {
    use crate::map_ui_layout::art_import;
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    let map = harness.state().root.join("mission.yrm");
    let before = bytes(&harness);
    std::fs::write(&map, &before).unwrap();
    harness.state_mut().editor.target = Some(map.clone());
    harness.run();
    let part = harness.state().form.ui_layout.as_ref().unwrap().parts[0].clone();
    assert!(art_import::queue(
        &harness.ctx,
        &part,
        map.with_extension("png")
    ));
    let request = art_import::take_request(&harness.ctx).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    harness.state_mut().form.layout_art_import = Some(art_import::Pending::waiting(request, rx));
    // A Save As queued before the worker starts must not escape the busy guard.
    harness.state_mut().form.layout_command = Some(LayoutCommand::Save(true));
    harness.step();
    for label in ["保存地图", "试玩", "返回地图", "撤销"] {
        assert!(
            harness.get_by_label(label).accesskit_node().is_disabled(),
            "{label}"
        );
    }
    assert!(harness.state().editor.save_requested.is_none());
    assert!(harness.state().form.layout_workspace_active());
    assert!(!harness.state_mut().form.allow_leave());
    let ctx = harness.ctx.clone();
    let state = harness.state_mut();
    state.form.ui_layout.as_mut().unwrap().parts[0]
        .fields
        .iter_mut()
        .find(|(key, _)| key == "X")
        .unwrap()
        .1 = "120".into();
    state
        .form
        .finish_for_save(&ctx, &mut state.editor, &state.scene);
    assert_eq!(
        bytes(&harness),
        before,
        "a pending import cannot flush unrelated fields for Save As"
    );
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::S,
    );
    harness.step();
    assert!(harness.state().editor.save_requested.is_none());
    assert_eq!(bytes(&harness), before);
    drop(tx);
    harness.step();
    assert!(harness.state().form.layout_art_import.is_none());
    harness.run();
    harness.get_by_label("关闭").click();
    harness.run();
    assert!(
        !harness
            .get_by_label("保存地图")
            .accesskit_node()
            .is_disabled()
    );
    finish(harness);
}


#[test]
fn canvas_wheel_zoom_works_over_components_without_changing_the_map() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    select(&mut harness, "Card");
    let before = bytes(&harness);
    let center = response_rect(
        &harness,
        egui::Id::unique(("map-interface-preview-part", 0usize)),
    )
    .center();
    harness.hover_at(center);
    harness.run();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0., 120.),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run();
    let zoom = harness
        .ctx
        .data(|data| data.get_temp::<f32>(egui::Id::unique("map-interface-preview-zoom")))
        .unwrap();
    assert!(zoom > 1., "wheel zoom must work over a component: {zoom}");
    assert_eq!(bytes(&harness), before);
    finish(harness);
}

#[test]
fn canvas_arrow_nudge_works_over_the_selected_component() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    select(&mut harness, "Card");
    let center = response_rect(
        &harness,
        egui::Id::unique(("map-interface-preview-part", 0usize)),
    )
    .center();
    harness.hover_at(center);
    harness.run();
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "X"), "81");
    finish(harness);
}

#[test]
fn tree_delete_confirmation_escape_cancels_without_leaving_the_workspace() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    select(&mut harness, "Metrics");
    let before = bytes(&harness);
    toolbar(&mut harness, "删除组件");
    assert!(harness.query_by_label("确认删除组件子树").is_some());
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.state().form.layout_workspace_active());
    assert!(harness.query_by_label("确认删除组件子树").is_none());
    assert_eq!(bytes(&harness), before);
    finish(harness);
}

#[test]
fn art_picker_blocks_background_tree_shortcuts_after_search_loses_focus() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    select(&mut harness, "Card");
    open_art_picker(&mut harness);
    let before = bytes(&harness);
    if let Some(focused) = harness.ctx.memory(|memory| memory.focused()) {
        harness
            .ctx
            .memory_mut(|memory| memory.surrender_focus(focused));
    }
    harness.hover_at(egui::pos2(25., 250.));
    harness.run();
    harness.key_press(egui::Key::Delete);
    harness.run();
    assert_eq!(
        harness.state().form.ui_layout.as_ref().unwrap().parts.len(),
        8,
        "a modal must block background Delete"
    );
    assert!(harness.query_by_label("搜索图像资源").is_some());
    assert_eq!(bytes(&harness), before);
    finish(harness);
}
