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
fn map_palette_is_demand_built_but_install_cache_only_keeps_complete_catalogs() {
    let fixture = Fixture::with_shp_turret();
    let mut install = fixture.install();
    install.catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let catalog = install.catalog.clone();
    let plan = crate::sprites::SpritePlan {
        objects: [("Structures".into(), "GUN".into())].into(),
        ..Default::default()
    };

    let map = install
        .map_sprite_palette_controlled(&catalog, &plan, &|| false)
        .unwrap();
    assert!(!map.complete);
    assert!(
        map.objects
            .contains_key(&("Structures".into(), "GUN".into()))
    );
    assert!(map.object_is_ready("Structures", "GUN"));
    assert!(!map.entries.contains_key(&("Units".into(), "TANK".into())));
    assert!(!map.object_is_ready("Units", "TANK"));

    let extended_plan = crate::sprites::SpritePlan {
        objects: [
            ("Structures".into(), "GUN".into()),
            ("Units".into(), "TANK".into()),
        ]
        .into(),
        ..Default::default()
    };
    let extended = install
        .map_sprite_palette_seeded_controlled(&catalog, &extended_plan, Some(&map), &|| false)
        .unwrap();
    assert!(std::sync::Arc::ptr_eq(
        map.objects[&(String::from("Structures"), String::from("GUN"))].image(0),
        extended.objects[&(String::from("Structures"), String::from("GUN"))].image(0),
    ));
    assert!(
        extended
            .objects
            .contains_key(&("Units".into(), "TANK".into()))
    );

    let full = install
        .sprite_palette_controlled(&catalog, &|| false)
        .unwrap();
    assert!(full.complete);
    assert!(full.entries.contains_key(&("Units".into(), "TANK".into())));
    assert!(std::sync::Arc::ptr_eq(
        &full,
        &install
            .sprite_palette_controlled(&catalog, &|| false)
            .unwrap()
    ));
    assert!(std::sync::Arc::ptr_eq(
        &full,
        &install
            .map_sprite_palette_controlled(&catalog, &plan, &|| false)
            .unwrap()
    ));

    let changed_catalog = std::sync::Arc::new(catalog.as_ref().clone());
    let changed = install
        .sprite_palette_controlled(&changed_catalog, &|| false)
        .unwrap();
    assert!(changed.complete);
    assert!(!std::sync::Arc::ptr_eq(&full, &changed));
}

#[test]
fn partial_palette_requires_animation_preview_before_placement() {
    let mut palette = crate::sprites::SpritePalette::default();
    assert!(!palette.object_is_ready("Animations", "CUSTOM"));
    palette.entries.insert(
        ("Animations".into(), "CUSTOM".into()),
        crate::sprites::SpritePreview {
            image: None,
            detail: ra2_map_i18n::Message::Verbatim("prepared without image".into()),
            voxel: false,
            empty_building_body: false,
            building_shp: None,
        },
    );
    assert!(palette.object_is_ready("Animations", "CUSTOM"));
    palette.complete = true;
    assert!(palette.object_is_ready("Animations", "UNPREPARED"));
}

#[test]
fn cancelled_scenario_build_does_not_poison_the_scenario_cache() {
    let fixture = Fixture::new();
    let install = fixture.install();
    let ini = vera20k_core::rules::ini_parser::IniFile::from_str("[Basic]\nName=cancel\n");
    let cancelled = std::sync::atomic::AtomicBool::new(false);
    let result = install.scenario_catalog_controlled(
        "cancel.map",
        &ini,
        &|| cancelled.load(std::sync::atomic::Ordering::Relaxed),
        || {
            cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(crate::scenario_cache::ScenarioCatalog {
                catalog: std::sync::Arc::new(crate::catalog::Catalog::default()),
                warnings: Vec::new(),
            })
        },
    );
    assert!(result.is_err());

    let (_, reused) = install
        .scenario_catalog_controlled("cancel.map", &ini, &|| false, || {
            Ok(crate::scenario_cache::ScenarioCatalog {
                catalog: std::sync::Arc::new(crate::catalog::Catalog::default()),
                warnings: Vec::new(),
            })
        })
        .unwrap();
    assert!(!reused);
}

#[test]
fn scenario_cache_identity_includes_map_name_and_expanded_ini_not_map_packs() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let fixture = Fixture::new();
    let install = fixture.install();
    let ini = vera20k_core::rules::ini_parser::IniFile::from_str("[Basic]\nName=first\n");
    let builds = AtomicUsize::new(0);
    let build = || {
        builds.fetch_add(1, Ordering::Relaxed);
        Ok(crate::scenario_cache::ScenarioCatalog {
            catalog: Arc::new(crate::catalog::Catalog::default()),
            warnings: Vec::new(),
        })
    };
    let first = install
        .scenario_catalog_controlled("same.map", &ini, &|| false, build)
        .unwrap();
    let second = install
        .scenario_catalog_controlled("same.map", &ini, &|| false, || {
            panic!("an exact cache hit must not rebuild the scenario catalog")
        })
        .unwrap();
    assert!(!first.1);
    assert!(second.1);
    assert!(Arc::ptr_eq(&first.0.catalog, &second.0.catalog));
    assert_eq!(builds.load(Ordering::Relaxed), 1);

    // A repeated request with the same expanded rules reuses the result.
    assert!(
        install
            .scenario_catalog_controlled("same.map", &ini, &|| false, build)
            .unwrap()
            .1
    );
    assert_eq!(builds.load(Ordering::Relaxed), 1);

    let included_changed = vera20k_core::rules::ini_parser::IniFile::from_str(
        "[Basic]\nName=included value changed\n",
    );
    assert!(
        install
            .scenario_catalog_controlled("same.map", &included_changed, &|| false, build)
            .is_ok()
    );
    assert!(
        install
            .scenario_catalog_controlled("same.yrm", &included_changed, &|| false, build)
            .is_ok()
    );
    assert!(
        install
            .scenario_catalog_controlled("same.yrm", &included_changed, &|| false, build)
            .is_ok()
    );
    assert_eq!(builds.load(Ordering::Relaxed), 3);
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
