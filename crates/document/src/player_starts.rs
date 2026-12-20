//! Player start classification shared by navigation, publication and playtesting.
use crate::{
    document::{Cell, MapDocument, Target},
    new_map::MAX_PLAYERS,
};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use std::collections::BTreeSet;
use vera20k_core::map::playfield::PlayfieldBounds;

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
        .filter(|n| (9..=MAX_PLAYERS).contains(n))
        .filter(|&n| (0..n).all(|slot| starts.contains(&slot)))
        .unwrap_or(8);
    starts.into_iter().filter(|&n| n < limit).collect()
}

/// Keep all eligible slots, including those that only become starts when a
/// placement completes the declared range. Previews can reuse this snapshot.
#[derive(Default)]
pub struct PlayerSlots {
    declared: Option<u8>,
    occupied: Vec<u8>,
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
            .filter_map(|(_, r)| {
                if r.section != "Waypoints" {
                    return None;
                }
                let slot = Self::slot(&r.key)?;
                r.cell()
                    .is_some_and(|at| at != [0, 0] && doc.terrain(at).is_some())
                    .then_some(slot)
            })
            .collect();
        Self { declared, occupied }
    }

    pub fn slot(key: &str) -> Option<u8> {
        let n = key.parse::<u8>().ok()?;
        (n < MAX_PLAYERS && key == n.to_string()).then_some(n)
    }

    pub fn including(&self, incoming: impl IntoIterator<Item = u8>) -> Vec<u8> {
        indices(self.declared, self.occupied.iter().copied().chain(incoming))
    }
}

pub fn from_document(doc: &MapDocument) -> Vec<u8> {
    PlayerSlots::read(doc).including([])
}

/// Keep existing positions, fill missing slots and remove only excess starts.
/// The caller owns the history transaction; failed changes leave it intact.
pub fn set_count(doc: &mut MapDocument, count: u8) -> Result<()> {
    ensure!(
        (2..=MAX_PLAYERS).contains(&count),
        tr!(
            map.number_starting_positions_between_2_max,
            max = MAX_PLAYERS
        )
    );
    doc.atomic(|doc| {
        let old = from_document(doc);
        let records = doc.records();
        let mut positions = Vec::new();
        let mut missing = Vec::new();
        for slot in 0..count {
            let position = records
                .values()
                .find(|r| r.section == "Waypoints" && r.key == slot.to_string())
                .and_then(|r| r.cell())
                .filter(|&at| at != [0, 0] && doc.terrain(at).is_some());
            if let Some(at) = position {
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
            for x in 1..side.min(1000) {
                for y in 1..side {
                    let at = [x, y];
                    if let Some(terrain) = doc.terrain(at)
                        && bounds.contains_geometry_packed(i32::from(x), i32::from(y))
                        && bounds.contains_height_aware_packed(
                            i32::from(x),
                            i32::from(y),
                            terrain.level as i8,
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
        for (&id, record) in &records {
            if record.section == "Waypoints"
                && record
                    .key
                    .parse::<u8>()
                    .ok()
                    .is_some_and(|n| n >= count && old.contains(&n))
            {
                doc.set(Target::Record(id), None)?;
            }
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
        set_count(&mut doc, 2).unwrap();
        doc.commit("2 starts");
        let reduced = doc.snapshot().bytes().unwrap();
        let map = vera20k_core::map::map_file::load_from_bytes(reduced.clone()).unwrap();
        assert_eq!(
            map.waypoints.keys().copied().collect::<BTreeSet<_>>(),
            BTreeSet::from([0, 1, 50])
        );
        assert_eq!(
            vera20k_core::map::waypoints::skirmish_player_capacity(&map.ini),
            2
        );
        assert_eq!(doc.ini_text("RandomMap", "NumPlayers"), "2");
        assert!(doc.undo());
        assert_eq!(doc.snapshot().bytes().unwrap(), expanded);
        assert!(doc.redo());
        assert_eq!(doc.snapshot().bytes().unwrap(), reduced);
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
