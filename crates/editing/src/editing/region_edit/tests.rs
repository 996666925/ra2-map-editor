use super::*;
use crate::test_support::{editor, terrain_scene};

#[test]
fn region_ore_values_track_selection_map_rules_and_history() {
    use egui_kittest::kittest::Queryable as _;
    use vera20k_core::rules::ini_parser::IniFile;

    let (mut e, _, root) = editor();
    let mut scene = terrain_scene();
    Arc::make_mut(&mut scene.catalog).rules = IniFile::from_str(
        "[Riparius]\nValue=25\n[Cruentus]\nValue=50\n[Vinifera]\nValue=10\n[Aboreus]\nValue=5\n",
    );
    scene.catalog = scene
        .catalog
        .with_map_ini(&IniFile::from_str("[Cruentus]\nValue=70\n"));
    e.attach(&scene);
    e.activate_tool(Tool::Region);
    let doc = e.session.document.as_mut().unwrap();
    for (x, id, data) in [(20, 102, 4), (21, 27, 3), (22, 146, 2), (23, 166, 1)] {
        doc.set(Target::Overlay([x, 20]), Some(Value::Overlay(id, data)))
            .unwrap();
    }
    doc.commit("ore");
    let bytes = doc.snapshot().bytes().unwrap();
    let check = |e: &mut Editor, total: i64, selected: Option<i64>, parts: &[&str]| {
        let harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size(egui::vec2(290., 900.))
            .build_ui(|ui| e.tool_options(ui, &scene));
        harness.get_by_label(&format!("全图矿产价值：{total}"));
        if let Some(value) = selected {
            harness.get_by_label(&format!("选区矿产价值：{value}"));
        } else {
            assert!(harness.query_by_label_contains("选区矿产价值").is_none());
        }
        for part in ["矿石：100", "宝石：210", "矿石 3：20", "矿石 4：5"] {
            assert_eq!(
                harness.query_by_label(part).is_some(),
                parts.contains(&part)
            );
        }
    };
    check(&mut e, 335, None, &[]);
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    check(&mut e, 335, Some(100), &[]);
    e.pointer(&scene, Some([22, 20]), false, false, true, None);
    check(
        &mut e,
        335,
        Some(330),
        &["矿石：100", "宝石：210", "矿石 3：20"],
    );
    e.gesture.region.op = SelectionOp::Subtract;
    e.pointer(&scene, Some([21, 20]), true, false, true, None);
    e.gesture.region.layers.overlays = false;
    check(&mut e, 335, Some(120), &["矿石：100", "矿石 3：20"]);
    assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), bytes);
    let doc = e.session.document.as_mut().unwrap();
    doc.set(
        Target::Overlay([20, 20]),
        Some(Value::Overlay(NO_OVERLAY_ID, 0)),
    )
    .unwrap();
    doc.commit("remove ore");
    check(&mut e, 235, Some(20), &[]);
    e.history(false, &scene);
    check(&mut e, 335, Some(120), &["矿石：100", "矿石 3：20"]);
    e.history(true, &scene);
    check(&mut e, 235, Some(20), &[]);
    e.gesture.region.op = SelectionOp::Replace;
    e.pointer(&scene, Some([20, 20]), true, false, true, None);
    check(&mut e, 235, Some(0), &[]);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn interaction_cancel_restores_predrag_region_selection_and_clipboard() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.tool = Tool::Region;
    e.gesture.region.cells = BTreeSet::from([[20, 20]]);
    e.region_action(&scene, Action::Copy);
    let clipboard = e.region_clipboard_summary();
    let bytes = e.document().unwrap().snapshot().bytes().unwrap();
    let history = e.document().unwrap().history_token(false);
    let selection = e.gesture.region.cells.clone();
    e.pointer(&scene, Some([22, 20]), true, true, false, None);
    e.pointer(&scene, Some([24, 22]), false, true, false, None);
    assert_eq!(e.interaction_state()["gesture"], "region_selection");
    assert_ne!(e.gesture.region.cells, selection);
    e.cancel_operation(&scene);
    assert_eq!(e.gesture.region.cells, selection);
    assert_eq!(e.region_clipboard_summary(), clipboard);
    assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), bytes);
    assert_eq!(e.document().unwrap().history_token(false), history);
    assert_eq!(e.interaction_state()["active"], false);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn external_clipboard_roundtrips_wide_trees_and_waypoints_then_pastes_narrow() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    let bytes = crate::new_map::NewMapOptions {
        width: 1004,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    doc.replace_bytes(bytes, "wide map").unwrap();
    doc.add_record("Terrain", [998, 10], "Neutral", "TREE01")
        .unwrap();
    doc.waypoint(42, [998, 10]).unwrap();
    let clip = Clipboard::capture(
        doc,
        &BTreeSet::from([[998, 10]]),
        RegionLayers {
            waypoints: true,
            ..Default::default()
        },
    )
    .unwrap();
    clip.plan(doc, [1000, 10])
        .unwrap()
        .apply(doc, true)
        .unwrap();
    let clip = Clipboard::capture(
        doc,
        &BTreeSet::from([[1000, 10]]),
        RegionLayers {
            waypoints: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(clip.records.len(), 2);
    assert!(
        clip.records
            .iter()
            .all(|(_, r)| r.coordinate_radix == 10_000)
    );
    let text = Editor::encode_region_clipboard(&clip).unwrap();
    e.import_region_clipboard(&text).unwrap();
    let clip = e.parse_region_clipboard(&text).unwrap();
    let doc = e.session.document.as_mut().unwrap();
    clip.plan(doc, [999, 10]).unwrap().apply(doc, true).unwrap();
    let map =
        vera20k_core::map::map_file::load_from_bytes(doc.snapshot().bytes().unwrap()).unwrap();
    for at in [[999, 10], [1000, 10]] {
        assert!(map.terrain_objects.iter().any(|t| [t.rx, t.ry] == at));
        assert!(map.waypoints.values().any(|w| [w.rx, w.ry] == at));
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn clipboard_parser_rejects_ambiguous_or_incompatible_content_without_changing_gui() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let clip = Clipboard::capture(
        e.document().unwrap(),
        &BTreeSet::from([[20, 20]]),
        Default::default(),
    )
    .unwrap();
    e.publish_region_clipboard(Some(std::sync::Arc::new(clip.clone())));
    let before = e.region_clipboard_summary();
    let original = serde_json::to_value(&clip).unwrap();
    let mut cases = Vec::new();
    let mut bad = original.clone();
    bad["theater"] = serde_json::json!("SNOW");
    cases.push(bad);
    let mut bad = original.clone();
    bad["resource_profile"] = serde_json::json!("another-mod");
    cases.push(bad);
    let mut bad = original.clone();
    bad["origin"] = serde_json::json!([19, 20]);
    cases.push(bad);
    let mut bad = original.clone();
    bad["cells"][0]["terrain"]["level"] = serde_json::json!(128);
    cases.push(bad);
    let mut bad = original.clone();
    bad["cells"][0]["cell_tag"] = serde_json::json!([0]);
    cases.push(bad);
    let record = crate::document::Record {
        section: "Units".into(),
        key: "0".into(),
        value: b"Neutral,TEST,256,21,20,0".to_vec(),
        coordinate_radix: 1000,
        derelict: false,
    };
    let mut bad = original.clone();
    bad["records"] = serde_json::json!([[1, record]]);
    cases.push(bad);
    for bad in cases {
        assert!(
            e.import_region_clipboard(&format!("{CLIPBOARD_PREFIX}{bad}"))
                .is_err()
        );
        assert_eq!(e.region_clipboard_summary(), before);
    }
    let mut oversized = clip;
    oversized.cells = vec![oversized.cells[0].clone(); 4097];
    assert!(Editor::validate_agent_clipboard_budget(&oversized).is_err());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn shared_region_configuration_drives_actual_future_gestures_without_document_edits() {
    use ra2_map_mcp::contracts::SelectionAction;
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.activate_tool(Tool::Region);
    let bytes = e.document().unwrap().snapshot().bytes().unwrap();
    let click = |e: &mut Editor, at| {
        e.pointer(&scene, Some(at), true, true, false, None);
        e.pointer(&scene, Some(at), false, false, true, None);
    };
    click(&mut e, [20, 20]);
    let mut config = e.region_configuration();
    config.selection_action = SelectionAction::Add;
    config.custom = true;
    e.set_region_configuration(&config);
    click(&mut e, [21, 20]);
    assert_eq!(e.agent_selection(), BTreeSet::from([[20, 20], [21, 20]]));
    config.selection_action = SelectionAction::Subtract;
    e.set_region_configuration(&config);
    click(&mut e, [20, 20]);
    assert_eq!(e.agent_selection(), BTreeSet::from([[21, 20]]));
    config.selection_action = SelectionAction::Replace;
    config.custom = false;
    e.set_region_configuration(&config);
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.pointer(&scene, Some([21, 21]), false, false, true, None);
    assert_eq!(
        e.agent_selection(),
        BTreeSet::from([[20, 20], [20, 21], [21, 20], [21, 21]])
    );
    assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), bytes);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn region_drag_crops_outside_size_and_tracks_reentry_in_both_selection_modes() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.activate_tool(Tool::Region);
    let [start, edge, outside, end] = [[25, 10], [29, 10], [34, 10], [32, 15]];
    let doc = e.session.document.as_ref().unwrap();
    assert!(doc.contains_cell(end) && !doc.contains_cell(outside));
    let before = doc.snapshot().bytes().unwrap();
    assert_eq!(e.gesture.region.dimensions(), None);
    for custom in [false, true] {
        e.gesture.region.custom = custom;
        e.pointer(&scene, Some(start), true, true, false, None);
        assert_eq!(e.gesture.region.cells, BTreeSet::from([start]));
        assert_eq!(e.gesture.region.dimensions(), Some([1, 1]));
        e.pointer(&scene, Some(outside), false, true, false, None);
        assert_eq!(
            e.gesture.region.cells,
            cell_line(start, edge).into_iter().collect()
        );
        assert_eq!(e.gesture.region.dimensions(), Some([5, 1]));
        e.pointer(&scene, Some(end), false, false, true, None);
        assert!(!e.gesture_active());
        let doc = e.session.document.as_ref().unwrap();
        assert!(e.gesture.region.cells.contains(&start) && e.gesture.region.cells.contains(&end));
        assert!(
            e.gesture
                .region
                .cells
                .iter()
                .all(|&at| doc.contains_cell(at))
        );
        assert_eq!(e.gesture.region.dimensions(), Some([8, 6]));
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn region_marker_previews_match_the_destination_and_leave_history_untouched() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let source = [20, 20];
    let target = [22, 20];
    let doc = e.session.document.as_mut().unwrap();
    let mut terrain = doc.terrain(source).unwrap();
    terrain.level = 3;
    doc.set(Target::Terrain(source), Some(Value::Terrain(terrain)))
        .unwrap();
    doc.waypoint(43, source).unwrap();
    doc.waypoint(42, source).unwrap();
    doc.waypoint(120, [25, 25]).unwrap();
    doc.set_ini("CellTags", "20020", Some(b"TAG_SHARED".to_vec()))
        .unwrap();
    e.commit(&scene, "marker fixtures");
    let bytes = e.document().unwrap().snapshot().bytes().unwrap();
    let history = e.document().unwrap().history_token(false);
    e.gesture.region.layers.waypoints = true;
    e.gesture.region.cells.insert(source);
    e.region_action(&scene, Action::Copy);
    let rect = egui::Rect::from_min_size(egui::pos2(40., 50.), egui::vec2(600., 420.));
    let camera = crate::camera::MapCamera {
        center: object_markers::cell_center(target, terrain.level),
        zoom: 1.25,
    };
    let texts = |e: &mut Editor, at| {
        let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            e.region_preview(ui.painter(), &scene, rect, &camera, Some(at));
        });
        output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    e.region_action(&scene, Action::Move);
    assert!(texts(&mut e, source).is_empty());
    assert_eq!(texts(&mut e, target), ["42", "43", "TAG_SHARED"]);
    e.region_action(&scene, Action::Paste);
    assert_eq!(texts(&mut e, target), ["121", "122", "TAG_SHARED"]);
    let preview = e.gesture.region.preview.as_ref().unwrap();
    assert_eq!(preview.waypoints[&target].origin, camera.center);
    assert_eq!(preview.cell_tags[0].0, camera.center);
    e.layers[2] = false;
    assert_eq!(texts(&mut e, target), ["TAG_SHARED"]);
    e.task_labels = false;
    assert!(texts(&mut e, target).is_empty());
    assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), bytes);
    assert_eq!(e.document().unwrap().history_token(false), history);
    e.layers[2] = true;
    e.task_labels = true;
    e.pointer(&scene, Some(target), true, false, true, None);
    for number in [121, 122] {
        assert_eq!(e.marker_cache.waypoint(number).unwrap().cell, target);
    }
    assert_eq!(
        e.document().unwrap().ini_text("CellTags", "20022"),
        "TAG_SHARED"
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn paste_filters_hidden_records_before_validation_and_leaves_the_clipboard_intact() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let source = [20, 20];
    let occupied = [22, 20];
    let free = [24, 20];
    let doc = e.session.document.as_mut().unwrap();
    doc.add_record("Units", source, "Neutral", "HTNK").unwrap();
    doc.add_record("Units", occupied, "Neutral", "HTNK")
        .unwrap();
    doc.waypoint(42, source).unwrap();
    doc.set(Target::Overlay(occupied), Some(Value::Overlay(0, 2)))
        .unwrap();
    doc.set_ini("CellTags", "20020", Some(b"CELL".to_vec()))
        .unwrap();
    e.commit(&scene, "visible layers");
    e.gesture.region.layers.waypoints = true;
    e.gesture.region.cells.insert(source);
    e.region_action(&scene, Action::Copy);
    e.region_action(&scene, Action::Paste);
    let clip = e.region_clipboard_text().unwrap().to_owned();
    e.layers = [false; 3];
    let preview = e.make_preview(&scene, occupied).unwrap();
    assert!(preview.records.is_empty() && preview.waypoints.is_empty());
    assert_eq!(preview.cell_tags.len(), 1);
    e.paste_region(&scene, occupied, false).unwrap();
    let doc = e.document().unwrap();
    assert_eq!(doc.ini_text("CellTags", "20022"), "CELL");
    assert_eq!(doc.overlay(occupied), (0, 2));
    assert_eq!(
        doc.record_iter()
            .filter(|(_, r)| r.cell() == Some(occupied))
            .count(),
        1
    );
    assert!(e.marker_cache.waypoint(43).is_none());
    assert_eq!(e.region_clipboard_text(), Some(clip.as_str()));

    e.layers = [true; 3];
    let preview = e.make_preview(&scene, free).unwrap();
    assert_eq!(preview.records.len(), 1);
    assert_eq!(preview.waypoints[&free].numbers[0].0, "43");
    e.paste_region(&scene, free, false).unwrap();
    assert_eq!(e.marker_cache.waypoint(43).unwrap().cell, free);
    assert!(
        e.records()
            .values()
            .any(|r| r.section == "Units" && r.cell() == Some(free))
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn bound_object_previews_keep_the_tag_but_only_moves_keep_the_object_key() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let source = [20, 20];
    let target = [23, 20];
    let doc = e.session.document.as_mut().unwrap();
    let id = doc.add_record("Units", source, "Neutral", "HTNK").unwrap();
    let record = doc
        .record(id)
        .unwrap()
        .patched(&[(7, "TAG_UNIT".into())])
        .unwrap();
    let key = record.key.clone();
    doc.set(Target::Record(id), Some(Value::Record(record)))
        .unwrap();
    e.commit(&scene, "bound unit");
    let before = e.document().unwrap().snapshot().bytes().unwrap();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500., 400.));
    let camera = crate::camera::MapCamera {
        center: object_markers::cell_center(target, 0),
        zoom: 1.,
    };
    let frame = |e: &mut Editor| {
        crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            e.region_preview(ui.painter(), &scene, rect, &camera, Some(target));
        })
        .shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
    };
    e.select(Some(id));
    e.activate_tool(Tool::Move);
    assert_eq!(frame(&mut e), [key.as_str(), "TAG_UNIT"]);
    e.activate_tool(Tool::Clone);
    assert_eq!(frame(&mut e), ["TAG_UNIT"]);
    e.gesture.region.cells.insert(source);
    e.region_action(&scene, Action::Copy);
    e.region_action(&scene, Action::Move);
    assert_eq!(frame(&mut e), [key.as_str(), "TAG_UNIT"]);
    e.region_action(&scene, Action::Paste);
    assert_eq!(frame(&mut e), ["TAG_UNIT"]);
    e.task_labels = false;
    assert!(frame(&mut e).is_empty());
    e.task_labels = true;
    e.layers[1] = false;
    assert!(frame(&mut e).is_empty());
    assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), before);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn pasted_objects_without_sprites_have_separate_handles_on_the_visible_layer() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let source = [20, 20];
    let target = [22, 20];
    let doc = e.session.document.as_mut().unwrap();
    for name in ["MISSING_A", "MISSING_B"] {
        doc.add_record("Units", source, "Neutral", name).unwrap();
    }
    let level = doc.terrain(source).unwrap().level;
    e.commit(&scene, "missing sprites");
    e.allow_overlap = true;
    e.gesture.region.cells.insert(source);
    e.region_action(&scene, Action::Copy);
    e.region_action(&scene, Action::Paste);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500., 400.));
    let camera = crate::camera::MapCamera {
        center: object_markers::cell_center(target, level),
        zoom: 1.,
    };
    let handles = |e: &mut Editor| {
        let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            e.region_preview(ui.painter(), &scene, rect, &camera, Some(target));
        });
        output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(shape) if shape.fill == Color32::from_rgb(90, 225, 170) => {
                    Some(shape.rect)
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let visible = handles(&mut e);
    assert_eq!(visible.len(), 2);
    assert!(!visible[0].intersects(visible[1]));
    e.layers[1] = false;
    assert!(handles(&mut e).is_empty());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn water_vehicle_paste_ghost_uses_the_pasted_terrain_and_overlay() {
    use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
    let fixture = Fixture::with_water_vehicle();
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    for (source_tile, target_tile, overlay, expected) in [
        (1, 0, 255, "WATER.vxl"),
        (0, 1, 255, "SAM.vxl"),
        (1, 1, 0, "SAM.vxl"),
    ] {
        let bytes = crate::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let (source, _) =
            ra2_map_document::source::SourceMap::parse("water.map".into(), "test".into(), bytes)
                .unwrap();
        let mut doc = MapDocument::new(source.edit_base.unwrap());
        for (at, tile) in [([20, 20], source_tile), ([21, 20], target_tile)] {
            let mut value = doc.terrain(at).unwrap();
            value.tile = tile;
            doc.set(Target::Terrain(at), Some(Value::Terrain(value)))
                .unwrap();
        }
        doc.add_record("Units", [20, 20], "Neutral", "ROBO")
            .unwrap();
        doc.set_ini("ROBO", "WaterImage", Some(b"WATER".to_vec()))
            .unwrap();
        doc.set(Target::Overlay([20, 20]), Some(Value::Overlay(overlay, 0)))
            .unwrap();
        doc.commit("setup");
        let scene = ra2_map_scene::map::load_scene_bytes(
            &mut install,
            "water.map",
            "test".into(),
            doc.snapshot().bytes().unwrap(),
            Instant::now(),
        )
        .unwrap();
        let (mut editor, ctx, root) = editor();
        editor.attach(&scene);
        editor.auto_lat = false;
        editor.auto_walls = false;
        editor.gesture.region.cells = BTreeSet::from([[20, 20]]);
        editor.region_action(&scene, Action::Copy);
        editor.region_action(&scene, Action::Paste);
        let at = [21, 20];
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500., 400.));
        let camera = crate::camera::MapCamera {
            center: egui::pos2(60., 615.),
            zoom: 1.,
        };
        let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            editor.region_preview(ui.painter(), &scene, rect, &camera, Some(at));
        });
        assert!(
            editor
                .gesture
                .region
                .preview
                .as_ref()
                .unwrap()
                .error
                .is_none()
        );
        editor.pointer(&scene, Some(at), true, false, true, None);
        let placed = ra2_map_scene::map::load_scene_bytes(
            &mut install,
            "placed.map",
            "test".into(),
            editor
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            Instant::now(),
        )
        .unwrap();
        let image = placed
            .object_sprite("Units", "ROBO", at, false)
            .unwrap()
            .image(0);
        assert_eq!(image.info.name, expected);
        let ghost = if expected == "WATER.vxl" {
            scene.sprites.water_objects["ROBO"].image(0)
        } else {
            scene.sprites.objects[&("Units".into(), "ROBO".into())].image(0)
        };
        assert!(
            editor
                .ui_state
                .map_sprites
                .contains_key(&(Arc::as_ptr(ghost) as usize)),
            "ghost must match the committed model for source {source_tile}, target {target_tile}, overlay {overlay}"
        );
        assert_eq!(ghost.rgba, image.rgba);
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn high_bridge_region_ghost_matches_the_reloaded_unit() {
    use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
    use ra2_map_scene::visual::{object_anchor, sprite_position};
    use vera20k_core::util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS;

    let fixture = Fixture::with_authoring();
    let units = Fixture::with_shp_turret();
    std::fs::copy(units.0.join("tank.shp"), fixture.0.join("tank.shp")).unwrap();
    std::fs::copy(units.0.join("unittem.pal"), fixture.0.join("unittem.pal")).unwrap();
    let rules_path = fixture.0.join("rulesmd.ini");
    let mut rules = std::fs::read_to_string(&rules_path).unwrap();
    rules.push_str("\n[VehicleTypes]\n0=TANK\n[TANK]\nStrength=100\n");
    let mut art = String::from("[TANK]\nFacings=1\nWalkFrames=0\nStandingFrames=1\n");
    for name in ["BRIDGE1", "BRIDGE2", "BRIDGEB1", "BRIDGEB2"] {
        rules.push_str(&format!("\n[{name}]\nImage={name}\n"));
        art.push_str(&format!("\n[{name}]\nTheater=yes\n"));
    }
    std::fs::write(rules_path, rules).unwrap();
    std::fs::write(fixture.0.join("artmd.ini"), art).unwrap();
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let ids = vera20k_core::map::rmg::TileIds::resolve(&install.theater);
    let load = |install: &mut ra2_map_assets::assets::Install, doc: &MapDocument| {
        ra2_map_scene::map::load_scene_bytes(
            install,
            "bridge.map",
            "test".into(),
            doc.snapshot().bytes().unwrap(),
            Instant::now(),
        )
        .unwrap()
    };
    for (transpose, wood, overlay) in [
        (false, false, 24),
        (true, false, 25),
        (false, true, 237),
        (true, true, 238),
    ] {
        let orient = |x| if transpose { [40, x] } else { [x, 40] };
        let join_at = |[x, y]: Cell| {
            if transpose {
                [x + 5, y + 14]
            } else {
                [x + 14, y + 5]
            }
        };
        let source = orient(40);
        let frame = if transpose { 9 } else { 0 };
        let base = if wood {
            ids.cliffs.wood_bridge_set
        } else {
            ids.cliffs.bridge_set
        }
        .unwrap();
        let start_tile = install.catalog.raw_tiles[&(base + if transpose { 3 } else { 0 })];
        let end_tile = install.catalog.raw_tiles[&(base + if transpose { 5 } else { 2 })];
        let bytes = crate::new_map::NewMapOptions {
            width: 40,
            height: 40,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let (parsed, _) =
            ra2_map_document::source::SourceMap::parse("bridge.map".into(), "test".into(), bytes)
                .unwrap();
        let mut doc = MapDocument::new(parsed.edit_base.unwrap());
        for (x, tile, sub, level) in [
            (37, start_tile, 7, 9),
            (38, start_tile, if transpose { 12 } else { 8 }, 4),
            (42, 0, 0, 6),
            (43, end_tile, if transpose { 2 } else { 4 }, 11),
        ] {
            doc.set(
                Target::Terrain(orient(x)),
                Some(Value::Terrain(crate::document::TerrainValue {
                    tile,
                    sub,
                    level,
                    ice: 0,
                })),
            )
            .unwrap();
        }
        for x in 38..=42 {
            doc.set(
                Target::Overlay(orient(x)),
                Some(Value::Overlay(overlay, frame)),
            )
            .unwrap();
        }
        for x in [43, 44] {
            doc.set(
                Target::Overlay(join_at(orient(x))),
                Some(Value::Overlay(overlay, frame)),
            )
            .unwrap();
        }
        doc.set(
            Target::Terrain(join_at(orient(45))),
            Some(Value::Terrain(crate::document::TerrainValue {
                tile: end_tile,
                sub: if transpose { 2 } else { 4 },
                level: 6,
                ice: 0,
            })),
        )
        .unwrap();
        let id = doc.add_record("Units", source, "Neutral", "TANK").unwrap();
        let unit = doc.records()[&id].patched(&[(10, "1".into())]).unwrap();
        doc.set(Target::Record(id), Some(Value::Record(unit)))
            .unwrap();
        doc.commit("uneven high bridge");
        let scene = load(&mut install, &doc);
        // A complete span, partial spans, a paste that extends an existing
        // span, and a move that clears the start road while retaining stamps.
        for (selected, moving, joining, level) in [
            ((37..=43).collect::<Vec<_>>(), false, false, 9),
            ((38..=43).collect(), false, false, 11),
            ((38..=42).collect(), false, false, 8),
            ((37..=42).collect(), false, true, 6),
            (vec![37, 40], true, false, 11),
        ] {
            let (mut editor, ctx, root) = editor();
            editor.attach(&scene);
            editor.auto_lat = false;
            editor.auto_walls = false;
            editor.gesture.region.cells = selected.iter().map(|&x| orient(x)).collect();
            let origin = orient(selected[0]);
            let (at, target) = if moving {
                editor.gesture.region.layers.overlays = false;
                editor.region_action(&scene, Action::Move);
                (orient(selected[0] - 1), orient(39))
            } else {
                editor.region_action(&scene, Action::Copy);
                editor.region_action(&scene, Action::Paste);
                if joining {
                    (join_at(origin), join_at(source))
                } else {
                    (origin.map(|n| n + 10), source.map(|n| n + 10))
                }
            };
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500., 500.));
            let camera = crate::camera::MapCamera {
                center: egui::pos2(0., 1300.),
                zoom: 1.,
            };
            let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
                editor.region_preview(ui.painter(), &scene, rect, &camera, Some(at));
            });
            let preview = editor.gesture.region.preview.as_ref().unwrap();
            assert!(preview.error.is_none(), "{:?}", preview.error);
            let [ghost] = preview.records.as_slice() else {
                panic!("expected one ghost")
            };
            assert_eq!(ghost.at, target);
            assert_eq!(
                ghost.world_z,
                level * GROUND_LEVEL_HEIGHT_LEPTONS,
                "overlay={overlay}, selected={selected:?}, moving={moving}, joining={joining}"
            );
            let sprite = scene
                .object_sprite_for_terrain("Units", "TANK", ghost.ground, ghost.overlay, true)
                .unwrap();
            let expected = sprite_position(
                object_anchor(&ghost.record, sprite, ghost.world_z),
                sprite.image_at(0, target),
            );
            editor.pointer(&scene, Some(at), true, false, true, None);
            let placed = load(&mut install, editor.session.document.as_ref().unwrap());
            let placed_doc = MapDocument::new(placed.source.edit_base.as_ref().unwrap().clone());
            let (owner, _) = placed_doc
                .records()
                .into_iter()
                .find(|(_, r)| r.section == "Units" && r.cell() == Some(target))
                .unwrap();
            assert!(
                placed
                    .visual
                    .draws
                    .iter()
                    .any(|draw| draw.owner == Some(owner)
                        && draw.position == [expected.x, expected.y]),
                "ghost at {expected:?} must match loaded unit, overlay={overlay}, selected={selected:?}, moving={moving}, joining={joining}"
            );
            drop(editor);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}

#[test]
fn startup_owner_property_dropdown_auto_commits_and_undo_restores_graph() {
    use egui_kittest::kittest::Queryable as _;
    use ra2_map_document::{mission, startup_owner};
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let id = editor
        .session
        .document
        .as_mut()
        .unwrap()
        .add_record("Units", [20, 20], "Americans", "GI")
        .unwrap();
    editor.commit(&scene, "place");
    editor.select(Some(id));
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    {
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size(egui::vec2(450., 1200.))
            .build_ui(|ui| {
                editor.selection_properties(ui, &scene);
            });
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "开局交给")
            .click();
        harness.run();
        harness.get_by_label("航点 0 的玩家").click();
        harness.run();
    }
    assert!(!editor.object_properties_dirty());
    assert_eq!(editor.property_draft.startup_owner, Some(0));
    assert_eq!(editor.property_draft.owner, "Neutral");
    assert_eq!(
        startup_owner::get(
            editor.session.document.as_ref().unwrap(),
            &editor.records[&id]
        ),
        Some(0)
    );
    let after = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    editor.history(false, &scene);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    editor.history(true, &scene);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    editor.property_draft.startup_owner = None;
    let ctx = egui::Context::default();
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        editor.finish_property_for_save(ui.ctx(), &scene)
    });
    assert!(!editor.object_properties_dirty());
    assert!(
        mission::ids(
            editor.session.document.as_ref().unwrap(),
            mission::Kind::Trigger
        )
        .is_empty()
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn selection_modifiers_are_temporary_and_frozen_on_mouse_down() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.tool = Tool::Region;
    e.pointer(&scene, Some([20, 20]), true, false, true, None);
    e.region_modifiers(egui::Modifiers::SHIFT);
    e.pointer(&scene, Some([22, 20]), true, true, false, None);
    e.region_modifiers(egui::Modifiers::ALT);
    e.pointer(&scene, Some([23, 20]), false, false, true, None);
    assert_eq!(
        e.gesture.region.cells,
        BTreeSet::from([[20, 20], [22, 20], [23, 20]])
    );
    e.region_modifiers(egui::Modifiers::ALT);
    e.pointer(&scene, Some([22, 20]), true, false, true, None);
    assert_eq!(e.gesture.region.cells, BTreeSet::from([[20, 20], [23, 20]]));
    assert_eq!(e.gesture.region.dimensions(), Some([4, 1]));
    assert!(e.gesture.region.op == SelectionOp::Replace);
    e.region_modifiers(egui::Modifiers::NONE);
    e.pointer(&scene, Some([21, 21]), true, false, true, None);
    assert_eq!(e.gesture.region.cells, BTreeSet::from([[21, 21]]));
    assert!(!e.session.document.as_ref().unwrap().dirty());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn object_drafts_survive_reselection_and_block_save_until_applied_or_discarded() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let id = e
        .session
        .document
        .as_mut()
        .unwrap()
        .add_record("Units", [20, 20], "Neutral", "GI")
        .unwrap();
    e.commit(&scene, "place");
    e.select(Some(id));
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.property_draft.health = 64;
    assert!(e.object_properties_dirty());
    assert!(e.select_from_canvas(Some(id)));
    assert_eq!(e.property_draft.health, 64);
    assert!(!e.select_from_canvas(None));
    e.save(false); // A draft must not open a dialog or save stale properties.
    assert!(!e.saving);
    e.delete(&scene);
    assert!(e.records.contains_key(&id));
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    e.history(false, &scene);
    assert!(!e.object_properties_dirty());
    assert_eq!(e.property_draft.health, 256);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    e.property_draft.health = 128;
    let r = e.records[&id].clone();
    e.apply_object_properties(&scene, &r, id).unwrap();
    e.history(false, &scene);
    assert_eq!(e.property_draft.health, 256);
    assert!(!e.object_properties_dirty());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn object_edits_auto_commit_once_after_drag_and_keep_invalid_input_out_of_history() {
    let (mut editor, ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let id = editor
        .session
        .document
        .as_mut()
        .unwrap()
        .add_record("Units", [20, 20], "Neutral", "GI")
        .unwrap();
    editor.commit(&scene, "place");
    editor.select(Some(id));
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    for (pressed, value) in [(true, 200), (false, 128)] {
        let _ = crate::test_support::run_ui(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::PointerButton {
                    pos: egui::pos2(50., 50.),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                editor.property_draft.health = value;
                editor.finish_property_edit(ui.ctx(), &scene);
            },
        );
        assert_eq!(
            editor
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
    }
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        editor.finish_property_edit(ui.ctx(), &scene)
    });
    assert!(!editor.object_properties_dirty());
    assert_eq!(editor.records[&id].fields()[2], "128");
    let after = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    assert!(
        editor.select_from_canvas(None),
        "completed edits must not block reselection"
    );
    editor.history(false, &scene);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    editor.history(true, &scene);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    editor.select(Some(id));
    editor.property_draft.type_id = "INVALID".into();
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        editor.finish_property_edit(ui.ctx(), &scene)
    });
    assert!(!editor.property_error.is_empty());
    assert!(!editor.select_from_canvas(None));
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    editor.history(false, &scene); // Cancel invalid input, preserving committed history.
    assert!(!editor.object_properties_dirty());
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn building_ghost_matches_placed_pixels_across_foundations_height_and_zoom() {
    use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
    use ra2_map_document::new_map::NewMapOptions;
    use std::time::Instant;
    for foundation in ["1x1", "3x2", "2x3", "3x3"] {
        let fixture = Fixture::new();
        std::fs::write(fixture.0.join("rulesmd.ini"), b"[BuildingTypes]\n0=GI\n").unwrap();
        std::fs::write(
            fixture.0.join("artmd.ini"),
            format!("[GI]\nFoundation={foundation}\nXDrawOffset=3\nYDrawOffset=4\n"),
        )
        .unwrap();
        let mut install = fixture.install();
        install.catalog = Catalog::load(&install.manager, &install.theater);
        for level in [0, 4] {
            let scene = ra2_map_scene::map::load_scene_bytes(
                &mut install,
                "ghost.map",
                "test".into(),
                NewMapOptions {
                    width: 20,
                    height: 20,
                    level,
                    ..Default::default()
                }
                .bytes()
                .unwrap(),
                Instant::now(),
            )
            .unwrap();
            let (mut editor, ctx, root) = editor();
            editor.attach(&scene);
            editor.tool = Tool::Place;
            editor.section = "Structures".into();
            editor.type_id = "GI".into();
            let at = [20, 20];
            let (sx, sy) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], level);
            let mut ghost_position = None;
            for zoom in [0.5, 1., 1.75] {
                let rect = egui::Rect::from_min_size(egui::pos2(71., 37.), egui::vec2(500., 400.));
                let camera = crate::camera::MapCamera {
                    center: egui::pos2(sx + 30., sy + 15.),
                    zoom,
                };
                let output = crate::test_support::run_ui(&ctx, egui::RawInput::default(), |ui| {
                    editor.region_preview(ui.painter(), &scene, rect, &camera, Some(at));
                });
                assert!(
                    !output.shapes.iter().any(|s| matches!(
                        &s.shape, egui::Shape::Text(text) if text.galley.text() == "Guard"
                    )),
                    "a new building has no mission tag"
                );
                assert!(
                    editor
                        .gesture
                        .region
                        .preview
                        .as_ref()
                        .unwrap()
                        .error
                        .is_none()
                );
                let mesh = output
                    .shapes
                    .iter()
                    .find_map(|shape| {
                        if let egui::Shape::Mesh(mesh) = &shape.shape
                            && mesh
                                .vertices
                                .iter()
                                .all(|v| v.color == Color32::from_white_alpha(160))
                        {
                            Some(mesh)
                        } else {
                            None
                        }
                    })
                    .expect("placement ghost image");
                let min = mesh
                    .vertices
                    .iter()
                    .fold(egui::pos2(f32::INFINITY, f32::INFINITY), |p, v| {
                        p.min(v.pos)
                    });
                let world_min = camera.world_point(rect, min);
                // Canvas (NW tile row), ART offsets (+3,+4), cropped SHP (-1,0).
                assert!(
                    (world_min - egui::pos2(sx + 32., sy + 4.)).length() < 0.001,
                    "{foundation}, level={level}, zoom={zoom}: {world_min:?}"
                );
                ghost_position = Some(world_min);
            }
            editor.pointer(&scene, Some(at), true, false, true, None);
            let saved = editor
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap();
            let placed = ra2_map_scene::map::load_scene_bytes(
                &mut install,
                "placed.map",
                "test".into(),
                saved,
                Instant::now(),
            )
            .unwrap();
            let draw = placed
                .visual
                .draws
                .iter()
                .find(|d| d.owner.is_some())
                .expect("placed body");
            assert!(
                (egui::pos2(draw.position[0], draw.position[1]) - ghost_position.unwrap()).length()
                    < 0.001
            );
            drop(editor);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}

#[test]
fn unchanged_unknown_types_and_legacy_owners_do_not_block_nonspatial_property_edits() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    let id = doc
        .add_record("Units", [20, 20], "Neutral", "UNLISTED")
        .unwrap();
    let legacy = doc.records()[&id]
        .patched(&[(0, "Map House".into())])
        .unwrap();
    doc.set(Target::Record(id), Some(Value::Record(legacy)))
        .unwrap();
    doc.add_record("Units", [20, 20], "Neutral", "HTNK")
        .unwrap();
    doc.commit("overlapping legacy objects");
    editor.cache(&scene);
    editor.select(Some(id));
    let r = editor.records[&id].clone();
    editor.property_draft.extra.insert(8, "100".into());
    editor.apply_object_properties(&scene, &r, id).unwrap();
    let r = editor.session.document.as_ref().unwrap().records()[&id].clone();
    assert_eq!(r.fields()[0], "Map House");
    assert_eq!(r.type_id(), "UNLISTED");
    assert_eq!(r.fields()[8], "100");
    editor.property_draft.type_id = "ANOTHER_UNKNOWN".into();
    assert!(editor.apply_object_properties(&scene, &r, id).is_err());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn selection_samples_release_custom_add_subtract_and_cancel_restores_previous_selection() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor.tool = Tool::Region;
    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    editor.pointer(&scene, Some([22, 21]), false, false, true, None);
    assert_eq!(editor.gesture.region.cells.len(), 6);
    let selected = editor.gesture.region.cells.clone();
    editor.pointer(&scene, Some([24, 24]), true, true, false, None);
    editor.gesture.region.cancel();

    assert_eq!(editor.gesture.region.cells, selected);
    editor.gesture.region.custom = true;
    editor.gesture.region.op = SelectionOp::Add;
    editor.pointer(&scene, Some([23, 22]), true, true, false, None);
    editor.pointer(&scene, Some([25, 22]), false, false, true, None);
    assert_eq!(editor.gesture.region.cells.len(), 9);
    editor.gesture.region.op = SelectionOp::Subtract;
    editor.pointer(&scene, Some([24, 22]), true, false, true, None);
    assert!(!editor.gesture.region.cells.contains(&[24, 22]));
    assert_eq!(editor.gesture.region.cells.len(), 8);
    assert!(
        !editor.session.document.as_ref().unwrap().dirty(),
        "selection creates no edits"
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn hidden_object_layers_are_not_copied_or_cut_and_boundary_failure_is_atomic() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    let id = doc
        .add_record("Units", [20, 20], "Neutral", "HTNK")
        .unwrap();
    doc.commit("fixture");
    editor.cache(&scene);
    editor.gesture.region.cells = BTreeSet::from([[20, 20], [21, 20]]);
    editor.layers[1] = false;
    editor.auto_lat = false;
    editor.region_action(&scene, Action::Cut);
    assert!(editor.region_clipboard().unwrap().records.is_empty());
    assert!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .records()
            .contains_key(&id)
    );
    editor.layers[1] = true;
    editor.region_action(&scene, Action::Copy);
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    editor.tool = Tool::Paste;
    editor.pointer(&scene, Some([1, 1]), true, false, true, None);
    assert!(editor.status.starts_with("未修改"));
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn native_clipboard_events_copy_and_paste_complete_region_data_and_focus_protects_text() {
    let (mut editor, ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor.tool = Tool::Region;
    editor.gesture.region.cells = BTreeSet::from([[20, 20]]);
    let output = crate::test_support::run_ui(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::Copy],
            ..Default::default()
        },
        |ui| editor.shortcuts(ui.ctx(), &scene),
    );
    let text = output
        .platform_output
        .commands
        .into_iter()
        .find_map(|command| {
            if let egui::OutputCommand::CopyText(text) = command {
                Some(text)
            } else {
                None
            }
        })
        .unwrap();
    assert!(text.starts_with(CLIPBOARD_PREFIX));
    editor.publish_region_clipboard(None);
    let _ = crate::test_support::run_ui(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::Paste(text)],
            ..Default::default()
        },
        |ui| editor.shortcuts(ui.ctx(), &scene),
    );
    assert_eq!(editor.tool, Tool::Paste);
    assert_eq!(editor.region_clipboard().unwrap().cells.len(), 1);
    editor.tool = Tool::Region;
    let mut value = String::from("text");
    let _ = crate::test_support::run_ui(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::Paste("ordinary text".into())],
            ..Default::default()
        },
        |ui| {
            ui.text_edit_singleline(&mut value).request_focus();
            editor.shortcuts(ui.ctx(), &scene);
        },
    );
    assert_eq!(
        editor.tool,
        Tool::Region,
        "typing must not arm region paste"
    );

    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn startup_garrison_property_applies_and_undoes() {
    use egui_kittest::kittest::Queryable as _;
    use ra2_map_document::{
        mission::{self, Kind},
        startup_garrison,
    };
    use vera20k_core::rules::ini_parser::IniFile;

    let (mut editor, _, root) = editor();
    let mut scene = terrain_scene();
    let catalog = Arc::make_mut(&mut scene.catalog);
    catalog.object_types.insert(
        "Infantry".into(),
        ["E1", "E2", "INIT"].map(str::to_owned).into(),
    );
    catalog.rules = IniFile::from_str(
        "[BUNKER]\nCanBeOccupied=yes\nMaxNumberOccupants=5\n\
         [E1]\nName=盟军大兵\nOccupier=yes\n[E2]\nName=征召兵\nOccupier=yes\n\
         [INIT]\nName=教团新兵\nOccupier=yes\n",
    );
    editor.attach(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    let id = doc
        .add_record("Structures", [20, 20], "Neutral", "BUNKER")
        .unwrap();
    doc.commit("place bunker");
    editor.cache(&scene);
    editor.select(Some(id));
    {
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([700., 950.])
            .build_ui(|ui| editor.selection_properties(ui, &scene));
        harness.get_by_label("开局派兵驻满").click();
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "驻军步兵")
            .click();
        harness.run();
        for label in ["美国大兵 · E1", "动员兵 · E2", "尤里新兵 · INIT"] {
            harness.get_by_label(label);
        }
        harness.get_by_label("尤里新兵 · INIT").click();
        harness.run();
    }
    let doc = editor.session.document.as_ref().unwrap();
    assert_eq!(
        startup_garrison::infantry(doc, doc.record(id).unwrap()).as_deref(),
        Some("INIT")
    );
    assert_eq!(mission::ids(doc, Kind::Team).len(), 1);
    editor.history(false, &scene);
    assert_eq!(
        editor.property_draft.startup_garrison.as_deref(),
        Some("E1")
    );
    editor.history(false, &scene);
    let doc = editor.session.document.as_ref().unwrap();
    assert!(startup_garrison::infantry(doc, doc.record(id).unwrap()).is_none());
    editor.history(true, &scene);
    editor.history(true, &scene);
    let doc = editor.session.document.as_ref().unwrap();
    assert_eq!(
        startup_garrison::infantry(doc, doc.record(id).unwrap()).as_deref(),
        Some("INIT")
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn property_edit_preserves_non_utf8_tail_and_aircraft_uses_its_own_recruitment_columns() {
    let (mut editor, _, root) = editor();
    let mut scene = terrain_scene();
    Arc::make_mut(&mut scene.catalog)
        .object_types
        .insert("Aircraft".into(), vec!["ORCA".into()]);
    editor.attach(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    let id = doc
        .add_record("Aircraft", [20, 20], "Neutral", "ORCA")
        .unwrap();
    let mut r = doc.records()[&id].clone();
    r.value.extend_from_slice(b",\xd6\xd0,extension");
    doc.set(Target::Record(id), Some(Value::Record(r.clone())))
        .unwrap();
    doc.commit("fixture");
    editor.cache(&scene);
    editor.select(Some(id));
    editor.property_draft.extra.insert(6, "Hunt".into());
    editor.property_draft.extra.insert(8, "100".into());
    editor.property_draft.extra.insert(10, "0".into());
    editor.apply_object_properties(&scene, &r, id).unwrap();
    let r = editor.session.document.as_ref().unwrap().records()[&id].clone();
    assert!(r.value.ends_with(b",\xd6\xd0,extension"));
    assert_eq!(r.fields()[10], "0");
    assert_eq!(r.fields()[11], "1");
    let (_, map) = crate::map::SourceMap::parse(
        "reopen.map".into(),
        "fixture".into(),
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
    )
    .unwrap();
    let entity = map.entities.iter().find(|r| r.type_id == "ORCA").unwrap();
    assert_eq!(entity.veterancy, Some(100));
    assert!(!entity.recruitable_a && entity.recruitable_b);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn house_choices_track_pending_creates_deletes_and_history_without_reopening() {
    use ra2_map_document::mission::{self, Kind};
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    mission::create(
        editor.session.document.as_mut().unwrap(),
        Kind::House,
        "CustomHouse",
        "Neutral",
        None,
    )
    .unwrap();
    assert!(editor.houses(&scene).contains(&"CustomHouse".into()));
    editor.commit(&scene, "new house");
    editor.history(false, &scene);
    assert!(!editor.houses(&scene).contains(&"CustomHouse".into()));
    editor.history(true, &scene);
    assert!(editor.houses(&scene).contains(&"CustomHouse".into()));
    mission::delete(
        editor.session.document.as_mut().unwrap(),
        Kind::House,
        "CustomHouse",
    )
    .unwrap();
    editor.commit(&scene, "delete house");
    assert!(!editor.houses(&scene).contains(&"CustomHouse".into()));
    editor.history(false, &scene);
    assert!(editor.houses(&scene).contains(&"CustomHouse".into()));
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cell_tag_clipboards_preserve_legacy_payloads_and_respect_hidden_layer_on_paste() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor
        .session
        .document
        .as_mut()
        .unwrap()
        .set_ini("CellTags", "20020", Some(b"TAG_SHARED".to_vec()))
        .unwrap();
    editor.commit(&scene, "tag fixture");
    editor.gesture.region.cells.insert([20, 20]);
    editor.region_action(&scene, Action::Copy);
    let clip = editor.region_clipboard().unwrap();
    assert_eq!(
        clip.cells[0].cell_tag.as_deref(),
        Some(b"TAG_SHARED".as_slice())
    );
    let json = serde_json::to_value(clip).unwrap();
    let mut legacy = json.clone();
    legacy["layers"]
        .as_object_mut()
        .unwrap()
        .remove("cell_tags");
    for cell in legacy["cells"].as_array_mut().unwrap() {
        cell.as_object_mut().unwrap().remove("cell_tag");
    }
    let old: Clipboard = serde_json::from_value(legacy).unwrap();
    assert!(!old.layers.cell_tags);
    assert!(old.cells[0].cell_tag.is_none());
    let copied: Clipboard = serde_json::from_value(json).unwrap();
    assert_eq!(
        copied.cells[0].cell_tag.as_deref(),
        Some(b"TAG_SHARED".as_slice())
    );
    editor.task_labels = false;
    editor.tool = Tool::Paste;
    editor.pointer(&scene, Some([21, 20]), true, false, true, None);
    assert!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .ini_value("CellTags", "20021")
            .is_none()
    );
    editor.region_action(&scene, Action::Cut);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .ini_text("CellTags", "20020"),
        "TAG_SHARED"
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn derelict_property_checkbox_and_gate_delete_are_undoable() {
    use egui_kittest::kittest::Queryable as _;
    use vera20k_core::rules::ini_parser::IniFile;
    let (mut editor, _, root) = editor();
    let mut scene = terrain_scene();
    let catalog = Arc::make_mut(&mut scene.catalog);
    catalog
        .object_types
        .insert("Structures".into(), vec!["GATE".into()]);
    catalog.overlays = vec!["WALL".into()];
    catalog.rules = IniFile::from_str("[WALL]\nWall=yes\n");
    catalog.wall_buildings.gdi_gate_one = Some("GATE".into());
    editor.attach(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    let id = doc
        .add_record("Structures", [20, 20], "Neutral", "GATE")
        .unwrap();
    doc.set(Target::Overlay([19, 20]), Some(Value::Overlay(0, 2)))
        .unwrap();
    doc.commit("gate");
    editor.cache(&scene);
    editor.select(Some(id));
    {
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([700., 950.])
            .build_ui(|ui| editor.selection_properties(ui, &scene));
        harness.get_by_label("VERA 废弃建筑").click();
        harness.run();
    }
    let doc = editor.session.document.as_ref().unwrap();
    let key = doc.record(id).unwrap().key.clone();
    assert!(doc.record(id).unwrap().derelict);
    assert_eq!(doc.ini_text("VeraDerelicts", &key), "yes");
    editor.delete(&scene);
    let doc = editor.session.document.as_ref().unwrap();
    assert_eq!(doc.overlay([19, 20]), (0, 0));
    assert_eq!(doc.ini_text("VeraDerelicts", &key), "");
    editor.history(false, &scene);
    let doc = editor.session.document.as_ref().unwrap();
    assert!(doc.record(id).unwrap().derelict);
    assert_eq!(doc.overlay([19, 20]), (0, 2));
    editor.history(false, &scene);
    assert!(
        !editor
            .session
            .document
            .as_ref()
            .unwrap()
            .record(id)
            .unwrap()
            .derelict
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
