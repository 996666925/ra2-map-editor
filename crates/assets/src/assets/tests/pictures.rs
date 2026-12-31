use super::*;

#[test]
fn picture_art_replaces_shp_and_keeps_canvas_relative_offsets() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=PICT\n[PICT]\nStrength=100\nImage=PICT\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[PICT]\nPicture=unit.png\nPictureSize=2,1\n",
    )
    .unwrap();
    let mut rgba = vec![0; 4 * 2 * 4];
    for y in 0..2 {
        for x in 0..2 {
            let at = (y * 4 + x) * 4;
            rgba[at..at + 4].copy_from_slice(&[255, 10, 20, 255]);
        }
    }
    std::fs::write(
        fixture.0.join("unit.png"),
        vera20k_core::assets::picture_file::encode_frames(4, 2, &[rgba]).unwrap(),
    )
    .unwrap();

    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let image = sprites
        .get("Infantry", "PICT")
        .and_then(|entry| entry.image.as_ref())
        .expect("Picture= should provide the library preview");
    assert_eq!(image.info.name, "unit.png");
    assert_eq!(image.info.count, 1);
    assert_eq!(image.info.offset, [-1, 0]);
    assert_eq!((image.info.width, image.info.height), (1, 1));
    assert_eq!(image.rgba, [255, 10, 20, 255]);
    let object = &sprites.objects[&("Infantry".into(), "PICT".into())];
    assert!(object.facings.len() >= 32);
    for facing in &object.facings {
        assert!(
            std::sync::Arc::ptr_eq(facing, image),
            "identical Picture frames must share their decoded pixels"
        );
    }
}

#[test]
fn picture_and_shp_use_the_same_idle_frames_for_each_heading() {
    for picture in [false, true] {
        let fixture = Fixture::new();
        std::fs::write(
            fixture.0.join("rulesmd.ini"),
            b"[VehicleTypes]\n0=TANK\n1=NATIVE\n[AircraftTypes]\n0=JET\n\
              [TANK]\nStrength=100\n[NATIVE]\nStrength=100\n[JET]\nStrength=100\n",
        )
        .unwrap();
        let source = if picture {
            let frames: Vec<_> = (0..24).map(|i| vec![i, 60, 90, 255]).collect();
            let bytes = vera20k_core::assets::picture_file::encode_frames(1, 1, &frames).unwrap();
            std::fs::write(fixture.0.join("unit.png"), bytes).unwrap();
            "Picture=unit.png\nPictureSize=1,1\n"
        } else {
            for name in ["tank.shp", "native.shp", "jet.shp"] {
                crate::test_support::write_shp(&fixture.0.join(name), 24);
            }
            ""
        };
        std::fs::write(
            fixture.0.join("artmd.ini"),
            format!(
                "[TANK]\n{source}Facings=8\nWalkFrames=2\nStandingFrames=0\n\
                 [JET]\n{source}Facings=8\nWalkFrames=1\nStandingFrames=2\n\
                 [NATIVE]\n{source}Facings=8\nWalkFrames=1\n"
            ),
        )
        .unwrap();
        let install = fixture.install();
        let mut catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
        let mut native = [None; 256];
        native[7] = Some(4);
        native[8] = Some(5);
        native[255] = Some(4);
        std::sync::Arc::make_mut(&mut catalog)
            .shp_vehicle_body_frames
            .insert("NATIVE".into(), native);
        let sprites = crate::sprites::SpritePalette::load(&install, &catalog);

        // Sample both sides of the slot boundaries, including the wrap back to north.
        let tank = &sprites.objects[&("Units".into(), "TANK".into())];
        let jet = &sprites.objects[&("Aircraft".into(), "JET".into())];
        assert_eq!(tank.facings.len(), 32);
        assert_eq!(jet.facings.len(), 32);
        let headings = [0, 8, 16, 200, 208, 232, 240, 248];
        assert_eq!(
            headings.map(|f| tank.image(f).info.index),
            [2, 2, 4, 14, 0, 0, 2, 2],
            "walk frames with picture={picture}"
        );
        assert_eq!(
            headings.map(|f| jet.image(f).info.index),
            [10, 10, 12, 22, 8, 8, 10, 10],
            "standing frames with picture={picture}"
        );
        let unit = &sprites.objects[&("Units".into(), "NATIVE".into())];
        assert_eq!(unit.facings.len(), 256);
        assert_eq!(
            [6, 7, 8, 255].map(|f| unit.image(f).info.index),
            [0, 4, 5, 4],
            "native frames with picture={picture}"
        );
        assert!(std::sync::Arc::ptr_eq(unit.image(7), unit.image(255)));
    }
}

#[test]
fn missing_picture_declared_structure_reports_the_missing_asset_without_panicking() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=GAPOWR\n[GAPOWR]\nImage=GAPOWR\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GAPOWR]\nPicture=GAPOWR.png\nPictureSize=64,48\n",
    )
    .unwrap();

    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);

    let preview = sprites
        .get("Structures", "GAPOWR")
        .expect("declared object remains available in the catalog");
    assert!(preview.image.is_none());
    assert!(
        preview.detail.to_string().contains("GAPOWR.png"),
        "{}",
        preview.detail
    );
    assert!(
        !sprites
            .objects
            .contains_key(&("Structures".into(), "GAPOWR".into())),
        "an object with no body image must not enter the placement renderer"
    );
}

#[test]
fn picture_mask_marks_house_ramp_steps_and_unlit_pixels_for_static_preview() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=PICT\n[PICT]\nStrength=100\nImage=PICT\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[PICT]\nPicture=unit.png\nPictureSize=3,1\n",
    )
    .unwrap();
    let picture = [[255, 255, 255, 255], [20, 20, 20, 255], [80, 100, 120, 255]].concat();
    let mask = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 0, 255]].concat();
    std::fs::write(
        fixture.0.join("unit.png"),
        vera20k_core::assets::picture_file::encode_frames(3, 1, &[picture]).unwrap(),
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("unit.mask.png"),
        vera20k_core::assets::picture_file::encode_frames(3, 1, &[mask]).unwrap(),
    )
    .unwrap();

    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let image = sprites
        .get("Infantry", "PICT")
        .and_then(|entry| entry.image.as_ref())
        .expect("masked Picture= preview");
    assert_eq!(image.indices, [16, 240, 1]);
}

#[test]
fn picture_art_finds_a_webp_twin_when_the_ini_keeps_a_png_name() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=PICT\n[PICT]\nStrength=100\nImage=PICT\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[PICT]\nPicture=unit.png\nPictureSize=2,1\n",
    )
    .unwrap();
    // A tiny lossless RGBA WebP, 4x2, with its left 2x2 block opaque.  Keeping
    // the fixture here exercises the same WebP decoder and .png -> .webp
    // fallback used by VERA art packs, rather than only testing the filename.
    std::fs::write(
        fixture.0.join("unit.webp"),
        [
            82, 73, 70, 70, 36, 0, 0, 0, 87, 69, 66, 80, 86, 80, 56, 76, 24, 0, 0, 0, 47, 3, 64, 0,
            16, 15, 48, 10, 243, 63, 20, 243, 31, 240, 80, 8, 32, 0, 10, 154, 136, 254, 199, 3,
        ],
    )
    .unwrap();

    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let image = sprites
        .get("Infantry", "PICT")
        .and_then(|entry| entry.image.as_ref())
        .expect("WebP twin should provide the library preview");
    assert_eq!(image.info.name, "unit.webp");
    assert_eq!((image.info.width, image.info.height), (1, 1));
    assert_eq!(image.rgba[3], 255);
}

#[test]
fn picture_art_replaces_overlay_frames_too() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[OverlayTypes]\n0=WALL\n[WALL]\nImage=WALL\nWall=yes\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[WALL]\nPicture=wall.png\nPictureSize=1,1\n",
    )
    .unwrap();
    let frames = [[255, 0, 0, 255].repeat(4), [0, 0, 255, 255].repeat(4)];
    std::fs::write(
        fixture.0.join("wall.png"),
        vera20k_core::assets::picture_file::encode_frames(2, 2, &frames).unwrap(),
    )
    .unwrap();

    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    assert_eq!(
        sprites.overlay_frames[&("WALL".into(), 0)].rgba,
        [255, 0, 0, 255]
    );
    assert_eq!(
        sprites.overlay_frames[&("WALL".into(), 1)].rgba,
        [0, 0, 255, 255]
    );
}

#[test]
fn picture_decoder_reuses_animated_pixels_and_mask_after_source_changes() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[OverlayTypes]\n0=WALL\n[WALL]\nImage=WALL\nWall=yes\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[WALL]\nPicture=wall.png\nPictureSize=1,1\n",
    )
    .unwrap();
    let frames = [
        [255, 255, 255, 255].repeat(4),
        [80, 100, 120, 255].repeat(4),
    ];
    let masks = [[255, 0, 0, 255].repeat(4), [0, 255, 0, 255].repeat(4)];
    for (name, frames) in [("wall.png", &frames), ("wall.mask.png", &masks)] {
        std::fs::write(
            fixture.0.join(name),
            vera20k_core::assets::picture_file::encode_frames(2, 2, frames).unwrap(),
        )
        .unwrap();
    }
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let decoder =
        crate::sprites::PictureDecoder::read(&install, &catalog, "Overlay", "WALL").unwrap();
    // All frames were composited once, not reopened or decoded per facing.
    std::fs::write(fixture.0.join("wall.png"), b"changed source").unwrap();
    std::fs::write(fixture.0.join("wall.mask.png"), b"changed mask").unwrap();
    assert!(decoder.frame(2).is_err());
    for frame in [1, 0, 1] {
        let image = decoder.frame(frame).unwrap();
        assert_eq!(image.rgba, frames[frame][..4]);
        assert_eq!(image.indices, [if frame == 0 { 16 } else { 240 }]);
        assert_eq!(image.info.index, frame);
        assert_eq!(image.info.count, 2);
        assert_eq!((image.info.width, image.info.height), (1, 1));
    }
}

// Exercise the catalog and its static sprite path with distinct base/mod ART.
fn picture_pack_install(base_art: &str, mod_art: &str) -> (Fixture, Fixture, Install) {
    let game = Fixture::with_startup_archives();
    let patch = Fixture::new();
    std::fs::write(
        game.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=PICT\n[PICT]\nStrength=100\nImage=PICT\n",
    )
    .unwrap();
    std::fs::write(game.0.join("artmd.ini"), base_art).unwrap();
    std::fs::write(patch.0.join("artmd.ini"), mod_art).unwrap();
    for (name, color) in [
        ("game.png", [255, 10, 20, 255]),
        ("own.png", [10, 255, 20, 255]),
    ] {
        std::fs::write(
            game.0.join(name),
            vera20k_core::assets::picture_file::encode_frames(1, 1, &[color.to_vec()]).unwrap(),
        )
        .unwrap();
    }
    let mut install = game.install();
    install.manager = vera20k_core::assets::asset_manager::AssetManager::with_mod(
        &game.0,
        Some(&patch.0),
        vera20k_core::assets::asset_manager::MediaArchiveMode::STOCK_DIGITAL,
    )
    .unwrap();
    (game, patch, install)
}

#[test]
fn game_folder_picture_fills_missing_mod_shp_in_catalog_and_scene_sprites() {
    let (_game, _patch, install) = picture_pack_install(
        "[PICT]\nPicture=game.png\nPictureSize=1,1\n",
        "[PICT]\nImage=missing\n",
    );
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let image = sprites
        .get("Infantry", "PICT")
        .unwrap()
        .image
        .as_ref()
        .expect("a missing mod SHP must use the game folder picture");
    assert_eq!(image.info.name, "game.png");
    assert_eq!(image.rgba, [255, 10, 20, 255]);
    assert_eq!(catalog.art.picture_size("PICT"), Some([1, 1]));
    assert!(
        sprites.objects[&("Infantry".into(), "PICT".into())]
            .facings
            .len()
            >= 32
    );
    assert!(
        sprites.objects[&("Infantry".into(), "PICT".into())]
            .facings
            .iter()
            .all(|frame| frame.rgba == image.rgba)
    );
}

#[test]
fn game_folder_picture_preserves_mod_shp_and_explicit_picture_overrides() {
    let (_game, patch, mut install) = picture_pack_install(
        "[PICT]\nPicture=game.png\nPictureSize=1,1\n",
        "[PICT]\nImage=GI\n",
    );
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    assert!(install.manager.contains("GI.shp"));
    assert!(catalog.art.get("PICT").unwrap().picture.is_none());

    std::fs::write(
        patch.0.join("artmd.ini"),
        "[PICT]\nPicture=own.png\nPictureSize=1,1\n",
    )
    .unwrap();
    install.manager = vera20k_core::assets::asset_manager::AssetManager::with_mod(
        &install.directory,
        Some(&patch.0),
        vera20k_core::assets::asset_manager::MediaArchiveMode::STOCK_DIGITAL,
    )
    .unwrap();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let image = sprites
        .get("Infantry", "PICT")
        .unwrap()
        .image
        .as_ref()
        .unwrap();
    assert_eq!(image.info.name, "own.png");
    assert_eq!(image.rgba, [10, 255, 20, 255]);
}

#[test]
fn selected_art_root_picture_precedes_artmd_and_additional_art_keeps_priority() {
    let (game, patch, mut install) = picture_pack_install(
        "[PICT]\nPicture=game.png\nPictureSize=1,1\n",
        "[PICT]\nImage=missing\n",
    );
    std::fs::write(
        game.0.join("custom.ini"),
        "[PICT]\nPicture=own.png\nPictureSize=1,1\n",
    )
    .unwrap();
    std::fs::write(patch.0.join("custom.ini"), "[PICT]\nImage=missing\n").unwrap();
    let roots = vera20k_core::util::ini_roots::IniRootConfig {
        profile: vera20k_core::util::ini_roots::IniProfile::Custom,
        rules: Some("rulesmd.ini".into()),
        art: Some("custom.ini".into()),
        ai: Some("aimd.ini".into()),
        ..Default::default()
    }
    .resolve(|_| true)
    .unwrap();
    std::fs::write(
        patch.0.join("extra.ini"),
        "[PICT]\nPicture=game.png\nPictureSize=1,1\n",
    )
    .unwrap();
    install.manager = vera20k_core::assets::asset_manager::AssetManager::with_mod(
        &game.0,
        Some(&patch.0),
        vera20k_core::assets::asset_manager::MediaArchiveMode::STOCK_DIGITAL,
    )
    .unwrap()
    .with_selected_ini_roots(roots);
    let catalog =
        crate::catalog::Catalog::load_with_art(&install.manager, &install.theater, None).unwrap();
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    assert_eq!(
        sprites
            .get("Infantry", "PICT")
            .unwrap()
            .image
            .as_ref()
            .unwrap()
            .info
            .name,
        "own.png"
    );
    let catalog = crate::catalog::Catalog::load_with_art(
        &install.manager,
        &install.theater,
        Some("extra.ini"),
    )
    .unwrap();
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    assert_eq!(
        sprites
            .get("Infantry", "PICT")
            .unwrap()
            .image
            .as_ref()
            .unwrap()
            .info
            .name,
        "game.png"
    );
}
