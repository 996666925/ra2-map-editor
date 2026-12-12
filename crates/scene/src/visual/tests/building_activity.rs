//! Bounded activity composition, independent of animation sampling/lifecycles.
use super::*;
use ra2_map_assets::map_sprites::HouseBlackoutSprite;

fn activity_image(source: &DecodedImage, size: [u32; 2], offset: [i32; 2]) -> Arc<DecodedImage> {
    let mut image = source.clone();
    image.info.width = size[0];
    image.info.height = size[1];
    image.info.offset = offset;
    image.info.name = "activity-composite.shp".into();
    let pixels = (size[0] * size[1]) as usize;
    image.indices = vec![1; pixels];
    image.rgba = [180, 80, 20, 255].repeat(pixels);
    image.model_remap_gain = None;
    // A distinct final pixel stands in for a supplied bib/body composite.
    image.rgba[(pixels - 1) * 4..].copy_from_slice(&[20, 180, 80, 255]);
    Arc::new(image)
}

#[test]
fn building_activity_replaces_body_and_shadow_without_mutating_published_passes() {
    for voxel in [false, true] {
        let fixture = if voxel {
            ra2_map_assets::test_support::Fixture::with_voxel_turret()
        } else {
            ra2_map_assets::test_support::Fixture::with_shp_turret()
        };
        // Give the ordinary body a real shadow so None must remove it.
        let path = fixture.0.join("body.shp");
        let mut bytes = std::fs::read(&path).unwrap();
        let end = bytes.len();
        bytes[end - 2..].copy_from_slice(&[1, 1]);
        std::fs::write(path, bytes).unwrap();
        let bytes = ra2_map_document::new_map::NewMapOptions {
            width: 20,
            height: 20,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let (source, _) =
            crate::map::SourceMap::parse("activity.map".into(), "test".into(), bytes).unwrap();
        let mut doc = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
        doc.add_record("Structures", [20, 20], "Neutral", "GUN")
            .unwrap();
        doc.add_record("Units", [21, 20], "Neutral", "TANK")
            .unwrap();
        doc.commit("place");
        let mut install = fixture.install();
        install.catalog =
            ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
        let scene = crate::map::load_scene_bytes(
            &mut install,
            "activity.map",
            "test".into(),
            doc.snapshot().bytes().unwrap(),
            std::time::Instant::now(),
        )
        .unwrap();
        let doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
        let owner = doc
            .record_iter()
            .find(|(_, r)| r.section == "Structures")
            .unwrap()
            .0;
        let unit = doc
            .record_iter()
            .find(|(_, r)| r.section == "Units")
            .unwrap()
            .0;
        let source = &scene.visual;
        assert!(source.has_building_activity_pose(owner));
        assert!(!source.has_house_blackout_pose(owner));
        let published_draws = source.draws.clone();
        let published_surfaces = source.surfaces.clone();
        let normal = source.object_preview_controlled(owner, &|| false).unwrap();
        let normal_image = normal
            .render_controlled(ViewOptions::default(), &|| false)
            .unwrap();
        let record = &source.records[&(owner, false)];
        assert!(!record.passes[1].is_empty());
        let template = &source.building_activities[&owner];
        let appearance = &scene.sprites.objects[&("Structures".into(), "GUN".into())];
        let pose = HouseBlackoutSprite {
            body: activity_image(appearance.image(0), [5, 3], [-5, -6]),
            shadow: Some(activity_image(appearance.image(0), [7, 2], [-3, 2])),
        };
        for with_shadow in [true, false] {
            let supplied = HouseBlackoutSprite {
                body: Arc::clone(&pose.body),
                shadow: with_shadow.then(|| Arc::clone(pose.shadow.as_ref().unwrap())),
            };
            let preview = source
                .object_preview_building_activity_controlled(owner, &supplied, &|| false)
                .unwrap();
            let body = preview.draws().iter().find(|d| d.writes).unwrap();
            let original_body = &source.draws[record.passes[2].start];
            let position = sprite_position(template.point, &supplied.body);
            assert_eq!(body.position, [position.x, position.y]);
            assert_eq!(body.base, original_body.base);
            assert_eq!(body.tint, original_body.tint);
            assert_eq!(body.layer, original_body.layer);
            assert_eq!(body.owner, Some(owner));
            let body_surface = &preview.visual.surfaces[body.surface];
            assert_eq!(body_surface.original, supplied.body.rgba);
            assert_eq!(body_surface.size, [5, 3]);
            let expected_count =
                normal.draws().len() - record.passes[1].len() + usize::from(with_shadow);
            assert_eq!(preview.draws().len(), expected_count);
            // Every non-body, non-shadow published pass is still shared verbatim,
            // including voxel parts within the body range and sorted SHP turrets.
            for (index, old) in source.draws.iter().enumerate() {
                let retained = old.owner == Some(owner) && index != record.passes[2].start;
                if retained {
                    assert!(preview.draws().iter().any(|new| {
                        let mut normalized = new.clone();
                        normalized.surface = old.surface;
                        normalized == *old
                            && Arc::ptr_eq(
                                &preview.visual.surfaces[new.surface],
                                &source.surfaces[old.surface],
                            )
                    }));
                }
            }
            let mut bounds = egui::Rect::NOTHING;
            for draw in preview.draws() {
                let surface = &preview.visual.surfaces[draw.surface];
                bounds = bounds.union(egui::Rect::from_min_size(
                    draw.position.into(),
                    surface.size.map(|n| n as f32).into(),
                ));
            }
            let expected = egui::Rect::from_min_max(bounds.min.floor(), bounds.max.ceil());
            assert_eq!(preview.bounds(), expected);
            assert_eq!(
                preview.size(),
                [expected.width() as u32, expected.height() as u32]
            );
            preview
                .render_controlled(ViewOptions::default(), &|| false)
                .unwrap();
            assert!(
                preview
                    .render_controlled(ViewOptions::default(), &|| true)
                    .is_err()
            );
        }
        // A legal empty activity pose removes the old body/shadow rather than
        // reviving the map's static frame. Independent turrets remain visible.
        let mut empty_body = activity_image(appearance.image(0), [1, 1], [0, 0]);
        Arc::make_mut(&mut empty_body).rgba.fill(0);
        Arc::make_mut(&mut empty_body).indices.fill(0);
        let empty = source
            .object_preview_building_activity_controlled(
                owner,
                &HouseBlackoutSprite {
                    body: empty_body,
                    shadow: None,
                },
                &|| false,
            )
            .unwrap();
        let body_index = empty
            .draws()
            .iter()
            .position(|draw| {
                let surface = &empty.visual.surfaces[draw.surface];
                surface.size == [1, 1] && surface.rgba.iter().all(|&b| b == 0)
            })
            .expect("transparent body replaces the old body");
        let actual = empty
            .render_controlled(ViewOptions::default(), &|| false)
            .unwrap();
        let mut only_retained_passes = empty.visual.clone();
        only_retained_passes.draws.remove(body_index);
        let expected = only_retained_passes
            .raster_controlled(
                empty.bounds(),
                empty.size(),
                ViewOptions {
                    objects: true,
                    overlays: true,
                    framework: false,
                    ..Default::default()
                },
                &|| false,
            )
            .unwrap();
        assert_eq!(actual.rgba, expected);
        assert!(
            empty.draws().len() < normal.draws().len(),
            "old shadow was removed"
        );
        let restored = source
            .object_preview_building_activity_controlled(owner, &pose, &|| false)
            .unwrap()
            .render_controlled(ViewOptions::default(), &|| false)
            .unwrap();
        assert_ne!(actual.rgba, restored.rgba);

        assert!(source.draws == published_draws);
        assert!(
            source
                .surfaces
                .iter()
                .zip(&published_surfaces)
                .all(|(a, b)| Arc::ptr_eq(a, b))
        );
        assert_eq!(
            source
                .object_preview_controlled(owner, &|| false)
                .unwrap()
                .render_controlled(ViewOptions::default(), &|| false)
                .unwrap()
                .rgba,
            normal_image.rgba
        );
        for unavailable in [unit, u64::MAX] {
            assert!(!source.has_building_activity_pose(unavailable));
            assert!(
                source
                    .object_preview_building_activity_controlled(unavailable, &pose, &|| false,)
                    .is_err()
            );
        }
        assert!(
            source
                .object_preview_building_activity_controlled(owner, &pose, &|| true)
                .is_err()
        );
        let mut invalid = HouseBlackoutSprite {
            body: Arc::clone(&pose.body),
            shadow: None,
        };
        Arc::make_mut(&mut invalid.body).rgba.clear();
        assert!(
            source
                .object_preview_building_activity_controlled(owner, &invalid, &|| false)
                .is_err()
        );
        Arc::make_mut(&mut invalid.body).info.width = 8193;
        assert!(
            source
                .object_preview_building_activity_controlled(owner, &invalid, &|| false)
                .is_err()
        );

        // Force an unchanged record through incremental reuse without building assets again.
        let reused = VisualScene::build_cached(
            &scene,
            &install,
            scene.resolved.as_deref().unwrap(),
            ra2_map_document::lighting::Profile::Normal,
            Some(SceneReuse::Records(source)),
            &|| false,
        )
        .unwrap();
        assert!(reused.has_building_activity_pose(owner));
        assert_eq!(
            reused
                .object_preview_building_activity_controlled(owner, &pose, &|| false)
                .unwrap()
                .render_controlled(ViewOptions::default(), &|| false)
                .unwrap()
                .rgba,
            source
                .object_preview_building_activity_controlled(owner, &pose, &|| false)
                .unwrap()
                .render_controlled(ViewOptions::default(), &|| false)
                .unwrap()
                .rgba
        );
    }
}
