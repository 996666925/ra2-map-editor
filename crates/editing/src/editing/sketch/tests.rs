use super::*;

fn fixture() -> (Editor, MapScene, PathBuf) {
    sized_fixture(40)
}

fn sized_fixture(side: u16) -> (Editor, MapScene, PathBuf) {
    let f = ra2_map_assets::test_support::Fixture::with_joining();
    let mut install = f.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = crate::map::load_scene_bytes(
        &mut install,
        "sketch.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: side,
            height: side,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut e, _, root) = crate::test_support::editor();
    e.attach(&scene);
    e.sketch.active = true;
    e.sketch.radius = 0;
    (e, scene, root)
}

fn stroke(e: &mut Editor, k: Kind, pen: Pen, a: Cell, b: Cell) {
    e.sketch.select(k);
    e.sketch.pen = pen;
    e.sketch_pointer(Some(a), true, true, false);
    e.sketch_pointer(Some(b), false, false, true);
}
fn bytes(e: &Editor) -> Vec<u8> {
    e.document().unwrap().snapshot().bytes().unwrap()
}

#[test]
fn sketch_gestures_are_owned_cancelable_and_layered() {
    let (mut e, scene, root) = fixture();
    let before = bytes(&e);
    let a = [32, 32];
    e.sketch_pointer(Some(a), false, true, false);
    e.sketch_pointer(Some(a), false, false, true);
    assert!(e.sketch.is_empty());
    e.sketch_pointer(Some(a), true, true, false);
    assert!(e.gesture_active());
    assert!(e.cancel_active(&scene));
    e.sketch_pointer(Some(a), false, false, true);
    assert!(e.sketch.is_empty());
    e.sketch.pen = Pen::Outline;
    e.sketch_pointer(Some(a), true, true, false);
    e.sketch_pointer(Some([36, 32]), false, true, false);
    e.sketch_pointer(Some([36, 36]), false, true, false);
    e.sketch_pointer(Some([32, 36]), false, false, true);
    assert_eq!(e.sketch.counts[0], 25);
    assert_eq!(e.sketch.at([34, 34]), Some(Kind::Water));
    e.sketch.history(false);
    stroke(&mut e, Kind::Water, Pen::Rect, a, [36, 36]);
    stroke(&mut e, Kind::Water, Pen::Brush, [40, 40], [44, 44]);
    assert_eq!(e.sketch.counts[0], 30);
    stroke(&mut e, Kind::Plateau, Pen::Fill, a, a);
    assert_eq!(e.sketch.at([35, 35]), Some(Kind::Plateau));
    assert_eq!(e.sketch.at([41, 41]), Some(Kind::Water));
    stroke(&mut e, Kind::Base, Pen::Line, a, [34, 34]);
    assert_eq!(e.sketch.at(a), Some(Kind::Base));
    stroke(&mut e, Kind::Base, Pen::Erase, a, a);
    assert_eq!(e.sketch.at(a), Some(Kind::Plateau));
    e.sketch.history(false);
    assert_eq!(e.sketch.at(a), Some(Kind::Base));
    e.sketch.history(true);
    stroke(&mut e, Kind::Base, Pen::Sample, a, a);
    assert_eq!(e.sketch.kind, Kind::Plateau);
    e.sketch.replace(Draft::default());
    assert!(e.sketch.is_empty());
    e.sketch.history(false);
    assert_eq!(e.sketch.at(a), Some(Kind::Plateau));
    assert_eq!(before, bytes(&e));
    assert!(!e.dirty());
    e.attach(&scene);
    assert!(!e.sketch.active && e.sketch.is_empty());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_save_reuses_opened_and_saved_paths_until_save_as_or_map_change() {
    let (mut e, scene, root) = fixture();
    let first = root.join("草图.json");
    let copy = root.join("副本.json");
    let at = [32, 32];
    let no_dialog = |_: Option<&Path>| -> Option<PathBuf> { panic!("unexpected save dialog") };
    stroke(&mut e, Kind::Water, Pen::Brush, at, at);
    e.save_sketch_with(false, |current| {
        assert!(current.is_none());
        Some(first.clone())
    });
    assert!(!e.sketch.dirty());
    stroke(&mut e, Kind::Land, Pen::Brush, at, at);
    e.save_sketch_with(false, no_dialog);
    let original = std::fs::read(&first).unwrap();
    assert_eq!(
        original,
        e.sketch.draft.encode(e.document().unwrap()).unwrap()
    );

    e.attach(&scene);
    assert!(e.sketch.file.is_none());
    e.sketch.active = true;
    e.load_sketch_path(first.clone()).unwrap();
    stroke(&mut e, Kind::Plateau, Pen::Brush, at, at);
    e.save_sketch_with(false, no_dialog);
    let updated = std::fs::read(&first).unwrap();
    assert_ne!(original, updated);
    assert!(!e.sketch.dirty());
    e.save_sketch_with(true, |current| {
        assert_eq!(current, Some(first.as_path()));
        Some(copy.clone())
    });
    assert_eq!(std::fs::read(&copy).unwrap(), updated);
    stroke(&mut e, Kind::Water, Pen::Brush, at, at);
    e.save_sketch_with(false, no_dialog);
    assert_eq!(std::fs::read(&first).unwrap(), updated);
    assert_ne!(std::fs::read(&copy).unwrap(), updated);
    e.load_sketch_path(first.clone()).unwrap();
    e.sketch.history(false);
    assert_eq!(e.sketch.at(at), Some(Kind::Plateau));
    assert!(!e.sketch.dirty());
    assert!(e.sketch.undo.is_empty() && e.sketch.redo.is_empty());
    e.load_sketch_bytes(&original).unwrap();
    assert!(e.sketch.file.is_none());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_cancel_or_failed_io_preserves_the_save_target_and_unsaved_edits() {
    let (mut e, _, root) = fixture();
    let path = root.join("original.json");
    let invalid = root.join("invalid.json");
    std::fs::write(&path, e.sketch.draft.encode(e.document().unwrap()).unwrap()).unwrap();
    std::fs::write(&invalid, b"invalid").unwrap();
    e.load_sketch_path(path.clone()).unwrap();
    stroke(&mut e, Kind::Water, Pen::Brush, [32, 32], [32, 32]);
    let target = e.sketch.file.clone();
    assert!(e.load_sketch_path(invalid).is_err());
    assert!(!e.sketch.undo.is_empty());
    e.save_sketch_with(true, |_| None);
    assert_eq!(e.sketch.file, target);
    assert!(e.sketch.dirty());
    e.save_sketch_with(true, |_| Some(root.join("missing").join("draft.json")));
    assert!(e.sketch.error_message().is_some());
    assert_eq!(e.sketch.file, target);
    assert!(e.sketch.dirty());
    std::fs::write(&path, b"external edit").unwrap();
    e.save_sketch_with(false, |_| panic!("unexpected save dialog"));
    assert!(e.sketch.error_message().is_some());
    assert!(e.sketch.dirty());
    assert_eq!(std::fs::read(&path).unwrap(), b"external edit");
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_file_preserves_overlapping_layers_ordered_roads_and_rejects_invalid_coordinates() {
    let (mut e, _, root) = fixture();
    stroke(&mut e, Kind::Water, Pen::Rect, [30, 30], [38, 38]);
    stroke(&mut e, Kind::Base, Pen::Brush, [31, 31], [32, 32]);
    stroke(&mut e, Kind::Paved, Pen::Line, [45, 35], [25, 35]);
    let doc = e.document().unwrap();
    let data = e.sketch.draft.encode(doc).unwrap();
    let restored = Draft::decode(doc, &data).unwrap();
    assert_eq!(restored.paint, e.sketch.draft.paint);
    assert_eq!(restored.roads, e.sketch.draft.roads);
    let mut bad: serde_json::Value = serde_json::from_slice(&data).unwrap();
    bad["cells"][0][0] = serde_json::json!([0, 0]);
    assert!(Draft::decode(doc, &serde_json::to_vec(&bad).unwrap()).is_err());
    stroke(&mut e, Kind::Paved, Pen::Erase, [34, 35], [34, 35]);
    assert_eq!(e.sketch.at([34, 35]), Some(Kind::Water));
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_image_samples_follow_the_displayed_map_and_can_be_undone() {
    let (mut e, scene, root) = fixture();
    let path = root.join("reference.png");
    image::RgbaImage::from_fn(16, 16, |x, _| {
        if x < 8 {
            image::Rgba([20, 65, 220, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    })
    .save(&path)
    .unwrap();
    let ctx = egui::Context::default();
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |_| {
        let image = files::Reference::load(&ctx, &scene, &path).unwrap();
        assert_eq!(image.colors.len(), 1);
        e.sketch.record(image.mapped(), None);
    });
    assert!(
        e.sketch.counts[0] > scene.cells.len() / 3
            && e.sketch.counts[0] < scene.cells.len() * 2 / 3
    );
    assert!(e.sketch.draft.paint.values().all(|k| *k == Kind::Water));
    e.sketch.history(false);
    assert!(e.sketch.is_empty());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_tracks_saved_history_branches_and_includes_visible_notes() {
    let (mut e, scene, root) = fixture();
    assert!(!e.sketch.dirty() && !e.sketch.has_visible_marks());
    stroke(&mut e, Kind::Base, Pen::Rect, [30, 30], [35, 35]);
    assert!(e.sketch.dirty() && e.sketch.has_visible_marks());
    assert_eq!(
        e.sketch_snapshot(&scene, None, None).unwrap()["legend"][0]["layer"],
        "Notes"
    );
    e.sketch.visible[3] = false;
    e.sketch.saved_id = e.sketch.current_id;
    e.sketch.select(Kind::Paved);
    assert_eq!(e.sketch.pen, Pen::Line);
    e.sketch.select(Kind::Water);
    assert_eq!(e.sketch.pen, Pen::Rect);
    stroke(&mut e, Kind::Water, Pen::Rect, [30, 30], [35, 35]);
    assert!(e.sketch.has_visible_marks());
    e.sketch.visible[0] = false;
    assert!(!e.sketch.has_visible_marks());
    e.sketch.history(false);
    assert!(!e.sketch.dirty());
    e.sketch.history(true);
    assert!(e.sketch.dirty());
    e.sketch.history(false);
    e.sketch.history(false);
    stroke(&mut e, Kind::Forbidden, Pen::Rect, [30, 30], [35, 35]);
    assert!(e.sketch.dirty());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_large_fill_and_trace_preserve_history() {
    let (mut e, scene, root) = sized_fixture(160);
    let start = Instant::now();
    stroke(&mut e, Kind::Land, Pen::Fill, [160, 160], [160, 160]);
    let fill = start.elapsed();
    assert_eq!(e.sketch.counts[0], scene.cells.len());
    let path = root.join("reference.png");
    image::RgbaImage::from_pixel(512, 512, image::Rgba([20, 65, 220, 255]))
        .save(&path)
        .unwrap();
    let ctx = egui::Context::default();
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |_| {
        let image = files::Reference::load(&ctx, &scene, &path).unwrap();
        let start = Instant::now();
        e.sketch.record(image.mapped(), None);
        eprintln!(
            "sketch: {} cells, fill {fill:?}, trace + record {:?}",
            scene.cells.len(),
            start.elapsed()
        );
        assert_eq!(e.sketch.at([160, 160]), Some(Kind::Water));
        e.sketch.history(false);
        assert_eq!(e.sketch.at([160, 160]), Some(Kind::Land));
    });
    e.sketch.history(false);
    assert!(e.sketch.is_empty() && !e.sketch.dirty());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_styles_round_trip_without_repainting_or_changing_map() {
    let (mut e, scene, root) = fixture();
    stroke(&mut e, Kind::Water, Pen::Rect, [26, 26], [49, 49]);
    let map_before = bytes(&e);
    let doc = e.document().unwrap();
    let original = e.sketch.draft.encode(doc).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&original).unwrap();
    assert!(json.get("palette").is_none());
    json["palette"] = serde_json::json!({
        "water": {"name":"深水湖","color":[33,96,200]},
        "height": {"name":"平原","color":[90,114,87]},
        "land":{"name":"浅岸"}
    });
    let data = serde_json::to_vec(&json).unwrap();
    let styled = Draft::decode(doc, &data).unwrap();
    let encoded = styled.encode(doc).unwrap();
    let loaded = Draft::decode(doc, &encoded).unwrap();
    assert_eq!(loaded.palette, styled.palette);
    json["palette"]["water"]["name"] = serde_json::json!("x".repeat(25));
    assert!(Draft::decode(doc, &serde_json::to_vec(&json).unwrap()).is_err());
    e.sketch.saved_id = e.sketch.current_id;
    let before = e.sketch.counts;
    e.sketch.replace(loaded);
    assert!(e.sketch.dirty());
    assert_eq!(e.sketch.counts, before);
    assert_eq!(e.sketch.at([37, 37]), Some(Kind::Water));
    let p = &e.sketch.draft.palette;
    assert_eq!(p.name(Kind::Water), "深水湖");
    assert_eq!(p.color(Kind::Water), Color32::from_rgb(33, 96, 200));
    assert_eq!(p.color(Kind::Land), Kind::Land.color());
    assert_eq!(p.color(Kind::Height(12)), p.color(Kind::Height(4)));
    assert_eq!(p.description(Kind::Height(12)), "平原 12");
    assert_eq!(p.color(Kind::Ore), Kind::Ore.color());
    let mask = e.sketch_snapshot(&scene, None, None).unwrap();
    assert_eq!(mask["legend"][0]["name"], "深水湖");
    assert_eq!(mask["legend"][0]["color"], "#2160C8");
    assert_eq!(bytes(&e), map_before);
    e.sketch.history(false);
    assert!(!e.sketch.dirty());
    assert_eq!(
        original,
        e.sketch.draft.encode(e.document().unwrap()).unwrap()
    );
    e.sketch.history(true);
    assert_eq!(e.sketch.draft.palette, styled.palette);
    e.sketch
        .replace(Draft::decode(e.document().unwrap(), &original).unwrap());
    assert!(e.sketch.draft.palette.is_default());
    assert_ne!(
        e.sketch.draft.palette.color(Kind::Height(12)),
        e.sketch.draft.palette.color(Kind::Height(4))
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_agent_mask_respects_layers_and_snapshot_identity() {
    use base64::Engine;
    let (mut e, scene, root) = fixture();
    let before = bytes(&e);
    assert!(e.sketch_snapshot(&scene, None, None).is_err());
    let start = [32, 32];
    stroke(&mut e, Kind::Water, Pen::Rect, start, [34, 34]);
    stroke(&mut e, Kind::Dirt, Pen::Line, start, [34, 32]);
    stroke(&mut e, Kind::Base, Pen::Brush, start, start);
    let data = e.sketch_snapshot(&scene, None, None).unwrap();
    let id = data["sketch_id"].as_str().unwrap();
    assert_eq!(data["legend"][0]["cells"], 9);
    assert_eq!(data["legend"][0]["surface"], "water");
    assert!(data["legend"][1].get("surface").is_none());
    assert_eq!(data["legend"][0]["occluded_cells"], 3);
    let pixel = |j: &serde_json::Value, at: Cell| {
        let png = base64::engine::general_purpose::STANDARD
            .decode(j["image"]["data"].as_str().unwrap())
            .unwrap();
        let img = image::load_from_memory(&png).unwrap().into_rgba8();
        let bounds = scene
            .cells
            .iter()
            .map(|c| crate::flat_view::position([c.rx, c.ry]))
            .fold(egui::Rect::NOTHING, |b, c| {
                b.union(egui::Rect::from_center_size(c, egui::vec2(60., 30.)))
            });
        let uv = (crate::flat_view::position(at) - bounds.min) / bounds.size();
        img.get_pixel(
            (uv.x * img.width() as f32) as u32,
            (uv.y * img.height() as f32) as u32,
        )
        .0
    };
    assert_eq!(pixel(&data, start), Kind::Base.color().to_array());
    assert_eq!(pixel(&data, [33, 32]), Kind::Dirt.color().to_array());
    assert_eq!(pixel(&data, [32, 33]), Kind::Water.color().to_array());
    assert_eq!(pixel(&data, [35, 33]), [0; 4]);
    let mask = e.sketch_snapshot(&scene, Some("g1"), Some(id)).unwrap();
    assert_eq!(pixel(&mask, start), Kind::Water.color().to_array());
    assert_eq!(mask["legend"].as_array().unwrap().len(), 1);
    e.sketch.visible[0] = false;
    assert!(e.sketch_snapshot(&scene, None, Some(id)).is_err());
    assert!(e.sketch_snapshot(&scene, Some("g1"), None).is_err());
    assert_eq!(
        e.sketch_snapshot(&scene, None, None).unwrap()["legend"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(bytes(&e), before);
    assert!(!e.dirty());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_custom_region_survives_file_sampling_and_undo() {
    let (mut e, scene, root) = fixture();
    let kind = Kind::Custom(13);
    let doc = e.document().unwrap();
    let mut file: serde_json::Value =
        serde_json::from_slice(&e.sketch.draft.encode(doc).unwrap()).unwrap();
    file["version"] = serde_json::json!(1);
    assert!(Draft::decode(doc, &serde_json::to_vec(&file).unwrap()).is_ok());
    file["version"] = serde_json::json!(2);
    file["cells"] = serde_json::json!([[[35,35],{"Custom":13}]]);
    assert!(Draft::decode(doc, &serde_json::to_vec(&file).unwrap()).is_err());
    file["palette"] = serde_json::json!({"custom":{"13":{"name":"盐湖","detail":"边缘有白色结晶","color":[33,211,222]}},"brief":"无缝拼接"});
    let draft = Draft::decode(doc, &serde_json::to_vec(&file).unwrap()).unwrap();
    assert_eq!(draft.palette.surface(kind), palette::Surface::Land);
    file["palette"]["custom"]["13"]["surface"] = serde_json::json!("water");
    let draft = Draft::decode(doc, &serde_json::to_vec(&file).unwrap()).unwrap();
    let loaded = Draft::decode(doc, &draft.encode(doc).unwrap()).unwrap();
    assert_eq!(loaded.palette.surface(kind), palette::Surface::Water);
    e.sketch.replace(loaded);
    stroke(&mut e, Kind::Water, Pen::Sample, [35, 35], [35, 35]);
    assert_eq!(e.sketch.kind, kind);
    let mask = e.sketch_snapshot(&scene, Some("custom-13"), None).unwrap();
    assert_eq!(mask["legend"][0]["description"], "边缘有白色结晶");
    assert_eq!(mask["legend"][0]["color"], "#21D3DE");
    assert_eq!(mask["legend"][0]["surface"], "water");
    assert_eq!(mask["brief"], "无缝拼接");
    e.sketch.history(false);
    assert_eq!(e.sketch.kind, Kind::Water);
    e.sketch.history(true);
    assert_eq!(e.sketch.at([35, 35]), Some(kind));
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_height_rules_share_corners_and_reject_stale_or_impossible_targets() {
    use ra2_map_scene::flatten_tools::RAMPS;
    use serde_json::json;
    let (mut e, scene, root) = fixture();
    let initial = bytes(&e);
    let mut data = json!({"version":2,"size":[40,40],"roads":[],
        "cells":[[[32,32],"Land"],[[33,32],{"Custom":2}]],
        "palette":{"land":{"elevation":{"mode":"relative","value":-1}},"custom":{"2":{"name":"rock","color":[1,2,3],"elevation":{"mode":"fixed","value":4}}}}});
    e.load_sketch_bytes(&serde_json::to_vec(&data).unwrap())
        .unwrap();
    let id = e.sketch_revision(&scene).unwrap();
    let draft = e.sketch.draft.encode(e.document().unwrap()).unwrap();
    let loaded = Draft::decode(e.document().unwrap(), &draft).unwrap();
    assert_eq!(loaded.palette, e.sketch.draft.palette);
    let ground = e.sketch_ground(&scene, &id).unwrap();
    let plan = ground.solve(e.document().unwrap(), &scene).unwrap();
    assert_eq!(plan[&[32, 32]].terrain.level, 3);
    assert_eq!(plan[&[32, 32]].slope, 1);
    assert_eq!(plan[&[33, 32]].terrain.level, 4);
    let corner = |at: Cell, i: usize| {
        plan.get(&at)
            .map_or(4, |g| g.terrain.level + RAMPS[g.slope as usize][i])
    };
    for &[x, y] in plan.keys() {
        for (i, j) in [(1, 0), (2, 3)] {
            assert_eq!(corner([x, y], i), corner([x + 1, y], j));
        }
        for (i, j) in [(3, 0), (2, 1)] {
            assert_eq!(corner([x, y], i), corner([x, y + 1], j));
        }
    }
    data["palette"]["land"]["surface"] = json!("water");
    e.load_sketch_bytes(&serde_json::to_vec(&data).unwrap())
        .unwrap();
    let water = e
        .sketch_ground(&scene, &e.sketch_revision(&scene).unwrap())
        .unwrap();
    assert!(water.water_regions.contains("g2"));
    assert!(water.solve(e.document().unwrap(), &scene).is_err());
    e.sketch.history(false);
    assert_eq!(
        e.sketch.draft.palette.surface(Kind::Land),
        palette::Surface::Land
    );
    data["palette"]["land"]["surface"] = json!("land");
    data["palette"]["custom"]["2"]["elevation"]["value"] = json!(7);
    e.load_sketch_bytes(&serde_json::to_vec(&data).unwrap())
        .unwrap();
    assert!(e.sketch_ground(&scene, &id).is_err());
    let id = e.sketch_revision(&scene).unwrap();
    assert!(
        e.sketch_ground(&scene, &id)
            .unwrap()
            .solve(e.document().unwrap(), &scene)
            .is_err()
    );
    for n in [-5, 124] {
        data["palette"]["land"]["elevation"]["value"] = json!(n);
        e.load_sketch_bytes(&serde_json::to_vec(&data).unwrap())
            .unwrap();
        assert!(
            e.sketch_ground(&scene, &e.sketch_revision(&scene).unwrap())
                .is_err()
        );
    }
    assert_eq!(bytes(&e), initial);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_relative_height_translates_existing_ramp_and_keep_preserves_it() {
    use ra2_map_scene::flatten_tools::region_surface;
    let (mut e, scene, root) = fixture();
    let at = [32, 32];
    let plan = region_surface(
        e.document().unwrap(),
        &scene,
        &BTreeMap::from([([33, 32], (5, false)), ([33, 33], (5, false))]),
    )
    .unwrap();
    let slope = plan[&at].slope;
    assert_eq!(slope, 1);
    e.edit_document(&scene, "ramp", |doc| {
        for (at, g) in plan {
            doc.set(Target::Terrain(at), Some(Value::Terrain(g.terrain)))?;
        }
        Ok(())
    })
    .unwrap();
    stroke(&mut e, Kind::Land, Pen::Brush, at, at);
    let id = e.sketch_revision(&scene).unwrap();
    let mask = e.sketch_snapshot(&scene, Some("g2"), Some(&id)).unwrap();
    assert_eq!(
        mask["ground_samples"][0],
        serde_json::json!([at, 4, 4, 1, [4, 5, 5, 4]])
    );
    for level in [4, 5, 3] {
        let plan = region_surface(
            e.document().unwrap(),
            &scene,
            &BTreeMap::from([(at, (level, true))]),
        )
        .unwrap();
        assert_eq!(plan[&at].terrain.level, level);
        assert_eq!(plan[&at].slope, slope);
    }
    assert!(
        region_surface(
            e.document().unwrap(),
            &scene,
            &BTreeMap::from([(at, (127, true))])
        )
        .is_err()
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_waypoint_is_preserved_but_never_exempts_a_cell_tag() {
    let (mut e, scene, root) = fixture();
    let at = [32, 32];
    e.edit_document(&scene, "waypoint", |doc| doc.waypoint(0, at))
        .unwrap();
    stroke(&mut e, Kind::Height(5), Pen::Brush, at, at);
    let before = bytes(&e);
    let solve = |e: &Editor| {
        let ground = e.sketch_ground(&scene, &e.sketch_revision(&scene).unwrap())?;
        ground.solve(e.document().unwrap(), &scene)
    };
    assert_eq!(solve(&e).unwrap()[&at].terrain.level, 5);
    assert_eq!(bytes(&e), before);
    e.edit_document(&scene, "cell tag", |doc| {
        let key = ra2_map_document::mission::cell_key(doc, at)?;
        doc.set_ini("CellTags", &key, Some(b"TAG".to_vec()))
    })
    .unwrap();
    let err = solve(&e).err().unwrap();
    assert!(err.to_string().contains("mission_cell_tag"), "{err}");
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_bridges_snap_replace_round_trip_and_erase_independently() {
    let (mut e, scene, root) = fixture();
    let (from, to) = ([32, 30], [32, 40]);
    let cross = [32, 35];
    for kind in BridgeKind::ALL {
        stroke(&mut e, Kind::Bridge(kind), Pen::Line, from, [34, 40]);
        let id = e.sketch_revision(&scene).unwrap();
        let ground = e.sketch_ground(&scene, &id).unwrap();
        assert!(ground.regions.is_empty());
        assert_eq!(ground.bridges, vec![(from, to, kind)]);
        let region = Kind::Bridge(kind).region_id();
        let mask = e.sketch_snapshot(&scene, Some(&region), Some(&id)).unwrap();
        assert_eq!(mask["legend"][0]["surface"], "bridge");
        assert_eq!(mask["bridges"][0]["kind"], serde_json::json!(kind));
        assert_eq!(mask["bridges"][0]["region_id"], region);
        let doc = e.document().unwrap();
        let encoded = e.sketch.draft.encode(doc).unwrap();
        assert_eq!(
            Draft::decode(doc, &encoded).unwrap().roads,
            e.sketch.draft.roads
        );
        let mut bad: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
        bad["roads"][0]["end"] = serde_json::json!([34, 40]);
        assert!(Draft::decode(doc, &serde_json::to_vec(&bad).unwrap()).is_err());
    }
    stroke(
        &mut e,
        Kind::Bridge(BridgeKind::LowWood),
        Pen::Line,
        to,
        from,
    );
    assert_eq!(e.sketch.draft.roads.len(), 1);
    e.sketch.visible[Layer::Roads as usize] = false;
    assert!(
        e.sketch_ground(&scene, &e.sketch_revision(&scene).unwrap())
            .is_err()
    );
    e.sketch.visible[Layer::Roads as usize] = true;
    stroke(&mut e, Kind::Water, Pen::Brush, cross, cross);
    stroke(&mut e, Kind::Paved, Pen::Line, [30, 35], [34, 35]);
    stroke(
        &mut e,
        Kind::Bridge(BridgeKind::LowWood),
        Pen::Erase,
        cross,
        cross,
    );
    assert_eq!(e.sketch.at(cross), Some(Kind::Paved));
    assert_eq!(e.sketch.draft.roads.len(), 1);
    e.sketch.history(false);
    stroke(&mut e, Kind::Paved, Pen::Erase, cross, cross);
    assert_eq!(e.sketch.at(cross), Some(Kind::Bridge(BridgeKind::LowWood)));
    stroke(
        &mut e,
        Kind::Bridge(BridgeKind::LowWood),
        Pen::Erase,
        cross,
        cross,
    );
    assert_eq!(e.sketch.at(cross), Some(Kind::Water));
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_terraces_use_native_cliffs_for_peaks_pits_and_multiple_tiers() {
    let (mut e, scene, root) = sized_fixture(80);
    let before = bytes(&e);
    let doc = e.document().unwrap();
    let ids = scene.palette.tile_ids.unwrap().cliffs;
    let wall = ids.cliff_set.unwrap();
    for height in [8, 0, 9, 12] {
        let cells = cliff_tools::rectangle([67, 67], [79, 79]);
        let goals = cells.iter().map(|&p| (p, (height, false))).collect();
        let surface =
            ra2_map_scene::flatten_tools::sketch_surface(doc, &scene, &goals, &BTreeSet::new())
                .unwrap();
        assert_eq!(surface[&[72, 72]].terrain.level, height);
        assert!(!surface[&[72, 72]].cliff);
        let mut bases = BTreeSet::new();
        for g in surface.values().filter(|g| g.cliff) {
            let v = g.terrain;
            let tile = scene.palette.raw_ids[&v.tile];
            assert!((wall..wall + 40).contains(&tile));
            let meta = scene.palette.templates[&(tile, 0)].cells[v.sub as usize].unwrap();
            bases.insert(v.level - meta.height);
        }
        assert_eq!(
            bases,
            match height {
                0 => BTreeSet::from([0]),
                12 => BTreeSet::from([4, 8]),
                _ => BTreeSet::from([height - 4]),
            }
        );
        assert_eq!(surface.values().any(|v| v.slope != 0), height == 9);
    }
    stroke(&mut e, Kind::Land, Pen::Rect, [61, 61], [85, 85]);
    stroke(&mut e, Kind::Height(8), Pen::Rect, [67, 67], [79, 79]);
    let g = e
        .sketch_ground(&scene, &e.sketch_revision(&scene).unwrap())
        .unwrap();
    let plan = g.solve(e.document().unwrap(), &scene).unwrap();
    assert!(plan.values().any(|g| g.cliff));
    let materials = g.cliff_materials(&scene, &plan).unwrap();
    assert_eq!(materials.keys().copied().collect::<Vec<_>>(), ["g4-8"]);
    assert_eq!(
        materials["g4-8"].values().map(Vec::len).sum::<usize>(),
        plan.values().filter(|g| g.cliff).count()
    );
    assert!(plan.values().all(|g| g.slope == 0));
    assert_eq!(plan[&[63, 63]].terrain.level, 4);
    assert_eq!(bytes(&e), before);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_cliff_repainting_preserves_subtiles_and_rejects_protected_rims() {
    let (mut e, scene, root) = sized_fixture(80);
    stroke(&mut e, Kind::Land, Pen::Rect, [56, 56], [88, 88]);
    stroke(&mut e, Kind::Height(8), Pen::Rect, [64, 64], [80, 80]);
    let g = e
        .sketch_ground(&scene, &e.sketch_revision(&scene).unwrap())
        .unwrap();
    let doc = e.document().unwrap();
    let plan = g.solve(doc, &scene).unwrap();
    let (&rim, _) = plan.iter().find(|(_, c)| c.cliff).unwrap();
    let mut blocked = doc.fork();
    let key = ra2_map_document::mission::cell_key(&blocked, rim).unwrap();
    blocked
        .set_ini("CellTags", &key, Some(b"TAG".to_vec()))
        .unwrap();
    assert!(g.solve(&blocked, &scene).is_err());
    let mut repeat = doc.fork();
    for (&at, v) in &plan {
        repeat
            .set(Target::Terrain(at), Some(Value::Terrain(v.terrain)))
            .unwrap();
    }
    let again = g.solve(&repeat, &scene).unwrap();
    for (&at, v) in plan.iter().filter(|(_, c)| c.cliff) {
        assert!(again[&at].cliff);
        assert_eq!(again[&at].terrain, v.terrain);
    }
    stroke(&mut e, Kind::Height(12), Pen::Rect, [64, 64], [80, 80]);
    let g = e
        .sketch_ground(&scene, &e.sketch_revision(&scene).unwrap())
        .unwrap();
    let double = g.solve(e.document().unwrap(), &scene).unwrap();
    assert_eq!(double[&[72, 72]].terrain.level, 12);
    assert_eq!(double[&[57, 57]].terrain.level, 4);
    assert!(double.values().any(|g| !g.cliff && g.terrain.level == 8));
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}
