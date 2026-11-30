use super::*;

#[test]
fn bridge_gesture_freezes_type_previews_and_commits_all_rows_once() {
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    e.tool = Tool::Terrain;
    e.terrain_mode = TerrainMode::Bridge;
    e.bridge_kind = ra2_map_scene::bridge_tools::BridgeKind::LowWood;
    let before = e.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    e.pointer(&scene, Some([30, 30]), true, true, false, None);
    let p = e
        .plateau
        .generate(
            e.doc.as_ref().unwrap(),
            &scene,
            [42, 30],
            CutOptions::default(),
        )
        .unwrap();
    assert_eq!(p.overlays.len(), 39);
    let same = e
        .plateau
        .generate(
            e.doc.as_ref().unwrap(),
            &scene,
            [42, 30],
            CutOptions::default(),
        )
        .unwrap();
    assert!(Arc::ptr_eq(&p, &same));
    let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        e.terrain_preview(
            ui.painter(),
            &scene,
            ui.max_rect(),
            &crate::camera::MapCamera {
                center: scene.bounds.center(),
                zoom: 0.3,
            },
            Some([42, 30]),
        )
    });
    assert!(!output.shapes.is_empty());
    assert_eq!(e.doc.as_ref().unwrap().snapshot().bytes().unwrap(), before);
    e.bridge_kind = ra2_map_scene::bridge_tools::BridgeKind::HighConcrete;
    e.pointer(&scene, Some([42, 30]), false, false, true, None);
    for (&at, &v) in &p.overlays {
        assert_eq!(e.doc.as_ref().unwrap().overlay(at), v);
    }
    e.history(false, &scene);
    assert_eq!(e.doc.as_ref().unwrap().snapshot().bytes().unwrap(), before);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn eraser_removes_whole_bridgeheads_and_undoes_the_complete_drag() {
    use ra2_map_scene::{
        bridge_tools::{self, BridgeKind},
        cliff_tools,
    };
    for axis in 0..2 {
        for kind in [BridgeKind::HighConcrete, BridgeKind::HighWood] {
            let f = ra2_map_assets::test_support::Fixture::with_joining();
            let scene = scene_from_fixture(&f, 4);
            let (mut e, _, root) = editor();
            e.attach(&scene);
            let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
            let doc = e.doc.as_mut().unwrap();
            for (a, b) in [([28, 28], [39, 42]), ([52, 28], [65, 42])] {
                cliff_tools::plan(doc, &scene, cliff_tools::rectangle(rotate(a), rotate(b)), 4)
                    .unwrap()
                    .apply(doc)
                    .unwrap();
            }
            let bridge =
                bridge_tools::plan(doc, &scene, rotate([37, 35]), rotate([56, 35]), kind).unwrap();
            bridge.apply(doc).unwrap();
            e.commit(&scene, "bridge");
            let before = e.doc.as_ref().unwrap().snapshot().bytes().unwrap();
            let ids = scene.palette.tile_ids.unwrap();
            let heads: Vec<_> = bridge
                .cliffs
                .iter()
                .filter(|s| {
                    [ids.cliffs.bridge_set, ids.cliffs.wood_bridge_set]
                        .into_iter()
                        .flatten()
                        .any(|b| (b..b + 16).contains(&s.tile))
                })
                .collect();
            assert_eq!(heads.len(), 2);
            e.tool = Tool::Erase;
            e.erase_brush_size = 1;
            e.pointer(&scene, Some(rotate([37, 35])), true, true, false, None);
            e.history(false, &scene);
            assert_eq!(
                e.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
                before,
                "cancelling an unfinished erase must restore both terrain and overlay"
            );
            // Retracting a Shift-constrained wide brush must restore a
            // bridgehead's terrain and anchor overlays, not only its deck.
            e.erase_brush_size = 2;
            e.brush_modifiers(egui::Modifiers::SHIFT);
            e.pointer(&scene, Some(rotate([45, 35])), true, true, false, None);
            e.pointer(&scene, Some(rotate([56, 35])), false, true, false, None);
            e.pointer(&scene, Some(rotate([46, 35])), false, false, true, None);
            let end = heads[1];
            let t = &scene.palette.templates[&(end.tile, 0)];
            for (sub, metadata) in t.cells.iter().enumerate() {
                if metadata.is_some() {
                    let at = [
                        end.origin[0] + sub as u16 % t.width,
                        end.origin[1] + sub as u16 / t.width,
                    ];
                    assert_eq!(
                        e.doc.as_ref().unwrap().terrain(at),
                        bridge.edits.get(&at).copied()
                    );
                    if let Some(&overlay) = bridge.overlays.get(&at) {
                        assert_eq!(e.overlays.get(&at), Some(&overlay));
                    }
                }
            }
            e.history(false, &scene);
            assert_eq!(e.doc.as_ref().unwrap().snapshot().bytes().unwrap(), before);
            e.erase_brush_size = 1;
            e.brush_modifiers(egui::Modifiers::NONE);
            e.pointer(&scene, Some(rotate([37, 35])), true, true, false, None);
            e.pointer(&scene, Some(rotate([56, 35])), false, false, true, None);
            assert!(!e.status.starts_with("本笔未修改"), "{}", e.status);
            let doc = e.doc.as_ref().unwrap();
            for head in heads {
                let t = &scene.palette.templates[&(head.tile, 0)];
                for (sub, c) in t.cells.iter().enumerate() {
                    if c.is_some() {
                        let at = [
                            head.origin[0] + sub as u16 % t.width,
                            head.origin[1] + sub as u16 / t.width,
                        ];
                        assert_ne!(
                            doc.terrain(at).unwrap().tile,
                            scene.catalog.raw_tiles[&head.tile]
                        );
                    }
                }
            }
            for at in bridge.overlays.keys() {
                assert_eq!(doc.overlay(*at), (255, 0));
                assert!(!e.overlays.contains_key(at));
            }
            let after = doc.snapshot().bytes().unwrap();
            e.history(false, &scene);
            assert_eq!(e.doc.as_ref().unwrap().snapshot().bytes().unwrap(), before);
            e.history(true, &scene);
            assert_eq!(e.doc.as_ref().unwrap().snapshot().bytes().unwrap(), after);
            drop(e);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}
