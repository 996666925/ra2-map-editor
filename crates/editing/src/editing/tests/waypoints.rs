use super::*;
use egui_kittest::kittest::Queryable as _;

#[test]
fn waypoint_number_property_edits_canvas_selection_and_preserves_history() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor
        .session
        .document
        .as_mut()
        .unwrap()
        .waypoint(42, [20, 20])
        .unwrap();
    editor.commit(&scene, "fixture");
    let id = editor
        .records
        .iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == "42")
        .map(|(&id, _)| id)
        .unwrap();
    editor.waypoint = 99;
    editor.pointer(&scene, Some([20, 20]), true, false, true, Some(id));
    assert_eq!(editor.selected, Some(id));
    assert_eq!(editor.property_draft.waypoint, 42);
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
            .with_size([650., 500.])
            .build_ui(|ui| editor.selection_properties(ui, &scene));
        let delete_rect = harness.get_by_label("删除选中对象 / 航点").rect();
        assert!(harness.query_by_label("取消本次输入").is_none());
        harness.get_by_label("航点编号").focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.get_by_label("航点编号").type_text("73");
        harness.run();
        assert!(harness.query_by_label("取消本次输入").is_none());
        assert_eq!(
            harness.get_by_label("删除选中对象 / 航点").rect(),
            delete_rect
        );
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert!(harness.query_by_label("取消本次输入").is_none());
        assert_eq!(
            harness.get_by_label("删除选中对象 / 航点").rect(),
            delete_rect
        );
    }
    assert_eq!(editor.selected, Some(id));
    assert_eq!(editor.records[&id].key, "73");
    assert!(editor.marker_cache.waypoint(42).is_none());
    assert_eq!(editor.marker_cache.waypoint(73).unwrap().id, id);
    assert_eq!(editor.tool, Tool::Select);
    assert_eq!(editor.records[&id].cell(), Some([20, 20]));
    assert_eq!(
        editor
            .marker_geometry()
            .iter()
            .find(|marker| marker.id == id)
            .unwrap()
            .label,
        "WP 73"
    );
    assert_eq!(
        editor.waypoint, 99,
        "the placement-tool number must not change"
    );
    assert!(!editor.object_properties_dirty());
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
    assert_eq!(editor.property_draft.waypoint, 42);
    assert_eq!(editor.marker_cache.waypoint(42).unwrap().cell, [20, 20]);
    assert!(editor.marker_cache.waypoint(73).is_none());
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
    assert_eq!(editor.property_draft.waypoint, 73);
    assert_eq!(editor.marker_cache.waypoint(73).unwrap().id, id);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn waypoint_number_property_rejects_collisions_and_undo_cancels_input() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    doc.waypoint(42, [20, 20]).unwrap();
    doc.waypoint(73, [21, 20]).unwrap();
    editor.commit(&scene, "fixture");
    let id = editor
        .records
        .iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == "42")
        .map(|(&id, _)| id)
        .unwrap();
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
            .with_size([650., 500.])
            .build_ui(|ui| editor.selection_properties(ui, &scene));
        harness.get_by_label("航点编号").focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.get_by_label("航点编号").type_text("73");
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
        harness.get_by_label("尚未生效：航点编号 73 已存在");
        assert!(harness.query_by_label("取消本次输入").is_none());
    }
    assert!(editor.object_properties_dirty());
    assert_eq!(editor.property_draft.waypoint, 73);
    assert_eq!(editor.records[&id].key, "42");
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
    editor.history(false, &scene);
    assert_eq!(editor.records[&id].key, "42");
    assert_eq!(editor.property_draft.waypoint, 42);
    assert!(editor.property_error.is_empty());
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
        before
    );
    assert_eq!(
        editor.session.document.as_ref().unwrap().undo_name(),
        Some("fixture")
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

fn marker_frame(
    editor: &Editor,
    ctx: &egui::Context,
    scene: &MapScene,
    rect: egui::Rect,
    camera: &crate::camera::MapCamera,
    pointer: Option<egui::Pos2>,
) -> (Option<u64>, BTreeMap<String, egui::Rect>) {
    let mut hit = None;
    let output = crate::test_support::run_ui(ctx, Default::default(), |ui| {
        hit = editor.markers(ui.painter(), scene, rect, camera, pointer);
    });
    (hit, marker_text_rects(&output))
}

fn marker_text_rects(output: &egui::FullOutput) -> BTreeMap<String, egui::Rect> {
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some((
                text.galley.text().to_owned(),
                egui::Rect::from_min_size(text.pos, text.galley.size()),
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn stacked_waypoint_numbers_are_individually_pickable_after_pan_and_zoom() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    // Import order is not numeric. This exceeds the number of free directions
    // around a single diamond, and mixes a player flag with mission waypoints.
    let numbers = [
        42, 430, 44, 45, 73, 2, 98, 99, 100, 81, 93, 94, 95, 96, 97, 120,
    ];
    for number in numbers {
        doc.waypoint(number, [20, 20]).unwrap();
    }
    e.commit(&scene, "stacked waypoints");
    let mut sorted = numbers;
    sorted.sort_unstable();
    let rows = (0..e.marker_cache.waypoint_count())
        .map(|row| e.marker_cache.waypoint_at_row(row))
        .filter(|m| m.cell == [20, 20])
        .map(|m| e.records()[&m.id].key.parse::<u32>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rows, sorted);
    let rect = egui::Rect::from_min_size(egui::pos2(45., 70.), egui::vec2(640., 480.));
    let origin = e
        .marker_geometry()
        .iter()
        .find(|m| m.label == "WP 42")
        .unwrap()
        .origin;
    for (center, zoom) in [
        (origin, 1.),
        (origin + egui::vec2(50., -35.), 1.75),
        (origin, 0.25),
    ] {
        let camera = crate::camera::MapCamera { center, zoom };
        let frame = |e: &Editor, pointer| marker_frame(e, &ctx, &scene, rect, &camera, pointer);
        let (_, labels) = frame(&e, None);
        let mut previous: Option<egui::Rect> = None;
        for n in sorted {
            let current = labels[&n.to_string()];
            assert!(rect.contains_rect(current));
            if let Some(prev) = previous {
                assert!(
                    current.top() >= prev.bottom()
                        || (current.top() == prev.top() && current.left() >= prev.right())
                );
            }
            previous = Some(current);
        }
        for number in numbers {
            let number = number.to_string();
            let pointer = Some(labels[&number].center());
            let (hit, hovered) = frame(&e, pointer);
            assert_eq!(e.records()[&hit.unwrap()].key, number);
            assert_eq!(hovered[&number], labels[&number]);
            e.layers[2] = false;
            let (hit, hidden) = frame(&e, pointer);
            assert_eq!(hit, None);
            assert!(!hidden.contains_key(&number));
            e.layers[2] = true;
        }
    }
    // With no room for the whole grid, the sidebar selection still needs
    // to identify the requested number without covering its own diamond.
    let selected = e.marker_cache.waypoint(120).unwrap().id;
    e.select(Some(selected));
    let rect = egui::Rect::from_center_size(rect.center(), egui::vec2(110., 86.));
    let camera = crate::camera::MapCamera {
        center: origin,
        zoom: 1.,
    };
    let frame = |pointer| marker_frame(&e, &ctx, &scene, rect, &camera, pointer);
    let (_, labels) = frame(None);
    let badge = labels["120"];
    assert!(rect.contains_rect(badge));
    assert!(!badge.contains(rect.center()));
    assert_eq!(frame(Some(badge.center())).0, Some(selected));
    assert_eq!(frame(Some(rect.center())).0, Some(selected));
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn waypoint_and_missing_sprite_share_a_cell_but_have_separate_handles() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    doc.waypoint(42, [20, 20]).unwrap();
    let object = doc
        .add_record("Units", [20, 20], "Neutral", "MISSING_A")
        .unwrap();
    e.commit(&scene, "waypoint over missing sprite");
    let waypoint = e
        .marker_geometry()
        .iter()
        .find(|m| m.label == "WP 42")
        .unwrap();
    let rect = egui::Rect::from_min_size(egui::pos2(45., 70.), egui::vec2(640., 480.));
    let camera = crate::camera::MapCamera {
        center: waypoint.origin,
        zoom: 1.,
    };
    let hit = |e: &Editor, point| marker_frame(e, &ctx, &scene, rect, &camera, Some(point)).0;
    assert_eq!(hit(&e, rect.center()), Some(waypoint.id));
    assert_eq!(hit(&e, rect.center() + egui::vec2(0., 14.)), Some(object));
    e.layers[2] = false;
    assert_eq!(hit(&e, rect.center()), Some(object));
    e.layers[2] = true;
    e.edit_document(&scene, "nearby waypoint", |doc| doc.waypoint(43, [21, 21]))
        .unwrap();
    let camera = crate::camera::MapCamera {
        zoom: 0.5,
        ..camera
    };
    let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        e.markers(ui.painter(), &scene, rect, &camera, None);
    });
    // At half zoom the next waypoint sits where the object handle would be.
    let handle = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(r) if r.rect.width() <= 10. && r.rect.height() == r.rect.width() => {
                Some(r.rect.center())
            }
            _ => None,
        })
        .unwrap();
    let hit = |p| marker_frame(&e, &ctx, &scene, rect, &camera, Some(p)).0;
    assert_eq!(hit(handle), Some(object));
    assert_eq!(
        e.records()[&hit(rect.center() + egui::vec2(0., 15.)).unwrap()].key,
        "43"
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn waypoint_placement_preview_avoids_existing_number_without_editing_the_map() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let at = [20, 20];
    e.session
        .document
        .as_mut()
        .unwrap()
        .waypoint(42, at)
        .unwrap();
    e.commit(&scene, "existing waypoint");
    let before = e.document().unwrap().snapshot().bytes().unwrap();
    e.waypoint = 73;
    e.activate_tool(Tool::Waypoint);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
    let camera = crate::camera::MapCamera {
        center: e
            .marker_geometry()
            .iter()
            .find(|m| m.label == "WP 42")
            .unwrap()
            .origin,
        zoom: 1.,
    };
    let frame = |e: &mut Editor| {
        crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            let mut labels = MarkerLabels::new(rect);
            e.draw_markers(
                ui.painter(),
                &scene,
                &mut labels,
                &camera,
                Some(rect.center()),
            );
            e.draw_region_preview(ui.painter(), &scene, &mut labels, &camera, Some(at));
        })
    };
    let labels = marker_text_rects(&frame(&mut e));
    assert!(!labels["42"].intersects(labels["73"]));
    assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), before);

    e.pointer(&scene, Some(at), true, false, true, None);
    assert!(e.marker_geometry().iter().any(|m| m.label == "WP 73"));
    // With the pointer still in place the committed number replaces the preview.
    let output = frame(&mut e);
    let count = output
        .shapes
        .iter()
        .filter(
            |shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "73"),
        )
        .count();
    assert_eq!(count, 1);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn placement_previews_the_final_extended_start_and_accepts_wide_cells() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    for n in 0..8 {
        doc.waypoint(n, [16 + n as u16, 20]).unwrap();
    }
    doc.set_ini("Basic", "MaxPlayers", Some(b"9".to_vec()))
        .unwrap();
    e.commit(&scene, "one player start missing");
    e.activate_tool(Tool::Waypoint);
    e.waypoint = 8;
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
    let frame = |e: &mut Editor, at| {
        let camera = crate::camera::MapCamera {
            center: object_markers::cell_center(
                at,
                terrain_tools::value(e.document().unwrap(), &scene, at).level,
            ),
            zoom: 1.,
        };
        crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            e.region_preview(ui.painter(), &scene, rect, &camera, Some(at));
        })
    };
    let at = [24, 20];
    // The flag occupies the left portion of a start badge, shifting its text.
    let preview = marker_text_rects(&frame(&mut e, at))["8"];
    assert!(preview.center().x > rect.center().x + 5.);
    assert!(e.marker_cache.waypoint(8).is_none());
    e.pointer(&scene, Some(at), true, false, true, None);
    assert!(e.marker_cache.waypoint(8).unwrap().player_start);
    let wide = frame(&mut e, [1000, 512]);
    assert!(wide.shapes.iter().any(|s| matches!(
        &s.shape,
        egui::Shape::Rect(r) if r.fill == Color32::from_rgb(90, 225, 170)
    )));
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn missing_sprite_markers_pick_the_center_and_hover_only_the_nearest_object() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    let id = doc
        .add_record("Units", [20, 20], "Neutral", "MISSING_A")
        .unwrap();
    doc.add_record("Units", [21, 20], "Neutral", "MISSING_B")
        .unwrap();
    e.commit(&scene, "missing sprites");
    let marker = e.marker_geometry().iter().find(|m| m.id == id).unwrap();
    assert!(marker.image.is_none());
    let center = marker.origin;
    let rect = egui::Rect::from_min_size(egui::pos2(45., 70.), egui::vec2(640., 480.));
    // At half zoom the neighboring anchor is less than 18 points away.
    for zoom in [1., 0.5] {
        let camera = crate::camera::MapCamera { center, zoom };
        let frame = |e: &Editor| marker_frame(e, &ctx, &scene, rect, &camera, Some(rect.center()));
        let (hit, labels) = frame(&e);
        assert_eq!(hit, Some(id));
        assert!(labels.keys().any(|s| s.contains("MISSING_A")));
        assert!(!labels.keys().any(|s| s.contains("MISSING_B")));
        e.layers[1] = false;
        let (hit, hidden) = frame(&e);
        assert_eq!(hit, None);
        assert!(!hidden.keys().any(|s| s.contains("MISSING_")));
        e.layers[1] = true;
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cached_waypoint_role_follows_extended_player_count_and_undo() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    // Keep the full sequence in place so only MaxPlayers changes.
    for n in 2..=8 {
        doc.waypoint(n, [16 + n as u16, 20]).unwrap();
    }
    e.commit(&scene, "mission waypoints");
    let is_start = |e: &Editor| {
        e.marker_geometry()
            .iter()
            .find(|m| m.label == "WP 8")
            .unwrap()
            .player_start
    };
    assert!(!is_start(&e));
    ra2_map_document::player_starts::set_count(e.session.document.as_mut().unwrap(), 9).unwrap();
    e.commit(&scene, "nine players");
    assert!(is_start(&e));
    e.history(false, &scene);
    assert!(!is_start(&e));
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn five_digit_waypoint_stays_readable_and_pickable_at_canvas_corners() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.session
        .document
        .as_mut()
        .unwrap()
        .waypoint(18_277, [20, 20])
        .unwrap();
    e.commit(&scene, "five digit waypoint");
    let marker = e
        .marker_geometry()
        .iter()
        .find(|m| m.label == "WP 18277")
        .unwrap();
    let rect = egui::Rect::from_min_size(egui::pos2(45., 70.), egui::vec2(640., 480.));
    let inset = rect.shrink(1.);
    for corner in [
        inset.left_top(),
        inset.right_top(),
        inset.left_bottom(),
        inset.right_bottom(),
    ] {
        let camera = crate::camera::MapCamera {
            center: marker.origin + (rect.center() - corner),
            zoom: 1.,
        };
        let frame = |pointer| marker_frame(&e, &ctx, &scene, rect, &camera, pointer);
        let (_, labels) = frame(None);
        let text = labels["18277"];
        assert!(rect.contains_rect(text), "{corner:?}: {text:?}");
        for point in [text.left_center(), text.right_center()] {
            assert_eq!(frame(Some(point)).0, Some(marker.id));
        }
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}
