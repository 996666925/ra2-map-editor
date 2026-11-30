use super::*;

#[test]
fn snapped_water_outlines_protect_added_cells_and_reject_missing_shores() {
    let (mut d, mut s) = setup();
    let path = [[60, 70], [70, 60], [80, 70], [70, 80]];
    let raw = cliff_tools::enclose(&path).unwrap();
    let p = shore_tools::outline(&d, &s, &path).unwrap();
    let at = *p.interior.difference(&raw).next().unwrap();
    for object in [false, true] {
        if object {
            d.add_record("Structures", at, "Neutral", "B").unwrap();
        } else {
            d.set(Target::Overlay(at), Some(Value::Overlay(0, 0)))
                .unwrap();
        }
        let before = d.snapshot().bytes().unwrap();
        assert!(shore_tools::outline(&d, &s, &path).is_err());
        assert_eq!(d.snapshot().bytes().unwrap(), before);
        d.cancel();
    }
    // Outline expansion must not hide a height mismatch.
    d.set(
        Target::Terrain(at),
        Some(Value::Terrain(TerrainValue {
            level: 5,
            ..value(&d, &s, at)
        })),
    )
    .unwrap();
    let before = d.snapshot().bytes().unwrap();
    assert!(shore_tools::outline(&d, &s, &path).is_err());
    assert_eq!(d.snapshot().bytes().unwrap(), before);
    d.cancel();
    let crosses_edge = [[80, 1], [86, 1], [86, 7], [80, 7]];
    let raw = cliff_tools::enclose(&crosses_edge).unwrap();
    let edge_plan = shore_tools::outline(&d, &s, &crosses_edge).unwrap();
    assert!(raw.iter().any(|&at| d.check_cell(at).is_err()));
    assert!(
        raw.iter()
            .filter(|&&at| d.check_cell(at).is_ok())
            .all(|at| edge_plan.interior.contains(at))
    );
    assert!(
        edge_plan
            .edits
            .keys()
            .chain(&edge_plan.interior)
            .all(|&at| d.check_cell(at).is_ok())
    );
    undoable(&mut d, &edge_plan);
    complete(&d, &s, &edge_plan);
    d.undo();
    let base = s.palette.tile_ids.unwrap().shore;
    Arc::get_mut(&mut s.palette)
        .unwrap()
        .images
        .retain(|k, _| !(base..base + 40).contains(&i32::from(k.tile_id)));
    let before = d.snapshot().bytes().unwrap();
    assert!(shore_tools::outline(&d, &s, &path).is_err());
    assert_eq!(d.snapshot().bytes().unwrap(), before);
}

#[test]
fn lake_ground_transitions_cover_four_sides_and_corners_and_repair_old_lakes() {
    let (mut d, mut s) = setup();
    let selection = cliff_tools::rectangle([60, 60], [72, 72]);
    // Reproduce an existing lake authored before ground transitions were added.
    shore_tools::plan(&d, &s, selection.clone(), Some(true))
        .unwrap()
        .apply(&mut d)
        .unwrap();
    d.commit("old lake");
    shore_ground(&mut s);
    let before = d.snapshot().bytes().unwrap();
    let p = shore_tools::plan(&d, &s, selection.clone(), None).unwrap();
    assert_eq!(
        d.snapshot().bytes().unwrap(),
        before,
        "preview mutated document"
    );
    for (at, mask) in [
        ([58, 66], 8),
        ([74, 66], 2),
        ([66, 58], 1),
        ([66, 74], 4),
        ([58, 58], 9),
        ([74, 58], 3),
        ([74, 74], 6),
        ([58, 74], 12),
    ] {
        let v = p.edits.get(&at).expect("missing outer shore transition");
        assert_eq!(
            s.palette.raw_ids[&v.tile],
            1001 + mask,
            "wrong LAT orientation at {at:?}"
        );
        assert_eq!((v.sub, v.level), (0, 4));
    }
    assert!(!p.edits.contains_key(&[55, 55]), "distant ground changed");
    undoable(&mut d, &p);
    complete(&d, &s, &p);
    assert!(
        shore_tools::plan(&d, &s, selection.clone(), None)
            .unwrap()
            .edits
            .is_empty()
    );
    let mut fresh = setup().0;
    let fresh_plan = shore_tools::plan(&fresh, &s, selection, Some(true)).unwrap();
    fresh_plan.apply(&mut fresh).unwrap();
    assert_eq!(
        fresh.snapshot().bytes().unwrap(),
        d.snapshot().bytes().unwrap()
    );
    // Expansion and refill must accept the generated transition cells as ground.
    let p = shore_tools::plan(
        &d,
        &s,
        cliff_tools::rectangle([68, 65], [80, 78]),
        Some(true),
    )
    .unwrap();
    undoable(&mut d, &p);
    complete(&d, &s, &p);
    let p = shore_tools::plan(
        &d,
        &s,
        cliff_tools::rectangle([55, 55], [85, 85]),
        Some(false),
    )
    .unwrap();
    undoable(&mut d, &p);
    assert_eq!(
        d.snapshot().bytes().unwrap(),
        setup().0.snapshot().bytes().unwrap()
    );
}

#[test]
fn shore_transitions_preserve_ice_and_protect_neighbor_objects_and_missing_art() {
    let (mut d, mut s) = setup();
    shore_ground(&mut s);
    let at = [58, 66];
    let old = TerrainValue {
        ice: 7,
        ..value(&d, &s, at)
    };
    d.set(Target::Terrain(at), Some(Value::Terrain(old)))
        .unwrap();
    d.commit("ice");
    let selection = cliff_tools::rectangle([60, 60], [72, 72]);
    let p = shore_tools::plan(&d, &s, selection.clone(), Some(true)).unwrap();
    assert_eq!(p.edits[&at].ice, 7);
    // All these obstructions lie outside the selected water rectangle.
    for object in [false, true] {
        if object {
            d.add_record("Structures", at, "Neutral", "B").unwrap();
        } else {
            d.set(Target::Overlay(at), Some(Value::Overlay(0, 0)))
                .unwrap();
        }
        let before = d.snapshot().bytes().unwrap();
        assert!(shore_tools::plan(&d, &s, selection.clone(), Some(true)).is_err());
        assert_eq!(d.snapshot().bytes().unwrap(), before);
        d.cancel();
    }
    Arc::get_mut(&mut s.palette)
        .unwrap()
        .images
        .remove(&vera20k_core::map::theater::TileKey {
            tile_id: 1009,
            sub_tile: 0,
            variant: 0,
        });
    let before = d.snapshot().bytes().unwrap();
    assert!(shore_tools::plan(&d, &s, selection, Some(true)).is_err());
    assert_eq!(d.snapshot().bytes().unwrap(), before);
}

#[test]
fn shores_merge_cut_form_islands_and_remove_obsolete_templates_atomically() {
    let (mut d, s) = setup();
    let initial = d.snapshot().bytes().unwrap();
    for (a, b, paint) in [
        ([60, 60], [72, 72], Some(true)),
        ([68, 65], [80, 78], Some(true)),
        ([70, 70], [78, 76], Some(false)),
        ([64, 64], [66, 66], Some(false)),
    ] {
        let p = shore_tools::plan(&d, &s, cliff_tools::rectangle(a, b), paint).unwrap();
        undoable(&mut d, &p);
        complete(&d, &s, &p);
        assert!(
            shore_tools::plan(&d, &s, cliff_tools::rectangle([55, 55], [85, 85]), None)
                .unwrap()
                .edits
                .is_empty()
        );
    }
    assert!(!shore_tools::wet(&s, value(&d, &s, [65, 65])));
    assert!(shore_tools::wet(&s, value(&d, &s, [62, 65])));
    let p = shore_tools::plan(
        &d,
        &s,
        cliff_tools::rectangle([55, 55], [85, 85]),
        Some(false),
    )
    .unwrap();
    undoable(&mut d, &p);
    assert_eq!(
        d.snapshot().bytes().unwrap(),
        initial,
        "full refill must remove every old shore"
    );
}

#[test]
fn shores_handle_two_cell_lakes_and_reject_thin_water_edges_and_missing_assets() {
    let (mut d, mut s) = setup();
    let p = shore_tools::plan(
        &d,
        &s,
        cliff_tools::rectangle([60, 60], [61, 61]),
        Some(true),
    )
    .unwrap();
    undoable(&mut d, &p);
    complete(&d, &s, &p);
    let before = d.snapshot().bytes().unwrap();
    assert!(shore_tools::plan(&d, &s, BTreeSet::from([[75, 75]]), Some(true)).is_err());
    assert!(
        shore_tools::plan(&d, &s, cliff_tools::rectangle([80, 1], [85, 5]), Some(true)).is_err()
    );
    let base = s.palette.tile_ids.unwrap().shore;
    Arc::get_mut(&mut s.palette)
        .unwrap()
        .images
        .retain(|k, _| !(base..base + 40).contains(&i32::from(k.tile_id)));
    assert!(
        shore_tools::plan(
            &d,
            &s,
            cliff_tools::rectangle([70, 70], [78, 78]),
            Some(true)
        )
        .is_err()
    );
    assert_eq!(d.snapshot().bytes().unwrap(), before);
}

#[test]
fn drawing_cliffs_cannot_leave_half_a_shore_template() {
    let (mut doc, scene) = setup();
    let area = cliff_tools::rectangle([60, 60], [72, 72]);
    let draft = cliff_authoring::reshape(&doc, &scene, area.clone(), 4, false).unwrap();
    let shore = scene.palette.tile_ids.unwrap().shore as u16;
    // Set a two-cell shoreline across the edge of the cliff footprint,
    // leaving its dry cell outside the set of edits.
    let shore_cells = draft
        .edits
        .iter()
        .find_map(|(&at, &v)| {
            if v.level != 4 {
                return None;
            }
            for (n, dx, dy, reverse) in [
                (3, 0, 1, false),
                (11, 1, 0, false),
                (19, 0, 1, true),
                (27, 1, 0, true),
            ] {
                let origin = if reverse {
                    at
                } else {
                    shore_tools::offset(at, -dx, -dy).unwrap()
                };
                let dry = if reverse {
                    shore_tools::offset(at, dx, dy).unwrap()
                } else {
                    origin
                };
                if !draft.edits.contains_key(&dry) {
                    return Some(
                        cliff_authoring::stamp(&doc, &scene, shore + n, origin, 4).unwrap(),
                    );
                }
            }
            None
        })
        .unwrap();
    for (at, v) in shore_cells {
        doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
            .unwrap();
    }
    let before = doc.snapshot().bytes().unwrap();
    let Err(err) = cliff_authoring::reshape(&doc, &scene, area, 4, false) else {
        panic!("a stroke must not cut an intact shore template");
    };
    assert!(err.to_string().contains("切断水岸模板"), "{err:#}");
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn shore_repair_completes_a_broken_template_without_changing_water_extent() {
    let (mut doc, scene) = setup();
    let lake = cliff_tools::rectangle([60, 60], [72, 72]);
    let original = shore_tools::plan(&doc, &scene, lake.clone(), Some(true)).unwrap();
    original.apply(&mut doc).unwrap();
    doc.commit("lake");
    let original_bytes = doc.snapshot().bytes().unwrap();

    let broken = [60, 60];
    let old = value(&doc, &scene, broken);
    assert!(shore_tools::wet(&scene, old));
    assert!(shore_tools::shore(
        &scene,
        shore_tools::id(&scene, old).unwrap()
    ));
    doc.set(
        Target::Terrain(broken),
        Some(Value::Terrain(TerrainValue {
            tile: value(&doc, &scene, [66, 66]).tile,
            sub: 0,
            ..old
        })),
    )
    .unwrap();
    doc.commit("replace corner with plain water");

    let open_water = shore_tools::plan(&doc, &scene, BTreeSet::from([[62, 62]]), None).unwrap();
    assert!(
        open_water.edits.is_empty(),
        "the brush did not reach the shore"
    );

    let stroke = cliff_tools::rectangle([58, 58], [62, 62]);
    let before = doc.snapshot().bytes().unwrap();
    let repair = shore_tools::plan(&doc, &scene, stroke.clone(), None).unwrap();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert_eq!(repair.edits.get(&broken), Some(&old));
    assert!(repair.edits.iter().all(|(&at, &v)| {
        shore_tools::wet(&scene, v) == lake.contains(&at)
            && v.level == value(&doc, &scene, at).level
    }));

    doc.set(Target::Overlay(broken), Some(Value::Overlay(0, 0)))
        .unwrap();
    assert!(shore_tools::plan(&doc, &scene, stroke, None).is_err());
    doc.cancel();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);

    undoable(&mut doc, &repair);
    complete(&doc, &scene, &repair);
    assert_eq!(doc.snapshot().bytes().unwrap(), original_bytes);
}

#[test]
fn shore_repair_varies_repeated_pieces_and_keeps_complete_stamps() {
    let (mut doc, scene) = setup();
    let base = scene.palette.tile_ids.unwrap().shore as u16;
    let lake = cliff_tools::rectangle([54, 62], [88, 72]);
    let painted = shore_tools::plan(&doc, &scene, lake, Some(true)).unwrap();
    painted.apply(&mut doc).unwrap();
    doc.commit("paint lake");
    let painted_bytes = doc.snapshot().bytes().unwrap();

    // Simulate a saved shore made by the old fitter, with one tile per shape.
    let straight: Vec<_> = painted
        .cliffs
        .iter()
        .filter(|stamp| (base..base + 3).contains(&stamp.tile))
        .collect();
    assert!(straight.len() >= 10);
    for stamp in &straight {
        for (at, v) in cliff_authoring::stamp(&doc, &scene, base, stamp.origin, stamp.base).unwrap()
        {
            doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
                .unwrap();
        }
    }
    doc.commit("repeat a single texture along the shore");

    let stroke = cliff_tools::rectangle([52, 60], [90, 74]);
    let repaired = shore_tools::plan(&doc, &scene, stroke.clone(), None).unwrap();
    let repaired_styles: BTreeSet<_> = repaired
        .cliffs
        .iter()
        .filter_map(|stamp| (base..base + 3).contains(&stamp.tile).then_some(stamp.tile))
        .collect();
    assert!(repaired_styles.len() > 1);
    assert!(!repaired.edits.is_empty());
    for (&at, &next) in &repaired.edits {
        let old = value(&doc, &scene, at);
        assert_eq!(
            next,
            TerrainValue {
                tile: next.tile,
                ..old
            }
        );
        assert_eq!(
            shore_tools::wet(&scene, next),
            shore_tools::wet(&scene, old)
        );
    }
    undoable(&mut doc, &repaired);
    complete(&doc, &scene, &repaired);
    assert_eq!(doc.snapshot().bytes().unwrap(), painted_bytes);
    let second = shore_tools::plan(&doc, &scene, stroke, None).unwrap();
    assert!(second.edits.is_empty());
}

#[test]
fn shore_repair_snaps_a_brushed_staircase_without_moving_water_outside_the_stroke() {
    let (mut doc, scene) = setup();
    let water = scene.palette.tile_ids.unwrap().water_base as u16 + 8;
    for at in cliff_tools::rectangle([48, 48], [96, 96]) {
        if at[0] >= at[1] {
            doc.set(
                Target::Terrain(at),
                Some(Value::Terrain(TerrainValue {
                    tile: scene.catalog.raw_tiles[&water],
                    sub: 0,
                    ..value(&doc, &scene, at)
                })),
            )
            .unwrap();
        }
    }
    doc.commit("raw one-cell staircase");

    let mut stroke = BTreeSet::new();
    for center in 63..=78 {
        stroke.extend(cliff_tools::rectangle([center - 3; 2], [center + 3; 2]));
    }
    let plan = shore_tools::plan(&doc, &scene, stroke.clone(), None).unwrap();
    let adjusted: Vec<_> = plan
        .edits
        .iter()
        .filter(|(at, new)| {
            shore_tools::wet(&scene, **new) != shore_tools::wet(&scene, value(&doc, &scene, **at))
        })
        .collect();
    assert!(
        !adjusted.is_empty(),
        "the one-cell staircase needs to be reshaped"
    );
    assert!(adjusted.iter().all(|(at, _)| stroke.contains(*at)));
    assert!(
        plan.cliffs
            .iter()
            .any(|stamp| shore_tools::shore(&scene, stamp.tile))
    );
    undoable(&mut doc, &plan);
    complete(&doc, &scene, &plan);
}

#[test]
fn shore_repair_retries_snaps_that_would_reach_a_higher_terrace() {
    let (mut doc, scene) = setup();
    let water = scene.palette.tile_ids.unwrap().water_base as u16 + 8;
    for at in cliff_tools::rectangle([48, 48], [96, 96]) {
        if at[0] >= at[1] {
            doc.set(
                Target::Terrain(at),
                Some(Value::Terrain(TerrainValue {
                    tile: scene.catalog.raw_tiles[&water],
                    sub: 0,
                    ..value(&doc, &scene, at)
                })),
            )
            .unwrap();
        }
    }
    for x in 60..=81 {
        let at = [x, x + 2];
        doc.set(
            Target::Terrain(at),
            Some(Value::Terrain(TerrainValue {
                level: 5,
                ..value(&doc, &scene, at)
            })),
        )
        .unwrap();
    }
    doc.commit("one-cell staircase beside higher ground");
    let mut stroke = BTreeSet::new();
    for center in 63..=78 {
        stroke.extend(cliff_tools::rectangle([center - 3; 2], [center + 3; 2]));
    }
    let repair = shore_tools::plan(&doc, &scene, stroke, None).unwrap();
    assert!(
        repair
            .cliffs
            .iter()
            .any(|stamp| shore_tools::shore(&scene, stamp.tile))
    );
    for (&at, &next) in &repair.edits {
        assert_eq!(next.level, value(&doc, &scene, at).level);
    }
    undoable(&mut doc, &repair);
    complete(&doc, &scene, &repair);
}
