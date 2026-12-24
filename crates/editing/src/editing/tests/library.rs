use super::*;

#[test]
fn terrain_library_reuses_results_until_filters_language_or_resources_change() {
    let mut scene = terrain_scene();
    let mut original = scene.brushes[0].clone();
    original.label = "Water Cliffs · cliff01.tem · 0:0 · v0".into();
    let mut sub = original.clone();
    sub.key.sub_tile = 1;
    let mut variant = original.clone();
    variant.key.variant = 1;
    scene.brushes = vec![original, sub, variant];
    let mut state = editing_ui::EditorUi::default();
    let (first, reset) = state.terrain_matches(&scene, false);
    assert!(reset);
    assert_eq!(&*first, &[0]);
    let (next, reset) = state.terrain_matches(&scene, false);
    assert!(!reset);
    assert!(Arc::ptr_eq(&first, &next));

    state.terrain_subtiles = true;
    assert_eq!(&*state.terrain_matches(&scene, false).0, &[0, 1]);
    state.terrain_variants = true;
    assert_eq!(&*state.terrain_matches(&scene, false).0, &[0, 1, 2]);
    let (fill, reset) = state.terrain_matches(&scene, true);
    assert!(reset);
    assert_eq!(&*fill, &[0]);
    assert!(Arc::ptr_eq(&fill, &state.terrain_matches(&scene, true).0));
    state.filters[0] = "  CLIFF01  ".into();
    let (matches, _) = state.terrain_matches(&scene, false);
    assert_eq!(&*matches, &[0, 1, 2]);
    state.filters[0] = "cliff01".into();
    assert!(Arc::ptr_eq(
        &matches,
        &state.terrain_matches(&scene, false).0
    ));
    state.filters[0] = "水面悬崖".into();
    assert_eq!(&*state.terrain_matches(&scene, false).0, &[0, 1, 2]);
    {
        let _english = crate::i18n::enter(crate::i18n::Language::English);
        assert!(state.terrain_matches(&scene, false).0.is_empty());
    }
    assert_eq!(&*state.terrain_matches(&scene, false).0, &[0, 1, 2]);
    let replacement = terrain_scene();
    scene.palette = replacement.palette;
    scene.brushes[0].label = "Other".into();
    assert_eq!(&*state.terrain_matches(&scene, false).0, &[1, 2]);
    scene.brushes.truncate(1);
    assert!(state.terrain_matches(&scene, false).0.is_empty());
}

#[test]
fn material_selection_errors_keep_asset_ids_intact_in_both_languages() {
    let scene = terrain_scene();
    let (mut editor, _, root) = editor();
    let missing = "测试{id}";
    assert_eq!(
        editor
            .select_object_material(&scene, "Units", missing)
            .unwrap_err()
            .to_string(),
        "未找到对象素材：测试{id}"
    );
    let _english = crate::i18n::enter(crate::i18n::Language::English);
    assert_eq!(
        editor
            .select_object_material(&scene, "Units", missing)
            .unwrap_err()
            .to_string(),
        "Object asset not found: 测试{id}"
    );
    assert_eq!(
        editor
            .select_overlay_material(&scene, missing)
            .unwrap_err()
            .to_string(),
        "Overlay asset not found: 测试{id}"
    );
    assert_eq!(
        editor
            .select_prepared_terrain_material(&scene, usize::MAX, true)
            .unwrap_err()
            .to_string(),
        "The selected terrain asset is missing."
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn library_thumbnails_include_building_layers_and_keep_standalone_and_overlay_frames() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    for name in ["bib.shp", "glow.shp"] {
        std::fs::copy(fixture.0.join("gi.shp"), fixture.0.join(name)).unwrap();
    }
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=GI\n[Animations]\n0=GLOW\n[OverlayTypes]\n0=WALL\n[WALL]\nImage=GI\nWall=yes\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GI]\nBibShape=BIB\nActiveAnim=GLOW\nActiveAnimX=-4\nActiveAnimY=-3\n[GLOW]\nXDrawOffset=1\nYDrawOffset=-2\n",
    )
    .unwrap();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "library.map",
        "fixture".into(),
        crate::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let building = scene.sprites.objects[&("Structures".into(), "GI".into())].image(0);
    assert_eq!([building.info.width, building.info.height], [5, 6]);
    assert_eq!(
        building
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] != 0)
            .count(),
        2,
        "both the body and the offset attached animation must remain visible"
    );
    let ctx = egui::Context::default();
    let mut cache = HashMap::new();
    for (section, id, frame, expected) in [
        ("Structures", "GI", None, building),
        (
            "Animations",
            "GLOW",
            None,
            scene
                .sprites
                .get("Animations", "GLOW")
                .unwrap()
                .image
                .as_ref()
                .unwrap(),
        ),
        (
            "Overlay",
            "WALL",
            Some(0),
            &scene.sprites.overlay_frames[&("WALL".into(), 0)],
        ),
    ] {
        let texture =
            editing_ui::sprite_texture_frame(&mut cache, &ctx, &scene, section, id, frame).unwrap();
        let mut delta = ctx.tex_manager().write().take_delta();
        let uploaded = delta.set.get(&texture.id()).unwrap();
        let egui::ImageData::Color(image) = &uploaded[0].image;
        assert_eq!(
            **image,
            egui::ColorImage::from_rgba_unmultiplied(
                [expected.info.width as usize, expected.info.height as usize],
                &expected.rgba,
            ),
            "{section}/{id} must upload the complete appearance"
        );
        delta.clear();
    }
}

#[test]
fn navigator_uses_the_same_complete_engine_image_as_previewpack() {
    let (mut editor, _ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let radar = ra2_map_scene::radar::render(&scene, editor.session.document.as_ref()).unwrap();
    let preview = ra2_map_io::publication::render_preview(&scene).unwrap();
    assert_eq!(
        radar.image.resolution(),
        [preview.width() as usize, preview.height() as usize]
    );
    let pixels: Vec<_> = radar
        .image
        .pixels()
        .iter()
        .flat_map(|p| p.to_array())
        .collect();
    assert_eq!(&pixels, preview.as_raw());
    let doc = editor.session.document.as_mut().unwrap();
    doc.waypoint(0, [20, 20]).unwrap();
    editor.commit(&scene, "start");
    let moved = ra2_map_scene::radar::render(&scene, editor.session.document.as_ref()).unwrap();
    assert_ne!(radar.image, moved.image);
    assert!(
        moved
            .image
            .pixels()
            .contains(&egui::Color32::from_rgb(240, 0, 0))
    );
    editor.history(false, &scene);
    assert_eq!(
        radar.image,
        ra2_map_scene::radar::render(&scene, editor.session.document.as_ref())
            .unwrap()
            .image
    );
    editor.history(true, &scene);
    assert_eq!(
        moved.image,
        ra2_map_scene::radar::render(&scene, editor.session.document.as_ref())
            .unwrap()
            .image
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn terrain_library_groups_templates_and_preserves_subtiles_and_variants_on_request() {
    use ra2_map_assets::terrain_library::{TerrainCategory, TerrainGroup};
    let mut scene = terrain_scene();
    let original = scene.brushes[0].clone();
    let palette = Arc::get_mut(&mut scene.palette).unwrap();
    palette.groups.insert(
        original.key.tile_id,
        TerrainGroup {
            id: 7,
            name: "Custom Cliff".into(),
            category: TerrainCategory::Cliff,
            classification_source: "unknown",
        },
    );
    let mut sub = original.clone();
    sub.key.sub_tile = 1;
    let mut variant = original.clone();
    variant.key.variant = 1;
    let mut other = original.clone();
    other.key.tile_id = 99;
    scene.brushes = vec![original, sub, variant, other];
    assert_eq!(
        terrain_ui::choices(
            &scene,
            Some(TerrainCategory::Cliff),
            Some(7),
            false,
            false,
            ""
        ),
        vec![0]
    );
    assert_eq!(
        terrain_ui::choices(&scene, None, Some(7), true, true, ""),
        vec![0, 1, 2]
    );
    assert_eq!(
        terrain_ui::choices(&scene, None, None, false, false, ""),
        vec![0, 3]
    );
    assert_eq!(
        terrain_ui::choices(&scene, None, None, false, true, "悬崖"),
        vec![0, 2]
    );
    scene.brushes[0].label = "Water Cliffs · cliff01.tem · 0:0 · v0".into();
    let before = scene.brushes[0].clone();
    for filter in ["水面悬崖", "water cliffs", "cliff01.tem"] {
        let matching = terrain_ui::choices(&scene, None, Some(7), false, false, filter);
        assert_eq!(
            matching,
            vec![0],
            "translated names and original IDs remain searchable"
        );
        assert_eq!(scene.brushes[matching[0]].key, before.key);
        assert_eq!(scene.brushes[matching[0]].raw, before.raw);
    }
    assert_eq!(scene.brushes[0].label, before.label);
    assert_eq!(crate::labels::terrain("Custom Cliff"), "Custom Cliff");
}
