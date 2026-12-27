use super::*;

#[test]
fn automatic_terrain_protects_entire_foundations_and_overlays() {
    let (mut d, mut s) = setup();
    Arc::make_mut(&mut s.catalog).art =
        Arc::new(vera20k_core::rules::art_data::ArtRegistry::from_ini(
            &vera20k_core::rules::ini_parser::IniFile::from_str("[B]\nFoundation=3x2\n"),
        ));
    d.add_record("Structures", [60, 60], "Neutral", "B")
        .unwrap();
    d.commit("building");
    let before = d.snapshot().bytes().unwrap();
    assert!(
        shore_tools::plan(
            &d,
            &s,
            cliff_tools::rectangle([62, 61], [66, 66]),
            Some(true)
        )
        .is_err()
    );
    assert!(road_tools::plan(&d, &s, [62, 61], [75, 61], false).is_err());
    assert_eq!(d.snapshot().bytes().unwrap(), before);
    d.set(Target::Overlay([75, 75]), Some(Value::Overlay(0, 0)))
        .unwrap();
    d.commit("overlay");
    assert!(
        shore_tools::plan(
            &d,
            &s,
            cliff_tools::rectangle([74, 74], [80, 80]),
            Some(true)
        )
        .is_err()
    );
    assert!(road_tools::plan(&d, &s, [70, 75], [80, 75], false).is_err());
}

#[test]
fn cliff_authoring_draws_directly_on_water() {
    let (mut doc, scene) = setup();
    let ids = scene.palette.tile_ids.unwrap();
    let raw_water = scene.catalog.raw_tiles[&(ids.water_base as u16)];
    let raw_clear = scene.catalog.raw_tiles[&(ids.clear as u16)];
    // Paint complete 2×2 water templates, including nonzero subtiles.
    for at @ [x, y] in cliff_tools::rectangle([50, 50], [81, 81]) {
        let v = TerrainValue {
            tile: raw_water,
            sub: ((y % 2) * 2 + x % 2) as u8,
            level: 4,
            ice: 0,
        };
        doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
            .unwrap();
    }
    doc.commit("lake");
    let before = doc.snapshot().bytes().unwrap();
    let lake_cell = [51, 51];
    let loop_path = [[60, 60], [60, 72], [72, 72], [72, 60], [60, 60]];
    let selection = cliff_tools::enclose(&loop_path).unwrap();
    let plans = [
        (
            cliff_authoring::polyline(&doc, &scene, &[[60, 62], [72, 62]], 4, false),
            None,
        ),
        (
            cliff_authoring::polyline(&doc, &scene, &[[60, 62], [72, 62]], 4, true),
            None,
        ),
        (
            cliff_authoring::polyline(&doc, &scene, &loop_path, 4, true),
            Some([66, 66]),
        ),
        (
            cliff_authoring::reshape(&doc, &scene, selection.clone(), 4, false),
            Some([66, 66]),
        ),
        (
            cliff_tools::plan(&doc, &scene, selection.clone(), 4),
            Some([66, 66]),
        ),
    ];
    for (plan, summit) in plans {
        let plan = plan.unwrap();
        if summit.is_some() {
            assert!(plan.cliffs.iter().any(|s| {
                coastal_cliffs::piece(&scene, s.tile).is_some_and(|(_, water)| water)
            }));
        }
        assert!(!plan.edits.contains_key(&lake_cell));
        let mut drawn = doc.fork();
        undoable(&mut drawn, &plan);
        complete(&drawn, &scene, &plan);
        assert_eq!(
            value(&drawn, &scene, lake_cell),
            value(&doc, &scene, lake_cell)
        );
        if let Some(at) = summit {
            let v = value(&drawn, &scene, at);
            assert_eq!((v.tile, v.level), (raw_clear, 8));
        }
    }
    assert_eq!(doc.snapshot().bytes().unwrap(), before);

    doc.set(Target::Overlay([66, 66]), Some(Value::Overlay(0, 0)))
        .unwrap();
    let before = doc.snapshot().bytes().unwrap();
    let Err(err) = cliff_authoring::reshape(&doc, &scene, selection, 4, false) else {
        panic!("covered water cell must block the cliff stroke");
    };
    assert!(err.to_string().contains("覆盖物占用"), "{err:#}");
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn ramp_entrances_replace_water_under_their_footprint() {
    let (mut doc, scene) = setup();
    let ids = scene.palette.tile_ids.unwrap();
    let raw_water = scene.catalog.raw_tiles[&(ids.water_base as u16)];
    for at @ [x, y] in cliff_tools::rectangle([50, 50], [85, 85]) {
        doc.set(
            Target::Terrain(at),
            Some(Value::Terrain(TerrainValue {
                tile: raw_water,
                sub: ((y % 2) * 2 + x % 2) as u8,
                level: 4,
                ice: 0,
            })),
        )
        .unwrap();
    }
    let island = cliff_authoring::reshape(
        &doc,
        &scene,
        cliff_tools::rectangle([59, 59], [76, 76]),
        4,
        false,
    )
    .unwrap();
    island.apply(&mut doc).unwrap();
    doc.commit("cliff island");
    let before = doc.snapshot().bytes().unwrap();
    let ramp_base = ids.ramp_base as u16;
    for (start, end, corner_slope) in [
        ([68, 76], [72, 76], None),
        ([76, 68], [76, 72], None),
        ([68, 59], [72, 59], None),
        ([59, 68], [59, 72], None),
        ([59, 59], [61, 59], Some(5)),
        ([76, 59], [74, 59], Some(6)),
        ([59, 76], [61, 76], Some(8)),
        ([76, 76], [74, 76], Some(7)),
    ] {
        let plan = cliff_authoring::ramp(&doc, &scene, start, end, 4)
            .unwrap_or_else(|e| panic!("{start:?} -> {end:?}: {e:#}"));
        if let Some(slope) = corner_slope {
            assert_eq!(
                plan.edits[&start].tile,
                scene.catalog.raw_tiles[&(ramp_base + slope - 1)]
            );
        }
        let shores: Vec<_> = plan
            .cliffs
            .iter()
            .filter(|s| shore_tools::shore(&scene, s.tile))
            .collect();
        assert!(!shores.is_empty(), "missing shore at {start:?}");
        assert!(
            shores.iter().any(|s| {
                let t = &scene.palette.templates[&(s.tile, 0)];
                (t.width, t.height) == (2, 2)
            }),
            "shore needs a corner piece at {start:?}"
        );
        let submerged = plan
            .edits
            .iter()
            .find_map(|(&at, next)| {
                (shore_tools::flat_water(&scene, value(&doc, &scene, at))
                    && !shore_tools::wet(&scene, *next))
                .then_some(at)
            })
            .expect("the ramp must cover some water");
        let mut changed = doc.fork();
        undoable(&mut changed, &plan);
        complete(&changed, &scene, &plan);
        assert_eq!(
            value(&changed, &scene, [54, 54]),
            value(&doc, &scene, [54, 54])
        );

        if start == [68, 76] {
            let ramp_ends = ids.slope_set_pieces as u16;
            let cap = plan.cliffs.iter().find(|s| s.tile == ramp_ends).unwrap();
            assert!(
                plan.edits.keys().all(|at| at[1] <= cap.origin[1] + 7),
                "do not extend the front to smooth its shoulders"
            );
            let is_floor = |at, next| {
                shore_tools::flat_water(&scene, value(&doc, &scene, at))
                    && shore_tools::ground(&scene, next)
            };
            assert!(plan.edits.iter().any(|(&at, &v)| is_floor(at, v)));
            assert!(
                shores.iter().all(|s| {
                    let t = &scene.palette.templates[&(s.tile, 0)];
                    t.width <= 2 && t.height <= 2
                }),
                "do not insert a diagonal notch between the side and front"
            );
            for (end, side) in [(ramp_ends, 0), (ramp_ends + 1, 2)] {
                let cap = plan.cliffs.iter().find(|s| s.tile == end).unwrap();
                for dy in [3, 4, 5, 6] {
                    let shoulder = [cap.origin[0] + side, cap.origin[1] + dy];
                    let v = plan.edits[&shoulder];
                    let tile = shore_tools::id(&scene, v).unwrap();
                    assert!(shore_tools::shore(&scene, tile) && !shore_tools::wet(&scene, v));
                }
                assert!(shores.iter().any(|s| {
                    s.origin[1] == cap.origin[1] + 6
                        && s.tile == ids.shore as u16 + if side == 0 { 30 } else { 6 }
                }));
            }
            assert!(
                cliff_authoring::ramp(&changed, &scene, start, start, 4)
                    .unwrap()
                    .edits
                    .is_empty()
            );
            // Simulate a saved ramp authored before the shoreline pass existed.
            let mut legacy = doc.fork();
            for (&at, &v) in &plan.edits {
                if !shore_tools::id(&scene, v).is_some_and(|tile| shore_tools::shore(&scene, tile))
                    && !is_floor(at, v)
                {
                    legacy
                        .set(Target::Terrain(at), Some(Value::Terrain(v)))
                        .unwrap();
                }
            }
            legacy.commit("legacy ramp");
            let repaired = cliff_authoring::ramp(&legacy, &scene, start, start, 4).unwrap();
            assert_eq!(
                repaired
                    .cliffs
                    .iter()
                    .filter(|s| shore_tools::shore(&scene, s.tile))
                    .count(),
                shores.len()
            );
            repaired.apply(&mut legacy).unwrap();
            assert_eq!(
                legacy.snapshot().bytes().unwrap(),
                changed.snapshot().bytes().unwrap()
            );

            let (source, _) = ra2_map_document::source::SourceMap::parse(
                "shore-ramp.map".into(),
                "test".into(),
                changed.snapshot().bytes().unwrap(),
            )
            .unwrap();
            let mut reopened = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
            let widened = cliff_authoring::ramp(&reopened, &scene, [69, 76], [75, 76], 4).unwrap();
            undoable(&mut reopened, &widened);
            complete(&reopened, &scene, &widened);
            assert!(
                cliff_authoring::ramp(&reopened, &scene, start, start, 4)
                    .unwrap()
                    .edits
                    .is_empty()
            );

            // A protected cell just beyond the compact coast only blocks
            // the extension. Removing it makes the compact entrance upgradable.
            let protected = [cap.origin[0], cap.origin[1] + 7];
            assert!(plan.edits.contains_key(&protected));
            let mut tight = doc.fork();
            tight
                .set(Target::Overlay(protected), Some(Value::Overlay(0, 0)))
                .unwrap();
            let compact = cliff_authoring::ramp(&tight, &scene, start, end, 4).unwrap();
            assert!(!compact.edits.contains_key(&protected));
            assert!(compact.edits.iter().all(|(&at, &v)| !is_floor(at, v)));
            compact.apply(&mut tight).unwrap();
            let (id, frame) = doc.overlay(protected);
            tight
                .set(Target::Overlay(protected), Some(Value::Overlay(id, frame)))
                .unwrap();
            let upgrade = cliff_authoring::ramp(&tight, &scene, start, start, 4).unwrap();
            upgrade.apply(&mut tight).unwrap();
            complete(&tight, &scene, &plan);
        }

        let mut blocked = doc.fork();
        blocked
            .set(Target::Overlay(submerged), Some(Value::Overlay(0, 0)))
            .unwrap();
        let blocked_before = blocked.snapshot().bytes().unwrap();
        if let Ok(alternative) = cliff_authoring::ramp(&blocked, &scene, start, end, 4) {
            assert!(!alternative.edits.contains_key(&submerged));
        }
        assert_eq!(blocked.snapshot().bytes().unwrap(), blocked_before);
    }
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn water_cliffs_fall_back_when_coastal_art_is_missing() {
    let (mut doc, mut scene) = setup();
    let water = shore_tools::plan(
        &doc,
        &scene,
        cliff_tools::rectangle([48, 48], [84, 84]),
        Some(true),
    )
    .unwrap();
    water.apply(&mut doc).unwrap();
    doc.commit("lake");
    let base = scene.palette.tile_ids.unwrap().cliffs.water_cliffs.unwrap();
    Arc::get_mut(&mut scene.palette)
        .unwrap()
        .images
        .retain(|key, _| !(base..base + 22).contains(&key.tile_id));
    let plan = cliff_authoring::reshape(
        &doc,
        &scene,
        cliff_tools::rectangle([60, 62], [72, 70]),
        4,
        false,
    )
    .unwrap();
    assert!(!plan.cliffs.is_empty());
    assert!(
        plan.cliffs
            .iter()
            .all(|s| { coastal_cliffs::piece(&scene, s.tile).is_some_and(|(_, water)| !water) })
    );
    undoable(&mut doc, &plan);
    complete(&doc, &scene, &plan);
}

#[test]
#[ignore = "requires stock YR assets in RA2_DIR"]
fn retail_water_cliffs_survive_map_reload_extension_and_ramps() {
    let root = std::env::var_os("RA2_DIR").expect("RA2_DIR required");
    let mut install = ra2_map_assets::assets::Install::open(std::path::Path::new(&root)).unwrap();
    for theater in ["TEMPERATE", "SNOW", "URBAN", "DESERT", "NEWURBAN"] {
        let scene = load_scene_bytes(
            &mut install,
            "retail-water-cliffs.map",
            "test".into(),
            NewMapOptions {
                theater: theater.into(),
                ..Default::default()
            }
            .bytes()
            .unwrap(),
            Instant::now(),
        )
        .unwrap();
        let ids = scene.palette.tile_ids.unwrap();
        let mut doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
        let water = shore_tools::plan(
            &doc,
            &scene,
            cliff_tools::rectangle([48, 48], [84, 84]),
            Some(true),
        )
        .unwrap_or_else(|e| panic!("{theater}: could not draw lake: {e:#}"));
        water.apply(&mut doc).unwrap();
        doc.commit("lake");
        let land = cliff_tools::rectangle([59, 59], [70, 70]);
        let plan = cliff_authoring::reshape(&doc, &scene, land, 0, false)
            .unwrap_or_else(|e| panic!("{theater}: could not draw island: {e:#}"));
        assert!(
            plan.cliffs
                .iter()
                .any(|s| { coastal_cliffs::piece(&scene, s.tile).is_some_and(|(_, water)| water) })
                || !(0..22).any(|i| coastal_cliffs::supports(&scene, i)),
            "{theater}"
        );
        undoable(&mut doc, &plan);
        let reloaded = load_scene_bytes(
            &mut install,
            "retail-water-cliffs-edited.map",
            "test".into(),
            doc.snapshot().bytes().unwrap(),
            Instant::now(),
        )
        .unwrap();
        let mut reopened = MapDocument::new(reloaded.source.edit_base.as_ref().unwrap().clone());
        complete(&reopened, &reloaded, &plan);
        assert!(shore_tools::wet(
            &reloaded,
            value(&reopened, &reloaded, [54, 54])
        ));
        let extended = cliff_authoring::reshape(
            &reopened,
            &reloaded,
            cliff_tools::rectangle([68, 59], [75, 70]),
            0,
            false,
        )
        .unwrap_or_else(|e| panic!("{theater}: could not extend reopened island: {e:#}"));
        undoable(&mut reopened, &extended);
        complete(&reopened, &reloaded, &extended);
        for at in [[64, 64], [73, 64]] {
            let v = value(&reopened, &reloaded, at);
            assert_eq!(
                (shore_tools::id(&reloaded, v), v.level),
                (Some(ids.clear as u16), 4)
            );
        }
        for (start, end) in [([64, 70], [66, 70]), ([75, 70], [75, 70])] {
            let entrance = cliff_authoring::ramp(&reopened, &reloaded, start, end, 0)
                .unwrap_or_else(|e| panic!("{theater} {start:?} -> {end:?}: {e:#}"));
            assert!(
                entrance.edits.keys().any(|&at| {
                    shore_tools::flat_water(&reloaded, value(&reopened, &reloaded, at))
                }),
                "{theater} {start:?}"
            );
            assert!(
                entrance
                    .cliffs
                    .iter()
                    .any(|s| shore_tools::shore(&reloaded, s.tile)),
                "{theater} {start:?}"
            );
            let mut edited = reopened.fork();
            undoable(&mut edited, &entrance);
            complete(&edited, &reloaded, &entrance);
            if theater == "TEMPERATE" && start == [64, 70] {
                let saved = edited.snapshot().bytes().unwrap();
                let (source, _) = ra2_map_document::source::SourceMap::parse(
                    "retail-tapered-ramp.map".into(),
                    "test".into(),
                    saved,
                )
                .unwrap();
                let saved = MapDocument::new(source.edit_base.unwrap());
                assert!(
                    entrance.edits.keys().any(|&at| {
                        shore_tools::id(&reloaded, value(&saved, &reloaded, at)).is_some_and(|t| {
                            i32::from(t) != ids.green && ids.is_green_lat(i32::from(t))
                        })
                    }),
                    "save grass-to-sand transitional pieces, not merely the base sand"
                );
                assert!(
                    cliff_authoring::ramp(&saved, &reloaded, start, start, 0)
                        .unwrap()
                        .edits
                        .is_empty()
                );
            }
        }
    }
}

#[test]
fn coastal_cliffs_switch_both_ways_and_are_recognized_by_height_tools() {
    let (mut d, s) = setup();
    let ids = s.palette.tile_ids.unwrap();
    let tile = ids.cliffs.cliff_set.unwrap() + 7;
    for (at, v) in cliff_authoring::stamp(&d, &s, tile, [60, 60], 4).unwrap() {
        d.set(Target::Terrain(at), Some(Value::Terrain(v))).unwrap();
    }
    let water = ids.water_base + 8;
    d.set(
        Target::Terrain([60, 62]),
        Some(Value::Terrain(TerrainValue {
            tile: s.catalog.raw_tiles[&(water as u16)],
            sub: 0,
            ..value(&d, &s, [60, 62])
        })),
    )
    .unwrap();
    d.commit("coast fixture");
    let selected = BTreeSet::from([[60, 60]]);
    let p = coastal_cliffs::plan(&d, &s, selected.clone()).unwrap();
    assert!(
        p.cliffs
            .iter()
            .all(|c| c.tile == ids.cliffs.water_cliffs.unwrap() + 7)
    );
    undoable(&mut d, &p);
    complete(&d, &s, &p);
    assert_eq!(cliff_authoring::infer_base(&d, &s, [60, 60]), 4);
    let clear = cliff_authoring::clear(&s, value(&d, &s, [60, 62]), 4).unwrap();
    d.set(Target::Terrain([60, 62]), Some(Value::Terrain(clear)))
        .unwrap();
    d.commit("fill around cliff");
    let p = coastal_cliffs::plan(&d, &s, selected).unwrap();
    assert!(p.cliffs.iter().all(|c| c.tile == tile));
    undoable(&mut d, &p);
}

#[test]
fn clipped_coastal_cliff_switches_material_and_still_checks_visible_subtiles() {
    let (mut doc, scene) = setup();
    let ids = scene.palette.tile_ids.unwrap();
    // This corner crosses the right Size edge, with its visible toe
    // adjacent to the water on the inside of that edge.
    let tile = ids.cliffs.cliff_set.unwrap() + 8;
    let origin = [89, 10];
    let cells = cliff_authoring::stamp_clipped(&doc, &scene, tile, origin, 4).unwrap();
    assert!(cells.len() >= 2);
    assert!(cliff_authoring::stamp(&doc, &scene, tile, origin, 4).is_err());
    for (&at, &v) in &cells {
        doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
            .unwrap();
    }
    let water = [89, 12];
    assert!(!cells.contains_key(&water));
    let land = value(&doc, &scene, water);
    doc.set(
        Target::Terrain(water),
        Some(Value::Terrain(TerrainValue {
            tile: scene.catalog.raw_tiles[&((ids.water_base + 8) as u16)],
            ..land
        })),
    )
    .unwrap();
    doc.commit("edge coast");
    let selected = BTreeSet::from([origin]);
    let wet = coastal_cliffs::plan(&doc, &scene, selected.clone()).unwrap();
    assert!(
        wet.cliffs
            .iter()
            .any(|s| coastal_cliffs::piece(&scene, s.tile).unwrap().1)
    );
    assert!(wet.edits.keys().all(|at| cells.contains_key(at)));
    undoable(&mut doc, &wet);
    doc.set(Target::Terrain(water), Some(Value::Terrain(land)))
        .unwrap();
    doc.commit("drain edge coast");
    let dry = coastal_cliffs::plan(&doc, &scene, selected.clone()).unwrap();
    assert!(!dry.edits.is_empty());
    assert!(
        dry.cliffs
            .iter()
            .all(|s| !coastal_cliffs::piece(&scene, s.tile).unwrap().1)
    );
    undoable(&mut doc, &dry);
    let other = *cells.keys().find(|&&at| at != origin).unwrap();
    let clear = cliff_authoring::clear(&scene, value(&doc, &scene, other), 4).unwrap();
    doc.set(Target::Terrain(other), Some(Value::Terrain(clear)))
        .unwrap();
    assert!(coastal_cliffs::plan(&doc, &scene, selected).is_err());
}

#[test]
fn repair_joins_raw_water_and_water_strokes_update_adjacent_cliff_templates() {
    let (mut d, s) = setup();
    let ids = s.palette.tile_ids.unwrap();
    let water = ids.water_base + 8;
    for at in cliff_tools::rectangle([60, 60], [72, 72]) {
        d.set(
            Target::Terrain(at),
            Some(Value::Terrain(TerrainValue {
                tile: s.catalog.raw_tiles[&(water as u16)],
                sub: 0,
                ..value(&d, &s, at)
            })),
        )
        .unwrap();
    }
    d.commit("raw water");
    let p = shore_tools::plan(&d, &s, cliff_tools::rectangle([58, 58], [74, 74]), None).unwrap();
    assert!(!p.edits.is_empty());
    undoable(&mut d, &p);
    complete(&d, &s, &p);
    let (mut d, s) = setup();
    let ids = s.palette.tile_ids.unwrap();
    for x in 55..=85 {
        for (at, v) in
            cliff_authoring::stamp(&d, &s, ids.cliffs.cliff_set.unwrap() + 7, [x, 60], 4).unwrap()
        {
            d.set(Target::Terrain(at), Some(Value::Terrain(v))).unwrap();
        }
    }
    d.commit("cliff line");
    let p = shore_tools::plan(
        &d,
        &s,
        cliff_tools::rectangle([60, 62], [80, 76]),
        Some(true),
    )
    .unwrap();
    assert!(
        p.cliffs
            .iter()
            .any(|c| c.tile == ids.cliffs.water_cliffs.unwrap() + 7)
    );
    undoable(&mut d, &p);
    complete(&d, &s, &p);
    let p = shore_tools::plan(
        &d,
        &s,
        cliff_tools::rectangle([58, 62], [82, 78]),
        Some(false),
    )
    .unwrap();
    assert!(
        p.cliffs
            .iter()
            .any(|c| c.tile == ids.cliffs.cliff_set.unwrap() + 7)
    );
    undoable(&mut d, &p);
}

#[test]
fn raised_bridge_art_depends_on_the_pier_not_the_middle_of_the_span() {
    use crate::bridge_tools::{BridgeKind, plan};

    let (doc, mut scene) = setup();
    let ids = scene.palette.tile_ids.unwrap();
    let water = scene.catalog.raw_tiles[&((ids.water_base + 8) as u16)];
    for axis in 0..2 {
        let rotate = |[x, y]: [u16; 2]| if axis == 0 { [x, y] } else { [y, x] };
        let mut d = doc.fork();
        for (lo, hi) in [([60, 60], [79, 74]), ([94, 60], [108, 74])] {
            cliff_tools::plan(
                &d,
                &scene,
                cliff_tools::rectangle(rotate(lo), rotate(hi)),
                4,
            )
            .unwrap()
            .apply(&mut d)
            .unwrap();
            d.commit("bank");
        }
        let (a, b) = (rotate([77, 67]), rotate([98, 67]));
        for (kind, family) in [
            (BridgeKind::HighWood, ids.cliffs.wood_bridge_set.unwrap()),
            (BridgeKind::HighConcrete, ids.cliffs.bridge_set.unwrap()),
        ] {
            let mut d = d.fork();
            let dry = family + if axis == 0 { 0 } else { 3 };
            let initial = plan(&d, &scene, a, b, kind).unwrap();
            assert_eq!(initial.cliffs[0].tile, dry);
            let foot = rotate([initial.cliffs[0].origin[axis] + 2, 67]);
            let mut legacy = d.fork();
            initial.apply(&mut legacy).unwrap();
            legacy.commit("old dry bridgehead");
            let mut adjacent = foot;
            adjacent[axis] += 1;
            legacy
                .set(
                    Target::Terrain(adjacent),
                    Some(Value::Terrain(TerrainValue {
                        tile: water,
                        sub: 0,
                        ..value(&legacy, &scene, adjacent)
                    })),
                )
                .unwrap();
            legacy.commit("water beside old pier");
            assert_eq!(
                plan(&legacy, &scene, a, b, kind).unwrap().cliffs[0].tile,
                dry + 1
            );

            for (at, expected) in [(rotate([87, 67]), dry), (foot, dry + 1)] {
                let old = value(&d, &scene, at);
                assert!(shore_tools::ground(&scene, old));
                d.set(
                    Target::Terrain(at),
                    Some(Value::Terrain(TerrainValue {
                        tile: water,
                        sub: 0,
                        ..old
                    })),
                )
                .unwrap();
                d.commit("water");
                let p = plan(&d, &scene, b, a, kind).unwrap();
                assert_eq!(p.cliffs[0].tile, expected, "{kind:?} axis {axis}");
                assert_eq!(p.cliffs[1].tile, dry + 2);
            }
            let mut saved = d.fork();
            plan(&d, &scene, a, b, kind)
                .unwrap()
                .apply(&mut saved)
                .unwrap();
            saved.commit("bridge");
            assert_eq!(
                plan(&saved, &scene, a, b, kind).unwrap().cliffs[0].tile,
                dry + 1
            );

            // A theater without the matching water art must remain usable.
            let missing = Arc::get_mut(&mut scene.palette)
                .unwrap()
                .templates
                .remove(&(dry + 1, 0))
                .unwrap();
            assert_eq!(plan(&d, &scene, a, b, kind).unwrap().cliffs[0].tile, dry);
            Arc::get_mut(&mut scene.palette)
                .unwrap()
                .templates
                .insert((dry + 1, 0), missing);
        }
    }
}

#[test]
fn raised_bridges_replace_complete_water_cliffs_at_coastal_landings() {
    let (mut d, s) = setup();
    let ids = s.palette.tile_ids.unwrap();
    let mut banks = Vec::new();
    for (a, b) in [([60, 60], [79, 74]), ([94, 60], [108, 74])] {
        let p = cliff_tools::plan(&d, &s, cliff_tools::rectangle(a, b), 4).unwrap();
        banks.extend(
            p.cliffs
                .iter()
                .filter(|c| c.tile < ids.cliffs.cliff_set.unwrap() + 22)
                .map(|c| c.origin),
        );
        p.apply(&mut d).unwrap();
        d.commit("bank");
    }
    let water = s.catalog.raw_tiles[&((ids.water_base + 8) as u16)];
    for at in cliff_tools::rectangle([80, 60], [93, 74]) {
        let old = value(&d, &s, at);
        if old.level == 4 && shore_tools::ground(&s, old) {
            d.set(
                Target::Terrain(at),
                Some(Value::Terrain(TerrainValue {
                    tile: water,
                    sub: 0,
                    ..old
                })),
            )
            .unwrap();
        }
    }
    d.commit("channel");
    let coast = coastal_cliffs::plan(&d, &s, banks.into_iter().collect()).unwrap();
    assert!(!coast.edits.is_empty());
    coast.apply(&mut d).unwrap();
    d.commit("water cliffs");
    let p = crate::bridge_tools::plan(
        &d,
        &s,
        [80, 67],
        [94, 67],
        crate::bridge_tools::BridgeKind::HighConcrete,
    )
    .unwrap();
    assert_eq!(p.cliffs[0].tile, ids.cliffs.bridge_set.unwrap() + 1);
    undoable(&mut d, &p);
    complete(&d, &s, &p);
}

#[test]
fn wide_coastal_cliff_splits_when_only_one_half_touches_water() {
    let (doc, scene) = setup();
    let ids = scene.palette.tile_ids.unwrap();
    let land = ids.cliffs.cliff_set.unwrap();
    let water = ids.cliffs.water_cliffs.unwrap();
    let raw_water = scene.catalog.raw_tiles[&((ids.water_base + 8) as u16)];
    for initial in [land + 4, water + 4] {
        let mut doc = doc.fork();
        for (at, v) in cliff_authoring::stamp(&doc, &scene, initial, [60, 60], 4).unwrap() {
            doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
                .unwrap();
        }
        let at = [60, 62];
        doc.set(
            Target::Terrain(at),
            Some(Value::Terrain(TerrainValue {
                tile: raw_water,
                ..value(&doc, &scene, at)
            })),
        )
        .unwrap();
        doc.commit("mixed shoreline");
        let p = coastal_cliffs::plan(&doc, &scene, BTreeSet::from([[61, 60]])).unwrap();
        assert_eq!(
            p.cliffs
                .iter()
                .map(|s| (s.origin, s.tile))
                .collect::<Vec<_>>(),
            vec![([60, 60], water + 7), ([61, 60], land + 7)]
        );
        undoable(&mut doc, &p);
        complete(&doc, &scene, &p);
        assert_eq!(value(&doc, &scene, at).tile, raw_water);
    }
}
