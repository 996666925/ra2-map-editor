use super::*;

#[test]
fn placed_object_retains_the_map_pass_order_depth_lighting_and_shared_surfaces() {
    for voxel in [false, true] {
        let fixture = if voxel {
            ra2_map_assets::test_support::Fixture::with_voxel_turret()
        } else {
            ra2_map_assets::test_support::Fixture::with_shp_turret()
        };
        let (_, scene, owner) = turret_scene(&fixture, 512, -30, 4, Some(("Units", "TANK")));
        let preview = scene
            .visual
            .object_preview_controlled(owner, &|| false)
            .unwrap();
        let expected: Vec<_> = scene
            .visual
            .draws
            .iter()
            .enumerate()
            .filter(|(index, draw)| {
                draw.owner == Some(owner)
                    || [false, true]
                        .into_iter()
                        .filter_map(|turret| scene.visual.records.get(&(owner, turret)))
                        .any(|record| record.passes.iter().any(|range| range.contains(index)))
            })
            .map(|(_, draw)| draw)
            .collect();
        assert!(expected.len() >= 2, "keep both body and turret passes");
        assert_eq!(preview.draws().len(), expected.len());
        for (actual, expected) in preview.draws().iter().zip(&expected) {
            let expected_surface = &scene.visual.surfaces[expected.surface];
            let actual_surface = &preview.visual.surfaces[actual.surface];
            assert!(Arc::ptr_eq(expected_surface, actual_surface));
            assert_eq!(actual.position, expected.position);
            assert_eq!(actual.base, expected.base);
            assert_eq!(actual.tint, expected.tint);
            assert_eq!(actual.layer, expected.layer);
            assert_eq!(actual.writes, expected.writes);
            assert_eq!(actual.owner, expected.owner);
        }
        let mut source = scene.visual.as_ref().clone();
        source.draws = expected.iter().map(|draw| (*draw).clone()).collect();
        for lighting in [false, true] {
            for remap in [false, true] {
                let options = ViewOptions {
                    lighting,
                    remap,
                    ..Default::default()
                };
                let image = preview.render_controlled(options, &|| false).unwrap();
                let expected = source
                    .raster(preview.bounds(), preview.size(), options)
                    .unwrap();
                assert_eq!(image.size, preview.size());
                assert_eq!(image.rgba, expected);
                assert!(
                    image
                        .rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|rgba| rgba[..3] != [11, 15, 20])
                );
                assert!(
                    image
                        .rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|rgba| rgba[3] == 255)
                );
            }
        }
    }
}

#[test]
fn isolated_object_excludes_foreign_records_and_keeps_remap_light_controls() {
    let mut source = fixture();
    source.owners.insert(9, ("Units".into(), "0".into()));
    let preview = source.object_preview_controlled(9, &|| false).unwrap();
    assert_eq!(preview.draws().len(), 1);
    let image = preview
        .render_controlled(ViewOptions::default(), &|| false)
        .unwrap();
    assert_eq!(image.rgba, [128, 0, 0, 255, 0, 128, 0, 255]);
    let original = preview.render_controlled(unlit(), &|| false).unwrap();
    assert_eq!(original.rgba, [0, 0, 255, 255, 0, 0, 255, 255]);
    assert!(source.object_preview_controlled(10, &|| false).is_err());
    source.owners.insert(10, ("Waypoints".into(), "0".into()));
    assert!(source.object_preview_controlled(10, &|| false).is_err());
}

#[test]
fn object_preview_bounds_invalid_buffers_budget_and_cancellation_are_checked() {
    let mut source = fixture();
    source.owners.insert(9, ("Units".into(), "0".into()));
    source.draws[1].position = [-1.5, 2.25];
    let preview = source.object_preview_controlled(9, &|| false).unwrap();
    assert_eq!(
        preview.bounds(),
        egui::Rect::from_min_max(egui::pos2(-2., 2.), egui::pos2(1., 4.))
    );
    assert_eq!(preview.size(), [3, 2]);
    assert!(
        preview
            .render_controlled(ViewOptions::default(), &|| true)
            .is_err()
    );
    assert!(source.object_preview_controlled(9, &|| true).is_err());
    let mut far = source.draws[1].clone();
    far.position[0] = 9000.;
    source.draws.push(far);
    assert!(source.object_preview_controlled(9, &|| false).is_err());
    source.draws.pop();
    source.draws[1].position[0] = f32::NAN;
    assert!(source.object_preview_controlled(9, &|| false).is_err());
    source.draws[1].position[0] = 0.;
    Arc::make_mut(&mut source.surfaces[1]).depth.clear();
    assert!(source.object_preview_controlled(9, &|| false).is_err());
}

#[test]
fn placed_object_includes_unpickable_shadow_from_its_cached_passes() {
    let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
    let path = fixture.0.join("artmd.ini");
    let art = std::fs::read_to_string(&path)
        .unwrap()
        .replace("LoopEnd=32", "LoopEnd=32\nShadow=yes");
    std::fs::write(path, art).unwrap();
    let path = fixture.0.join("guntur.shp");
    let mut bytes = std::fs::read(&path).unwrap();
    for frame in 32..64usize {
        let header = 8 + 24 * frame;
        bytes[header..header + 2].copy_from_slice(&2u16.to_le_bytes());
        bytes[8 + 64 * 24 + frame * 2] = 3;
    }
    std::fs::write(path, bytes).unwrap();
    let (_, scene, owner) = turret_scene(&fixture, 512, -30, 0, Some(("Units", "TANK")));
    let preview = scene
        .visual
        .object_preview_controlled(owner, &|| false)
        .unwrap();
    let shadows: Vec<_> = preview
        .draws()
        .iter()
        .filter(|draw| preview.visual.surfaces[draw.surface].blend == 1)
        .collect();
    assert_eq!(shadows.len(), 1);
    assert_eq!(shadows[0].owner, None);
    assert!(
        preview
            .draws()
            .iter()
            .all(|draw| draw.owner.is_none() || draw.owner == Some(owner))
    );
    let image = preview.render_controlled(unlit(), &|| false).unwrap();
    let mut without = preview.visual.clone();
    without
        .draws
        .retain(|draw| without.surfaces[draw.surface].blend != 1);
    assert_ne!(
        image.rgba,
        without
            .raster(preview.bounds(), preview.size(), unlit())
            .unwrap()
    );
}
