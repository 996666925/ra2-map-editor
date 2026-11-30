use super::*;

#[test]
fn low_bridge_draft_tracks_open_water_endpoints_without_relaxing_placement() {
    for axis in 0..2 {
        let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
        let (mut doc, scene) = setup();
        crate::shore_tools::plan(
            &doc,
            &scene,
            cliff_tools::rectangle(rotate([70, 55]), rotate([104, 80])),
            Some(true),
        )
        .unwrap()
        .apply(&mut doc)
        .unwrap();
        doc.commit("wide river");
        let before = doc.snapshot().bytes().unwrap();
        for kind in [BridgeKind::LowWood, BridgeKind::LowConcrete] {
            for end in [76, 90] {
                let a = rotate([69, 67]);
                let b = rotate([end, 67]);
                let draft = preview_low(&doc, &scene, a, b, kind).unwrap();
                assert_eq!(draft.overlays.len(), usize::from(end - 69 + 1) * 3);
                assert!(draft.edits.is_empty());
                assert_eq!(
                    draft.overlays,
                    preview_low(&doc, &scene, b, a, kind).unwrap().overlays
                );
                assert!(plan(&doc, &scene, a, b, kind).is_err());
            }
            let a = rotate([69, 67]);
            let b = rotate([105, 67]);
            assert_eq!(
                preview_low(&doc, &scene, a, b, kind).unwrap().overlays,
                plan(&doc, &scene, a, b, kind).unwrap().overlays
            );
        }
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
}

#[test]
fn high_bridge_endpoints_snap_from_bank_interiors_and_cliff_feet_on_both_axes() {
    for axis in 0..2 {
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
            doc.commit("bank");
        }
        let before = doc.snapshot().bytes().unwrap();
        for kind in [BridgeKind::HighConcrete, BridgeKind::HighWood] {
            let expected = plan(&doc, &scene, rotate([80, 67]), rotate([94, 67]), kind).unwrap();
            for (a, b) in [([77, 67], [98, 67]), ([81, 67], [93, 67])] {
                let p = plan(&doc, &scene, rotate(a), rotate(b), kind).unwrap();
                assert_eq!(p.edits, expected.edits);
                assert_eq!(p.overlays, expected.overlays);
                let reverse = plan(&doc, &scene, rotate(b), rotate(a), kind).unwrap();
                assert_eq!(p.edits, reverse.edits);
                assert_eq!(p.overlays, reverse.overlays);
            }
        }
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
}

#[test]
fn snapping_does_not_bypass_blockers_bad_heights_or_missing_bridge_resources() {
    let (mut doc, mut scene) = setup();
    for (a, b) in [([60, 60], [79, 74]), ([94, 60], [108, 74])] {
        cliff_tools::plan(&doc, &scene, cliff_tools::rectangle(a, b), 4)
            .unwrap()
            .apply(&mut doc)
            .unwrap();
        doc.commit("bank");
    }
    doc.set(Target::Overlay([86, 67]), Some(Value::Overlay(1, 0)))
        .unwrap();
    doc.commit("block");
    let before = doc.snapshot().bytes().unwrap();
    assert!(plan(&doc, &scene, [77, 67], [98, 67], BridgeKind::HighConcrete).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    doc.undo();
    let old = value(&doc, &scene, [86, 67]);
    doc.set(
        Target::Terrain([86, 67]),
        Some(Value::Terrain(ra2_map_document::document::TerrainValue {
            level: 5,
            ..old
        })),
    )
    .unwrap();
    doc.commit("bump");
    assert!(plan(&doc, &scene, [77, 67], [98, 67], BridgeKind::HighConcrete).is_err());
    doc.undo();
    std::sync::Arc::make_mut(&mut scene.catalog).overlays[24] = "INVALID".into();
    assert!(plan(&doc, &scene, [77, 67], [98, 67], BridgeKind::HighConcrete).is_err());
}
