use super::*;
use crate::test_support::{editor, terrain_scene};

#[test]
fn flatten_nudges_keep_the_tool_and_fixed_target_and_each_have_their_own_undo() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::Flatten);
    e.smooth_heights = false;
    e.auto_lat = false;
    e.flatten_fixed = true;
    e.flatten_level = 9;
    e.height_step = 7;
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.nudge_flatten_height(&scene, [20, 20], true);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .terrain([20, 20])
            .unwrap()
            .level,
        1
    );
    e.nudge_flatten_height(&scene, [20, 20], true);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .terrain([20, 20])
            .unwrap()
            .level,
        2
    );
    assert_eq!(e.terrain_mode, TerrainMode::Flatten);
    assert_eq!(e.flatten_level, 9);
    e.history(false, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .terrain([20, 20])
            .unwrap()
            .level,
        1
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
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.nudge_flatten_height(&scene, [20, 20], true);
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
    e.cancel_active(&scene);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn height_preview_freezes_all_settings_and_commits_its_exact_plan() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::Raise);
    e.height_step = 4;
    e.smooth_heights = false;
    e.auto_lat = false;
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.pointer(&scene, Some([21, 20]), false, true, false, None);
    let plan = e.raise_lower_plan(&scene, None).unwrap();
    assert_eq!(plan.edits.len(), 2);
    assert!(plan.edits.values().all(|v| v.level == 4));
    e.radius = 7;
    e.height_absolute = true;
    e.height_target = 12;
    e.smooth_heights = true;
    e.auto_lat = true;
    e.terrain_mode = TerrainMode::Lower;
    assert!(Arc::ptr_eq(
        &plan,
        &e.raise_lower_plan(&scene, None).unwrap()
    ));
    let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        e.terrain_preview(
            ui.painter(),
            &scene,
            ui.max_rect(),
            &crate::camera::MapCamera {
                center: scene.bounds.center(),
                zoom: 1.,
            },
            None,
        )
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
    e.pointer(&scene, None, false, false, true, None);
    for (&at, &v) in &plan.edits {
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
        before
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn height_preview_clamps_raw_ground_and_rejects_a_partial_cliff_before_release() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::Raise);
    e.smooth_heights = false;
    e.auto_lat = false;
    let old = terrain_tools::value(e.session.document.as_ref().unwrap(), &scene, [20, 20]);
    e.session
        .document
        .as_mut()
        .unwrap()
        .set(
            Target::Terrain([20, 20]),
            Some(Value::Terrain(crate::document::TerrainValue {
                level: 126,
                ..old
            })),
        )
        .unwrap();
    e.height_step = 4;
    assert_eq!(
        e.raise_lower_plan(&scene, Some([20, 20])).unwrap().edits[&[20, 20]].level,
        127
    );
    e.session.document.as_mut().unwrap().cancel();
    // Use the authoring fixture, which contains a complete multi-cell cliff.
    let f = ra2_map_assets::test_support::Fixture::with_authoring();
    let mut install = f.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = crate::map::load_scene_bytes(
        &mut install,
        "height.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 60,
            height: 60,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    e.attach(&scene);
    let ring = ra2_map_scene::cliff_tools::plan(
        e.session.document.as_ref().unwrap(),
        &scene,
        ra2_map_scene::cliff_tools::rectangle([40, 40], [52, 52]),
        0,
    )
    .unwrap();
    ring.apply(e.session.document.as_mut().unwrap()).unwrap();
    e.session.document.as_mut().unwrap().commit("cliffs");
    let stamp = ring
        .cliffs
        .iter()
        .find(|s| {
            scene.palette.templates[&(s.tile, 0)]
                .cells
                .iter()
                .flatten()
                .count()
                > 1
        })
        .unwrap();
    let t = &scene.palette.templates[&(stamp.tile, 0)];
    let cells: Vec<_> = t
        .cells
        .iter()
        .enumerate()
        .filter(|(_, s)| s.is_some())
        .map(|(sub, _)| {
            [
                stamp.origin[0] + sub as u16 % t.width,
                stamp.origin[1] + sub as u16 / t.width,
            ]
        })
        .collect();
    let at = cells[0];
    e.activate_terrain_mode(TerrainMode::Raise);
    e.height_absolute = true;
    e.height_target = 8;
    let plan = e.raise_lower_plan(&scene, Some(at)).unwrap();
    assert_eq!(plan.edits.len(), cells.len());
    e.smooth_heights = true;
    e.radius = 5;
    assert_eq!(
        e.raise_lower_plan(&scene, Some(at)).unwrap().edits,
        plan.edits,
        "normal cliff click automatically moves the full template despite smooth mode and brush size"
    );
    e.brush_modifiers(egui::Modifiers::CTRL);
    let connected = e.raise_lower_plan(&scene, Some(at)).unwrap();
    assert!(connected.edits.len() > plan.edits.len());
    e.pointer(&scene, Some(at), true, true, false, None);
    e.brush_modifiers(egui::Modifiers::NONE);
    assert_eq!(
        e.raise_lower_plan(&scene, None).unwrap().edits,
        connected.edits,
        "Ctrl is captured on press"
    );
    e.cancel_active(&scene);
    e.smooth_heights = false;
    e.radius = 1;
    let missing = cells[1];
    e.session
        .document
        .as_mut()
        .unwrap()
        .set(Target::Terrain(missing), Some(Value::Terrain(old)))
        .unwrap();
    assert!(
        e.raise_lower_plan(&scene, Some(at))
            .err()
            .unwrap()
            .contains("不完整")
    );
    e.session.document.as_mut().unwrap().commit("partial cliff");
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.pointer(&scene, Some(at), true, true, false, None);
    assert!(e.raise_lower_plan(&scene, None).is_err());
    e.pointer(&scene, None, false, false, true, None);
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
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn raise_preview_draws_paved_slope_textures_and_commits_the_same_tiles() {
    let (mut e, ctx, root) = editor();
    let fixture = ra2_map_assets::test_support::Fixture::with_joining();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = crate::map::load_scene_bytes(
        &mut install,
        "road-height.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    let road = ra2_map_scene::road_tools::plan(doc, &scene, [40, 50], [56, 50], false).unwrap();
    road.apply(doc).unwrap();
    doc.commit("paved road");
    let before = doc.snapshot().bytes().unwrap();
    e.activate_terrain_mode(TerrainMode::Raise);
    e.height_step = 1;
    e.radius = 7;
    e.smooth_heights = true;
    e.auto_lat = true;
    let at = [50, 50];
    e.pointer(&scene, Some(at), true, true, false, None);
    let plan = e.raise_lower_plan(&scene, None).unwrap();
    assert_eq!(plan.cliffs.len(), 2);
    let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], 4);
    let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        e.terrain_preview(
            ui.painter(),
            &scene,
            ui.max_rect(),
            &crate::camera::MapCamera {
                center: egui::pos2(x, y),
                zoom: 1.,
            },
            None,
        )
    });
    for stamp in &plan.cliffs {
        for sub in 0..3 {
            let texture = e.ui_state.textures[&(stamp.tile, sub, 0)].id();
            assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture)
            }));
        }
    }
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
    e.pointer(&scene, None, false, false, true, None);
    for (&at, &v) in &plan.edits {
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
        before
    );

    e.smooth_heights = false;
    e.radius = 1;
    e.pointer(&scene, Some(at), true, true, false, None);
    let error = e.raise_lower_plan(&scene, None).err().unwrap();
    assert!(error.contains("整块公路"));
    e.pointer(&scene, None, false, false, true, None);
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
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

/// Place only the cliff art: both banks deliberately remain at level zero.
fn unfilled_cliff_scene(e: &mut Editor) -> (MapScene, BTreeSet<Cell>) {
    let fixture = ra2_map_assets::test_support::Fixture::with_authoring();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = crate::map::load_scene_bytes(
        &mut install,
        "unfilled-cliffs.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 60,
            height: 60,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    e.attach(&scene);
    let ring = ra2_map_scene::cliff_tools::plan(
        e.session.document.as_ref().unwrap(),
        &scene,
        ra2_map_scene::cliff_tools::rectangle([40, 40], [52, 52]),
        0,
    )
    .unwrap();
    for (&at, &v) in &ring.edits {
        let cliff = scene
            .palette
            .raw_ids
            .get(&v.tile)
            .and_then(|tile| scene.palette.groups.get(tile))
            .is_some_and(|group| {
                group.category == ra2_map_assets::terrain_library::TerrainCategory::Cliff
            });
        if cliff {
            e.session
                .document
                .as_mut()
                .unwrap()
                .set(Target::Terrain(at), Some(Value::Terrain(v)))
                .unwrap();
        }
    }
    e.session
        .document
        .as_mut()
        .unwrap()
        .commit("unfilled cliff outline");
    assert_eq!(
        terrain_tools::value(e.session.document.as_ref().unwrap(), &scene, [46, 46]).level,
        0
    );
    assert_eq!(
        terrain_tools::value(e.session.document.as_ref().unwrap(), &scene, [35, 46]).level,
        0
    );
    (scene, ring.interior)
}

#[test]
fn raising_unfilled_cliff_interior_protects_the_exterior_in_raw_and_smooth_modes() {
    let (mut e, _, root) = editor();
    let (scene, interior) = unfilled_cliff_scene(&mut e);
    e.activate_terrain_mode(TerrainMode::Raise);
    e.radius = 31;
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    for smooth in [false, true] {
        for absolute in [false, true] {
            for lat in [false, true] {
                e.smooth_heights = smooth;
                e.auto_lat = lat;
                e.height_absolute = absolute;
                e.height_step = 1;
                e.height_target = 4;
                let hover = e.raise_lower_plan(&scene, Some([46, 46])).unwrap();
                assert!(hover.edits.contains_key(&[46, 46]));
                assert!(
                    hover.edits.keys().all(|at| interior.contains(at)),
                    "smooth={smooth}, absolute={absolute}, lat={lat}"
                );
                e.pointer(&scene, Some([46, 46]), true, true, false, None);
                e.pointer(&scene, Some([54, 46]), false, true, false, None);
                let plan = e.raise_lower_plan(&scene, None).unwrap();
                assert!(plan.edits.contains_key(&[46, 46]));
                assert!(
                    plan.edits.keys().all(|at| interior.contains(at)),
                    "dragging across the wall must keep the starting bank"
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
                e.pointer(&scene, None, false, false, true, None);
                for (&at, &v) in &plan.edits {
                    assert_eq!(
                        terrain_tools::value(e.session.document.as_ref().unwrap(), &scene, at),
                        v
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
                e.history(true, &scene);
                for (&at, &v) in &plan.edits {
                    assert_eq!(
                        terrain_tools::value(e.session.document.as_ref().unwrap(), &scene, at),
                        v
                    );
                }
                e.history(false, &scene);
            }
        }
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn raising_from_outside_cliffs_protects_the_unfilled_interior() {
    let (mut e, _, root) = editor();
    let (scene, interior) = unfilled_cliff_scene(&mut e);
    e.activate_terrain_mode(TerrainMode::Raise);
    e.radius = 31;
    e.height_step = 1;
    e.auto_lat = false;
    for smooth in [false, true] {
        e.smooth_heights = smooth;
        let plan = e.raise_lower_plan(&scene, Some([35, 46])).unwrap();
        assert!(plan.edits.contains_key(&[35, 46]));
        assert!(plan.edits.keys().all(|at| !interior.contains(at)));
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn raising_one_cell_diagonal_strokes_still_edits_every_sample() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::Raise);
    e.smooth_heights = false;
    e.auto_lat = false;
    e.radius = 1;
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.pointer(&scene, Some([24, 24]), false, true, false, None);
    e.pointer(&scene, None, false, true, false, None);
    e.pointer(&scene, Some([26, 24]), false, true, false, None);
    let plan = e.raise_lower_plan(&scene, None).unwrap();
    assert_eq!(
        plan.edits.keys().copied().collect::<BTreeSet<_>>(),
        (20..=24).map(|x| [x, x]).chain([[26, 24]]).collect()
    );
    e.pointer(&scene, None, false, false, true, None);
    for at in (20..=24).map(|x| [x, x]).chain([[26, 24]]) {
        assert_eq!(
            terrain_tools::value(e.session.document.as_ref().unwrap(), &scene, at).level,
            1
        );
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn raising_vertices_respects_cliffs_but_explicit_force_morphing_can_cross_them() {
    let (mut e, _, root) = editor();
    let (scene, interior) = unfilled_cliff_scene(&mut e);
    e.activate_terrain_mode(TerrainMode::Raise);
    e.radius = 31;
    e.smooth_heights = true;
    e.height_step = 1;
    e.auto_lat = false;
    e.height_vertices = true;
    let plan = e.raise_lower_plan(&scene, Some([46, 46])).unwrap();
    assert!(plan.edits.contains_key(&[46, 46]));
    assert!(plan.edits.keys().all(|at| interior.contains(at)));
    e.height_vertices = false;
    e.brush_modifiers(egui::Modifiers::CTRL | egui::Modifiers::SHIFT);
    let forced = e.raise_lower_plan(&scene, Some([46, 46])).unwrap();
    assert!(
        forced.edits.contains_key(&[35, 46]),
        "explicit force morphing retains its ability to edit both banks"
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn vertex_raise_at_cliff_coordinates_keeps_the_picked_adjacent_ground_vertex() {
    let (mut e, _, root) = editor();
    let (scene, _) = unfilled_cliff_scene(&mut e);
    e.activate_terrain_mode(TerrainMode::Raise);
    e.radius = 1;
    e.smooth_heights = true;
    e.height_vertices = true;
    e.height_step = 1;
    e.auto_lat = false;
    let doc = e.session.document.as_ref().unwrap();
    let at = ra2_map_scene::cliff_tools::rectangle([38, 38], [54, 54])
        .into_iter()
        .find(|&at| {
            let value = terrain_tools::value(doc, &scene, at);
            scene
                .palette
                .raw_ids
                .get(&value.tile)
                .and_then(|tile| scene.palette.groups.get(tile))
                .is_some_and(|group| {
                    group.category == ra2_map_assets::terrain_library::TerrainCategory::Cliff
                })
                && ra2_map_scene::flatten_tools::vertex_height(doc, &scene, at, false).unwrap()
                    == Some(0)
        })
        .unwrap();
    let expected = ra2_map_scene::flatten_tools::plan_with_options(
        doc,
        &scene,
        &BTreeSet::from([at]),
        1,
        true,
        ra2_map_scene::flatten_tools::Options {
            vertices: true,
            paved_roads: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!expected.edits.is_empty());
    let actual = e.raise_lower_plan(&scene, Some(at)).unwrap();
    assert_eq!(
        actual.edits, expected.edits,
        "vertex coordinates on a cliff still refer to a valid adjacent surface at {at:?}"
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn smooth_raise_cannot_walk_around_an_open_cliff_and_raise_the_excluded_brush_bank() {
    let (mut e, _, root) = editor();
    let (scene, _) = unfilled_cliff_scene(&mut e);
    let cliff = scene
        .brushes
        .iter()
        .find(|b| {
            scene.palette.groups.get(&b.key.tile_id).is_some_and(|g| {
                g.category == ra2_map_assets::terrain_library::TerrainCategory::Cliff
            })
        })
        .unwrap();
    let doc = e.session.document.as_mut().unwrap();
    for at in ra2_map_scene::cliff_tools::rectangle([30, 30], [60, 60]) {
        if !doc.contains_cell(at) {
            continue;
        }
        doc.set(
            Target::Terrain(at),
            Some(Value::Terrain(terrain_tools::clear_terrain(&scene))),
        )
        .unwrap();
    }
    for y in 43..=49 {
        doc.set(
            Target::Terrain([46, y]),
            Some(Value::Terrain(crate::document::TerrainValue {
                tile: cliff.raw,
                sub: cliff.key.sub_tile,
                level: 0,
                ice: 0,
            })),
        )
        .unwrap();
    }
    doc.commit("open cliff");
    e.activate_terrain_mode(TerrainMode::Raise);
    e.radius = 5;
    e.smooth_heights = true;
    e.height_absolute = true;
    e.height_target = 12;
    e.auto_lat = false;
    for vertices in [false, true] {
        for steep in [false, true] {
            e.height_vertices = vertices;
            e.brush_modifiers(if steep {
                egui::Modifiers::SHIFT
            } else {
                egui::Modifiers::NONE
            });
            let plan = e.raise_lower_plan(&scene, Some([45, 46])).unwrap();
            assert!(!plan.edits.is_empty());
            assert!(
                !plan.edits.contains_key(&[47, 46]),
                "slope propagation must not reintroduce the excluded bank; vertices={vertices}, steep={steep}"
            );
        }
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}
