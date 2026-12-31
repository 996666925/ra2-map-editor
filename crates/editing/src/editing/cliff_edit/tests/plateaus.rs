use super::*;

#[test]
fn plateau_preview_is_cached_and_matches_release_even_after_tool_and_height_change() {
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    e.tool = Tool::Terrain;
    e.terrain_mode = TerrainMode::Plateau;
    e.template_level = Some(4);
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.pointer(&scene, Some([30, 30]), true, true, false, None);
    e.pointer(&scene, Some([38, 38]), false, true, false, None);
    let plan = e
        .gesture
        .plateau
        .generate(
            e.session.document.as_ref().unwrap(),
            &scene,
            [38, 38],
            CutOptions::default(),
        )
        .unwrap();
    let same = e
        .gesture
        .plateau
        .generate(
            e.session.document.as_ref().unwrap(),
            &scene,
            [38, 38],
            CutOptions::default(),
        )
        .unwrap();
    assert!(Arc::ptr_eq(&plan, &same));
    let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        e.terrain_preview(
            ui.painter(),
            &scene,
            ui.max_rect(),
            &crate::camera::MapCamera {
                center: scene.bounds.center(),
                zoom: 0.75,
            },
            Some([38, 38]),
        );
    });
    assert!(output.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Mesh(m) if m.vertices.iter().all(|v|v.color==Color32::from_white_alpha(180)))));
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
    e.template_level = Some(0);
    e.tool = Tool::Erase;
    e.pointer(&scene, None, false, false, true, None);
    for (&at, &v) in &plan.edits {
        assert_eq!(e.session.document.as_ref().unwrap().terrain(at), Some(v));
    }
    let after = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.history(false, &scene);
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
    e.history(true, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn plateau_templates_follow_the_camera_and_yield_to_the_terrain_pass() {
    let (mut editor, ctx, root) = editor();
    let scene = scene();
    editor.attach(&scene);
    editor.activate_terrain_mode(TerrainMode::Plateau);
    let end = [38, 38];
    editor.pointer(&scene, Some([30, 30]), true, true, false, None);
    let plan = editor.plateau_preview_plan(&scene, end).unwrap();
    let stamp = &plan.cliffs[0];
    let image = &scene.palette.previews[&(stamp.tile, 0)];
    let [x, y] = stamp.origin.map(f32::from);
    let origin = egui::pos2((x - y) * 30., (x + y - f32::from(stamp.base)) * 15.)
        + egui::vec2(image.info.offset[0] as f32, image.info.offset[1] as f32);
    let rect = egui::Rect::from_min_size(egui::pos2(40., 60.), egui::vec2(900., 600.));
    for zoom in [0.5, 1.25] {
        let camera = crate::camera::MapCamera {
            center: origin + egui::vec2(60., 30.),
            zoom,
        };
        let expected = egui::Rect::from_min_size(
            rect.min + (origin - camera.world_rect(rect).min) * zoom,
            egui::vec2(image.info.width as f32, image.info.height as f32) * zoom,
        );
        for replaces_terrain in [false, true] {
            let frame = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
                editor.plateau_preview(
                    ui.painter(),
                    &scene,
                    &mut MarkerLabels::new(rect),
                    &camera,
                    end,
                    replaces_terrain,
                );
            });
            let ghosts: Vec<_> = frame
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Mesh(mesh)
                        if mesh
                            .vertices
                            .iter()
                            .all(|v| v.color == Color32::from_white_alpha(180)) =>
                    {
                        Some(mesh.calc_bounds())
                    }
                    _ => None,
                })
                .collect();
            if replaces_terrain {
                assert!(ghosts.is_empty());
            } else {
                assert!(ghosts.contains(&expected));
            }
            assert!(frame.shapes.iter().any(
                |s| matches!(&s.shape, egui::Shape::Path(p) if p.closed && p.points.len() == 4)
            ));
        }
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn outline_release_includes_final_point_and_escape_cancels_without_history() {
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    e.tool = Tool::Terrain;
    e.terrain_mode = TerrainMode::CliffOutline;
    e.pointer(&scene, Some([28, 28]), true, true, false, None);
    for at in [[46, 28], [46, 34], [35, 34], [35, 46]] {
        e.pointer(&scene, Some(at), false, true, false, None);
    }
    e.pointer(&scene, Some([28, 46]), false, false, true, None);
    assert!(!e.status.starts_with("本笔未修改"), "{}", e.status);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .terrain([30, 40])
            .unwrap()
            .level,
        8
    );
    e.history(false, &scene);
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.terrain_mode = TerrainMode::Plateau;
    e.pointer(&scene, Some([30, 30]), true, true, false, None);
    e.pointer(&scene, Some([38, 38]), false, true, false, None);
    let input = egui::RawInput {
        events: vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }],
        ..Default::default()
    };
    let _ = crate::test_support::run_ui(&ctx, input, |ui| e.shortcuts(ui.ctx(), &scene));
    assert!(!e.gesture_active());
    assert!(e.gesture.plateau.gesture.is_none());
    e.pointer(&scene, Some([38, 38]), false, false, true, None);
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
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn tall_plateau_gesture_automatically_infers_base_above_fourteen_and_undoes_once() {
    let (mut e, _, root) = editor();
    let scene = scene();
    e.attach(&scene);
    for cell in &scene.cells {
        let at = [cell.rx, cell.ry];
        let mut v = terrain_tools::value(e.session.document.as_ref().unwrap(), &scene, at);
        v.level = 24;
        e.session
            .document
            .as_mut()
            .unwrap()
            .set(Target::Terrain(at), Some(Value::Terrain(v)))
            .unwrap();
    }
    e.commit(&scene, "high ground");
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.tool = Tool::Terrain;
    e.terrain_mode = TerrainMode::Plateau;
    e.pointer(&scene, Some([30, 30]), true, true, false, None);
    e.pointer(&scene, Some([42, 42]), false, true, false, None);
    let p = e.plateau_preview_plan(&scene, [42, 42]).unwrap();
    assert_eq!(p.base, 24);
    assert_eq!(p.edits[&[35, 35]].level, 28);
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
    e.pointer(&scene, None, false, false, true, None);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .terrain([35, 35])
            .unwrap()
            .level,
        28
    );
    let after = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.history(false, &scene);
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
    e.history(true, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn plateau_cut_defaults_to_rectangle_and_can_remove_the_whole_plateau() {
    let (mut e, _, root) = editor();
    let scene = scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    cliff_authoring::reshape(
        doc,
        &scene,
        cliff_tools::rectangle([26, 26], [50, 50]),
        4,
        false,
    )
    .unwrap()
    .apply(doc)
    .unwrap();
    e.commit(&scene, TerrainMode::Plateau.name());
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.activate_terrain_mode(TerrainMode::PlateauCut);
    assert_eq!(e.plateau_cut_method, PlateauCutMethod::Rectangle);

    let (start, end) = ([24, 24], [52, 52]);
    e.pointer(&scene, Some(start), true, true, false, None);
    e.pointer(&scene, Some(end), false, true, false, None);
    let plan = e.plateau_preview_plan(&scene, end).unwrap();
    assert_eq!(plan.edits[&[38, 38]].level, 4);
    assert!(plan.cliffs.is_empty());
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

    e.pointer(&scene, Some(end), false, false, true, None);
    let doc = e.session.document.as_ref().unwrap();
    assert!(!e.gesture_active(), "{}", e.status);
    assert_eq!(doc.undo_name(), Some(TerrainMode::PlateauCut.name()));
    for (&at, &v) in &plan.edits {
        assert_eq!(doc.terrain(at), Some(v));
    }
    let after = doc.snapshot().bytes().unwrap();
    e.history(false, &scene);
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
    e.history(true, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn plateau_cut_two_click_draft_updates_settings_and_is_one_history_entry() {
    use egui_kittest::kittest::Queryable as _;
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    cliff_authoring::reshape(
        doc,
        &scene,
        cliff_tools::rectangle([26, 26], [50, 50]),
        4,
        false,
    )
    .unwrap()
    .apply(doc)
    .unwrap();
    e.commit(&scene, TerrainMode::Plateau.name());
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.activate_terrain_mode(TerrainMode::PlateauCut);
    let mut harness = egui_kittest::Harness::<Editor>::builder()
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_accessibility_check(false)
        .with_size([420., 600.])
        .build_ui_state(|ui, e| e.plateau_options(ui, &scene), e);
    harness.run();
    assert!(harness.query_by_label("指定低地基准高度").is_some());
    assert!(harness.query_by_label("削切方向").is_none());
    harness.get_by_label("两点切线").click();
    harness.run();
    assert!(harness.query_by_label("指定低地基准高度").is_none());
    assert!(harness.query_by_label("削切方向").is_some());
    harness.get_by_label("矩形拖选").click();
    harness.run();
    assert!(harness.query_by_label("指定低地基准高度").is_some());
    harness.get_by_label("两点切线").click();
    harness.run();
    assert_eq!(
        harness.state().plateau_cut_method,
        PlateauCutMethod::TwoPoint
    );
    let e = harness.state_mut();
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

    let start = [38, 20];
    let short = [38, 22];
    let end = [38, 49];
    assert_eq!(
        terrain_tools::value(e.session.document.as_ref().unwrap(), &scene, start).level,
        4
    );
    e.pointer(&scene, Some(start), true, true, false, None);
    let camera = crate::camera::MapCamera {
        center: scene.bounds.center(),
        zoom: 0.75,
    };
    let first_frame = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        e.terrain_preview(ui.painter(), &scene, ui.max_rect(), &camera, Some(start));
    });
    assert!(first_frame.shapes.iter().any(|s| matches!(&s.shape,
        egui::Shape::Text(t) if t.galley.text().contains("点击第二点提交")
    )));
    assert!(
        e.gesture.plateau.cache.preview.is_none(),
        "a stationary first point needs no plan"
    );
    e.pointer(&scene, Some(end), false, true, false, None);
    e.pointer(&scene, Some(end), false, false, true, None);
    assert!(
        e.gesture_active(),
        "drag and release don't place the second point"
    );
    let assert_cut_guide = |e: &mut Editor, side| {
        let frame = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            e.terrain_preview(ui.painter(), &scene, ui.max_rect(), &camera, Some(end));
        });
        let segments: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::LineSegment { points, stroke }
                    if stroke.color == Color32::from_rgb(80, 220, 170) =>
                {
                    Some(*points)
                }
                _ => None,
            })
            .collect();
        let [line, ticks @ ..] = &segments[..] else {
            panic!("missing cut line");
        };
        assert_eq!(ticks.len(), 3);
        let along = (line[1] - line[0]).normalized();
        let right = egui::vec2(-along.y, along.x);
        let sign = if side == CutSide::Left { -1. } else { 1. };
        for tick in ticks {
            let delta = tick[1] - tick[0];
            assert!((delta.dot(right) - sign * 6.).abs() < 0.01);
            assert!(delta.dot(along).abs() < 0.01);
        }
    };
    assert_cut_guide(e, CutSide::Left);
    let left = e.plateau_preview_plan(&scene, end).unwrap();
    let same_ray = e.plateau_preview_plan(&scene, [38, 45]).unwrap();
    assert!(Arc::ptr_eq(&left, &same_ray));
    assert!(e.plateau_preview_plan(&scene, short).is_err());
    e.pointer(&scene, Some(short), true, false, true, None);
    assert!(
        e.gesture_active(),
        "a line stopping short of the cliff keeps the anchor active"
    );
    assert!(e.status.contains("切线尚未穿过悬崖"));
    assert!(Arc::ptr_eq(
        &left,
        &e.plateau_preview_plan(&scene, end).unwrap()
    ));
    assert_eq!(left.edits[&[45, 40]].level, 4);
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

    e.pointer(&scene, Some(start), true, false, true, None);
    assert!(
        e.gesture_active(),
        "a duplicate endpoint keeps the anchor active"
    );
    assert!(e.status.contains("切线需要两个不同的点"));
    e.plateau_preview_plan(&scene, end).unwrap();
    harness.run();
    harness.get_by_label("矩形拖选").click();
    harness.run();
    harness.get_by_label("右侧").click();
    harness.run();
    harness.get_by_label("指定削切高度").click();
    harness.run();
    assert_eq!(harness.state().cliff_cut.target, Some(4));
    harness
        .get_by_role_and_label(egui::accesskit::Role::Slider, "目标高度")
        .set_value_accesskit(6.);
    harness.run();
    let mut e = harness.into_state();
    assert_eq!(e.plateau_cut_method, PlateauCutMethod::TwoPoint);
    assert_eq!(e.cliff_cut.side, CutSide::Right);
    assert_eq!(e.cliff_cut.target, Some(6));
    assert_cut_guide(&mut e, CutSide::Right);
    let right = e.plateau_preview_plan(&scene, end).unwrap();
    assert_eq!(right.edits[&[32, 40]].level, 6);
    assert!(!right.edits.contains_key(&[45, 40]));
    assert!(Arc::ptr_eq(
        &right,
        &e.plateau_preview_plan(&scene, end).unwrap()
    ));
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

    let mut draw_order = PreviewDrawOrder::default();
    let cached_order = draw_order.edits(&right);
    assert_eq!(cached_order.len(), right.edits.len());
    assert!(cached_order.windows(2).all(|pair| {
        let key = |[x, y]: Cell| (u32::from(x) + u32::from(y), x);
        key(pair[0].0) < key(pair[1].0)
    }));
    assert!(
        draw_order
            .edits(&left)
            .iter()
            .any(|&(at, _)| at == [45, 40])
    );

    let mut alternate = scene.clone();
    alternate.palette = self::scene().palette;
    let error = e.plateau_preview_plan(&alternate, end).err().unwrap();
    assert!(error.to_string().contains("地图或地形资源已变化"));
    e.pointer(&alternate, Some(end), true, false, true, None);
    assert!(e.gesture_active());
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

    polyline_key(&mut e, &ctx, &scene, egui::Key::Escape);
    assert!(!e.gesture_active());
    assert!(e.gesture.plateau.gesture.is_none());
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
    e.pointer(&scene, Some(start), true, false, true, None);
    e.pointer(&scene, Some(end), true, false, true, None);
    let doc = e.session.document.as_ref().unwrap();
    assert!(!e.gesture_active());
    assert_eq!(doc.undo_name(), Some(TerrainMode::PlateauCut.name()));
    for (&at, &v) in &right.edits {
        assert_eq!(doc.terrain(at), Some(v));
    }
    let after = doc.snapshot().bytes().unwrap();
    let pending = e
        .cut_terrain_preview(&scene, None)
        .expect("retain committed cut while the scene updates");
    assert_eq!(pending.edits, right.edits);
    e.history(false, &scene);
    assert!(
        e.cut_terrain_preview(&scene, None).is_none(),
        "undo clears the retained cut"
    );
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
    e.pointer(&scene, Some(start), true, false, true, None);
    e.pointer(&scene, Some(end), true, false, true, None);
    assert!(e.cut_terrain_preview(&scene, None).is_some());
    let mut published = scene.clone();
    published.visual = Arc::new((*scene.visual).clone());
    assert!(
        e.cut_terrain_preview(&published, None).is_none(),
        "the published scene takes over rendering"
    );
    e.history(false, &scene);
    e.history(true, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn rectangle_cut_respects_explicit_base_and_freezes_it_for_the_gesture() {
    let (mut e, _, root) = editor();
    let scene = scene_at_level(0);
    e.attach(&scene);
    for (start, end, base) in [([28, 28], [54, 54], 0), ([36, 36], [46, 46], 4)] {
        cliff_authoring::reshape(
            e.session.document.as_ref().unwrap(),
            &scene,
            cliff_tools::rectangle(start, end),
            base,
            false,
        )
        .unwrap()
        .apply(e.session.document.as_mut().unwrap())
        .unwrap();
        e.commit(&scene, "nested terrace");
    }
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let (start, end) = ([32, 40], [40, 43]);
    e.activate_terrain_mode(TerrainMode::PlateauCut);

    // A fixed lower-tier base must still reject the upper wall, even if the
    // setting changes after mouse-down. It must not silently auto-select it.
    e.template_level = Some(0);
    e.pointer(&scene, Some(start), true, true, false, None);
    e.template_level = Some(4);
    let error = e.plateau_preview_plan(&scene, end).err().unwrap();
    assert!(error.to_string().contains("一次只能切除一层"), "{error:#}");
    e.pointer(&scene, Some(end), false, false, true, None);
    assert!(!e.gesture_active());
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

    // Automatic selection also freezes its mode for the current gesture.
    e.template_level = None;
    e.pointer(&scene, Some(start), true, true, false, None);
    e.template_level = Some(0);
    let automatic = e.plateau_preview_plan(&scene, end).unwrap();
    assert_eq!(automatic.base, 4);
    e.cancel_active(&scene);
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

    e.template_level = Some(4);
    e.pointer(&scene, Some(start), true, true, false, None);
    // Freeze the checkbox and its value at mouse-down, just like other tools.
    e.template_level = None;
    let first = e.plateau_preview_plan(&scene, [40, 42]).unwrap();
    assert_eq!(first.base, 4);
    e.template_level = Some(0);
    e.pointer(&scene, Some(end), false, true, false, None);
    let plan = e.plateau_preview_plan(&scene, end).unwrap();
    let expected = cliff_authoring::rectangle_cut(
        e.session.document.as_ref().unwrap(),
        &scene,
        start,
        cliff_tools::rectangle(start, end),
        Some(4),
    )
    .unwrap();
    assert_eq!(plan.base, 4);
    assert_eq!(plan.edits, expected.edits);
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
    e.pointer(&scene, Some(end), false, false, true, None);
    assert!(!e.gesture_active());
    let doc = e.session.document.as_ref().unwrap();
    for (&at, &terrain) in &plan.edits {
        assert_eq!(terrain_tools::value(doc, &scene, at), terrain, "{at:?}");
    }
    for (at, level) in [(start, 4), ([39, 41], 4), ([44, 44], 8)] {
        assert_eq!(terrain_tools::value(doc, &scene, at).level, level, "{at:?}");
    }
    let after = doc.snapshot().bytes().unwrap();
    assert_ne!(after, before);
    e.history(false, &scene);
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
    e.history(true, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn rectangle_cut_options_panel_controls_the_cut_tier() {
    use egui_kittest::kittest::Queryable as _;

    let (mut e, _, root) = editor();
    let scene = scene_at_level(0);
    e.attach(&scene);
    for (lo, hi, base) in [(28, 54, 0), (36, 46, 4)] {
        cliff_authoring::reshape(
            e.session.document.as_ref().unwrap(),
            &scene,
            cliff_tools::rectangle([lo; 2], [hi; 2]),
            base,
            false,
        )
        .unwrap()
        .apply(e.session.document.as_mut().unwrap())
        .unwrap();
        e.commit(&scene, "nested terrace");
    }
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.activate_terrain_mode(TerrainMode::PlateauCut);
    let mut harness = egui_kittest::Harness::<Editor>::builder()
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_accessibility_check(false)
        .with_size([420., 600.])
        .build_ui_state(|ui, e| e.plateau_options(ui, &scene), e);
    harness.run();
    assert_eq!(harness.state().template_level, None);
    harness.get_by_label("指定低地基准高度").click();
    harness.run();
    assert_eq!(harness.state().template_level, Some(0));
    harness
        .get_by_role_and_label(egui::accesskit::Role::Slider, "低地高度")
        .set_value_accesskit(4.);
    harness.run();
    assert_eq!(harness.state().template_level, Some(4));
    harness.get_by_label("两点切线").click();
    harness.run();
    harness.get_by_label("矩形拖选").click();
    harness.run();
    assert_eq!(harness.state().template_level, Some(4));

    let (start, end) = ([32, 40], [40, 43]);
    let e = harness.state_mut();
    e.pointer(&scene, Some(start), true, true, false, None);
    e.pointer(&scene, Some(end), false, true, false, None);
    let plan = e.plateau_preview_plan(&scene, end).unwrap();
    assert_eq!(plan.base, 4);
    e.pointer(&scene, Some(end), false, false, true, None);
    assert!(!e.gesture_active());
    let doc = e.session.document.as_ref().unwrap();
    for (&at, &terrain) in &plan.edits {
        assert_eq!(terrain_tools::value(doc, &scene, at), terrain, "{at:?}");
    }
    assert_eq!(terrain_tools::value(doc, &scene, [39, 41]).level, 4);
    assert_eq!(terrain_tools::value(doc, &scene, [44, 44]).level, 8);
    e.history(false, &scene);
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

    // A fixed height without a matching tier must fail instead of falling
    // back to whichever plateau happens to be beneath the pointer.
    harness
        .get_by_role_and_label(egui::accesskit::Role::Slider, "低地高度")
        .set_value_accesskit(8.);
    harness.run();
    let e = harness.state_mut();
    assert_eq!(e.template_level, Some(8));
    e.pointer(&scene, Some(start), true, true, false, None);
    let error = e.plateau_preview_plan(&scene, end).err().unwrap();
    assert!(
        error.to_string().contains("没有可切除的同层高台"),
        "{error:#}"
    );
    e.pointer(&scene, Some(end), false, false, true, None);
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

    harness.get_by_label("指定低地基准高度").click();
    harness.run();
    assert_eq!(harness.state().template_level, None);
    let e = harness.state_mut();
    e.pointer(&scene, Some(start), true, true, false, None);
    let automatic = e.plateau_preview_plan(&scene, end).unwrap();
    assert_eq!(automatic.base, 4);
    assert_eq!(automatic.edits, plan.edits);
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
    e.pointer(&scene, Some(end), false, false, true, None);
    for (&at, &terrain) in &automatic.edits {
        assert_eq!(
            terrain_tools::value(e.session.document.as_ref().unwrap(), &scene, at),
            terrain
        );
    }
    e.history(false, &scene);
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
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}
