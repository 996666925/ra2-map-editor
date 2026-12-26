use super::*;

#[test]
fn explicit_archive_open_ignores_cwd_sidecar_and_reload_observes_replaced_mix() {
    struct Sidecar(std::path::PathBuf);
    impl Drop for Sidecar {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    fn archive(path: &std::path::Path, name: &str, bytes: &[u8]) {
        let mut mix = Vec::new();
        mix.extend_from_slice(&0u32.to_le_bytes());
        mix.extend_from_slice(&1u16.to_le_bytes());
        mix.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        mix.extend_from_slice(&vera20k_core::assets::mix_hash::mix_hash(name).to_le_bytes());
        mix.extend_from_slice(&0u32.to_le_bytes());
        mix.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        mix.extend_from_slice(bytes);
        if path.exists() {
            // Keep any mapped backing file until the fixture is cleaned up.
            let retired = path.with_extension(ra2_map_mcp::identity("retired-mix"));
            std::fs::rename(path, retired).unwrap();
        }
        std::fs::write(path, mix).unwrap();
    }
    let fixture = crate::test_support::map_loader_fixture();
    let name = format!("loader-{}.map", ra2_map_mcp::identity("archive"));
    let sidecar = std::env::current_dir()
        .unwrap()
        .join(format!("{name}.assets.json"));
    use std::io::Write;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&sidecar)
        .unwrap()
        .write_all(b"invalid JSON that must never be read")
        .unwrap();
    let _sidecar = Sidecar(sidecar);
    let loader = MapLoader::new(egui::Context::default()).unwrap();
    for (generation, title) in [(1, "First archive"), (2, "Replaced archive")] {
        let bytes = ra2_map_document::new_map::NewMapOptions {
            title: title.into(),
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        archive(&fixture.0.join("localmd.mix"), &name, &bytes);
        loader
            .request_input(
                generation,
                fixture.0.clone(),
                MapInput::Archive { name: name.clone() },
            )
            .unwrap();
        let loaded = loader
            .results
            .recv_timeout(Duration::from_secs(30))
            .unwrap();
        assert!(loaded.resources.is_none());
        let scene = loaded.result.unwrap();
        assert_eq!(scene.source.title, title);
        assert_eq!(scene.source.bytes(), bytes);
        assert_eq!(
            scene.source.input,
            Some(MapInput::Archive { name: name.clone() })
        );
    }
}

#[test]
fn startup_resource_preload_is_reused_by_the_first_map_open() {
    use ra2_map_document::new_map::NewMapOptions;

    let fixture = crate::test_support::map_loader_fixture();
    let path = fixture.0.join("preloaded.map");
    std::fs::write(
        &path,
        NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();

    let loader = MapLoader::new(egui::Context::default()).unwrap();
    loader.preload_resources(fixture.0.clone()).unwrap();
    let preload = loader
        .preload_results
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    assert_eq!(preload.directory, fixture.0);
    assert!(preload.result.is_ok());

    loader
        .request(1, fixture.0.clone(), path.to_string_lossy().into_owned())
        .unwrap();
    let loaded = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    assert!(loaded.result.is_ok());
    assert!(loaded.timings.preloaded_install_reused);
}

#[test]
fn map_request_cancels_a_pending_startup_resource_preload() {
    use ra2_map_document::new_map::NewMapOptions;

    let fixture = crate::test_support::map_loader_fixture();
    let path = fixture.0.join("priority.map");
    std::fs::write(
        &path,
        NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();

    let loader = MapLoader::new(egui::Context::default()).unwrap();
    loader.preload_resources(fixture.0.clone()).unwrap();
    loader
        .request(1, fixture.0.clone(), path.to_string_lossy().into_owned())
        .unwrap();
    let loaded = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    assert!(loaded.result.is_ok());
    assert!(!loaded.timings.preloaded_install_reused);
    assert!(matches!(
        loader.preload_results.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
}

#[test]
fn latest_preload_survives_a_queued_map_request_that_was_cancelled() {
    let fixture = crate::test_support::map_loader_fixture();
    let loader = MapLoader::new(egui::Context::default()).unwrap();
    loader.preload_resources(fixture.0.clone()).unwrap();
    loader
        .request(
            1,
            fixture.0.clone(),
            fixture
                .0
                .join("cancelled.map")
                .to_string_lossy()
                .into_owned(),
        )
        .unwrap();
    loader.cancel(2);
    loader.preload_resources(fixture.0.clone()).unwrap();

    let preload = loader
        .preload_results
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    assert_eq!(preload.directory, fixture.0);
    assert!(preload.result.is_ok());
    assert!(loader.results.try_recv().is_err());
}

#[test]
fn failed_startup_preload_does_not_block_a_later_map_open() {
    use ra2_map_document::new_map::NewMapOptions;

    let fixture = crate::test_support::map_loader_fixture();
    let path = fixture.0.join("after-preload-error.map");
    std::fs::write(
        &path,
        NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();

    let loader = MapLoader::new(egui::Context::default()).unwrap();
    loader
        .preload_resources(fixture.0.join("missing-game-directory"))
        .unwrap();
    let preload = loader
        .preload_results
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    assert!(preload.result.is_err());

    loader
        .request(1, fixture.0.clone(), path.to_string_lossy().into_owned())
        .unwrap();
    let loaded = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    assert!(loaded.result.is_ok());
    assert!(!loaded.timings.preloaded_install_reused);
}

#[test]
fn interactive_load_publishes_the_map_before_full_sprite_completion() {
    use ra2_map_document::new_map::NewMapOptions;
    let fixture = crate::test_support::map_loader_fixture();
    let path = fixture.0.join("staged.map");
    std::fs::write(
        &path,
        NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();
    let loader = MapLoader::new(egui::Context::default()).unwrap();
    loader
        .request(71, fixture.0.clone(), path.to_string_lossy().into_owned())
        .unwrap();

    let map = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(20))
        .unwrap();
    let scene = map.result.unwrap();
    assert!(!scene.sprites.complete);
    assert!(!scene.refresh_metrics.sprite_palette_complete);
    assert_eq!(scene.refresh_metrics.planned_object_types, 0);
    assert_eq!(scene.refresh_metrics.planned_overlay_frames, 0);

    let completed = loader
        .sprite_results
        .recv_timeout(std::time::Duration::from_secs(20))
        .unwrap();
    assert_eq!(completed.generation, 71);
    let sprites = completed.result.unwrap();
    assert!(sprites.complete);
    assert!(Arc::ptr_eq(&scene.catalog, &completed.catalog));
    // The scene delivered to the UI is an immutable partial palette. The
    // separate completion carries no replacement scene or document snapshot.
    assert!(!scene.sprites.complete);
}

#[test]
fn loadout_edits_keep_unplaced_unit_sprites_through_history() {
    use ra2_map_document::{document::MapDocument, lighting::Profile, new_map::NewMapOptions};
    let fixture = crate::test_support::map_loader_fixture();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[General]\nBuildSpeed=1\n[InfantryTypes]\n0=GI\n[GI]\nName=GI\n",
    )
    .unwrap();
    let path = fixture.0.join("loadout.map");
    let name = path.to_string_lossy().into_owned();
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) =
        ra2_map_document::source::SourceMap::parse(name.clone(), "fixture".into(), bytes).unwrap();
    let mut doc = MapDocument::new(source.edit_base.unwrap());
    doc.set_ini("Basic", "StartingDropships", Some(b"1".to_vec()))
        .unwrap();
    std::fs::write(&path, doc.snapshot().bytes().unwrap()).unwrap();
    let loader = MapLoader::new(egui::Context::default()).unwrap();
    let wait = Duration::from_secs(20);
    loader.request(1, fixture.0.clone(), name.clone()).unwrap();
    let initial = loader.results.recv_timeout(wait).unwrap().result.unwrap();
    let full = loader
        .sprite_results
        .recv_timeout(wait)
        .unwrap()
        .result
        .unwrap();
    assert!(full.get("Infantry", "GI").unwrap().image.is_some());
    let mut doc = MapDocument::new(initial.source.edit_base.as_ref().unwrap().clone());
    doc.set_ini("General", "Dropship1InitialUnits", Some(b"GI".to_vec()))
        .unwrap();
    doc.commit("load cargo");
    for generation in 2..=5 {
        match generation {
            3 => assert!(doc.undo()),
            4 => assert!(doc.redo()),
            5 => {
                doc.set_ini("Basic", "StartingDropships", Some(b"2".to_vec()))
                    .unwrap();
                doc.set_ini("Basic", "AllowableUnits", Some(b"GI".to_vec()))
                    .unwrap();
                doc.set_ini(
                    "General",
                    "DropshipAllowableUnitMaximums",
                    Some(b"2".to_vec()),
                )
                .unwrap();
                doc.commit("fleet and roster");
            }
            _ => {}
        }
        loader
            .preview_profile(
                generation,
                fixture.0.clone(),
                name.clone(),
                doc.snapshot(),
                Profile::Normal,
            )
            .unwrap();
        let result = loader.results.recv_timeout(wait).unwrap();
        let scene = result.result.unwrap();
        assert!(
            Arc::ptr_eq(&full, &scene.sprites),
            "refresh {generation}, plan {:?}, complete={}, GI present={}",
            result.timings.update_plan,
            scene.sprites.complete,
            scene.sprites.get("Infantry", "GI").is_some()
        );
        assert_eq!(scene.source.bytes(), doc.snapshot().bytes().unwrap());
    }
}

#[test]
fn mission_refreshes_reuse_the_worker_visual_across_history_and_then_reload_lighting() {
    use ra2_map_document::{document::MapDocument, lighting::Profile, new_map::NewMapOptions};
    let fixture = crate::test_support::map_loader_fixture();
    let path = fixture.0.join("worker.map");
    std::fs::write(
        &path,
        NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();
    let name = path.to_string_lossy().into_owned();
    let loader = MapLoader::new(egui::Context::default()).unwrap();
    loader.request(1, fixture.0.clone(), name.clone()).unwrap();
    let initial = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(20))
        .unwrap();
    let initial = initial.result.unwrap();
    let mut doc = MapDocument::new(initial.source.edit_base.as_ref().unwrap().clone());
    doc.set_ini("Events", "TRIGGER", Some(b"1,13,0,2".to_vec()))
        .unwrap();
    doc.commit("event");
    for generation in 2..=4 {
        if generation == 3 {
            assert!(doc.undo());
        }
        if generation == 4 {
            assert!(doc.redo());
        }
        loader
            .preview_profile(
                generation,
                fixture.0.clone(),
                name.clone(),
                doc.snapshot(),
                Profile::Normal,
            )
            .unwrap();
        let result = loader
            .results
            .recv_timeout(std::time::Duration::from_secs(20))
            .unwrap();
        assert_eq!(result.preview, Some((doc.id, doc.state_id)));
        assert!(result.timings.incremental_scene);
        assert!(result.timings.visual_reused);
        assert_eq!(
            result.timings.update_plan.as_ref().unwrap().kind,
            ra2_map_scene::work::SceneUpdateKind::MissionOnly
        );
        assert!(
            result
                .timings
                .scene_refresh
                .snapshot_serialize_ms
                .is_finite()
        );
        assert!(result.timings.scene_refresh.source_parse_ms.is_finite());
        assert!(Arc::ptr_eq(
            &result.result.as_ref().unwrap().visual,
            &initial.visual
        ));
        assert_eq!(
            result.result.unwrap().source.bytes(),
            doc.snapshot().bytes().unwrap()
        );
    }
    doc.set_ini("Lighting", "Ambient", Some(b"0.5".to_vec()))
        .unwrap();
    doc.commit("lighting");
    loader
        .preview_profile(5, fixture.0.clone(), name, doc.snapshot(), Profile::Normal)
        .unwrap();
    let result = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(20))
        .unwrap();
    assert!(!result.timings.incremental_scene);
    assert!(!result.timings.visual_reused);
    assert!(!Arc::ptr_eq(
        &result.result.unwrap().visual,
        &initial.visual
    ));
    loader.invalidate_resources();
    loader
        .preview_profile(
            6,
            fixture.0.clone(),
            path.to_string_lossy().into_owned(),
            doc.snapshot(),
            Profile::Normal,
        )
        .unwrap();
    let refreshed = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(20))
        .unwrap();
    assert!(!refreshed.timings.incremental_scene);
    assert!(!refreshed.timings.visual_reused);
    assert!(refreshed.result.is_ok());
}

#[test]
fn worker_error_keeps_latest_generation() {
    let loader = MapLoader::new(egui::Context::default()).unwrap();
    loader
        .request(
            92,
            PathBuf::from("__missing_yr_p1_directory__"),
            "bad.map".into(),
        )
        .unwrap();
    let result = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    assert_eq!(result.generation, 92);
    assert!(result.result.is_err());
}

#[test]
fn failed_map_decode_still_reports_elapsed_refresh_time() {
    let fixture = crate::test_support::map_loader_fixture();
    let path = fixture.0.join("malformed.map");
    std::fs::write(&path, b"[Basic]\nName=broken\n").unwrap();
    let loader = MapLoader::new(egui::Context::default()).unwrap();
    loader
        .request(93, fixture.0.clone(), path.to_string_lossy().into_owned())
        .unwrap();
    let result = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(20))
        .unwrap();
    assert!(result.result.is_err());
    assert!(result.timings.decode_ms.is_finite());
    assert!(result.timings.decode_ms > 0.);
    assert!(result.timings.total_ms >= result.timings.decode_ms);
}

#[test]
fn superseded_worker_does_not_publish_a_stale_load() {
    use std::sync::{Mutex, atomic::AtomicBool};
    let ctx = egui::Context::default();
    let (entered_tx, entered) = mpsc::channel();
    let (release_tx, release) = mpsc::channel();
    let release = Mutex::new(release);
    let first = AtomicBool::new(true);
    // Gate the first worker at a real progress notification, before the load.
    // Requesting a second generation must not wait on resource/GPU preparation.
    ctx.set_request_repaint_callback(move |_| {
        if first.swap(false, Ordering::AcqRel) {
            entered_tx.send(()).unwrap();
            release
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
        }
    });
    let loader = MapLoader::new(ctx).unwrap();
    loader
        .request(
            1,
            PathBuf::from("__p1_missing_install_first__"),
            "old.map".into(),
        )
        .unwrap();
    entered
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    loader
        .request(
            2,
            PathBuf::from("__p1_missing_install_second__"),
            "new.map".into(),
        )
        .unwrap();
    release_tx.send(()).unwrap();
    let result = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert_eq!(result.generation, 2);
    assert!(result.result.is_err());
    assert!(
        loader.results.try_recv().is_err(),
        "old generation must not be published"
    );
}

#[test]
fn terrain_refreshes_reuse_worker_resources_and_rebuild_geometry_across_history() {
    use ra2_map_document::{
        document::{MapDocument, Target, TerrainValue, Value},
        lighting::Profile,
        new_map::NewMapOptions,
    };
    let fixture = crate::test_support::map_loader_fixture();
    let path = fixture.0.join("terrain-worker.map");
    std::fs::write(
        &path,
        NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();
    let name = path.to_string_lossy().into_owned();
    let loader = MapLoader::new(egui::Context::default()).unwrap();
    loader.request(1, fixture.0.clone(), name.clone()).unwrap();
    let initial = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(20))
        .unwrap()
        .result
        .unwrap();
    let completed = loader
        .sprite_results
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .result
        .unwrap();
    assert!(completed.complete);
    let mut doc = MapDocument::new(initial.source.edit_base.as_ref().unwrap().clone());
    let value = doc.terrain([20, 20]).unwrap();
    doc.set(
        Target::Terrain([20, 20]),
        Some(Value::Terrain(TerrainValue { level: 4, ..value })),
    )
    .unwrap();
    doc.commit("height");
    for generation in 2..=4 {
        if generation == 3 {
            assert!(doc.undo());
        }
        if generation == 4 {
            assert!(doc.redo());
        }
        loader
            .preview_profile(
                generation,
                fixture.0.clone(),
                name.clone(),
                doc.snapshot(),
                Profile::Normal,
            )
            .unwrap();
        let result = loader
            .results
            .recv_timeout(std::time::Duration::from_secs(20))
            .unwrap();
        assert_eq!(result.preview, Some((doc.id, doc.state_id)));
        assert!(result.timings.incremental_scene);
        assert!(!result.timings.visual_reused);
        let update_plan = result.timings.update_plan.as_ref().unwrap();
        assert_eq!(
            update_plan.kind,
            ra2_map_scene::work::SceneUpdateKind::TerrainDelta
        );
        assert_eq!(update_plan.terrain_targets, 1);
        assert_eq!(update_plan.fallback_reason, None);
        assert!(update_plan.changed_projection_cells > 0);
        assert!(result.timings.scene_refresh.resolved_cells > 0);
        assert!(result.timings.scene_refresh.projected_cells > 0);
        assert!(result.timings.scene_refresh.pick_buckets > 0);
        assert!(result.timings.scene_refresh.changed_projection_cells > 0);
        let scene = result.result.unwrap();
        assert!(Arc::ptr_eq(&scene.catalog, &initial.catalog));
        assert!(scene.sprites.complete);
        assert!(Arc::ptr_eq(&scene.sprites, &completed));
        assert!(!scene.resolved_terrain_is_shared(&initial));
        assert_eq!(
            scene
                .cells
                .iter()
                .find(|c| [c.rx, c.ry] == [20, 20])
                .unwrap()
                .z,
            if generation == 3 { value.level } else { 4 }
        );
    }
}

#[test]
fn consecutive_png_imports_refresh_previews_in_the_same_resource_folder() {
    use ra2_map_assets::ui_art::ArtPreview;
    use ra2_map_document::{document::MapDocument, new_map::NewMapOptions};
    use ra2_map_io::ui_image_import::import_image;

    let game = crate::test_support::map_loader_fixture();
    let root = tempfile::tempdir().unwrap();
    let map = root.path().join("mission.yrm");
    let name = map.to_string_lossy().into_owned();
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    std::fs::write(&map, bytes).unwrap();
    let ctx = egui::Context::default();
    let loader = MapLoader::new(ctx.clone()).unwrap();
    loader.request(1, game.0.clone(), name.clone()).unwrap();
    let receive = || {
        loader
            .results
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .result
            .unwrap()
    };
    let initial = receive();
    let doc = MapDocument::new(initial.source.edit_base.as_ref().unwrap().clone());
    let mut imported = Vec::new();
    let mut previous_config = None;
    for generation in [2, 3] {
        let source = root.path().join("透明图标.png");
        let alpha = generation as u8 * 64;
        image::RgbaImage::from_pixel(8, 4, image::Rgba([20, 40, 60, alpha]))
            .save(&source)
            .unwrap();
        let image = import_image(&source, &map, &imported).unwrap();
        imported.push(image.name);
        let config = MapResources::read(&map).unwrap().unwrap();
        if let Some(previous) = previous_config.replace(config.clone()) {
            assert_eq!(previous, config);
            assert_ne!(imported[0], imported[1]);
        }
        loader.invalidate_map_resources();
        loader
            .preview_profile_reusing_base_revision(
                generation,
                game.0.clone(),
                name.clone(),
                doc.snapshot(),
                Default::default(),
            )
            .unwrap();
        let scene = receive();
        let resources = &scene.mission_resources;
        for name in &imported {
            assert!(
                resources.choices["UiArt"]
                    .iter()
                    .any(|(entry, _)| entry == name),
                "missing {name} after import {generation}"
            );
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match resources.ui_art.request(imported.last().unwrap(), &ctx) {
                ArtPreview::Ready(image) => {
                    assert_eq!(image.original_size, [8, 4]);
                    assert_eq!(image.image.pixels()[0].a(), alpha);
                    break;
                }
                ArtPreview::Unavailable => panic!("unavailable after import {generation}"),
                ArtPreview::Pending => {
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }
}

#[test]
fn map_resource_refresh_reuses_base_revision_instead_of_rescanning_game_archives() {
    use ra2_map_assets::map_resources::{MapResources, ResourcePath};
    use ra2_map_document::{document::MapDocument, new_map::NewMapOptions};
    use std::time::Instant;

    let game = crate::test_support::map_loader_fixture();
    let map_path = game.0.join("refresh.map");
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    std::fs::write(&map_path, &bytes).unwrap();
    let first = game.0.join("first-resource-set");
    let second = game.0.join("second-resource-set");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    std::fs::write(first.join("first.shp"), b"first").unwrap();
    std::fs::write(second.join("second.shp"), b"second").unwrap();
    let mut resources = MapResources {
        directories: vec![ResourcePath::map(&first)],
        ..Default::default()
    };
    resources.write(&map_path).unwrap();

    let loader = MapLoader::new(egui::Context::default()).unwrap();
    let name = map_path.to_string_lossy().into_owned();
    loader.request(1, game.0.clone(), name.clone()).unwrap();
    let initial = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    let initial = initial.result.unwrap();
    let base_revision = initial.revision.clone();
    let doc = MapDocument::new(initial.source.edit_base.as_ref().unwrap().clone());

    resources.directories.push(ResourcePath::map(&second));
    resources.write(&map_path).unwrap();
    loader.invalidate_map_resources();
    loader
        .preview_profile_reusing_base_revision(
            2,
            game.0.clone(),
            name,
            doc.snapshot(),
            Default::default(),
        )
        .unwrap();
    let started = Instant::now();
    let refreshed = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    let elapsed = started.elapsed();
    let timings = refreshed.timings.clone();
    eprintln!(
        "map-resource-only refresh: {:.2} ms resource phase, {:.2} ms end-to-end",
        timings.resources_ms,
        elapsed.as_secs_f64() * 1000.
    );
    let refreshed = refreshed.result.unwrap();
    assert_ne!(refreshed.revision.resources, base_revision.resources);
    assert_eq!(refreshed.revision.schema, base_revision.schema);
    assert!(
        timings.resources_ms < 2_000.,
        "resource refresh took {:.1}s despite unchanged game resources",
        timings.resources_ms / 1000.
    );
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "refresh took {elapsed:?}"
    );
    std::fs::remove_dir_all(game.0.clone()).unwrap();
}
