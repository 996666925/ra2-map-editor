use super::*;

#[test]
fn low_bridge_accepts_non_morphable_dry_lats_but_rejects_impassable_banks() {
    use ra2_map_assets::catalog::{TerrainSubtile, TerrainTemplate};
    for axis in 0..2 {
        let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
        let (mut doc, mut scene) = setup();
        crate::shore_tools::plan(
            &doc,
            &scene,
            cliff_tools::rectangle(rotate([70, 55]), rotate([82, 80])),
            Some(true),
        )
        .unwrap()
        .apply(&mut doc)
        .unwrap();
        // A separate, non-morphable LAT outside the hardcoded terrain families.
        let id = 5000;
        std::sync::Arc::get_mut(&mut scene.palette)
            .unwrap()
            .raw_ids
            .insert(5000, id);
        std::sync::Arc::make_mut(&mut scene.catalog)
            .raw_tiles
            .insert(id, 5000);
        for at in cliff_tools::rectangle(rotate([63, 66]), rotate([90, 68])) {
            let old = value(&doc, &scene, at);
            if !crate::shore_tools::wet(&scene, old) {
                doc.set(
                    Target::Terrain(at),
                    Some(Value::Terrain(ra2_map_document::document::TerrainValue {
                        tile: 5000,
                        sub: 0,
                        ..old
                    })),
                )
                .unwrap();
            }
        }
        doc.commit("LAT river banks");
        let before = doc.snapshot().bytes().unwrap();
        for (terrain, slope, accepted) in [
            (14, 0, true),  // Rough: retail LAT Icy and Grey/Clear.
            (13, 0, true),  // Clear.
            (11, 0, true),  // Pavement.
            (1, 0, true),   // Ice.
            (7, 0, false),  // Rock.
            (9, 0, false),  // Water.
            (10, 0, false), // Wet shore.
            (14, 1, false), // Ramp.
        ] {
            std::sync::Arc::get_mut(&mut scene.palette)
                .unwrap()
                .templates
                .insert(
                    (id, 0),
                    TerrainTemplate {
                        width: 1,
                        height: 1,
                        cells: vec![Some(TerrainSubtile {
                            height: 0,
                            slope,
                            terrain,
                        })],
                    },
                );
            for kind in [BridgeKind::LowWood, BridgeKind::LowConcrete] {
                let a = rotate([69, 67]);
                let b = rotate([83, 67]);
                let result = plan(&doc, &scene, a, b, kind);
                assert_eq!(
                    result.is_ok(),
                    accepted,
                    "terrain={terrain}, slope={slope}: {:?}",
                    result.as_ref().err()
                );
                if let Ok(p) = result {
                    assert!(p.edits.is_empty());
                    assert_eq!(p.overlays, plan(&doc, &scene, b, a, kind).unwrap().overlays);
                    p.apply(&mut doc).unwrap();
                    doc.commit("bridge on LAT banks");
                    doc.undo();
                }
            }
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
        }
    }
}

#[test]
fn repair_huts_search_past_the_first_few_cells_of_a_flat_bank() {
    for along_x in [true, false] {
        let rotate = |[x, y]: Cell| if along_x { [x, y] } else { [y, x] };
        let (mut doc, scene) = setup();
        let (a, b) = (rotate([60, 60]), rotate([72, 60]));
        let axis = usize::from(!along_x);
        let transverse = 1 - axis;
        let bridge = plan(&doc, &scene, a, b, BridgeKind::LowWood).unwrap();
        let deck_start = bridge.overlays.keys().map(|at| at[axis]).min().unwrap();
        let deck_end = bridge.overlays.keys().map(|at| at[axis]).max().unwrap();
        let approaches = [(deck_start - 1, -1i32), (deck_end + 1, 1i32)];

        // The previous search only tried the landing's edge and a few cells
        // behind it. Make those roots and their nearby foundations unsuitable,
        // while leaving the surrounding broad, level bank available.
        for (approach, outward) in approaches {
            for (distance, offset) in [
                (0, -3),
                (0, -2),
                (0, 2),
                (0, 3),
                (1, -2),
                (1, -1),
                (1, 0),
                (1, 1),
                (1, 2),
                (2, -2),
                (2, -1),
                (2, 0),
                (2, 1),
                (2, 2),
                (3, -2),
                (3, -1),
                (3, 0),
                (3, 1),
                (3, 2),
            ] {
                let mut at = a;
                at[axis] = u16::try_from(i32::from(approach) + outward * distance).unwrap();
                at[transverse] = u16::try_from(i32::from(a[transverse]) + offset).unwrap();
                let old = value(&doc, &scene, at);
                doc.set(
                    Target::Terrain(at),
                    Some(Value::Terrain(TerrainValue { level: 5, ..old })),
                )
                .unwrap();
            }
        }

        let huts = repair_hut_records(&doc, &scene, a, b, BridgeKind::LowWood).unwrap();
        assert_eq!(huts.len(), 2);
        for (index, (hut, (approach, _))) in huts.iter().zip(approaches).enumerate() {
            let at = hut.cell().unwrap();
            assert_eq!(at[axis], approach);
            assert!(i32::from(at[transverse]).abs_diff(i32::from(a[transverse])) >= 4);
            let expected_side = if index == 0 { -1 } else { 1 };
            assert_eq!(
                (i32::from(at[transverse]) - i32::from(a[transverse])).signum(),
                expected_side
            );
            for cell in crate::placement::footprint(&scene, hut).unwrap() {
                assert_eq!(value(&doc, &scene, cell).level, 4);
                assert!(land(&scene, value(&doc, &scene, cell)));
            }
        }
    }
}

#[test]
fn high_bridge_repair_huts_fit_on_both_oriented_cliff_banks() {
    for along_x in [true, false] {
        let rotate = |[x, y]: Cell| if along_x { [x, y] } else { [y, x] };
        let (mut doc, scene) = setup();
        for (a, b) in [([60, 60], [79, 74]), ([94, 60], [108, 74])] {
            cliff_tools::plan(
                &doc,
                &scene,
                cliff_tools::rectangle(rotate(a), rotate(b)),
                4,
            )
            .unwrap()
            .apply(&mut doc)
            .unwrap();
        }
        let (a, b) = (rotate([80, 67]), rotate([94, 67]));
        let bridge = plan(&doc, &scene, a, b, BridgeKind::HighConcrete).unwrap();
        let huts = repair_hut_records(&doc, &scene, a, b, BridgeKind::HighConcrete).unwrap();
        assert_eq!(huts.len(), 2);
        crate::placement::validate(&doc, &scene, &huts, &BTreeSet::new(), false, &bridge.edits)
            .unwrap();
        for (index, hut) in huts.into_iter().enumerate() {
            let at = hut.cell().unwrap();
            let transverse = 1 - usize::from(!along_x);
            let expected_side = if index == 0 { -1 } else { 1 };
            assert_eq!(
                (i32::from(at[transverse]) - i32::from(a[transverse])).signum(),
                expected_side
            );
            for cell in crate::placement::footprint(&scene, &hut).unwrap() {
                assert_eq!(
                    bridge
                        .edits
                        .get(&cell)
                        .map_or_else(|| value(&doc, &scene, cell), |v| *v)
                        .level,
                    bridge.base + 4,
                );
            }
        }
    }
}

#[test]
fn high_bridge_preserves_depressed_ground_and_slopes_below_anchors_and_side_cells() {
    for rotate in [false, true] {
        let turn = |[x, y]: Cell| if rotate { [y, x] } else { [x, y] };
        let (mut doc, scene) = setup();
        for (a, b) in [([60, 60], [79, 74]), ([94, 60], [108, 74])] {
            cliff_tools::plan(&doc, &scene, cliff_tools::rectangle(turn(a), turn(b)), 4)
                .unwrap()
                .apply(&mut doc)
                .unwrap();
        }
        doc.commit("banks");
        let a = turn([80, 67]);
        let b = turn([94, 67]);
        let anchor = turn([86, 67]);
        let side = turn([86, 66]);
        let kind = BridgeKind::HighConcrete;
        let original = plan(&doc, &scene, a, b, kind).unwrap();
        assert!(original.overlays.contains_key(&anchor));
        let ramp_base = scene.palette.tile_ids.unwrap().ramp_base as u16;
        let ground = [
            (turn([85, 67]), value(&doc, &scene, turn([85, 67])).tile, 0),
            (anchor, scene.catalog.raw_tiles[&ramp_base], 3),
            (side, scene.catalog.raw_tiles[&(ramp_base + 1)], 4),
        ]
        .map(|(at, tile, level)| {
            let terrain = TerrainValue {
                tile,
                level,
                ..value(&doc, &scene, at)
            };
            doc.set(Target::Terrain(at), Some(Value::Terrain(terrain)))
                .unwrap();
            (at, terrain)
        });
        let uneven = plan(&doc, &scene, a, b, kind).unwrap();
        assert_eq!(uneven.overlays, original.overlays);
        assert_eq!(uneven.edits, original.edits);

        for (at, level) in [(anchor, 5), (side, 5)] {
            let mut invalid = doc.fork();
            let v = TerrainValue {
                level,
                ..value(&invalid, &scene, at)
            };
            invalid
                .set(Target::Terrain(at), Some(Value::Terrain(v)))
                .unwrap();
            assert!(plan(&invalid, &scene, a, b, kind).is_err());
        }
        uneven.apply(&mut doc).unwrap();
        doc.commit("bridge over uneven ground");
        let (source, _) = ra2_map_document::source::SourceMap::parse(
            "uneven.map".into(),
            "test".into(),
            doc.snapshot().bytes().unwrap(),
        )
        .unwrap();
        let reopened = MapDocument::new(source.edit_base.unwrap());
        for (at, terrain) in ground {
            assert_eq!(doc.terrain(at), Some(terrain));
            assert_eq!(reopened.terrain(at), Some(terrain));
        }
        assert_eq!(reopened.overlay(anchor), uneven.overlays[&anchor]);
    }
}

#[test]
fn high_bridge_preserves_lower_cliff_templates_across_the_span() {
    for rotate in [false, true] {
        let turn = |[x, y]: Cell| if rotate { [y, x] } else { [x, y] };
        let (mut doc, scene) = setup();
        for (a, b) in [([60, 60], [79, 74]), ([94, 60], [108, 74])] {
            cliff_tools::plan(&doc, &scene, cliff_tools::rectangle(turn(a), turn(b)), 4)
                .unwrap()
                .apply(&mut doc)
                .unwrap();
        }
        let terrace = cliff_tools::geometry(
            &doc,
            &scene,
            cliff_tools::rectangle(turn([85, 63]), turn([88, 71])),
            0,
        )
        .unwrap();
        terrace.apply(&mut doc).unwrap();
        doc.commit("banks and lower terrace");

        let bridge = plan(
            &doc,
            &scene,
            turn([80, 67]),
            turn([94, 67]),
            BridgeKind::HighConcrete,
        )
        .unwrap();
        assert!(bridge.overlays.keys().any(|at| {
            terrace.edits.get(at).is_some_and(|ground| {
                ground.level < bridge.base
                    && crate::coastal_cliffs::piece(&scene, scene.palette.raw_ids[&ground.tile])
                        .is_some()
            })
        }));
        assert!(
            terrace
                .edits
                .keys()
                .all(|at| !bridge.edits.contains_key(at))
        );
        bridge.apply(&mut doc).unwrap();
        doc.commit("bridge over lower terrace");
        let (source, _) = ra2_map_document::source::SourceMap::parse(
            "terrace.map".into(),
            "test".into(),
            doc.snapshot().bytes().unwrap(),
        )
        .unwrap();
        let reopened = MapDocument::new(source.edit_base.unwrap());
        for (at, terrain) in terrace.edits {
            assert_eq!(reopened.terrain(at), Some(terrain));
        }
    }
}

#[test]
fn high_bridges_both_materials_and_axes_write_heads_and_canonical_overlay_data() {
    for along_x in [true, false] {
        let (mut doc, scene) = setup();
        for (a, b) in if along_x {
            [([60, 60], [79, 74]), ([94, 60], [108, 74])]
        } else {
            [([60, 60], [74, 74]), ([60, 89], [74, 103])]
        } {
            cliff_tools::plan(&doc, &scene, cliff_tools::rectangle(a, b), 4)
                .unwrap()
                .apply(&mut doc)
                .unwrap();
            doc.commit("bank");
        }
        let before = doc.snapshot().bytes().unwrap();
        let (a, b) = if along_x {
            ([80, 67], [94, 67])
        } else {
            ([67, 75], [67, 89])
        };
        for kind in [BridgeKind::HighConcrete, BridgeKind::HighWood] {
            let p = plan(&doc, &scene, a, b, kind).unwrap();
            let reversed = plan(&doc, &scene, b, a, kind).unwrap();
            assert_eq!(p.edits, reversed.edits);
            assert_eq!(p.overlays, reversed.overlays);
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            let heads: Vec<_> = p
                .cliffs
                .iter()
                .filter(|s| bridge_head(&scene, s.tile))
                .collect();
            assert_eq!(heads.len(), 2);
            assert!(
                p.cliffs.len() > heads.len(),
                "this crossing splits a wide cliff"
            );
            let axis = usize::from(!along_x);
            // The road overhangs the ravine, but the two outer shoulder rows
            // must keep the existing cliff profile. Aligning the road's raised
            // centre instead shifts both cliff joins inward by one cell (#6).
            for head in &heads {
                let t = &scene.palette.templates[&(head.tile, 0)];
                let across = if along_x { t.height } else { t.width };
                for (sub, s) in t.cells.iter().enumerate() {
                    if s.is_none() {
                        continue;
                    }
                    let at = [
                        head.origin[0] + sub as u16 % t.width,
                        head.origin[1] + sub as u16 / t.width,
                    ];
                    let side = at[1 - axis] - head.origin[1 - axis];
                    if side == 0 || side == across - 1 {
                        assert_eq!(
                            p.edits[&at].level,
                            value(&doc, &scene, at).level,
                            "{kind:?}: bridge shoulder must follow the cliff at {at:?}"
                        );
                    }
                }
            }
            let distance = heads[1].origin[axis] - heads[0].origin[axis];
            assert_eq!(p.overlays.len(), usize::from(distance - 2));
            let obstructed = if along_x { [86, 65] } else { [65, 81] };
            let mut blocked = doc.fork();
            blocked
                .set(Target::Overlay(obstructed), Some(Value::Overlay(1, 0)))
                .unwrap();
            assert!(
                plan(&blocked, &scene, a, b, kind).is_err(),
                "the extra structural cross row must be free"
            );
            let expected = match (kind, along_x) {
                (BridgeKind::HighConcrete, true) => (24, 0),
                (BridgeKind::HighConcrete, false) => (25, 9),
                (BridgeKind::HighWood, true) => (237, 0),
                _ => (238, 9),
            };
            assert!(p.overlays.values().all(|&v| v == expected));
            for s in p.cliffs.iter().filter(|s| !bridge_head(&scene, s.tile)) {
                for (at, v) in stamp(&doc, &scene, s.tile, s.origin, s.base).unwrap() {
                    assert_eq!(p.edits[&at], v);
                    assert_eq!(v.level, value(&doc, &scene, at).level);
                }
            }
            for &(id, _) in p.overlays.values() {
                let (_, direction) =
                    vera20k_core::map::bridge_facts::high_bridge_stamp_for_overlay(id).unwrap();
                let (x, y) = vera20k_core::util::direction::direction_delta(direction).unwrap();
                assert_eq!(
                    if along_x { x } else { y },
                    0,
                    "bridge setter cross row must be perpendicular to the span"
                );
            }
            for &at in p.overlays.keys() {
                assert_eq!(value(&doc, &scene, at).level, 4);
            }
            p.apply(&mut doc).unwrap();
            doc.commit("bridge");
            let mut scratch = doc.fork();
            let expansion = if along_x {
                cliff_tools::rectangle([60, 54], [74, 63])
            } else {
                cliff_tools::rectangle([54, 60], [63, 70])
            };
            crate::cliff_authoring::reshape(&scratch, &scene, expansion, 4, false)
                .unwrap()
                .apply(&mut scratch)
                .unwrap();
            for (&at, &v) in &p.edits {
                if bridge_head(&scene, scene.palette.raw_ids[&v.tile]) {
                    assert_eq!(
                        scratch.terrain(at),
                        Some(v),
                        "expansion must preserve bridgeheads"
                    );
                }
            }
            for (&at, &v) in &p.overlays {
                assert_eq!(scratch.overlay(at), v);
            }
            let after = doc.snapshot().bytes().unwrap();
            let (source, _) = ra2_map_document::source::SourceMap::parse(
                "saved.map".into(),
                "test".into(),
                after.clone(),
            )
            .unwrap();
            let reopened = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
            for (&at, &v) in &p.overlays {
                assert_eq!(reopened.overlay(at), v);
            }
            for (&at, &v) in &p.edits {
                assert_eq!(reopened.terrain(at), Some(v));
            }
            doc.undo();
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            doc.redo();
            assert_eq!(doc.snapshot().bytes().unwrap(), after);
            doc.undo();
        }
    }
}

#[test]
fn low_bridges_use_native_cross_rows_endpoints_and_preserve_ground() {
    let (mut doc, scene) = setup();
    let before = doc.snapshot().bytes().unwrap();
    for kind in [BridgeKind::LowWood, BridgeKind::LowConcrete] {
        for (b, along_x) in [([72, 60], true), ([60, 72], false)] {
            let p = plan(&doc, &scene, [60, 60], b, kind).unwrap();
            assert!(p.edits.is_empty());
            assert_eq!(p.overlays.len(), 39);
            let base = if kind == BridgeKind::LowWood { 74 } else { 205 };
            assert_eq!(
                p.overlays[&[60, 60]],
                (base + if along_x { 20 } else { 22 }, 1)
            );
            assert_eq!(p.overlays[&b], (base + if along_x { 18 } else { 24 }, 1));
            p.apply(&mut doc).unwrap();
            doc.commit("low bridge");
            doc.undo();
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
        }
    }
}

#[test]
fn invalid_bridge_geometry_occupied_cells_and_registry_changes_never_write() {
    let (mut doc, mut scene) = setup();
    assert!(plan(&doc, &scene, [60, 60], [61, 60], BridgeKind::LowWood).is_err());
    assert!(plan(&doc, &scene, [60, 60], [72, 60], BridgeKind::HighWood).is_err());
    doc.set(Target::Overlay([65, 59]), Some(Value::Overlay(1, 0)))
        .unwrap();
    doc.commit("block");
    let before = doc.snapshot().bytes().unwrap();
    assert!(plan(&doc, &scene, [60, 60], [72, 60], BridgeKind::LowWood).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    doc.undo();
    std::sync::Arc::make_mut(&mut scene.catalog).overlays[74] = "INVALID".into();
    assert!(plan(&doc, &scene, [60, 60], [72, 60], BridgeKind::LowWood).is_err());
}

#[test]
fn low_bridge_accepts_real_shore_subcells_and_snaps_ends_without_modifying_water() {
    for axis in 0..2 {
        let (mut doc, scene) = setup();
        let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
        crate::shore_tools::plan(
            &doc,
            &scene,
            cliff_tools::rectangle(rotate([70, 55]), rotate([82, 80])),
            Some(true),
        )
        .unwrap()
        .apply(&mut doc)
        .unwrap();
        doc.commit("river");
        let before = doc.snapshot().bytes().unwrap();
        for kind in [BridgeKind::LowWood, BridgeKind::LowConcrete] {
            let p = plan(&doc, &scene, rotate([70, 67]), rotate([82, 67]), kind).unwrap();
            assert!(p.edits.is_empty());
            let reverse = plan(&doc, &scene, rotate([82, 67]), rotate([70, 67]), kind).unwrap();
            assert_eq!(p.overlays, reverse.overlays);
            p.apply(&mut doc).unwrap();
            doc.commit("bridge");
            doc.undo();
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
        }
        assert!(
            plan(
                &doc,
                &scene,
                rotate([76, 67]),
                rotate([82, 67]),
                BridgeKind::LowWood
            )
            .is_err(),
            "an endpoint deep in open water must still refuse"
        );
    }
}

#[test]
fn low_deck_variation_uses_absolute_coordinates_and_short_bridges_are_supported() {
    let (doc, scene) = setup();
    for kind in [BridgeKind::LowWood, BridgeKind::LowConcrete] {
        let first = if kind == BridgeKind::LowWood { 74 } else { 205 };
        for (a, b, axis) in [([61, 60], [69, 60], 0), ([60, 61], [60, 69], 1)] {
            let p = plan(&doc, &scene, a, b, kind).unwrap();
            for (&at, &(id, _)) in &p.overlays {
                if at[axis] > a[axis] && at[axis] < b[axis] {
                    assert_eq!(
                        id,
                        first + if axis == 0 { 0 } else { 9 } + (at[axis] % 4) as u8
                    );
                }
            }
        }
        assert_eq!(
            plan(&doc, &scene, [60, 60], [62, 60], kind)
                .unwrap()
                .overlays
                .len(),
            9
        );
    }
}

#[test]
fn high_bridges_fit_short_ravines_only_when_aligned_heads_have_room() {
    for axis in 0..2 {
        let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
        for span in 3..8 {
            let (mut doc, scene) = setup();
            for (a, b) in [([60, 60], [79, 74]), ([80 + span, 60], [98 + span, 74])] {
                cliff_tools::plan(
                    &doc,
                    &scene,
                    cliff_tools::rectangle(rotate(a), rotate(b)),
                    4,
                )
                .unwrap()
                .apply(&mut doc)
                .unwrap();
                doc.commit("bank");
            }
            let before = doc.snapshot().bytes().unwrap();
            for kind in [BridgeKind::HighConcrete, BridgeKind::HighWood] {
                let result = plan(
                    &doc,
                    &scene,
                    rotate([77, 67]),
                    rotate([84 + span, 67]),
                    kind,
                );
                assert_eq!(doc.snapshot().bytes().unwrap(), before);
                if span < 5 {
                    assert!(result.err().unwrap().to_string().contains("桥梁跨度过短"));
                    continue;
                }
                let p = result.unwrap();
                assert_eq!(
                    p.cliffs
                        .iter()
                        .filter(|s| bridge_head(&scene, s.tile))
                        .count(),
                    2
                );
                assert!(!p.overlays.is_empty());
            }
        }
    }
}

#[test]
fn paved_approaches_are_valid_and_remain_intact() {
    let (mut doc, scene) = setup();
    let ids = scene.palette.tile_ids.unwrap();
    // A complete straight road at the landing, perpendicular to its cross row.
    let road = stamp(&doc, &scene, ids.paved_roads as u16, [59, 59], 4).unwrap();
    for (&at, &v) in &road {
        doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
            .unwrap();
    }
    doc.commit("road approach");
    let p = plan(&doc, &scene, [60, 60], [72, 60], BridgeKind::LowConcrete).unwrap();
    p.apply(&mut doc).unwrap();
    for (at, v) in road {
        assert_eq!(doc.terrain(at), Some(v));
    }
}
