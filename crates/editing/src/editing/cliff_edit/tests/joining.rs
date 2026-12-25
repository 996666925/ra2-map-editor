use super::*;

#[test]
fn smooth_raise_crosses_level_12_and_flatten_can_pick_the_result() {
    let (mut e, ctx, root) = editor();
    let scene = scene_at_level(12);
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::Raise);
    e.smooth_heights = true;
    e.height_absolute = true;
    e.height_target = 16;
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| e.tool_options(ui, &scene));
    assert_eq!(e.height_target, 16);
    let at = [36, 36];
    e.pointer(&scene, Some(at), true, true, false, None);
    let plan = e.raise_lower_plan(&scene, None).unwrap();
    assert_eq!(plan.edits[&at].level, 16);
    assert_eq!(plan.edits[&[37, 36]].level, 15);
    e.pointer(&scene, None, false, false, true, None);
    assert_eq!(e.document().unwrap().terrain(at), Some(plan.edits[&at]));
    e.activate_terrain_mode(TerrainMode::Flatten);
    e.gesture.picking_height = true;
    e.pointer(&scene, Some(at), true, true, false, None);
    e.pointer(&scene, Some(at), false, false, true, None);
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| e.tool_options(ui, &scene));
    assert_eq!(e.flatten_level, 16);
    assert!(e.flatten_fixed && !e.gesture.picking_height);
    e.history(false, &scene);
    assert_eq!(e.document().unwrap().terrain(at).unwrap().level, 12);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn height_fill_picks_cliff_top_previews_then_commits_and_cancels_as_one_edit() {
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    let cliffs =
        cliff_tools::plan(doc, &scene, cliff_tools::rectangle([30, 30], [42, 42]), 4).unwrap();
    cliffs.apply(doc).unwrap();
    for &at in &cliffs.interior {
        let old = terrain_tools::value(doc, &scene, at);
        doc.set(
            Target::Terrain(at),
            Some(Value::Terrain(crate::document::TerrainValue {
                level: 4,
                ..old
            })),
        )
        .unwrap();
    }
    doc.commit("hollow");
    let before = doc.snapshot().bytes().unwrap();
    e.activate_terrain_mode(TerrainMode::HeightFill);
    assert!(e.gesture.picking_height);
    let wall = cliffs.cliffs[0].origin;
    e.pointer(&scene, Some(wall), true, true, false, None);
    e.pointer(&scene, Some(wall), false, false, true, None);
    assert_eq!(e.flatten_level, 8);
    assert!(!e.gesture.picking_height);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    e.pointer(&scene, Some([36, 36]), true, true, false, None);
    let plan = e.plateau_preview_plan(&scene, [36, 36]).unwrap();
    let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        e.terrain_preview(
            ui.painter(),
            &scene,
            ui.max_rect(),
            &crate::camera::MapCamera {
                center: scene.bounds.center(),
                zoom: 0.75,
            },
            Some([36, 36]),
        );
    });
    assert!(!output.shapes.is_empty());
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    e.flatten_level = 12; // An active gesture keeps its picked height.
    e.pointer(&scene, None, false, false, true, None);
    assert!(!e.gesture_active());
    for (&at, &v) in &plan.edits {
        assert_eq!(e.session.document.as_ref().unwrap().terrain(at), Some(v));
    }
    let after = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.history(false, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    e.history(true, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    e.flatten_level = 9;
    e.pointer(&scene, Some([36, 36]), true, true, false, None);
    assert!(e.cancel_active(&scene));
    e.pointer(&scene, Some([36, 36]), false, false, true, None);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    // The same picker is available for the existing flatten brush.
    e.activate_terrain_mode(TerrainMode::Flatten);
    e.gesture.picking_height = true;
    e.pointer(&scene, Some([36, 36]), true, true, false, None);
    e.pointer(&scene, Some([36, 36]), false, false, true, None);
    assert_eq!(e.flatten_level, 8);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn manual_cliff_defaults_to_low_ground_and_keeps_explicit_high_anchors() {
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    let choices = terrain_ui::choices(
        &scene,
        Some(ra2_map_assets::terrain_library::TerrainCategory::Cliff),
        None,
        false,
        false,
        "",
    );
    let index = *choices
        .iter()
        .find(|&&i| {
            let b = &scene.brushes[i];
            let t = &scene.palette.templates[&(b.key.tile_id, b.key.variant)];
            t.cells
                .first()
                .and_then(|s| *s)
                .is_some_and(|s| s.height == 4)
                && t.cells.iter().flatten().any(|s| s.height == 0)
        })
        .unwrap();
    e.select_terrain_material(index, false);
    let brush = &scene.brushes[e.brush];
    let t = &scene.palette.templates[&(brush.key.tile_id, brush.key.variant)];
    assert_eq!(t.cells[usize::from(brush.key.sub_tile)].unwrap().height, 0);
    e.template_level = None;
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let at = [35, 35];
    let plan = terrain_tools::template_placement(
        e.session.document.as_ref().unwrap(),
        &scene,
        brush,
        at,
        None,
    )
    .unwrap();
    assert_eq!(
        plan.iter().find(|(cell, _)| *cell == at).unwrap().1.level,
        4
    );
    e.pointer(&scene, Some(at), true, true, false, None);
    e.pointer(&scene, Some(at), false, false, true, None);
    for (cell, v) in plan {
        assert_eq!(e.session.document.as_ref().unwrap().terrain(cell), Some(v));
    }
    e.history(false, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    let high = scene
        .brushes
        .iter()
        .position(|b| {
            b.key.tile_id == brush.key.tile_id
                && b.key.variant == brush.key.variant
                && b.key.sub_tile == 0
        })
        .unwrap();
    e.brush = high;
    crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        e.terrain_template_options(ui, &scene)
    });
    assert_eq!(
        e.brush, high,
        "redrawing options must preserve a manually chosen high anchor"
    );
    let next = choices.iter().position(|&i| i == index).unwrap() + 1;
    {
        use egui_kittest::kittest::Queryable as _;
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ))
            })
            .with_accessibility_check(false)
            .build_ui(|ui| e.terrain_template_options(ui, &scene));
        harness.run();
        harness.get_by_label("下一块 ▶").click();
        harness.run();
        drop(harness);
        assert_eq!(e.brush, choices[next]);
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ))
            })
            .with_accessibility_check(false)
            .build_ui(|ui| e.terrain_template_options(ui, &scene));
        harness.run();
        harness.get_by_label("◀ 上一块").click();
        harness.run();
        drop(harness);
        assert_eq!(e.brush, index);
    }
    e.select_terrain_material(high, true);
    assert_eq!(e.brush, high);
    assert_eq!(e.terrain_mode, TerrainMode::Subtile);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn joining_gestures_cache_previews_freeze_the_mode_and_cancel_invalid_strokes() {
    let f = ra2_map_assets::test_support::Fixture::with_joining();
    let mut install = f.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = crate::map::load_scene_bytes(
        &mut install,
        "joining.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 40,
            height: 40,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut e, ctx, root) = editor();
    e.attach(&scene);
    e.tool = Tool::Terrain;
    for (mode, path) in [
        (TerrainMode::Water, vec![[26, 26], [49, 49]]),
        (
            TerrainMode::WaterOutline,
            vec![[28, 28], [42, 28], [42, 42], [28, 42]],
        ),
        (
            TerrainMode::WaterOutline,
            vec![[28, 38], [38, 28], [48, 38], [38, 48]],
        ),
        (TerrainMode::Road, vec![[28, 28], [42, 28]]),
    ] {
        e.tool = Tool::Terrain;
        e.terrain_mode = mode;
        let before = e
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap();
        for (i, &at) in path.iter().enumerate() {
            e.pointer(&scene, Some(at), i == 0, true, false, None);
        }
        let at = *path.last().unwrap();
        let p = e.plateau_preview_plan(&scene, at).unwrap();
        let same = e.plateau_preview_plan(&scene, at).unwrap();
        assert!(Arc::ptr_eq(&p, &same));
        let rendered = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            e.terrain_preview(
                ui.painter(),
                &scene,
                ui.max_rect(),
                &crate::camera::MapCamera {
                    center: scene.bounds.center(),
                    zoom: 0.3,
                },
                Some(at),
            )
        });
        assert!(!rendered.shapes.is_empty());
        assert_eq!(
            e.session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        e.terrain_mode = TerrainMode::LandFill;
        e.tool = Tool::Erase;
        e.pointer(&scene, None, false, false, true, None);
        assert!(!e.status.starts_with("本笔未修改"), "{}", e.status);
        for (&at, &v) in &p.edits {
            assert_eq!(e.session.document.as_ref().unwrap().terrain(at), Some(v));
        }
        if mode == TerrainMode::Water {
            let lake = e
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap();
            e.activate_terrain_mode(TerrainMode::CliffPolyline);
            let start = [32, 36];
            let end = [43, 36];
            assert!(ra2_map_scene::shore_tools::wet(
                &scene,
                e.session.document.as_ref().unwrap().terrain(start).unwrap()
            ));
            for at in [start, end] {
                e.pointer(&scene, Some(at), true, true, false, None);
                e.pointer(&scene, Some(at), false, false, true, None);
            }
            let cliffs = e.plateau_preview_plan(&scene, end).unwrap();
            assert!(!cliffs.cliffs.is_empty());
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                lake
            );
            polyline_key(&mut e, &ctx, &scene, egui::Key::Enter);
            for (&at, &v) in &cliffs.edits {
                assert_eq!(e.session.document.as_ref().unwrap().terrain(at), Some(v));
            }
            e.history(false, &scene);
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                lake
            );

            e.activate_terrain_mode(TerrainMode::Plateau);
            e.pointer(&scene, Some([32, 32]), true, true, false, None);
            e.pointer(&scene, Some([43, 42]), false, false, true, None);
            let island = e
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap();
            assert_ne!(island, lake);

            e.activate_terrain_mode(TerrainMode::RampEntrance);
            let (start, end) = ([36, 42], [38, 42]);
            e.pointer(&scene, Some(start), true, true, false, None);
            e.pointer(&scene, Some(end), false, true, false, None);
            let entrance = e.plateau_preview_plan(&scene, end).unwrap();
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                island
            );
            e.pointer(&scene, Some(end), false, false, true, None);
            for (&at, &v) in &entrance.edits {
                assert_eq!(e.session.document.as_ref().unwrap().terrain(at), Some(v));
            }
            e.history(false, &scene);
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                island
            );
            e.history(false, &scene);
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                lake
            );
        }
        e.history(false, &scene);
        assert_eq!(
            e.session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
    }
    e.tool = Tool::Terrain;
    e.terrain_mode = TerrainMode::Water;
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.pointer(&scene, Some([28, 28]), true, true, false, None);
    assert!(e.plateau_preview_plan(&scene, [28, 28]).is_err());
    e.pointer(&scene, None, false, false, true, None);
    assert!(e.status.starts_with("本笔未修改"));
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    assert!(!e.gesture_active());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn water_outline_repaints_ice_and_preserves_the_rest_of_the_lake() {
    use crate::document::{Target, TerrainValue, Value};
    use ra2_map_scene::shore_tools;

    let fixture = ra2_map_assets::test_support::Fixture::with_joining();
    let mut scene = scene_from_fixture(&fixture, 4);
    let palette = Arc::get_mut(&mut scene.palette).unwrap();
    palette.bundled_ice_sets = Some([4096, 4160, 4224]);
    let tiles = [4096, 4104, 4114, 4176, 4180, 4287];
    palette
        .raw_ids
        .extend(tiles.map(|tile| (i32::from(tile), tile)));
    let art = palette.images.values().next().unwrap().clone();
    for tile_id in tiles {
        palette.images.insert(
            vera20k_core::map::theater::TileKey {
                tile_id,
                sub_tile: 0,
                variant: 0,
            },
            art.clone(),
        );
    }
    Arc::make_mut(&mut scene.catalog)
        .raw_tiles
        .extend(tiles.map(|tile| (tile, i32::from(tile))));

    let (mut e, _, root) = editor();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    let lake = ra2_map_scene::cliff_tools::rectangle([26, 26], [49, 49]);
    shore_tools::plan(doc, &scene, lake, Some(true))
        .unwrap()
        .apply(doc)
        .unwrap();
    let water = doc.terrain([32, 32]).unwrap();
    let selected = [[32, 33], [33, 33], [34, 33], [35, 33], [34, 34]];
    let kept = [36, 33];
    for (at, tile) in selected
        .into_iter()
        .zip([4096, 4176, 4180, 4104, 4287])
        .chain([(kept, 4104)])
    {
        doc.set(
            Target::Terrain(at),
            Some(Value::Terrain(TerrainValue {
                tile,
                ice: 1,
                ..water
            })),
        )
        .unwrap();
    }
    doc.commit("frozen lake");
    let kept_ice = doc.terrain(kept).unwrap();
    let before = doc.snapshot().bytes().unwrap();

    e.activate_terrain_mode(TerrainMode::WaterOutline);
    let path = [[31, 31], [35, 31], [35, 35], [31, 35]];
    for (i, &at) in path.iter().enumerate() {
        e.pointer(&scene, Some(at), i == 0, true, false, None);
    }
    let preview = e.plateau_preview_plan(&scene, path[3]).unwrap();
    assert!(preview.cliffs.is_empty());
    assert_eq!(preview.edits.len(), selected.len() + 1);
    let new_edge = TerrainValue {
        tile: 4114,
        ..water
    };
    let reshaped = TerrainValue {
        tile: 4096,
        ..kept_ice
    };
    assert_eq!(preview.edits[&[35, 33]], new_edge);
    assert_eq!(preview.edits[&kept], reshaped);
    assert!(
        selected
            .into_iter()
            .filter(|&at| at != [35, 33])
            .all(|at| preview.edits[&at] == water)
    );
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    e.pointer(&scene, Some(path[3]), false, false, true, None);
    let doc = e.session.document.as_ref().unwrap();
    for (&at, &after) in &preview.edits {
        assert_eq!(doc.terrain(at), Some(after));
    }
    let after = doc.snapshot().bytes().unwrap();
    e.history(false, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    e.history(true, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}
