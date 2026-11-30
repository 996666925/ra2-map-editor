use super::*;

#[test]
fn missing_art_empty_list_and_empty_group_do_not_invent_runtime_dimensions() {
    for typ in ["Image", "List", "Row", "Column"] {
        assert_eq!(preview_default_size(typ), egui::Vec2::ZERO);
        let draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["A".into()],
            parts: vec![part("A", typ, &[])],
        };
        assert_eq!(preview_size(&draft, 0, 0), egui::Vec2::ZERO);
    }
    let p = part("B", "Bar", &[("Width", "0"), ("Height", "999999999")]);
    assert_eq!(number(&p, "Width", 1), Some(1));
    assert_eq!(number(&p, "Height", 1), Some(FAR));
    assert_eq!(
        number(&part("B", "Bar", &[("Width", "1.5")]), "Width", 1),
        None
    );
    assert_eq!(
        display_label(&part(
            "T",
            "Text",
            &[("Value", "Credits"), ("Label", "ignored")]
        )),
        "[Credits]"
    );
    assert_eq!(
        display_label(&part("B", "Button", &[("Command", "StopObject")])),
        "StopObject"
    );
}

#[test]
fn selected_filled_groups_have_priority_move_grip_and_release_endpoint() {
    let screen = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(500.0, 400.0));
    for typ in ["Row", "Column"] {
        // At zero the grip overlays a child; further down it sits above the
        // container. Both must drag without selecting/moving that child.
        for offset in [0, 80] {
            let ctx = egui::Context::default();
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
            let mut draft = filled_group(typ, offset);
            let original = draft.clone();
            let mut selected = Some(0);
            let size = preview_size(&draft, 0, 0);
            let bounds = root_rect(&draft.parts[0], size, screen, 1.0);
            frame(&ctx, &mut draft, &mut selected, vec![], false);
            let id = egui::Id::unique(("map-interface-preview-group-grip", 0_usize));
            let grip = ctx
                .read_response(id)
                .expect("selected group move grip")
                .rect;
            let press = grip.center();
            if offset == 0 {
                assert!(
                    preview_group_children(&draft, 0, 0)
                        .0
                        .iter()
                        .any(|(_, rect)| { rect.translate(bounds.min.to_vec2()).contains(press) }),
                    "the grip must win a genuinely overlapping child"
                );
            } else {
                assert!(grip.bottom() < bounds.top(), "prefer outside title space");
            }
            frame(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(press), button(press, true)],
                false,
            );
            frame(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(press + egui::vec2(11.0, 6.0))],
                false,
            );
            assert_eq!(selected, Some(0), "grip must beat child hit testing");
            assert_eq!(
                field(&draft.parts[0], "X"),
                Some((offset + 11).to_string().as_str())
            );
            assert!(preview_gesture_active(&ctx));
            let end = press + egui::vec2(29.0, 19.0);
            frame(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(end), button(end, false)],
                false,
            );
            let mut expected = original;
            *field_mut_or_insert(&mut expected.parts[0], "X", "") = (offset + 29).to_string();
            *field_mut_or_insert(&mut expected.parts[0], "Y", "") = (offset + 19).to_string();
            assert_eq!(
                draft, expected,
                "only root position changes: {typ} at {offset}"
            );
            assert_eq!(
                preview_size(&draft, 0, 0),
                size,
                "grip never affects runtime size"
            );
            assert!(!preview_gesture_active(&ctx));
            assert!(
                ctx.data(|d| d.get_temp::<Gesture>(id.with("origin")))
                    .is_none()
            );
            frame(&ctx, &mut draft, &mut selected, vec![], false);
            assert_eq!(draft, expected, "no replay after grip release");
        }
    }
}

#[test]
fn preview_only_hides_group_grip_and_preserves_filled_group_data() {
    for disabled in [false, true] {
        let ctx = egui::Context::default();
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_ONLY_ID), true));
        let mut draft = filled_group("Row", 0);
        let original = draft.clone();
        let mut selected = Some(0);
        frame(&ctx, &mut draft, &mut selected, vec![], disabled);
        let id = egui::Id::unique(("map-interface-preview-group-grip", 0_usize));
        assert!(
            ctx.read_response(id).is_none(),
            "no hidden interactive grip"
        );
        // The normal grip falls inside the filled child at this position.
        let press = egui::pos2(78.0, 57.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(press), button(press, true)],
            disabled,
        );
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(press + egui::vec2(12.0, 8.0))],
            disabled,
        );
        let end = press + egui::vec2(29.0, 19.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(end), button(end, false)],
            disabled,
        );
        assert_eq!(draft, original);
        assert_eq!(selected, Some(0));
        assert!(!preview_gesture_active(&ctx));
        assert!(
            ctx.data(|d| d.get_temp::<Gesture>(id.with("origin")))
                .is_none()
        );
    }
}
