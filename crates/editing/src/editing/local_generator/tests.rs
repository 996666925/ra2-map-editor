use super::*;
use ra2_map_scene::local_terrain::FULL;

#[test]
fn generator_preview_is_nonmutating_draws_fallback_and_applies_as_one_undoable_edit() {
    use egui_kittest::kittest::Queryable as _;

    let _english = crate::i18n::enter(crate::i18n::Language::English);
    let (mut editor, ctx, root) = crate::test_support::editor();
    ctx.add_font_provider(std::sync::Arc::new(
        egui_system_font_provider::SystemFontProvider::new(),
    ));
    let mut scene = crate::test_support::terrain_scene();
    std::sync::Arc::make_mut(&mut scene.catalog)
        .object_types
        .entry("Terrain".into())
        .or_default()
        .push("PREVIEW_NO_ART".into());
    editor.attach(&scene);
    let terrain = scene
        .cells
        .iter()
        .take(9)
        .map(|cell| [cell.rx, cell.ry])
        .collect::<BTreeSet<_>>();
    assert_eq!(terrain.len(), 9);
    editor.gesture.region.cells = terrain.clone();
    editor.local_generator.open = true;
    editor.local_generator.config = Config {
        terrain: vec![Group::new(FULL, vec!["PREVIEW_NO_ART".into()])],
        spacing: 1,
        ..Config::default()
    };
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    {
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_accessibility_check(false)
            .with_size([800., 800.])
            .build_ui(|ui| editor.toolbox(ui, Some(&scene)));
        harness
            .get_by_label(tr!(terrain.local_generator_preview))
            .click();
        harness.run();
        drop(harness);
    }
    assert_eq!(editor.generator_plan(&scene).unwrap().objects().len(), 9);
    assert_eq!(editor.local_generator_cells(&scene), Some(&terrain));
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        let mut labels = MarkerLabels::new(ui.max_rect());
        let camera = crate::camera::MapCamera {
            center: object_markers::cell_center(*terrain.first().unwrap(), 0),
            zoom: 1.,
        };
        editor.draw_markers(ui.painter(), &scene, &mut labels, &camera, None);
    });
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Path(path) if path.closed && path.points.len() == 4
            && path.fill == Color32::from_rgba_unmultiplied(30, 210, 255, 18))));
    {
        let mut harness = crate::test_support::harness()
            .with_accessibility_check(false)
            .with_size([800., 800.])
            .build_ui(|ui| editor.toolbox(ui, Some(&scene)));
        harness
            .get_by_label(tr!(terrain.local_generator_apply))
            .click();
        harness.run();
    }
    assert_eq!(
        editor
            .document()
            .unwrap()
            .record_iter()
            .filter(|(_, record)| record.type_id() == "PREVIEW_NO_ART")
            .count(),
        9
    );
    assert!(editor.local_generator.preview.is_none());
    editor.history(false, &scene);
    assert_eq!(
        editor
            .document()
            .unwrap()
            .record_iter()
            .filter(|(_, record)| record.type_id() == "PREVIEW_NO_ART")
            .count(),
        0
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

fn scene_with_art() -> MapScene {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    std::fs::write(fixture.0.join("temperatmd.ini"),
        b"[General]\nClearTile=0\n[TileSet0000]\nSetName=Clear\nFileName=clear\nTilesInSet=2\n[TileSet0001]\nSetName=GrassRough Individual\nFileName=rough\nTilesInSet=1\n").unwrap();
    for name in ["clear02.tem", "rough01.tem"] {
        std::fs::copy(fixture.0.join("clear01.tem"), fixture.0.join(name)).unwrap();
    }
    std::fs::write(fixture.0.join("rulesmd.ini"),
        b"[TerrainTypes]\n0=TREE01\n[SmudgeTypes]\n0=CR1\n1=WIDE\n[WIDE]\nWidth=2\nHeight=3\nImage=GI\n[OverlayTypes]\n0=GEM01\n[TREE01]\nImage=GI\nStrength=100\n[CR1]\nImage=GI\n[GEM01]\nImage=GI\nName=Gems\n").unwrap();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    crate::map::load_scene_bytes(
        &mut install,
        "generator.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap()
}

fn configured_editor(scene: &MapScene) -> (Editor, egui::Context, PathBuf) {
    let (mut editor, ctx, root) = crate::test_support::editor();
    editor.attach(scene);
    editor.gesture.region.cells = (17..=23)
        .flat_map(|x| (17..=23).map(move |y| [x, y]))
        .collect();
    editor.local_generator.open = true;
    editor.local_generator.sync_resources(scene);
    editor.local_generator.config = Config {
        ground: vec![Group::new(FULL, vec![1])],
        terrain: vec![Group::new(300_000, vec!["TREE01".into()])],
        overlays: vec![Group::new(500_000, vec!["GEM01".into()])],
        smudges: vec![Group::new(FULL, vec!["CR1".into()])],
        ..Config::default()
    };
    (editor, ctx, root)
}

#[test]
fn repeated_preview_clicks_change_the_layout_without_editing_the_preset() {
    use egui_kittest::kittest::Queryable as _;

    let _english = crate::i18n::enter(crate::i18n::Language::English);
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    let settings = editor.local_generator.config.clone();
    let click = |editor: &mut Editor, label: &str| {
        let mut harness = crate::test_support::harness()
            .with_accessibility_check(false)
            .with_size([900., 850.])
            .build_ui(|ui| editor.toolbox(ui, Some(&scene)));
        harness.get_by_label(label).click();
        harness.run();
    };
    let preview = tr!(terrain.local_generator_preview);
    click(&mut editor, preview);
    let first = editor.generator_plan(&scene).unwrap().overlays.clone();
    click(&mut editor, preview);
    let second = editor.generator_plan(&scene).unwrap().overlays.clone();
    assert_ne!(first, second);
    assert_eq!(editor.local_generator.config, settings);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    click(&mut editor, tr!(terrain.local_generator_apply));
    let doc = editor.document().unwrap();
    for &cell in &editor.gesture.region.cells {
        let expected = second
            .iter()
            .find(|(at, _, _)| *at == cell)
            .map_or((NO_OVERLAY_ID, 0), |&(_, id, data)| (id, data));
        assert_eq!(doc.overlay(cell), expected);
    }
    editor.history(false, &scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

fn click_and_check_layer_button(editor: &mut Editor, scene: &MapScene, label: &str, next: &str) {
    use egui_kittest::kittest::Queryable as _;

    let mut harness = crate::test_support::harness()
        .with_accessibility_check(false)
        .with_size([900., 850.])
        .build_ui(|ui| editor.toolbox(ui, Some(scene)));
    harness.get_by_label(label).click();
    harness.run();
    for button in [
        tr!(terrain.local_generator_clear),
        tr!(terrain.local_generator_restore),
    ] {
        assert_eq!(
            harness.query_by_label(button).is_some(),
            next == button,
            "after {label}, expected {next}"
        );
    }
}

#[test]
fn layer_button_switches_from_clear_to_restore_and_back_without_changing_settings() {
    let _english = crate::i18n::enter(crate::i18n::Language::English);
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    doc.add_record("Terrain", [18, 18], "Neutral", "TREE01")
        .unwrap();
    doc.commit("existing");
    let before = doc.snapshot().bytes().unwrap();
    editor.local_generator.config.terrain[0].chance = 0;
    let settings = editor.local_generator.config.clone();
    let clear = tr!(terrain.local_generator_clear);
    let restore = tr!(terrain.local_generator_restore);
    let apply = tr!(terrain.local_generator_apply_layer);
    let click = |editor: &mut Editor, label, next| {
        click_and_check_layer_button(editor, &scene, label, next)
    };
    click(&mut editor, "Terrain (1)", clear);
    click(&mut editor, clear, restore);
    let plan = editor.generator_plan(&scene).unwrap();
    assert_eq!(plan.action, Action::Clear(Layer::Terrain));
    assert_eq!(plan.cells, BTreeSet::from([[18, 18]]));
    assert!(plan.objects().is_empty());
    click(&mut editor, restore, clear);
    assert!(editor.generator_plan(&scene).is_none());
    assert!(editor.apply_generator(&scene).is_err());
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    click(&mut editor, clear, restore);
    click(&mut editor, apply, clear);
    assert!(
        !editor
            .document()
            .unwrap()
            .record_iter()
            .any(|(_, r)| r.cell() == Some([18, 18]))
    );
    editor.history(false, &scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    assert_eq!(editor.local_generator.config, settings);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn generated_layers_toggle_in_place_before_applying() {
    let _english = crate::i18n::enter(crate::i18n::Language::English);
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    let initial_records = editor.document().unwrap().record_iter().count();
    let clear = tr!(terrain.local_generator_clear);
    let restore = tr!(terrain.local_generator_restore);
    let click = |editor: &mut Editor, label, next| {
        click_and_check_layer_button(editor, &scene, label, next)
    };
    click(&mut editor, tr!(terrain.local_generator_preview), clear);
    let plan = editor.generator_plan(&scene).unwrap();
    let overlays = plan.overlays.clone();
    let objects = plan.objects().to_vec();
    let smudges = plan.smudges().to_vec();
    assert_eq!(plan.ground.len(), 49);
    click(&mut editor, clear, restore);
    assert!(editor.generator_plan(&scene).unwrap().ground.is_empty());
    click(&mut editor, restore, clear);
    let plan = editor.generator_plan(&scene).unwrap();
    assert_eq!(plan.ground.len(), 49);
    assert_eq!(plan.overlays, overlays);
    assert_eq!(plan.objects(), objects);
    assert_eq!(plan.smudges(), smudges);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    click(&mut editor, clear, restore);
    click(&mut editor, tr!(terrain.local_generator_apply), clear);
    let doc = editor.document().unwrap();
    assert_eq!(
        doc.record_iter().count(),
        initial_records + objects.len() + smudges.len()
    );
    for (cell, id, data) in overlays {
        assert_eq!(doc.overlay(cell), (id, data));
    }
    editor.history(false, &scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn toggling_generated_scenery_preserves_other_layers_and_full_footprints() {
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    for layer in [Layer::Overlay, Layer::Terrain, Layer::Smudge] {
        let config = &mut editor.local_generator.config;
        config.overlays[0].chance = if layer == Layer::Overlay { FULL } else { 0 };
        config.terrain[0].chance = if layer == Layer::Terrain { FULL } else { 0 };
        config.smudges[0].items = vec!["WIDE".into()];
        editor.generate_preview(&scene).unwrap();
        let plan = editor.generator_plan(&scene).unwrap();
        assert!(plan.has_layer(layer));
        let ground = plan.ground.clone();
        editor.toggle_preview_layer(&scene, layer).unwrap();
        let plan = editor.generator_plan(&scene).unwrap();
        assert!(!plan.has_layer(layer));
        assert_eq!(plan.ground, ground);
        assert_eq!(plan.cells.len(), ground.len());
        editor.toggle_preview_layer(&scene, layer).unwrap();
        let plan = editor.generator_plan(&scene).unwrap();
        assert!(plan.has_layer(layer));
        assert_eq!(plan.ground, ground);
    }
    editor.toggle_preview_layer(&scene, Layer::Ground).unwrap();
    let plan = editor.generator_plan(&scene).unwrap();
    assert_eq!(plan.cells.len(), plan.smudges().len() * 6);
    editor.toggle_preview_layer(&scene, Layer::Smudge).unwrap();
    assert!(editor.generator_plan(&scene).unwrap().cells.is_empty());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn restoring_in_any_order_recovers_the_exact_random_layout() {
    let mut scene = scene_with_art();
    let frames = &mut Arc::make_mut(&mut scene.sprites).overlay_frames;
    frames.insert(("GEM01".into(), 7), frames[&("GEM01".into(), 0)].clone());
    let (mut editor, _, root) = configured_editor(&scene);
    editor.local_generator.config.ground[0].chance = 550_000;
    let original = local_terrain::plan_action(
        editor.document().unwrap(),
        &scene,
        &editor.gesture.region.cells,
        &editor.local_generator.config,
        Action::Generate,
        7919,
        editor.auto_walls,
    )
    .unwrap();
    editor
        .build_preview(&scene, Action::Generate, 7919)
        .unwrap();
    for layer in [Layer::Terrain, Layer::Overlay, Layer::Ground, Layer::Smudge] {
        assert!(original.has_layer(layer));
        editor.toggle_preview_layer(&scene, layer).unwrap();
        let plan = editor.generator_plan(&scene).unwrap();
        assert!(plan.can_restore(layer));
        assert!(!plan.has_layer(layer));
    }
    assert!(editor.generator_plan(&scene).unwrap().cells.is_empty());
    assert!(editor.apply_generator(&scene).is_err());
    for layer in [Layer::Overlay, Layer::Smudge, Layer::Terrain, Layer::Ground] {
        editor.toggle_preview_layer(&scene, layer).unwrap();
        let plan = editor.generator_plan(&scene).unwrap();
        assert!(!plan.can_restore(layer));
        assert!(plan.has_layer(layer));
    }
    assert_eq!(editor.generator_plan(&scene), Some(&original));
    editor.apply_generator(&scene).unwrap();
    let doc = editor.document().unwrap();
    for (at, id, data) in original.overlays {
        assert_eq!(doc.overlay(at), (id, data));
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn new_preview_drops_hidden_content_and_empty_layers_cannot_restore() {
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    editor.generate_preview(&scene).unwrap();
    editor.toggle_preview_layer(&scene, Layer::Ground).unwrap();
    assert!(
        editor
            .generator_plan(&scene)
            .unwrap()
            .can_restore(Layer::Ground)
    );
    editor.local_generator.config.ground.clear();
    editor.generate_preview(&scene).unwrap();
    let plan = editor.generator_plan(&scene).unwrap();
    assert!(!plan.has_layer(Layer::Ground));
    assert!(!plan.can_restore(Layer::Ground));
    assert!(editor.toggle_preview_layer(&scene, Layer::Ground).is_err());
    assert!(editor.generator_plan(&scene).unwrap().ground.is_empty());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn four_layers_draw_the_prepared_assets_and_round_trip_together() {
    let scene = scene_with_art();
    let (mut editor, ctx, root) = configured_editor(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    doc.add_record("Terrain", [18, 18], "Neutral", "TREE01")
        .unwrap();
    doc.set(Target::Overlay([19, 19]), Some(Value::Overlay(0, 3)))
        .unwrap();
    doc.waypoint(0, [22, 22]).unwrap();
    doc.commit("existing content");
    editor.gesture.region.cells.remove(&[21, 21]);
    let before = doc.snapshot().bytes().unwrap();
    editor
        .build_preview(&scene, Action::Generate, 7919)
        .unwrap();
    let plan = editor.generator_plan(&scene).unwrap();
    assert_eq!(plan.blocked, 3);
    assert_eq!(plan.cells.len(), 45);
    assert_eq!(plan.ground.len(), 45);
    assert_eq!(
        plan.objects().len() + plan.smudges().len() + plan.overlays.len(),
        45
    );
    for cell in [[18, 18], [19, 19], [21, 21], [22, 22]] {
        assert!(!plan.cells.contains(&cell));
    }
    assert!(!plan.objects().is_empty() && !plan.smudges().is_empty() && !plan.overlays.is_empty());
    assert_eq!(
        *plan,
        local_terrain::plan_action(
            editor.document().unwrap(),
            &scene,
            &editor.gesture.region.cells,
            &editor.local_generator.config,
            Action::Generate,
            7919,
            editor.auto_walls,
        )
        .unwrap()
    );
    let ground = plan.ground.clone();
    let overlays = plan.overlays.clone();
    let objects: Vec<_> = plan
        .smudges()
        .iter()
        .chain(plan.objects())
        .map(|r| (r.cell(), r.type_id()))
        .collect();
    let camera = crate::camera::MapCamera {
        center: object_markers::cell_center([20, 20], 0),
        zoom: 1.,
    };
    let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        editor.terrain_preview(ui.painter(), &scene, ui.max_rect(), &camera, None);
    });
    let images: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Mesh(mesh) => Some(mesh.texture_id),
            _ => None,
        })
        .collect();
    let tile = scene.palette.raw_ids[&ground.values().next().unwrap().tile];
    assert_eq!(tile, 2, "group 1 starts at tile 2");
    let ground_texture = editor.ui_state.textures[&(tile, 0, 0)].id();
    let sprite = |img: &Arc<ra2_map_assets::assets::DecodedImage>| {
        editor.ui_state.map_sprites[&(Arc::as_ptr(img) as usize)].id()
    };
    let smudge = sprite(scene.sprites.objects[&("Smudge".into(), "CR1".into())].image(0));
    let overlay = sprite(&scene.sprites.overlay_frames[&("GEM01".into(), 0)]);
    let tree = sprite(scene.sprites.objects[&("Terrain".into(), "TREE01".into())].image(0));
    let plan = editor.generator_plan(&scene).unwrap();
    let mut expected = vec![ground_texture; ground.len()];
    expected.extend(vec![smudge; plan.smudges().len()]);
    expected.extend(vec![overlay; overlays.len()]);
    expected.extend(vec![tree; plan.objects().len()]);
    assert_eq!(images, expected);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    editor.apply_generator(&scene).unwrap();
    let doc = editor.document().unwrap();
    for (at, value) in ground {
        assert_eq!(doc.terrain(at), Some(value));
    }
    for (at, id, data) in overlays {
        assert_eq!(doc.overlay(at), (id, data));
    }
    for (at, id) in objects {
        assert!(
            doc.record_iter()
                .any(|(_, r)| r.cell() == at && r.type_id() == id)
        );
    }
    let after = doc.snapshot().bytes().unwrap();
    editor.history(false, &scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    editor.history(true, &scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        after
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn stale_inputs_hide_the_preview_and_block_apply() {
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    editor.generate_preview(&scene).unwrap();
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    editor.local_generator.config.scale += 1;
    assert!(editor.local_generator_cells(&scene).is_none());
    assert!(editor.apply_generator(&scene).is_err());
    editor.local_generator.config.scale -= 1;
    editor.gesture.region.cells.remove(&[20, 20]);
    assert!(editor.apply_generator(&scene).is_err());
    editor.gesture.region.cells.insert([20, 20]);
    assert!(editor.apply_generator(&scene_with_art()).is_err());
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    editor
        .session
        .document
        .as_mut()
        .unwrap()
        .add_record("Terrain", [20, 20], "Neutral", "TREE01")
        .unwrap();
    assert!(editor.apply_generator(&scene).is_err());
    editor.attach(&scene);
    editor.gesture.region.cells = editor
        .local_generator
        .preview
        .as_ref()
        .unwrap()
        .selection
        .scope
        .clone();
    assert!(editor.local_generator_cells(&scene).is_none());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn empty_or_failed_generation_cannot_reuse_a_previous_preview() {
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    editor.generate_preview(&scene).unwrap();
    editor.local_generator.config.overlays[0].items = vec!["MISSING".into()];
    assert!(editor.generate_preview(&scene).is_err());
    assert!(editor.local_generator.preview.is_none());
    editor.local_generator.config = Config::default();
    editor.generate_preview(&scene).unwrap();
    assert!(editor.generator_plan(&scene).unwrap().cells.is_empty());
    assert!(editor.apply_generator(&scene).is_err());
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_late_write_failure_rolls_back_all_layers() {
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    editor
        .build_preview(&scene, Action::Generate, 7919)
        .unwrap();
    // Force the last overlay write to fail, after all ground edits.
    let plan = &mut editor.local_generator.preview.as_mut().unwrap().plan;
    assert!(!plan.ground.is_empty() && !plan.overlays.is_empty());
    plan.overlays.push(([0, 0], 0, 0));
    assert!(editor.apply_generator(&scene).is_err());
    let doc = editor.document().unwrap();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert!(doc.history_display_name(false).is_none());
    assert!(doc.pending_targets().next().is_none());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn chinese_labels_keep_asset_ids_and_respect_custom_names() {
    let scene = scene_with_art();
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    assert_eq!(panel::asset_label(&scene, "CR1"), "弹坑 · CR1");
    assert_eq!(panel::asset_label(&scene, "GEM01"), "宝石 · GEM01");
    assert_eq!(panel::asset_label(&scene, "BURN01"), "烧痕 · BURN01");
    assert_eq!(panel::asset_label(&scene, "MOD_DECAL"), "MOD_DECAL");
    assert_eq!(
        crate::labels::terrain("GrassThick Idividual"),
        "浓密草地单块"
    );
}

#[test]
fn native_indexes_and_overlay_data_are_used_in_the_applied_plan() {
    let mut scene = scene_with_art();
    let frames = &mut Arc::make_mut(&mut scene.sprites).overlay_frames;
    frames.insert(("GEM01".into(), 7), frames[&("GEM01".into(), 0)].clone());
    let (mut editor, _, root) = configured_editor(&scene);
    let mut ground = Group::new(FULL, vec![0]);
    ground.options = "1".into();
    let mut overlay = Group::new(FULL, vec!["GEM01".into()]);
    overlay.options = "7".into();
    editor.local_generator.config = Config {
        ground: vec![ground],
        overlays: vec![overlay],
        ..Config::default()
    };
    editor.generate_preview(&scene).unwrap();
    let plan = editor.generator_plan(&scene).unwrap();
    assert_eq!(plan.ground.len(), 49);
    assert!(
        plan.ground
            .values()
            .all(|v| scene.palette.raw_ids[&v.tile] == 1)
    );
    assert_eq!(plan.overlays.len(), 49);
    assert!(
        plan.overlays
            .iter()
            .all(|&(_, id, data)| (id, data) == (0, 7))
    );
    editor.apply_generator(&scene).unwrap();
    assert_eq!(editor.document().unwrap().overlay([20, 20]), (0, 7));
    editor.toggle_preview_layer(&scene, Layer::Overlay).unwrap();
    assert_eq!(editor.generator_plan(&scene).unwrap().cleared.len(), 49);
    editor.toggle_preview_layer(&scene, Layer::Overlay).unwrap();
    assert!(editor.generator_plan(&scene).is_none());
    assert_eq!(editor.document().unwrap().overlay([20, 20]), (0, 7));
    editor.history(false, &scene);
    editor.local_generator.config.ground[0].options = "9".into();
    assert!(editor.generate_preview(&scene).is_err());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ground_set_choice_is_independent_of_variant_count() {
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    editor.local_generator.config = Config {
        ground: vec![Group::new(FULL, vec![0, 1])],
        ..Default::default()
    };
    let selected = |editor: &mut Editor| {
        editor
            .build_preview(&scene, Action::Generate, 7919)
            .unwrap();
        editor
            .generator_plan(&scene)
            .unwrap()
            .ground
            .iter()
            .filter_map(|(at, v)| (scene.palette.raw_ids[&v.tile] == 2).then_some(*at))
            .collect::<BTreeSet<_>>()
    };
    let before = selected(&mut editor);
    assert!(!before.is_empty() && before.len() < 49);
    // Restrict the first set from two variants to one. The other set stays put.
    editor.local_generator.config.ground[0].options = "0".into();
    assert_eq!(before, selected(&mut editor));
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn wide_smudges_respect_holes_other_smudges_and_anchors_outside_the_selection() {
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    editor.gesture.region.cells.remove(&[20, 20]);
    editor
        .session
        .document
        .as_mut()
        .unwrap()
        .add_record("Smudge", [16, 17], "Neutral", "WIDE")
        .unwrap();
    editor.local_generator.config = Config {
        smudges: vec![Group::new(FULL, vec!["WIDE".into()])],
        ..Default::default()
    };
    editor.generate_preview(&scene).unwrap();
    let plan = editor.generator_plan(&scene).unwrap();
    assert_eq!(plan.blocked, 3);
    assert!(!plan.smudges().is_empty());
    let mut occupied = BTreeSet::new();
    for record in plan.smudges() {
        let [x, y] = record.cell().unwrap();
        for a in x..x + 2 {
            for b in y..y + 3 {
                assert!(editor.gesture.region.cells.contains(&[a, b]));
                assert!(a != 17 || b > 19);
                assert!(occupied.insert([a, b]));
            }
        }
    }
    assert_eq!(occupied, plan.cells);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn selected_terrain_only_and_cluster_spacing_are_reproducible() {
    let mut scene = scene_with_art();
    Arc::make_mut(&mut scene.catalog)
        .object_types
        .get_mut("Terrain")
        .unwrap()
        .extend(["TREE02".into(), "OTHER".into()]);
    let (mut editor, _, root) = configured_editor(&scene);
    editor.local_generator.config = Config {
        terrain: vec![Group::new(650_000, vec!["TREE01".into(), "TREE02".into()])],
        clusters: true,
        spacing: 2,
        ..Default::default()
    };
    editor
        .build_preview(&scene, Action::Generate, 7919)
        .unwrap();
    let plan = editor.generator_plan(&scene).unwrap();
    let ids: BTreeSet<_> = plan.objects().iter().map(|r| r.type_id()).collect();
    assert_eq!(
        ids,
        BTreeSet::from(["TREE01".to_owned(), "TREE02".to_owned()])
    );
    for &[x, y] in &plan.cells {
        assert!(
            plan.cells
                .iter()
                .all(|&[a, b]| [x, y] == [a, b] || x.abs_diff(a).max(y.abs_diff(b)) >= 2)
        );
    }
    assert_eq!(
        *plan,
        local_terrain::plan_action(
            editor.document().unwrap(),
            &scene,
            &editor.gesture.region.cells,
            &editor.local_generator.config,
            Action::Generate,
            7919,
            editor.auto_walls,
        )
        .unwrap()
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn clearing_is_limited_to_the_chosen_layer_and_complete_footprints() {
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    doc.add_record("Terrain", [18, 18], "Neutral", "TREE01")
        .unwrap();
    doc.add_record("Smudge", [21, 19], "Neutral", "WIDE")
        .unwrap();
    doc.add_record("Smudge", [16, 19], "Neutral", "WIDE")
        .unwrap();
    doc.set(Target::Overlay([19, 19]), Some(Value::Overlay(0, 3)))
        .unwrap();
    let mut ground = terrain_tools::value(doc, &scene, [20, 20]);
    ground.tile = scene.catalog.raw_tiles[&2];
    doc.set(Target::Terrain([20, 20]), Some(Value::Terrain(ground)))
        .unwrap();
    doc.commit("existing");
    let before = doc.snapshot().bytes().unwrap();
    for (layer, area) in [
        (Layer::Terrain, vec![[18, 18]]),
        (
            Layer::Smudge,
            vec![[21, 19], [21, 20], [21, 21], [22, 19], [22, 20], [22, 21]],
        ),
        (Layer::Overlay, vec![[19, 19]]),
        (Layer::Ground, vec![[20, 20]]),
    ] {
        assert!(editor.local_generator.can_clear_existing(
            editor.session.document.as_ref().unwrap(),
            &scene,
            &editor.gesture.region.cells,
            layer
        ));
        editor.toggle_preview_layer(&scene, layer).unwrap();
        let plan = editor.generator_plan(&scene).unwrap();
        assert_eq!(plan.cleared, area.into_iter().collect(), "{layer:?}");
        assert_eq!(plan.cells, plan.cleared);
        assert!(plan.can_restore(layer));
        editor.toggle_preview_layer(&scene, layer).unwrap();
        assert!(editor.generator_plan(&scene).is_none());
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        editor.toggle_preview_layer(&scene, layer).unwrap();
        editor.apply_generator(&scene).unwrap();
        assert!(!editor.local_generator.can_clear_existing(
            editor.session.document.as_ref().unwrap(),
            &scene,
            &editor.gesture.region.cells,
            layer
        ));
        let doc = editor.document().unwrap();
        assert_eq!(
            doc.overlay([19, 19]).0 == NO_OVERLAY_ID,
            layer == Layer::Overlay
        );
        assert_eq!(
            doc.record_iter().any(|(_, r)| r.cell() == Some([18, 18])),
            layer != Layer::Terrain
        );
        assert_eq!(
            doc.record_iter().any(|(_, r)| r.cell() == Some([21, 19])),
            layer != Layer::Smudge
        );
        assert!(doc.record_iter().any(|(_, r)| r.cell() == Some([16, 19])));
        assert_eq!(
            terrain_tools::value(doc, &scene, [20, 20]) == ground,
            layer != Layer::Ground
        );
        editor.history(false, &scene);
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn disabled_toolbox_should_block_apply() {
    use egui_kittest::kittest::Queryable as _;
    let _english = crate::i18n::enter(crate::i18n::Language::English);
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    editor.generate_preview(&scene).unwrap();
    let before = editor.document().unwrap().edit_revision();
    {
        let mut harness = crate::test_support::harness()
            .with_accessibility_check(false)
            .with_size([900., 850.])
            .build_ui(|ui| {
                ui.disable();
                editor.toolbox(ui, Some(&scene))
            });
        harness
            .get_by_label(tr!(terrain.local_generator_apply))
            .click();
        harness.run();
    }
    assert_eq!(editor.document().unwrap().edit_revision(), before);
    assert!(editor.generator_plan(&scene).is_some());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn pending_draft_should_block_clearing() {
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    let id = doc
        .add_record("Terrain", [18, 18], "Neutral", "TREE01")
        .unwrap();
    doc.commit("existing");
    editor.cache(&scene);
    editor.select(Some(id));
    editor.property_draft.type_id = "MISSING".into();
    assert!(editor.object_properties_dirty());
    editor.toggle_preview_layer(&scene, Layer::Terrain).unwrap();
    assert!(editor.apply_generator(&scene).is_err());
    assert!(
        editor
            .document()
            .unwrap()
            .record_iter()
            .any(|(i, _)| i == id)
    );
    assert!(editor.object_properties_dirty());
    assert_eq!(editor.property_draft.type_id, "MISSING");
    assert_eq!(editor.selected, Some(id));
    assert!(editor.generator_plan(&scene).is_some());
    editor.select(Some(id));
    editor.apply_generator(&scene).unwrap();
    assert!(
        !editor
            .document()
            .unwrap()
            .record_iter()
            .any(|(i, _)| i == id)
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn bad_frame_in_list_should_fail() {
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    editor.generate_preview(&scene).unwrap();
    editor.local_generator.config.overlays[0].options = "0,255".into();
    assert!(
        !scene
            .sprites
            .overlay_frames
            .contains_key(&("GEM01".into(), 255))
    );
    let error = editor.generate_preview(&scene).unwrap_err().to_string();
    assert!(error.contains("GEM01") && error.contains("255"), "{error}");
    assert!(editor.local_generator.preview.is_none());
    assert!(editor.apply_generator(&scene).is_err());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn clearing_walls_previews_neighbor_repairs_and_undo_restores_both() {
    let mut scene = scene_with_art();
    let catalog = Arc::make_mut(&mut scene.catalog);
    catalog.overlays = vec!["WALL".into(), "OTHER".into()];
    catalog.rules =
        vera20k_core::rules::ini_parser::IniFile::from_str("[WALL]\nWall=yes\n[OTHER]\nWall=yes\n");
    let (mut editor, _, root) = configured_editor(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    let cut = [20, 20];
    let neighbor = [20, 19];
    let other = [21, 20];
    let scope = BTreeSet::from([cut]);
    for at in [cut, neighbor] {
        doc.set(Target::Overlay(at), Some(Value::Overlay(0, 0x20)))
            .unwrap();
    }
    terrain_tools::connect_walls(doc, &scene, &scope).unwrap();
    assert_eq!(doc.overlay(neighbor), (0, 0x24));
    doc.set(Target::Overlay(other), Some(Value::Overlay(1, 0x12)))
        .unwrap();
    doc.commit("walls");
    let before = doc.snapshot().bytes().unwrap();
    editor.gesture.region.cells = scope.clone();
    editor.toggle_preview_layer(&scene, Layer::Overlay).unwrap();
    let plan = editor.generator_plan(&scene).unwrap();
    assert_eq!(plan.cleared, scope);
    assert_eq!(plan.cells, BTreeSet::from([cut, neighbor]));
    assert_eq!(plan.overlays, [(neighbor, 0, 0x20)]);
    editor.toggle_preview_layer(&scene, Layer::Overlay).unwrap();
    assert!(editor.generator_plan(&scene).is_none());
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );

    editor.toggle_preview_layer(&scene, Layer::Overlay).unwrap();
    editor.apply_generator(&scene).unwrap();
    let doc = editor.document().unwrap();
    assert_eq!(doc.overlay(cut), (NO_OVERLAY_ID, 0));
    assert_eq!(doc.overlay(neighbor), (0, 0x20));
    assert_eq!(doc.overlay(other), (1, 0x12));
    editor.history(false, &scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );

    editor.toggle_preview_layer(&scene, Layer::Overlay).unwrap();
    editor.auto_walls = false;
    assert!(editor.apply_generator(&scene).is_err());
    editor.toggle_preview_layer(&scene, Layer::Overlay).unwrap();
    assert_eq!(editor.generator_plan(&scene).unwrap().cells, scope);
    editor.apply_generator(&scene).unwrap();
    assert_eq!(editor.document().unwrap().overlay(neighbor), (0, 0x24));
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn layer_tabs_allow_adding_and_selecting_specific_assets() {
    use egui_kittest::kittest::Queryable as _;
    let _english = crate::i18n::enter(crate::i18n::Language::English);
    let scene = scene_with_art();
    let (mut editor, _, root) = configured_editor(&scene);
    editor.local_generator.config = Config::default();
    {
        let mut harness = crate::test_support::harness()
            .with_accessibility_check(false)
            .with_size([900., 850.])
            .build_ui(|ui| editor.toolbox(ui, Some(&scene)));
        harness.get_by_label("Terrain (0)").click();
        harness.run();
        harness
            .get_by_label(tr!(terrain.local_generator_add_group))
            .click();
        harness.run();
        harness
            .get_by_label(&panel::asset_label(&scene, "TREE01"))
            .click();
        harness.run();
        harness
            .get_by_label(tr!(terrain.local_generator_preview))
            .click();
        harness.run();
    }
    assert_eq!(editor.local_generator.config.terrain[0].items, ["TREE01"]);
    assert!(editor.generator_plan(&scene).is_some());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
