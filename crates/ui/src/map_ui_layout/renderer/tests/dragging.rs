use super::*;

#[test]
fn anchor_conversion_after_drag_matches_integer_layout_at_all_scales_and_sizes() {
    let anchors = [
        "TopLeft",
        "Top",
        "TopRight",
        "Left",
        "Middle",
        "Right",
        "BottomLeft",
        "Bottom",
        "BottomRight",
    ];
    for screen_size in [
        egui::vec2(800., 600.),
        egui::vec2(1280., 720.),
        egui::vec2(1025., 769.),
    ] {
        for size_fields in [
            vec![],
            vec![("Width", "161"), ("Height", "65")],
            vec![("Width", "1500"), ("Height", "901")],
        ] {
            for old in anchors {
                for new in anchors {
                    for scale in [0.65, 1., 2.5] {
                        let mut original = part("Card", "Button", &size_fields);
                        original.fields.extend([
                            ("Hold".into(), old.into()),
                            ("Label".into(), "测试".into()),
                            ("Future".into(), "keep".into()),
                        ]);
                        let draft = Draft {
                            parts: vec![original.clone()],
                            ..Default::default()
                        };
                        let size = preview_size(&draft, 0, 0);
                        let screen =
                            egui::Rect::from_min_size(egui::pos2(51., 73.), screen_size * scale);
                        let rect = root_rect(&original, size, screen, scale);
                        let start = Gesture::new(&original, rect, screen, scale);
                        move_from_start(&mut original, &start, egui::vec2(37., -19.), None);
                        let before = root_rect(&original, size, screen, scale);
                        let mut updated = original.clone();
                        assert_eq!(
                            change_anchor(&mut updated, new, size, screen_size),
                            old != new
                        );
                        let after = root_rect(&updated, size, screen, scale);
                        assert!(
                            (before.min - after.min).length() < 0.01,
                            "{old} -> {new}, {screen_size:?}, {size:?}, {scale}"
                        );
                        for key in ["Width", "Height", "Label", "Future"] {
                            assert_eq!(field(&updated, key), field(&original, key));
                        }
                        let unchanged = updated.clone();
                        assert!(!change_anchor(&mut updated, new, size, screen_size));
                        assert_eq!(updated, unchanged);
                    }
                }
            }
        }
    }
}

#[test]
fn drag_and_resize_use_start_snapshot_preserve_fields_and_restore_implicit_geometry() {
    let original = part(
        "A",
        "Bar",
        &[
            ("Hold", "BottomRight"),
            ("X", "0010"),
            ("Color", "9,8,7"),
            ("FutureField", "keep"),
        ],
    );
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 400.0));
    let rect = root_rect(&original, egui::vec2(100.0, 8.0), screen, 1.0);
    let start = Gesture::new(&original, rect, screen, 1.0);
    let mut edited = original.clone();
    move_from_start(&mut edited, &start, egui::vec2(12.0, 0.0), None);
    move_from_start(&mut edited, &start, egui::vec2(20.0, 0.0), None);
    assert_eq!(field(&edited, "X"), Some("-10"));
    assert_eq!(field(&edited, "Y"), None);
    move_from_start(&mut edited, &start, egui::Vec2::ZERO, None);
    assert_eq!(edited, original);
    for edge in HANDLES {
        edited = original.clone();
        resize_from_start(&mut edited, &start, edge, egui::vec2(7.0, 5.0), None, true);
        let size = egui::vec2(
            number(&edited, "Width", 1).unwrap_or(100) as f32,
            number(&edited, "Height", 1).unwrap_or(8) as f32,
        );
        assert_eq!(
            root_rect(&edited, size, screen, 1.0),
            resize_rect(rect, edge, egui::vec2(7.0, 5.0), None)
        );
        assert_eq!(field(&edited, "FutureField"), Some("keep"));
        assert_eq!(field(&edited, "Color"), Some("9,8,7"));
        resize_from_start(&mut edited, &start, edge, egui::Vec2::ZERO, None, true);
        assert_eq!(edited, original);
    }
}

#[test]
fn pointer_drag_and_resize_continue_across_frames_without_accumulation_or_rebound() {
    let ctx = egui::Context::default();
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
    let mut draft = Draft {
        source_sections: Vec::new(),
        roots: vec!["A".into()],
        parts: vec![part(
            "A",
            "Button",
            &[
                ("Label", "Go"),
                ("Width", "100"),
                ("Height", "40"),
                ("FutureField", "keep"),
            ],
        )],
    };
    let mut selected = Some(0);
    frame(&ctx, &mut draft, &mut selected, vec![], false);
    let start = egui::pos2(70.0, 60.0);
    frame(
        &ctx,
        &mut draft,
        &mut selected,
        vec![egui::Event::PointerMoved(start), button(start, true)],
        false,
    );
    for dx in [12.0, 23.0, 23.0, 35.0] {
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(start + egui::vec2(dx, 0.0))],
            false,
        );
        assert_eq!(field(&draft.parts[0], "X"), Some(dx.to_string().as_str()));
        assert!(preview_gesture_active(&ctx));
    }
    let end = start + egui::vec2(35.0, 0.0);
    frame(
        &ctx,
        &mut draft,
        &mut selected,
        vec![button(end, false)],
        false,
    );
    assert!(!preview_gesture_active(&ctx));
    // Let hit testing see the moved node before its bottom-right handle.
    frame(&ctx, &mut draft, &mut selected, vec![], false);
    let handle = egui::pos2(175.0, 80.0);
    frame(
        &ctx,
        &mut draft,
        &mut selected,
        vec![egui::Event::PointerMoved(handle), button(handle, true)],
        false,
    );
    for dx in [10.0, 21.0, 21.0] {
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(handle + egui::vec2(dx, 0.0))],
            false,
        );
        assert_eq!(
            field(&draft.parts[0], "Width"),
            Some((100.0 + dx).to_string().as_str())
        );
    }
    assert_eq!(field(&draft.parts[0], "Height"), Some("40"));
    assert_eq!(field(&draft.parts[0], "FutureField"), Some("keep"));
}

#[test]
fn root_drag_applies_release_frame_endpoint_before_clearing_snapshot() {
    let screen = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(500.0, 400.0));
    for scale in [0.75, 1.0, 1.5] {
        for anchor in ["TopLeft", "Middle", "BottomRight"] {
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
                        ("Hold", anchor),
                        ("Width", "120"),
                        ("Height", "60"),
                        ("Label", "Go"),
                        ("FutureField", "keep"),
                    ],
                )],
            };
            let original = draft.clone();
            let mut selected = Some(0);
            let bounds = root_rect(&draft.parts[0], egui::vec2(120.0, 60.0), screen, scale);
            let press = bounds.center();
            frame_scaled(&ctx, &mut draft, &mut selected, vec![], false, scale);
            frame_scaled(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(press), button(press, true)],
                false,
                scale,
            );
            frame_scaled(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(
                    press + egui::vec2(12.0, 8.0) * scale,
                )],
                false,
                scale,
            );
            assert!(preview_gesture_active(&ctx), "{anchor} at {scale}");
            let delta = egui::vec2(27.0, 19.0) * scale;
            let end = press + delta;
            frame_scaled(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(end), button(end, false)],
                false,
                scale,
            );
            assert_eq!(
                root_rect(&draft.parts[0], egui::vec2(120.0, 60.0), screen, scale),
                bounds.translate(delta),
                "release endpoint {anchor} at {scale}"
            );
            for key in ["Hold", "Width", "Height", "Label", "FutureField"] {
                assert_eq!(field(&draft.parts[0], key), field(&original.parts[0], key));
            }
            assert!(!preview_gesture_active(&ctx));
            let id = egui::Id::unique(("map-interface-preview-drag-start", 0_usize));
            assert!(ctx.data(|d| d.get_temp::<Gesture>(id)).is_none());
            let released = draft.clone();
            frame_scaled(&ctx, &mut draft, &mut selected, vec![], false, scale);
            assert_eq!(draft, released, "no replay after release");
        }
    }
}
