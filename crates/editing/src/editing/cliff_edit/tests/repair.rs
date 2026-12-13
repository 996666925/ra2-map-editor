use super::*;

#[test]
fn repair_options_do_not_change_plateau_or_manual_template_height_settings() {
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::CliffHeightRepair);
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| e.tool_options(ui, &scene));
    assert_eq!(
        e.template_level, None,
        "repair options must not disable automatic plateau height inference"
    );
    e.template_level = Some(9);
    e.cliff_repair_base = 3;
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| e.tool_options(ui, &scene));
    assert_eq!(e.template_level, Some(9));
    assert_eq!(e.cliff_repair_base, 3);
    e.activate_terrain_mode(TerrainMode::HeightFill);
    assert!(e.gesture.picking_height);
    e.activate_terrain_mode(TerrainMode::HeightFill);
    assert!(
        e.gesture.picking_height,
        "clicking the active tool should not turn off its pending height pick"
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn repair_ghost_draws_individual_subtiles_at_their_saved_height() {
    for multi in [false, true] {
        assert_repair_ghost(multi);
    }
}

#[test]
fn height_preview_invalidates_pending_edits_and_resource_reloads() {
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    let brush = scene
        .brushes
        .iter()
        .find(|b| {
            scene.palette.groups.get(&b.key.tile_id).is_some_and(|g| {
                g.category == ra2_map_assets::terrain_library::TerrainCategory::Cliff
            }) && scene.palette.templates[&(b.key.tile_id, 0)].cells[usize::from(b.key.sub_tile)]
                .is_some_and(|s| s.height == 4)
        })
        .unwrap();
    let at = [36, 36];
    e.session
        .document
        .as_mut()
        .unwrap()
        .set(
            Target::Terrain(at),
            Some(Value::Terrain(crate::document::TerrainValue {
                tile: brush.raw,
                sub: brush.key.sub_tile,
                level: 0,
                ice: 0,
            })),
        )
        .unwrap();
    e.session.document.as_mut().unwrap().commit("old subtile");
    e.activate_terrain_mode(TerrainMode::CliffHeightRepair);
    e.pointer(&scene, Some(at), true, true, false, None);
    let first = e.plateau_preview_plan(&scene, at).unwrap();
    e.session
        .document
        .as_mut()
        .unwrap()
        .set(Target::Overlay(at), Some(Value::Overlay(1, 0)))
        .unwrap();
    assert!(e.plateau_preview_plan(&scene, at).is_err());
    e.session.document.as_mut().unwrap().cancel();
    let restored = e.plateau_preview_plan(&scene, at).unwrap();
    assert!(!Arc::ptr_eq(&first, &restored));
    let alternate = self::scene();
    let reloaded = e.plateau_preview_plan(&alternate, at).unwrap();
    assert!(!Arc::ptr_eq(&restored, &reloaded));
    let old = terrain_ui::subtile_texture(&mut e.ui_state, &ctx, &scene, brush.key).unwrap();
    let new = terrain_ui::subtile_texture(&mut e.ui_state, &ctx, &alternate, brush.key).unwrap();
    assert_ne!(
        old.id(),
        new.id(),
        "a resource reload must not reuse the prior palette texture"
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cliff_height_repair_previews_only_heights_and_keeps_a_hand_assembled_partial_stamp() {
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    let brush = scene
        .brushes
        .iter()
        .find(|b| {
            scene.palette.groups.get(&b.key.tile_id).is_some_and(|g| {
                g.category == ra2_map_assets::terrain_library::TerrainCategory::Cliff
            }) && scene.palette.templates[&(b.key.tile_id, 0)].cells[usize::from(b.key.sub_tile)]
                .is_some_and(|s| s.height == 4)
        })
        .unwrap();
    let at = [36, 36];
    let doc = e.session.document.as_mut().unwrap();
    doc.set(
        Target::Terrain(at),
        Some(Value::Terrain(crate::document::TerrainValue {
            tile: brush.raw,
            sub: brush.key.sub_tile,
            level: 0,
            ice: 7,
        })),
    )
    .unwrap();
    doc.commit("old partial stamp");
    let before = doc.snapshot().bytes().unwrap();
    e.activate_terrain_mode(TerrainMode::CliffHeightRepair);
    e.template_level = Some(0);
    e.pointer(&scene, Some([34, 34]), true, true, false, None);
    e.pointer(&scene, Some([38, 38]), false, true, false, None);
    let plan = e.plateau_preview_plan(&scene, [38, 38]).unwrap();
    assert_eq!(plan.edits.len(), 1);
    assert_eq!(plan.edits[&at].level, 4);
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        e.tool_options(ui, &scene);
        e.terrain_preview(
            ui.painter(),
            &scene,
            ui.max_rect(),
            &crate::camera::MapCamera {
                center: scene.bounds.center(),
                zoom: 0.75,
            },
            Some([38, 38]),
        );
    });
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
    e.pointer(&scene, Some([38, 38]), false, false, true, None);
    assert_eq!(
        e.session.document.as_ref().unwrap().terrain(at).unwrap(),
        plan.edits[&at]
    );
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .terrain(at)
            .unwrap()
            .ice,
        7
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
        before
    );
    e.history(true, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .terrain(at)
            .unwrap()
            .level,
        4
    );
    e.activate_terrain_mode(TerrainMode::HeightFill);
    e.pointer(&scene, Some(at), true, true, false, None);
    assert_eq!(
        e.flatten_level, 4,
        "partial cliff can be picked after repair"
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cliff_repair_brush_interpolates_drag_commits_once_cancels_and_redoes() {
    use ra2_map_document::document::{Target, Value};
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    let line = cliff_authoring::polyline(doc, &scene, &[[28, 28], [46, 28]], 4, false).unwrap();
    line.apply(doc).unwrap();
    doc.commit("line");
    let missing: BTreeSet<_> = line
        .edits
        .keys()
        .copied()
        .filter(|at| (32..=40).contains(&at[0]))
        .collect();
    assert!(!missing.is_empty());
    let clear = scene.catalog.raw_tiles[&(scene.palette.tile_ids.unwrap().clear as u16)];
    for &at in &missing {
        doc.set(
            Target::Terrain(at),
            Some(Value::Terrain(ra2_map_document::document::TerrainValue {
                tile: clear,
                sub: 0,
                level: 4,
                ice: 0,
            })),
        )
        .unwrap();
    }
    e.commit(&scene, "erase gaps");
    e.activate_terrain_mode(TerrainMode::CliffRepair);
    e.cliff_brush_width = 3;
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let start = *missing.first().unwrap();
    let end = *missing.last().unwrap();
    for cancel in [true, false] {
        e.pointer(&scene, Some(start), true, true, false, None);
        e.pointer(&scene, Some(end), false, true, false, None);
        let plan = e.plateau_preview_plan(&scene, end).unwrap();
        assert!(
            missing.iter().all(|at| plan.edits.contains_key(at)),
            "brush skipped a gap"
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
        if cancel {
            polyline_key(&mut e, &ctx, &scene, egui::Key::Escape);
            e.pointer(&scene, Some(end), false, false, true, None);
            assert!(!e.gesture_active());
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
        } else {
            e.pointer(&scene, Some(end), false, false, true, None);
            assert!(!e.gesture_active(), "{}", e.status);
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
            assert_ne!(before, after);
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
        }
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn repair_brush_does_not_connect_across_an_off_canvas_drag() {
    let (mut e, _, root) = editor();
    let scene = scene();
    e.attach(&scene);
    let doc = e.session.document.as_ref().unwrap();
    let mut brush = RepairBrush {
        width: 1,
        last: None,
        cells: BTreeSet::new(),
    };
    assert!(brush.sample(doc, Some([28, 28])));
    assert!(!brush.sample(doc, None));
    assert!(brush.sample(doc, Some([40, 28])));
    assert_eq!(brush.cells, BTreeSet::from([[28, 28], [40, 28]]));
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cliff_repair_brush_connects_manually_erased_corners_on_flat_ground() {
    use ra2_map_document::document::{Target, TerrainValue, Value};
    for high_left in [false, true] {
        let (mut e, ctx, root) = editor();
        let scene = scene_at_level(0);
        e.attach(&scene);
        let doc = e.session.document.as_mut().unwrap();
        let outline =
            cliff_authoring::polyline(doc, &scene, &[[28, 40], [40, 40], [40, 28]], 0, high_left)
                .unwrap();
        outline.apply(doc).unwrap();
        doc.commit("manual outline");
        let missing: BTreeSet<_> = outline
            .cliffs
            .iter()
            .filter(|s| s.origin[0].abs_diff(40) <= 2 && s.origin[1].abs_diff(40) <= 2)
            .flat_map(|s| {
                let t = &scene.palette.templates[&(s.tile, 0)];
                let width = usize::from(t.width);
                t.cells.iter().enumerate().filter_map(move |(sub, cell)| {
                    cell.map(|_| {
                        [
                            s.origin[0] + (sub % width) as u16,
                            s.origin[1] + (sub / width) as u16,
                        ]
                    })
                })
            })
            .collect();
        assert!(!missing.is_empty());
        let clear = scene.catalog.raw_tiles[&(scene.palette.tile_ids.unwrap().clear as u16)];
        for &at in &missing {
            doc.set(
                Target::Terrain(at),
                Some(Value::Terrain(TerrainValue {
                    tile: clear,
                    sub: 0,
                    level: 0,
                    ice: 0,
                })),
            )
            .unwrap();
        }
        e.commit(&scene, "erase corner");
        e.activate_terrain_mode(TerrainMode::CliffRepair);
        assert_eq!(e.cliff_brush_width, 7);
        let before = e
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap();
        for cancel in [true, false] {
            e.pointer(&scene, Some([38, 40]), true, true, false, None);
            e.pointer(&scene, Some([42, 40]), false, true, false, None);
            let repaired = e.plateau_preview_plan(&scene, [42, 40]).unwrap();
            assert!(
                !repaired.edits.is_empty(),
                "manual corner still has no preview"
            );
            assert!(repaired.interior.is_empty());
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
            if cancel {
                polyline_key(&mut e, &ctx, &scene, egui::Key::Escape);
                e.pointer(&scene, Some([42, 40]), false, false, true, None);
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
            } else {
                e.pointer(&scene, Some([42, 40]), false, false, true, None);
                assert!(!e.gesture_active(), "{}", e.status);
                for (&at, &v) in &repaired.edits {
                    assert_eq!(e.session.document.as_ref().unwrap().terrain(at), Some(v));
                    assert!(!outline.edits.contains_key(&at) || missing.contains(&at));
                }
                let after = e
                    .session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap();
                assert_ne!(before, after);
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
            }
        }
        drop(e);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn cliff_repair_left_brush_rebuilds_misplaced_manual_tiles_as_one_undoable_edit() {
    use ra2_map_document::document::{Target, TerrainValue, Value};
    let (mut e, ctx, root) = editor();
    let scene = scene_at_level(0);
    e.attach(&scene);
    let tile = scene.palette.tile_ids.unwrap().cliffs.cliff_set.unwrap() + 17;
    let template = &scene.palette.templates[&(tile, 0)];
    for origin in [
        [28, 25],
        [29, 27],
        [30, 29],
        [30, 30],
        [32, 31],
        [33, 33],
        [34, 34],
        [35, 36],
        [37, 38],
        [38, 40],
        [39, 41],
    ] {
        for (sub, metadata) in template.cells.iter().enumerate() {
            if let Some(metadata) = metadata {
                let at = [
                    origin[0] + sub as u16 % template.width,
                    origin[1] + sub as u16 / template.width,
                ];
                e.session
                    .document
                    .as_mut()
                    .unwrap()
                    .set(
                        Target::Terrain(at),
                        Some(Value::Terrain(TerrainValue {
                            tile: scene.catalog.raw_tiles[&tile],
                            sub: sub as u8,
                            level: metadata.height,
                            ice: 0,
                        })),
                    )
                    .unwrap();
            }
        }
    }
    e.commit(&scene, "misplaced manual line");
    e.activate_terrain_mode(TerrainMode::CliffRepair);
    e.cliff_brush_width = 1;
    let at = [32, 31];
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    for cancel in [true, false] {
        e.pointer(&scene, Some(at), true, true, false, None);
        let preview = e.plateau_preview_plan(&scene, at).unwrap();
        assert!(!preview.edits.is_empty());
        assert!(preview.interior.is_empty());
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
        if cancel {
            polyline_key(&mut e, &ctx, &scene, egui::Key::Escape);
            e.pointer(&scene, Some(at), false, false, true, None);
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
        } else {
            e.pointer(&scene, Some(at), false, false, true, None);
            assert!(!e.gesture_active(), "{}", e.status);
            for (&cell, &v) in &preview.edits {
                assert_eq!(e.session.document.as_ref().unwrap().terrain(cell), Some(v));
            }
            let after = e
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap();
            assert_ne!(after, before);
            assert!(
                cliff_authoring::repair(
                    e.session.document.as_ref().unwrap(),
                    &scene,
                    &BTreeSet::from([at])
                )
                .unwrap()
                .edits
                .is_empty()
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
        }
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cliff_repair_brush_reports_no_connection_without_an_empty_history_entry() {
    let (mut e, _, root) = editor();
    let scene = scene_at_level(0);
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::CliffRepair);
    let doc = e.session.document.as_ref().unwrap();
    let before = doc.snapshot().bytes().unwrap();
    assert!(doc.undo_name().is_none());
    e.pointer(&scene, Some([40, 40]), true, true, false, None);
    let error = e
        .plateau_preview_plan(&scene, [40, 40])
        .err()
        .expect("plain ground must explain why repair is unavailable")
        .to_string();
    assert!(error.contains("未找到可修补的连接"), "{error}");
    e.pointer(&scene, Some([40, 40]), false, false, true, None);
    assert!(!e.gesture_active());
    assert!(e.status.contains("未找到可修补的连接"), "{}", e.status);
    let doc = e.session.document.as_ref().unwrap();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert!(doc.undo_name().is_none());
    assert!(doc.redo_name().is_none());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}
