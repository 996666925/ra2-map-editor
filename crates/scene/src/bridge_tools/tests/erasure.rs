use super::*;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[test]
fn erase_bridge_heads_restores_cliffs_from_saved_native_templates() {
    for axis in 0..2 {
        for kind in [BridgeKind::HighConcrete, BridgeKind::HighWood] {
            let (mut doc, scene) = setup();
            let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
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
            doc.commit("banks");
            let original_bank = doc.fork();
            let bridge = plan(&doc, &scene, rotate([77, 67]), rotate([98, 67]), kind).unwrap();
            bridge.apply(&mut doc).unwrap();
            doc.commit("bridge");
            let before = doc.snapshot().bytes().unwrap();
            let (source, _) = ra2_map_document::source::SourceMap::parse(
                "saved-bridge.map".into(),
                "test".into(),
                before.clone(),
            )
            .unwrap();
            let mut doc = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
            for head in bridge.cliffs.iter().filter(|s| bridge_head(&scene, s.tile)) {
                let t = &scene.palette.templates[&(head.tile, 0)];
                let at =
                    cell(head.origin, i32::from(t.width / 2), i32::from(t.height / 2)).unwrap();
                let erased = erase_head(&doc, &scene, at).unwrap().unwrap();
                erased.apply(&mut doc).unwrap();
                for (sub, c) in t.cells.iter().enumerate() {
                    if c.is_some() {
                        let p = cell(
                            head.origin,
                            sub as i32 % i32::from(t.width),
                            sub as i32 / i32::from(t.width),
                        )
                        .unwrap();
                        assert!(!bridge_head(
                            &scene,
                            scene.palette.raw_ids[&value(&doc, &scene, p).tile]
                        ));
                    }
                }
                assert!(!erased.cliffs.is_empty(), "bank face must be restored");
                let styles: BTreeSet<_> = erased.cliffs.iter().map(|s| s.tile).collect();
                assert!(
                    styles.len() >= 2,
                    "restored bank must not repeat one narrow cliff: {styles:?}"
                );
                assert!(
                    erased.cliffs.iter().any(|s| {
                        let t = &scene.palette.templates[&(s.tile, 0)];
                        if axis == 0 { t.height > 1 } else { t.width > 1 }
                    }),
                    "adjacent narrow cliffs must be paired into native long pieces"
                );
                for (&at, v) in &erased.edits {
                    assert_eq!(
                        v.level,
                        value(&original_bank, &scene, at).level,
                        "erasure must preserve the original bank boundary at {at:?}"
                    );
                }
            }
            doc.commit("erase heads");
            let after = doc.snapshot().bytes().unwrap();
            doc.undo();
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            doc.redo();
            assert_eq!(doc.snapshot().bytes().unwrap(), after);
        }
    }
}

#[test]
fn erase_head_handles_every_subtile_and_preserves_neighboring_terrain() {
    for axis in 0..2 {
        let f = Fixture::with_joining();
        // Exercise the NEWURBAN wooden ordering too.
        for (from, to) in [(3, 2), (4, 3), (7, 4), (7, 5)] {
            std::fs::copy(
                f.0.join(format!("wood{from:02}.tem")),
                f.0.join(format!("wood{to:02}.tem")),
            )
            .unwrap();
        }
        let (mut doc, scene) = setup_fixture(f);
        let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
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
        for kind in [BridgeKind::HighConcrete, BridgeKind::HighWood] {
            let mut placed = doc.fork();
            let bridge = plan(&placed, &scene, rotate([77, 67]), rotate([98, 67]), kind).unwrap();
            bridge.apply(&mut placed).unwrap();
            let before = placed.snapshot().bytes().unwrap();
            for head in bridge.cliffs.iter().filter(|s| bridge_head(&scene, s.tile)) {
                let t = &scene.palette.templates[&(head.tile, 0)];
                let selection = |sub: usize| {
                    cell(
                        head.origin,
                        sub as i32 % i32::from(t.width),
                        sub as i32 / i32::from(t.width),
                    )
                    .unwrap()
                };
                let reference = erase_head(&placed, &scene, selection(0)).unwrap().unwrap();
                for (sub, c) in t.cells.iter().enumerate() {
                    if c.is_none() {
                        continue;
                    }
                    let erased = erase_head(&placed, &scene, selection(sub))
                        .unwrap()
                        .unwrap();
                    assert_eq!(erased.edits, reference.edits, "subtile {sub}");
                    assert_eq!(erased.overlays, reference.overlays);
                }
                let opposite = bridge
                    .cliffs
                    .iter()
                    .find(|s| bridge_head(&scene, s.tile) && s.origin != head.origin)
                    .unwrap();
                assert!(
                    reference
                        .edits
                        .keys()
                        .all(|p| (0..2).all(|axis| p[axis].abs_diff(head.origin[axis]) <= 8))
                );
                assert!(!reference.edits.contains_key(&opposite.origin));
                assert!(
                    erase_head(&placed, &scene, rotate([85, 67]))
                        .unwrap()
                        .is_none()
                );
            }
            assert_eq!(placed.snapshot().bytes().unwrap(), before);
        }
    }
}

#[test]
fn erase_bridgehead_continues_adjacent_water_instead_of_dry_floor() {
    for axis in 0..2 {
        for kind in [BridgeKind::HighConcrete, BridgeKind::HighWood] {
            let (mut doc, scene) = setup();
            let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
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
            let bridge = plan(&doc, &scene, rotate([77, 67]), rotate([98, 67]), kind).unwrap();
            bridge.apply(&mut doc).unwrap();
            let water = scene
                .palette
                .templates
                .iter()
                .find_map(|(&(id, v), t)| {
                    (v == 0
                        && t.width == 1
                        && t.height == 1
                        && t.cells[0].is_some_and(|s| s.terrain == 9))
                    .then_some(id)
                })
                .unwrap();
            let w = TerrainValue {
                tile: scene.catalog.raw_tiles[&water],
                sub: 0,
                level: 4,
                ice: 0,
            };
            for x in 79..94 {
                for y in 65..70 {
                    let at = rotate([x, y]);
                    if !bridge.edits.contains_key(&at) {
                        doc.set(Target::Terrain(at), Some(Value::Terrain(w)))
                            .unwrap();
                    }
                }
            }
            for at in bridge.overlays.keys() {
                doc.set(Target::Overlay(*at), Some(Value::Overlay(NO_OVERLAY_ID, 0)))
                    .unwrap();
            }
            let mut water_restored = false;
            for head in bridge.cliffs.iter().filter(|s| bridge_head(&scene, s.tile)) {
                let erased = erase_head(&doc, &scene, head.origin).unwrap().unwrap();
                assert!(!erased.cliffs.is_empty(), "bank face must be restored");
                for v in erased.edits.values() {
                    water_restored |= crate::shore_tools::flat_water(&scene, *v);
                    // The narrow reverse head can be fully covered by cliff
                    // templates. Any remaining low flat cells must stay wet.
                    if v.level == 4
                        && crate::coastal_cliffs::piece(&scene, scene.palette.raw_ids[&v.tile])
                            .is_none()
                    {
                        assert!(
                            crate::shore_tools::flat_water(&scene, *v),
                            "dry hole: {v:?}"
                        );
                    }
                }
                erased.apply(&mut doc).unwrap();
            }
            assert!(water_restored, "wide head must recover its exposed water");
            assert_eq!(value(&doc, &scene, rotate([86, 67])), w);
        }
    }
}

#[test]
fn erase_bridgehead_next_to_a_corner_keeps_the_original_cliff_line() {
    for axis in 0..2 {
        for wood in [false, true] {
            let (mut doc, scene) = setup();
            let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
            let ids = scene.palette.tile_ids.unwrap().cliffs;
            // Saved-map layout from bug2: a straight face ends at a corner
            // immediately after the five-cell-wide bridgehead.
            for c in &scene.cells {
                let at = [c.rx, c.ry];
                let [x, y] = rotate(at);
                let v = crate::cliff_authoring::clear(
                    &scene,
                    value(&doc, &scene, at),
                    if x < 66 && y < 83 { 4 } else { 0 },
                )
                .unwrap();
                doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
                    .unwrap();
            }
            let cliff = ids.cliff_set.unwrap();
            let straight = if axis == 0 { 18 } else { 8 };
            let mut stamps: Vec<_> = (60..83)
                .map(|y| (cliff + straight - 1, rotate([66, y])))
                .collect();
            // The orthogonal face and its terminal low corner match the
            // native CliffSet geometry, transposed for the other bridge axis.
            stamps.push((cliff + if axis == 0 { 7 } else { 17 }, rotate([65, 83])));
            stamps.push((cliff + 13, rotate([66, 83])));
            for (tile, origin) in stamps {
                for (at, v) in stamp(&doc, &scene, tile, origin, 0).unwrap() {
                    doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
                        .unwrap();
                }
            }
            let original_bank = doc.fork();
            let family = if wood {
                ids.wood_bridge_set
            } else {
                ids.bridge_set
            }
            .unwrap();
            let tile = family + if axis == 0 { 0 } else { 3 };
            let origin = rotate([66, 78]);
            for (at, v) in stamp(&doc, &scene, tile, origin, 0).unwrap() {
                doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
                    .unwrap();
            }
            let erased = erase_head(&doc, &scene, origin).unwrap().unwrap();
            assert!(!erased.cliffs.is_empty());
            for (&at, &v) in &erased.edits {
                let old = value(&original_bank, &scene, at);
                let is_cliff = |v: TerrainValue| {
                    crate::coastal_cliffs::piece(&scene, scene.palette.raw_ids[&v.tile]).is_some()
                };
                assert_eq!(
                    (v.level, is_cliff(v)),
                    (old.level, is_cliff(old)),
                    "bank shifted at {at:?}, axis {axis}, wood {wood}"
                );
            }
        }
    }
}
