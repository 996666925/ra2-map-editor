use super::*;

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
