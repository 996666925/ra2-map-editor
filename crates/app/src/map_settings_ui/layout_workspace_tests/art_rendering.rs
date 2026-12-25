use super::*;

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
        let doc = state.editor.document_mut_for_test().unwrap();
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
        state
            .editor
            .install_document_for_test(MapDocument::new(base));
        state.form = MapSettingsUi::default();
        state
            .form
            .enter_layout_workspace(state.editor.document().unwrap());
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
    // Resize a bottom-right anchored picture, leaving the other axis automatic.
    let corner = rect_for(&harness, 0).max;
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "宽度")
        .set_value_accesskit(112.);
    harness.run();
    let fixed = rect_for(&harness, 0);
    assert!((fixed.max - corner).length() < 0.1);
    assert!((fixed.size() / scale - egui::vec2(112., 128.)).length() < 0.1);
    let fills_component = |h: &WorkspaceHarness| {
        let rect = rect_for(h, 0);
        h.output().shapes.iter().any(|shape| {
            matches!(&shape.shape,
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default()
                    && (mesh.calc_bounds().min - rect.min).length() < 0.1
                    && (mesh.calc_bounds().max - rect.max).length() < 0.1
            )
        })
    };
    assert!(fills_component(&harness));
    toolbar(&mut harness, "撤销");
    assert_eq!(rect_for(&harness, 0).size(), original.size());
    assert!(fills_component(&harness));
    toolbar(&mut harness, "重做");
    harness.get_by_label("预览").click();
    harness.run();
    assert!(fills_component(&harness));
    finish(harness);
}

#[test]
fn image_placeholder_is_shared_by_canvas_and_picker_without_changing_map_or_game_preview() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    select(&mut h, "Badge");
    let before = bytes(&h);
    let texture_id = h
        .ctx
        .data_mut(|data| {
            data.get_temp::<egui::TextureHandle>(egui::Id::unique("map-ui-image-placeholder"))
        })
        .expect("built-in art must load without game assets")
        .id();
    let canvas_rect = response_rect(&h, egui::Id::unique(("map-interface-preview-part", 3usize)));
    let has_canvas_placeholder = |h: &WorkspaceHarness| {
        h.output().shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id && (mesh.calc_bounds().center() - canvas_rect.center()).length() < 0.1
    ))
    };
    assert!(has_canvas_placeholder(&h));
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
        std::fs::create_dir_all(&output).unwrap();
        h.render()
            .unwrap()
            .save(output.join("canvas-image-placeholder.png"))
            .unwrap();
    }
    h.get_by_label("预览").click();
    h.run();
    assert!(
        !has_canvas_placeholder(&h),
        "placeholder must stay out of game preview"
    );
    assert_eq!(bytes(&h), before);
    h.get_by_label("设计").click();
    h.run();
    assert!(has_canvas_placeholder(&h));
    // A missing resource remains named, and browsing must preserve the map bytes.
    assert_eq!(doc(&h).ini_text("VeraUI.Badge", "Art"), "UI_BADGE.SHP");
    art_choices(
        &mut h,
        vec![("unavailable.shp".into(), "custom-ui.mix".into())],
    );
    open_art_picker(&mut h);
    assert!(
        h.query_by_role_and_label(egui::accesskit::Role::Image, "无法预览图像 unavailable.shp")
            .is_some()
    );
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
        h.render()
            .unwrap()
            .save(output.join("art-browser-image-placeholder.png"))
            .unwrap();
    }
    h.key_press(egui::Key::Escape);
    h.run();
    select(&mut h, "Card");
    let selector = h.get_by_role_and_label(egui::accesskit::Role::Button, "图像资源");
    selector.scroll_to_me();
    h.run();
    let selector = h
        .get_by_role_and_label(egui::accesskit::Role::Button, "图像资源")
        .rect();
    assert!(!h.output().shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id && selector.contains_rect(mesh.calc_bounds())
    )), "a text-only button must not appear to have image art");
    assert_eq!(doc(&h).ini_text("VeraUI.Card", "Art"), "");
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}
