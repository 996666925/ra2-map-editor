use super::*;
use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
use ra2_map_scene::{bridge_tools::BridgeKind, cliff_tools, map::load_scene_bytes};

#[test]
fn sketch_bridge_only_uses_native_heads_and_decks_and_rejects_conflicts() {
    let fixture = Fixture::with_joining();
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let scene = load_scene_bytes(
        &mut install,
        "bridge.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 80,
            height: 80,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut view, root) = crate::map_view::test_support::view();
    view.editor.attach(&scene);
    let map = root.join("bridge.map");
    let mut doc = view.editor.document().unwrap().fork();
    for (a, b) in [([60, 60], [79, 74]), ([94, 60], [108, 74])] {
        cliff_tools::plan(&doc, &scene, cliff_tools::rectangle(a, b), 4)
            .unwrap()
            .apply(&mut doc)
            .unwrap();
        doc.commit("bank");
    }
    let at = [87, 67];
    doc.waypoint(0, at).unwrap();
    doc.commit("waypoint");
    let before = doc.snapshot().bytes().unwrap();
    let mut stage = |doc: &MapDocument, roads: Value| {
        let draft = json!({"version":2,"size":[80,80],"cells":[],"roads":roads});
        view.editor
            .load_sketch_bytes(&serde_json::to_vec(&draft).unwrap())
            .unwrap();
        let ground = view
            .editor
            .sketch_ground(&scene, &view.editor.sketch_revision(&scene).unwrap())
            .unwrap();
        prepare(&fixture.0, &map, None, &scene, doc, ground, Vec::new())
    };
    let bridge = |kind| json!({"start":[80,67],"end":[94,67],"kind":{"Bridge":kind}});
    for (kind, id) in [(BridgeKind::HighConcrete, 24), (BridgeKind::HighWood, 237)] {
        let planned = stage(&doc, json!([bridge(kind)])).unwrap();
        assert!(planned.resources.is_none());
        assert!(!planned.edits.is_empty());
        assert_eq!(planned.overlays[&at], (id, 0));
        assert_eq!(planned.report["waypoint_count"], 1);
        assert_eq!(
            planned.report["preserved_waypoints"][0]["bridge_area"],
            true
        );
    }
    let low = json!({"start":[83,63],"end":[90,63],"kind":{"Bridge":"low_wood"}});
    let planned = stage(&doc, json!([low])).unwrap();
    assert!(planned.edits.is_empty());
    assert_eq!(planned.overlays.len(), 24);
    assert_eq!(planned.report["new_tiles"], 0);
    assert!(stage(&doc, json!([low, low])).is_err());
    let mut repeat = doc.fork();
    for (at, (id, frame)) in planned.overlays {
        repeat
            .set(DocTarget::Overlay(at), Some(DocValue::Overlay(id, frame)))
            .unwrap();
    }
    repeat.commit("existing bridge");
    assert!(
        stage(&repeat, json!([low]))
            .err()
            .unwrap()
            .to_string()
            .contains("already present")
    );
    let mut tagged = doc.fork();
    let key = ra2_map_document::mission::cell_key(&tagged, at).unwrap();
    tagged
        .set_ini("CellTags", &key, Some(b"TAG".to_vec()))
        .unwrap();
    tagged.commit("tag");
    let error = stage(&tagged, json!([low, bridge(BridgeKind::HighWood)]))
        .err()
        .unwrap();
    assert!(error.to_string().contains("mission_cell_tag"), "{error:#}");
    assert_eq!(before, doc.snapshot().bytes().unwrap());
    assert!(!MapResources::sidecar(&map).exists());
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
