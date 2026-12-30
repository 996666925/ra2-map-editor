use super::*;

fn source_bytes() -> Vec<u8> {
    let mut bytes=b"; keep comments, CRLF and old encoding: \xD6\xD0\xCE\xC4\r\n[Map]\r\nTheater=TEMPERATE\r\nSize=0,0,3,3\r\nLocalSize=0,0,3,3\r\n[Basic]\r\nName=Test\r\n[IsoMapPack5]\r\n1=DwALABwCAAIAAAAAAAACBxEAAA==\r\n[UnknownExtension]\r\nDuplicate=first\r\nDuplicate=second\r\nEmpty=\r\n[Digest]\r\n1=stale\r\n".to_vec();
    bytes.extend_from_slice(b"; eof without newline");
    bytes
}
fn source() -> SourceMap {
    SourceMap::parse("合成.map".into(), "fixture".into(), source_bytes())
        .unwrap()
        .0
}

#[test]
fn repeated_map_load_reuses_the_scenario_catalog_and_complete_sprite_palette() {
    use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
    use ra2_map_document::new_map::NewMapOptions;
    use std::sync::Arc;

    let fixture = Fixture::with_authoring();
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let load = |install: &mut Install| {
        load_scene_bytes(
            install,
            "same-map.map",
            "fixture".into(),
            bytes.clone(),
            Instant::now(),
        )
        .unwrap()
    };

    let first = load(&mut install);
    let second = load(&mut install);
    assert!(!first.refresh_metrics.scenario_catalog_reused);
    assert!(second.refresh_metrics.scenario_catalog_reused);
    assert!(first.sprites.complete && second.sprites.complete);
    assert!(Arc::ptr_eq(&first.catalog, &second.catalog));
    assert!(Arc::ptr_eq(&first.sprites, &second.sprites));
}

#[test]
fn map_plan_and_visual_share_high_bridge_frame_selection() {
    let phases = [0, 1, 2, 3, 3, 2, 1, 0, 2, 3, 0, 1, 1, 0, 3, 2];
    for y in 0..4u16 {
        for x in 0..4u16 {
            let at = [x, y];
            assert_eq!(
                super::overlay_sprite_frame(true, 0, at),
                phases[usize::from(y * 4 + x)]
            );
            assert_eq!(
                super::overlay_sprite_frame(true, 9, at),
                9 + phases[usize::from(y * 4 + x)]
            );
            assert_eq!(super::overlay_sprite_frame(false, 0, at), 0);
            assert_eq!(super::overlay_sprite_frame(true, 5, at), 5);
        }
    }
}

#[test]
fn interactive_palette_decodes_only_authored_overlay_frames() {
    use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
    use ra2_map_document::{
        document::{MapDocument, Target, Value},
        new_map::NewMapOptions,
    };

    let fixture = Fixture::with_water_vehicle();
    std::fs::copy(fixture.0.join("gi.shp"), fixture.0.join("deck.shp")).unwrap();
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) = SourceMap::parse("overlay.map".into(), "fixture".into(), bytes).unwrap();
    let mut doc = MapDocument::new(source.edit_base.unwrap());
    doc.set(Target::Overlay([20, 20]), Some(Value::Overlay(0, 0)))
        .unwrap();
    doc.commit("add overlay");
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let scene = load_scene_bytes_interactive_controlled(
        &mut install,
        "overlay.map",
        "fixture".into(),
        doc.snapshot().bytes().unwrap(),
        Instant::now(),
        ra2_map_document::lighting::Profile::Normal,
        &|| false,
    )
    .unwrap();

    assert!(!scene.sprites.complete);
    assert_eq!(scene.refresh_metrics.planned_overlay_frames, 1);
    assert!(
        scene
            .sprites
            .overlay_frames
            .contains_key(&("DECK".into(), 0))
    );
    assert!(scene.visual.draws.iter().any(|draw| draw.layer == 1));
}

#[test]
fn unplaced_loadout_sprites_are_ready_on_first_paint_and_early_edits() {
    use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
    use ra2_map_document::{document::MapDocument, lighting::Profile, new_map::NewMapOptions};
    let fixture = Fixture::new();
    let mut bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    bytes.extend_from_slice(b"\n[InfantryTypes]\n0=CUSTOM\n1=SECOND\n[CUSTOM]\nImage=GI\n[SECOND]\nImage=GI\n[VehicleTypes]\n0=TANK\n[TANK]\nImage=GI\n[General]\nDropship1FixedUnits=custom,CUSTOM\nDropship3InitialUnits=Tank\n");
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let scene = load_scene_bytes_interactive_controlled(
        &mut install,
        "loadout.map",
        "fixture".into(),
        bytes,
        Instant::now(),
        Profile::Normal,
        &|| false,
    )
    .unwrap();
    assert!(!scene.sprites.complete);
    assert_eq!(scene.refresh_metrics.planned_object_types, 2);
    assert_eq!(scene.catalog.loadout_unit("tAnK"), Some(("Units", "TANK")));
    assert!(scene.sprites.get("Units", "TANK").unwrap().image.is_some());
    let first = scene
        .sprites
        .get("Infantry", "CUSTOM")
        .unwrap()
        .image
        .as_ref()
        .unwrap();
    assert!(scene.sprites.get("Infantry", "SECOND").is_none());

    // Author another unit before the background worker has finished.
    let mut doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    let before = doc.snapshot();
    doc.set_ini("General", "Dropship2InitialUnits", Some(b"SECOND".to_vec()))
        .unwrap();
    doc.commit("early cargo");
    let updated = crate::work::update_records(
        &scene,
        &before,
        &doc.snapshot(),
        &install,
        Profile::Normal,
        &|| false,
    )
    .unwrap()
    .unwrap();
    assert!(!updated.sprites.complete);
    assert!(Arc::ptr_eq(
        first,
        updated
            .sprites
            .get("Infantry", "CUSTOM")
            .unwrap()
            .image
            .as_ref()
            .unwrap()
    ));
    assert!(
        updated
            .sprites
            .get("Infantry", "SECOND")
            .unwrap()
            .image
            .is_some()
    );
}

#[test]
fn interactive_sprite_plan_prepares_map_local_custom_registry_types() {
    use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
    use ra2_map_document::{document::MapDocument, new_map::NewMapOptions};

    let fixture = Fixture::new();
    let mut bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    bytes.extend_from_slice(b"\n[InfantryTypes]\n0=CUSTOM\n[CUSTOM]\nImage=GI\n");
    let (source, _) = SourceMap::parse("custom.map".into(), "fixture".into(), bytes).unwrap();
    let mut document = MapDocument::new(source.edit_base.unwrap());
    document
        .add_record("Infantry", [20, 20], "Neutral", "CUSTOM")
        .unwrap();
    document.commit("place custom infantry");

    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let scene = load_scene_bytes_interactive_controlled(
        &mut install,
        "custom.map",
        "fixture".into(),
        document.snapshot().bytes().unwrap(),
        Instant::now(),
        ra2_map_document::lighting::Profile::Normal,
        &|| false,
    )
    .unwrap();

    assert!(scene.catalog.object_types["Infantry"].contains(&"CUSTOM".to_owned()));
    assert_eq!(scene.refresh_metrics.planned_object_types, 1);
    assert!(
        scene
            .sprites
            .get("Infantry", "CUSTOM")
            .unwrap()
            .image
            .is_some()
    );
    assert!(
        scene
            .sprites
            .objects
            .contains_key(&("Infantry".into(), "CUSTOM".into()))
    );
}

#[test]
#[ignore = "requires stock YR assets in RA2_DIR and the engine ice pack"]
fn ice_lake_loads_and_ordinary_snow_restores_the_stock_palette() {
    let root = std::env::var_os("RA2_DIR").expect("RA2_DIR required");
    let mut install = Install::open(Path::new(&root)).unwrap();
    let stock = ra2_map_document::new_map::NewMapOptions {
        theater: "SNOW".into(),
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let load_stock = |install: &mut Install| {
        load_scene_bytes(
            install,
            "stock.map",
            "fixture".into(),
            stock.clone(),
            Instant::now(),
        )
        .unwrap()
    };
    let plain = load_stock(&mut install);
    assert!(!plain.palette.supports_ice);
    assert!(!plain.palette.raw_ids.contains_key(&4096));
    let lake = load_scene(&mut install, "vera-ice-lake.map").unwrap();
    assert!(lake.palette.supports_ice);
    assert_eq!(lake.palette.bundled_ice_sets, Some([4096, 4160, 4224]));
    assert!(lake.brushes.iter().any(|brush| brush.raw == 4096));
    assert!(lake.cells.iter().any(|cell| cell.tile_id == 4096));
    assert_eq!(
        lake.palette.templates[&(4159, 0)].cells[0].unwrap().terrain,
        9
    );
    assert!(lake.images.keys().any(|key| key.tile_id == 4096));

    // Real stock water receives VERA ice and water-side edges, both saved in the map.
    use ra2_map_document::document::{MapDocument, Target, TerrainValue, Value};
    let mut authored = MapDocument::new(plain.source.edit_base.as_ref().unwrap().clone());
    authored
        .set_ini("Map", "VeraIce", Some(b"yes".to_vec()))
        .unwrap();
    let water = lake.palette.tile_ids.unwrap().water_base as u16;
    let raw = lake.catalog.raw_tiles[&water];
    let selection = crate::cliff_tools::rectangle([19, 19], [22, 21]);
    for &at in &selection {
        authored
            .set(
                Target::Terrain(at),
                Some(Value::Terrain(TerrainValue {
                    tile: raw,
                    sub: (at[0] % 2 + (at[1] % 2) * 2) as u8,
                    level: 2,
                    ice: 0,
                })),
            )
            .unwrap();
    }
    // The last stock WaterSet piece is a one-cell shallow crossing, not open water.
    let shallows = lake.catalog.raw_tiles[&(water + 13)];
    authored
        .set(
            Target::Terrain([19, 19]),
            Some(Value::Terrain(TerrainValue {
                tile: shallows,
                sub: 0,
                level: 2,
                ice: 0,
            })),
        )
        .unwrap();
    authored.commit("water fixture");
    let stroke = std::collections::BTreeSet::from([[20, 20], [21, 20]]);
    let plan =
        crate::ice_tools::plan(&authored, &lake, stroke.clone(), Default::default()).unwrap();
    assert_eq!(plan.skipped.len(), 0);
    assert_eq!(plan.edits[&[20, 20]].tile, 4110);
    assert_eq!(plan.edits[&[21, 20]].tile, 4104);
    for (at, tile) in [([22, 20], 4120), ([22, 19], 4147)] {
        let edge = plan.edits[&at];
        assert!(edge.tile == tile || edge.tile == tile + 64);
        assert_eq!((edge.level, edge.ice), (2, 0));
        assert_eq!(
            lake.palette.templates[&(edge.tile as u16, 0)].cells[0]
                .unwrap()
                .terrain,
            9
        );
    }
    assert!(!plan.edits.contains_key(&[18, 20]));
    assert!(!plan.edits.contains_key(&[19, 19]));
    plan.apply(&mut authored).unwrap();
    authored.commit("freeze water");
    assert!(
        crate::ice_tools::plan(&authored, &lake, stroke, Default::default())
            .unwrap()
            .edits
            .is_empty()
    );
    let reloaded = load_scene_bytes(
        &mut install,
        "ice-fill.map",
        "fixture".into(),
        authored.snapshot().bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    assert!(reloaded.palette.supports_ice);
    let mut reloaded = MapDocument::new(reloaded.source.edit_base.unwrap());
    assert_eq!(reloaded.terrain([20, 20]), Some(plan.edits[&[20, 20]]));
    assert_eq!(reloaded.terrain([22, 19]), Some(plan.edits[&[22, 19]]));

    assert!(reloaded.set_ini("Map", "VeraIce", None).is_err());
    let thaw = crate::shore_tools::plan(&reloaded, &lake, [[21, 20]].into(), Some(true)).unwrap();
    assert!(thaw.cliffs.is_empty());
    let edge = thaw.edits[&[21, 20]];
    assert!(matches!(edge.tile, 4120 | 4184));
    assert_eq!(edge.ice, 0);
    assert_eq!(thaw.edits[&[20, 20]].tile, 4096); // Still solid, now open on all sides.
    assert_eq!(thaw.edits[&[20, 20]].ice, 1);
    for at in [[22, 20], [22, 19]] {
        assert!(crate::shore_tools::flat_water(&lake, thaw.edits[&at]));
        assert!(!crate::ice_tools::bundled_tile(&lake, thaw.edits[&at]));
    }
    thaw.apply(&mut reloaded).unwrap();
    assert!(
        crate::shore_tools::plan(&reloaded, &lake, [[21, 20]].into(), Some(true))
            .unwrap()
            .edits
            .is_empty()
    );
    let last = crate::shore_tools::plan(&reloaded, &lake, [[20, 20]].into(), Some(true)).unwrap();
    assert!(crate::shore_tools::flat_water(&lake, last.edits[&[21, 20]]));
    last.apply(&mut reloaded).unwrap();
    reloaded.commit("thaw all ice");

    // Repaint a complete stock shoreline, including its wet corner subtiles.
    let mut bank_doc = MapDocument::new(plain.source.edit_base.as_ref().unwrap().clone());
    let lake_box = crate::cliff_tools::rectangle([15, 15], [24, 24]);
    let shore = crate::shore_tools::plan(&bank_doc, &lake, lake_box.clone(), Some(true)).unwrap();
    shore.apply(&mut bank_doc).unwrap();
    bank_doc.commit("stock shore");
    let direct = crate::ice_tools::plan(
        &bank_doc,
        &lake,
        lake_box.clone(),
        crate::ice_tools::Options {
            soften_shore: false,
            ..Default::default()
        },
    )
    .unwrap();
    // Freeze all the way to a real stock shoreline and check the loaded
    // projection, including the original template used for editing.
    let mut frozen = bank_doc.fork();
    frozen
        .set_ini("Map", "VeraIce", Some(b"yes".to_vec()))
        .unwrap();
    direct.apply(&mut frozen).unwrap();
    // Paint a strip of clear snow against the outer bank, leaving the
    // other three banks bordered by the shore tool's rough snow.
    for y in 17..=22 {
        frozen
            .set(
                Target::Terrain([13, y]),
                Some(Value::Terrain(TerrainValue {
                    tile: 0,
                    sub: 0,
                    level: 0,
                    ice: 0,
                })),
            )
            .unwrap();
    }
    frozen.commit("freeze up to the bank");
    let projected = load_scene_bytes(
        &mut install,
        "frozen-bank.map",
        "fixture".into(),
        frozen.snapshot().bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    let map =
        vera20k_core::map::map_file::load_from_bytes(projected.source.bytes().to_vec()).unwrap();
    let game = ResolvedTerrainGrid::build(
        &map,
        Some(&install.theater),
        Some(&install.manager),
        Some(&Default::default()),
        Some(&projected.catalog.radar.overlays),
        true,
        0,
    );
    let mut saw_transition = false;
    for cell in &projected.cells {
        let Some(tile_id) = game.frozen_shore_art(cell.rx, cell.ry) else {
            continue;
        };
        assert!(crate::shore_tools::shore(&projected, cell.tile_id));
        assert_eq!(
            projected.frozen_shores[&[cell.rx, cell.ry]].tile_id,
            tile_id,
            "bank at {}, {}",
            cell.rx,
            cell.ry
        );
        if projected.draw_key(cell) != MapScene::key(cell) {
            assert_eq!(projected.draw_key(cell).tile_id, tile_id);
            assert!(projected.image(cell).is_some());
            saw_transition |= Some(tile_id) != game.icy_snow_tile();
        }
    }
    assert!(saw_transition);
    let transition =
        crate::ice_tools::plan(&bank_doc, &lake, lake_box.clone(), Default::default()).unwrap();
    let fringe = direct
        .cells
        .difference(&transition.cells)
        .copied()
        .collect::<Vec<_>>();
    assert!(!fringe.is_empty());
    assert!(!transition.cells.is_empty());
    let mut styles = std::collections::BTreeSet::new();
    for at in fringe {
        let tile = transition.edits[&at];
        assert!((4113..4159).contains(&tile.tile) || (4177..4223).contains(&tile.tile));
        styles.insert((tile.tile - 4096) / 64);
        assert_eq!(
            lake.palette.templates[&(tile.tile as u16, 0)].cells[0]
                .unwrap()
                .terrain,
            9
        );
        assert_eq!(tile.ice, 0);
    }
    assert_eq!(styles, std::collections::BTreeSet::from([0, 1]));
    assert_ne!(
        lake.palette.previews[&(4116, 0)].rgba,
        lake.palette.previews[&(4180, 0)].rgba
    );
    for (&at, &v) in &shore.edits {
        if crate::shore_tools::shore(&lake, lake.palette.raw_ids[&v.tile]) {
            assert!(!transition.edits.contains_key(&at));
        }
    }
    transition.apply(&mut bank_doc).unwrap();
    assert!(
        crate::ice_tools::plan(&bank_doc, &lake, lake_box.clone(), Default::default())
            .unwrap()
            .edits
            .is_empty()
    );
    bank_doc.commit("ice at the stock shore");

    // Partial water repaint has no artificial beach between water and ice.
    let center = [20, 20];
    let center_ice = bank_doc.terrain(center).unwrap();
    assert!(crate::ice_tools::bundled_tile(&lake, center_ice));
    assert_eq!(center_ice.ice, 1);
    let inner = crate::shore_tools::plan(&bank_doc, &lake, [center].into(), Some(true)).unwrap();
    assert!(inner.cliffs.is_empty());
    assert!(inner.edits.len() > 1);
    assert_eq!(inner.edits[&center].ice, 0);
    let inner_edge = inner.edits[&center].tile;
    assert!(matches!(inner_edge, 4127 | 4191));
    assert_eq!(
        lake.palette.templates[&(inner_edge as u16, 0)].cells[0]
            .unwrap()
            .terrain,
        9
    );
    inner.apply(&mut bank_doc).unwrap();
    bank_doc.commit("open water in the ice");

    // Painting out to the old bank uses the normal shoreline fitter.
    let [[left, top], [right, bottom]] = [[15, 15], [24, 24]];
    let water = crate::shore_tools::polyline(
        &bank_doc,
        &lake,
        &[[left, top], [right, top], [right, bottom], [left, bottom]],
    )
    .unwrap();
    water.apply(&mut bank_doc).unwrap();
    for at in lake_box {
        let v = crate::terrain_tools::value(&bank_doc, &lake, at);
        assert!(crate::shore_tools::wet(&lake, v));
        assert!(!crate::ice_tools::bundled_tile(&lake, v));
        assert_eq!(v.ice, 0);
    }

    // The stock shoreline fits a diagonal as a run of short, convex steps.
    // This is the case where there is no long straight shore to back a corner.
    let mut stairs = MapDocument::new(plain.source.edit_base.as_ref().unwrap().clone());
    let path = [[14, 15], [22, 23], [27, 18], [19, 10]];
    let shore = crate::shore_tools::outline(&stairs, &lake, &path).unwrap();
    shore.apply(&mut stairs).unwrap();
    let selection = crate::cliff_tools::rectangle([13, 9], [28, 24]);
    let hard = crate::ice_tools::plan(
        &stairs,
        &lake,
        selection.clone(),
        crate::ice_tools::Options {
            soften_shore: false,
            ..Default::default()
        },
    )
    .unwrap();
    hard.apply(&mut stairs).unwrap();
    let rounded =
        crate::ice_tools::plan(&stairs, &lake, selection.clone(), Default::default()).unwrap();
    assert!(hard.cells.len() - rounded.cells.len() >= 12);
    for at in hard.cells.difference(&rounded.cells) {
        let piece = rounded.edits[at];
        let id = lake.palette.raw_ids[&piece.tile];
        assert_eq!(
            lake.palette.templates[&(id, 0)].cells[0].unwrap().terrain,
            9
        );
        assert_eq!(piece.ice, 0);
    }
    for (&at, &v) in &shore.edits {
        if crate::shore_tools::shore(&lake, lake.palette.raw_ids[&v.tile]) {
            assert!(!rounded.edits.contains_key(&at));
        }
    }
    rounded.apply(&mut stairs).unwrap();
    assert!(
        crate::ice_tools::plan(&stairs, &lake, selection, Default::default())
            .unwrap()
            .edits
            .is_empty()
    );

    // After thawing all pieces, removal is safe and must rebuild the theater.
    let mut opt = reloaded;
    let before = opt.snapshot();
    opt.set_ini("Map", "VeraIce", None).unwrap();
    opt.commit("disable ice");
    assert!(
        crate::work::update_records(
            &lake,
            &before,
            &opt.snapshot(),
            &install,
            Default::default(),
            &|| false,
        )
        .unwrap()
        .is_none()
    );

    let mut doc = ra2_map_document::document::MapDocument::new(
        plain.source.edit_base.as_ref().unwrap().clone(),
    );
    let before = doc.snapshot();
    doc.waypoint(0, [20, 20]).unwrap();
    doc.commit("move start");
    // If a canceled preview left the install on the ice palette, the next
    // stock snapshot needs a full reload even with the same resource revision.
    assert!(
        crate::work::update_records(
            &plain,
            &before,
            &doc.snapshot(),
            &install,
            Default::default(),
            &|| false
        )
        .unwrap()
        .is_none()
    );
    let plain = load_stock(&mut install);
    assert!(!plain.palette.supports_ice);
    assert!(!plain.palette.raw_ids.contains_key(&4096));
    let disabled = load_scene_bytes(
        &mut install,
        "thawed.map",
        "fixture".into(),
        opt.snapshot().bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    assert!(!disabled.palette.supports_ice);
    assert!(
        !disabled
            .diagnostics
            .iter()
            .any(|d| d.code == "INVALID_TILE_ID")
    );
}

#[test]
fn exact_source_export_preserves_unknown_fields_encoding_and_pack_tail() {
    let bytes = source_bytes();
    let (source, parsed) =
        SourceMap::parse("合成.map".into(), "fixture".into(), bytes.clone()).unwrap();
    assert_eq!(parsed.cells.len(), 1);
    assert_eq!(parsed.cells[0].z, 2);
    // Runtime projection omits the record's ice_growth=7. The source must keep it.
    assert_eq!(source.bytes(), bytes);
    let path = std::env::temp_dir().join(format!(
        "yr-p1-原文-{}-{}.map",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    source.export_new(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let (_, again) = SourceMap::parse(
        "reopen".into(),
        "export".into(),
        std::fs::read(&path).unwrap(),
    )
    .unwrap();
    assert_eq!(again.header.width, 3);
    assert_eq!(again.cells[0].z, 2);
    // Refuse overwrite even if the caller picks the original path.
    assert!(source.export_new(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    std::fs::remove_file(path).unwrap();
}
#[test]
fn native_packed_reader_accepts_skipped_characters_and_rejects_oversized_dimensions() {
    let text = String::from_utf8_lossy(&source_bytes()).into_owned();
    // VERA's native packed-data reader skips non-alphabet characters. The
    // editor now uses the same bounded reader and preserves the original bytes
    // until an actual map edit requires rebuilding a packed section.
    let bytes = text
        .replace("DwALABwCAAIAAAAAAAACBxEAAA==", "bad!")
        .into_bytes();
    let (source, _) = SourceMap::parse("bad".into(), "fixture".into(), bytes.clone())
        .expect("native map reader accepts skipped packed-data characters");
    assert!(source.edit_base.is_ok());
    assert_eq!(source.bytes(), bytes);

    // The updated core admits 512x512 headers using its extended cell grid.
    assert!(
        SourceMap::parse(
            "large".into(),
            "fixture".into(),
            text.replace("Size=0,0,3,3", "Size=0,0,513,512")
                .into_bytes()
        )
        .is_err()
    );
}
fn cell(tile_id: u16, z: u8) -> TerrainCell {
    TerrainCell {
        screen_x: -2.,
        screen_y: -2.,
        tile_id,
        sub_tile: 0,
        z,
        rx: 2,
        ry: 2,
        variant: 0,
        tint: [1.; 3],
        radar_left: [0; 3],
        radar_right: [0; 3],
    }
}
fn scene() -> MapScene {
    let back = cell(0, 0);
    let front = cell(1, 1);
    let image = || TileImage {
        mip_mask: Vec::new(),
        rgba: [100, 150, 200, 255].repeat(16),
        depth: vec![0; 16],
        width: 4,
        height: 4,
        offset_x: 0,
        offset_y: 0,
    };
    let mut fg = image();
    fg.depth[0] = 255;
    fg.rgba[7] = 0;
    let source = source();
    let playfield = PlayfieldBounds::from_map_header(&source.header);
    let mut scene = MapScene {
        resolved: None,
        authored_bridge_decks: Default::default(),
        high_bridge_overlay_ids: Vec::new(),
        revision: Default::default(),
        mission_definitions: Default::default(),
        mission_resources: Default::default(),
        visual: Default::default(),
        source,
        included_entities: Vec::new(),
        terrain: std::sync::Arc::new(TerrainLayer {
            cells: vec![back, front].into(),
            images: std::sync::Arc::new(HashMap::from([
                (
                    TileKey {
                        tile_id: 0,
                        sub_tile: 0,
                        variant: 0,
                    },
                    std::sync::Arc::new(image()),
                ),
                (
                    TileKey {
                        tile_id: 1,
                        sub_tile: 0,
                        variant: 0,
                    },
                    std::sync::Arc::new(fg),
                ),
            ])),
            bounds: egui::Rect::from_min_max(egui::pos2(-2., -2.), egui::pos2(2., 2.)),
            buckets: std::sync::Arc::new(HashMap::new()),
            frozen_shores: Default::default(),
        }),
        diagnostics: vec![],
        elapsed_ms: 0,
        refresh_metrics: Default::default(),
        playfield,
        catalog: Default::default(),
        brushes: vec![],
        palette: Default::default(),
        sprites: Default::default(),
    };
    scene.index_pixels(None);
    scene
}
#[test]
fn frozen_banks_replace_only_plain_diamonds_and_keep_the_authored_key() {
    let mut scene = scene();
    let cell = &scene.cells[0];
    let at = [cell.rx, cell.ry];
    let shore = MapScene::key(cell);
    let snow = MapScene::key(&scene.cells[1]);
    scene.frozen_shores = Arc::new(HashMap::from([(at, snow)]));
    assert_eq!(scene.draw_key(&scene.cells[0]), shore);
    for key in [shore, snow] {
        let tile = Arc::make_mut(&mut scene.images).get_mut(&key).unwrap();
        let image = Arc::get_mut(tile).unwrap();
        image.width = 60;
        image.height = 30;
    }
    assert_eq!(scene.draw_key(&scene.cells[0]), snow);
    assert_eq!(MapScene::key(&scene.cells[0]), shore);
    let before = scene.clone();
    Arc::make_mut(&mut scene.images).remove(&snow);
    assert_eq!(scene.draw_key(&scene.cells[0]), shore);
    assert!(!same_cell_image(
        &before,
        &scene,
        &before.cells[0],
        &scene.cells[0]
    ));
}

#[test]
fn picking_obeys_depth_alpha_negative_buckets_and_half_open_edges() {
    let scene = scene();
    assert_eq!(
        scene.pick(egui::pos2(-1.5, -1.5)),
        Some(0),
        "TMP Z beats draw order and height"
    );
    assert_eq!(
        scene.pick(egui::pos2(-0.5, -1.5)),
        Some(0),
        "transparent front texel exposes back"
    );
    assert_eq!(
        scene.pick(egui::pos2(0.5, -1.5)),
        Some(1),
        "raised front texel wins"
    );
    assert_eq!(scene.pick(egui::pos2(-2., 0.)), Some(1));
    assert_eq!(scene.pick(egui::pos2(2., 0.)), None);
    assert_eq!(scene.pick(egui::pos2(0., 2.)), None);
    assert_eq!(scene.pick(egui::pos2(-2.01, 0.)), None);
    assert_eq!(scene.pick(egui::pos2(500., 500.)), None);
}

#[test]
fn changed_pick_index_rebuilds_old_and_new_buckets_and_shares_distant_members() {
    let mut previous = scene();
    let mut distant = cell(0, 0);
    distant.rx = 50;
    distant.ry = 50;
    distant.screen_x = 1024.;
    distant.screen_y = 512.;
    let mut cells = previous.cells.iter().cloned().collect::<Vec<_>>();
    cells.push(distant);
    Arc::make_mut(&mut previous.terrain).cells = cells.into();
    previous.index_pixels(None);
    let distant_bucket = (8, 4);
    let distant_members = previous.buckets.get(&distant_bucket).unwrap().clone();

    let mut updated = previous.clone();
    updated.cells.make_mut()[0].screen_x += 300.;
    updated.index_pixels(Some(&previous));
    assert!(Arc::ptr_eq(
        updated.buckets.get(&distant_bucket).unwrap(),
        &distant_members
    ));
    assert!(updated.refresh_metrics.rebuilt_pick_buckets > 0);
    assert!(updated.refresh_metrics.reused_pick_buckets > 0);

    let mut fully_rebuilt = updated.clone();
    fully_rebuilt.index_pixels(None);
    for point in [
        egui::pos2(1., -1.5),
        egui::pos2(301., -1.5),
        egui::pos2(1025., 512.),
    ] {
        assert_eq!(updated.pick(point), fully_rebuilt.pick(point));
    }
    assert_eq!(previous.pick(egui::pos2(1., -1.5)), Some(1));
}

#[test]
fn equal_depth_last_pixel_wins_and_raw_height_is_signed() {
    let mut scene = scene();
    scene.cells.make_mut()[1].z = 0;
    std::sync::Arc::get_mut(&mut scene.images)
        .unwrap()
        .get_mut(&TileKey {
            tile_id: 1,
            sub_tile: 0,
            variant: 0,
        })
        .and_then(std::sync::Arc::get_mut)
        .unwrap()
        .depth
        .fill(0);
    assert_eq!(scene.pick(egui::pos2(0.5, -1.5)), Some(1));
    let signed = cell(0, 255);
    assert_eq!(pixel_depth(&signed, 0), 32755, "raw FF means level -1");
}
#[test]
fn native_fill_missing_tiles_and_missing_theater_keep_source() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[TESTAIR]\nVoxel=yes\n[MAPAIR]\nVoxel=yes\n",
    )
    .unwrap();
    let mut install = fixture.install();
    let path = fixture.0.join("只读.map");
    std::fs::write(&path, source_bytes()).unwrap();
    let scene = load_scene(&mut install, path.to_str().unwrap()).unwrap();
    assert_eq!(
        scene.cells.len(),
        15,
        "Size(3,3) must materialize (2*w-1)*h cells"
    );
    assert_eq!(scene.source.bytes(), source_bytes());
    assert_eq!(
        scene
            .cells
            .iter()
            .find(|c| (c.rx, c.ry) == (2, 2))
            .unwrap()
            .z,
        2
    );
    assert!(!scene.diagnostics.iter().any(|d| d.code == "MISSING_TILE"));
    assert!(!scene.buckets.is_empty());

    let urban = String::from_utf8_lossy(&source_bytes())
        .replace("TEMPERATE", "URBAN")
        .into_bytes();
    std::fs::write(&path, &urban).unwrap();
    let unsupported = load_scene(&mut install, path.to_str().unwrap()).unwrap();
    assert_eq!(unsupported.source.header.theater, "URBAN");
    assert_eq!(unsupported.source.bytes(), urban);
    assert!(unsupported.cells.is_empty());
    assert!(
        unsupported
            .diagnostics
            .iter()
            .any(|d| d.code == "UNSUPPORTED_THEATER")
    );

    // Remove one distinct resource; valid clear terrain still renders and
    // missing images become actionable diagnostics instead of a crash.
    let ini =
        b"[General]\nClearTile=0\n[TileSet0000]\nSetName=Clear\nFileName=clear\nTilesInSet=2\n";
    std::fs::write(fixture.0.join("temperatmd.ini"), ini).unwrap();
    let broken = source_bytes();
    // Cell now references tile 1 (clear02.tem, absent).
    let text = String::from_utf8_lossy(&broken).replace(
        "DwALABwCAAIAAAAAAAACBxEAAA==",
        "DwALABwCAAIAAQAAAAACBxEAAA==",
    );
    std::fs::write(&path, text.as_bytes()).unwrap();
    let missing = load_scene(&mut fixture.install(), path.to_str().unwrap()).unwrap();
    assert!(
        missing
            .diagnostics
            .iter()
            .any(|d| d.code == "MISSING_TILE" && d.cell == Some([2, 2]))
    );
    assert!(!missing.images.is_empty());
}

#[test]
fn map_phobos_includes_and_inheritance_expand_from_the_engine_vfs() {
    let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
    let physical_map = vera20k_core::map::map_file::load_from_bytes(source_bytes()).unwrap();
    let at = (physical_map.cells[0].rx, physical_map.cells[0].ry);
    let placement = if physical_map.basic.new_ini_format.unwrap_or(0) < 4 {
        format!("Neutral,GUN,256,{},0,,,,,,,,,,", at.0 + at.1 * 128)
    } else {
        format!("Neutral,GUN,256,{},{},0,,,,,,,,,,", at.0, at.1)
    };
    std::fs::write(
        fixture.0.join("child.ini"),
        format!("[Base]\nName=Included title\n[Structures]\n0={placement}\n"),
    )
    .unwrap();
    let mut bytes = source_bytes();
    let name = b"Name=Test\r\n";
    let name_start = bytes
        .windows(name.len())
        .position(|window| window == name)
        .unwrap();
    bytes.drain(name_start..name_start + name.len());
    let basic = b"[Basic]";
    let basic_start = bytes
        .windows(basic.len())
        .position(|window| window == basic)
        .unwrap();
    bytes.splice(
        basic_start + basic.len()..basic_start + basic.len(),
        b"\r\n$Inherits=Base".iter().copied(),
    );
    bytes.extend_from_slice(b"\r\n[$Include]\r\n0=child.ini\r\n");
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = load_scene_bytes_interactive_controlled(
        &mut install,
        "included.map",
        "fixture".into(),
        bytes.clone(),
        Instant::now(),
        ra2_map_document::lighting::Profile::Normal,
        &|| false,
    )
    .unwrap();

    assert_eq!(scene.source.title, "Included title");
    assert_eq!(scene.source.bytes(), bytes);
    assert!(scene.source.edit_base.is_ok());
    assert_eq!(scene.cells.len(), 15);
    assert!(
        ra2_map_document::document::MapDocument::new(
            scene.source.edit_base.as_ref().unwrap().clone(),
        )
        .records()
        .is_empty()
    );
    assert_eq!(scene.included_entities.len(), 1);
    assert!(!scene.sprites.complete);
    assert_eq!(scene.refresh_metrics.planned_object_types, 1);
    assert!(
        scene
            .sprites
            .objects
            .contains_key(&("Structures".into(), "GUN".into()))
    );
    assert!(
        scene
            .visual
            .draws
            .iter()
            .any(|draw| draw.layer == 2 && draw.owner.is_none())
    );

    let mut doc = ra2_map_document::document::MapDocument::new(
        scene.source.edit_base.as_ref().unwrap().clone(),
    );
    let before = doc.snapshot();
    doc.set_ini("Basic", "Name", Some(b"Edited child".to_vec()))
        .unwrap();
    doc.commit("override inherited map name");
    let after = doc.snapshot();
    let updated = crate::work::update_records(
        &scene,
        &before,
        &after,
        &install,
        ra2_map_document::lighting::Profile::Normal,
        &|| false,
    )
    .unwrap()
    .unwrap();
    assert_eq!(updated.source.title, "Edited child");
    assert_eq!(updated.source.bytes(), after.bytes().unwrap());
}

#[test]
fn entirely_missing_tmp_keeps_header_bytes_and_actionable_diagnostics() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    std::fs::remove_file(fixture.0.join("clear01.tem")).unwrap();
    let path = fixture.0.join("无资源.map");
    std::fs::write(&path, source_bytes()).unwrap();
    let scene = load_scene(&mut fixture.install(), path.to_str().unwrap()).unwrap();
    assert!(scene.images.is_empty());
    assert_eq!(scene.source.bytes(), source_bytes());
    assert!(
        scene
            .diagnostics
            .iter()
            .any(|d| d.code == "NO_RENDERABLE_TERRAIN")
    );
}

#[test]
fn published_catalog_uses_map_aircraft_rules_overrides() {
    use ra2_map_assets::{
        catalog::Catalog, mission_resources::AircraftModelSource, test_support::Fixture,
    };
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[AircraftTypes]\n0=TESTAIR\n[TESTAIR]\nImage=TESTAIR\nVoxel=yes\nStrength=100\nSpeed=10\nLocomotor=Fly\nConsideredAircraft=yes\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[TESTAIR]\nVoxel=yes\n[MAPAIR]\nVoxel=yes\n",
    )
    .unwrap();
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let mut bytes = source_bytes();
    bytes.extend_from_slice(b"\r\n[TESTAIR]\r\nConsideredAircraft=no\r\nLocomotor=Rocket\r\n[AircraftTypes]\r\n1=MAPAIR\r\n[MAPAIR]\r\nImage=MAPAIR\r\nVoxel=yes\r\nStrength=100\r\nSpeed=10\r\nLocomotor=Fly\r\n");
    let scene = load_scene_bytes(
        &mut install,
        "aircraft.map",
        "fixture".into(),
        bytes,
        Instant::now(),
    )
    .unwrap();
    let projected = scene.catalog.aircraft_appearance("TESTAIR").unwrap();
    assert!(!projected.considered_aircraft);
    assert_eq!(
        projected.locomotor,
        vera20k_core::rules::locomotor_type::LocomotorKind::Rocket
    );
    assert_eq!(projected.model_source, AircraftModelSource::Missing);
    assert!(scene.catalog.aircraft_appearance("MAPAIR").is_some());
    assert!(
        scene.catalog.object_types["Aircraft"]
            .iter()
            .any(|id| id == "MAPAIR")
    );
    assert!(install.catalog.aircraft_appearance("MAPAIR").is_none());
}
