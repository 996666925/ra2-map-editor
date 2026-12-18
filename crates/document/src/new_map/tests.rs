use super::*;
use crate::{document::MapDocument, source::SourceMap};
use std::collections::HashSet;
use vera20k_core::map::playfield::{PlayfieldBounds, size_diamond_contains};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[test]
fn elevated_small_maps_reject_empty_start_intervals_before_generation() {
    for (height, last_valid) in [(20, 20), (30, 40), (40, 60)] {
        for level in [last_valid + 1, last_valid + 2, 127] {
            let options = NewMapOptions {
                width: 20,
                height,
                level,
                ..Default::default()
            };
            assert!(
                options.validate().is_err(),
                "height={height}, level={level}"
            );
            assert!(options.bytes().is_err());
        }
        let options = NewMapOptions {
            width: 20,
            height,
            level: last_valid,
            players: 30,
            ..Default::default()
        };
        assert!(options.validate().is_ok());
        assert!(options.bytes().is_ok());
    }
}

#[test]
fn blank_maps_cover_the_exact_diamond_and_have_distinct_playable_starts() {
    for (width, height, level, players) in [
        (20, 20, 0, 30),
        (20, 20, 14, 30),
        (20, 20, 20, 30),
        (20, 30, 40, 30),
        (20, 40, 60, 30),
        (40, 40, 36, 30),
        (20, 492, 14, 30),
        (492, 20, 14, 30),
        (81, 43, 7, 3),
        (256, 256, 14, 30),
        (255, 257, 0, 8),
        (256, 257, 0, 30),
        (20, 1004, 14, 30),
        (1004, 20, 14, 30),
        (512, 512, 14, 30),
    ] {
        let options = NewMapOptions {
            width,
            height,
            level,
            players,
            ..Default::default()
        };
        let bytes = options.bytes().unwrap();
        let (source, map) =
            SourceMap::parse("Untitled.map".into(), "new".into(), bytes.clone()).unwrap();
        assert_eq!(
            (map.header.width, map.header.height),
            (width.into(), height.into())
        );
        assert_eq!(map.header.theater, "TEMPERATE");
        assert_eq!(
            map.ini.section_or_empty("Basic").read_int("MaxPlayers", 0),
            i32::from(players)
        );
        assert_eq!(
            vera20k_core::map::waypoints::skirmish_player_capacity(&map.ini),
            i32::from(players)
        );
        let bounds = PlayfieldBounds::from_map_header(&map.header);
        assert_eq!(
            (
                bounds.off_fc,
                bounds.off_100,
                bounds.off_104,
                bounds.off_108
            ),
            (2, 4, i32::from(width) - 4, i32::from(height) - 10)
        );
        let cells: HashSet<_> = map.cells.iter().map(|c| (c.rx, c.ry)).collect();
        assert_eq!(
            cells.len(),
            usize::from(height) * (2 * usize::from(width) - 1)
        );
        assert!(
            map.cells
                .iter()
                .all(|c| c.tile_index == 0 && c.sub_tile == 0 && c.z == level)
        );
        for y in 0..=width + height {
            for x in 0..=width + height {
                assert_eq!(
                    cells.contains(&(x, y)),
                    size_diamond_contains(width.into(), height.into(), (x as i16, y as i16))
                );
            }
        }
        let doc = MapDocument::new(source.edit_base.unwrap());
        let starts: Vec<_> = doc.records().into_values().collect();
        assert_eq!(starts.len(), players as usize);
        for index in 0..players {
            assert!(starts.iter().any(|r| r.key == index.to_string()));
        }
        let unique: HashSet<_> = starts.iter().map(|r| r.cell().unwrap()).collect();
        assert_eq!(unique.len(), starts.len());
        assert!(starts.iter().all(|r| {
            let [x, y] = r.cell().unwrap();
            r.section == "Waypoints"
                && cells.contains(&(x, y))
                && bounds.contains_geometry_packed(x.into(), y.into())
                && bounds.contains_height_aware_packed(x.into(), y.into(), level as i8, 0)
        }));
        assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
        for cell in &map.cells {
            assert_eq!(doc.overlay([cell.rx, cell.ry]), (NO_OVERLAY_ID, 0));
            assert!(doc.terrain([cell.rx, cell.ry]).is_some());
        }
    }
}
#[test]
fn extended_grid_does_not_alias_unrepresentable_waypoint_coordinates() {
    let bytes = NewMapOptions {
        width: MAX_MAP_DIMENSION,
        height: MIN_MAP_DIMENSION,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) = SourceMap::parse("wide.map".into(), "new".into(), bytes).unwrap();
    let mut doc = MapDocument::new(source.edit_base.unwrap());
    let at = [1000, 10];
    doc.check_cell(at).unwrap();
    doc.add_record("Units", at, "Americans", "MTNK").unwrap();
    assert!(doc.waypoint(29, at).is_err());
    assert!(doc.add_record("Terrain", at, "Neutral", "TREE01").is_err());
    let start = doc
        .records()
        .into_values()
        .find(|r| r.section == "Waypoints")
        .unwrap();
    assert!(start.moved(at).is_err());
}

#[test]
fn invalid_creation_options_fail_before_allocating_or_injecting_ini() {
    let options = NewMapOptions::default();
    for title in [
        "",
        "  ",
        "map\n[Map]\nSize=0,0,9999,9999",
        "map\0",
        "name;comment",
    ] {
        assert!(
            NewMapOptions {
                title: title.into(),
                ..options.clone()
            }
            .bytes()
            .is_err()
        );
    }
    for (width, height) in [
        (0, 80),
        (19, 80),
        (1005, 20),
        (20, 1005),
        (512, 513),
        (65535, 65535),
    ] {
        assert!(
            NewMapOptions {
                width,
                height,
                ..options.clone()
            }
            .bytes()
            .is_err()
        );
    }
    assert!(
        NewMapOptions {
            level: 128,
            ..options.clone()
        }
        .bytes()
        .is_err()
    );
    for players in [0, 1, MAX_PLAYERS + 1, 255] {
        assert!(
            NewMapOptions {
                players,
                ..options.clone()
            }
            .bytes()
            .is_err()
        );
    }
}
