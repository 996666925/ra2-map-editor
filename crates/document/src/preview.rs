//! Publish terrain thumbnails and the numbered starts drawn over them by the game.
use crate::raw_ini::{RawIni, pack_lines};
use anyhow::{Result, ensure};
use ra2_map_i18n::tr;
use std::{collections::BTreeMap, sync::Arc};
use vera20k_core::map::{
    map_file::MapFile,
    playfield::PlayfieldBounds,
    preview::{PreviewSourceBounds, PreviewStartPoint},
    waypoints::{multiplayer_start_waypoints_for_capacity, skirmish_player_capacity},
};

/// A Header is a dense, one-based list. Stop at the first missing slot as
/// ComputeScenarioHeaderFromMap does, so a later waypoint never changes number.
pub fn start_cells(map: &MapFile) -> Option<Vec<(u16, u16)>> {
    let basic = map.ini.section_or_empty("Basic");
    let has_header = map.ini.section("Header").is_some();
    // Loose multiplayer maps can omit MultiplayerOnly. Mission maps often
    // identify the player's house instead, and use the same low slots for scripts.
    let multiplayer = !basic.is_present("Player")
        && (has_header
            || basic.is_present("MaxPlayers")
            || basic.is_present("GameMode")
            || map.waypoints.contains_key(&1));
    if !basic.read_bool("MultiplayerOnly", multiplayer) {
        return None;
    }
    let starts = multiplayer_start_waypoints_for_capacity(
        &map.waypoints,
        skirmish_player_capacity(&map.ini),
    );
    let side = map.header.cell_grid().side();
    let cells: Vec<_> = starts
        .into_iter()
        .enumerate()
        // The legacy decoder narrows negative cells (including -1) to u16.
        .take_while(|(slot, w)| {
            w.index as usize == *slot && (w.rx, w.ry) != (0, 0) && w.rx < side && w.ry < side
        })
        .map(|(_, w)| (w.rx, w.ry))
        .collect();
    (has_header || !cells.is_empty()).then_some(cells)
}

/// GenerateTerrainPreview uses pairs of horizontal pixels and single rows,
/// with signed division toward zero even on maps wider than 512 cells.
fn project(x: u16, y: u16) -> PreviewStartPoint {
    let (x, y) = (i32::from(x), i32::from(y));
    PreviewStartPoint {
        x: (x - y + 512) / 2,
        y: (x + y + 1) / 2,
    }
}

/// Measure the cells actually drawn, including sparse maps. Each projected
/// column contributes two pixels to the thumbnail, each row contributes one.
pub fn projected_bounds(
    cells: impl Iterator<Item = (u16, u16)>,
    starts: &[(u16, u16)],
) -> Option<PreviewSourceBounds> {
    let mut points = cells.map(|(x, y)| project(x, y));
    let first = points.next()?;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (first.x, first.y, first.x, first.y);
    for p in points {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    Some(PreviewSourceBounds {
        origin_x: min_x,
        origin_y: min_y,
        width: (max_x - min_x) as u32,
        height: (max_y - min_y) as u32,
        start_points: starts
            .iter()
            .map(|&(x, y)| project(x, y))
            .take_while(|p| (min_x..=max_x).contains(&p.x) && (min_y..=max_y).contains(&p.y))
            .collect(),
    })
}

/// Publishing appends a preview or digest after a line feed. The engine
/// ignores an unterminated final INI entry until that line feed is present.
/// Match the published text without changing snapshots or binary wrappers.
pub fn load_for_preview(mut bytes: Vec<u8>) -> Result<MapFile> {
    if !bytes.ends_with(b"\n") && !bytes.contains(&0) {
        bytes.push(b'\n');
    }
    Ok(vera20k_core::map::map_file::load_from_bytes(bytes)?)
}

fn map_header(raw: &RawIni) -> Result<Option<PreviewSourceBounds>> {
    if raw.entries("IsoMapPack5").next().is_none() {
        return Ok(None);
    }
    let map = load_for_preview(raw.bytes.to_vec())?;
    let Some(starts) = start_cells(&map) else {
        return Ok(None);
    };
    let field = PlayfieldBounds::from_map_header(&map.header);
    let cells = map
        .cells
        .iter()
        .filter(|c| field.contains_geometry_packed(i32::from(c.rx), i32::from(c.ry)))
        .map(|c| (c.rx, c.ry));
    Ok(projected_bounds(cells, &starts))
}

pub(crate) fn derived_key(key: &str) -> bool {
    matches!(
        key,
        "StartX" | "StartY" | "Width" | "Height" | "NumberStartingPoints"
    ) || key.strip_prefix("Waypoint").is_some_and(|n| {
        matches!(n.as_bytes().first(), Some(b'1'..=b'9'))
            && n.parse::<u8>()
                .is_ok_and(|i| i <= crate::new_map::MAX_PLAYERS)
    })
}

fn patch(raw: &RawIni, header: Option<&PreviewSourceBounds>, invalidate: bool) -> Result<Vec<u8>> {
    let mut changes = BTreeMap::new();
    let mut append = BTreeMap::new();
    let mut packs = BTreeMap::new();
    if let Some(header) = header {
        let mut fields = vec![
            ("StartX".to_string(), header.origin_x.to_string()),
            ("StartY".to_string(), header.origin_y.to_string()),
            ("Width".to_string(), header.width.to_string()),
            ("Height".to_string(), header.height.to_string()),
            (
                "NumberStartingPoints".to_string(),
                header.start_points.len().to_string(),
            ),
        ];
        for (i, p) in header.start_points.iter().enumerate() {
            fields.push((format!("Waypoint{}", i + 1), format!("{},{}", p.x, p.y)));
        }
        // The native reader looks up one physical section, never a union.
        // Complete each Header independently and keep comments on existing keys.
        let mut sections = raw
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                line.section == "Header"
                    && raw.bytes[line.bytes.clone()]
                        .trim_ascii_start()
                        .starts_with(b"[Header]")
            })
            .peekable();
        if sections.peek().is_none() {
            append.insert(
                "Header".into(),
                fields
                    .into_iter()
                    .map(|(k, v)| (k, v.into_bytes()))
                    .collect(),
            );
        } else {
            let mut entries = raw.entries("Header").peekable();
            while let Some((row, line)) = sections.next() {
                let end = sections.peek().map_or(raw.lines.len(), |(i, _)| *i);
                let mut missing = fields.clone();
                while let Some((index, entry)) = entries.next_if(|(i, _)| *i < end) {
                    if let Some(key) = entry.key.as_deref().filter(|k| derived_key(k)) {
                        let value = missing
                            .iter()
                            .position(|(k, _)| k == key)
                            .map(|i| missing.remove(i).1.into_bytes());
                        changes.insert(index, value);
                    }
                }
                if !missing.is_empty() {
                    // A section heading has an empty value range at the end of its line.
                    let mut extra = Vec::new();
                    if !raw.bytes[line.bytes.clone()].ends_with(b"\n") {
                        extra.extend_from_slice(&raw.newline);
                    }
                    for (key, value) in missing {
                        extra.extend_from_slice(format!("{key}={value}").as_bytes());
                        extra.extend_from_slice(&raw.newline);
                    }
                    changes.insert(row, Some(extra));
                }
            }
            crate::stitch::upgrade_preview_layout(raw, &mut packs)?;
        }
    }
    Ok(raw.patch(&changes, &packs, &append, invalidate))
}

/// Native lookup can choose a different physical section or key from the
/// editor. Check ambiguous starts before replacing a file.
fn finish(raw: &RawIni, bytes: &[u8]) -> Result<Vec<u8>> {
    use vera20k_core::rules::{ares_switch::ares_way, ini_parser::IniFile};

    let saved = crate::digest::embed(bytes)?;
    let repeated_section = raw
        .lines
        .iter()
        .filter(|line| {
            line.section == "Waypoints"
                && raw.bytes[line.bytes.clone()]
                    .trim_ascii_start()
                    .starts_with(b"[Waypoints]")
        })
        .nth(1)
        .is_some();
    // Match Baseline's first-key (vanilla) or last-key (Ares) selection
    // without deleting or rewriting any of the author's shadow entries.
    let mut slots = BTreeMap::new();
    let mut repeated_key = false;
    for (row, line) in raw.entries("Waypoints") {
        let Some(slot) = line
            .key
            .as_deref()
            .and_then(crate::player_starts::PlayerSlots::slot)
        else {
            continue;
        };
        let selected = slots.entry(slot).or_insert(row);
        if *selected != row {
            repeated_key = true;
            if ares_way() {
                *selected = row;
            }
        }
    }
    if !repeated_section && !repeated_key {
        return Ok(saved);
    }
    let mut selected = b"[Waypoints]\n".to_vec();
    for row in slots.values() {
        selected.extend_from_slice(&raw.bytes[raw.lines[*row].bytes.clone()]);
        selected.push(b'\n');
    }
    let edited = IniFile::from_bytes(&selected)?;
    let check = |ini: &IniFile| -> Result<()> {
        let actual = ini.section_or_empty("Waypoints");
        let expected = edited.section_or_empty("Waypoints");
        for slot in slots.keys() {
            let key = slot.to_string();
            ensure!(
                actual.read_int(&key, 0) == expected.read_int(&key, 0),
                if repeated_section {
                    tr!(
                        mission.resolve_duplicate_section_section_first,
                        section = "[Waypoints]"
                    )
                } else {
                    tr!(
                        settings.resolve_duplicate_spatial_field_section_key,
                        section = "[Waypoints]",
                        key = key
                    )
                }
            );
        }
        Ok(())
    };
    check(&load_for_preview(raw.bytes.to_vec())?.ini)?;
    // The menu uses the physical INI. Scenario loading removes Digest, which
    // can change the result of the native search among duplicate sections.
    let mut output = IniFile::from_bytes(&saved)?;
    check(&output)?;
    output.remove_digest_for_checked_load();
    check(&output)?;
    Ok(saved)
}

/// A resource-free save cannot render a new thumbnail. Refresh a retained
/// Header after edits invalidate the pack, leaving custom artwork intact.
pub fn save_without_render(bytes: &[u8]) -> Result<Vec<u8>> {
    let raw = RawIni::parse(Arc::from(bytes))?;
    if raw.entries("Header").next().is_some() && raw.entries("PreviewPack").next().is_none() {
        let header = map_header(&raw)?;
        return finish(&raw, &patch(&raw, header.as_ref(), false)?);
    }
    finish(&raw, bytes)
}

pub fn embed(bytes: &[u8], width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    let raw = RawIni::parse(Arc::from(bytes))?;
    let header = map_header(&raw)?;
    embed_raw(&raw, width, height, rgba, header.as_ref())
}

pub fn embed_rendered(
    bytes: &[u8],
    width: u32,
    height: u32,
    rgba: &[u8],
    header: Option<&PreviewSourceBounds>,
) -> Result<Vec<u8>> {
    let raw = RawIni::parse(Arc::from(bytes))?;
    embed_raw(&raw, width, height, rgba, header)
}

fn embed_raw(
    raw: &RawIni,
    width: u32,
    height: u32,
    rgba: &[u8],
    header: Option<&PreviewSourceBounds>,
) -> Result<Vec<u8>> {
    ensure!(
        width > 0
            && height > 0
            && width <= 2048
            && height <= 2048
            && rgba.len() == (width * height * 4) as usize,
        tr!(document.invalid_map_preview_dimensions_pixel_count)
    );
    let mut out = patch(raw, header, true)?;
    let nl = &raw.newline;
    if !out.ends_with(b"\n") {
        out.extend_from_slice(nl)
    }
    out.extend_from_slice(b"[Preview]");
    out.extend_from_slice(nl);
    out.extend_from_slice(format!("Size=0,0,{width},{height}").as_bytes());
    out.extend_from_slice(nl);
    out.extend_from_slice(b"[PreviewPack]");
    out.extend_from_slice(nl);
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| p[..3].iter().copied())
        .collect();
    out.extend_from_slice(&pack_lines(
        &vera20k_core::util::lzo::compress_chunks(&rgb, 8192),
        nl,
    ));
    finish(raw, &out)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        document::{Baseline, MapDocument},
        new_map::NewMapOptions,
    };
    use vera20k_core::map::{
        map_file::load_from_bytes, scenario_menu::preview_source_bounds_from_verified_source,
    };

    #[test]
    fn moved_starts_refresh_header_preserving_coop_and_map_bytes() {
        let mut bytes = NewMapOptions {
            players: 10,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        bytes.extend_from_slice(b"\r\n[Header]\r\nStartX=9\r\nStartY=9\r\nWidth=8\r\nHeight=7\r\nNumberStartingPoints=11\r\nNumCoopHumanStartSpots=3\r\n  Waypoint1 = 111,222 ; keep\r\nWaypoint1=0,0\r\nWaypoint11=1,2\r\nWaypointLabel=\xd6\xd0\r\n");
        let map = load_from_bytes(bytes.clone()).unwrap();
        let mut doc = MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap());
        doc.waypoint(0, [61, 70]).unwrap();
        doc.waypoint(9, [65, 60]).unwrap();
        doc.commit("move starts");
        let snapshot = doc.snapshot().bytes().unwrap();
        let rgba = [5, 6, 7, 255];
        let published = embed(&snapshot, 1, 1, &rgba).unwrap();
        assert_eq!(doc.snapshot().bytes().unwrap(), snapshot);
        assert_eq!(embed(&published, 1, 1, &rgba).unwrap(), published);
        assert_eq!(crate::digest::embed(&published).unwrap(), published);
        for saved in [published, save_without_render(&snapshot).unwrap()] {
            let raw = RawIni::parse(saved.clone().into()).unwrap();
            assert_eq!(
                raw.entries("Header")
                    .filter(|(_, l)| l.key.as_deref() == Some("Waypoint1"))
                    .count(),
                1
            );
            for bytes in [
                b"  Waypoint1 = 251,66 ; keep\r\n".as_slice(),
                b"WaypointLabel=\xd6\xd0\r\n",
                b"NumCoopHumanStartSpots=3\r\n",
            ] {
                assert!(saved.windows(bytes.len()).any(|row| row == bytes));
            }
            let map = load_from_bytes(saved).unwrap();
            assert!(!map.ini.section_or_empty("Header").is_present("Waypoint11"));
            let frame = preview_source_bounds_from_verified_source(&map.ini).unwrap();
            assert_eq!(
                (frame.origin_x, frame.origin_y, frame.width, frame.height),
                (218, 45, 75, 70)
            );
            assert_eq!(frame.start_points.len(), 10);
            assert_eq!(frame.start_points[0], PreviewStartPoint { x: 251, y: 66 });
            assert_eq!(frame.start_points[9], PreviewStartPoint { x: 258, y: 63 });
        }
    }

    #[test]
    fn gaps_never_renumber_starts_and_empty_slots_clear_old_markers() {
        let mut bytes = NewMapOptions {
            players: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        bytes.extend_from_slice(
            b"\r\n[Header]\r\nNumberStartingPoints=4\r\nWaypoint1=1,1\r\nWaypoint4=2,2\r\n",
        );
        let map = load_from_bytes(bytes.clone()).unwrap();
        let mut doc = MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap());
        for slot in [1, 0] {
            let id = doc
                .record_iter()
                .find(|(_, r)| r.section == "Waypoints" && r.key == slot.to_string())
                .unwrap()
                .0;
            doc.set(crate::document::Target::Record(id), None).unwrap();
            doc.commit("remove start");
            let saved = embed(&doc.snapshot().bytes().unwrap(), 1, 1, &[0; 4]).unwrap();
            let map = load_from_bytes(saved).unwrap();
            let header = map.ini.section_or_empty("Header");
            assert_eq!(header.read_int("NumberStartingPoints", -1), slot);
            assert_eq!(header.is_present("Waypoint1"), slot == 1);
            assert!(!header.is_present("Waypoint4"));
            assert!(map.waypoints.contains_key(&3));
        }
    }

    #[test]
    fn mission_waypoints_do_not_replace_authored_header() {
        for flag in ["MultiplayerOnly=no", "Player=Americans"] {
            let mut text = String::from_utf8(NewMapOptions::default().bytes().unwrap())
                .unwrap()
                .replace("MultiplayerOnly=yes", flag);
            text.push_str("\r\n[Header]\r\nWaypoint1=3,4\r\n");
            let saved = embed(text.as_bytes(), 1, 1, &[0; 4]).unwrap();
            assert!(saved.starts_with(text.as_bytes()), "{flag}");
        }
    }

    #[test]
    fn conflicting_waypoint_sections_cannot_silently_change_a_published_start() {
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(false);
        let mut bytes = NewMapOptions::default().bytes().unwrap();
        let copy = bytes[bytes.windows(11).position(|s| s == b"[Waypoints]").unwrap()..].to_vec();
        bytes.extend_from_slice(&copy);
        bytes.extend_from_slice(b"[Extra0]\r\nA=B\r\n[Extra1]\r\nA=B\r\n[Extra2]\r\nA=B\r\n");
        let saved = embed(&bytes, 1, 1, &[0; 4]).unwrap();
        assert!(saved.starts_with(&bytes));
        let map = load_from_bytes(bytes.clone()).unwrap();
        let mut doc =
            MapDocument::new(Baseline::parse_with_ares(bytes.into(), &map, false).unwrap());
        doc.waypoint(0, [62, 70]).unwrap();
        doc.commit("move start");
        let snapshot = doc.snapshot().bytes().unwrap();
        let err = embed(&snapshot, 1, 1, &[0; 4]).unwrap_err();
        assert!(err.to_string().contains("[Waypoints]"));
        assert_eq!(snapshot, doc.snapshot().bytes().unwrap());
    }

    #[test]
    fn duplicate_start_keys_preserve_matching_rows_and_reject_ignored_edits() {
        let mut bytes = NewMapOptions::default().bytes().unwrap();
        bytes.truncate(bytes.windows(11).position(|s| s == b"[Waypoints]").unwrap());
        bytes.extend_from_slice(b"[Waypoints]\r\n0=70061\r\n0=70061\r\n0=70061\r\n");
        for ares in [false, true] {
            let _dialect = vera20k_core::rules::ares_switch::read_ares_way(ares);
            assert!(embed(&bytes, 1, 1, &[0; 4]).unwrap().starts_with(&bytes));
            let map = load_from_bytes(bytes.clone()).unwrap();
            let mut doc = MapDocument::new(
                Baseline::parse_with_ares(bytes.clone().into(), &map, ares).unwrap(),
            );
            doc.waypoint(0, [62, 70]).unwrap();
            doc.commit("move start");
            let snapshot = doc.snapshot().bytes().unwrap();
            for result in [
                embed(&snapshot, 1, 1, &[0; 4]),
                save_without_render(&snapshot),
            ] {
                if ares {
                    assert_eq!(
                        load_from_bytes(result.unwrap()).unwrap().waypoints[&0].rx,
                        62
                    );
                } else {
                    assert!(result.unwrap_err().to_string().contains("[Waypoints]"));
                }
            }
        }
    }

    #[test]
    fn duplicate_sections_must_also_match_after_scenario_digest_removal() {
        use vera20k_core::rules::ini_parser::IniFile;
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(false);
        let mut bytes = NewMapOptions::default().bytes().unwrap();
        bytes.truncate(bytes.windows(11).position(|s| s == b"[Waypoints]").unwrap());
        bytes.extend_from_slice(b"[Waypoints]\r\n0=70062\r\n[Waypoints]\r\n0=70061\r\n");
        // With this section count only the scenario reader selects the old start.
        for n in 0..15 {
            bytes.extend_from_slice(format!("[Extra{n}]\r\nA=B\r\n").as_bytes());
        }
        let saved = crate::digest::embed(&bytes).unwrap();
        let menu = IniFile::from_bytes(&saved).unwrap();
        assert_eq!(menu.section_or_empty("Waypoints").read_int("0", 0), 70062);
        assert_eq!(load_from_bytes(bytes.clone()).unwrap().waypoints[&0].rx, 62);
        assert_eq!(load_from_bytes(saved).unwrap().waypoints[&0].rx, 61);
        assert!(
            save_without_render(&bytes)
                .unwrap_err()
                .to_string()
                .contains("[Waypoints]")
        );
    }

    #[test]
    fn invalid_start_does_not_place_a_marker_outside_the_preview() {
        let mut text = String::from_utf8(NewMapOptions::default().bytes().unwrap()).unwrap();
        text.truncate(text.find("[Waypoints]").unwrap());
        text.push_str("[Waypoints]\r\n0=70061\r\n1=-1\r\n2=60065\r\n");
        let saved = embed(text.as_bytes(), 1, 1, &[0; 4]).unwrap();
        let map = load_from_bytes(saved).unwrap();
        let frame = preview_source_bounds_from_verified_source(&map.ini).unwrap();
        assert_eq!(frame.start_points, [PreviewStartPoint { x: 251, y: 66 }]);
    }

    #[test]
    fn repeated_headers_keep_all_generated_values_together() {
        let mut bytes = NewMapOptions::default().bytes().unwrap();
        bytes.extend_from_slice(b"[Header]\r\nWaypoint1=1,2\r\nWaypoint0=custom\r\n[Header]\r\nWidth=5\r\nWaypoint01=custom\r\n");
        let saved = embed(&bytes, 1, 1, &[0; 4]).unwrap();
        let map = load_from_bytes(saved.clone()).unwrap();
        let frame = preview_source_bounds_from_verified_source(&map.ini).unwrap();
        assert_eq!(frame.start_points.len(), 2);
        assert_eq!(saved.windows(7).filter(|s| *s == b"=custom").count(), 2);
    }

    #[test]
    fn saved_preview_keeps_name_visible_to_retail_map_scan() {
        let source = crate::new_map::NewMapOptions {
            title: "Named battlefield".into(),
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let bytes = embed(&source, 1, 1, &[1, 2, 3, 255]).unwrap();
        // ReadMPFileHeader (0x006994F0) returns before reading Basic/Name
        // unless its backwards scan finds the literal [Digest] marker.
        assert!(bytes.windows(8).any(|w| w == b"[Digest]"));
        let ini = vera20k_core::rules::ini_parser::IniFile::from_bytes(&bytes).unwrap();
        assert_eq!(
            ini.section_or_empty("Basic").read_name("Name", 64),
            Some("Named battlefield")
        );
    }

    #[test]
    fn preview_roundtrip_replaces_old_preview_and_retains_opaque_map_bytes() {
        let source=b"[Unknown]\r\nopaque=\xd6\xd0; comment\r\n[Preview]\r\nSize=0,0,9,9\r\n[PreviewPack]\r\n1=old\r\n[Digest]\r\n1=obsolete\r\n";
        let rgba = [1, 2, 3, 255, 4, 5, 6, 255];
        let bytes = embed(source, 2, 1, &rgba).unwrap();
        assert!(bytes.starts_with(b"[Unknown]\r\nopaque=\xd6\xd0; comment\r\n"));
        let ini = vera20k_core::rules::ini_parser::IniFile::from_bytes(&bytes).unwrap();
        let decoded = vera20k_core::map::preview::decode_preview_image_from_ini(&ini)
            .unwrap()
            .unwrap();
        assert_eq!(decoded.rgba, rgba);
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert!(ini.section("Digest").is_some());
        assert!(!bytes.windows(8).any(|w| w == b"obsolete"));
        assert!(embed(source, 0, 1, &[]).is_err());
    }
}
