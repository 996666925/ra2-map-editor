use super::*;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[test]
fn bridge_pixels_and_ghost_use_span_height_only_for_bridge_objects() {
    use crate::terrain_tools;
    use ra2_map_document::document::{Target, Value};
    let fixture = ra2_map_assets::test_support::Fixture::with_water_vehicle();
    let bridges = ra2_map_assets::test_support::Fixture::with_authoring();
    for file in ["BRIDGE1.tem", "BRIDGE2.tem"] {
        std::fs::copy(bridges.0.join(file), fixture.0.join(file)).unwrap();
    }
    let rules = fixture.0.join("rulesmd.ini");
    let mut bridge_entries = String::from("0=DECK\n");
    // The runtime uses registration order for overlay IDs, even with sparse INI keys.
    for id in 1..24 {
        bridge_entries.push_str(&format!("{id}=OV{id}\n"));
    }
    bridge_entries.push_str("24=BRIDGE1\n25=BRIDGE2\n[DECK]");
    let mut rules_text = std::fs::read_to_string(&rules)
        .unwrap()
        .replace("0=DECK\n[DECK]", &bridge_entries);
    let art = fixture.0.join("artmd.ini");
    let mut art_text = std::fs::read_to_string(&art).unwrap();
    for name in ["BRIDGE1", "BRIDGE2"] {
        rules_text.push_str(&format!("\n[{name}]\nImage={name}\n"));
        art_text.push_str(&format!("\n[{name}]\nTheater=yes\n"));
    }
    std::fs::write(rules, rules_text).unwrap();
    std::fs::write(art, art_text).unwrap();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let bytes = ra2_map_document::new_map::NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) =
        ra2_map_document::source::SourceMap::parse("uneven.map".into(), "test".into(), bytes)
            .unwrap();
    let mut doc = MapDocument::new(source.edit_base.unwrap());
    let anchor_x = [20, 21];
    let anchor_y = [23, 20];
    let atop = [20, 20];
    let below = [22, 20];
    let raised = [21, 21];
    let end = [22, 21];
    for (anchor, overlay, frame, ground_level) in [
        (anchor_x, 24, 0, 4),
        (raised, 24, 0, 6),
        (end, 24, 0, 5),
        (anchor_y, 25, 9, 4),
    ] {
        let level = ra2_map_document::document::TerrainValue {
            level: ground_level,
            ..doc.terrain(anchor).unwrap()
        };
        doc.set(Target::Terrain(anchor), Some(Value::Terrain(level)))
            .unwrap();
        doc.set(
            Target::Overlay(anchor),
            Some(Value::Overlay(overlay, frame)),
        )
        .unwrap();
    }
    let high_id = doc.add_record("Units", atop, "Neutral", "ROBO").unwrap();
    let low_id = doc.add_record("Units", below, "Neutral", "ROBO").unwrap();
    let mut record = doc.records()[&high_id].clone();
    let mut fields = record.fields();
    fields[10] = "1".into();
    record.value = fields.join(",").into_bytes();
    doc.set(Target::Record(high_id), Some(Value::Record(record)))
        .unwrap();
    doc.commit("bridge with two depressed lanes");
    let scene = crate::map::load_scene_bytes(
        &mut install,
        "uneven.map",
        "test".into(),
        doc.snapshot().bytes().unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    let terrain = scene.resolved.as_ref().unwrap();
    assert_eq!(terrain.cell(raised[0], raised[1]).unwrap().level, 6);
    for at in [anchor_x, raised, end] {
        assert_eq!(terrain.corrected_high_bridge_deck_level(at.into()), Some(8));
        assert_eq!(
            terrain_tools::preview_object_world_z(
                &scene,
                at,
                true,
                |c| {
                    let mut value = terrain_tools::value(&doc, &scene, c);
                    if c == at {
                        value.level = 7;
                    }
                    value
                },
                |c| doc.overlay(c).0,
            ),
            8 * GROUND_LEVEL_HEIGHT_LEPTONS
        );
    }
    for at in [atop, below] {
        assert_eq!(
            terrain.corrected_high_bridge_deck_level((at[0], at[1])),
            Some(8)
        );
        let preview_z = |on_bridge, overlay_at| {
            terrain_tools::preview_object_world_z(
                &scene,
                at,
                on_bridge,
                |c| terrain_tools::value(&doc, &scene, c),
                overlay_at,
            )
        };
        let overlays = |c| doc.overlay(c).0;
        assert_eq!(preview_z(true, overlays), 8 * GROUND_LEVEL_HEIGHT_LEPTONS);
        assert_eq!(preview_z(false, overlays), 0);
        assert_eq!(
            terrain_tools::preview_object_world_z(
                &scene,
                at,
                true,
                |c| terrain_tools::value(&doc, &scene, c),
                |_| NO_OVERLAY_ID,
            ),
            BRIDGE_DECK_HEIGHT_LEPTONS
        );
    }
    for (at, original_id, z) in [
        (atop, high_id, 8 * GROUND_LEVEL_HEIGHT_LEPTONS),
        (below, low_id, 0),
    ] {
        let doc_record = doc.records()[&original_id].clone();
        let (id, record) = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone())
            .records()
            .into_iter()
            .find(|(_, r)| r.key == doc_record.key && r.section == "Units")
            .unwrap();
        let appearance = scene
            .object_sprite("Units", "ROBO", at, object_on_bridge(&record))
            .unwrap();
        let expected = sprite_position(
            object_anchor(&record, appearance, z),
            appearance.image_at(0, at),
        );
        let draw = scene
            .visual
            .draws
            .iter()
            .find(|d| d.owner == Some(id))
            .unwrap();
        assert_eq!(draw.position, [expected.x, expected.y]);
    }
}

#[test]
fn water_image_follows_map_rules_cell_land_and_bridge_for_pixels_and_picking() {
    use ra2_map_document::document::{Target, Value};
    let fixture = ra2_map_assets::test_support::Fixture::with_water_vehicle();
    let bytes = ra2_map_document::new_map::NewMapOptions {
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
    let at = [20, 20];
    doc.add_record("Units", at, "Neutral", "ROBO").unwrap();
    let mut value = doc.terrain(at).unwrap();
    value.tile = 1;
    doc.set(Target::Terrain(at), Some(Value::Terrain(value)))
        .unwrap();
    doc.set_ini("ROBO", "WaterImage", Some(b"WATER".to_vec()))
        .unwrap();
    doc.commit("water vehicle");
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = crate::map::load_scene_bytes_interactive_controlled(
        &mut install,
        "water.map",
        "test".into(),
        doc.snapshot().bytes().unwrap(),
        std::time::Instant::now(),
        ra2_map_document::lighting::Profile::Normal,
        &|| false,
    )
    .unwrap();
    assert!(!scene.sprites.complete);
    assert!(scene.sprites.water_objects.contains_key("ROBO"));
    let id = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone())
        .records()
        .into_iter()
        .find(|(_, record)| record.type_id() == "ROBO")
        .unwrap()
        .0;
    let water = scene.object_sprite("Units", "ROBO", at, false).unwrap();
    assert_eq!(water.image(0).info.name, "WATER.vxl");
    assert!(
        scene.catalog.water_images["ROBO"].use_buffer,
        "the actual type owns the drawer style, independently of Image and WaterImage"
    );
    assert_eq!(
        scene
            .object_sprite("Units", "ROBO", at, true)
            .unwrap()
            .image(0)
            .info
            .name,
        "SAM.vxl"
    );
    assert_eq!(
        scene
            .object_sprite("Units", "ROBO", [21, 20], false)
            .unwrap()
            .image(0)
            .info
            .name,
        "SAM.vxl"
    );
    let image = water.image(0);
    assert!(image.indices.contains(&3));
    let draw = scene
        .visual
        .draws
        .iter()
        .find(|draw| draw.owner == Some(id))
        .unwrap();
    let surface = &scene.visual.surfaces[draw.surface];
    assert_eq!(surface.rgba, image.rgba);
    let pixel = image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .position(|pixel| pixel[3] != 0)
        .unwrap();
    let point = egui::pos2(
        draw.position[0] + (pixel % image.info.width as usize) as f32 + 0.5,
        draw.position[1] + (pixel / image.info.width as usize) as f32 + 0.5,
    );
    let expected: [u8; 4] = image.rgba[pixel * 4..pixel * 4 + 4].try_into().unwrap();
    assert_eq!(scene.visual.sample(point, unlit()), (expected, Some(id)));
    assert_eq!(
        scene
            .visual
            .raster(
                egui::Rect::from_min_size(point - egui::vec2(0.5, 0.5), egui::vec2(1., 1.)),
                [1, 1],
                unlit()
            )
            .unwrap(),
        expected
    );
    // A low deck's authoritative Land=Road must also suppress the water art.
    let mut doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    doc.set(Target::Overlay(at), Some(Value::Overlay(0, 0)))
        .unwrap();
    doc.commit("deck");
    let deck = crate::map::load_scene_bytes(
        &mut install,
        "deck.map",
        "test".into(),
        doc.snapshot().bytes().unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    assert_eq!(
        deck.object_sprite("Units", "ROBO", at, false)
            .unwrap()
            .image(0)
            .info
            .name,
        "SAM.vxl"
    );
}

#[test]
fn placed_building_uses_render_location_and_keeps_it_after_save_reopen() {
    use ra2_map_assets::test_support::Fixture;
    use ra2_map_document::new_map::NewMapOptions;
    use std::time::Instant;
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=GI\n[InfantryTypes]\n0=SOLDIER\n[SOLDIER]\nImage=GI\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GI]\nFoundation=3x2\nXDrawOffset=3\nYDrawOffset=4\n",
    )
    .unwrap();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    for level in [0, 4] {
        let scene = crate::map::load_scene_bytes(
            &mut install,
            "anchor.map",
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
        let mut doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
        doc.add_record("Structures", [20, 20], "Neutral", "GI")
            .unwrap();
        doc.add_record("Infantry", [22, 22], "Neutral", "SOLDIER")
            .unwrap();
        doc.commit("place");
        let saved = doc.snapshot().bytes().unwrap();
        let scene = crate::map::load_scene_bytes(
            &mut install,
            "anchor.map",
            "test".into(),
            saved.clone(),
            Instant::now(),
        )
        .unwrap();
        let reopened = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
        assert_eq!(reopened.snapshot().bytes().unwrap(), saved);
        for (id, record) in reopened.records() {
            if record.section == "Waypoints" {
                continue;
            }
            let at = record.cell().unwrap();
            // Building 459EF0 subtracts half a cell on both axes from
            // Location (NW cell centre). Foot objects retain their centre.
            let sub = if record.section == "Structures" {
                0
            } else {
                128
            };
            let (x, y) = vera20k_core::util::lepton::absolute_leptons_to_screen(
                i32::from(at[0]) * 256 + sub,
                i32::from(at[1]) * 256 + sub,
                i32::from(level) * 104,
            );
            let image = scene.sprites.objects[&(record.section.clone(), record.type_id())].image(0);
            let draw = scene
                .visual
                .draws
                .iter()
                .find(|d| d.owner == Some(id))
                .unwrap();
            assert_eq!(
                draw.position,
                [
                    (x + 3. + image.info.offset[0] as f32).round(),
                    (y + 4. + image.info.offset[1] as f32).round(),
                ],
                "{} at level {level}",
                record.section
            );
            assert_eq!(
                at,
                if record.section == "Structures" {
                    [20, 20]
                } else {
                    [22, 22]
                }
            );
        }
    }
}

#[test]
fn incremental_bucket_moves_preserve_painter_order_and_full_raster_pixels() {
    let old = fixture();
    let mut updated = old.clone();
    updated.draws[1].position = [130., 0.];
    updated.index_from(Some(&old));
    let mut rebuilt = updated.clone();
    rebuilt.buckets.clear();
    rebuilt.index();
    let rect = egui::Rect::from_min_size(egui::pos2(-1., -1.), egui::vec2(134., 4.));
    assert_eq!(
        updated.raster(rect, [134, 4], Default::default()).unwrap(),
        rebuilt.raster(rect, [134, 4], Default::default()).unwrap()
    );
    for x in [-0.5, 0.5, 1.5, 129.5, 130.5, 131.5] {
        assert_eq!(
            updated.sample(egui::pos2(x, 0.5), Default::default()),
            rebuilt.sample(egui::pos2(x, 0.5), Default::default())
        );
    }
    let count = std::cell::Cell::new(0);
    assert!(
        updated
            .raster_controlled(rect, [134, 4], Default::default(), &|| {
                count.set(count.get() + 1);
                count.get() > 1
            })
            .is_err()
    );
    assert!(count.get() > 1);
}

#[test]
fn shared_depth_hides_pixels_behind_cliffs_and_picking_agrees_with_publication() {
    let s = fixture();
    let o = ViewOptions::default();
    assert_eq!(
        s.sample(egui::pos2(0.5, 0.5), o),
        ([50, 100, 150, 255], None)
    );
    assert_eq!(
        s.sample(egui::pos2(1.5, 0.5), o),
        ([0, 128, 0, 255], Some(9))
    );
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2., 1.));
    let rgba = s.raster(rect, [2, 1], o).unwrap();
    assert_eq!(rgba, [50, 100, 150, 255, 0, 128, 0, 255]);
}

#[test]
fn yard_pad_uses_a_separate_read_only_surface_and_masks_both_palettes() {
    use ra2_map_assets::assets::AssetInfo;
    use vera20k_core::assets::{pal_file::Color, shp_file::ShpFrame};
    let mut scene = VisualScene::default();
    let mut cache = HashMap::new();
    let origin = native_z::zshape_origin(native_z::ZSHAPE_ANCHOR, (0, 0), (4, 4), (0, 0), (0, 0));
    let shape = ShpFile {
        width: 300,
        height: 1,
        frames: vec![ShpFrame {
            frame_x: 0,
            frame_y: 0,
            frame_width: 300,
            frame_height: 1,
            format: 0,
            radar_color: [0; 3],
            pixels: vec![1; 300],
        }],
    };
    let image = Arc::new(DecodedImage {
        info: AssetInfo {
            name: "yard".into(),
            source: String::new(),
            palette: String::new(),
            palette_source: String::new(),
            index: 0,
            count: 1,
            offset: [origin.0 + 29, origin.1],
            width: 2,
            height: 1,
        },
        rgba: [120, 10, 20, 255].repeat(2),
        indices: vec![16; 2],
        model_remap_gain: None,
    });
    let ramp = [Color {
        r: 10,
        g: 20,
        b: 30,
        a: 255,
    }; 16];
    for pad_columns in [0, 1] {
        scene.add_sprite(
            &mut cache,
            &image,
            [0., 0.],
            [0, 0],
            0,
            None,
            2,
            Some(1),
            [1.; 3],
            Some(&ramp),
            DepthStyle::Building {
                shape: Some(&shape),
                foundation: (4, 4),
                move_point: (0, 0),
                adjust: 0,
                pad_columns,
            },
        );
    }
    assert!(scene.draws[0].writes && !scene.draws[1].writes);
    let body = &scene.surfaces[scene.draws[0].surface];
    let pad = &scene.surfaces[scene.draws[1].surface];
    assert_eq!(body.depth[0] - pad.depth[0], 64);
    assert_eq!(body.original, image.rgba);
    assert_eq!(pad.original, [120, 10, 20, 255, 120, 10, 20, 0]);
    assert_eq!(pad.rgba, [10, 20, 30, 255, 10, 20, 30, 0]);
}
