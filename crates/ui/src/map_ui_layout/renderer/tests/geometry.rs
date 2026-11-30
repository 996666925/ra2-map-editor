use super::*;

#[test]
fn unrepresentable_anchor_offsets_leave_both_axes_and_all_fields_untouched() {
    for (old, new, x, y) in [
        ("TopRight", "TopLeft", -FAR, 13),
        ("BottomLeft", "TopRight", 17, -FAR),
        ("TopLeft", "TopRight", -FAR, 0),
    ] {
        let mut original = part(
            "Card",
            "Button",
            &[
                ("Hold", old),
                ("Width", "160"),
                ("Height", "64"),
                ("Future", "keep"),
            ],
        );
        original
            .fields
            .extend([("X".into(), x.to_string()), ("Y".into(), y.to_string())]);
        let mut updated = original.clone();
        assert!(!change_anchor(
            &mut updated,
            new,
            egui::vec2(160., 64.),
            egui::vec2(1280., 720.)
        ));
        assert_eq!(
            updated, original,
            "{old} -> {new} partially modified an unrepresentable position"
        );
    }
}

#[test]
fn flow_uses_leaf_sizes_ignores_child_offsets_and_accepts_all_five_leaf_kinds() {
    let mut group = part("Row", "Row", &[("Width", "90"), ("Gap", "4")]);
    let mut parts = vec![group.clone()];
    for (i, typ) in ["Text", "Button", "Image", "Bar", "List"]
        .into_iter()
        .enumerate()
    {
        let name = format!("C{i}");
        group.children.push(name.clone());
        let mut child = part(
            &name,
            typ,
            &[
                ("Width", "40"),
                ("Height", "12"),
                ("X", "999"),
                ("Y", "-42"),
                ("Hold", "BottomRight"),
            ],
        );
        child.parent = Some("Row".into());
        parts.push(child);
    }
    parts[0] = group;
    let draft = Draft {
        source_sections: Vec::new(),
        roots: vec!["Row".into()],
        parts,
    };
    let before = draft.clone();
    let (children, whole) = preview_group_children(&draft, 0, 0);
    assert_eq!(children.len(), 5);
    assert_eq!(children[1].1.min, egui::pos2(44.0, 0.0));
    assert_eq!(children[2].1.min, egui::pos2(0.0, 16.0));
    assert_eq!(whole, egui::vec2(84.0, 44.0));
    assert_eq!(preview_size(&draft, 0, 0), egui::vec2(90.0, 44.0));
    assert_eq!(draft, before);
    let (places, extent) = preview_flow(&[egui::vec2(10.0, 20.0); 3], true, 3.0, Some(43.0));
    assert_eq!(places, [[0.0, 0.0], [0.0, 23.0], [13.0, 0.0]]);
    assert_eq!(extent, [23.0, 43.0]);
}

#[test]
fn all_anchors_use_integer_engine_placement_and_scale_once() {
    let screen = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(202.0, 162.0));
    for (name, x, y) in [
        ("TopLeft", 3.0, 4.0),
        ("Top", 43.0, 4.0),
        ("TopRight", 78.0, 4.0),
        ("Left", 3.0, 39.0),
        ("Middle", 43.0, 39.0),
        ("Right", 78.0, 39.0),
        ("BottomLeft", 3.0, 67.0),
        ("Bottom", 43.0, 67.0),
        ("BottomRight", 78.0, 67.0),
    ] {
        let p = part("A", "Text", &[("Hold", name), ("X", "3"), ("Y", "4")]);
        let rect = root_rect(&p, egui::vec2(20.0, 10.0), screen, 2.0);
        assert_eq!(rect.min, screen.min + egui::vec2(x, y) * 2.0, "{name}");
        assert_eq!(rect.size(), egui::vec2(40.0, 20.0));
    }
}

#[test]
fn empty_bottom_right_image_can_be_selected_and_resized_without_loading_art() {
    let ctx = egui::Context::default();
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
    let mut draft = Draft {
        source_sections: Vec::new(),
        roots: vec!["A".into()],
        parts: vec![part(
            "A",
            "Image",
            &[
                ("Hold", "BottomRight"),
                ("Art", "missing.shp"),
                ("X", "30"),
                ("Y", "30"),
            ],
        )],
    };
    let mut selected = None;
    frame(&ctx, &mut draft, &mut selected, vec![], false);
    // The proxy is 32x24 at [478,386] within the screen, anchored inward.
    let body = egui::pos2(491.0, 396.0);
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
    assert_eq!(selected, Some(0));
    assert_eq!(field(&draft.parts[0], "Width"), None);
    frame(&ctx, &mut draft, &mut selected, vec![], false);
    let handle = egui::pos2(510.0, 410.0);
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
        vec![egui::Event::PointerMoved(handle + egui::vec2(12.0, 8.0))],
        false,
    );
    assert_eq!(field(&draft.parts[0], "Width"), Some("44"));
    assert_eq!(field(&draft.parts[0], "Height"), Some("32"));
    assert_eq!(field(&draft.parts[0], "Art"), Some("missing.shp"));
}

#[test]
fn passive_and_preview_only_frames_preserve_draft_and_hide_container_guides() {
    let mut group = part(
        "Row",
        "Row",
        &[
            ("Width", "90"),
            ("Height", "30"),
            ("FutureField", "untouched"),
        ],
    );
    group.source_name = Some("OldRow".into());
    let mut draft = Draft {
        source_sections: Vec::new(),
        roots: vec!["Row".into()],
        parts: vec![group],
    };
    let original = draft.clone();
    let ctx = egui::Context::default();
    let mut selected = Some(0);
    let editing_shapes = frame(&ctx, &mut draft, &mut selected, vec![], false);
    assert_eq!(draft, original);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_ONLY_ID), true));
    let pure_shapes = frame(&ctx, &mut draft, &mut selected, vec![], true);
    assert!(pure_shapes < editing_shapes);
    let p = egui::pos2(65.0, 50.0);
    frame(
        &ctx,
        &mut draft,
        &mut selected,
        vec![egui::Event::PointerMoved(p), button(p, true)],
        true,
    );
    frame(
        &ctx,
        &mut draft,
        &mut selected,
        vec![egui::Event::PointerMoved(p + egui::vec2(40.0, 10.0))],
        true,
    );
    assert_eq!(draft, original);
}

#[test]
fn preview_geometry_obeys_the_runtime_8192_pixel_limit() {
    let p = part(
        "Large",
        "Bar",
        &[
            ("X", "9000"),
            ("Y", "-9000"),
            ("Width", "9000"),
            ("Height", "9000"),
        ],
    );
    assert_eq!(number(&p, "X", -FAR), Some(8192));
    assert_eq!(number(&p, "Y", -FAR), Some(-8192));
    assert_eq!(number(&p, "Width", 1), Some(8192));
    let rect = root_rect(
        &p,
        egui::vec2(8192., 8192.),
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920., 1080.)),
        1.,
    );
    assert_eq!(rect.min, egui::pos2(8192., -8192.));
    let mut edited = p.clone();
    write_geometry(&mut edited, &p, "Width", 20000., 100.);
    assert_eq!(
        field(&edited, "Width"),
        Some("9000"),
        "unchanged clamped values retain source spelling"
    );
    write_geometry(&mut edited, &p, "X", -20000., 0.);
    assert_eq!(field(&edited, "X"), Some("-8192"));
}
