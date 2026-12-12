use super::*;
use ra2_map_document::document::{Target, Value};

#[test]
fn building_health_record_edit_reuses_assets_and_matches_full_scene_preview() {
    let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=PLANT\n[PLANT]\nImage=GI\nStrength=256\n\
          [AudioVisual]\nConditionYellow=25%\n",
    )
    .unwrap();
    std::fs::write(fixture.0.join("artmd.ini"), b"[GI]\n").unwrap();
    let mut shp = Vec::new();
    for word in [0_u16, 4, 4, 4] {
        shp.extend(word.to_le_bytes());
    }
    for (index, x) in [1_u16, 2, 1, 3].into_iter().enumerate() {
        for word in [x, 2, 1, 1] {
            shp.extend(word.to_le_bytes());
        }
        shp.extend([0; 12]);
        shp.extend((104u32 + index as u32).to_le_bytes());
    }
    shp.extend([1, 2, 1, 1]);
    std::fs::write(fixture.0.join("gi.shp"), shp).unwrap();
    let mut pal = std::fs::read(fixture.0.join("unittem.pal")).unwrap();
    pal[6..9].copy_from_slice(&[43, 5, 2]);
    std::fs::write(fixture.0.join("unittem.pal"), pal).unwrap();

    let mut bytes = ra2_map_document::new_map::NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    bytes.extend(b"\n[AudioVisual]\nConditionYellow=50%\n");
    let (source, _) =
        crate::map::SourceMap::parse("health.map".into(), "test".into(), bytes).unwrap();
    let mut doc = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
    doc.add_record("Structures", [20, 20], "Neutral", "PLANT")
        .unwrap();
    doc.add_record("Structures", [21, 20], "Neutral", "PLANT")
        .unwrap();
    doc.commit("place");
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let mut scene = crate::map::load_scene_bytes(
        &mut install,
        "health.map",
        "test".into(),
        doc.snapshot().bytes().unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    let mut doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    let owner = doc
        .record_iter()
        .find(|(_, r)| r.cell() == Some([20, 20]))
        .unwrap()
        .0;
    let neighbor = doc
        .record_iter()
        .find(|(_, r)| r.cell() == Some([21, 20]))
        .unwrap()
        .0;
    let preview = |scene: &crate::map::MapScene, owner| {
        scene
            .visual
            .object_preview_controlled(owner, &|| false)
            .unwrap()
            .render_controlled(unlit(), &|| false)
            .unwrap()
            .rgba
    };
    let original = preview(&scene, owner);
    let neighbor_before = preview(&scene, neighbor);
    assert!(
        !install
            .catalog
            .building_appearance("PLANT")
            .unwrap()
            .select(128)
            .damaged
    );
    assert!(
        scene
            .catalog
            .building_appearance("PLANT")
            .unwrap()
            .select(128)
            .damaged
    );
    for step in 0..3 {
        let before = doc.snapshot();
        if step == 0 {
            let damaged = doc
                .record(owner)
                .unwrap()
                .patched(&[(2, "128".into())])
                .unwrap();
            doc.set(Target::Record(owner), Some(Value::Record(damaged)))
                .unwrap();
            doc.commit("damage building");
        } else if step == 1 {
            doc.undo();
        } else {
            doc.redo();
        }
        let updated = crate::work::update_records(
            &scene,
            &before,
            &doc.snapshot(),
            &install,
            ra2_map_document::lighting::Profile::Normal,
            &|| false,
        )
        .unwrap()
        .unwrap();
        assert!(std::sync::Arc::ptr_eq(&scene.sprites, &updated.sprites));
        let full = crate::map::load_scene_bytes(
            &mut install,
            "health.map",
            "full".into(),
            doc.snapshot().bytes().unwrap(),
            std::time::Instant::now(),
        )
        .unwrap();
        let selected = updated
            .object_sprite_for_record(doc.record(owner).unwrap())
            .unwrap();
        assert_eq!(selected.image(0).info.index, usize::from(step != 1));
        let isolated = preview(&updated, owner);
        assert_eq!(isolated, preview(&full, owner));
        assert_eq!(isolated == original, step == 1);
        assert_eq!(preview(&updated, neighbor), neighbor_before);
        scene = updated;
    }
}
