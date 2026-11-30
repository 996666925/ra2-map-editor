use super::*;

#[test]
fn library_includes_variants_environment_objects_and_map_local_types() {
    let fixture = Fixture::new();
    std::fs::copy(
        fixture.0.join("clear01.tem"),
        fixture.0.join("clear01a.tem"),
    )
    .unwrap();
    std::fs::write(fixture.0.join("rulesmd.ini"), b"[BuildingTypes]\n0=BASE\n[InfantryTypes]\n0=GI\n[TerrainTypes]\n0=TREE\n[SmudgeTypes]\n0=CR1\n[OverlayTypes]\n0=WALL\n1=TIB01\n[Animations]\n0=ANIM\n[TREE]\nImage=GI\n[CR1]\nImage=GI\n[WALL]\nImage=GI\nWall=yes\n").unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let palette = catalog.terrain_palette(&install.manager, &install.theater);
    assert!(palette.brushes.iter().any(|b| b.key.variant == 0));
    assert!(palette.brushes.iter().any(|b| b.key.variant == 1));
    let patched = catalog
        .with_map(b"[BuildingTypes]\n0=CUSTOM\n[CUSTOM]\nImage=GI\n[OverlayTypes]\n0=NEWOVERLAY\n");
    assert_eq!(patched.object_types["Structures"], ["BASE", "CUSTOM"]);
    assert_eq!(patched.overlays, ["WALL", "TIB01", "NEWOVERLAY"]);
    assert_eq!(patched.ore, Some(1));
    let sprites = crate::sprites::SpritePalette::load(&install, &patched);
    let image = sprites
        .get("Infantry", "GI")
        .unwrap()
        .image
        .as_ref()
        .unwrap();
    assert_eq!(image.rgba, [60, 80, 100, 255, 0, 0, 0, 0]);
    assert_eq!(image.info.offset, [-1, 0]);
    assert!(sprites.get("Terrain", "TREE").unwrap().image.is_some());
    assert!(sprites.get("Smudge", "CR1").unwrap().image.is_some());
    assert!(sprites.get("Overlay", "WALL").unwrap().image.is_some());
    assert!(sprites.get("Structures", "BASE").unwrap().image.is_none());
    assert!(sprites.get("Structures", "CUSTOM").unwrap().image.is_some());
    assert_eq!(
        &sprites.overlay_frames[&("WALL".into(), 0)].rgba[..4],
        &[60, 80, 100, 255]
    );
    assert!(std::sync::Arc::ptr_eq(
        &catalog,
        &catalog.with_map(b"[Map]\nTheater=TEMPERATE\n")
    ));
}

#[test]
fn adapter_keeps_palette_transparency_and_crop_semantics() {
    let fixture = Fixture::new();
    let install = fixture.install();
    let decoded = install.decode(&AssetSelection::default()).unwrap();
    assert_eq!(&decoded.tile.rgba[..8], &[4, 8, 12, 255, 12, 20, 28, 255]);
    assert_eq!(
        decoded.tile.rgba[4 * 4 + 3],
        0,
        "outside TMP diamond stays transparent"
    );
    assert_eq!(decoded.sprite.rgba, [60, 80, 100, 255, 0, 0, 0, 0]);
    assert_eq!(decoded.sprite.info.offset, [1, 2]);
    assert_eq!(
        (decoded.sprite.info.width, decoded.sprite.info.height),
        (2, 1)
    );
    assert_eq!(decoded.tile.info.palette, "isotem.pal");
    assert_eq!(decoded.sprite.info.palette, "unittem.pal");
    assert!(!decoded.tile.info.source.is_empty());
    assert!(!decoded.sprite.info.palette_source.is_empty());

    let mut selection = AssetSelection {
        frame: 1,
        ..Default::default()
    };
    assert!(
        install
            .decode(&selection)
            .err()
            .unwrap()
            .to_string()
            .contains("越界")
    );
    selection.frame = 0;
    selection.sub_tile = 1;
    assert!(
        install
            .decode(&selection)
            .err()
            .unwrap()
            .to_string()
            .contains("不存在或为空")
    );
}

#[test]
fn loader_returns_missing_directory_error_with_request_identity() {
    let fixture = Fixture::new();
    let loader = AssetLoader::new(egui::Context::default()).unwrap();
    loader
        .request(
            42,
            AssetSelection {
                directory: fixture.0.join("missing"),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let response = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert_eq!(response.generation, 42);
    assert!(
        response
            .result
            .err()
            .unwrap()
            .to_string()
            .contains("游戏目录不存在")
    );
}
