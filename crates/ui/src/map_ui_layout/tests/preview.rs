use super::*;

#[test]
fn preview_groups_use_child_sizes_gaps_and_wrap_width() {
    let draft = Draft {
        source_sections: Vec::new(),
        roots: vec!["Row".into()],
        parts: vec![
            Part {
                name: "Row".into(),
                source_name: None,
                parent: None,
                fields: vec![
                    ("Type".into(), "Row".into()),
                    ("Width".into(), "90".into()),
                    ("Gap".into(), "4".into()),
                ],
                children: vec!["A".into(), "B".into(), "C".into()],
                raw_fields: Vec::new(),
            },
            Part {
                name: "A".into(),
                source_name: None,
                parent: Some("Row".into()),
                fields: vec![
                    ("Type".into(), "Text".into()),
                    ("Width".into(), "40".into()),
                    ("Height".into(), "12".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
            Part {
                name: "B".into(),
                source_name: None,
                parent: Some("Row".into()),
                fields: vec![
                    ("Type".into(), "Button".into()),
                    ("Width".into(), "40".into()),
                    ("Height".into(), "12".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
            Part {
                name: "C".into(),
                source_name: None,
                parent: Some("Row".into()),
                fields: vec![
                    ("Type".into(), "Text".into()),
                    ("Width".into(), "50".into()),
                    ("Height".into(), "12".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
        ],
    };
    let (children, extent) = preview_group_children(&draft, 0, 0);
    assert_eq!(extent, egui::vec2(84.0, 28.0));
    assert_eq!(preview_size(&draft, 0, 0), egui::vec2(90.0, 28.0));
    assert_eq!(
        children[0].1,
        egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(40.0, 12.0))
    );
    assert_eq!(
        children[1].1,
        egui::Rect::from_min_size(egui::pos2(44.0, 0.0), egui::vec2(40.0, 12.0))
    );
    assert_eq!(
        children[2].1,
        egui::Rect::from_min_size(egui::pos2(0.0, 16.0), egui::vec2(50.0, 12.0))
    );
}

#[test]
fn preview_zoom_keeps_pointer_anchor_and_clamps_pan_to_screen_edges() {
    let center = egui::pos2(500.0, 400.0);
    let pointer = egui::pos2(300.0, 250.0);
    let pan = preview_zoom_pan(center, pointer, egui::Vec2::ZERO, 1.0, 2.0);
    let content_point = center + pan + (pointer - center) * 2.0;
    assert_eq!(content_point, pointer);

    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0));
    assert_eq!(
        clamp_preview_pan(egui::vec2(999.0, -999.0), bounds, 100.0, 100.0, 1.0, 2.0),
        egui::vec2(50.0, -50.0)
    );
    assert_eq!(
        clamp_preview_pan(egui::vec2(20.0, -20.0), bounds, 100.0, 100.0, 1.0, 1.0),
        egui::Vec2::ZERO
    );
}

#[test]
fn preview_grid_snapping_and_anchor_aware_resize_are_predictable() {
    assert_eq!(snap_to_grid(11.0, 8.0), 8.0);
    assert_eq!(snap_to_grid(12.1, 8.0), 16.0);
    assert_eq!(snap_to_grid(-12.1, 8.0), -16.0);
    assert_eq!(snap_to_grid(12.1, 0.0), 12.0);
}

#[test]
fn preview_canvas_zoom_pan_and_fit_controls_work_in_compact_layout() {
    use egui_kittest::kittest::Queryable as _;

    let mut harness = egui_kittest::Harness::<Draft>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_accessibility_check(false)
        .with_size([420.0, 500.0])
        .build_ui_state(
            |ui, draft| {
                show_preview(ui, draft, None);
            },
            Draft::default(),
        );
    harness.run();

    let canvas_center = egui::pos2(210.0, 300.0);
    harness.hover_at(canvas_center);
    harness.run();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 120.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run();
    let zoom = harness
        .ctx
        .data(|data| data.get_temp::<f32>(egui::Id::unique(PREVIEW_ZOOM_ID)))
        .unwrap();
    assert!(zoom > 1.0);

    harness.ctx.data_mut(|data| {
        data.insert_temp(egui::Id::unique(PREVIEW_ZOOM_ID), 2.0_f32);
        data.insert_temp(egui::Id::unique(PREVIEW_PAN_ID), egui::Vec2::ZERO);
    });
    harness.run();
    harness.hover_at(canvas_center);
    harness.run();
    harness.event(egui::Event::PointerButton {
        pos: canvas_center,
        button: egui::PointerButton::Middle,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run();
    let pan_to = canvas_center + egui::vec2(48.0, 32.0);
    harness.hover_at(pan_to);
    harness.run();
    harness.event(egui::Event::PointerButton {
        pos: pan_to,
        button: egui::PointerButton::Middle,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run();
    let pan = harness
        .ctx
        .data(|data| data.get_temp::<egui::Vec2>(egui::Id::unique(PREVIEW_PAN_ID)))
        .unwrap();
    assert_eq!(pan, egui::vec2(48.0, 32.0));

    harness.get_by_label("适合窗口").click();
    harness.run();
    assert_eq!(
        harness
            .ctx
            .data(|data| data.get_temp::<f32>(egui::Id::unique(PREVIEW_ZOOM_ID))),
        Some(1.0)
    );
    assert_eq!(
        harness
            .ctx
            .data(|data| data.get_temp::<egui::Vec2>(egui::Id::unique(PREVIEW_PAN_ID))),
        Some(egui::Vec2::ZERO)
    );
}

#[test]
fn preview_arrow_keys_nudge_selected_component_in_logical_pixels() {
    let draft = Draft {
        source_sections: Vec::new(),
        roots: vec!["Score".into()],
        parts: vec![Part {
            name: "Score".into(),
            source_name: None,
            parent: None,
            fields: vec![
                ("Type".into(), "Text".into()),
                ("Label".into(), "Kills".into()),
            ],
            children: Vec::new(),
            raw_fields: Vec::new(),
        }],
    };
    let mut harness = egui_kittest::Harness::<Draft>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_accessibility_check(false)
        .with_size([1000.0, 760.0])
        .build_ui_state(
            |ui, draft| {
                show_preview(ui, draft, None);
            },
            draft,
        );
    harness.run();
    set_selected_part(&harness.ctx, Some(0));
    harness.hover_at(egui::pos2(500.0, 400.0));
    harness.run();
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    assert_eq!(field(&harness.state().parts[0], "X"), Some("1"));
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowDown);
    harness.run();
    assert_eq!(field(&harness.state().parts[0], "Y"), Some("8"));
}
