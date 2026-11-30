use super::*;
#[test]
fn map_starting_bases_are_forwarded_to_spawn() {
    for setting in [
        "",
        "[MultiplayerDialogSettings]\nBases=no\n",
        "[MultiplayerDialogSettings]\nBases=yes\n",
    ] {
        let mut bytes = ra2_map_document::new_map::NewMapOptions::default()
            .bytes()
            .unwrap();
        bytes.extend_from_slice(setting.as_bytes());
        let map = vera20k_core::map::map_file::load_from_bytes(bytes).unwrap();
        let text = PlayOptions::default().spawn_ini(&map).unwrap();
        let ini = vera20k_core::rules::ini_parser::IniFile::from_str(&text);
        assert_eq!(
            ini.section_or_empty("Settings").read_string("Ares", "", 16),
            "Auto",
        );
        assert_eq!(
            ini.section_or_empty("Settings").read_bool("Bases", true),
            !setting.contains("Bases=no")
        );
    }
}

#[test]
fn extended_map_exposes_all_offline_spawn_starts() {
    let map = vera20k_core::map::map_file::load_from_bytes(
        ra2_map_document::new_map::NewMapOptions {
            players: ra2_map_document::new_map::MAX_PLAYERS,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        map_player_starts(&map),
        (0..MAX_PLAYTEST_PLAYERS).collect::<Vec<_>>()
    );
    assert!(
        PlayOptions {
            ai: MAX_PLAYTEST_PLAYERS,
            start: MAX_PLAYTEST_PLAYERS - 1,
            ..Default::default()
        }
        .spawn_ini(&map)
        .is_err()
    );
    assert!(
        PlayOptions {
            start: MAX_PLAYTEST_PLAYERS,
            ..Default::default()
        }
        .spawn_ini(&map)
        .is_err()
    );
}

#[test]
fn full_offline_spawn_writes_every_slot_and_reuses_only_stock_colors() {
    let bytes = ra2_map_document::new_map::NewMapOptions {
        players: MAX_PLAYTEST_PLAYERS,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let map = vera20k_core::map::map_file::load_from_bytes(bytes).unwrap();
    for color in 0..PLAYER_COLOR_COUNT {
        let options = PlayOptions {
            ai: MAX_PLAYTEST_PLAYERS - 1,
            start: MAX_PLAYTEST_PLAYERS - 1,
            color,
            ai_side: 8,
            difficulty: 0,
            ..Default::default()
        };
        let ini =
            vera20k_core::rules::ini_parser::IniFile::from_str(&options.spawn_ini(&map).unwrap());
        let settings = ini.section_or_empty("Settings");
        assert_eq!(settings.read_int("PlayerCount", -1), 1);
        assert_eq!(settings.read_int("AIPlayers", -1), i32::from(options.ai));
        assert_eq!(settings.read_int("Color", -1), i32::from(color));
        let locations = ini.section_or_empty("SpawnLocations");
        assert_eq!(locations.read_int("Multi1", -1), i32::from(options.start));
        let mut first_eight_colors = std::collections::BTreeSet::from([i32::from(color)]);
        for slot in 2..=i32::from(MAX_PLAYTEST_PLAYERS) {
            let key = format!("Multi{slot}");
            assert_eq!(locations.read_int(&key, -1), slot - 2);
            assert_eq!(ini.section_or_empty("HouseCountries").read_int(&key, -1), 8);
            assert_eq!(ini.section_or_empty("HouseHandicaps").read_int(&key, -1), 0);
            let ai_color = ini.section_or_empty("HouseColors").read_int(&key, -1);
            assert!((0..i32::from(PLAYER_COLOR_COUNT)).contains(&ai_color));
            if slot <= 8 {
                assert!(first_eight_colors.insert(ai_color));
            }
        }
        for section in [
            "SpawnLocations",
            "HouseCountries",
            "HouseHandicaps",
            "HouseColors",
        ] {
            let next_slot = format!("Multi{}", u16::from(MAX_PLAYTEST_PLAYERS) + 1);
            assert!(!ini.section_or_empty(section).is_present(&next_slot));
        }
    }
}

#[test]
fn large_maps_keep_player_starts_beyond_the_retail_grid() {
    let bytes = ra2_map_document::new_map::NewMapOptions {
        width: 20,
        height: 600,
        players: 30,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let mut map = vera20k_core::map::map_file::load_from_bytes(bytes).unwrap();
    assert!(map.waypoints.values().any(|w| w.rx >= 512 || w.ry >= 512));
    assert_eq!(map_player_starts(&map), (0..30).collect::<Vec<_>>());
    assert!(
        PlayOptions {
            ai: 29,
            ..Default::default()
        }
        .spawn_ini(&map)
        .is_ok()
    );
    map.waypoints.get_mut(&29).unwrap().rx = 1024;
    assert_eq!(map_player_starts(&map), (0..8).collect::<Vec<_>>());
}

#[test]
fn battle_does_not_advertise_sparse_start_indices() {
    let bytes = ra2_map_document::new_map::NewMapOptions {
        players: 8,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let mut map = vera20k_core::map::map_file::load_from_bytes(bytes).unwrap();
    map.waypoints.retain(|slot, _| matches!(*slot, 0 | 7));
    assert_eq!(map_player_starts(&map), vec![0]);
    assert!(PlayOptions::default().spawn_ini(&map).is_ok());
    for options in [
        PlayOptions {
            start: 7,
            ..Default::default()
        },
        PlayOptions {
            ai: 1,
            ..Default::default()
        },
    ] {
        assert!(options.spawn_ini(&map).is_err());
    }
    map.waypoints.remove(&0);
    assert!(map_player_starts(&map).is_empty());
}

#[test]
fn sparse_extended_starts_reject_missing_and_outside_waypoints() {
    let bytes = ra2_map_document::new_map::NewMapOptions {
        players: 30,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let mut map = vera20k_core::map::map_file::load_from_bytes(bytes).unwrap();
    map.waypoints.retain(|&n, _| n == 0 || n == 29);
    let mut mission = map.waypoints[&0];
    mission.index = 30;
    map.waypoints.insert(30, mission);
    assert_eq!(map_player_starts(&map), vec![0]);
    let options = PlayOptions {
        start: 29,
        ai: 1,
        ..Default::default()
    };
    assert!(options.spawn_ini(&map).is_err());
    assert!(
        PlayOptions {
            ai: 2,
            ..options.clone()
        }
        .spawn_ini(&map)
        .is_err()
    );
    assert!(
        PlayOptions {
            start: 28,
            ..options.clone()
        }
        .spawn_ini(&map)
        .is_err()
    );
    map.waypoints.get_mut(&29).unwrap().rx = 511;
    map.waypoints.get_mut(&29).unwrap().ry = 511;
    assert_eq!(map_player_starts(&map), vec![0]);
    assert!(options.spawn_ini(&map).is_err());
}

#[test]
fn extended_starts_require_a_complete_explicit_declaration() {
    assert_eq!(
        player_start_indices(None, [0, 2, 7, 8, 29, 30]),
        vec![0, 2, 7]
    );
    assert_eq!(
        player_start_indices(None, 0..=30),
        (0..8).collect::<Vec<_>>()
    );
    assert_eq!(player_start_indices(Some(30), [29, 0, 29, 30]), vec![0]);
    assert_eq!(player_start_indices(Some(12), [0, 11, 12, 29]), vec![0]);
    assert_eq!(
        player_start_indices(Some(12), 0..30),
        (0..12).collect::<Vec<_>>()
    );
}

#[test]
fn mission_uses_map_house_and_complementary_campaign_difficulty() {
    let bytes = ra2_map_document::new_map::NewMapOptions::default()
        .bytes()
        .unwrap();
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    let o = PlayOptions {
        mission: true,
        mission_difficulty: 2,
        ..Default::default()
    };
    assert!(o.spawn_ini(&map).is_err());
    let base =
        ra2_map_document::document::Baseline::parse(std::sync::Arc::from(bytes), &map).unwrap();
    let mut doc = ra2_map_document::document::MapDocument::new(base);
    ra2_map_document::mission::seed(&mut doc).unwrap();
    doc.commit("mission");
    let map =
        vera20k_core::map::map_file::load_from_bytes(doc.snapshot().bytes().unwrap()).unwrap();
    let ini = vera20k_core::rules::ini_parser::IniFile::from_str(&o.spawn_ini(&map).unwrap());
    let s = ini.section_or_empty("Settings");
    assert!(s.read_bool("IsSinglePlayer", false));
    assert_eq!(s.read_string("Ares", "", 16), "Auto");
    assert_eq!(s.read_int("DifficultyModeComputer", -1), 0);
    assert!(!s.is_present("AIPlayers"));
    let fast = PlayOptions {
        speed: vera20k_core::sim::game_options::GAME_SPEED_90_TPS,
        ..o.clone()
    };
    let settings =
        vera20k_core::rules::ini_parser::IniFile::from_str(&fast.spawn_ini(&map).unwrap());
    assert_eq!(
        settings
            .section_or_empty("Settings")
            .read_int("GameSpeed", -1),
        8
    );
    assert!(PlayOptions { speed: 7, ..fast }.spawn_ini(&map).is_err());
}
#[test]
fn configured_ai_slots_have_distinct_starts_colors_and_reject_missing_starts() {
    let bytes = ra2_map_document::new_map::NewMapOptions {
        players: 4,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let map = vera20k_core::map::map_file::load_from_bytes(bytes).unwrap();
    let mut o = PlayOptions {
        ai: 3,
        ai_side: 8,
        difficulty: 0,
        start: 2,
        color: 4,
        ..Default::default()
    };
    let text = o.spawn_ini(&map).unwrap();
    let ini = vera20k_core::rules::ini_parser::IniFile::from_str(&text);
    assert_eq!(
        ini.section_or_empty("Settings").read_int("AIPlayers", -1),
        3
    );
    for n in 2..=4 {
        assert_eq!(
            ini.section_or_empty("HouseCountries")
                .read_int(&format!("Multi{n}"), -1),
            8
        );
        assert_eq!(
            ini.section_or_empty("HouseHandicaps")
                .read_int(&format!("Multi{n}"), -1),
            0
        );
    }
    let colors: std::collections::BTreeSet<_> = (2..=4)
        .map(|n| {
            ini.section_or_empty("HouseColors")
                .read_int(&format!("Multi{n}"), -1)
        })
        .collect();
    assert_eq!(colors.len(), 3);
    assert!(!colors.contains(&4));
    let starts: std::collections::BTreeSet<_> = (1..=4)
        .map(|n| {
            ini.section_or_empty("SpawnLocations")
                .read_int(&format!("Multi{n}"), -1)
        })
        .collect();
    assert_eq!(starts.len(), 4);
    o.ai = 4;
    assert!(o.spawn_ini(&map).is_err());
}
#[test]
fn speed_and_ai_choices_are_written_to_spawn_settings() {
    let bytes = ra2_map_document::new_map::NewMapOptions::default()
        .bytes()
        .unwrap();
    let map = vera20k_core::map::map_file::load_from_bytes(bytes).unwrap();
    for speed in (0..=6).chain([vera20k_core::sim::game_options::GAME_SPEED_90_TPS]) {
        for (ai, difficulty) in [(0, 1), (1, 2)] {
            let options = PlayOptions {
                speed,
                ai,
                difficulty,
                ai_side: 9,
                ..Default::default()
            };
            let text = options.spawn_ini(&map).unwrap();
            let ini = vera20k_core::rules::ini_parser::IniFile::from_str(&text);
            assert_eq!(
                ini.section_or_empty("Settings").read_int("GameSpeed", -1),
                i32::from(speed)
            );
            assert_eq!(
                ini.section_or_empty("Settings").read_int("AIPlayers", -1),
                i32::from(ai)
            );
            let countries = ini.section_or_empty("HouseCountries");
            assert_eq!(countries.is_present("Multi2"), ai > 0);
            if ai > 0 {
                assert_eq!(countries.read_int("Multi2", -1), 9);
                assert_eq!(
                    ini.section_or_empty("HouseHandicaps")
                        .read_int("Multi2", -1),
                    2
                );
            }
        }
    }
    assert!(
        PlayOptions {
            speed: 7,
            ..Default::default()
        }
        .spawn_ini(&map)
        .is_err()
    );
}
