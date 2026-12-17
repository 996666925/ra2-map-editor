//! Terrain gesture regressions by authoring operation.
use super::*;
use crate::test_support::editor;

fn scene() -> MapScene {
    scene_at_level(4)
}

fn scene_at_level(level: u8) -> MapScene {
    scene_from_fixture(
        &ra2_map_assets::test_support::Fixture::with_authoring(),
        level,
    )
}

fn scene_from_fixture(f: &ra2_map_assets::test_support::Fixture, level: u8) -> MapScene {
    let mut install = f.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    crate::map::load_scene_bytes(
        &mut install,
        "plateau.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 40,
            height: 40,
            level,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap()
}

fn polyline_key(e: &mut Editor, ctx: &egui::Context, scene: &MapScene, key: egui::Key) {
    let input = egui::RawInput {
        events: vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }],
        ..Default::default()
    };
    let _ = crate::test_support::run_ui(ctx, input, |ui| e.shortcuts(ui.ctx(), scene));
}

fn assert_repair_ghost(multi: bool) {
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    let brush = scene
        .brushes
        .iter()
        .find(|b| {
            let t = &scene.palette.templates[&(b.key.tile_id, 0)];
            scene.palette.groups.get(&b.key.tile_id).is_some_and(|g| {
                g.category == ra2_map_assets::terrain_library::TerrainCategory::Cliff
            }) && (t.width > 1) == multi
                && t.cells[usize::from(b.key.sub_tile)].is_some_and(|s| s.height == 4)
        })
        .unwrap();
    let at = [36, 36];
    e.session
        .document
        .as_mut()
        .unwrap()
        .set(
            Target::Terrain(at),
            Some(Value::Terrain(crate::document::TerrainValue {
                tile: brush.raw,
                sub: brush.key.sub_tile,
                level: 0,
                ice: 0,
            })),
        )
        .unwrap();
    e.session.document.as_mut().unwrap().commit("old subtile");
    e.activate_terrain_mode(TerrainMode::CliffHeightRepair);
    e.pointer(&scene, Some(at), true, true, false, None);
    let camera = crate::camera::MapCamera {
        center: scene.bounds.center(),
        zoom: 0.75,
    };
    let mut expected = egui::Rect::NOTHING;
    let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        let image = &scene.palette.images[&brush.key];
        let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], 4);
        let origin = egui::pos2(
            x + image.info.offset[0] as f32,
            y + image.info.offset[1] as f32,
        );
        expected = egui::Rect::from_min_size(
            ui.max_rect().min + (origin - camera.world_rect(ui.max_rect()).min) * camera.zoom,
            egui::vec2(image.info.width as f32, image.info.height as f32) * camera.zoom,
        );
        e.terrain_preview(ui.painter(), &scene, ui.max_rect(), &camera, Some(at));
    });
    let meshes: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Mesh(m)
                if m.vertices
                    .iter()
                    .all(|v| v.color == Color32::from_white_alpha(180)) =>
            {
                Some(m)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        meshes.len(),
        1,
        "a partial multi-cell cliff still needs an individual subtile ghost"
    );
    assert_eq!(meshes[0].calc_bounds(), expected);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

mod agent_paths;
mod bridges;
mod joining;
mod plateaus;
mod polylines;
mod ramps;
mod repair;
mod road_routes;
