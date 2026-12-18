use super::*;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[test]
fn reordered_wooden_heads_match_both_banks_and_survive_later_cliff_edits() {
    for axis in 0..2 {
        let f = Fixture::with_joining();
        // NEWURBAN: positive-X is piece 2 and negative-Y is piece 3;
        // pieces 4/5 are deck sections rather than negative-Y heads.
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
            doc.commit("bank");
        }
        let before = doc.snapshot().bytes().unwrap();
        let p = plan(
            &doc,
            &scene,
            rotate([77, 67]),
            rotate([98, 67]),
            BridgeKind::HighWood,
        )
        .unwrap();
        let family = scene
            .palette
            .tile_ids
            .unwrap()
            .cliffs
            .wood_bridge_set
            .unwrap();
        let expected = if axis == 0 { [0, 1] } else { [2, 5] };
        for (head, offset) in p.cliffs.iter().zip(expected) {
            assert_eq!(head.tile, family + offset);
        }
        p.apply(&mut doc).unwrap();
        doc.commit("bridge");
        let saved = doc.snapshot().bytes().unwrap();
        let (source, _) = ra2_map_document::source::SourceMap::parse(
            "saved.map".into(),
            "test".into(),
            saved.clone(),
        )
        .unwrap();
        let mut reopened = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
        crate::cliff_authoring::reshape(
            &reopened,
            &scene,
            cliff_tools::rectangle(rotate([60, 54]), rotate([74, 63])),
            4,
            false,
        )
        .unwrap()
        .apply(&mut reopened)
        .unwrap();
        for (&at, &v) in &p.edits {
            if bridge_head(&scene, scene.palette.raw_ids[&v.tile]) {
                assert_eq!(reopened.terrain(at), Some(v));
            }
        }
        for (&at, &v) in &p.overlays {
            assert_eq!(reopened.overlay(at), v);
        }
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        doc.redo();
        assert_eq!(doc.snapshot().bytes().unwrap(), saved);
    }
}

#[test]
fn existing_bridges_can_be_repainted_with_either_material_on_both_axes() {
    for axis in 0..2 {
        let (doc, scene) = crossing_setup(axis);
        let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
        for (a, b, kinds) in [
            (
                [77, 67],
                [98, 67],
                [BridgeKind::HighWood, BridgeKind::HighConcrete],
            ),
            (
                [86, 55],
                [86, 79],
                [BridgeKind::LowWood, BridgeKind::LowConcrete],
            ),
        ] {
            let (a, b) = (rotate(a), rotate(b));
            for old in kinds {
                for new in kinds {
                    let mut edited = doc.fork();
                    plan(&edited, &scene, a, b, old)
                        .unwrap()
                        .apply(&mut edited)
                        .unwrap();
                    edited.commit("old bridge");
                    let before = edited.snapshot().bytes().unwrap();
                    let expected = plan(&doc, &scene, a, b, new).unwrap();
                    let mut endpoints = vec![(a, b), (b, a)];
                    if new.high() {
                        // Pick both the road centre and the low foot of each
                        // saved head, rather than only untouched bank cells.
                        for offset in [[1, 2], [0, 0]] {
                            let offset = if axis == 0 {
                                offset
                            } else {
                                [offset[1], offset[0]]
                            };
                            let heads: Vec<_> = expected
                                .cliffs
                                .iter()
                                .filter(|head| bridge_head(&scene, head.tile))
                                .map(|head| cell(head.origin, offset[0], offset[1]).unwrap())
                                .collect();
                            endpoints.extend([(heads[0], heads[1]), (heads[1], heads[0])]);
                        }
                    }
                    for (start, end) in endpoints {
                        let p = plan(&edited, &scene, start, end, new).unwrap();
                        let expected_changes: BTreeMap<_, _> = expected
                            .edits
                            .iter()
                            .filter(|&(&at, &v)| value(&edited, &scene, at) != v)
                            .map(|(&at, &v)| (at, v))
                            .collect();
                        let actual_changes: BTreeMap<_, _> = p
                            .edits
                            .iter()
                            .filter(|&(&at, &v)| value(&edited, &scene, at) != v)
                            .map(|(&at, &v)| (at, v))
                            .collect();
                        assert_eq!(actual_changes, expected_changes);
                        assert_eq!(p.overlays, expected.overlays);
                    }
                    let p = plan(&edited, &scene, a, b, new).unwrap();
                    p.apply(&mut edited).unwrap();
                    edited.commit("replace bridge");
                    for (&at, &v) in &expected.edits {
                        assert_eq!(edited.terrain(at), Some(v));
                    }
                    for (&at, &v) in &expected.overlays {
                        assert_eq!(edited.overlay(at), v);
                    }
                    if old != new {
                        let after = edited.snapshot().bytes().unwrap();
                        edited.undo();
                        assert_eq!(edited.snapshot().bytes().unwrap(), before);
                        edited.redo();
                        assert_eq!(edited.snapshot().bytes().unwrap(), after);
                    }
                }
            }
        }
    }
}

#[test]
fn partial_low_bridge_overwrite_keeps_old_cells_outside_the_new_span() {
    for axis in 0..2 {
        let (mut doc, scene) = setup();
        let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
        let old = plan(
            &doc,
            &scene,
            rotate([60, 60]),
            rotate([72, 60]),
            BridgeKind::LowWood,
        )
        .unwrap();
        old.apply(&mut doc).unwrap();
        doc.commit("old bridge");
        let before = doc.snapshot().bytes().unwrap();
        let p = plan(
            &doc,
            &scene,
            rotate([65, 60]),
            rotate([78, 60]),
            BridgeKind::LowConcrete,
        )
        .unwrap();
        assert!(p.edits.is_empty());
        p.apply(&mut doc).unwrap();
        doc.commit("partial overwrite");
        for (&at, &v) in &old.overlays {
            assert_eq!(doc.overlay(at), p.overlays.get(&at).copied().unwrap_or(v));
        }
        for (&at, &v) in &p.overlays {
            assert_eq!(doc.overlay(at), v);
        }
        let after = doc.snapshot().bytes().unwrap();
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        doc.redo();
        assert_eq!(doc.snapshot().bytes().unwrap(), after);
    }
}

#[test]
fn saved_high_bridge_rebuilds_deck_from_heads_after_ordinary_ground_edit() {
    use crate::{flatten_tools, map::load_scene_bytes, terrain_tools};
    use std::{fs, time::Instant};
    let fixture = Fixture::with_joining();
    // Author actual theater overlay definitions so the engine admits the
    // fixture's SHP files when it recovers the span from the bridgeheads.
    let rules_path = fixture.0.join("rulesmd.ini");
    let mut rules = fs::read_to_string(&rules_path).unwrap();
    let mut art = String::new();
    for name in ["BRIDGE1", "BRIDGE2", "BRIDGEB1", "BRIDGEB2"] {
        rules.push_str(&format!("\n[{name}]\nImage={name}\n"));
        art.push_str(&format!("[{name}]\nTheater=yes\n"));
    }
    fs::write(rules_path, rules).unwrap();
    fs::write(fixture.0.join("artmd.ini"), art).unwrap();
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    for transpose in [false, true] {
        let orient = |[x, y]: Cell| if transpose { [y, x] } else { [x, y] };
        for kind in [BridgeKind::HighConcrete, BridgeKind::HighWood] {
            let (mut doc, scene) = setup();
            for (a, b) in [([60, 60], [79, 74]), ([94, 60], [108, 74])] {
                cliff_tools::plan(
                    &doc,
                    &scene,
                    cliff_tools::rectangle(orient(a), orient(b)),
                    4,
                )
                .unwrap()
                .apply(&mut doc)
                .unwrap();
            }
            doc.commit("banks");
            let bridge = plan(&doc, &scene, orient([80, 67]), orient([94, 67]), kind).unwrap();
            bridge.apply(&mut doc).unwrap();
            doc.commit("bridge");
            let reload = |install: &mut ra2_map_assets::assets::Install, doc: &MapDocument| {
                load_scene_bytes(
                    install,
                    "bridge.map",
                    "test".into(),
                    doc.snapshot().bytes().unwrap(),
                    Instant::now(),
                )
                .unwrap()
            };
            let scene = reload(&mut install, &doc);
            let at = orient([86, 67]);
            let side = orient([86, 68]);
            let chosen = (83..=88)
                .flat_map(|x| (66..=68).map(move |y| orient([x, y])))
                .collect();
            let mut bare = doc.fork();
            for &at in bridge.overlays.keys() {
                bare.set(Target::Overlay(at), Some(Value::Overlay(NO_OVERLAY_ID, 0)))
                    .unwrap();
            }
            let lowered = flatten_tools::plan(&doc, &scene, &chosen, 0, true).unwrap();
            let ordinary = flatten_tools::plan(&bare, &scene, &chosen, 0, true).unwrap();
            assert_eq!(
                lowered.edits, ordinary.edits,
                "{kind:?} transpose={transpose}"
            );
            assert!(lowered.overlays.is_empty());
            for at in [at, side] {
                assert_eq!(
                    lowered.edits.get(&at).map(|v| v.level),
                    Some(0),
                    "{kind:?} transpose={transpose} at {at:?} deck {:?}",
                    scene.authored_bridge_decks.get(&at)
                );
            }
            lowered.apply(&mut doc).unwrap();
            doc.commit("ordinary ground edit");
            let reloaded = reload(&mut install, &doc);
            let terrain = reloaded.resolved.as_ref().unwrap();
            for [x, y] in [at, side] {
                assert_eq!(terrain.cell(x, y).unwrap().level, 0);
                assert_eq!(
                    terrain.corrected_high_bridge_deck_level((x, y)),
                    Some(8),
                    "{kind:?} transpose={transpose} at ({x}, {y})"
                );
                assert_eq!(
                    terrain_tools::preview_object_world_z(
                        &scene,
                        [x, y],
                        true,
                        |at| value(&doc, &scene, at),
                        |at| doc.overlay(at).0,
                    ),
                    8 * vera20k_core::util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS
                );
            }
            let anchor = terrain.cell(at[0], at[1]).unwrap();
            assert_eq!(deck_level(anchor.high_bridge_art_base_level()), 8);
        }
    }
}
