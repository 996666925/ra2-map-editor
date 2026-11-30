use super::*;

#[test]
fn map_shp_uses_canvas_offsets_and_native_infantry_direction_without_thumbnail_scaling() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=GI\n[GI]\nImage=GI\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GI]\nSequence=ReadySeq\nXDrawOffset=3\nYDrawOffset=4\n[ReadySeq]\nReady=0,1,1\n",
    )
    .unwrap();
    // Eight differently indexed cropped frames on a 4x4 logical canvas.
    let mut shp = Vec::new();
    for v in [0u16, 4, 4, 8] {
        shp.extend(v.to_le_bytes());
    }
    for frame in 0..8u32 {
        for v in [1u16, 2, 2, 1] {
            shp.extend(v.to_le_bytes());
        }
        shp.extend([0; 12]);
        shp.extend((8 + 8 * 24 + frame * 2).to_le_bytes());
    }
    for _ in 0..8 {
        shp.extend([1, 0]);
    }
    std::fs::write(fixture.0.join("gi.shp"), shp).unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let object = &sprites.objects[&("Infantry".into(), "GI".into())];
    assert_eq!(object.anchor, [3., 4.]);
    for (facing, frame) in [(0, 7), (64, 5), (128, 3), (192, 1), (224, 0), (236, 7)] {
        let image = object.image(facing);
        assert_eq!(image.info.index, frame);
        assert_eq!(image.info.offset, [-1, 0]);
        assert_eq!((image.info.width, image.info.height), (2, 1));
        assert_eq!(image.rgba[7], 0);
    }
    assert!(std::sync::Arc::ptr_eq(object.image(0), object.image(8)));
}

#[test]
fn infantry_ready_uses_retained_type_bank_after_map_image_reread() {
    use vera20k_core::rules::ini_parser::IniFile;
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=GI\n[GI]\nImage=GI\n",
    )
    .unwrap();
    std::fs::write(fixture.0.join("artmd.ini"), b"[GI]\nSequence=BaseSeq\n[BaseSeq]\nReady=2,1,1\n[ALT]\nSequence=MapSeq\n[MapSeq]\nReady=5\n").unwrap();
    let frames: Vec<_> = (0..16).map(|_| ([1, 2], [1, 0])).collect();
    write_shp_frames(&fixture, "gi.shp", &frames);
    write_shp_frames(&fixture, "alt.shp", &frames);
    let install = fixture.install();
    let map = b"[GI]\nImage=ALT\n";
    let mut catalog =
        crate::catalog::Catalog::load(&install.manager, &install.theater).with_map(map);
    let projected = crate::mission_resources::scenario_registries(
        &install.manager,
        &IniFile::from_bytes(map).unwrap(),
        false,
        None,
    )
    .unwrap();
    std::sync::Arc::make_mut(&mut catalog).infantry_appearances = projected.infantry_appearances;
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let object = &sprites.objects[&("Infantry".into(), "GI".into())];
    // MapSeq replaces Start only: the same InfantryType retains count/stride.
    assert_eq!(object.image(0).info.index, 12);
    assert_eq!(object.image(224).info.index, 5);
    assert_eq!(
        sprites
            .get("Infantry", "GI")
            .unwrap()
            .image
            .as_ref()
            .unwrap()
            .info
            .index,
        12
    );
    assert_eq!(object.image(0).info.name.to_ascii_lowercase(), "alt.shp");
}

#[test]
fn infantry_ready_uses_signed_nondirectional_stride() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=GI\n[GI]\nImage=GI\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GI]\nSequence=ReadySeq\n[ReadySeq]\nReady=2,1,-3\n",
    )
    .unwrap();
    write_shp_frames(&fixture, "gi.shp", &[([1, 2], [1, 0]); 4]);
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let object = &sprites.objects[&("Infantry".into(), "GI".into())];
    assert_eq!(object.image(0).info.index, 2);
    assert_eq!(object.image(128).info.index, 2);
    assert_eq!(
        sprites
            .get("Infantry", "GI")
            .unwrap()
            .image
            .as_ref()
            .unwrap()
            .info
            .index,
        2
    );
}
