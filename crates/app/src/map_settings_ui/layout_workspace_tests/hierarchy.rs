use super::*;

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
            draft.parts.push(crate::map_ui_layout::Part::new(
                name,
                vec![
                    ("Type".into(), "Text".into()),
                    ("Label".into(), "item".into()),
                ],
            ));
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
