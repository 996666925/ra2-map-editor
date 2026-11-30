use super::*;

#[test]
fn each_of_eight_handles_wins_hit_testing_after_click_selection() {
    for edge in HANDLES {
        let ctx = egui::Context::default();
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
        let mut draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["A".into()],
            parts: vec![part(
                "A",
                "Button",
                &[
                    ("X", "100"),
                    ("Y", "100"),
                    ("Width", "120"),
                    ("Height", "60"),
                    ("Label", "Go"),
                ],
            )],
        };
        let mut selected = None;
        frame(&ctx, &mut draft, &mut selected, vec![], false);
        let body = egui::pos2(200.0, 170.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(body), button(body, true)],
            false,
        );
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![button(body, false)],
            false,
        );
        assert_eq!(selected, Some(0), "click selection {edge:?}");
        frame(&ctx, &mut draft, &mut selected, vec![], false);
        let rect = egui::Rect::from_min_size(egui::pos2(140.0, 140.0), egui::vec2(120.0, 60.0));
        let handle = handle_center(rect, edge);
        let delta = egui::vec2(edge[0] as f32 * 12.0, edge[1] as f32 * 8.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(handle), button(handle, true)],
            false,
        );
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(handle + delta)],
            false,
        );
        let width = number(&draft.parts[0], "Width", 1).unwrap() as f32;
        let height = number(&draft.parts[0], "Height", 1).unwrap() as f32;
        assert_eq!(
            width,
            120.0 + if edge[0] == 0 { 0.0 } else { 12.0 },
            "width {edge:?}"
        );
        assert_eq!(
            height,
            60.0 + if edge[1] == 0 { 0.0 } else { 8.0 },
            "height {edge:?}"
        );
        let screen = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(500.0, 400.0));
        assert_eq!(
            root_rect(&draft.parts[0], egui::vec2(width, height), screen, 1.0),
            resize_rect(rect, edge, delta, None),
            "bounds {edge:?}"
        );
    }
}

#[test]
fn child_drag_does_not_move_its_group_but_size_handles_change_own_dimensions() {
    let ctx = egui::Context::default();
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
    let mut group = part("Row", "Row", &[("Width", "150"), ("Height", "80")]);
    group.children.push("A".into());
    let mut child = part(
        "A",
        "Button",
        &[
            ("Width", "40"),
            ("Height", "20"),
            ("Label", "Go"),
            ("X", "999"),
            ("Y", "-42"),
            ("Hold", "BottomRight"),
            ("FutureField", "keep"),
        ],
    );
    child.parent = Some("Row".into());
    let mut draft = Draft {
        source_sections: Vec::new(),
        roots: vec!["Row".into()],
        parts: vec![group, child],
    };
    let original = draft.clone();
    let mut selected = Some(1);
    frame(&ctx, &mut draft, &mut selected, vec![], false);
    let pos = egui::pos2(55.0, 50.0);
    frame(
        &ctx,
        &mut draft,
        &mut selected,
        vec![egui::Event::PointerMoved(pos), button(pos, true)],
        false,
    );
    frame(
        &ctx,
        &mut draft,
        &mut selected,
        vec![egui::Event::PointerMoved(pos + egui::vec2(12.0, 0.0))],
        false,
    );
    assert_eq!(draft, original);
    frame(
        &ctx,
        &mut draft,
        &mut selected,
        vec![button(pos + egui::vec2(12.0, 0.0), false)],
        false,
    );
    selected = Some(1);
    frame(&ctx, &mut draft, &mut selected, vec![], false);
    let handle = egui::pos2(80.0, 60.0);
    frame(
        &ctx,
        &mut draft,
        &mut selected,
        vec![egui::Event::PointerMoved(handle), button(handle, true)],
        false,
    );
    frame(
        &ctx,
        &mut draft,
        &mut selected,
        vec![egui::Event::PointerMoved(handle + egui::vec2(15.0, 10.0))],
        false,
    );
    assert_eq!(field(&draft.parts[1], "Width"), Some("55"));
    assert_eq!(field(&draft.parts[1], "Height"), Some("30"));
    for key in ["X", "Y", "Hold", "FutureField"] {
        assert_eq!(field(&draft.parts[1], key), field(&original.parts[1], key));
    }
    assert_eq!(draft.parts[0], original.parts[0]);
    let end = handle + egui::vec2(22.0, 14.0);
    frame(
        &ctx,
        &mut draft,
        &mut selected,
        vec![egui::Event::PointerMoved(end), button(end, false)],
        false,
    );
    assert_eq!(field(&draft.parts[1], "Width"), Some("62"));
    assert_eq!(field(&draft.parts[1], "Height"), Some("34"));
    for key in ["X", "Y", "Hold", "FutureField"] {
        assert_eq!(field(&draft.parts[1], key), field(&original.parts[1], key));
    }
    assert_eq!(draft.parts[0], original.parts[0]);
    assert!(!preview_gesture_active(&ctx));
    let id = egui::Id::unique(("map-interface-preview-resize", 1_usize, 4_usize)).with("origin");
    assert!(ctx.data(|d| d.get_temp::<Gesture>(id)).is_none());
}

#[test]
fn all_eight_handles_apply_release_frame_endpoint_before_clearing_snapshot() {
    let screen = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(500.0, 400.0));
    for scale in [1.0, 1.5] {
        for (slot, edge) in HANDLES.into_iter().enumerate() {
            let ctx = egui::Context::default();
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
            let mut draft = Draft {
                source_sections: Vec::new(),
                roots: vec!["A".into()],
                parts: vec![part(
                    "A",
                    "Button",
                    &[
                        ("X", "100"),
                        ("Y", "100"),
                        ("Width", "120"),
                        ("Height", "60"),
                        ("Label", "Go"),
                        ("FutureField", "keep"),
                    ],
                )],
            };
            let mut selected = Some(0);
            let bounds = root_rect(&draft.parts[0], egui::vec2(120.0, 60.0), screen, scale);
            let press = handle_center(bounds, edge);
            frame_scaled(&ctx, &mut draft, &mut selected, vec![], false, scale);
            frame_scaled(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(press), button(press, true)],
                false,
                scale,
            );
            let step = egui::vec2(edge[0] as f32 * 9.0, edge[1] as f32 * 7.0) * scale;
            frame_scaled(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(press + step)],
                false,
                scale,
            );
            assert!(preview_gesture_active(&ctx), "handle {edge:?} at {scale}");
            let delta = egui::vec2(edge[0] as f32 * 23.0, edge[1] as f32 * 17.0);
            let end = press + delta * scale;
            frame_scaled(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(end), button(end, false)],
                false,
                scale,
            );
            let size = egui::vec2(
                120.0 + if edge[0] == 0 { 0.0 } else { 23.0 },
                60.0 + if edge[1] == 0 { 0.0 } else { 17.0 },
            );
            let origin = egui::vec2(
                100.0 + if edge[0] < 0 { -23.0 } else { 0.0 },
                100.0 + if edge[1] < 0 { -17.0 } else { 0.0 },
            );
            assert_eq!(preview_size(&draft, 0, 0), size, "size {edge:?} at {scale}");
            assert_eq!(
                root_rect(&draft.parts[0], size, screen, scale),
                egui::Rect::from_min_size(screen.min + origin * scale, size * scale),
                "release bounds {edge:?} at {scale}"
            );
            assert_eq!(field(&draft.parts[0], "FutureField"), Some("keep"));
            assert!(!preview_gesture_active(&ctx));
            let id =
                egui::Id::unique(("map-interface-preview-resize", 0_usize, slot)).with("origin");
            assert!(ctx.data(|d| d.get_temp::<Gesture>(id)).is_none());
            let released = draft.clone();
            frame_scaled(&ctx, &mut draft, &mut selected, vec![], false, scale);
            assert_eq!(draft, released, "no replay after handle release");
        }
    }
}
