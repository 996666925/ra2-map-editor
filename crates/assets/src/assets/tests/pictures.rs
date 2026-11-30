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
    assert!(preview.detail.contains("GAPOWR.png"), "{}", preview.detail);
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
