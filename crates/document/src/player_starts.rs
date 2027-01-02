//! Player start classification shared by navigation, publication and playtesting.
use crate::{
    document::{Cell, MapDocument, Target},
    new_map::MAX_PLAYERS,
};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use std::collections::{BTreeMap, BTreeSet};
use vera20k_core::map::playfield::PlayfieldBounds;

const CLASSIC_STARTS: u8 = 8;

/// TeamType House selector for a VERA player start (A through DP).
pub fn house_token(slot: u32) -> Option<String> {
    (slot < u32::from(MAX_PLAYERS))
        .then(|| {
            vera20k_core::rules::native_processing::house_type_player_at_text(4475 + slot as i32)
        })
        .flatten()
}

/// Case-sensitive selector reader matching VERA's TeamType House syntax.
pub fn house_slot(value: &str) -> Option<u8> {
    let letters = value.strip_prefix("<Player @ ")?.strip_suffix('>')?;
    let slot = match letters.as_bytes() {
        [letter @ b'A'..=b'Z'] => letter - b'A',
        [first @ b'A'..=b'D', letter @ b'A'..=b'Z'] => 26 + (first - b'A') * 26 + (letter - b'A'),
        _ => return None,
    };
    (slot < MAX_PLAYERS).then_some(slot)
}

/// Match the engine's explicit, complete MaxPlayers declaration. Ordinary
/// mission waypoints above seven never become starts just by being contiguous.
pub fn indices(declared: Option<u8>, starts: impl IntoIterator<Item = u8>) -> Vec<u8> {
    let starts: BTreeSet<_> = starts.into_iter().filter(|&n| n < MAX_PLAYERS).collect();
    let limit = declared
        .filter(|n| (CLASSIC_STARTS + 1..=MAX_PLAYERS).contains(n))
        .filter(|&n| (0..n).all(|slot| starts.contains(&slot)))
        .unwrap_or(CLASSIC_STARTS);
    starts.into_iter().filter(|&n| n < limit).collect()
}

/// Keep all eligible slots, including those that only become starts when a
/// placement completes the declared range. Previews can reuse this snapshot.
#[derive(Default)]
pub struct PlayerSlots {
    declared: Option<u8>,
    occupied: BTreeMap<u8, (u64, Cell)>,
}

impl PlayerSlots {
    pub fn read(doc: &MapDocument) -> Self {
        let maximum = doc.ini_text("Basic", "MaxPlayers");
        let ini = vera20k_core::rules::ini_parser::IniFile::from_str(&format!(
            "[Basic]\nMaxPlayers={maximum}\n"
        ));
        let declared = ini
            .section_or_empty("Basic")
            .read_int("MaxPlayers", 0)
            .try_into()
            .ok();
        let occupied = doc
            .record_iter()
            .filter_map(|(id, r)| {
                if r.section != "Waypoints" {
                    return None;
                }
                let slot = Self::slot(&r.key)?;
                // A valid cell can use the map's default terrain without a Pack5 entry.
                let at = r.cell()?;
                (at != [0, 0] && doc.contains_cell(at)).then_some((slot, (id, at)))
            })
            .collect();
        Self { declared, occupied }
    }

    pub fn slot(key: &str) -> Option<u8> {
        let n = key.parse::<u8>().ok()?;
        (n < MAX_PLAYERS && key == n.to_string()).then_some(n)
    }

    pub fn including(&self, incoming: impl IntoIterator<Item = u8>) -> Vec<u8> {
        indices(self.declared, self.occupied.keys().copied().chain(incoming))
    }

    fn configured_count(&self) -> u8 {
        self.declared
            .filter(|n| (2..=MAX_PLAYERS).contains(n))
            .unwrap_or_else(|| self.including([]).len().max(2) as u8)
    }
}

pub fn from_document(doc: &MapDocument) -> Vec<u8> {
    PlayerSlots::read(doc).including([])
}

/// Map settings use the declared count even when the engine still recognizes
/// additional classic start waypoints. Fall back to the starts on legacy maps.
pub fn configured_count(doc: &MapDocument) -> u8 {
    PlayerSlots::read(doc).configured_count()
}

/// Reducing the count only changes map metadata, even on maps with gaps.
/// The caller owns the history transaction; failed changes leave it intact.
pub fn set_count(doc: &mut MapDocument, count: u8) -> Result<()> {
    ensure!(
        (2..=MAX_PLAYERS).contains(&count),
        tr!(
            map.number_starting_positions_between_2_max,
            max = MAX_PLAYERS
        )
    );
    let slots = PlayerSlots::read(doc);
    doc.atomic(|doc| {
        if count > slots.configured_count() {
            fill_missing_starts(doc, &slots, count)?;
        }
        doc.set_ini("Basic", "MaxPlayers", Some(count.to_string().into_bytes()))?;
        if !doc.ini_text("RandomMap", "NumPlayers").is_empty() {
            doc.set_ini(
                "RandomMap",
                "NumPlayers",
                Some(count.to_string().into_bytes()),
            )?;
        }
        Ok(())
    })
}

fn fill_missing_starts(doc: &mut MapDocument, slots: &PlayerSlots, count: u8) -> Result<()> {
    // For sparse starts, only reuse higher numbers to fill gaps in 0..count.
    let mut surplus = (count..CLASSIC_STARTS).filter_map(|slot| slots.occupied.get(&slot).copied());
    let mut positions = Vec::new();
    let mut missing = Vec::new();
    for slot in 0..count {
        if let Some(&(_, at)) = slots.occupied.get(&slot) {
            positions.push(at);
        } else if let Some((id, at)) = surplus.next() {
            // Close gaps in the required 0..count sequence before placing new starts.
            // A zero or invalid placeholder may still own the destination key.
            let key = slot.to_string();
            let placeholder = doc
                .record_iter()
                .find(|(_, r)| r.section == "Waypoints" && r.key == key)
                .map(|(id, _)| id);
            if let Some(placeholder) = placeholder {
                doc.set(Target::Record(placeholder), None)?;
            }
            doc.renumber_waypoint(id, u32::from(slot))?;
            positions.push(at);
        } else {
            missing.push(slot);
        }
    }
    if !missing.is_empty() {
        let header = &doc.base.header;
        let bounds = PlayfieldBounds::from_map_header(header);
        let side = header.cell_grid().side();
        let mut candidates = Vec::new();
        for x in 1..side {
            for y in 1..side {
                let at = [x, y];
                if doc.contains_cell(at)
                    && bounds.contains_geometry_packed(i32::from(x), i32::from(y))
                    && bounds.contains_height_aware_packed(
                        i32::from(x),
                        i32::from(y),
                        doc.terrain(at)
                            .map_or(header.level as i8, |t| t.level as i8),
                        0,
                    )
                    && !positions.contains(&at)
                {
                    candidates.push(at);
                }
            }
        }
        for slot in missing {
            let at = candidates
                .iter()
                .copied()
                .max_by_key(|&at| {
                    positions
                        .iter()
                        .map(|&other| distance(at, other))
                        .min()
                        .unwrap_or(0)
                })
                .context(tr!(map.insufficient_spawn_points))?;
            doc.waypoint(u32::from(slot), at)?;
            positions.push(at);
            candidates.retain(|&candidate| candidate != at);
        }
    }
    Ok(())
}

fn distance(a: Cell, b: Cell) -> i64 {
    let dx = i64::from(a[0]) - i64::from(b[0]);
    let dy = i64::from(a[1]) - i64::from(b[1]);
    4 * (dx - dy).pow(2) + (dx + dy).pow(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{document::Baseline, new_map::NewMapOptions};
    use std::sync::Arc;

    fn document(players: u8) -> MapDocument {
        let bytes = NewMapOptions {
            width: 20,
            height: 20,
            level: 14,
            players,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        reopen(bytes)
    }

    fn reopen(bytes: Vec<u8>) -> MapDocument {
        let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
        MapDocument::new(Baseline::parse(Arc::from(bytes), &map).unwrap())
    }

    #[test]
    fn house_selectors_match_vera_and_reject_noncanonical_tokens() {
        for slot in 0..u32::from(MAX_PLAYERS) {
            let text = house_token(slot).unwrap();
            assert_eq!(house_slot(&text), Some(slot as u8));
        }
        for (slot, text) in [
            (0, "<Player @ A>"),
            (7, "<Player @ H>"),
            (8, "<Player @ I>"),
            (25, "<Player @ Z>"),
            (26, "<Player @ AA>"),
            (29, "<Player @ AD>"),
            (119, "<Player @ DP>"),
        ] {
            assert_eq!(house_token(slot).as_deref(), Some(text));
        }
        for slot in [120, u32::MAX] {
            assert!(house_token(slot).is_none());
        }
        for text in [
            "<Player @ DQ>",
            "<Player @ EA>",
            "<Player @ a>",
            "<player @ A>",
            "<Player @ AAA>",
            "<Player @ A>extra",
            "<Player @ >",
        ] {
            assert!(house_slot(text).is_none(), "{text}");
        }
    }

    #[test]
    fn declarations_distinguish_mission_waypoints_from_starts() {
        assert_eq!(indices(Some(2), [0, 1, 2, 7, 8, 29, 30]), vec![0, 1, 2, 7]);
        assert_eq!(indices(Some(30), [0, 29, 30]), vec![0]);
        assert_eq!(indices(None, [0, 2, 7, 8, 29]), vec![0, 2, 7]);
        assert_eq!(indices(None, 0..30), (0..8).collect::<Vec<_>>());
        assert_eq!(indices(Some(30), 0..30), (0..30).collect::<Vec<_>>());
    }

    #[test]
    fn changing_count_preserves_positions_and_mission_waypoints_and_roundtrips_history() {
        let mut doc = document(2);
        doc.waypoint(50, [20, 20]).unwrap();
        doc.set_ini("RandomMap", "NumPlayers", Some(b"2".to_vec()))
            .unwrap();
        doc.commit("mission waypoint");
        let before = doc.snapshot().bytes().unwrap();
        let original = doc.records();
        set_count(&mut doc, 30).unwrap();
        doc.commit("30 starts");
        assert_eq!(from_document(&doc), (0..30).collect::<Vec<_>>());
        let map =
            vera20k_core::map::map_file::load_from_bytes(doc.snapshot().bytes().unwrap()).unwrap();
        assert_eq!(
            vera20k_core::map::waypoints::skirmish_player_capacity(&map.ini),
            30
        );
        assert_eq!(map.waypoints.len(), 31);
        let bounds = PlayfieldBounds::from_map_header(&map.header);
        let mut positions = BTreeSet::new();
        for n in 0..30 {
            let w = map.waypoints[&n];
            assert!(positions.insert([w.rx, w.ry]));
            assert!(bounds.contains_height_aware_packed(i32::from(w.rx), i32::from(w.ry), 14, 0));
        }
        for r in original.values() {
            assert!(doc.records().values().any(|now| now == r));
        }
        let expanded = doc.snapshot().bytes().unwrap();
        assert!(doc.undo());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        assert!(doc.redo());
        assert_eq!(doc.snapshot().bytes().unwrap(), expanded);
        let all_waypoints = doc.records();
        set_count(&mut doc, 2).unwrap();
        doc.commit("2 players");
        let reduced = doc.snapshot().bytes().unwrap();
        let map = vera20k_core::map::map_file::load_from_bytes(reduced.clone()).unwrap();
        assert_eq!(configured_count(&doc), 2);
        assert_eq!(
            map.ini.section_or_empty("Basic").read_int("MaxPlayers", 0),
            2
        );
        assert_eq!(
            map.ini
                .section_or_empty("RandomMap")
                .read_int("NumPlayers", 0),
            2
        );
        assert_eq!(from_document(&doc), (0..8).collect::<Vec<_>>());
        assert_eq!(doc.records(), all_waypoints);
        assert_eq!(map.waypoints.len(), all_waypoints.len());
        for old in all_waypoints.values() {
            let number = old.key.parse::<u32>().unwrap();
            let w = map.waypoints[&number];
            assert_eq!(Some([w.rx, w.ry]), old.cell());
        }
        assert_eq!(
            vera20k_core::map::waypoints::skirmish_player_capacity(&map.ini),
            8
        );
        assert!(doc.undo());
        assert_eq!(configured_count(&doc), 30);
        assert_eq!(doc.snapshot().bytes().unwrap(), expanded);
        assert!(doc.redo());
        assert_eq!(configured_count(&doc), 2);
        assert_eq!(doc.snapshot().bytes().unwrap(), reduced);
    }

    #[test]
    fn reducing_and_restoring_players_only_changes_the_declared_count() {
        let mut doc = document(10);
        doc.waypoint(120, [22, 21]).unwrap();
        let before = doc.records();
        for (count, starts) in [(6, 8), (8, 8), (9, 9), (10, 10)] {
            set_count(&mut doc, count).unwrap();
            assert_eq!(doc.records(), before);
            let saved = reopen(doc.snapshot().bytes().unwrap());
            assert_eq!(configured_count(&saved), count);
            assert_eq!(from_document(&saved), (0..starts).collect::<Vec<_>>());
        }
    }

    #[test]
    fn changing_count_keeps_waypoints_on_implicit_terrain() {
        let original = document(2);
        let pack = vera20k_core::util::lzo::compress_chunks(&[0; 4], 8192);
        let packs = BTreeMap::from([(
            "IsoMapPack5".into(),
            crate::raw_ini::pack_lines(&pack, b"\r\n"),
        )]);
        let mut doc = reopen(original.base.raw.patch(
            &Default::default(),
            &packs,
            &Default::default(),
            true,
        ));
        doc.waypoint(0, [20, 24]).unwrap();
        doc.waypoint(1, [24, 22]).unwrap();
        doc.waypoint(50, [23, 23]).unwrap();
        doc.commit("move waypoints");
        let before = doc.records();
        assert!(doc.terrain([20, 24]).is_none());
        assert_eq!(from_document(&doc), [0, 1]);
        set_count(&mut doc, 4).unwrap();
        assert_eq!(from_document(&doc), [0, 1, 2, 3]);
        for (&id, record) in &before {
            assert_eq!(doc.record(id), Some(record));
        }
        let mut saved = reopen(doc.snapshot().bytes().unwrap());
        let bounds = PlayfieldBounds::from_map_header(&saved.base.header);
        for (_, record) in saved
            .record_iter()
            .filter(|(_, r)| matches!(r.key.as_str(), "2" | "3"))
        {
            let [x, y] = record.cell().unwrap();
            assert!(bounds.contains_height_aware_packed(x.into(), y.into(), 14, 0));
        }
        let expanded = saved.records();
        set_count(&mut saved, 2).unwrap();
        assert_eq!(configured_count(&saved), 2);
        assert_eq!(from_document(&saved), [0, 1, 2, 3]);
        assert_eq!(saved.records(), expanded);
    }

    #[test]
    fn sparse_start_numbers_reuse_positions_before_generating_new_ones() {
        let mut doc = document(2);
        let id = |key: &str| doc.record_iter().find(|(_, r)| r.key == key).unwrap().0;
        let (first, second) = (id("0"), id("1"));
        doc.renumber_waypoint(first, 7).unwrap();
        doc.renumber_waypoint(second, 4).unwrap();
        doc.waypoint(6, [23, 23]).unwrap();
        doc.waypoint(50, [24, 24]).unwrap();
        doc.set_ini("Basic", "MaxPlayers", None).unwrap();
        doc.commit("sparse starts");
        assert_eq!(configured_count(&doc), 3);
        let before = doc.snapshot().bytes().unwrap();
        let records = doc.records();
        set_count(&mut doc, 4).unwrap();
        doc.commit("four players");
        assert_eq!(from_document(&doc), [0, 1, 2, 3]);
        for (&id, record) in &records {
            assert_eq!(doc.record(id).unwrap().cell(), record.cell());
        }
        let saved = reopen(doc.snapshot().bytes().unwrap());
        assert_eq!(from_document(&saved), [0, 1, 2, 3]);
        assert!(doc.undo());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        set_count(&mut doc, 2).unwrap();
        assert_eq!(configured_count(&doc), 2);
        assert_eq!(from_document(&doc), [4, 6, 7]);
        assert_eq!(doc.records(), records);
    }

    #[test]
    fn filling_a_zero_placeholder_only_consumes_the_numbered_start() {
        let mut bytes = document(2).snapshot().bytes().unwrap();
        bytes.extend_from_slice(b"2=0\r\n7=23023\r\n07=24024\r\n");
        let mut doc = reopen(bytes);
        set_count(&mut doc, 3).unwrap();
        let saved = reopen(doc.snapshot().bytes().unwrap());
        assert_eq!(from_document(&saved), [0, 1, 2]);
        assert_eq!(saved.ini_text("Waypoints", "2"), "23023");
        assert_eq!(saved.ini_text("Waypoints", "7"), "");
        assert_eq!(saved.ini_text("Waypoints", "07"), "24024");
    }

    #[test]
    fn failed_count_changes_preserve_pending_edits() {
        let mut doc = crate::test_support::document();
        doc.set_ini("Basic", "Name", Some(b"pending".to_vec()))
            .unwrap();
        let before = doc.snapshot().bytes().unwrap();
        for count in [0, 1, 30, MAX_PLAYERS + 1] {
            assert!(set_count(&mut doc, count).is_err());
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
        }
    }
}
