use super::*;

#[test]
fn invalid_subtile_brush_reserves_one_wrapped_warning_for_all_cells() {
    let (mut editor, ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor.activate_terrain_mode(TerrainMode::Subtile);
    editor.template_level = Some(128);
    editor.radius = 3;
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let viewport = egui::Rect::from_min_size(egui::pos2(40., 20.), egui::vec2(180., 300.));
    let mut labels = MarkerLabels::new(viewport);
    let camera = crate::camera::MapCamera {
        center: scene.bounds.center(),
        zoom: 1.,
    };
    let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        editor.draw_terrain_preview(
            ui.painter(),
            &scene,
            &mut labels,
            &camera,
            Some([20, 20]),
            false,
        );
    });
    let mut warnings = output.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(text) => Some(text),
        _ => None,
    });
    let warning = warnings.next().expect("brush error");
    assert!(warnings.next().is_none());
    assert!((2..=3).contains(&warning.galley.rows.len()));
    let caption = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.stroke.color == Color32::LIGHT_RED => Some(r.rect),
            _ => None,
        })
        .expect("warning border");
    assert!(viewport.contains_rect(caption));
    let target = egui::Rect::from_center_size(
        caption.center_bottom() + egui::vec2(0., 10.),
        egui::Vec2::splat(10.),
    );
    let number = labels.place(target, egui::vec2(24., 20.), false).unwrap();
    assert!(!caption.intersects(number));
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn eraser_hover_previews_the_cells_erased_at_each_brush_size_and_view() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.activate_tool(Tool::Erase);
    let center = [20, 20];
    let doc = e.session.document.as_mut().unwrap();
    let mut raised = terrain_tools::value(doc, &scene, center);
    raised.level = 4;
    doc.set(Target::Terrain(center), Some(Value::Terrain(raised)))
        .unwrap();
    e.commit(&scene, "raised preview cell");
    let color = Color32::from_rgb(245, 150, 80);
    let rect = egui::Rect::from_min_size(egui::pos2(30., 50.), egui::vec2(900., 700.));
    for flat in [false, true] {
        e.flat_view = flat;
        for size in [5, 3, 2] {
            // Leave the first case at the default; later cases exercise resizing.
            if !flat && size == 5 {
                assert_eq!(e.erase_brush_size, 5);
            }
            e.erase_brush_size = size;
            let camera = crate::camera::MapCamera {
                center: scene.bounds.center(),
                zoom: 0.75,
            };
            let before = e
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap();
            let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
                e.terrain_preview(ui.painter(), &scene, rect, &camera, Some(center));
            });
            let paths: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Path(path) if path.fill == color.gamma_multiply(0.12) => {
                        Some(path)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(
                paths.len(),
                usize::from(size * size),
                "hover must show the whole brush"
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
            e.pointer(&scene, Some(center), true, true, false, None);
            assert_eq!(paths.len(), e.gesture.feedback.len());
            for cell in &e.gesture.feedback {
                let points = if flat {
                    crate::flat_view::points(*cell, rect, &camera)
                } else {
                    let level =
                        terrain_tools::value(e.session.document.as_ref().unwrap(), &scene, *cell)
                            .level;
                    let (x, y) = vera20k_core::map::terrain::iso_to_screen(cell[0], cell[1], level);
                    let center = rect.min
                        + (egui::pos2(x + 30., y + 15.) - camera.world_rect(rect).min)
                            * camera.zoom;
                    [[0., -15.], [30., 0.], [0., 15.], [-30., 0.]]
                        .map(|[x, y]| center + egui::vec2(x, y) * camera.zoom)
                };
                assert!(
                    paths.iter().any(|p| p.points == points),
                    "no preview for erased cell {cell:?}"
                );
            }
            let initial_feedback = e.gesture.feedback.clone();
            let drag_to = [center[0] + 1, center[1]];
            e.pointer(&scene, Some(drag_to), false, true, false, None);
            assert!(e.gesture.feedback.len() > initial_feedback.len());
            assert!(initial_feedback.is_subset(&e.gesture.feedback));
            let feedback = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
                e.markers(ui.painter(), &scene, rect, &camera, None);
            });
            assert!(
                feedback.shapes.iter().any(|shape| {
                    matches!(&shape.shape, egui::Shape::Path(path)
                    if path.fill == Color32::from_rgba_unmultiplied(70, 220, 180, 55))
                }),
                "erasing must show the brushed cells while dragging"
            );
            e.pointer(&scene, Some(drag_to), false, false, true, None);
            assert!(
                e.gesture.feedback.is_empty(),
                "release must clear the erased-cell feedback"
            );
            let released = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
                e.markers(ui.painter(), &scene, rect, &camera, None);
            });
            assert!(
                released.shapes.iter().all(|shape| {
                    !matches!(&shape.shape, egui::Shape::Path(path)
                    if path.fill == Color32::from_rgba_unmultiplied(70, 220, 180, 55))
                }),
                "release must remove the green trail"
            );
        }
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn terrain_template_ghost_matches_saved_tile_position_at_multiple_heights_and_zooms() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "ghost.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut editor, ctx, root) = editor();
    editor.attach(&scene);
    editor.tool = Tool::Terrain;
    editor.terrain_mode = TerrainMode::Template;
    editor.auto_lat = false;
    for level in [0, 4, 10] {
        editor.template_level = Some(level);
        let at = [20, 20];
        let mut ghost = None;
        for zoom in [0.5, 1., 1.75] {
            let rect = egui::Rect::from_min_size(egui::pos2(71., 37.), egui::vec2(500., 400.));
            let camera = crate::camera::MapCamera {
                center: scene.bounds.center(),
                zoom,
            };
            let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
                editor.terrain_preview(ui.painter(), &scene, rect, &camera, Some(at));
            });
            let mesh = output
                .shapes
                .iter()
                .find_map(|shape| {
                    if let egui::Shape::Mesh(mesh) = &shape.shape
                        && mesh
                            .vertices
                            .iter()
                            .all(|v| v.color == Color32::from_white_alpha(170))
                    {
                        Some(mesh)
                    } else {
                        None
                    }
                })
                .expect("complete template ghost");
            let min = mesh
                .vertices
                .iter()
                .fold(egui::pos2(f32::INFINITY, f32::INFINITY), |p, v| {
                    p.min(v.pos)
                });
            ghost = Some(camera.world_point(rect, min));
            let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], level);
            assert!((ghost.unwrap() - egui::pos2(x, y)).length() < 0.001);
        }
        editor.pointer(&scene, Some(at), true, false, true, None);
        let bytes = editor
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
            bytes,
            Instant::now(),
        )
        .unwrap();
        let cell = placed.cells.iter().find(|c| [c.rx, c.ry] == at).unwrap();
        assert_eq!(cell.z, level);
        let image = placed.image(cell).unwrap();
        assert!(
            (ghost.unwrap()
                - egui::pos2(
                    cell.screen_x + image.offset_x as f32,
                    cell.screen_y + image.offset_y as f32
                ))
            .length()
                < 0.001
        );
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
