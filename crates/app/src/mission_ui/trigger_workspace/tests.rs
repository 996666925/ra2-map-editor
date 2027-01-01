use super::*;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use std::path::PathBuf;

type Harness = egui_kittest::Harness<'static, Workspace>;
struct Workspace {
    form: MissionUi,
    editor: Editor,
    scene: MapScene,
    root: PathBuf,
}
fn workspace(size: [f32; 2]) -> Harness {
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let id = authoring::create(
        editor.document_mut_for_test().unwrap(),
        Template::TimedVictory,
    )
    .unwrap();
    editor.commit(&scene, "initial trigger");
    let mut form = MissionUi {
        open: true,
        kind: Kind::Trigger,
        selected: id,
        ..Default::default()
    };
    form.load(&editor);
    egui_kittest::Harness::<Workspace>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_accessibility_check(false)
        .with_max_steps(24)
        .with_size(size)
        .build_ui_state(
            |ui, state| {
                state.form.show(
                    ui.ctx(),
                    &mut state.editor,
                    &state.scene,
                    Some([20, 20]),
                    &state.root,
                );
            },
            Workspace {
                form,
                editor,
                scene,
                root,
            },
        )
}
fn cleanup(harness: Harness) {
    let Workspace { editor, root, .. } = harness.into_state();
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
fn click(harness: &mut Harness, name: &str) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, name)
        .click();
    harness.run();
}
fn replace(harness: &mut Harness, name: &str, value: &str) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, name)
        .focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, name)
        .type_text(value);
    harness.run();
}
fn bytes(harness: &Harness) -> Vec<u8> {
    harness
        .state()
        .editor
        .document()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap()
}

fn binding_target(h: &mut Harness, section: &str, type_id: &str, at: Cell, bound: bool) -> u64 {
    let state = h.state_mut();
    let doc = state.editor.document_mut_for_test().unwrap();
    let object = doc.add_record(section, at, "Neutral", type_id).unwrap();
    if bound {
        let tag = authoring::tags(doc, &state.form.selected)[0].clone();
        authoring::bind(doc, &tag, at, Some(object), false).unwrap();
    }
    state.editor.commit(&state.scene, "place binding target");
    state.form.load(&state.editor);
    object
}

fn save_object_properties(state: &mut Workspace) {
    let ctx = egui::Context::default();
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        state
            .editor
            .finish_property_for_save(ui.ctx(), &state.scene);
    });
}

fn assert_property_save_is_noop(h: &mut Harness) {
    let before = bytes(h);
    let doc = h.state().editor.document().unwrap();
    let revision = (doc.state_id, doc.edit_revision());
    let selected = h.state().editor.selected;
    save_object_properties(h.state_mut());
    assert_eq!(bytes(h), before, "saving must not restore the cached tag");
    let doc = h.state().editor.document().unwrap();
    assert_eq!((doc.state_id, doc.edit_revision()), revision);
    assert_eq!(h.state().editor.selected, selected);
    assert!(!h.state().editor.object_properties_dirty());
}

fn object_initial_mission_input(state: &mut Workspace, replacement: Option<&str>) -> String {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let mut h = crate::test_support::harness()
        .with_size([640., 1000.])
        .with_accessibility_check(false)
        .build_ui(|ui| state.editor.selection_properties(ui, &state.scene));
    h.run();
    if let Some(value) = replacement {
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Initial mission")
            .focus();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run();
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Initial mission")
            .type_text(value);
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
    }
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Initial mission")
        .value()
        .unwrap()
}

#[test]
fn searchable_catalogs_match_names_ids_and_parameter_labels() {
    let event = mission::schema::opcode(true, 13).unwrap();
    assert!(opcode_matches(event, "经过时间"));
    assert!(opcode_matches(event, "13"));
    assert!(opcode_matches(event, "时间"));
    assert!(!opcode_matches(event, "not-an-opcode"));
    {
        let _language = crate::i18n::enter(crate::i18n::Language::English);
        assert!(opcode_matches(event, "Time relative to the trigger"));
        assert!(opcode_matches(event, "相对触发器计时"));
    }
    let mut doc = ra2_map_document::test_support::document();
    let id = authoring::create(&mut doc, Template::TimedVictory).unwrap();
    assert!(matches_search(&doc, &id, "定时胜利"));
    assert!(matches_search(&doc, &id, "经过时间"));
    assert!(matches_search(&doc, &id, "宣告胜利"));
    assert!(!matches_search(&doc, &id, "不存在的动作"));
}

#[test]
fn editing_name_then_creating_trigger_finishes_the_draft_without_a_second_click() {
    let mut h = workspace([1280., 900.]);
    h.run();
    let first = h.state().form.selected.clone();
    replace(&mut h, "触发器名称", "抵达基地后增援");
    click(&mut h, "＋ 新建触发器");
    let doc = h.state().editor.document().unwrap();
    assert_eq!(
        mission::csv(&doc.ini_text("Triggers", &first))[2],
        "抵达基地后增援"
    );
    assert_ne!(
        h.state().form.selected,
        first,
        "{} / {}",
        h.state().form.message,
        h.state().form.edit_error
    );
    assert_eq!(mission::ids(doc, Kind::Trigger).len(), 2);
    assert!(!h.state().form.dirty());
    cleanup(h);
}

#[test]
fn invalid_name_preserves_header_and_cannot_be_committed_or_navigated_away() {
    let mut h = workspace([1280., 900.]);
    h.run();
    let before = bytes(&h);
    replace(&mut h, "触发器名称", "错误,名称");
    click(&mut h, "＋ 新建触发器");
    assert_eq!(bytes(&h), before);
    assert!(h.state().form.dirty());
    assert_eq!(
        h.state().form.trigger.invalid_name.as_deref(),
        Some("错误,名称")
    );
    click(&mut h, "取消本次输入");
    assert!(!h.state().form.dirty());
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn adding_an_action_searches_the_catalog_and_has_one_undo_step() {
    let mut h = workspace([1280., 900.]);
    h.run();
    let before = bytes(&h);
    click(&mut h, "执行动作");
    // ComboBox buttons expose their selected text as an accessible label.
    h.get_by_label("＋ 添加动作").click();
    h.run();
    replace(&mut h, "搜索动作", "启用触发器");
    h.get_by_label("53 · 启用触发器").click();
    h.run();
    h.get_by_label("触发器设置").click();
    h.run();
    let id = h.state().form.selected.clone();
    let doc = h.state().editor.document().unwrap();
    let rows = mission::decode_list(&doc.ini_text("Actions", &id), false).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1][0], "53");
    let state = h.state_mut();
    state.editor.history(false, &state.scene);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn repeat_mode_and_header_are_saved_together_and_legacy_tag_name_survives() {
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let id = authoring::create(editor.document_mut_for_test().unwrap(), Template::Empty).unwrap();
    let tag = authoring::tags(editor.document().unwrap(), &id)[0].clone();
    let mut raw = format!("0,old,{id}").into_bytes();
    raw.extend_from_slice(b",\xD6\xD0");
    editor
        .document_mut_for_test()
        .unwrap()
        .set_ini("Tags", &tag, Some(raw.clone()))
        .unwrap();
    editor.commit(&scene, "original");
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    let mut form = MissionUi {
        open: true,
        kind: Kind::Trigger,
        selected: id.clone(),
        ..Default::default()
    };
    form.load(&editor);
    form.draft.insert(
        format!("Tags/{tag}"),
        String::from_utf8_lossy(&raw).replacen('0', "2", 1),
    );
    form.draft
        .insert("Triggers".into(), "Neutral,<none>,新名称,0,1,1,1,0".into());
    form.apply_edit(&mut editor, &scene).unwrap();
    assert!(!form.dirty());
    let changed = editor.document().unwrap().ini_value("Tags", &tag).unwrap();
    assert_eq!(changed[0], b'2');
    assert!(changed.ends_with(b"\xD6\xD0"));
    assert_eq!(
        mission::csv(&editor.document().unwrap().ini_text("Triggers", &id))[2],
        "新名称"
    );
    editor.history(false, &scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn canvas_binding_rejects_stale_document_and_returns_after_success() {
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let id =
        authoring::create(editor.document_mut_for_test().unwrap(), Template::EnterCell).unwrap();
    editor.commit(&scene, "initial trigger");
    let mut form = MissionUi {
        open: true,
        kind: Kind::Trigger,
        selected: id.clone(),
        ..Default::default()
    };
    form.load(&editor);
    let tag = authoring::tags(editor.document().unwrap(), &id)[0].clone();
    form.trigger.binding = Some(BindingPick {
        tag: tag.clone(),
        object: false,
        replace: false,
    });
    assert!(form.picking());
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    let at = [20, 20];
    form.bind_canvas(&mut editor, &scene, at, None);
    assert!(!form.picking(), "{}", form.message);
    let key = mission::cell_key(editor.document().unwrap(), at).unwrap();
    assert_eq!(editor.document().unwrap().ini_text("CellTags", &key), tag);
    editor.history(false, &scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    form.trigger.binding = Some(BindingPick {
        tag,
        object: false,
        replace: false,
    });
    form.bind_canvas(&mut editor, &scene, [2, 2], None);
    assert!(!form.picking());
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_adapts_to_small_windows_without_changing_map_bytes() {
    for size in [[1280., 900.], [760., 800.], [580., 700.]] {
        let mut h = workspace(size);
        let before = bytes(&h);
        h.run();
        h.get_by_label("触发器名称");
        h.get_by_label("触发条件");
        h.get_by_label("执行动作");
        for label in ["取消本次输入", "删除此项", "复制选中", "↑", "↓"] {
            let rect = h
                .get_by_role_and_label(egui::accesskit::Role::Button, label)
                .rect();
            assert!(
                rect.height() >= CONTROL_HEIGHT,
                "button too thin: {label}: {rect:?}"
            );
            if matches!(label, "↑" | "↓") {
                assert!(
                    rect.width() >= CONTROL_HEIGHT,
                    "icon button too narrow: {rect:?}"
                );
            }
        }
        let row = h.get_by_label("编辑第 1 项").rect();
        assert!(
            row.height() >= CONTROL_HEIGHT,
            "instruction row too thin: {row:?}"
        );
        let time = h
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "时间")
            .rect();
        assert!(
            time.bottom() < size[1] - 65.,
            "parameter must stay visible: {time:?}"
        );
        assert_eq!(bytes(&h), before);
        #[cfg(feature = "ui-test-video")]
        {
            let root =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/trigger-workspace");
            std::fs::create_dir_all(&root).unwrap();
            h.render()
                .unwrap()
                .save(root.join(format!("{}x{}.png", size[0], size[1])))
                .unwrap();
        }
        cleanup(h);
    }
}

#[test]
fn map_binding_and_unbinding_are_reachable_in_the_trigger_workspace() {
    let mut h = workspace([1280., 900.]);
    h.run();
    let before = bytes(&h);
    click(&mut h, "地图绑定");
    click(&mut h, "从地图绑定格子");
    assert!(h.state().form.binding_pick());
    {
        let state = h.state_mut();
        state
            .form
            .bind_canvas(&mut state.editor, &state.scene, [20, 20], None);
    }
    h.run();
    assert!(!h.state().form.binding_pick());
    click(&mut h, "地图绑定");
    h.get_by_label("查看绑定与定位").click();
    h.run();
    let bound = bytes(&h);
    assert_ne!(before, bound);
    click(&mut h, "解除绑定");
    let doc = h.state().editor.document().unwrap();
    assert!(
        doc.ini_text("CellTags", &mission::cell_key(doc, [20, 20]).unwrap())
            .is_empty()
    );
    {
        let state = h.state_mut();
        state.editor.history(false, &state.scene);
    }
    assert_eq!(bytes(&h), bound);
    cleanup(h);
}

#[test]
fn continuous_binding_updates_its_baseline_and_can_be_cancelled_with_escape() {
    let mut h = workspace([1280., 900.]);
    h.run();
    click(&mut h, "地图绑定");
    click(&mut h, "从地图绑定格子");
    h.get_by_label("连续绑定（Esc 结束）").click();
    h.run();
    for at in [[20, 20], [20, 21]] {
        let state = h.state_mut();
        state
            .form
            .bind_canvas(&mut state.editor, &state.scene, at, None);
        assert!(state.form.binding_pick());
    }
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().form.binding_pick());
    assert!(h.state().form.open);
    let doc = h.state().editor.document().unwrap();
    let tags = authoring::tags(doc, &h.state().form.selected);
    for at in [[20, 20], [20, 21]] {
        assert_eq!(
            doc.ini_text("CellTags", &mission::cell_key(doc, at).unwrap()),
            tags[0]
        );
    }
    cleanup(h);
}

#[test]
fn action_picker_accepts_the_first_search_result_with_enter() {
    let mut h = workspace([1280., 900.]);
    h.run();
    click(&mut h, "执行动作");
    h.get_by_label("＋ 添加动作").click();
    h.run();
    assert!(h.ctx.text_edit_focused());
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "搜索动作")
        .type_text("启用触发器");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(!crate::form_edit::popup_open(&h.ctx));
    let doc = h.state().editor.document().unwrap();
    assert_eq!(
        mission::decode_list(&doc.ini_text("Actions", &h.state().form.selected), false).unwrap()[1]
            [0],
        "53"
    );
    cleanup(h);
}

#[test]
fn sidebar_filters_by_action_and_copy_creates_a_separate_tag() {
    let mut h = workspace([1280., 900.]);
    h.run();
    let original = h.state().form.selected.clone();
    replace(&mut h, "搜索触发器", "宣告胜利");
    h.get_by_label(&format!("选择触发器 {original}"));
    click(&mut h, "复制为新触发器");
    let doc = h.state().editor.document().unwrap();
    assert_ne!(h.state().form.selected, original);
    assert_eq!(mission::ids(doc, Kind::Trigger).len(), 2);
    assert_ne!(
        authoring::tags(doc, &original),
        authoring::tags(doc, &h.state().form.selected)
    );
    cleanup(h);
}

#[test]
fn selected_object_binding_and_unbinding_survive_property_save() {
    for (section, type_id, column) in [
        ("Structures", "GAPOWR", 6),
        ("Infantry", "E1", 8),
        ("Units", "HTNK", 7),
        ("Aircraft", "ORCA", 7),
    ] {
        let mut h = workspace([1280., 900.]);
        let object = binding_target(&mut h, section, type_id, [20, 20], false);
        h.state_mut().editor.select(Some(object));
        let before = bytes(&h);
        h.run();
        click(&mut h, "地图绑定");
        click(&mut h, "绑定选中对象");
        let state = h.state();
        let doc = state.editor.document().unwrap();
        let tag = authoring::tags(doc, &state.form.selected)[0].clone();
        assert_eq!(
            doc.record(object).unwrap().fields()[column],
            tag,
            "{section}"
        );
        assert_property_save_is_noop(&mut h);
        let bound = bytes(&h);
        h.get_by_label("查看绑定与定位").click();
        h.run();
        click(&mut h, "解除绑定");
        assert_eq!(
            h.state()
                .editor
                .document()
                .unwrap()
                .record(object)
                .unwrap()
                .fields()[column],
            "None",
            "{section}"
        );
        assert_property_save_is_noop(&mut h);
        {
            let state = h.state_mut();
            state.editor.history(false, &state.scene);
        }
        assert_eq!(bytes(&h), bound, "unbind must be one undo step: {section}");
        {
            let state = h.state_mut();
            state.editor.history(false, &state.scene);
        }
        assert_eq!(bytes(&h), before, "bind must be one undo step: {section}");
        cleanup(h);
    }
}

#[test]
fn object_binding_can_be_removed_from_its_map_reference_and_undone() {
    let mut h = workspace([1280., 900.]);
    let object = binding_target(&mut h, "Infantry", "E1", [20, 20], false);
    h.state_mut().editor.select(Some(object));
    h.run();
    click(&mut h, "地图绑定");
    click(&mut h, "从地图绑定对象");
    {
        let state = h.state_mut();
        state
            .form
            .bind_canvas(&mut state.editor, &state.scene, [20, 20], Some(object));
        assert!(!state.form.binding_pick());
    }
    assert_property_save_is_noop(&mut h);
    h.run();
    click(&mut h, "地图绑定");
    h.get_by_label("查看绑定与定位").click();
    h.run();
    let bound = bytes(&h);
    click(&mut h, "解除绑定");
    assert_eq!(
        h.state()
            .editor
            .document()
            .unwrap()
            .record(object)
            .unwrap()
            .fields()[8],
        "None"
    );
    assert_property_save_is_noop(&mut h);
    {
        let state = h.state_mut();
        state.editor.history(false, &state.scene);
    }
    assert_eq!(bytes(&h), bound);
    cleanup(h);
}

#[test]
fn selected_object_unbinding_waits_for_pending_properties() {
    let mut h = workspace([1280., 900.]);
    let object = binding_target(&mut h, "Units", "HTNK", [20, 20], true);
    h.state_mut().editor.select(Some(object));
    assert_eq!(
        object_initial_mission_input(h.state_mut(), Some("INVALID")),
        "INVALID"
    );
    assert!(h.state().editor.object_properties_dirty());
    let before = bytes(&h);
    h.run();
    click(&mut h, "地图绑定");
    h.get_by_label("查看绑定与定位").click();
    h.run();
    assert!(h.get_by_label("解除绑定").accesskit_node().is_disabled());
    assert!(
        h.get_by_label("绑定选中对象")
            .accesskit_node()
            .is_disabled()
    );
    // Picking cannot bypass the same property-draft guard either.
    {
        let state = h.state_mut();
        state.form.trigger.binding = Some(BindingPick {
            tag: state.form.trigger.tag.clone(),
            object: true,
            replace: true,
        });
        state
            .form
            .bind_canvas(&mut state.editor, &state.scene, [20, 20], Some(object));
        state.form.trigger.binding = None;
    }
    save_object_properties(h.state_mut());
    assert_eq!(bytes(&h), before);
    assert_eq!(object_initial_mission_input(h.state_mut(), None), "INVALID");
    assert!(h.state().editor.object_properties_dirty());
    // An explicit cancellation, not an unrelated trigger action, clears the draft.
    h.state_mut().editor.select(Some(object));
    h.run();
    assert!(!h.get_by_label("解除绑定").accesskit_node().is_disabled());
    click(&mut h, "解除绑定");
    assert_eq!(
        h.state()
            .editor
            .document()
            .unwrap()
            .record(object)
            .unwrap()
            .fields()[7],
        "None"
    );
    assert_property_save_is_noop(&mut h);
    cleanup(h);
}

#[test]
fn unbinding_another_object_preserves_pending_properties() {
    let mut h = workspace([1280., 900.]);
    let selected = binding_target(&mut h, "Units", "HTNK", [21, 20], false);
    let target = binding_target(&mut h, "Units", "HTNK", [20, 20], true);
    h.state_mut().editor.select(Some(selected));
    assert_eq!(
        object_initial_mission_input(h.state_mut(), Some("INVALID")),
        "INVALID"
    );
    h.run();
    click(&mut h, "地图绑定");
    h.get_by_label("查看绑定与定位").click();
    h.run();
    assert!(!h.get_by_label("解除绑定").accesskit_node().is_disabled());
    click(&mut h, "解除绑定");
    assert_eq!(h.state().editor.selected, Some(selected));
    assert!(h.state().editor.object_properties_dirty());
    assert_eq!(object_initial_mission_input(h.state_mut(), None), "INVALID");
    assert_eq!(
        h.state()
            .editor
            .document()
            .unwrap()
            .record(target)
            .unwrap()
            .fields()[7],
        "None"
    );
    let unbound = bytes(&h);
    save_object_properties(h.state_mut());
    assert_eq!(bytes(&h), unbound);
    assert!(h.state().editor.object_properties_dirty());
    h.state_mut().editor.select(Some(selected));
    assert_property_save_is_noop(&mut h);
    {
        let state = h.state_mut();
        state.editor.history(false, &state.scene);
    }
    assert_ne!(
        h.state()
            .editor
            .document()
            .unwrap()
            .record(target)
            .unwrap()
            .fields()[7],
        "None"
    );
    cleanup(h);
}

#[test]
fn narrow_workspace_keeps_navigation_available_when_the_sidebar_is_expanded() {
    let mut h = workspace([580., 700.]);
    h.run();
    h.get_by_label("触发器列表与新建").click();
    h.run();
    let nav = h.get_by_label("地图绑定").rect();
    assert!(nav.bottom() < 680., "{nav:?}");
    click(&mut h, "地图绑定");
    h.get_by_label("从地图绑定格子").scroll_to_me();
    h.run();
    let pick = h.get_by_label("从地图绑定格子").rect();
    assert!(pick.bottom() < 680., "{pick:?}");
    cleanup(h);
}

#[test]
fn english_workspace_renders_translated_controls_without_translating_map_names() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let mut h = workspace([1280., 900.]);
    h.run();
    h.get_by_label("Trigger name");
    h.get_by_label("1. Events");
    h.get_by_label("Actions");
    let id = &h.state().form.selected;
    h.get_by_label(&format!("Select trigger {id}"));
    assert_eq!(
        mission::csv(
            &h.state()
                .editor
                .document()
                .unwrap()
                .ini_text("Triggers", id)
        )[2],
        "定时胜利"
    );
    #[cfg(feature = "ui-test-video")]
    h.render()
        .unwrap()
        .save(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/trigger-workspace/english.png"),
        )
        .unwrap();
    cleanup(h);
}

#[test]
fn selecting_the_same_instruction_preserves_entered_operands() {
    let mut h = workspace([1280., 900.]);
    let id = h.state().form.selected.clone();
    {
        let state = h.state_mut();
        let doc = state.editor.document_mut_for_test().unwrap();
        doc.set_ini("Events", &id, Some(b"1,13,0,90".to_vec()))
            .unwrap();
        doc.set_ini("Actions", &id, Some(b"1,53,2,EDTR0099,4,5,6,7,AB".to_vec()))
            .unwrap();
        state.editor.commit(&state.scene, "operands");
        state.form.load(&state.editor);
    }
    h.run();
    let before = bytes(&h);
    h.get_by_label("13 · 经过时间").click();
    h.run();
    replace(&mut h, "搜索事件", "13");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(bytes(&h), before, "reselecting an event must be a no-op");
    click(&mut h, "执行动作");
    h.get_by_label("53 · 启用触发器").click();
    h.run();
    replace(&mut h, "搜索动作", "启用触发器");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(
        bytes(&h),
        before,
        "reselecting an action preserves every operand"
    );
    cleanup(h);
}

#[test]
fn selected_action_snippet_pastes_across_triggers_as_one_undo_step() {
    let mut h = workspace([1280., 900.]);
    let first = h.state().form.selected.clone();
    let second;
    {
        let state = h.state_mut();
        let doc = state.editor.document_mut_for_test().unwrap();
        doc.set_ini(
            "Actions",
            &first,
            Some(b"2,53,2,EDTR0099,4,5,6,7,AB,56,0,3,0,0,0,0,A".to_vec()),
        )
        .unwrap();
        second = authoring::create(doc, Template::Empty).unwrap();
        state.editor.commit(&state.scene, "two triggers");
        state.form.load(&state.editor);
    }
    h.run();
    click(&mut h, "执行动作");
    for name in ["选择第 1 项", "选择第 2 项"] {
        h.get_by_label(name).click();
        h.run();
    }
    click(&mut h, "复制选中");
    click(&mut h, &format!("选择触发器 {second}"));
    let before = bytes(&h);
    click(&mut h, "粘贴到此处");
    let doc = h.state().editor.document().unwrap();
    assert_eq!(
        doc.ini_text("Actions", &second),
        doc.ini_text("Actions", &first)
    );
    let state = h.state_mut();
    state.editor.history(false, &state.scene);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn parameter_navigation_returns_to_the_same_action_and_map_marks_open_logic() {
    let mut h = workspace([1280., 900.]);
    let first = h.state().form.selected.clone();
    let second;
    let tag;
    {
        let state = h.state_mut();
        let doc = state.editor.document_mut_for_test().unwrap();
        second = authoring::create(doc, Template::Empty).unwrap();
        tag = authoring::tags(doc, &second)[0].clone();
        doc.set_ini(
            "Actions",
            &first,
            Some(format!("1,53,2,{second},0,0,0,0,A").into_bytes()),
        )
        .unwrap();
        state.editor.commit(&state.scene, "reference");
        state.form.load(&state.editor);
    }
    h.run();
    click(&mut h, "执行动作");
    click(&mut h, "打开关联定义");
    assert_eq!(
        h.state().form.selected,
        second,
        "message={} error={} dirty={} button={:?}",
        h.state().form.message,
        h.state().form.edit_error,
        h.state().form.dirty(),
        h.get_by_label("打开关联定义").rect()
    );
    click(&mut h, "返回上一步");
    assert_eq!(h.state().form.selected, first);
    assert_eq!(h.state().form.trigger.section, Some("Actions"));
    {
        let state = h.state_mut();
        state.form.open_map_logic(&state.editor, Kind::Tag, tag);
    }
    assert_eq!(h.state().form.kind, Kind::Trigger);
    assert_eq!(h.state().form.selected, second);
    cleanup(h);
}

#[test]
fn batch_edit_previews_hidden_selection_and_undoes_all_changes_together() {
    let mut h = workspace([1280., 900.]);
    let first = h.state().form.selected.clone();
    let second;
    {
        let state = h.state_mut();
        second = authoring::create(
            state.editor.document_mut_for_test().unwrap(),
            Template::Empty,
        )
        .unwrap();
        state.editor.commit(&state.scene, "two triggers");
        state.form.load(&state.editor);
    }
    h.run();
    h.get_by_label("多选").click();
    h.run();
    for id in [&first, &second] {
        h.get_by_label(&format!("批量选择触发器 {id}")).click();
        h.run();
    }
    let before = bytes(&h);
    click(&mut h, "批量修改");
    h.get_by_label("修改启用状态").click();
    h.run();
    h.get_by_label("禁用").click();
    h.run();
    h.get_by_label("修改分组").click();
    h.run();
    replace(&mut h, "批量分组路径", "基地.进攻");
    #[cfg(feature = "ui-test-video")]
    h.render()
        .unwrap()
        .save(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/trigger-workspace/batch-edit.png"),
        )
        .unwrap();
    click(&mut h, "应用批量修改");
    let doc = h.state().editor.document().unwrap();
    for id in [&first, &second] {
        let fields = mission::csv(&doc.ini_text("Triggers", id));
        assert_eq!(fields[3], "1");
        assert!(fields[2].starts_with("[基地.进攻]"));
    }
    let state = h.state_mut();
    state.editor.history(false, &state.scene);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn copying_a_difficulty_variant_is_reachable_and_undoable() {
    let mut h = workspace([1280., 900.]);
    h.run();
    let first = h.state().form.selected.clone();
    let before = bytes(&h);
    click(&mut h, "复制与难度");
    #[cfg(feature = "ui-test-video")]
    h.render()
        .unwrap()
        .save(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/trigger-workspace/copy-preview.png"),
        )
        .unwrap();
    click(&mut h, "复制为难度变体");
    assert_ne!(h.state().form.selected, first);
    let doc = h.state().editor.document().unwrap();
    let fields = mission::csv(&doc.ini_text("Triggers", &h.state().form.selected));
    assert_eq!(&fields[4..7], ["1", "0", "0"]);
    let state = h.state_mut();
    state.editor.history(false, &state.scene);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn reference_graph_navigates_to_the_exact_instruction_without_changing_map_bytes() {
    let mut h = workspace([1280., 900.]);
    let first = h.state().form.selected.clone();
    let second;
    {
        let state = h.state_mut();
        let doc = state.editor.document_mut_for_test().unwrap();
        second = authoring::create(doc, Template::Empty).unwrap();
        doc.set_ini(
            "Actions",
            &first,
            Some(format!("2,67,0,0,0,0,0,0,A,53,2,{second},0,0,0,0,A").into_bytes()),
        )
        .unwrap();
        state.editor.commit(&state.scene, "graph");
        state.form.load(&state.editor);
    }
    h.run();
    let before = bytes(&h);
    click(&mut h, "引用关系图");
    #[cfg(feature = "ui-test-video")]
    h.render()
        .unwrap()
        .save(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/trigger-workspace/reference-graph.png"),
        )
        .unwrap();
    let source =
        format!("定位来源: {first} / Actions #2 · 53 启用触发器 · {first} → {second} · 直接引用");
    h.get_all_by_label(&source).last().unwrap().scroll_to_me();
    h.run();
    h.get_all_by_label(&source).last().unwrap().click();
    h.run();
    assert_eq!(h.state().form.selected, first);
    assert_eq!(h.state().form.trigger.section, Some("Actions"));
    assert_eq!(h.state().form.trigger.logic.selected[1], 1);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn copied_unknown_action_preserves_legacy_operand_bytes_in_another_trigger() {
    let mut h = workspace([1280., 900.]);
    let first = h.state().form.selected.clone();
    let second;
    let raw = b"1,9999,0,\xD6\xD0,4,5,6,7,AB".to_vec();
    {
        let state = h.state_mut();
        let doc = state.editor.document_mut_for_test().unwrap();
        doc.set_ini("Actions", &first, Some(raw.clone())).unwrap();
        second = authoring::create(doc, Template::Empty).unwrap();
        state.editor.commit(&state.scene, "legacy");
        state.form.load(&state.editor);
    }
    h.run();
    click(&mut h, "执行动作");
    click(&mut h, "复制选中");
    click(&mut h, &format!("选择触发器 {second}"));
    click(&mut h, "粘贴到此处");
    assert_eq!(
        h.state()
            .editor
            .document()
            .unwrap()
            .ini_value("Actions", &second)
            .unwrap(),
        raw
    );
    cleanup(h);
}

#[test]
fn reinforcement_wizard_cancel_is_a_noop_and_new_team_finishes_in_one_transaction() {
    let mut h = workspace([1280., 900.]);
    Arc::make_mut(&mut h.state_mut().scene.catalog)
        .object_types
        .insert("Infantry".into(), vec!["E1".into()]);
    h.run();
    let before = bytes(&h);
    {
        let state = h.state_mut();
        state.form.trigger.template = Template::Reinforcement;
    }
    click(&mut h, "＋ 新建触发器");
    replace(&mut h, "增援名称", "北侧增援");
    click(&mut h, "取消");
    assert_eq!(bytes(&h), before);
    click(&mut h, "＋ 新建触发器");
    // The form retains cancelled input, while the document remains untouched.
    assert!(h.state().form.trigger.wizard.open, "wizard must reopen");
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "所属方")
        .click();
    h.run();
    h.get_by_label("Neutral").click();
    h.run();
    h.get_by_label("在当前格新建入口航点").scroll_to_me();
    h.run();
    h.get_by_label("在当前格新建入口航点").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "成员类型")
        .scroll_to_me();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "成员类型")
        .click();
    h.run();
    h.get_by_label("搜索成员类型").type_text("E1");
    h.run();
    let member_label = choices::get(
        &h.ctx,
        mission::schema::ParameterKind::Type("Foot"),
        h.state().editor.document().unwrap(),
        &h.state().scene,
    )
    .iter()
    .find(|(id, _)| id == "E1")
    .unwrap()
    .1
    .clone();
    h.get_by_label(&member_label).click();
    h.run();
    h.get_by_label("创建增援").scroll_to_me();
    h.run();
    #[cfg(feature = "ui-test-video")]
    h.render()
        .unwrap()
        .save(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/trigger-workspace/reinforcement-wizard.png"),
        )
        .unwrap();
    click(&mut h, "创建增援");
    assert!(
        !h.state().form.trigger.wizard.open,
        "{}",
        h.state().form.message
    );
    let doc = h.state().editor.document().unwrap();
    let id = h.state().form.selected.clone();
    assert_eq!(mission::csv(&doc.ini_text("Triggers", &id))[2], "北侧增援");
    assert_eq!(mission::ids(doc, Kind::Team).len(), 1);
    let state = h.state_mut();
    state.editor.history(false, &state.scene);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn large_trigger_groups_and_many_actions_keep_primary_controls_visible() {
    let mut h = workspace([1280., 900.]);
    let id = h.state().form.selected.clone();
    {
        let state = h.state_mut();
        let doc = state.editor.document_mut_for_test().unwrap();
        let rows = (0..10)
            .map(|_| mission::schema::row(false, 67).unwrap())
            .collect::<Vec<_>>();
        doc.set_ini(
            "Actions",
            &id,
            Some(mission::encode_list(&rows).into_bytes()),
        )
        .unwrap();
        for index in 0..200 {
            let key = format!("GROUP{index:04}");
            doc.set_ini(
                "Triggers",
                &key,
                Some(
                    format!(
                        "Neutral,<none>,[阶段{}.进攻]进攻{index},0,1,1,1,0",
                        index / 50
                    )
                    .into_bytes(),
                ),
            )
            .unwrap();
            doc.set_ini("Events", &key, Some(b"0".to_vec())).unwrap();
            doc.set_ini("Actions", &key, Some(b"0".to_vec())).unwrap();
        }
        state.editor.commit(&state.scene, "large map");
        state.form.load(&state.editor);
    }
    h.run();
    let before = bytes(&h);
    click(&mut h, "执行动作");
    assert!(h.get_by_label("地图绑定").rect().bottom() < 850.);
    assert!(h.get_by_label("编辑第 6 项").rect().bottom() < 850.);
    assert!(h.get_by_label("＋ 添加动作").rect().bottom() < 850.);
    #[cfg(feature = "ui-test-video")]
    h.render()
        .unwrap()
        .save(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/trigger-workspace/many-actions.png"),
        )
        .unwrap();
    replace(&mut h, "搜索触发器", "进攻199");
    h.get_by_label("选择触发器 GROUP0199");
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn deleting_an_instruction_clears_stale_multi_selection_before_copying() {
    let mut h = workspace([1280., 900.]);
    let id = h.state().form.selected.clone();
    {
        let state = h.state_mut();
        state
            .editor
            .document_mut_for_test()
            .unwrap()
            .set_ini("Events", &id, Some(b"3,13,0,10,13,0,20,13,0,30".to_vec()))
            .unwrap();
        state.editor.commit(&state.scene, "three events");
        state.form.load(&state.editor);
    }
    h.run();
    h.get_by_label("选择第 2 项").click();
    h.run();
    click(&mut h, "删除此项");
    click(&mut h, "复制选中");
    click(&mut h, "粘贴到此处");
    assert_eq!(
        h.state().editor.document().unwrap().ini_text("Events", &id),
        "3,13,0,20,13,0,20,13,0,30"
    );
    cleanup(h);
}

#[test]
fn compact_cancel_button_discards_invalid_name_without_changing_map() {
    let mut h = workspace([580., 700.]);
    h.run();
    let before = bytes(&h);
    replace(&mut h, "触发器名称", "bad,name");
    assert!(h.state().form.trigger.invalid_name.is_some());
    click(&mut h, "取消本次输入");
    assert!(h.state().form.trigger.invalid_name.is_none());
    assert!(!h.state().form.dirty());
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

fn select_action(h: &mut Harness, opcode: i32) {
    let state = h.state_mut();
    let id = state.form.selected.clone();
    state
        .editor
        .document_mut_for_test()
        .unwrap()
        .set_ini(
            "Actions",
            &id,
            Some(
                mission::encode_list(&[mission::schema::row(false, opcode).unwrap()]).into_bytes(),
            ),
        )
        .unwrap();
    state.editor.commit(&state.scene, "prepare action");
    state.form.load(&state.editor);
    state.form.trigger.section = Some("Actions");
    h.run();
}

#[test]
fn inline_variable_creation_cancels_then_fills_navigates_and_undoes_atomically() {
    let mut h = workspace([1280., 900.]);
    select_action(&mut h, 56);
    let source = h.state().form.selected.clone();
    {
        let state = h.state_mut();
        let mut rows = vec![mission::schema::row(false, 67).unwrap()];
        rows.push(mission::schema::row(false, 56).unwrap());
        state
            .editor
            .document_mut_for_test()
            .unwrap()
            .set_ini(
                "Actions",
                &source,
                Some(mission::encode_list(&rows).into_bytes()),
            )
            .unwrap();
        state.editor.commit(&state.scene, "two actions");
        state.form.load(&state.editor);
        state.form.trigger.section = Some("Actions");
    }
    h.run();
    click(&mut h, "编辑第 2 项");
    let before = bytes(&h);
    click(&mut h, "新建关联定义");
    replace(&mut h, "关联定义名称", "基地已建立");
    click(&mut h, "取消");
    assert_eq!(bytes(&h), before);
    click(&mut h, "新建关联定义");
    replace(&mut h, "关联定义名称", "基地已建立");
    h.get_by_label("创建后进入详细编辑").click();
    h.run();
    click(&mut h, "创建并回填");
    assert!(h.state().form.trigger.inline.is_none());
    assert_eq!(h.state().form.kind, Kind::Variable);
    let doc = h.state().editor.document().unwrap();
    let variable =
        mission::decode_list(&doc.ini_text("Actions", &source), false).unwrap()[1][2].clone();
    assert_eq!(doc.ini_text("VariableNames", &variable), "基地已建立,0");
    click(&mut h, "返回上一步");
    assert_eq!(h.state().form.selected, source);
    assert_eq!(h.state().form.trigger.section, Some("Actions"));
    assert_eq!(h.state().form.trigger.logic.selected[1], 1);
    let state = h.state_mut();
    state.editor.history(false, &state.scene);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn inline_team_creates_script_and_members_without_leaving_the_action() {
    let mut h = workspace([1280., 900.]);
    Arc::make_mut(&mut h.state_mut().scene.catalog)
        .object_types
        .insert("Infantry".into(), vec!["E1".into()]);
    select_action(&mut h, 7);
    let source = h.state().form.selected.clone();
    let before = bytes(&h);
    click(&mut h, "新建关联定义");
    replace(&mut h, "关联定义名称", "北门增援");
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "成员类型")
        .click();
    h.run();
    let member = choices::get(
        &h.ctx,
        mission::schema::ParameterKind::Type("Foot"),
        h.state().editor.document().unwrap(),
        &h.state().scene,
    )
    .iter()
    .find(|(id, _)| id == "E1")
    .unwrap()
    .1
    .clone();
    h.get_by_label(&member).click();
    h.run();
    #[cfg(feature = "ui-test-video")]
    h.render()
        .unwrap()
        .save(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/trigger-workspace/inline-create.png"),
        )
        .unwrap();
    click(&mut h, "创建并回填");
    assert!(h.state().form.trigger.inline.is_none());
    assert_eq!(h.state().form.selected, source);
    let doc = h.state().editor.document().unwrap();
    let team =
        mission::decode_list(&doc.ini_text("Actions", &source), false).unwrap()[0][2].clone();
    assert_eq!(doc.ini_text(&team, "Name"), "北门增援");
    assert_eq!(mission::ids(doc, Kind::Team).len(), 1);
    assert_eq!(mission::ids(doc, Kind::Script).len(), 1);
    assert_eq!(mission::ids(doc, Kind::TaskForce).len(), 1);
    let state = h.state_mut();
    state.editor.history(false, &state.scene);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn personal_template_reopens_in_another_map_and_import_is_one_undo() {
    let store = tempfile::tempdir().unwrap();
    let mut source = workspace([1280., 900.]);
    source.state_mut().form.trigger.reuse.store.root = store.path().into();
    source.run();
    let unchanged = bytes(&source);
    click(&mut source, "复用与模板");
    replace(&mut source, "模板名称", "开场胜利模板");
    click(&mut source, "保存当前逻辑为模板");
    assert_eq!(bytes(&source), unchanged);
    assert_eq!(
        source
            .state()
            .form
            .trigger
            .reuse
            .store
            .list()
            .unwrap()
            .0
            .len(),
        1
    );
    cleanup(source);
    let mut dest = workspace([1280., 900.]);
    dest.state_mut().form.trigger.reuse.store.root = store.path().into();
    {
        let state = dest.state_mut();
        authoring::delete(
            state.editor.document_mut_for_test().unwrap(),
            &state.form.selected,
        )
        .unwrap();
        state.editor.commit(&state.scene, "empty destination");
        state.form.selected.clear();
        state.form.load(&state.editor);
    }
    dest.run();
    let before = bytes(&dest);
    click(&mut dest, "复用与模板");
    click(&mut dest, "预览模板");
    for node in dest.get_all_by_label("沿用原值") {
        node.click();
    }
    dest.run();
    #[cfg(feature = "ui-test-video")]
    dest.render()
        .unwrap()
        .save(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/trigger-workspace/template-import.png"),
        )
        .unwrap();
    click(&mut dest, "导入为新触发器");
    assert_eq!(
        mission::ids(dest.state().editor.document().unwrap(), Kind::Trigger).len(),
        1,
        "{}",
        dest.state().form.trigger.reuse.message
    );
    let state = dest.state_mut();
    state.editor.history(false, &state.scene);
    assert_eq!(bytes(&dest), before);
    cleanup(dest);
}

#[test]
fn narrow_inline_dialog_keeps_create_and_cancel_visible() {
    let mut h = workspace([580., 700.]);
    select_action(&mut h, 56);
    h.get_by_label("新建关联定义").scroll_to_me();
    h.run();
    click(&mut h, "新建关联定义");
    let before = bytes(&h);
    let rect = h
        .get_by_role_and_label(egui::accesskit::Role::Button, "创建并回填")
        .rect();
    assert!(
        rect.height() >= CONTROL_HEIGHT && rect.bottom() < 680.,
        "{rect:?}"
    );
    #[cfg(feature = "ui-test-video")]
    h.render()
        .unwrap()
        .save(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/trigger-workspace/inline-create-narrow.png"),
        )
        .unwrap();
    click(&mut h, "取消");
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn manual_import_mapping_persists_until_confirmed_and_edits_require_reconfirmation() {
    let mut h = workspace([1280., 900.]);
    let package = mission::portable::Package::export(
        h.state().editor.document().unwrap(),
        &h.state().form.selected,
    )
    .unwrap();
    h.state_mut()
        .form
        .trigger
        .reuse
        .load(&package.to_bytes().unwrap())
        .unwrap();
    h.run();
    click(&mut h, "复用与模板");
    let before = bytes(&h);
    replace(&mut h, "目标引用", "Neutral");
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "目标引用")
            .value()
            .as_deref(),
        Some("Neutral")
    );
    assert!(
        h.get_by_label("导入为新触发器")
            .accesskit_node()
            .is_disabled()
    );
    click(&mut h, "确认映射");
    assert!(
        !h.get_by_label("导入为新触发器")
            .accesskit_node()
            .is_disabled()
    );
    replace(&mut h, "目标引用", "Special");
    assert!(
        h.get_by_label("导入为新触发器")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "目标引用")
            .value()
            .as_deref(),
        Some("Special")
    );
    assert_eq!(bytes(&h), before);
    click(&mut h, "确认映射");
    click(&mut h, "导入为新触发器");
    let state = h.state();
    let doc = state.editor.document().unwrap();
    assert_eq!(
        mission::csv(&doc.ini_text("Triggers", &state.form.selected))[0],
        "Special"
    );
    let state = h.state_mut();
    state.editor.history(false, &state.scene);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[path = "scenarios.rs"]
mod scenarios;

#[path = "browser_tests.rs"]
mod browser_tests;

#[path = "ui_audit_tests.rs"]
mod ui_audit_tests;

#[test]
fn classic_layout_switch_and_edit() {
    for size in [[1280., 900.], [760., 800.], [580., 700.]] {
        let mut h = workspace(size);
        let before = bytes(&h);
        h.run();
        click(&mut h, "经典布局");
        assert!(h.state().form.classic_layout);
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "当前触发");
        h.get_by_label("事件列表");
        h.get_by_label("行为列表");
        assert_eq!(before, bytes(&h));
        #[cfg(feature = "ui-test-video")]
        {
            let root =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/trigger-workspace");
            std::fs::create_dir_all(&root).unwrap();
            h.render()
                .unwrap()
                .save(root.join(format!("classic-{}.png", size[0])))
                .unwrap();
        }
        replace(&mut h, "触发器名称", "Classic");
        click(&mut h, "默认布局");
        assert!(!h.state().form.classic_layout);
        let state = h.state();
        let doc = state.editor.document().unwrap();
        assert_eq!(
            mission::csv(&doc.ini_text("Triggers", &state.form.selected))[2],
            "Classic"
        );
        let state = h.state_mut();
        state.editor.history(false, &state.scene);
        assert_eq!(before, bytes(&h));
        cleanup(h);
    }
}

#[test]
fn classic_split_and_undo() {
    let mut h = workspace([1100., 850.]);
    let before = bytes(&h);
    let id = h.state().form.selected.clone();
    h.run();
    click(&mut h, "经典布局");
    click(&mut h, "拆分");
    let state = h.state();
    let doc = state.editor.document().unwrap();
    let new = &state.form.selected;
    assert_ne!(&id, new);
    assert_eq!(
        mission::decode_list(&doc.ini_text("Actions", &id), false).unwrap()[0],
        mission::action(53, new)
    );
    assert_eq!(mission::csv(&doc.ini_text("Triggers", new))[3], "1");
    assert_eq!(doc.ini_text("Events", new), "1,13,0,0");
    assert_eq!(
        mission::decode_list(&doc.ini_text("Actions", new), false).unwrap()[0][0],
        "67"
    );
    click(&mut h, "撤销");
    assert_eq!(before, bytes(&h));
    cleanup(h);
}

#[test]
fn classic_new_and_select_instructions() {
    use egui::accesskit::Role;
    let mut h = workspace([1080., 850.]);
    h.run();
    click(&mut h, "经典布局");
    click(&mut h, "新建");
    let id = h.state().form.selected.clone();
    for (index, label, choice) in [(0, "事件类型", "13 "), (1, "行为类型", "53 启用触发器")]
    {
        h.query_all_by_role_and_label(Role::Button, "添加")
            .nth(index)
            .unwrap()
            .click();
        h.run();
        h.get_by_role_and_label(Role::ComboBox, label).click();
        h.run();
        replace(&mut h, &format!("搜索{label}"), choice.trim());
        let title = if index == 0 {
            format!(
                "13 {}",
                crate::i18n::text(mission::schema::opcode(true, 13).unwrap().name)
            )
        } else {
            choice.to_owned()
        };
        h.get_by_label(&title).click();
        h.run();
    }
    let doc = h.state().editor.document().unwrap();
    for (key, code) in [("Events", "13"), ("Actions", "53")] {
        let rows = mission::decode_list(&doc.ini_text(key, &id), key == "Events").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], code);
    }
    let before = bytes(&h);
    replace(&mut h, "触发器名称", "Bad,Name");
    click(&mut h, "新建");
    assert_eq!(bytes(&h), before);
    assert_eq!(h.state().form.selected, id);
    click(&mut h, "取消本次输入");
    click(&mut h, "多开编辑器");
    assert_eq!(
        h.query_all_by_role_and_label(Role::ComboBox, "当前触发")
            .count(),
        2
    );
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn classic_repeat_mode_updates_all_linked_tags_and_split_inherits_it() {
    use egui::accesskit::Role;
    let mut h = workspace([1140., 860.]);
    let state = h.state_mut();
    let id = state.form.selected.clone();
    let doc = state.editor.document_mut_for_test().unwrap();
    doc.set_ini(
        "Tags",
        "TESTTAG",
        Some(format!("1,Other,{id}").into_bytes()),
    )
    .unwrap();
    state.editor.commit(&state.scene, "second tag");
    state.form.load(&state.editor);
    let before = bytes(&h);
    h.run();
    click(&mut h, "经典布局");
    h.get_by_role_and_label(Role::ComboBox, tr!(triggers.classic_all_tags))
        .click();
    h.run();
    h.get_by_label("2 - 任一满足，重复").click();
    h.run();
    let doc = h.state().editor.document().unwrap();
    let tags = authoring::tags(doc, &id);
    assert_eq!(tags.len(), 2);
    assert!(
        tags.iter()
            .all(|t| doc.ini_text("Tags", t).starts_with("2,"))
    );
    click(&mut h, "拆分");
    let state = h.state();
    let new = &state.form.selected;
    let doc = state.editor.document().unwrap();
    let rows = mission::decode_list(&doc.ini_text("Actions", new), false).unwrap();
    assert_eq!(rows[1], mission::action(54, new));
    assert!(
        doc.ini_text("Tags", &authoring::tags(doc, new)[0])
            .starts_with("2,")
    );
    click(&mut h, "撤销");
    assert_eq!(h.state().form.selected, id);
    click(&mut h, "撤销");
    assert_eq!(bytes(&h), before);
    cleanup(h);
}
