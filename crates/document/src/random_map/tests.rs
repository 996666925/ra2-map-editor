use super::*;
use crate::{document::MapDocument, source::SourceMap};
use vera20k_core::map::{map_file, overlay::OverlayEntry};

#[test]
fn refreshed_seed_stays_in_range_and_differs_from_the_previous_seed() {
    let mut options = RandomMapOptions::default();
    for previous in [0, 1, 32768, 65535] {
        options.terrain.seed = previous;
        options.refresh_seed();
        assert_ne!(options.terrain.seed, previous);
        assert!((0..=65535).contains(&options.terrain.seed));
    }
}

#[test]
fn random_map_lighting_defaults_to_blank_and_roundtrips_selected_time() {
    use vera20k_core::rules::ini_parser::IniFile;

    let mut options = RandomMapOptions::default();
    assert!(options.use_default_lighting);
    let mut map = map_file::load_from_bytes(NewMapOptions::default().bytes().unwrap()).unwrap();
    map.ini = IniFile::from_str("[Lighting]\nAmbient=0.500000\nRed=0.600000\nLevel=0.015000\n");

    let bytes = options.map_bytes(&map, false, Ok).unwrap();
    let ini = IniFile::from_bytes(&bytes).unwrap();
    let lighting = ini.section("Lighting").unwrap();
    assert_eq!(lighting.read_string("Ambient", "", 32), "1.000000");
    assert_eq!(lighting.read_string("Red", "", 32), "1.000000");
    assert!(!lighting.is_present("Level"));
    assert!(
        RandomMapOptions::from_ini(&ini, "test", false)
            .unwrap()
            .use_default_lighting
    );

    use vera20k_core::map::rmg::extras::Extra;
    options.terrain.extras.set(Extra::Mood, 2);
    let mood = IniFile::from_bytes(&options.map_bytes(&map, false, Ok).unwrap()).unwrap();
    assert_eq!(
        mood.section("Lighting").unwrap().read_string("Red", "", 32),
        "0.600000"
    );
    let restored = RandomMapOptions::from_ini(&mood, "test", false).unwrap();
    assert!(restored.has_mood() && restored.use_default_lighting);
    options.terrain.extras.set(Extra::Mood, 0);
    options.use_default_lighting = false;
    options.terrain.time = 3;
    let bytes = options.map_bytes(&map, false, Ok).unwrap();
    let ini = IniFile::from_bytes(&bytes).unwrap();
    let lighting = ini.section("Lighting").unwrap();
    assert_eq!(lighting.read_string("Ambient", "", 32), "0.500000");
    assert_eq!(lighting.read_string("Red", "", 32), "0.600000");
    assert_eq!(lighting.read_string("Level", "", 32), "0.015000");
    let restored = RandomMapOptions::from_ini(&ini, "test", false).unwrap();
    assert!(!restored.use_default_lighting);
    assert_eq!(restored.terrain.time, 3);
}

#[test]
fn urban_areas_roundtrips_only_in_the_selected_map_dialect() {
    let mut options = RandomMapOptions::default();
    options.terrain.urban_areas = true;
    let map = map_file::load_from_bytes(NewMapOptions::default().bytes().unwrap()).unwrap();
    let ares_bytes = options.map_bytes(&map, true, Ok).unwrap();
    let stock_bytes = options.map_bytes(&map, false, Ok).unwrap();
    assert!(
        ares_bytes
            .windows(b"UrbanAreas=yes".len())
            .any(|line| line == b"UrbanAreas=yes")
    );
    assert!(
        !stock_bytes
            .windows(b"UrbanAreas".len())
            .any(|line| line == b"UrbanAreas")
    );
    for ares in [true, false] {
        let (source, _) = SourceMap::parse_with_ares(
            "recipe.map".into(),
            "test".into(),
            ares_bytes.clone(),
            ares,
        )
        .unwrap();
        let _other_map = vera20k_core::rules::ares_switch::read_ares_way(!ares);
        assert_eq!(
            RandomMapOptions::from_source(&source)
                .unwrap()
                .terrain
                .urban_areas,
            ares
        );
    }
}

#[test]
fn generated_map_roundtrip_keeps_terrain_overlays_objects_starts_and_recipe() {
    let mut bytes = NewMapOptions::default().bytes().unwrap();
    bytes.extend_from_slice(b"[Terrain]\r\n80080=TREE01\r\n[Structures]\r\n0=Neutral,CAOILD,256,85,85,0,None,1,0,1,0,0,None,None,None,0\r\n");
    let mut map = map_file::load_from_bytes(bytes).unwrap();
    map.cells[0].tile_index = 100;
    map.cells[0].sub_tile = 2;
    map.cells[0].z = 4;
    map.cells[0].legacy_ice_byte = 0x80;
    map.overlays.push(OverlayEntry {
        rx: 80,
        ry: 81,
        overlay_id: 102,
        frame: 9,
    });
    let mut options = RandomMapOptions {
        title: "随机战场".into(),
        ..Default::default()
    };
    options.terrain.urban_enabled = true;
    options.terrain.urban_presence = 73;
    use vera20k_core::map::rmg::extras::Extra;
    options.terrain.extras.set(Extra::TownStyle, 1);
    let bytes = options
        .map_bytes(&map, false, |tile| Ok(if tile == 100 { 97 } else { tile }))
        .unwrap();
    let (source, reopened) =
        SourceMap::parse("random.map".into(), "test".into(), bytes.clone()).unwrap();
    assert_eq!(source.title, "随机战场");
    assert_eq!(reopened.cells[0].tile_index, 97);
    assert_eq!(reopened.cells[0].sub_tile, 2);
    assert_eq!(reopened.cells[0].z, 4);
    assert_eq!(reopened.cells[0].legacy_ice_byte, 0x80);
    assert_eq!(reopened.terrain_objects[0].name, "TREE01");
    assert_eq!(reopened.entities[0].type_id, "CAOILD");
    assert_eq!(reopened.waypoints.len(), 2);
    let mut recipe = RmgOptions::default();
    recipe.apply_sed(&reopened.ini, false);
    assert!(recipe.urban_enabled);
    assert_eq!(recipe.urban_presence, 73);
    let restored = RandomMapOptions::from_source(&source).unwrap();
    assert!(restored.terrain.urban_enabled);
    assert_eq!(restored.terrain.urban_presence, 73);
    assert_eq!(restored.terrain.extras.get(Extra::TownStyle), 1);
    assert_eq!(restored.terrain.seed, options.terrain.seed);
    assert_eq!(restored.ore, options.ore);
    assert_eq!(
        reopened
            .ini
            .section_or_empty("RandomMap")
            .read_int("Seed", -1),
        1
    );
    let document = MapDocument::new(source.edit_base.unwrap());
    assert_eq!(document.overlay([80, 81]), (102, 9));
    assert_eq!(document.snapshot().bytes().unwrap(), bytes);
    assert!(
        options
            .map_bytes(&map, false, |_| anyhow::bail!("unrepresentable tile"))
            .is_err()
    );
    map.waypoints.remove(&0);
    assert!(options.map_bytes(&map, false, Ok).is_err());
}

#[test]
fn generated_civilians_reopen_in_their_own_sections_with_facing_and_idle_mission() {
    let mut bytes = NewMapOptions::default().bytes().unwrap();
    bytes.extend_from_slice(
        b"[Structures]\r\n0=Neutral,CAOILD,256,85,85,0\r\n\
            [Units]\r\n0=Neutral,TRUCKA,256,81,82,192,None,None,0,-1,0,-1,1,1\r\n\
            [Infantry]\r\n0=Neutral,CIV1,256,83,84,2,None,64,None,0,-1,0,1,1\r\n\
            [Aircraft]\r\n0=Neutral,ORCA,256,86,87,128,None,None,0,-1,1,1\r\n",
    );
    let map = map_file::load_from_bytes(bytes).unwrap();
    let saved = RandomMapOptions::default()
        .map_bytes(&map, false, Ok)
        .unwrap();
    let (source, reopened) =
        SourceMap::parse("town.map".into(), "test".into(), saved.clone()).unwrap();
    assert_eq!(reopened.entities.len(), map.entities.len());
    for original in &map.entities {
        let entity = reopened
            .entities
            .iter()
            .find(|e| e.type_id == original.type_id)
            .unwrap();
        assert_eq!(entity.category, original.category);
        assert_eq!(entity.owner, original.owner);
        assert_eq!(entity.health, original.health);
        assert_eq!(
            (entity.cell_x, entity.cell_y),
            (original.cell_x, original.cell_y)
        );
        assert_eq!(entity.facing, original.facing);
        assert_eq!(entity.sub_cell, original.sub_cell);
        assert_eq!(entity.mission, None);
        assert!(entity.recruitable_a && entity.recruitable_b);
    }
    let document = MapDocument::new(source.edit_base.unwrap());
    for section in ["Structures", "Units", "Infantry", "Aircraft"] {
        assert_eq!(
            document
                .record_iter()
                .filter(|(_, r)| r.section == section)
                .count(),
            1
        );
    }
    assert_eq!(document.snapshot().bytes().unwrap(), saved);
}

#[test]
fn restores_engine_resource_modes_and_legacy_editor_gem_toggle() {
    use vera20k_core::rules::ini_parser::IniFile;
    for resources in 0..=3 {
        let mut engine = RmgOptions {
            resources,
            seed: 42,
            ..Default::default()
        };
        engine.normalize();
        let bytes = engine.to_sed_bytes(false);
        let ini = IniFile::from_bytes(&bytes).unwrap();
        let restored = RandomMapOptions::from_ini(&ini, "test", false).unwrap();
        assert_eq!(restored.terrain, engine);
        assert!(restored.gems);
    }
    for resources in [1, 3] {
        let ini = IniFile::from_str(&format!(
            "[RandomMap]\nResources={resources}\nEditorOre=yes\n"
        ));
        let restored = RandomMapOptions::from_ini(&ini, "test", false).unwrap();
        assert_eq!(restored.terrain.resources, resources);
        assert_eq!(restored.gems, resources == 3);
    }
    let map = map_file::load_from_bytes(NewMapOptions::default().bytes().unwrap()).unwrap();
    let options = RandomMapOptions {
        gems: false,
        ..Default::default()
    };
    let bytes = options.map_bytes(&map, false, Ok).unwrap();
    let ini = IniFile::from_bytes(&bytes).unwrap();
    let restored = RandomMapOptions::from_ini(&ini, "test", false).unwrap();
    assert!(!restored.gems);
    assert_eq!(restored.terrain.resources, 3);
}

#[test]
fn validates_random_map_controls_before_generation() {
    let options = RandomMapOptions::default();
    options.validate().unwrap();
    for field in [
        "theater",
        "map_type",
        "width",
        "height",
        "num_players",
        "seed",
        "water_amount",
        "ruggedness",
        "vegetation",
        "accessibility",
        "region_size",
        "tiberium",
        "tiberium_layout",
        "urban_presence",
        "resources",
    ] {
        let mut bad = options.clone();
        let value = match field {
            "theater" => &mut bad.terrain.theater,
            "map_type" => &mut bad.terrain.map_type,
            "width" => &mut bad.terrain.width,
            "height" => &mut bad.terrain.height,
            "num_players" => &mut bad.terrain.num_players,
            "seed" => &mut bad.terrain.seed,
            "water_amount" => &mut bad.terrain.water_amount,
            "ruggedness" => &mut bad.terrain.ruggedness,
            "vegetation" => &mut bad.terrain.vegetation,
            "accessibility" => &mut bad.terrain.accessibility,
            "region_size" => &mut bad.terrain.region_size,
            "tiberium" => &mut bad.terrain.tiberium,
            "tiberium_layout" => &mut bad.terrain.tiberium_layout,
            "urban_presence" => &mut bad.terrain.urban_presence,
            _ => &mut bad.terrain.resources,
        };
        *value = -1;
        assert!(bad.validate().is_err(), "{field}");
    }
    for region_size in [0, 100, 101] {
        let mut options = options.clone();
        options.terrain.region_size = region_size;
        assert_eq!(options.validate().is_ok(), region_size <= 100);
    }
    for title in ["", "x\n[Map]", "x;comment"] {
        assert!(
            RandomMapOptions {
                title: title.into(),
                ..options.clone()
            }
            .validate()
            .is_err()
        );
    }
    for players in 2..=i32::from(MAX_PLAYERS) {
        for size in 0..=vera20k_core::map::rmg::MAX_SIZE_OPTION {
            let mut options = options.clone();
            options.terrain.num_players = players;
            options.terrain.width = size;
            options.terrain.height = size;
            options.validate().unwrap();
            assert_eq!(
                options.geometry(),
                MapGeometry::from_options(&options.terrain),
                "editor geometry must follow the engine for {players} players and size {size}"
            );
        }
    }
    for players in [0, 1, i32::from(MAX_PLAYERS) + 1, i32::MAX] {
        let mut bad = options.clone();
        bad.terrain.num_players = players;
        assert!(bad.validate().is_err());
    }
}

#[test]
fn extended_player_capacity_and_all_start_slots_survive_serialization() {
    let mut options = RandomMapOptions::default();
    options.terrain.num_players = i32::from(MAX_PLAYERS);
    let (width, height) = options.dimensions();
    let blank = NewMapOptions {
        width,
        height,
        players: MAX_PLAYERS,
        ..Default::default()
    };
    let map = map_file::load_from_bytes(blank.bytes().unwrap()).unwrap();
    let bytes = options.map_bytes(&map, false, Ok).unwrap();
    let (source, map) =
        SourceMap::parse("extended.map".into(), "test".into(), bytes.clone()).unwrap();
    assert_eq!(
        vera20k_core::map::waypoints::skirmish_player_capacity(&map.ini),
        i32::from(MAX_PLAYERS)
    );
    assert_eq!(
        map.ini
            .section_or_empty("RandomMap")
            .read_int("NumPlayers", 0),
        i32::from(MAX_PLAYERS)
    );
    assert!((0..u32::from(MAX_PLAYERS)).all(|slot| map.waypoints.contains_key(&slot)));
    let doc = MapDocument::new(source.edit_base.unwrap());
    assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
}

#[test]
fn random_map_serialization_preserves_mixed_decimal_and_wide_cells() {
    let mut map = map_file::load_from_bytes(
        NewMapOptions {
            width: 1004,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();
    let start = map.waypoints.get_mut(&0).unwrap();
    start.rx = 1000;
    start.ry = 10;
    for rx in [999, 1000] {
        map.terrain_objects
            .push(vera20k_core::map::overlay::TerrainObject {
                rx,
                ry: 10,
                name: "TREE01".into(),
            });
    }
    let bytes = RandomMapOptions::default()
        .map_bytes(&map, false, Ok)
        .unwrap();
    let (source, reopened) = SourceMap::parse("random.map".into(), "test".into(), bytes).unwrap();
    assert_eq!(
        reopened
            .ini
            .section_or_empty("Map")
            .read_int("VeraCellFormat", 0),
        1
    );
    assert_eq!(
        (reopened.waypoints[&0].rx, reopened.waypoints[&0].ry),
        (1000, 10)
    );
    assert_eq!(
        (reopened.waypoints[&1].rx, reopened.waypoints[&1].ry),
        (map.waypoints[&1].rx, map.waypoints[&1].ry)
    );
    let doc = MapDocument::new(source.edit_base.unwrap());
    for at in [[999, 10], [1000, 10]] {
        assert!(reopened.terrain_objects.iter().any(|t| [t.rx, t.ry] == at));
        assert!(
            doc.record_iter()
                .any(|(_, r)| r.section == "Terrain" && r.cell() == Some(at))
        );
    }
}

#[test]
fn generated_derelict_origins_follow_reindexed_structure_keys() {
    let mut bytes = NewMapOptions::default().bytes().unwrap();
    bytes.extend_from_slice(b"\n[Structures]\n7=Neutral,GAPILE,100,20,20,0,None,1,0,0,0,0,None,None,None,0\n9=Neutral,GAPOWR,256,24,24,0,None,1,0,1,0,0,None,None,None,0\n[VeraDerelicts]\n7=yes\n");
    let map = map_file::load_from_bytes(bytes).unwrap();
    let output = RandomMapOptions::default()
        .map_bytes(&map, false, Ok)
        .unwrap();
    let parsed = map_file::load_from_bytes(output).unwrap();
    assert!(parsed.entities[0].structure_columns.derelict);
    assert!(!parsed.entities[1].structure_columns.derelict);
    assert_eq!(
        parsed
            .ini
            .section_or_empty("VeraDerelicts")
            .read_name("0", 16),
        Some("yes")
    );
    assert!(!parsed.ini.section_or_empty("VeraDerelicts").is_present("7"));
}
