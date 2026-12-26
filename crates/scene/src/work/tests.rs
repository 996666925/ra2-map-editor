use super::*;
use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
use ra2_map_document::{
    document::{Baseline, MapDocument, Value},
    mission::{self, Kind},
    new_map::NewMapOptions,
};
use std::time::Instant;

fn setup() -> (Fixture, Install, MapScene, MapDocument) {
    setup_with(Fixture::new())
}

fn setup_with(fixture: Fixture) -> (Fixture, Install, MapScene, MapDocument) {
    std::fs::write(fixture.0.join("rulesmd.ini"),
        b"[VehicleTypes]\n0=GI\n[GI]\nName=Test unit\n[Countries]\n0=Americans\n[Americans]\nColor=Gold\n[Colors]\nGold=25,255,255\n").unwrap();
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut doc = MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap());
    doc.add_record("Units", [20, 20], "Neutral", "GI").unwrap();
    for (kind, id) in [
        (Kind::TaskForce, "TF"),
        (Kind::Script, "SCRIPT"),
        (Kind::Team, "TEAM"),
        (Kind::Trigger, "TRIGGER"),
    ] {
        mission::create(&mut doc, kind, id, "Neutral", None).unwrap();
    }
    doc.commit("fixture");
    let scene = crate::map::load_scene_bytes(
        &mut install,
        "test.map",
        "test".into(),
        doc.snapshot().bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    assert!(!scene.visual.draws.is_empty());
    assert!(
        scene.visual.draws.iter().any(|draw| draw.owner.is_some()),
        "fixture must draw the placed unit"
    );
    let doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    (fixture, install, scene, doc)
}

fn assert_incremental_matches_full(updated: &MapScene, full: &MapScene) {
    assert_eq!(updated.source.bytes(), full.source.bytes());
    assert_eq!(updated.bounds, full.bounds);
    assert_eq!(updated.cells.len(), full.cells.len());
    for (incremental, complete) in updated.cells.iter().zip(&full.cells) {
        assert_eq!(
            (
                incremental.rx,
                incremental.ry,
                incremental.z,
                incremental.tile_id,
                incremental.sub_tile,
                incremental.variant,
                incremental.screen_x,
                incremental.screen_y,
                incremental.tint,
                incremental.radar_left,
                incremental.radar_right,
            ),
            (
                complete.rx,
                complete.ry,
                complete.z,
                complete.tile_id,
                complete.sub_tile,
                complete.variant,
                complete.screen_x,
                complete.screen_y,
                complete.tint,
                complete.radar_left,
                complete.radar_right,
            )
        );
        for point in [
            egui::pos2(incremental.screen_x + 2., incremental.screen_y + 0.5),
            egui::pos2(incremental.screen_x + 30., incremental.screen_y + 15.),
        ] {
            assert_eq!(updated.pick(point), full.pick(point));
        }
    }
    for options in [
        crate::visual::ViewOptions::default(),
        crate::visual::ViewOptions {
            framework: true,
            ..Default::default()
        },
        crate::visual::ViewOptions {
            lighting: false,
            ..Default::default()
        },
    ] {
        assert_eq!(
            updated
                .visual
                .raster(full.bounds, [160, 160], options)
                .unwrap(),
            full.visual
                .raster(full.bounds, [160, 160], options)
                .unwrap()
        );
    }
}

#[test]
fn mission_edits_reuse_visuals_and_match_full_projection_through_history() {
    let (_fixture, mut install, mut scene, mut doc) = setup();
    for (section, key, value) in [
        ("Events", "TRIGGER", "1,13,0,2"),
        ("Actions", "TRIGGER", "1,68,0,0,0,0,0,0,A"),
        ("Tags", "TAG", "0,tag,TRIGGER"),
        ("CellTags", "20020", "TAG"),
        ("VariableNames", "0", "flag,1"),
        ("EditorGlobalNames", "0", "global"),
        ("AITriggerTypesEnable", "AI", "yes"),
        ("SCRIPT", "0", "3,1"),
        ("TF", "Group", "1"),
        ("TEAM", "Priority", "8"),
        ("Basic", "Name", "renamed"),
    ] {
        let before = doc.snapshot();
        doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
            .unwrap();
        doc.commit("mission field");
        let after = doc.snapshot();
        let updated = update_records(&scene, &before, &after, &install, Profile::Normal, &|| {
            false
        })
        .unwrap()
        .unwrap();
        assert!(
            Arc::ptr_eq(&updated.visual, &scene.visual),
            "{section}/{key}"
        );
        assert!(Arc::ptr_eq(
            updated.resolved.as_ref().unwrap(),
            scene.resolved.as_ref().unwrap()
        ));
        assert!(Arc::ptr_eq(&updated.images, &scene.images));
        assert!(Arc::ptr_eq(&updated.terrain, &scene.terrain));
        assert_eq!(updated.cells.as_ptr(), scene.cells.as_ptr());
        assert!(Arc::ptr_eq(&updated.catalog, &scene.catalog));
        assert!(Arc::ptr_eq(&updated.sprites, &scene.sprites));
        assert_eq!(updated.source.bytes(), after.bytes().unwrap());
        let full = crate::map::load_scene_bytes(
            &mut install,
            "test.map",
            "full".into(),
            after.bytes().unwrap(),
            Instant::now(),
        )
        .unwrap();
        assert_eq!(updated.source.title, full.source.title);
        assert_eq!(
            updated.catalog.mission_type_orders,
            full.catalog.mission_type_orders
        );
        assert_eq!(
            updated
                .visual
                .raster(scene.bounds, [80, 80], Default::default())
                .unwrap(),
            full.visual
                .raster(scene.bounds, [80, 80], Default::default())
                .unwrap(),
            "{section}/{key}"
        );
        assert!(doc.undo());
        let restored = update_records(
            &updated,
            &after,
            &doc.snapshot(),
            &install,
            Profile::Normal,
            &|| false,
        )
        .unwrap()
        .unwrap();
        assert!(Arc::ptr_eq(&restored.visual, &scene.visual));
        assert_eq!(restored.source.bytes(), before.bytes().unwrap());
        assert!(doc.redo());
        scene = update_records(
            &restored,
            &before,
            &doc.snapshot(),
            &install,
            Profile::Normal,
            &|| false,
        )
        .unwrap()
        .unwrap();
        assert!(Arc::ptr_eq(&scene.visual, &updated.visual));
    }
}

#[test]
fn visual_unknown_and_mixed_changes_keep_the_full_refresh_path() {
    let (_fixture, mut install, scene, mut doc) = setup();
    let before = doc.snapshot();
    for (section, key, value) in [
        ("Lighting", "Ambient", "0.5"),
        ("Americans", "Color", "Blue"),
        ("GI", "Image", "OTHER"),
        ("VehicleTypes", "1", "OTHER"),
        ("Basic", "MultiplayerOnly", "no"),
        ("Basic", "Player", "Neutral"),
        ("Basic", "UnknownExtension", "1"),
        ("Basic", "DropshipLoadout.Money", "6000"),
        ("Basic", "StartingDropships", "1"),
        ("General", "DropshipCount", "2"),
        ("General", "DropshipUnknownExtension", "1"),
        ("General", "BuildSpeed", "1"),
        ("SCRIPT", "UnknownExtension", "1"),
        ("Extension", "0", "1"),
    ] {
        doc.set_ini("Events", "TRIGGER", Some(b"1,13,0,2".to_vec()))
            .unwrap();
        doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
            .unwrap();
        assert!(
            update_records(
                &scene,
                &before,
                &doc.snapshot(),
                &install,
                Profile::Normal,
                &|| false
            )
            .unwrap()
            .is_none(),
            "{section}/{key}"
        );
        doc.cancel();
    }
    let terrain = doc.terrain([20, 20]).unwrap();
    doc.set(
        Target::Terrain([20, 20]),
        Some(Value::Terrain(ra2_map_document::document::TerrainValue {
            level: 1,
            ..terrain
        })),
    )
    .unwrap();
    let after = doc.snapshot();
    let updated = update_records(&scene, &before, &after, &install, Profile::Normal, &|| {
        false
    })
    .unwrap()
    .unwrap();
    let full = crate::map::load_scene_bytes(
        &mut install,
        "test.map",
        "full".into(),
        after.bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    assert_incremental_matches_full(&updated, &full);
    doc.cancel();
    doc.set(Target::Overlay([20, 20]), Some(Value::Overlay(1, 0)))
        .unwrap();
    let after = doc.snapshot();
    let updated = update_records(&scene, &before, &after, &install, Profile::Normal, &|| {
        false
    })
    .unwrap()
    .unwrap();
    let full = crate::map::load_scene_bytes(
        &mut install,
        "test.map",
        "full".into(),
        after.bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    assert_incremental_matches_full(&updated, &full);
    doc.cancel();
    assert!(
        update_records(
            &scene,
            &before,
            &doc.snapshot(),
            &install,
            Profile::Ion,
            &|| false
        )
        .unwrap()
        .is_none()
    );
    assert!(
        update_records(
            &scene,
            &before,
            &doc.snapshot(),
            &install,
            Profile::Normal,
            &|| true
        )
        .is_err()
    );
}

#[test]
fn resource_or_baseline_changes_disable_visual_reuse() {
    let (_fixture, mut install, scene, mut doc) = setup();
    let before = doc.snapshot();
    let mut revision = (*install.revision).clone();
    revision.resources.push_str("-changed");
    install.revision = Arc::new(revision);
    assert!(
        update_records(
            &scene,
            &before,
            &doc.snapshot(),
            &install,
            Profile::Normal,
            &|| false
        )
        .unwrap()
        .is_none()
    );
    install.revision = scene.revision.clone();
    doc.replace_bytes(
        NewMapOptions {
            width: 21,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        "resize",
    )
    .unwrap();
    assert!(
        update_records(
            &scene,
            &before,
            &doc.snapshot(),
            &install,
            Profile::Normal,
            &|| false
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn mission_and_object_edits_rebuild_objects_without_reusing_the_whole_visual() {
    let (_fixture, mut install, scene, mut doc) = setup();
    let before = doc.snapshot();
    let (id, record) = doc
        .records()
        .into_iter()
        .find(|(_, record)| record.section == "Units")
        .unwrap();
    doc.set(
        Target::Record(id),
        Some(Value::Record(record.moved([21, 20]).unwrap())),
    )
    .unwrap();
    doc.set_ini("Events", "TRIGGER", Some(b"1,13,0,2".to_vec()))
        .unwrap();
    doc.commit("mixed edit");
    let attempt = update_records_planned(
        &scene,
        &before,
        &doc.snapshot(),
        &install,
        Profile::Normal,
        &|| false,
    )
    .unwrap();
    assert_eq!(attempt.plan.kind, SceneUpdateKind::RecordsOnly);
    assert_eq!(attempt.plan.record_targets, 1);
    assert_eq!(attempt.plan.other_targets, 1);
    assert_eq!(attempt.plan.fallback_reason, None);
    let updated = attempt.scene.unwrap();
    assert!(!Arc::ptr_eq(&updated.visual, &scene.visual));
    assert!(Arc::ptr_eq(&updated.images, &scene.images));
    assert!(Arc::ptr_eq(&updated.terrain, &scene.terrain));
    let full = crate::map::load_scene_bytes(
        &mut install,
        "test.map",
        "full".into(),
        doc.snapshot().bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    assert_eq!(
        updated
            .visual
            .raster(scene.bounds, [80, 80], Default::default())
            .unwrap(),
        full.visual
            .raster(scene.bounds, [80, 80], Default::default())
            .unwrap()
    );
}

#[test]
fn explicit_update_plan_reports_scope_and_rejects_unknown_mixed_targets() {
    let (_fixture, install, scene, mut doc) = setup();
    let before = doc.snapshot();
    let (id, record) = doc
        .records()
        .into_iter()
        .find(|(_, record)| record.section == "Units")
        .unwrap();
    doc.set(
        Target::Record(id),
        Some(Value::Record(record.moved([21, 20]).unwrap())),
    )
    .unwrap();
    doc.set_ini("UnknownExtension", "Opaque", Some(b"kept".to_vec()))
        .unwrap();
    doc.commit("record and unknown field");
    let attempt = update_records_planned(
        &scene,
        &before,
        &doc.snapshot(),
        &install,
        Profile::Normal,
        &|| false,
    )
    .unwrap();
    assert!(attempt.scene.is_none());
    assert_eq!(attempt.plan.kind, SceneUpdateKind::FullReload);
    assert_eq!(attempt.plan.record_targets, 1);
    assert_eq!(attempt.plan.other_targets, 1);
    assert_eq!(
        attempt.plan.fallback_reason,
        Some("unknown_or_unsafe_ini_target")
    );
    assert!(attempt.serialized_bytes.is_some());

    let mut doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    let before = doc.snapshot();
    let terrain = doc.terrain([20, 20]).unwrap();
    doc.set(
        Target::Terrain([20, 20]),
        Some(Value::Terrain(ra2_map_document::document::TerrainValue {
            level: terrain.level.saturating_add(1),
            ..terrain
        })),
    )
    .unwrap();
    doc.set_ini("UnknownExtension", "Opaque", Some(b"kept".to_vec()))
        .unwrap();
    doc.commit("terrain and unknown field");
    let attempt = update_records_planned(
        &scene,
        &before,
        &doc.snapshot(),
        &install,
        Profile::Normal,
        &|| false,
    )
    .unwrap();
    assert!(attempt.scene.is_none());
    assert_eq!(attempt.plan.kind, SceneUpdateKind::FullReload);
    assert_eq!(
        attempt.plan.fallback_reason,
        Some("terrain_mixed_with_ini_or_unknown_target")
    );
}

#[test]
fn terrain_refresh_reuses_light_only_when_projected_heights_match() {
    let (_fixture, mut install, scene, mut doc) = setup();
    let before = doc.snapshot();
    doc.set(Target::Overlay([20, 20]), Some(Value::Overlay(1, 0)))
        .unwrap();
    doc.commit("overlay without height change");
    let after = doc.snapshot();
    let attempt =
        update_records_planned(&scene, &before, &after, &install, Profile::Normal, &|| {
            false
        })
        .unwrap();
    assert_eq!(attempt.plan.kind, SceneUpdateKind::TerrainDelta);
    assert_eq!(attempt.plan.overlay_targets, 1);
    assert_eq!(attempt.plan.candidate_bounds, Some([[20, 20], [20, 20]]));
    let updated = attempt.scene.unwrap();
    assert!(updated.refresh_metrics.source_parse_ms >= 0.);
    assert_eq!(
        updated.refresh_metrics.resolved_cells,
        scene.refresh_metrics.resolved_cells
    );
    assert_eq!(
        updated.refresh_metrics.projected_cells,
        scene.refresh_metrics.projected_cells
    );
    assert_eq!(
        updated.refresh_metrics.reused_pick_buckets,
        updated.refresh_metrics.pick_buckets
    );
    assert_eq!(updated.refresh_metrics.rebuilt_pick_buckets, 0);
    assert_eq!(
        attempt.plan.changed_projection_cells,
        updated.refresh_metrics.changed_projection_cells
    );

    assert!(updated.visual.light_is_shared(&scene.visual));
    assert!(!Arc::ptr_eq(&updated.visual, &scene.visual));
    assert!(!Arc::ptr_eq(&updated.terrain, &scene.terrain));

    let full = crate::map::load_scene_bytes(
        &mut install,
        "test.map",
        "full".into(),
        after.bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    assert_eq!(
        updated
            .visual
            .raster(scene.bounds, [80, 80], Default::default())
            .unwrap(),
        full.visual
            .raster(scene.bounds, [80, 80], Default::default())
            .unwrap()
    );
}

#[test]
fn terrain_refresh_matches_full_load_through_cliff_history_and_object_heights() {
    let (_fixture, mut install, initial, mut doc) = setup_with(Fixture::with_authoring());
    let before = doc.snapshot();
    // Low-level terrain edits can change the ground under an existing record.
    // Generate the cliff footprint without the authoring tool's occupancy guard.
    let mut planning = MapDocument::new(doc.base.clone());
    let ids: Vec<_> = planning
        .record_iter()
        .filter(|(_, r)| r.section == "Units")
        .map(|(id, _)| id)
        .collect();
    for id in ids {
        planning.set(Target::Record(id), None).unwrap();
    }
    let plan = crate::cliff_authoring::reshape(
        &planning,
        &initial,
        crate::cliff_tools::rectangle([17, 17], [24, 24]),
        0,
        false,
    )
    .unwrap();
    assert!(!plan.cliffs.is_empty());
    plan.apply(&mut doc).unwrap();
    doc.commit("cliff");
    let after = doc.snapshot();
    let mut scene = initial.clone();
    let mut previous = before;
    for step in 0..4 {
        if step == 1 {
            assert!(doc.undo());
        }
        if step == 2 {
            assert!(doc.redo());
        }
        if step == 3 {
            doc.set(Target::Overlay([20, 20]), Some(Value::Overlay(1, 0)))
                .unwrap();
            let r = doc
                .record_iter()
                .find(|(_, r)| r.section == "Units")
                .unwrap();
            let (id, r) = (r.0, r.1.moved([21, 20]).unwrap());
            doc.set(Target::Record(id), Some(Value::Record(r))).unwrap();
            doc.commit("overlay and object");
        }
        let next = doc.snapshot();
        let updated = update_records(&scene, &previous, &next, &install, Profile::Normal, &|| {
            false
        })
        .unwrap()
        .unwrap();
        assert_eq!(
            updated.visual.light_is_shared(&scene.visual),
            step == 3,
            "light reuse follows the projected cell heights"
        );
        assert!(Arc::ptr_eq(&updated.catalog, &initial.catalog));
        assert!(Arc::ptr_eq(&updated.sprites, &initial.sprites));
        assert!(Arc::ptr_eq(
            &updated.mission_definitions,
            &initial.mission_definitions
        ));
        assert!(!updated.resolved_terrain_is_shared(&scene));
        assert!(!Arc::ptr_eq(&updated.terrain, &scene.terrain));
        assert_ne!(updated.cells.as_ptr(), scene.cells.as_ptr());
        if step == 0 {
            assert!(updated.refresh_metrics.rebuilt_pick_buckets > 0);
            assert!(updated.refresh_metrics.reused_pick_buckets > 0);
        }
        let mut shared_images = 0;
        for (key, image) in updated.images.iter() {
            if let Some(previous_image) = scene.images.get(key) {
                assert!(
                    Arc::ptr_eq(image, previous_image),
                    "unchanged decoded TMP image {key:?} should be shared"
                );
                shared_images += 1;
            }
        }
        assert!(shared_images > 0, "fixture must exercise TMP pixel reuse");
        assert!(updated.visual.reused_surfaces > 0);
        let full = crate::map::load_scene_bytes(
            &mut install,
            "test.map",
            "full".into(),
            next.bytes().unwrap(),
            Instant::now(),
        )
        .unwrap();
        assert_eq!(updated.bounds, full.bounds);
        assert_eq!(updated.source.bytes(), full.source.bytes());
        assert_eq!(updated.cells.len(), full.cells.len());
        for (a, b) in updated.cells.iter().zip(&full.cells) {
            assert_eq!(
                (
                    a.rx, a.ry, a.z, a.tile_id, a.sub_tile, a.variant, a.screen_x, a.screen_y
                ),
                (
                    b.rx, b.ry, b.z, b.tile_id, b.sub_tile, b.variant, b.screen_x, b.screen_y
                )
            );
            let point = egui::pos2(a.screen_x + 2., a.screen_y + 0.5);
            assert_eq!(updated.pick(point), full.pick(point));
        }
        for options in [
            crate::visual::ViewOptions::default(),
            crate::visual::ViewOptions {
                framework: true,
                ..Default::default()
            },
            crate::visual::ViewOptions {
                lighting: false,
                ..Default::default()
            },
        ] {
            assert_eq!(
                updated
                    .visual
                    .raster(full.bounds, [320, 320], options)
                    .unwrap(),
                full.visual
                    .raster(full.bounds, [320, 320], options)
                    .unwrap(),
                "step {step}"
            );
        }
        if step == 0 {
            assert_eq!(updated.source.bytes(), after.bytes().unwrap());
        }
        scene = updated;
        previous = next;
    }
    doc.set_ini("Lighting", "Ambient", Some(b"0.5".to_vec()))
        .unwrap();
    let v = doc.terrain([20, 20]).unwrap();
    doc.set(
        Target::Terrain([20, 20]),
        Some(Value::Terrain(ra2_map_document::document::TerrainValue {
            level: 1,
            ..v
        })),
    )
    .unwrap();
    assert!(
        update_records(
            &scene,
            &previous,
            &doc.snapshot(),
            &install,
            Profile::Normal,
            &|| false
        )
        .unwrap()
        .is_none()
    );
}
