use super::*;
use egui_kittest::kittest::Queryable as _;

fn rows() -> Vec<Vec<String>> {
    [10, 20, 30]
        .into_iter()
        .map(|seconds| {
            let mut row = mission::schema::row(true, 13).unwrap();
            row[2] = seconds.to_string();
            row
        })
        .collect()
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}

struct Workspace {
    doc: MapDocument,
    scene: MapScene,
    logic: LogicState,
    value: String,
    text: String,
    target: Option<Target>,
}
type Harness = egui_kittest::Harness<'static, Workspace>;

fn harness(width: f32) -> Harness {
    let doc = ra2_map_document::test_support::document();
    let scene = crate::test_support::terrain_scene();
    let mut logic = LogicState::default();
    logic.select_record(1, "FIRST");
    egui_kittest::Harness::<Workspace>::builder()
        .with_size([width, 800.])
        .with_accessibility_check(false)
        // This is a keyboard test, independent of installed full-width symbol fonts.
        .allow_missing_glyphs()
        .with_max_steps(24)
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(
            |ui, state| {
                ui.text_edit_singleline(&mut state.text)
                    .accessible_name("outside text");
                let mut pick = None;
                state.target = show(
                    ui,
                    true,
                    &mut state.value,
                    &state.doc,
                    &state.scene,
                    &mut pick,
                    &mut state.logic,
                );
            },
            Workspace {
                doc,
                scene,
                logic,
                value: mission::encode_list(&rows()),
                text: "ordinary text".into(),
                target: None,
            },
        )
}

fn click(h: &mut Harness, label: &str) {
    h.get_by_label(label).click();
    h.run();
}

fn press(h: &mut Harness, key: egui::Key, modifiers: egui::Modifiers) {
    h.key_press_modifiers(modifiers, key);
    h.run();
}

fn contents(h: &Harness) -> Vec<Vec<String>> {
    mission::decode_list(&h.state().value, true).unwrap()
}

#[test]
fn keyboard_mapping_supports_control_command_semantic_events_and_exact_modifiers() {
    for modifiers in [
        egui::Modifiers::CTRL,
        egui::Modifiers::COMMAND,
        egui::Modifiers::MAC_CMD,
    ] {
        for (key_code, command) in [
            (egui::Key::C, Command::Copy),
            (egui::Key::V, Command::Paste),
            (egui::Key::D, Command::Duplicate),
        ] {
            assert_eq!(keyboard_event(&key(key_code, modifiers)), Some(command));
        }
    }
    assert_eq!(keyboard_event(&egui::Event::Copy), Some(Command::Copy));
    assert_eq!(
        keyboard_event(&egui::Event::Paste("text".into())),
        Some(Command::Paste)
    );
    assert_eq!(
        keyboard_event(&key(egui::Key::Delete, egui::Modifiers::NONE)),
        Some(Command::Delete)
    );
    assert_eq!(
        keyboard_event(&key(egui::Key::ArrowUp, egui::Modifiers::ALT)),
        Some(Command::MoveUp)
    );
    assert_eq!(
        keyboard_event(&key(egui::Key::ArrowDown, egui::Modifiers::ALT)),
        Some(Command::MoveDown)
    );
    for event in [
        key(egui::Key::D, egui::Modifiers::NONE),
        key(
            egui::Key::C,
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        ),
        key(
            egui::Key::V,
            egui::Modifiers::COMMAND | egui::Modifiers::ALT,
        ),
        key(egui::Key::Delete, egui::Modifiers::SHIFT),
        key(egui::Key::ArrowUp, egui::Modifiers::NONE),
        egui::Event::Cut,
    ] {
        assert_eq!(keyboard_event(&event), None);
    }
}

#[test]
fn shared_commands_copy_checked_in_order_clone_only_current_and_clear_old_checks() {
    let doc = ra2_map_document::test_support::document();
    let mut state = LogicState::default();
    let mut rows = rows();
    let mut selected = 1;
    state.checked[0] = BTreeSet::from([2, 0]);
    assert!(!apply_command(
        Command::Copy,
        true,
        &mut rows,
        &mut selected,
        &doc,
        &mut state
    ));
    assert_eq!(
        state.clipboard.as_ref().unwrap().rows,
        vec![rows[0].clone(), rows[2].clone()]
    );
    assert_eq!(state.checked[0], BTreeSet::from([0, 2]));
    assert!(apply_command(
        Command::Duplicate,
        true,
        &mut rows,
        &mut selected,
        &doc,
        &mut state
    ));
    assert_eq!(
        rows.iter().map(|r| r[2].as_str()).collect::<Vec<_>>(),
        ["10", "20", "20", "30"]
    );
    assert_eq!(selected, 2);
    assert!(state.checked[0].is_empty());
    state.checked[0] = BTreeSet::from([0, 3]);
    assert!(apply_command(
        Command::Delete,
        true,
        &mut rows,
        &mut selected,
        &doc,
        &mut state
    ));
    assert_eq!(rows.len(), 2);
    assert_eq!(selected, 1);
    assert!(state.checked[0].is_empty());
}

#[test]
fn reorder_identical_rows_still_clears_checks_and_boundaries_are_noops() {
    let doc = ra2_map_document::test_support::document();
    let mut state = LogicState::default();
    let mut rows = vec![rows()[0].clone(); 2];
    let original = rows.clone();
    let mut selected = 1;
    state.checked[0].insert(1);
    assert!(apply_command(
        Command::MoveUp,
        true,
        &mut rows,
        &mut selected,
        &doc,
        &mut state
    ));
    assert_eq!(rows, original);
    assert_eq!(selected, 0);
    assert!(state.checked[0].is_empty());
    state.checked[0].insert(0);
    assert!(!apply_command(
        Command::MoveUp,
        true,
        &mut rows,
        &mut selected,
        &doc,
        &mut state
    ));
    assert_eq!(state.checked[0], BTreeSet::from([0]));
    assert!(apply_command(
        Command::MoveDown,
        true,
        &mut rows,
        &mut selected,
        &doc,
        &mut state
    ));
    assert_eq!(selected, 1);
    assert!(state.checked[0].is_empty());
    assert!(!apply_command(
        Command::MoveDown,
        true,
        &mut rows,
        &mut selected,
        &doc,
        &mut state
    ));
}

#[test]
fn shared_paste_enforces_kind_limit_and_preserves_clipboard_across_triggers() {
    let doc = ra2_map_document::test_support::document();
    let mut state = LogicState::default();
    state.select_record(1, "FIRST");
    let mut source = rows();
    let mut selected = 1;
    apply_command(
        Command::Copy,
        true,
        &mut source,
        &mut selected,
        &doc,
        &mut state,
    );
    state.checked[0].insert(0);
    state.select_record(1, "SECOND");
    assert!(state.clipboard.is_some());
    assert!(state.checked[0].is_empty());
    let mut destination = Vec::new();
    assert!(!apply_command(
        Command::Paste,
        false,
        &mut destination,
        &mut selected,
        &doc,
        &mut state
    ));
    assert!(apply_command(
        Command::Paste,
        true,
        &mut destination,
        &mut selected,
        &doc,
        &mut state
    ));
    assert_eq!(destination, vec![source[1].clone()]);
    let mut full = vec![source[0].clone(); 40];
    assert!(!apply_command(
        Command::Paste,
        true,
        &mut full,
        &mut selected,
        &doc,
        &mut state
    ));
    assert!(!apply_command(
        Command::Duplicate,
        true,
        &mut full,
        &mut selected,
        &doc,
        &mut state
    ));
    assert_eq!(full.len(), 40);
    state.select_record(2, "SECOND");
    assert!(state.clipboard.is_none());
}

#[test]
fn copying_a_pasted_row_retains_non_utf8_tokens() {
    let mut doc = ra2_map_document::test_support::document();
    doc.set_ini("Events", "FIRST", Some(b"1,60,2,0,\xd6\xd0".to_vec()))
        .unwrap();
    let mut state = LogicState::default();
    state.select_record(1, "FIRST");
    let mut source = mission::decode_list(&doc.ini_text("Events", "FIRST"), true).unwrap();
    let mut selected = 0;
    apply_command(
        Command::Copy,
        true,
        &mut source,
        &mut selected,
        &doc,
        &mut state,
    );
    state.select_record(1, "SECOND");
    let mut pasted = Vec::new();
    apply_command(
        Command::Paste,
        true,
        &mut pasted,
        &mut selected,
        &doc,
        &mut state,
    );
    apply_command(
        Command::Copy,
        true,
        &mut pasted,
        &mut selected,
        &doc,
        &mut state,
    );
    assert!(
        state
            .clipboard
            .as_ref()
            .unwrap()
            .raw_tokens
            .contains(&b"\xd6\xd0".to_vec())
    );
    state.select_record(1, "THIRD");
    let mut again = Vec::new();
    apply_command(
        Command::Paste,
        true,
        &mut again,
        &mut selected,
        &doc,
        &mut state,
    );
    assert_eq!(
        state.preserve_pasted_bytes("Events", mission::encode_list(&again).as_bytes()),
        b"1,60,2,0,\xd6\xd0"
    );
}

#[test]
fn focused_summary_keyboard_copy_paste_duplicate_move_and_delete_work_on_both_layouts() {
    for width in [520., 1000.] {
        let mut h = harness(width);
        h.run();
        click(&mut h, "编辑第 2 项");
        assert_eq!(h.state().logic.selected[0], 1);
        assert!(!h.ctx.text_edit_focused());
        press(&mut h, egui::Key::C, egui::Modifiers::COMMAND);
        assert_eq!(
            h.state().logic.clipboard.as_ref().unwrap().rows,
            vec![rows()[1].clone()]
        );
        press(&mut h, egui::Key::V, egui::Modifiers::COMMAND);
        assert_eq!(contents(&h).len(), 4);
        assert_eq!(h.state().logic.selected[0], 2);
        press(&mut h, egui::Key::D, egui::Modifiers::COMMAND);
        assert_eq!(contents(&h).len(), 5);
        assert_eq!(h.state().logic.selected[0], 3);
        press(&mut h, egui::Key::ArrowUp, egui::Modifiers::ALT);
        assert_eq!(h.state().logic.selected[0], 2);
        press(&mut h, egui::Key::ArrowDown, egui::Modifiers::ALT);
        assert_eq!(h.state().logic.selected[0], 3);
        press(&mut h, egui::Key::Delete, egui::Modifiers::NONE);
        assert_eq!(contents(&h).len(), 4);
        assert_eq!(h.state().logic.selected[0], 3);
        // Focus recovery makes the next structural shortcut work without another click.
        press(&mut h, egui::Key::Delete, egui::Modifiers::NONE);
        assert_eq!(contents(&h).len(), 3);
    }
}

#[test]
fn list_shortcuts_do_not_run_without_row_focus_or_while_a_textbox_is_editing() {
    let mut h = harness(1000.);
    h.run();
    let before = h.state().value.clone();
    press(&mut h, egui::Key::D, egui::Modifiers::COMMAND);
    assert_eq!(h.state().value, before);
    click(&mut h, "编辑第 2 项");
    press(&mut h, egui::Key::C, egui::Modifiers::COMMAND);
    h.get_by_label("outside text").focus();
    h.run();
    assert!(h.ctx.text_edit_focused());
    for (key, modifiers) in [
        (egui::Key::C, egui::Modifiers::COMMAND),
        (egui::Key::V, egui::Modifiers::COMMAND),
        (egui::Key::D, egui::Modifiers::COMMAND),
        (egui::Key::Delete, egui::Modifiers::NONE),
        (egui::Key::ArrowUp, egui::Modifiers::ALT),
        (egui::Key::ArrowDown, egui::Modifiers::ALT),
    ] {
        press(&mut h, key, modifiers);
        assert_eq!(h.state().value, before);
        assert!(h.ctx.text_edit_focused());
    }
    // Semantic clipboard events must remain available to the text widget too.
    h.ctx
        .input_mut(|input| input.events.push(egui::Event::Paste("pasted text".into())));
    assert!(keyboard_commands(&h.ctx, &[]).is_empty());
    assert!(h.ctx.input(|input| {
        input
            .events
            .iter()
            .any(|event| matches!(event, egui::Event::Paste(_)))
    }));
}

#[test]
fn toolbar_buttons_keep_existing_behavior_and_clear_positional_checks() {
    let mut h = harness(1000.);
    h.run();
    h.state_mut().logic.checked[0] = BTreeSet::from([0, 2]);
    click(&mut h, "复制选中");
    assert_eq!(h.state().logic.clipboard.as_ref().unwrap().rows.len(), 2);
    click(&mut h, "粘贴到此处");
    assert_eq!(contents(&h).len(), 5);
    assert!(h.state().logic.checked[0].is_empty());
    h.state_mut().logic.checked[0] = BTreeSet::from([0, 4]);
    click(&mut h, "删除选中");
    assert_eq!(contents(&h).len(), 3);
    assert!(h.state().logic.checked[0].is_empty());
    click(&mut h, "复制");
    assert_eq!(contents(&h).len(), 4);
    click(&mut h, "删除此项");
    assert_eq!(contents(&h).len(), 3);
}

#[test]
fn native_clipboard_events_and_key_events_are_consumed_only_once_with_row_focus() {
    let ctx = egui::Context::default();
    let mut ids = Vec::new();
    let mut checked = BTreeSet::new();
    let mut selected = 0;
    let rows = rows();
    let mut commands = Vec::new();
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        ids = list(
            ui,
            &rows,
            true,
            &mut selected,
            &mut checked,
            ListLayout {
                height: 200.,
                compact: false,
                focus_selected: true,
                scope: egui::Id::unique("keyboard-test-list"),
            },
        );
    });
    let events = vec![
        key(egui::Key::C, egui::Modifiers::COMMAND),
        egui::Event::Copy,
        key(egui::Key::V, egui::Modifiers::COMMAND),
        egui::Event::Paste("ignored OS text".into()),
        key(egui::Key::Q, egui::Modifiers::NONE),
    ];
    let _ = crate::test_support::run_ui(
        &ctx,
        egui::RawInput {
            events,
            ..Default::default()
        },
        |ui| {
            ids = list(
                ui,
                &rows,
                true,
                &mut selected,
                &mut checked,
                ListLayout {
                    height: 200.,
                    compact: false,
                    focus_selected: false,
                    scope: egui::Id::unique("keyboard-test-list"),
                },
            );
            commands.extend(keyboard_commands(ui.ctx(), &ids));
            assert!(keyboard_commands(ui.ctx(), &ids).is_empty());
            assert!(ui.input(|input| input.events.iter().any(|event| matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Q,
                    ..
                }
            ))));
        },
    );
    assert_eq!(commands, [Command::Copy, Command::Paste]);
}

#[test]
fn checkbox_focus_and_native_clipboard_events_use_the_same_multiselection() {
    let mut h = harness(1000.);
    h.run();
    click(&mut h, "编辑第 2 项");
    click(&mut h, "选择第 1 项");
    click(&mut h, "选择第 3 项");
    assert_eq!(h.state().logic.selected[0], 1);
    h.event(egui::Event::Copy);
    h.run();
    assert_eq!(
        h.state().logic.clipboard.as_ref().unwrap().rows,
        vec![rows()[0].clone(), rows()[2].clone()]
    );
    h.event(egui::Event::Paste("unrelated OS clipboard text".into()));
    h.run();
    assert_eq!(
        contents(&h)
            .iter()
            .map(|row| row[2].as_str())
            .collect::<Vec<_>>(),
        ["10", "20", "10", "30", "30"]
    );
    assert!(h.state().logic.checked[0].is_empty());
    assert_eq!(h.state().logic.selected[0], 2);
}

#[test]
fn inspector_text_edit_keeps_native_paste_and_never_invokes_list_structure_commands() {
    let mut h = harness(1000.);
    h.run();
    click(&mut h, "编辑第 2 项");
    press(&mut h, egui::Key::C, egui::Modifiers::COMMAND);
    click(&mut h, "全部原始字段");
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "字段 2")
        .focus();
    h.run();
    assert!(h.ctx.text_edit_focused());
    for (key, modifiers) in [
        (egui::Key::D, egui::Modifiers::COMMAND),
        (egui::Key::ArrowUp, egui::Modifiers::ALT),
        (egui::Key::ArrowDown, egui::Modifiers::ALT),
        (egui::Key::Delete, egui::Modifiers::NONE),
    ] {
        press(&mut h, key, modifiers);
        assert_eq!(contents(&h).len(), 3);
        assert_eq!(h.state().logic.selected[0], 1);
        assert!(h.ctx.text_edit_focused());
    }
    h.event(egui::Event::Paste("456".into()));
    h.run();
    assert_eq!(contents(&h).len(), 3);
    assert!(contents(&h)[1][2].contains("456"));
    assert_eq!(
        h.state().logic.clipboard.as_ref().unwrap().rows,
        vec![rows()[1].clone()]
    );
}
