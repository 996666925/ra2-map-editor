//! Authoring state and sparse, reversible transactions. No simulation state is serialized.
use crate::mission::schema::MAX_WAYPOINT_INDEX;
use crate::raw_ini::{PackedCodec, RawIni, lcw_encode, pack_lines};
use anyhow::{Context, Result, bail, ensure};
use ra2_map_i18n::tr;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use vera20k_core::{
    map::map_file::{MapFile, MapHeader},
    util::lzo,
};

pub use vera20k_core::rules::overlay_types::{NO_OVERLAY_ID, OverlayId};
pub type Cell = [u16; 2];
// Published VERA Pack5 IDs: three 64-tile ice families and 48 IceShore tiles.
pub(crate) const VERA_ICE_TILES: std::ops::Range<i32> = 4096..4336;

fn read_vera_ice_flag(value: &str) -> bool {
    vera20k_core::rules::ini_parser::IniFile::from_str(&format!("[Map]\nVeraIce={value}\n"))
        .section_or_empty("Map")
        .read_bool("VeraIce", false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainValue {
    pub tile: i32,
    pub sub: u8,
    pub level: u8,
    pub ice: u8,
}
impl TerrainValue {
    fn bytes(self) -> [u8; 7] {
        let mut out = [0; 7];
        out[..4].copy_from_slice(&self.tile.to_le_bytes());
        out[4] = self.sub;
        out[5] = self.level;
        out[6] = self.ice;
        out
    }
    fn read(data: &[u8]) -> Self {
        Self {
            tile: i32::from_le_bytes(data[..4].try_into().unwrap()),
            sub: data[4],
            level: data[5],
            ice: data[6],
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub section: String,
    pub key: String,
    pub value: Vec<u8>,
    #[serde(default = "default_radix")]
    pub coordinate_radix: u16,
    #[serde(default)]
    pub derelict: bool,
}
fn default_radix() -> u16 {
    1000
}
impl Record {
    /// Patch only the requested CSV columns; opaque/old-encoded tails survive.
    pub fn patched(&self, edits: &[(usize, String)]) -> Result<Self> {
        let mut fields: Vec<Vec<u8>> = self
            .value
            .split(|b| *b == b',')
            .map(<[u8]>::to_vec)
            .collect();
        for (index, value) in edits {
            ensure!(
                *index < fields.len(),
                tr!(document.field_index_missing_record, index = index + 1)
            );
            ensure!(
                !value.is_empty()
                    && value.is_ascii()
                    && !value
                        .bytes()
                        .any(|b| matches!(b, b',' | b';' | b'\r' | b'\n' | 0)),
                tr!(document.enter_nonempty_ascii_value_without_commas)
            );
            fields[*index] = value.as_bytes().to_vec();
        }
        Ok(Self {
            value: fields.join(&b','),
            ..self.clone()
        })
    }
    pub fn fields(&self) -> Vec<String> {
        self.value
            .split(|b| *b == b',')
            .map(|p| String::from_utf8_lossy(p).trim().to_owned())
            .collect()
    }
    pub fn cell(&self) -> Option<Cell> {
        let f = self.fields();
        if self.section == "Terrain" {
            return crate::cell_text::decode(&self.key, self.coordinate_radix);
        }
        if self.section == "Smudge" {
            return Some([f.get(1)?.parse().ok()?, f.get(2)?.parse().ok()?]);
        }
        if self.section == "Waypoints" {
            return crate::cell_text::decode(f.first()?, self.coordinate_radix.max(1000));
        }
        Some([f.get(3)?.parse().ok()?, f.get(4)?.parse().ok()?])
    }
    pub fn type_id(&self) -> String {
        if self.section == "Waypoints" {
            format!("WP {}", self.key)
        } else if matches!(self.section.as_str(), "Terrain" | "Smudge") {
            self.fields().first().cloned().unwrap_or_default()
        } else {
            self.fields().get(1).cloned().unwrap_or_default()
        }
    }
    pub fn moved(&self, cell: Cell) -> Result<Self> {
        let mut record = self.clone();
        if self.section == "Terrain" {
            (record.key, record.coordinate_radix) =
                crate::cell_text::encode(cell, self.coordinate_radix)?;
        } else if self.section == "Waypoints" {
            let (value, radix) = crate::cell_text::encode(cell, 1000)?;
            record.value = value.into_bytes();
            record.coordinate_radix = radix;
        } else {
            let mut fields: Vec<_> = self
                .value
                .split(|b| *b == b',')
                .map(<[u8]>::to_vec)
                .collect();
            let offset = if self.section == "Smudge" { 1 } else { 3 };
            ensure!(
                fields.len() > offset + 1,
                tr!(document.object_record_missing_coordinate_fields)
            );
            fields[offset] = cell[0].to_string().into_bytes();
            fields[offset + 1] = cell[1].to_string().into_bytes();
            record.value = fields.join(&b',');
        }
        Ok(record)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Target {
    Terrain(Cell),
    Overlay(Cell),
    Record(u64),
    IniLine(usize),
    IniNew(String, String),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Value {
    Terrain(TerrainValue),
    Overlay(OverlayId, u8),
    Record(Record),
    Ini(Vec<u8>),
}

pub struct Baseline {
    pub raw: RawIni,
    pub header: MapHeader,
    pub records: BTreeMap<u64, Record>,
    /// Retained with the document, including on UI and save worker threads.
    pub reads_ares: bool,
    terrain: Vec<u8>,
    offsets: BTreeMap<Cell, usize>,
    end: usize,
    overlay: Vec<OverlayId>,
    format: i32,
    format_line: Option<usize>,
    frames: Vec<u8>,
}
// Normalize only the identity plane. In word packs 255 is a real type.
// The independent frame plane always has exactly one byte per cell.
pub(crate) fn overlay_ids(raw: &RawIni, cells: usize, wide: bool) -> Result<Vec<OverlayId>> {
    let bytes = raw.packed_native(
        "OverlayPack",
        cells * if wide { 2 } else { 1 },
        PackedCodec::Lcw,
    )?;
    if wide {
        let (words, tail) = bytes.as_chunks::<2>();
        ensure!(
            tail.is_empty(),
            tr!(document.value_16_bit_id_overlay_pack_truncated)
        );
        Ok(words
            .iter()
            .copied()
            .map(OverlayId::from_le_bytes)
            .collect())
    } else {
        Ok(bytes
            .into_iter()
            .map(|id| {
                if id == u8::MAX {
                    NO_OVERLAY_ID
                } else {
                    id.into()
                }
            })
            .collect())
    }
}

pub(crate) fn overlay_bytes(ids: Vec<OverlayId>, wide: bool) -> Result<Vec<u8>> {
    if wide {
        Ok(ids.into_iter().flat_map(OverlayId::to_le_bytes).collect())
    } else {
        ids.into_iter()
            .map(|id| {
                if id == NO_OVERLAY_ID {
                    return Ok(u8::MAX);
                }
                ensure!(
                    id < 255,
                    tr!(document.overlay_id_requires_new_iniformat_5, id = id)
                );
                Ok(id as u8)
            })
            .collect()
    }
}

impl Baseline {
    fn format_line(&self) -> Result<usize> {
        // Earlier formats encode entity coordinates differently.
        ensure!(
            self.format == 4,
            tr!(document.older_maps_use_different_coordinate_format)
        );
        self.format_line
            .context(tr!(document.upgrading_overlay_format_requires_exactly))
    }

    /// First reserved index. Only modern coordinate formats can use word packs.
    pub fn overlay_type_limit(&self) -> usize {
        if self.format >= 5 || (self.format == 4 && self.format_line.is_some()) {
            usize::from(NO_OVERLAY_ID)
        } else {
            usize::from(u8::MAX)
        }
    }

    pub fn parse(bytes: Arc<[u8]>, map: &MapFile) -> Result<Arc<Self>> {
        Self::parse_with_ares(bytes, map, crate::source::game_reads_ares())
    }
    pub fn parse_with_ares(bytes: Arc<[u8]>, map: &MapFile, reads_ares: bool) -> Result<Arc<Self>> {
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(reads_ares);
        let raw = RawIni::parse(bytes)?;
        if reads_ares {
            // These records have no unambiguous physical edit identity: Ares
            // can synthesize inherited entries or rename iterator keys. The
            // engine may preview them; retain their source for exact export.
            ensure!(
                !raw.lines.iter().any(|line| {
                    let text = raw.bytes[line.bytes.clone()].trim_ascii();
                    line.key.as_deref() == Some("+")
                        || text.first() == Some(&b'[')
                            && text
                                .iter()
                                .position(|byte| *byte == b']')
                                .is_some_and(|close| {
                                    text[close + 1..].trim_ascii_start().starts_with(b":")
                                })
                }),
                tr!(document.maps_ares_inheritance_iteration_keys)
            );
        }
        ensure!(
            raw.lines.iter().any(|line| line.section == "Map"),
            tr!(document.extract_ini_file_before_editing_map)
        );
        let grid = map.header.cell_grid();
        let side = usize::from(grid.side());
        let mut terrain = Vec::new();
        let mut scan_cursor = 0;
        raw.visit_packed_blocks(
            "IsoMapPack5",
            side * side * 11 + 4,
            PackedCodec::Lzo,
            |block| {
                terrain.extend_from_slice(block);
                while scan_cursor + 4 <= terrain.len() {
                    if terrain[scan_cursor..scan_cursor + 4] == [0; 4] {
                        return Ok(false);
                    }
                    if terrain.len() - scan_cursor < 11 {
                        break;
                    }
                    scan_cursor += 11;
                }
                Ok(true)
            },
        )?;
        let mut offsets = BTreeMap::new();
        let mut end = 0;
        while end + 4 <= terrain.len() {
            let x = i16::from_le_bytes(terrain[end..end + 2].try_into().unwrap());
            let y = i16::from_le_bytes(terrain[end + 2..end + 4].try_into().unwrap());
            if x == 0 && y == 0 {
                break;
            }
            ensure!(
                end + 11 <= terrain.len(),
                tr!(document.truncated_pack5_record)
            );
            // Use the core decoder's signed Pack5 lookup, including grid aliases.
            if let Some((x, y)) = grid.canonical_coord(i32::from(x), i32::from(y)) {
                offsets.insert([x, y], end);
            }
            end += 11;
        }
        ensure!(
            end == terrain.len() || end + 4 <= terrain.len(),
            tr!(document.truncated_end_pack5)
        );
        let decode = |name| raw.packed_native(name, side * side, PackedCodec::Lcw);
        let format = map.basic.new_ini_format.unwrap_or(0);
        let format_line = {
            let mut indices = raw.lines.iter().enumerate().filter_map(|(i, line)| {
                (line.section == "Basic" && line.key.as_deref() == Some("NewINIFormat"))
                    .then_some(i)
            });
            indices.next().filter(|_| indices.next().is_none())
        };
        let overlay = overlay_ids(&raw, side * side, format >= 5)
            .context(tr!(document.overlay_pack_cannot_edited))?;
        let frames =
            decode("OverlayDataPack").context(tr!(document.overlay_data_pack_cannot_edited))?;
        let mut records = BTreeMap::new();
        let mut seen = HashSet::new();
        let mut physical: Vec<_> = raw.lines.iter().enumerate().collect();
        if reads_ares {
            physical.reverse();
        }
        for (id, line) in physical {
            if matches!(
                line.section.as_str(),
                "Units"
                    | "Infantry"
                    | "Structures"
                    | "Aircraft"
                    | "Waypoints"
                    | "Terrain"
                    | "Smudge"
            ) && let Some(key) = &line.key
            {
                // Vanilla keeps the first physical key; Ares keeps the last.
                // Other duplicates survive byte-exact and are never edited by key.
                if seen.insert((line.section.clone(), key.clone())) {
                    records.insert(
                        id as u64,
                        Record {
                            derelict: line.section == "Structures"
                                && map
                                    .ini
                                    .section_or_empty("VeraDerelicts")
                                    .read_bool(key, false),
                            section: line.section.clone(),
                            key: key.clone(),
                            value: raw.value(id).to_vec(),
                            coordinate_radix: if map
                                .ini
                                .section_or_empty("Map")
                                .read_int("VeraCellFormat", 0)
                                == 1
                                && crate::cell_text::is_wide(if line.section == "Terrain" {
                                    key
                                } else {
                                    std::str::from_utf8(raw.value(id)).unwrap_or("")
                                })
                                && matches!(line.section.as_str(), "Terrain" | "Waypoints")
                                && (line.section == "Waypoints"
                                    || map.basic.new_ini_format.unwrap_or(0) >= 4)
                            {
                                crate::cell_text::WIDE_RADIX
                            } else if map.basic.new_ini_format.unwrap_or(0) < 4 {
                                128
                            } else {
                                1000
                            },
                        },
                    );
                }
            }
        }
        Ok(Arc::new(Self {
            raw,
            reads_ares,
            header: map.header.clone(),
            records,
            terrain,
            offsets,
            end,
            overlay,
            format,
            format_line,
            frames,
        }))
    }
    fn value(&self, target: &Target) -> Option<Value> {
        match target {
            Target::Terrain(at) => self.offsets.get(at).map(|offset| {
                Value::Terrain(TerrainValue::read(&self.terrain[offset + 4..offset + 11]))
            }),
            Target::Overlay(at) => {
                let index =
                    at[1] as usize * usize::from(self.header.cell_grid().side()) + at[0] as usize;
                Some(Value::Overlay(
                    *self.overlay.get(index).unwrap_or(&NO_OVERLAY_ID),
                    *self.frames.get(index).unwrap_or(&0),
                ))
            }
            Target::Record(id) => self.records.get(id).cloned().map(Value::Record),
            Target::IniLine(line) => self
                .raw
                .lines
                .get(*line)
                .filter(|r| r.key.is_some())
                .map(|_| Value::Ini(self.raw.value(*line).to_vec())),
            Target::IniNew(_, _) => None,
        }
    }
}
#[derive(Clone)]
pub struct Snapshot {
    pub resource_profile: Option<String>,
    pub base: Arc<Baseline>,
    pub changes: BTreeMap<Target, Option<Value>>,
    pub document_id: u64,
    pub state_id: u64,
}
impl Snapshot {
    /// Actual differences between two states of the same immutable baseline.
    /// Includes removals when undo returns a target to its original value.
    pub fn changed_targets_since<'a>(
        &'a self,
        before: &'a Self,
    ) -> Option<impl Iterator<Item = &'a Target>> {
        if !Arc::ptr_eq(&self.base, &before.base) {
            return None;
        }
        Some(
            self.changes
                .keys()
                .chain(
                    before
                        .changes
                        .keys()
                        .filter(|target| !self.changes.contains_key(*target)),
                )
                .filter(|target| self.changes.get(*target) != before.changes.get(*target)),
        )
    }

    /// Resolve a physical or newly authored INI target without parsing map packs.
    pub fn ini_target<'a>(&'a self, target: &'a Target) -> Option<(&'a str, &'a str)> {
        match target {
            Target::IniLine(index) => {
                let line = self.base.raw.lines.get(*index)?;
                Some((&line.section, line.key.as_deref()?))
            }
            Target::IniNew(section, key) => Some((section, key)),
            _ => None,
        }
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(self.base.reads_ares);
        if self.changes.is_empty() {
            return Ok(self.base.raw.bytes.to_vec());
        }
        let base = &self.base;
        let mut records = BTreeMap::new();
        let mut packs = BTreeMap::new();
        let mut append = BTreeMap::<String, Vec<(String, Vec<u8>)>>::new();
        let mut terrain = None;
        let mut additions = Vec::new();
        let mut overlay = None;
        let mut frames = None;
        // Build physical duplicate-key locations once, on demand. Erasing an
        // imported forest must not rescan every INI line for every removed tree.
        let mut physical_keys = None;
        let mut erase_key = |original: &Record, records: &mut BTreeMap<usize, Option<Vec<u8>>>| {
            let keys = physical_keys.get_or_insert_with(|| {
                let mut keys = std::collections::HashMap::<(&str, &str), Vec<usize>>::new();
                for (index, line) in base.raw.lines.iter().enumerate() {
                    if let Some(key) = &line.key {
                        keys.entry((&line.section, key)).or_default().push(index);
                    }
                }
                keys
            });
            for &line in keys
                .get(&(original.section.as_str(), original.key.as_str()))
                .into_iter()
                .flatten()
            {
                records.insert(line, None);
            }
        };
        for (target, value) in &self.changes {
            match target {
                Target::IniLine(line) => {
                    let bytes = match value {
                        Some(Value::Ini(bytes)) => Some(bytes.clone()),
                        None => None,
                        _ => bail!(tr!(document.ini_value_type_mismatch)),
                    };
                    records.insert(*line, bytes);
                }
                Target::IniNew(section, key) => {
                    if let Some(Value::Ini(bytes)) = value {
                        append
                            .entry(section.clone())
                            .or_default()
                            .push((key.clone(), bytes.clone()));
                    }
                }
                Target::Terrain(at) => {
                    let Value::Terrain(value) = value
                        .as_ref()
                        .context(tr!(document.terrain_records_cannot_deleted))?
                    else {
                        bail!(tr!(document.terrain_value_type_mismatch))
                    };
                    let data = terrain.get_or_insert_with(|| base.terrain[..base.end].to_vec());
                    if let Some(offset) = base.offsets.get(at) {
                        data[offset + 4..offset + 11].copy_from_slice(&value.bytes());
                    } else {
                        additions.extend_from_slice(&(at[0] as i16).to_le_bytes());
                        additions.extend_from_slice(&at[1].to_le_bytes());
                        additions.extend_from_slice(&value.bytes());
                    }
                }
                Target::Overlay(at) => {
                    let Some(Value::Overlay(id, frame)) = value else {
                        bail!(tr!(document.overlay_value_type_mismatch))
                    };
                    let data = overlay.get_or_insert_with(|| {
                        let mut v = base.overlay.clone();
                        let side = usize::from(base.header.cell_grid().side());
                        v.resize(side * side, NO_OVERLAY_ID);
                        v
                    });
                    let values = frames.get_or_insert_with(|| {
                        let mut v = base.frames.clone();
                        let side = usize::from(base.header.cell_grid().side());
                        v.resize(side * side, 0);
                        v
                    });
                    let i = at[1] as usize * usize::from(base.header.cell_grid().side())
                        + at[0] as usize;
                    data[i] = *id;
                    values[i] = *frame;
                }
                Target::Record(id) => {
                    if let Some(original) = base.records.get(id) {
                        match value {
                            Some(Value::Record(record)) => {
                                ensure!(
                                    record.section == original.section
                                        && (record.key == original.key
                                            || matches!(
                                                record.section.as_str(),
                                                "Terrain" | "Waypoints"
                                            )),
                                    tr!(document.identity_original_record_cannot_changed)
                                );
                                if record.key == original.key {
                                    records.insert(*id as usize, Some(record.value.clone()));
                                } else {
                                    erase_key(original, &mut records);
                                    append
                                        .entry(record.section.clone())
                                        .or_default()
                                        .push((record.key.clone(), record.value.clone()));
                                }
                            }
                            None => {
                                // Deleting an effective duplicate must remove its shadow
                                // copies too, otherwise native reload resurrects it.
                                erase_key(original, &mut records);
                            }
                            _ => bail!(tr!(document.record_value_type_mismatch)),
                        }
                    } else if let Some(Value::Record(record)) = value {
                        append
                            .entry(record.section.clone())
                            .or_default()
                            .push((record.key.clone(), record.value.clone()));
                    }
                }
            }
        }
        // Derive the format promotion from the current records, just like wide
        // overlays. Undoing every wide edit restores the original physical bytes.
        if self.changes.values().any(|value| {
            matches!(value, Some(Value::Record(r))
            if matches!(r.section.as_str(), "Terrain" | "Waypoints")
                && r.coordinate_radix == crate::cell_text::WIDE_RADIX)
        }) {
            let marker_lines: Vec<_> = base
                .raw
                .entries("Map")
                .filter(|(_, line)| line.key.as_deref() == Some("VeraCellFormat"))
                .map(|(index, _)| index)
                .collect();
            if marker_lines.is_empty() {
                let entries = append.entry("Map".into()).or_default();
                entries.retain(|(key, _)| key != "VeraCellFormat");
                entries.push(("VeraCellFormat".into(), b"1".to_vec()));
            } else {
                for line in marker_lines {
                    records.insert(line, Some(b"1".to_vec()));
                }
            }
        }
        if let Some(mut data) = terrain {
            data.extend_from_slice(&additions);
            data.extend_from_slice(&base.terrain[base.end..]);
            packs.insert(
                "IsoMapPack5".into(),
                pack_lines(&lzo::compress_chunks(&data, 8192), &base.raw.newline),
            );
        }
        if let Some(data) = overlay {
            let promote =
                base.format < 5 && data.iter().any(|&id| (255..NO_OVERLAY_ID).contains(&id));
            if promote {
                // Patch the structure and its pack atomically. Undoing all wide
                // placements restores the original format and physical bytes.
                let line = base.format_line()?;
                records.insert(line, Some(b"5".to_vec()));
            }
            let data = overlay_bytes(data, promote || base.format >= 5)?;
            packs.insert(
                "OverlayPack".into(),
                pack_lines(&lcw_encode(&data), &base.raw.newline),
            );
        }
        if let Some(data) = frames {
            packs.insert(
                "OverlayDataPack".into(),
                pack_lines(&lcw_encode(&data), &base.raw.newline),
            );
        }
        Ok(base.raw.patch(&records, &packs, &append, true))
    }
}
#[derive(Clone)]
struct Change {
    before: Option<Value>,
    after: Option<Value>,
}

/// Keep the original transaction name available to callers. Only editor-owned
/// labels should be translated when the user inspects undo/redo history.
#[derive(Clone)]
pub enum HistoryName {
    Editor(String),
    Verbatim(String),
    Localized {
        raw: &'static str,
        source: &'static str,
    },
}

impl<T: Into<String>> From<T> for HistoryName {
    fn from(value: T) -> Self {
        Self::Editor(value.into())
    }
}

impl HistoryName {
    fn raw(&self) -> &str {
        match self {
            Self::Editor(name) | Self::Verbatim(name) => name,
            Self::Localized { raw, .. } => raw,
        }
    }

    fn display(&self) -> &str {
        match self {
            Self::Editor(name) => ra2_map_i18n::text(name),
            Self::Verbatim(name) => name,
            Self::Localized { source, .. } => ra2_map_i18n::text(source),
        }
    }
}

struct Transaction {
    name: HistoryName,
    changes: BTreeMap<Target, Change>,
    before: u64,
    after: u64,
    cost: usize,
    replacement: Option<(DocumentState, DocumentState)>,
}
#[derive(Clone)]
struct DocumentState {
    base: Arc<Baseline>,
    changes: BTreeMap<Target, Option<Value>>,
    next_record: u64,
}
/// Savepoint within one pending edit; restoring it leaves undo history intact.
pub struct EditCheckpoint {
    document: u64,
    state: u64,
    next_state: u64,
    changes: BTreeMap<Target, Option<Value>>,
    pending: BTreeMap<Target, Change>,
    next_record: u64,
}
pub struct MapDocument {
    pub resource_profile: Option<String>,
    pub id: u64,
    pub state_id: u64,
    pub saved_state: Option<u64>,
    pub base: Arc<Baseline>,
    pub(crate) changes: BTreeMap<Target, Option<Value>>,
    pending: BTreeMap<Target, Change>,
    undo: VecDeque<Transaction>,
    redo: Vec<Transaction>,
    next_state: u64,
    next_record: u64,
    history_bytes: usize,
    edit_revision: u64,
}
static NEXT_DOC: AtomicU64 = AtomicU64::new(1);
/// Parsed on a worker, then published without parsing or recompressing on UI.
pub struct PreparedReplacement {
    identity: (u64, u64, u64),
    baseline: Option<Arc<Baseline>>,
}
impl PreparedReplacement {
    pub fn prepare(snapshot: Snapshot, revision: u64, bytes: Vec<u8>) -> Result<Self> {
        let identity = (snapshot.document_id, snapshot.state_id, revision);
        if snapshot.bytes()? == bytes {
            return Ok(Self {
                identity,
                baseline: None,
            });
        }
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(snapshot.base.reads_ares);
        let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone())?;
        let baseline = Baseline::parse_with_ares(bytes.into(), &map, snapshot.base.reads_ares)?;
        Ok(Self {
            identity,
            baseline: Some(baseline),
        })
    }
}
impl MapDocument {
    /// Structural edits retain the old baseline and history as one undo step.
    /// Parse everything before publishing; callers cannot replace a live brush.
    pub fn replace_bytes(&mut self, bytes: Vec<u8>, name: &str) -> Result<bool> {
        let prepared = PreparedReplacement::prepare(self.snapshot(), self.edit_revision(), bytes)?;
        self.replace_prepared(prepared, name)
    }
    pub fn replace_prepared(&mut self, prepared: PreparedReplacement, name: &str) -> Result<bool> {
        ensure!(
            self.pending.is_empty(),
            tr!(document.finish_cancel_current_edit_first)
        );
        ensure!(
            prepared.identity == (self.id, self.state_id, self.edit_revision()),
            tr!(document.map_changed_prepare_replacement_again)
        );
        let Some(base) = prepared.baseline else {
            return Ok(false);
        };
        let before = DocumentState {
            base: self.base.clone(),
            changes: self.changes.clone(),
            next_record: self.next_record,
        };
        let after = DocumentState {
            next_record: base.raw.lines.len() as u64,
            base,
            changes: BTreeMap::new(),
        };
        let cost = before.base.raw.bytes.len()
            + after.base.raw.bytes.len()
            + before.changes.values().map(value_size).sum::<usize>();
        self.history_bytes -= self.redo.iter().map(|tx| tx.cost).sum::<usize>();
        self.redo.clear();
        self.restore_state(&after);
        self.undo.push_back(Transaction {
            name: name.into(),
            changes: BTreeMap::new(),
            before: self.state_id,
            after: self.next_state,
            cost,
            replacement: Some((before, after)),
        });
        self.history_bytes += cost;
        self.state_id = self.next_state;
        self.next_state += 1;
        self.trim_history();
        Ok(true)
    }
    fn restore_state(&mut self, state: &DocumentState) {
        self.base = state.base.clone();
        self.changes = state.changes.clone();
        self.next_record = state.next_record;
        self.edit_revision = self.edit_revision.wrapping_add(1);
    }
    fn trim_history(&mut self) {
        while self.history_bytes > 64 * 1024 * 1024 && self.undo.len() > 1 {
            self.history_bytes -= self.undo.pop_front().unwrap().cost;
        }
    }
    /// Independent scratch document at the current visible state, without
    /// copying undo history or committing/cancelling the active transaction.
    pub fn fork(&self) -> Self {
        let mut fork = Self::new(self.base.clone());
        fork.resource_profile = self.resource_profile.clone();
        fork.changes = self.changes.clone();
        fork.next_record = self.next_record;
        fork
    }
    /// A command-level savepoint, including an already pending brush transaction.
    pub fn edit_checkpoint(&self) -> EditCheckpoint {
        EditCheckpoint {
            document: self.id,
            state: self.state_id,
            next_state: self.next_state,
            changes: self.changes.clone(),
            pending: self.pending.clone(),
            next_record: self.next_record,
        }
    }
    /// Rebuild a provisional edit from its savepoint, preserving earlier pending edits.
    pub fn restore_edit(&mut self, checkpoint: &EditCheckpoint) -> Result<()> {
        ensure!(
            (self.id, self.state_id, self.next_state)
                == (checkpoint.document, checkpoint.state, checkpoint.next_state),
            tr!(document.edit_checkpoint_no_longer_valid)
        );
        self.changes = checkpoint.changes.clone();
        self.pending = checkpoint.pending.clone();
        self.next_record = checkpoint.next_record;
        self.edit_revision = self.edit_revision.wrapping_add(1);
        Ok(())
    }
    /// A command-level savepoint, including an already pending brush transaction.
    /// This does not commit: callers can include scene-dependent neighbour edits.
    pub fn atomic<T>(&mut self, command: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let saved = (self.changes.clone(), self.pending.clone(), self.next_record);
        match command(self) {
            Ok(value) => Ok(value),
            Err(error) => {
                (self.changes, self.pending, self.next_record) = saved;
                self.edit_revision = self.edit_revision.wrapping_add(1);
                Err(error)
            }
        }
    }
    /// Materialize an already planned waypoint without allocating a different
    /// waypoint number. Copy/import planners must choose their new number first.
    /// The record identity is still freshly allocated, independently of its key.
    pub fn insert_waypoint_exact(&mut self, record: Record) -> Result<u64> {
        ensure!(
            record.section == "Waypoints",
            tr!(document.exact_waypoint_insertion_supported_waypoints)
        );
        let index = record
            .key
            .parse::<u32>()
            .context(tr!(document.invalid_waypoint_index))?;
        ensure!(
            index <= MAX_WAYPOINT_INDEX,
            tr!(
                document.waypoint_index_between_0_max,
                max = MAX_WAYPOINT_INDEX
            )
        );
        ensure!(
            !self
                .record_iter()
                .any(|(_, existing)| existing.section == "Waypoints"
                    && existing.key.parse::<u32>().ok() == Some(index)),
            tr!(document.waypoint_number_index_exists, index = index)
        );
        let id = self.next_record;
        self.set(Target::Record(id), Some(Value::Record(record)))?;
        self.next_record += 1;
        Ok(id)
    }

    pub fn insert_record(&mut self, mut record: Record) -> Result<u64> {
        if record.section != "Terrain" {
            let reserved: HashSet<String> = self
                .base
                .raw
                .entries(&record.section)
                .filter_map(|(_, line)| line.key.clone())
                .chain(
                    self.record_iter()
                        .map(|(_, record)| record)
                        .filter(|r| r.section == record.section)
                        .map(|r| r.key.clone()),
                )
                .collect();
            let start = if record.section == "Waypoints" {
                u32::from(crate::new_map::MAX_PLAYERS)
            } else {
                0
            };
            let end = if record.section == "Waypoints" {
                MAX_WAYPOINT_INDEX + 1
            } else {
                u32::MAX
            };
            record.key = (start..end)
                .find(|n| !reserved.contains(&n.to_string()))
                .context(tr!(document.no_record_ids_available))?
                .to_string();
        }
        let id = self.next_record;
        self.set(Target::Record(id), Some(Value::Record(record)))?;
        self.next_record += 1;
        Ok(id)
    }

    /// Number a batch of copies in insertion order, without touching the map.
    /// Region ghosts and committed records must agree even after a deletion:
    /// append after the live maximum, skipping any physical keys still on disk.
    pub fn number_copied_waypoints(&self, records: &mut [Record]) -> Result<()> {
        let mut copies = records
            .iter_mut()
            .filter(|r| r.section == "Waypoints")
            .peekable();
        if copies.peek().is_none() {
            return Ok(());
        }
        let first = self
            .record_iter()
            .filter(|(_, r)| r.section == "Waypoints")
            .filter_map(|(_, r)| r.key.parse::<u32>().ok())
            .max()
            .map_or(0, |maximum| maximum.saturating_add(1));
        let reserved: HashSet<_> = self
            .base
            .raw
            .entries("Waypoints")
            .filter_map(|(_, line)| line.key.as_deref())
            .collect();
        let mut keys = (first..=MAX_WAYPOINT_INDEX)
            .map(|n| n.to_string())
            .filter(|key| !reserved.contains(key.as_str()));
        for copy in copies {
            copy.key = keys.next().context(tr!(document.no_record_ids_available))?;
        }
        Ok(())
    }

    /// Allocate and validate a copied group in one pass. Whole-map imports can
    /// contain thousands of trees; scanning every existing record for each tree
    /// or rebuilding the reserved key set for each unit is quadratic.
    pub fn insert_records(&mut self, mut records: Vec<Record>) -> Result<Vec<u64>> {
        self.number_copied_waypoints(&mut records)?;
        self.atomic(|doc| {
            let mut reserved: BTreeMap<String, HashSet<String>> = BTreeMap::new();
            for line in &doc.base.raw.lines {
                if line.section != "Waypoints"
                    && let Some(key) = &line.key
                {
                    reserved
                        .entry(line.section.clone())
                        .or_default()
                        .insert(key.clone());
                }
            }
            let mut trees = HashSet::new();
            for (_, r) in doc.record_iter() {
                if r.section == "Waypoints" {
                    continue;
                }
                reserved
                    .entry(r.section.clone())
                    .or_default()
                    .insert(r.key.clone());
                if r.section == "Terrain" {
                    trees.insert(r.cell());
                }
            }
            let mut next = BTreeMap::new();
            let mut ids = Vec::with_capacity(records.len());
            for mut record in records {
                ensure!(
                    !record.derelict || record.section == "Structures",
                    tr!(document.buildings_marked_derelict)
                );
                ensure!(
                    !record.value.iter().any(|b| matches!(b, b'\r' | b'\n' | 0)),
                    tr!(document.records_cannot_contain_line_breaks_nul)
                );
                let at = record
                    .cell()
                    .context(tr!(common.invalid_record_coordinates))?;
                doc.check_cell(at)?;
                if record.section == "Terrain" {
                    ensure!(
                        trees.insert(Some(at)),
                        tr!(document.cell_contains_terrain_object)
                    );
                } else if record.section != "Waypoints" {
                    let keys = reserved.entry(record.section.clone()).or_default();
                    let index = next.entry(record.section.clone()).or_insert(0_u32);
                    while *index < u32::MAX && keys.contains(&index.to_string()) {
                        *index += 1;
                    }
                    ensure!(*index < u32::MAX, tr!(document.no_record_ids_available));
                    record.key = index.to_string();
                    keys.insert(record.key.clone());
                    *index += 1;
                }
                let id = doc.next_record;
                crate::derelicts::record_change(doc, None, Some(&record))?;
                doc.store_validated(Target::Record(id), Some(Value::Record(record)));
                doc.next_record += 1;
                ids.push(id);
            }
            Ok(ids)
        })
    }
    pub fn new(base: Arc<Baseline>) -> Self {
        let next_record = base.raw.lines.len() as u64;
        Self {
            resource_profile: None,
            id: NEXT_DOC.fetch_add(1, Ordering::Relaxed),
            state_id: 0,
            saved_state: Some(0),
            base,
            changes: BTreeMap::new(),
            pending: BTreeMap::new(),
            undo: VecDeque::new(),
            redo: Vec::new(),
            next_state: 1,
            next_record,
            history_bytes: 0,
            edit_revision: 0,
        }
    }
    pub fn value(&self, target: &Target) -> Option<Value> {
        self.changes
            .get(target)
            .cloned()
            .unwrap_or_else(|| self.base.value(target))
    }
    pub fn terrain(&self, at: Cell) -> Option<TerrainValue> {
        match self.value(&Target::Terrain(at)) {
            Some(Value::Terrain(v)) => Some(v),
            _ => None,
        }
    }
    fn uses_vera_ice_tiles(&self) -> bool {
        self.changes
            .range(Target::Terrain([0; 2])..=Target::Terrain([u16::MAX; 2]))
            .any(|(_, value)| {
                matches!(value, Some(Value::Terrain(v)) if VERA_ICE_TILES.contains(&v.tile))
            })
            || self.base.offsets.iter().any(|(&at, &offset)| {
                let v = TerrainValue::read(&self.base.terrain[offset + 4..offset + 11]);
                VERA_ICE_TILES.contains(&v.tile) && !self.changes.contains_key(&Target::Terrain(at))
            })
    }
    pub fn overlay(&self, at: Cell) -> (OverlayId, u8) {
        match self.value(&Target::Overlay(at)) {
            Some(Value::Overlay(id, frame)) => (id, frame),
            _ => (NO_OVERLAY_ID, 0),
        }
    }
    /// Nonempty overlays inside Size, including pending edits. Skip empty
    /// packed slots before doing any coordinate conversions or change lookups.
    pub fn overlay_iter(&self) -> impl Iterator<Item = (Cell, OverlayId, u8)> {
        let side = usize::from(self.base.header.cell_grid().side());
        let original = self
            .base
            .overlay
            .iter()
            .enumerate()
            .filter_map(move |(i, &id)| {
                if id == NO_OVERLAY_ID {
                    return None;
                }
                let at = [(i % side) as u16, (i / side) as u16];
                (self.contains_cell(at) && !self.changes.contains_key(&Target::Overlay(at)))
                    .then(|| (at, id, self.base.frames.get(i).copied().unwrap_or(0)))
            });
        let edited = self
            .changes
            .range(Target::Overlay([0; 2])..=Target::Overlay([u16::MAX; 2]))
            .filter_map(|(target, value)| match (target, value) {
                (Target::Overlay(at), Some(Value::Overlay(id, frame))) if *id != NO_OVERLAY_ID => {
                    Some((*at, *id, *frame))
                }
                _ => None,
            });
        original.chain(edited)
    }
    fn assign(&mut self, target: Target, value: Option<Value>) {
        self.edit_revision = self.edit_revision.wrapping_add(1);
        if value == self.base.value(&target) {
            self.changes.remove(&target);
        } else {
            self.changes.insert(target, value);
        }
    }
    pub fn set(&mut self, target: Target, value: Option<Value>) -> Result<()> {
        match (&target, &value) {
            (Target::IniLine(_) | Target::IniNew(_, _), None | Some(Value::Ini(_))) => {
                let (section, key) = match &target {
                    Target::IniLine(line) => {
                        let r = self
                            .base
                            .raw
                            .lines
                            .get(*line)
                            .context(tr!(document.ini_line_does_not_exist))?;
                        (
                            &r.section,
                            r.key.as_ref().context(tr!(document.line_not_ini_field))?,
                        )
                    }
                    Target::IniNew(section, key) => (section, key),
                    _ => unreachable!(),
                };
                crate::ini_edit::validate_target(section, key)?;
                if let Some(Value::Ini(bytes)) = &value {
                    ensure!(
                        bytes.len() <= 480
                            && !bytes.iter().any(|b| matches!(b, b'\r' | b'\n' | 0 | b';')),
                        tr!(document.ini_value_contain_most_480_bytes)
                    );
                }
                if section == "Map" && key == "VeraIce" {
                    let next = match &value {
                        Some(Value::Ini(bytes)) => String::from_utf8_lossy(bytes),
                        _ => "".into(),
                    };
                    self.validate_vera_ice_option(&next)?;
                }
            }
            (Target::Terrain(_), Some(Value::Terrain(_)))
            | (Target::Overlay(_), Some(Value::Overlay(_, _)))
            | (Target::Record(_), None) => {}
            (Target::Record(id), Some(Value::Record(record))) => {
                ensure!(
                    !record.derelict || record.section == "Structures",
                    tr!(document.buildings_marked_derelict)
                );
                ensure!(
                    !record.value.iter().any(|b| matches!(b, b'\r' | b'\n' | 0)),
                    tr!(document.records_cannot_contain_line_breaks_nul)
                );
                self.check_cell(
                    record
                        .cell()
                        .context(tr!(common.invalid_record_coordinates))?,
                )?;
                if record.section == "Terrain" {
                    ensure!(
                        !self.record_iter().any(|(other, r)| other != *id
                            && r.section == "Terrain"
                            && r.cell() == record.cell()),
                        tr!(document.cell_contains_terrain_object)
                    );
                }
            }
            _ => bail!(tr!(document.edit_value_does_not_match_target)),
        }
        if let Some(Value::Overlay(id, _)) = &value
            && self.base.format < 5
            && (255..NO_OVERLAY_ID).contains(id)
        {
            self.base.format_line()?;
        }
        if let Target::Terrain(at) | Target::Overlay(at) = &target {
            self.check_cell(*at)?;
        }
        if let Target::Record(id) = &target
            && let Some(old) = self.record(*id).cloned()
        {
            let new = match &value {
                Some(Value::Record(record)) => Some(record),
                _ => None,
            };
            crate::startup_garrison::record_change(self, &old, new)?;
        }
        if let Target::Record(id) = &target {
            let old = self.record(*id).cloned();
            let new = match &value {
                Some(Value::Record(r)) => Some(r),
                _ => None,
            };
            crate::derelicts::record_change(self, old.as_ref(), new)?;
        }
        self.store_validated(target, value);
        Ok(())
    }

    pub(crate) fn vera_ice_enabled(&self) -> bool {
        self.base.header.theater.eq_ignore_ascii_case("SNOW")
            && read_vera_ice_flag(&self.ini_text("Map", "VeraIce"))
    }

    fn validate_vera_ice_option(&self, next: &str) -> Result<()> {
        use vera20k_core::rules::ini_parser::IniFile;
        let snow = self.base.header.theater.eq_ignore_ascii_case("SNOW");
        if read_vera_ice_flag(next) {
            let format = self.ini_text("Basic", "NewINIFormat");
            let ini = IniFile::from_str(&format!("[Basic]\nNewINIFormat={format}\n"));
            ensure!(
                snow && ini.section_or_empty("Basic").read_int("NewINIFormat", 0) >= 4,
                tr!(document.vera_breakable_ice_requires_snow_theater)
            );
        } else if self.vera_ice_enabled() {
            ensure!(
                !self.uses_vera_ice_tiles(),
                tr!(document.replace_all_vera_ice_snowy_shore)
            );
        }
        Ok(())
    }
    fn store_validated(&mut self, target: Target, value: Option<Value>) {
        let before = self.value(&target);
        if before == value {
            return;
        }
        self.pending
            .entry(target.clone())
            .and_modify(|c| c.after = value.clone())
            .or_insert(Change {
                before,
                after: value.clone(),
            });
        self.assign(target, value);
    }
    fn within_cell_grid(&self, [x, y]: Cell) -> bool {
        let side = self.base.header.cell_grid().side();
        x < side && y < side
    }
    fn within_size(&self, [x, y]: Cell) -> bool {
        vera20k_core::map::playfield::size_diamond_contains(
            self.base.header.width as i32,
            self.base.header.height as i32,
            (x as i16, y as i16),
        )
    }
    /// Whether the cell lies within the editable Size diamond and cell grid.
    pub fn contains_cell(&self, at: Cell) -> bool {
        self.within_cell_grid(at) && self.within_size(at)
    }
    pub fn check_cell(&self, at: Cell) -> Result<()> {
        ensure!(
            self.within_cell_grid(at),
            tr!(document.coordinates_outside_map_grid)
        );
        ensure!(self.within_size(at), tr!(common.cell_outside_size));
        Ok(())
    }
    pub fn commit(&mut self, name: impl Into<HistoryName>) -> bool {
        self.pending.retain(|_, c| c.before != c.after);
        if self.pending.is_empty() {
            return false;
        }
        let changes = std::mem::take(&mut self.pending);
        let cost = changes
            .values()
            .map(|c| 128 + value_size(&c.before) + value_size(&c.after))
            .sum();
        self.history_bytes += cost;
        self.history_bytes -= self.redo.iter().map(|tx| tx.cost).sum::<usize>();
        self.redo.clear();
        self.undo.push_back(Transaction {
            name: name.into(),
            changes,
            before: self.state_id,
            after: self.next_state,
            cost,
            replacement: None,
        });
        self.state_id = self.next_state;
        self.next_state += 1;
        self.trim_history();
        true
    }
    pub fn cancel(&mut self) {
        for (target, c) in std::mem::take(&mut self.pending) {
            self.assign(target, c.before);
        }
    }
    pub fn undo(&mut self) -> bool {
        self.cancel();
        let Some(tx) = self.undo.pop_back() else {
            return false;
        };
        if let Some((before, _)) = &tx.replacement {
            self.restore_state(before);
        }
        for (t, c) in &tx.changes {
            self.assign(t.clone(), c.before.clone());
        }
        self.state_id = tx.before;
        self.redo.push(tx);
        true
    }
    pub fn redo(&mut self) -> bool {
        self.cancel();
        let Some(tx) = self.redo.pop() else {
            return false;
        };
        if let Some((_, after)) = &tx.replacement {
            self.restore_state(after);
        }
        for (t, c) in &tx.changes {
            self.assign(t.clone(), c.after.clone());
        }
        self.state_id = tx.after;
        self.undo.push_back(tx);
        true
    }
    pub fn undo_name(&self) -> Option<&str> {
        self.undo.back().map(|t| t.name.raw())
    }
    pub fn history_display_name(&self, redo: bool) -> Option<&str> {
        let tx = if redo {
            self.redo.last()
        } else {
            self.undo.back()
        }?;
        Some(tx.name.display())
    }
    /// Stable identity of the actual next history step, including manual and structural edits.
    pub fn history_token(&self, redo: bool) -> Option<String> {
        let tx = if redo {
            self.redo.last()
        } else {
            self.undo.back()
        }?;
        Some(format!("{}:{}:{}", self.id, tx.before, tx.after))
    }
    pub fn redo_name(&self) -> Option<&str> {
        self.redo.last().map(|t| t.name.raw())
    }
    pub fn dirty(&self) -> bool {
        self.saved_state != Some(self.state_id) || !self.pending.is_empty()
    }
    pub fn pending_targets(&self) -> impl Iterator<Item = &Target> {
        self.pending.keys()
    }
    /// Inspect before undo/redo. Structural replacements also change the baseline.
    pub fn history_targets(&self, redo: bool) -> impl Iterator<Item = &Target> {
        let transaction = if redo {
            self.redo.last()
        } else {
            self.undo.back()
        };
        transaction
            .into_iter()
            .flat_map(|transaction| transaction.changes.keys())
    }
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            resource_profile: self.resource_profile.clone(),
            base: self.base.clone(),
            changes: self.changes.clone(),
            document_id: self.id,
            state_id: self.state_id,
        }
    }
    /// Changes inside a pending transaction also invalidate derived UI data.
    /// Pair with document ID; the counter never rewinds on undo or rollback.
    pub fn edit_revision(&self) -> u64 {
        self.edit_revision
    }
    pub fn record(&self, id: u64) -> Option<&Record> {
        match self.changes.get(&Target::Record(id)) {
            Some(Some(Value::Record(record))) => Some(record),
            Some(_) => None,
            None => self.base.records.get(&id),
        }
    }
    /// Borrow the current records in stable ID order, including pending edits.
    pub fn record_iter(&self) -> impl Iterator<Item = (u64, &Record)> {
        let mut base = self.base.records.iter().peekable();
        let mut changes = self
            .changes
            .range(Target::Record(0)..=Target::Record(u64::MAX))
            .peekable();
        std::iter::from_fn(move || {
            loop {
                match (base.peek(), changes.peek()) {
                    (Some((id, _)), Some((Target::Record(changed), _))) if id < &changed => {
                        return base.next().map(|(&id, record)| (id, record));
                    }
                    (_, Some(_)) => {
                        let (Target::Record(id), value) = changes.next().unwrap() else {
                            unreachable!()
                        };
                        if base.peek().is_some_and(|(base_id, _)| *base_id == id) {
                            base.next();
                        }
                        if let Some(Value::Record(record)) = value {
                            return Some((*id, record));
                        }
                    }
                    (Some(_), None) => return base.next().map(|(&id, record)| (id, record)),
                    (None, None) => return None,
                }
            }
        })
    }
    pub fn records(&self) -> BTreeMap<u64, Record> {
        self.record_iter()
            .map(|(id, record)| (id, record.clone()))
            .collect()
    }
    /// Build the same uncommitted object for a placement preview and a brush
    /// stroke. Only terrain has a position-dependent key before insertion.
    pub fn object_template(
        &self,
        section: &str,
        cell: Cell,
        owner: &str,
        type_id: &str,
    ) -> Result<Record> {
        ensure!([owner,type_id].iter().all(|s|!s.is_empty()&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_')),tr!(document.object_type_house_ascii_ids));
        ensure!(
            matches!(
                section,
                "Structures" | "Units" | "Infantry" | "Aircraft" | "Terrain" | "Smudge"
            ),
            tr!(document.unsupported_object_category)
        );
        if section == "Terrain" {
            let coordinate_radix = if self
                .base
                .raw
                .lines
                .iter()
                .enumerate()
                .find(|(_, r)| r.section == "Basic" && r.key.as_deref() == Some("NewINIFormat"))
                .and_then(|(i, _)| {
                    std::str::from_utf8(self.base.raw.value(i))
                        .ok()?
                        .parse::<i32>()
                        .ok()
                })
                .unwrap_or(0)
                < 4
            {
                128
            } else {
                1000
            };
            let (key, coordinate_radix) = crate::cell_text::encode(cell, coordinate_radix)?;
            return Ok(Record {
                section: section.into(),
                key,
                value: type_id.as_bytes().to_vec(),
                coordinate_radix,
                derelict: false,
            });
        }
        let prefix = format!("{owner},{type_id},256,{},{}", cell[0], cell[1]);
        let value = match section {
            "Infantry" => format!("{prefix},0,Guard,0,None,0,-1,0,1,1"),
            "Structures" => format!("{prefix},0,None,0,0,1,0,None,None,None,0,0,0"),
            "Aircraft" => format!("{prefix},0,Guard,None,0,-1,1,1"),
            "Smudge" => format!("{type_id},{},{},0", cell[0], cell[1]),
            _ => format!("{prefix},0,Guard,None,0,-1,0,-1,1,1"),
        };
        Ok(Record {
            section: section.into(),
            key: String::new(),
            value: value.into_bytes(),
            coordinate_radix: 1000,
            derelict: false,
        })
    }

    pub fn add_record(
        &mut self,
        section: &str,
        cell: Cell,
        owner: &str,
        type_id: &str,
    ) -> Result<u64> {
        let mut record = self.object_template(section, cell, owner, type_id)?;
        if section == "Terrain" {
            let existing = self
                .record_iter()
                .find(|(_, r)| r.section == section && r.cell() == Some(cell))
                .map(|(id, _)| id);
            let id = existing.unwrap_or(self.next_record);
            if existing.is_none() {
                self.next_record += 1;
            }
            self.set(Target::Record(id), Some(Value::Record(record)))?;
            return Ok(id);
        }
        // Keep exact key spellings: legacy keys such as "01" do not reserve "1".
        // Build the set once instead of scanning every record for every number.
        let used_keys: HashSet<_> = self
            .record_iter()
            .map(|(_, record)| record)
            .filter(|r| r.section == section)
            .map(|r| r.key.as_str())
            .collect();
        let mut index = 0;
        record.key = loop {
            let key = index.to_string();
            if !used_keys.contains(key.as_str()) {
                break key;
            }
            index += 1;
        };
        let id = self.next_record;
        self.next_record += 1;
        self.set(Target::Record(id), Some(Value::Record(record)))?;
        Ok(id)
    }
    /// Change only a waypoint's number, preserving its position and record ID.
    /// Mission references intentionally remain unchanged.
    pub fn renumber_waypoint(&mut self, id: u64, index: u32) -> Result<()> {
        ensure!(
            index <= MAX_WAYPOINT_INDEX,
            tr!(
                document.waypoint_index_between_0_max,
                max = MAX_WAYPOINT_INDEX
            )
        );
        let mut record = self
            .record(id)
            .context(tr!(document.waypoint_does_not_exist))?
            .clone();
        ensure!(
            record.section == "Waypoints",
            tr!(document.selected_record_not_waypoint)
        );
        if record.key.parse::<u32>().ok() == Some(index) {
            return Ok(());
        }
        ensure!(
            !self.record_iter().any(|(other, r)| other != id
                && r.section == "Waypoints"
                && r.key.parse::<u32>().ok() == Some(index)),
            tr!(document.waypoint_number_index_exists, index = index)
        );
        record.key = index.to_string();
        self.set(Target::Record(id), Some(Value::Record(record)))
    }

    pub fn validate_waypoint(index: u32, cell: Cell) -> Result<()> {
        ensure!(
            index <= MAX_WAYPOINT_INDEX,
            tr!(
                document.waypoint_index_between_0_max,
                max = MAX_WAYPOINT_INDEX
            )
        );
        crate::cell_text::encode(cell, 1000)?;
        Ok(())
    }

    pub fn waypoint(&mut self, index: u32, cell: Cell) -> Result<()> {
        Self::validate_waypoint(index, cell)?;
        let key = index.to_string();
        let existing = self
            .record_iter()
            .find(|(_, r)| r.section == "Waypoints" && r.key == key)
            .map(|(id, _)| id);
        let (value, coordinate_radix) = crate::cell_text::encode(cell, 1000)?;
        let record = Record {
            section: "Waypoints".into(),
            key,
            value: value.into_bytes(),
            coordinate_radix,
            derelict: false,
        };
        if let Some(id) = existing {
            self.set(Target::Record(id), Some(Value::Record(record)))
        } else {
            self.insert_waypoint_exact(record).map(|_| ())
        }
    }
}
fn value_size(value: &Option<Value>) -> usize {
    match value {
        Some(Value::Record(r)) => r.section.len() + r.key.len() + r.value.len(),
        Some(Value::Ini(bytes)) => bytes.len(),
        _ => 16,
    }
}
pub fn cell_line(a: Cell, b: Cell) -> Vec<Cell> {
    let steps = a[0].abs_diff(b[0]).max(a[1].abs_diff(b[1]));
    if steps == 0 {
        return vec![a];
    }
    (0..=steps)
        .map(|i| {
            [0, 1].map(|axis| {
                ((i32::from(a[axis]) * (i32::from(steps) - i32::from(i))
                    + i32::from(b[axis]) * i32::from(i)
                    + i32::from(steps) / 2)
                    / i32::from(steps)) as u16
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
