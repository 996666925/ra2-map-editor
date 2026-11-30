use super::*;

#[test]
fn voxel_turret_keeps_independent_z_seed_for_every_facing_and_height() {
    for level in [0, 4, 36] {
        let mut previous = None;
        for adjust in [-60, 60] {
            let fixture = ra2_map_assets::test_support::Fixture::with_voxel_turret();
            let (_, scene, id) = turret_scene(&fixture, 512, adjust, level, None);
            let draws: Vec<_> = scene
                .visual
                .draws
                .iter()
                .filter(|d| d.owner == Some(id))
                .collect();
            assert_eq!(draws.len(), 2);
            assert!(draws[0].writes);
            assert!(!draws[1].writes);
            let image = &scene.visual.surfaces[draws[1].surface];
            let row = if level > 20 { 1200 } else { 600 };
            let top = draws[1].position[1] as i32 - row;
            let expected = native_z::sprite_row_z(
                ZGradient::Vertical,
                top,
                image.size[1] as i32,
                adjust - i32::from(level) * 15,
                0,
            );
            assert_eq!(image.depth[0] as i32, expected);
            if let Some(depth) = previous {
                assert_ne!(image.depth, depth);
            }
            previous = Some(image.depth.clone());
            let appearance = &scene.sprites.objects[&("Structures".into(), "GUN".into())];
            assert_eq!(appearance.voxel_turret.as_ref().unwrap().facings.len(), 32);
        }
    }
}

#[test]
fn turret_preview_pixel_and_bounds_match_native_projection_on_both_sides_of_map() {
    for offset in [[1, -10], [-1, -10], [7, -10], [-13, 11]] {
        let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
        let path = fixture.0.join("rulesmd.ini");
        let rules = std::fs::read_to_string(&path).unwrap().replace(
            "TurretAnimYSort=512",
            &format!(
                "TurretAnimX={}\nTurretAnimY={}\nTurretAnimYSort=512",
                offset[0], offset[1]
            ),
        );
        std::fs::write(path, rules).unwrap();
        let path = fixture.0.join("artmd.ini");
        std::fs::write(
            &path,
            std::fs::read_to_string(&path)
                .unwrap()
                .replace("NormalZAdjust=60", "NormalZAdjust=60\nXDrawOffset=50"),
        )
        .unwrap();
        let install = fixture.install();
        let catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
        let sprites = ra2_map_assets::sprites::SpritePalette::load(&install, &catalog);
        let appearance = &sprites.objects[&("Structures".into(), "GUN".into())];
        let turret = appearance.shp_turret.as_ref().unwrap();
        for at in [[20, 20], [21, 20], [20, 21]] {
            let image = appearance.image_at(0, at);
            let p = image
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .position(|p| p == &[200, 0, 0, 255])
                .unwrap();
            let (x, y) = vera20k_core::util::lepton::absolute_leptons_to_screen(
                i32::from(at[0]) * 256,
                i32::from(at[1]) * 256,
                0,
            );
            let preview = sprite_position([x + 50., y], image);
            let (tx, ty) = vera20k_core::util::lepton::absolute_leptons_to_screen(
                i32::from(at[0]) * 256 + turret.world_offset[0],
                i32::from(at[1]) * 256 + turret.world_offset[1],
                0,
            );
            assert_eq!(
                [
                    preview.x + (p % image.info.width as usize) as f32,
                    preview.y + (p / image.info.width as usize) as f32
                ],
                [tx - 1., ty],
                "offset={offset:?}, at={at:?}"
            );
        }
    }
}

#[test]
fn packed_turret_materials_and_shadows_keep_picking_and_export_in_sync() {
    for (translucency, selector) in [(25, 2), (50, 4), (75, 6)] {
        let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
        let path = fixture.0.join("artmd.ini");
        let art=std::fs::read_to_string(&path).unwrap().replace("LoopEnd=32",
            &format!("LoopEnd=32\nShouldUseCellDrawer=no\nTranslucency={translucency}\nUseNormalLight=yes\nShadow=yes"));
        std::fs::write(path, art).unwrap();
        let mut palette = vec![0; 768];
        palette[9..12].copy_from_slice(&[0, 0, 50]);
        std::fs::write(fixture.0.join("anim.pal"), palette).unwrap();
        let (_, scene, id) = turret_scene(&fixture, 512, -30, 0, None);
        let draw = scene
            .visual
            .draws
            .iter()
            .find(|d| d.owner == Some(id) && !d.writes)
            .unwrap();
        assert_eq!(scene.visual.surfaces[draw.surface].blend, selector);
        assert_eq!(draw.tint, [1.; 3]);
        let rgb = ra2_map_voxel::packed_blend([60, 80, 100], [0, 0, 200], selector);
        let expected = [rgb[0], rgb[1], rgb[2], 255];
        assert_eq!(
            scene.visual.sample(egui::pos2(-0.5, 615.5), unlit()),
            (expected, Some(id))
        );
        let rect = egui::Rect::from_min_size(egui::pos2(-1., 615.), egui::vec2(2., 1.));
        assert_eq!(
            &scene.visual.raster(rect, [2, 1], unlit()).unwrap()[..4],
            &expected
        );
    }
    // A physical shadow at a different crop is independently visible, while
    // Flat and Shadow=no never manufacture one. It does not own picking.
    for shadow in [true, false] {
        let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
        let path = fixture.0.join("artmd.ini");
        std::fs::write(
            &path,
            std::fs::read_to_string(&path).unwrap().replace(
                "LoopEnd=32",
                &format!("LoopEnd=32\nShadow={}", if shadow { "yes" } else { "no" }),
            ),
        )
        .unwrap();
        let path = fixture.0.join("guntur.shp");
        let mut bytes = std::fs::read(&path).unwrap();
        for frame in 32..64usize {
            let header = 8 + 24 * frame;
            bytes[header..header + 2].copy_from_slice(&2u16.to_le_bytes());
            bytes[8 + 64 * 24 + frame * 2] = 3;
        }
        std::fs::write(path, bytes).unwrap();
        let (_, scene, id) = turret_scene(&fixture, 512, -30, 0, None);
        let masks: Vec<_> = scene
            .visual
            .draws
            .iter()
            .filter(|d| scene.visual.surfaces[d.surface].blend == 1)
            .collect();
        assert_eq!(masks.len(), usize::from(shadow));
        if shadow {
            assert_eq!(masks[0].owner, None);
            assert_eq!(
                scene.visual.sample(egui::pos2(0.5, 615.5), unlit()).1,
                Some(id)
            );
        }
    }
}

#[test]
fn shp_turret_y_sort_changes_painter_order_without_changing_pixel_depth() {
    for (neighbor, behind, front) in [(None, -1, 1), (Some(("Units", "TANK")), 255, 257)] {
        let mut depths = Vec::new();
        for (y_sort, expected) in [
            (
                behind,
                if neighbor.is_some() {
                    [0, 200, 0, 255]
                } else {
                    [60, 80, 100, 255]
                },
            ),
            (front, [200, 0, 0, 255]),
        ] {
            let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
            let (_, scene, gun_id) = turret_scene(&fixture, y_sort, -30, 0, neighbor);
            let draws: Vec<_> = scene
                .visual
                .draws
                .iter()
                .filter(|draw| draw.owner == Some(gun_id))
                .collect();
            assert_eq!(draws.len(), 2);
            let turret = draws.iter().find(|draw| !draw.writes).unwrap();
            depths.push(scene.visual.surfaces[turret.surface].depth.clone());
            let point = egui::pos2(-0.5, 615.5);
            let sample = scene.visual.sample(point, unlit());
            assert_eq!(sample.0, expected, "YSort={y_sort}, neighbor={neighbor:?}");
            if y_sort == front {
                assert_eq!(sample.1, Some(gun_id));
            }
            let rect = egui::Rect::from_min_size(egui::pos2(-1., 615.), egui::vec2(2., 1.));
            let raster = scene.visual.raster(rect, [2, 1], unlit()).unwrap();
            assert_eq!(&raster[..4], &expected);
            assert_eq!(
                &raster[4..],
                &[60, 80, 100, 255],
                "transparent turret pixel keeps the body"
            );
        }
        assert_eq!(depths[0], depths[1], "YSort must not be added to pixel Z");
    }
}

#[test]
fn shp_turret_z_adjust_tests_body_and_neighbor_depth_at_each_height() {
    for level in [0, 4, 12, 36] {
        for (neighbor, z_adjust, expected) in [
            (None, 100, [60, 80, 100, 255]),
            (None, -30, [200, 0, 0, 255]),
            (Some(("Structures", "BLOCK")), 30, [0, 0, 200, 255]),
            (Some(("Structures", "BLOCK")), -30, [200, 0, 0, 255]),
        ] {
            let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
            let (_, scene, gun_id) = turret_scene(&fixture, 512, z_adjust, level, neighbor);
            let turret = scene
                .visual
                .draws
                .iter()
                .find(|draw| draw.owner == Some(gun_id) && !draw.writes)
                .unwrap();
            let surface = &scene.visual.surfaces[turret.surface];
            let row = if level > 20 { 1200 } else { 600 };
            let top = turret.position[1] as i32 - row;
            let lift = vera20k_core::util::native_x87::adjust_for_z_standard(
                i32::from(level) * vera20k_core::util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS,
            );
            let expected_z =
                native_z::sprite_row_z(ZGradient::Vertical, top, 1, z_adjust - 2 - lift, 0);
            assert_eq!(i32::from(surface.depth[0]), expected_z);
            let point = egui::pos2(-0.5, row as f32 + 15.5 - lift as f32);
            assert_eq!(
                scene.visual.sample(point, unlit()).0,
                expected,
                "level={level}, ZAdjust={z_adjust}, neighbor={neighbor:?}"
            );
        }
    }
}

#[test]
fn shp_turret_offsets_and_flat_depth_use_the_animation_coordinate() {
    let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
    let path = fixture.0.join("rulesmd.ini");
    let rules = std::fs::read_to_string(&path).unwrap().replace(
        "TurretAnimYSort=512",
        "TurretAnimX=7\nTurretAnimY=-10\nTurretAnimYSort=512",
    );
    std::fs::write(path, rules).unwrap();
    let path = fixture.0.join("artmd.ini");
    let art = std::fs::read_to_string(&path)
        .unwrap()
        .replace(
            "NormalZAdjust=60",
            "NormalZAdjust=60\nXDrawOffset=11\nYDrawOffset=7",
        )
        .replace(
            "LoopEnd=32",
            "LoopEnd=32\nXDrawOffset=3\nYDrawOffset=4\nFlat=yes",
        );
    std::fs::write(path, art).unwrap();
    let (_, scene, id) = turret_scene(&fixture, 512, -30, 4, None);
    let draws: Vec<_> = scene
        .visual
        .draws
        .iter()
        .filter(|draw| draw.owner == Some(id))
        .collect();
    let body = draws.iter().find(|draw| draw.writes).unwrap();
    let turret = draws.iter().find(|draw| !draw.writes).unwrap();
    assert_eq!(body.position, [10., 562.]);
    assert_eq!(turret.position, [9., 549.]);
    assert_eq!(
        i32::from(scene.visual.surfaces[turret.surface].depth[0]),
        native_z::sprite_row_z(ZGradient::Flat, -51, 1, -30 + 4 - 3 - 60, 0),
    );
    let appearance = &scene.sprites.objects[&("Structures".into(), "GUN".into())];
    let preview = appearance.image(0);
    let point = object_anchor(
        &MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone()).records()[&id],
        appearance,
        416,
    );
    assert_eq!(sprite_position(point, preview), egui::pos2(9., 549.));
}

#[test]
fn shp_turret_record_reuse_matches_full_reload_through_move_and_history() {
    use ra2_map_document::document::{Target, Value};
    let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
    let (mut install, mut scene, _) = turret_scene(&fixture, 257, -30, 4, Some(("Units", "TANK")));
    let mut doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    let gun_id = doc
        .records()
        .into_iter()
        .find(|(_, record)| record.type_id() == "GUN")
        .unwrap()
        .0;
    let rect = egui::Rect::from_min_size(egui::pos2(-4., 550.), egui::vec2(70., 45.));
    for step in 0..3 {
        let before = doc.snapshot();
        match step {
            0 => {
                let record = doc.records()[&gun_id].moved([21, 20]).unwrap();
                doc.set(Target::Record(gun_id), Some(Value::Record(record)))
                    .unwrap();
                doc.commit("move turret building");
            }
            1 => {
                doc.undo();
            }
            _ => {
                doc.redo();
            }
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
        let full = crate::map::load_scene_bytes(
            &mut install,
            "turret.map",
            "full".into(),
            doc.snapshot().bytes().unwrap(),
            std::time::Instant::now(),
        )
        .unwrap();
        assert_eq!(
            updated.visual.raster(rect, [140, 90], unlit()).unwrap(),
            full.visual.raster(rect, [140, 90], unlit()).unwrap(),
            "step {step}"
        );
        for point in [egui::pos2(-0.5, 555.5), egui::pos2(29.5, 570.5)] {
            assert_eq!(
                updated.visual.sample(point, unlit()),
                full.visual.sample(point, unlit()),
                "step {step}"
            );
        }
        assert!(updated.visual.reused_surfaces > 0);
        scene = updated;
    }
}
