//! Structural map edits: plan against a snapshot, then replace it as one history step.
use crate::{
    document::{Cell, MapDocument},
    mission::{self, Kind},
    new_map::{MAX_MAP_SPAN, NewMapOptions},
    raw_ini::{PackedCodec, RawIni, lcw_encode, pack_lines},
};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::{source, tr};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use vera20k_core::{
    map::{
        cell_index::CellGrid,
        map_file,
        playfield::{PlayfieldBounds, size_diamond_contains},
    },
    util::lzo,
};

/// Rename the displayed map title within the caller's ordinary edit transaction.
pub fn rename(doc: &mut MapDocument, title: &str) -> Result<()> {
    crate::new_map::validate_title(title)?;
    doc.set_ini("Basic", "Name", Some(title.trim().as_bytes().to_vec()))
}

pub fn set_author(doc: &mut MapDocument, author: &str) -> Result<()> {
    crate::new_map::validate_author(author)?;
    doc.set_ini("Basic", "Author", Some(author.trim().as_bytes().to_vec()))
}

pub fn starting_bases(doc: &MapDocument) -> bool {
    !matches!(
        doc.ini_text("MultiplayerDialogSettings", "Bases")
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "no" | "false" | "0"
    )
}

pub fn set_starting_bases(doc: &mut MapDocument, enabled: bool) -> Result<()> {
    doc.set_ini(
        "MultiplayerDialogSettings",
        "Bases",
        Some(if enabled {
            b"yes".to_vec()
        } else {
            b"no".to_vec()
        }),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub width: u16,
    pub height: u16,
    /// Placement of the old map's projected left/top in the new map.
    pub offset: [i32; 2],
    pub local: [i32; 4],
    pub fill_level: u8,
    pub delete_outside: bool,
}
impl Options {
    pub fn from_document(doc: &MapDocument) -> Self {
        let h = &doc.base.header;
        Self {
            width: h.width as u16,
            height: h.height as u16,
            offset: [0, 0],
            local: [
                h.local_left as i32,
                h.local_top as i32,
                h.local_width as i32,
                h.local_height as i32,
            ],
            fill_level: h.level as u8,
            delete_outside: false,
        }
    }
    pub fn validate(&self) -> Result<()> {
        NewMapOptions {
            width: self.width,
            height: self.height,
            level: self.fill_level,
            ..Default::default()
        }
        .validate()?;
        ensure!(
            self.offset
                .iter()
                .all(|v| (-i32::from(MAX_MAP_SPAN)..=i32::from(MAX_MAP_SPAN)).contains(v)),
            tr!(settings.translation_offset_out_range)
        );
        let [l, t, w, h] = self.local.map(i64::from);
        ensure!(
            l >= 2
                && t >= 2
                && w > 0
                && h > 0
                && l + w <= i64::from(self.width) - 2
                && t + h <= i64::from(self.height) - 6,
            tr!(settings.local_size_requires_margins_least_2)
        );
        Ok(())
    }
    pub fn delta(&self, old_width: u32) -> [i32; 2] {
        [
            self.offset[0] + self.offset[1],
            i32::from(self.width) - old_width as i32 + self.offset[1] - self.offset[0],
        ]
    }
    pub fn translated(&self, at: Cell, delta: [i32; 2]) -> Option<Cell> {
        let x = i32::from(at[0]) + delta[0];
        let y = i32::from(at[1]) + delta[1];
        let side = i32::from(CellGrid::for_map_size(self.width.into(), self.height.into()).side());
        ((0..side).contains(&x)
            && (0..side).contains(&y)
            && size_diamond_contains(
                i32::from(self.width),
                i32::from(self.height),
                (x as i16, y as i16),
            ))
        .then_some([x as u16, y as u16])
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct Affected {
    pub source: String,
    pub cell: Cell,
    pub blocking: bool,
    #[serde(skip)]
    detail: Option<Box<AffectedDetail>>,
}

// Preserve the original source string for serialization and mission protection.
// Only descriptions need localized formatting. Physical INI paths stay literal.
#[derive(Clone, Debug)]
enum AffectedDetail {
    BaseNode { house: String, building: String },
    ScriptCell { script: String, key: String },
    Viewport { key: String },
}

impl Affected {
    pub fn display_source(&self) -> String {
        match self.detail.as_deref() {
            Some(AffectedDetail::BaseNode { house, building }) => tr!(
                settings.house_base_node_building,
                house = house,
                building = building
            ),
            Some(AffectedDetail::ScriptCell { script, key }) => tr!(
                settings.script_key_script_action_4_legacy,
                script = script,
                key = key
            ),
            Some(AffectedDetail::Viewport { key }) => {
                tr!(settings.actions_key_action_40_viewport_rectangle, key = key)
            }
            None => self.source.clone(),
        }
    }
}
#[derive(Default, Clone, Debug, Serialize)]
pub struct Summary {
    pub terrain_removed: usize,
    pub terrain_added: usize,
    pub overlays_removed: usize,
    pub records_moved: usize,
    pub references_moved: usize,
    pub affected: Vec<Affected>,
}
pub type Footprints = BTreeMap<String, Vec<(i16, i16)>>;
pub struct Plan {
    pub summary: Summary,
    pub bytes: Vec<u8>,
    pub options: Options,
    identity: (u64, u64),
    source: Vec<u8>,
}
impl Plan {
    pub fn can_apply(&self) -> bool {
        self.summary
            .affected
            .iter()
            .all(|a| !a.blocking && self.options.delete_outside)
    }
    pub fn apply(&self, doc: &mut MapDocument) -> Result<bool> {
        ensure!(
            self.can_apply(),
            tr!(settings.resolve_out_bounds_items_select_option)
        );
        ensure!(
            self.identity == (doc.id, doc.state_id) && self.source == doc.snapshot().bytes()?,
            tr!(settings.map_changed_apply_size_settings_again)
        );
        doc.replace_bytes(
            self.bytes.clone(),
            source!(workspace.map_dimensions_playable_area),
        )
    }
}
struct Patch<'a> {
    raw: &'a RawIni,
    lines: BTreeMap<usize, Option<Vec<u8>>>,
    append: BTreeMap<String, Vec<(String, Vec<u8>)>>,
}
impl Patch<'_> {
    fn set(&mut self, section: &str, key: &str, value: Option<Vec<u8>>) -> Result<()> {
        let rows: Vec<_> = self
            .raw
            .entries(section)
            .filter(|(_, l)| l.key.as_deref() == Some(key))
            .collect();
        ensure!(
            rows.len() <= 1,
            tr!(
                settings.resolve_duplicate_spatial_field_section_key,
                section = section,
                key = key
            )
        );
        if let Some((line, _)) = rows.first() {
            self.lines.insert(*line, value);
        } else if let Some(value) = value {
            self.append
                .entry(section.into())
                .or_default()
                .push((key.into(), value));
        }
        Ok(())
    }
}
fn number(bytes: &[u8]) -> Result<i32> {
    Ok(std::str::from_utf8(bytes)?.trim().parse()?)
}
fn patch_columns(bytes: &[u8], edits: &[(usize, i32)]) -> Result<Vec<u8>> {
    let mut f: Vec<_> = bytes.split(|b| *b == b',').map(<[u8]>::to_vec).collect();
    for (i, v) in edits {
        ensure!(*i < f.len(), tr!(settings.spatial_record_too_few_fields));
        f[*i] = v.to_string().into_bytes();
    }
    Ok(f.join(&b','))
}
fn lost(summary: &mut Summary, source: String, cell: Cell, blocking: bool) -> &mut Affected {
    summary.affected.push_mut(Affected {
        detail: None,
        source,
        cell,
        blocking,
    })
}
/// Footprints come from the active installation's ART foundation registry.
pub fn plan(doc: &MapDocument, options: Options, footprints: &Footprints) -> Result<Plan> {
    options.validate()?;
    let source = doc.snapshot().bytes()?;
    let reads_ares = doc.base.reads_ares;
    let _dialect = vera20k_core::rules::ares_switch::read_ares_way(reads_ares);
    let map = map_file::load_from_bytes(source.clone())?;
    let raw = RawIni::parse(source.clone().into())?;
    let scratch = MapDocument::new(crate::document::Baseline::parse_with_ares(
        source.clone().into(),
        &map,
        reads_ares,
    )?);
    let delta = options.delta(map.header.width);
    let structural = options.width as u32 != map.header.width
        || options.height as u32 != map.header.height
        || delta != [0, 0];
    let mut patch = Patch {
        raw: &raw,
        lines: BTreeMap::new(),
        append: BTreeMap::new(),
    };
    let mut summary = Summary::default();
    let mut packs = BTreeMap::new();
    let mut clipped_buildings = Vec::new();
    if options.width as u32 != map.header.width || options.height as u32 != map.header.height {
        patch.set(
            "Map",
            "Size",
            Some(format!("0,0,{},{}", options.width, options.height).into_bytes()),
        )?;
    }
    patch.set(
        "Map",
        "LocalSize",
        Some(options.local.map(|n| n.to_string()).join(",").into_bytes()),
    )?;
    if structural {
        let old_side = usize::from(map.header.cell_grid().side());
        let new_side =
            usize::from(CellGrid::for_map_size(options.width.into(), options.height.into()).side());
        // A repeated section has CRC-reader semantics that a migration cannot infer.
        let spatial_sections: BTreeSet<_> = [
            "Map",
            "Units",
            "Infantry",
            "Structures",
            "Aircraft",
            "Terrain",
            "Smudge",
            "Waypoints",
            "CellTags",
            "Tubes",
            "TunnelPortalBackup",
            "TunnelPortalFacing",
            "TunnelReverse",
            "Actions",
            "ScriptTypes",
            "Houses",
            crate::base_nodes::SUPPRESSED,
        ]
        .into_iter()
        .chain(
            mission::ids(&scratch, Kind::Script)
                .iter()
                .map(String::as_str),
        )
        .chain(
            mission::ids(&scratch, Kind::House)
                .iter()
                .map(String::as_str),
        )
        .map(str::to_owned)
        .collect();
        let mut sections = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for line in &raw.lines {
            if !spatial_sections.contains(&line.section) {
                continue;
            }
            if raw.bytes[line.bytes.clone()]
                .trim_ascii_start()
                .starts_with(b"[")
            {
                ensure!(
                    sections.insert(line.section.clone()),
                    tr!(
                        settings.duplicate_spatial_section_section,
                        section = line.section
                    )
                );
            }
            if let Some(key) = &line.key {
                ensure!(
                    keys.insert((line.section.clone(), key.clone())),
                    tr!(
                        settings.duplicate_spatial_field_section_key,
                        section = line.section,
                        key = key
                    )
                );
            }
        }
        let mut terrain = Vec::new();
        let mut scan_cursor = 0;
        raw.visit_packed_blocks(
            "IsoMapPack5",
            old_side * old_side * 11 + 4,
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
        let mut values = BTreeMap::new();
        let mut cursor = 0;
        while cursor + 4 <= terrain.len() {
            let x = i16::from_le_bytes(terrain[cursor..cursor + 2].try_into()?);
            let y = u16::from_le_bytes(terrain[cursor + 2..cursor + 4].try_into()?);
            if x == 0 && y == 0 {
                break;
            }
            ensure!(
                cursor + 11 <= terrain.len(),
                tr!(settings.truncated_terrain_pack)
            );
            ensure!(
                (0..old_side as i16).contains(&x) && usize::from(y) < old_side,
                tr!(settings.pack_contains_coordinates_refer_same_grid)
            );
            let at = [x as u16, y];
            if let Some(next) = options.translated(at, delta) {
                ensure!(
                    values
                        .insert(next, terrain[cursor + 4..cursor + 11].to_vec())
                        .is_none(),
                    tr!(settings.terrain_pack_contains_duplicate_cells)
                );
            } else {
                summary.terrain_removed += 1;
            }
            cursor += 11;
        }
        let mut encoded = Vec::new();
        for sum in
            u32::from(options.width) + 1..=u32::from(options.width) + 2 * u32::from(options.height)
        {
            for x in 0..=sum {
                let y = sum - x;
                if x.abs_diff(y) >= u32::from(options.width) {
                    continue;
                }
                let at = [x as u16, y as u16];
                encoded.extend_from_slice(&at[0].to_le_bytes());
                encoded.extend_from_slice(&at[1].to_le_bytes());
                if let Some(value) = values.remove(&at) {
                    encoded.extend(value);
                } else {
                    encoded.extend(0i32.to_le_bytes());
                    encoded.extend([0, options.fill_level, 0]);
                    summary.terrain_added += 1;
                }
            }
        }
        encoded.extend([0; 4]);
        packs.insert(
            "IsoMapPack5".into(),
            pack_lines(&lzo::compress_chunks(&encoded, 8192), &raw.newline),
        );
        let decode = |section: &str, default: u8| -> Result<Vec<u8>> {
            let mut bytes = raw.packed_native(section, old_side * old_side, PackedCodec::Lcw)?;
            bytes.resize(old_side * old_side, default);
            Ok(bytes)
        };
        let wide = map.basic.new_ini_format.unwrap_or(0) >= 5;
        let overlays = crate::document::overlay_ids(&raw, old_side * old_side, wide)?;
        let frames = decode("OverlayDataPack", 0)?;
        let mut target = vec![crate::document::NO_OVERLAY_ID; new_side * new_side];
        let mut data = vec![0; new_side * new_side];
        for (i, &id) in overlays
            .iter()
            .enumerate()
            .filter(|(_, id)| **id != crate::document::NO_OVERLAY_ID)
        {
            let at = [(i % old_side) as u16, (i / old_side) as u16];
            if let Some(next) = options.translated(at, delta) {
                let n = usize::from(next[1]) * new_side + usize::from(next[0]);
                target[n] = id;
                data[n] = frames[i];
            } else {
                summary.overlays_removed += 1;
                lost(
                    &mut summary,
                    format!("Overlay {id}"),
                    at,
                    vera20k_core::rules::overlay_types::is_high_bridge_index(id),
                );
            }
        }
        for (section, bytes) in [
            ("OverlayPack", crate::document::overlay_bytes(target, wide)?),
            ("OverlayDataPack", data),
        ] {
            packs.insert(
                section.into(),
                pack_lines(&lcw_encode(&bytes), &raw.newline),
            );
        }
        let mut removed_units = BTreeSet::new();
        let mut moved = Vec::new();
        for record in scratch.records().values() {
            let at = record.cell().with_context(|| {
                tr!(
                    settings.invalid_coordinates_section_key,
                    section = record.section,
                    key = record.key
                )
            })?;
            let next = options.translated(at, delta);
            let fits = next.is_some_and(|at| {
                record.section != "Structures"
                    || footprints
                        .get(&record.type_id())
                        .into_iter()
                        .flatten()
                        .all(|&(x, y)| {
                            let x = i32::from(at[0]) + i32::from(x);
                            let y = i32::from(at[1]) + i32::from(y);
                            (0..new_side as i32).contains(&x)
                                && (0..new_side as i32).contains(&y)
                                && size_diamond_contains(
                                    i32::from(options.width),
                                    i32::from(options.height),
                                    (x as i16, y as i16),
                                )
                        })
            });
            if !fits {
                if !crate::startup_garrison::owns_waypoint(&scratch, record) {
                    lost(
                        &mut summary,
                        format!("{}/{}", record.section, record.key),
                        at,
                        record.section == "Waypoints",
                    );
                }
                if record.section == "Structures" {
                    clipped_buildings.push(record.clone());
                }
                if record.section == "Units" {
                    removed_units.insert(record.key.clone());
                }
                patch.set(&record.section, &record.key, None)?;
            } else {
                moved.push(record.moved(next.unwrap())?);
                summary.records_moved += 1;
            }
        }
        // Remove every old tree key before adding translated keys, including overlaps.
        for (line, _) in raw.entries("Terrain") {
            patch.lines.insert(line, None);
        }
        if moved.iter().any(|record| {
            matches!(record.section.as_str(), "Terrain" | "Waypoints")
                && record.coordinate_radix == crate::cell_text::WIDE_RADIX
        }) {
            patch.set("Map", "VeraCellFormat", Some(b"1".to_vec()))?;
        }
        for mut record in moved {
            if record.section == "Units"
                && record
                    .fields()
                    .get(11)
                    .is_some_and(|s| removed_units.contains(s))
            {
                record = record.patched(&[(11, "-1".into())])?;
            }
            if record.section == "Terrain" {
                patch
                    .append
                    .entry(record.section.clone())
                    .or_default()
                    .push((record.key, record.value));
            } else {
                patch.set(&record.section, &record.key, Some(record.value))?;
            }
        }
        let radix = mission::cell_stride(&scratch);
        let mut tags = BTreeMap::new();
        for (_, line) in raw.entries("CellTags") {
            let key = line.key.as_ref().unwrap();
            let n = key
                .parse::<u32>()
                .context(tr!(settings.invalid_cell_tags_coordinates))?;
            let at = [(n % radix) as u16, (n / radix) as u16];
            if let Some(next) = options.translated(at, delta) {
                ensure!(
                    u32::from(next[0]) < radix,
                    tr!(settings.legacy_cell_tag_x_coordinate_exceeds)
                );
                let key = (u32::from(next[1]) * radix + u32::from(next[0])).to_string();
                ensure!(
                    tags.insert(key, raw.bytes[line.value.clone()].to_vec())
                        .is_none(),
                    tr!(settings.multiple_cell_tag_keys_refer_same)
                );
                summary.references_moved += 1;
            } else {
                lost(&mut summary, format!("CellTags/{key}"), at, false);
            }
        }
        for (line, _) in raw.entries("CellTags") {
            patch.lines.insert(line, None);
        }
        patch
            .append
            .insert("CellTags".into(), tags.into_iter().collect());
        for house in mission::ids(&scratch, Kind::House) {
            let nodes = crate::base_nodes::read(&scratch, &house)?;
            let mut retained = Vec::new();
            for node in &nodes {
                if node.cell == [0, 0] || matches!(node.building.as_str(), "-2" | "-3") {
                    retained.push(node.clone());
                    continue;
                }
                if let Some(next) = options.translated(node.cell, delta) {
                    retained.push(node.moved(next)?);
                    summary.references_moved += 1;
                } else {
                    lost(
                        &mut summary,
                        format!("{house}/基地节点 {}", node.building),
                        node.cell,
                        false,
                    )
                    .detail = Some(Box::new(AffectedDetail::BaseNode {
                        house: house.clone(),
                        building: node.building.clone(),
                    }));
                }
            }
            for (section, key, value) in
                crate::base_nodes::plan_updates(&scratch, &house, &retained)?
            {
                patch.set(&section, &key, value)?;
            }
        }
        let mut retained_tubes = BTreeSet::new();
        let mut old_tube_portals = BTreeMap::new();
        let mut retained_tube_portals = BTreeMap::new();
        let mut retained_tube_routes = Vec::new();
        for (line, row) in raw.entries("Tubes") {
            let bytes = raw.value(line);
            let f: Vec<_> = bytes.split(|b| *b == b',').collect();
            ensure!(f.len() >= 6, tr!(settings.tubes_record_too_few_fields));
            let mut points = vec![
                [u16::try_from(number(f[0])?)?, u16::try_from(number(f[1])?)?],
                [u16::try_from(number(f[3])?)?, u16::try_from(number(f[4])?)?],
            ];
            let mut at = points[0];
            let mut terminated = false;
            for step in f.iter().skip(5).take(100) {
                let n = number(step)?;
                if n == -1 {
                    terminated = true;
                    break;
                }
                ensure!(
                    (0..8).contains(&n),
                    tr!(settings.invalid_tubes_path_direction)
                );
                let (dx, dy) = [
                    (0, -1),
                    (1, -1),
                    (1, 0),
                    (1, 1),
                    (0, 1),
                    (-1, 1),
                    (-1, 0),
                    (-1, -1),
                ][n as usize];
                at = [
                    u16::try_from(i32::from(at[0]) + dx)?,
                    u16::try_from(i32::from(at[1]) + dy)?,
                ];
                points.push(at);
            }
            ensure!(terminated, tr!(settings.tubes_path_end_1));
            let [entry, exit] = [points[0], points[1]];
            let admits_exit = entry != exit && exit != [0, 0];
            old_tube_portals.insert(entry, admits_exit);
            if points
                .iter()
                .all(|&at| options.translated(at, delta).is_some())
            {
                retained_tube_portals.insert(entry, admits_exit);
                let key = row.key.as_ref().unwrap();
                if admits_exit {
                    retained_tube_routes.push((key, exit));
                }
                let entry = options.translated(entry, delta).unwrap();
                let exit = options.translated(exit, delta).unwrap();
                patch.lines.insert(
                    line,
                    Some(patch_columns(
                        bytes,
                        &[
                            (0, i32::from(entry[0])),
                            (1, i32::from(entry[1])),
                            (3, i32::from(exit[0])),
                            (4, i32::from(exit[1])),
                        ],
                    )?),
                );
                summary.references_moved += 1;
                retained_tubes.insert(row.key.as_ref().unwrap().clone());
            } else {
                patch.lines.insert(line, None);
                lost(
                    &mut summary,
                    format!("Tubes/{}", row.key.as_ref().unwrap()),
                    points[0],
                    false,
                );
            }
        }
        // Even a route whose own cells fit the new Size still needs its exit
        // cell's tube record. Ask the author to move or remove that route
        // before clipping away a portal it currently depends on.
        for (key, exit) in retained_tube_routes {
            if old_tube_portals.get(&exit) == Some(&true)
                && retained_tube_portals.get(&exit) != Some(&true)
            {
                lost(&mut summary, format!("Tubes/{key}/Exit"), exit, true);
            }
        }
        // Facing is keyed by tube identity and has no spatial payload.
        for (line, row) in raw.entries("TunnelPortalFacing") {
            if !retained_tubes.contains(row.key.as_ref().unwrap()) {
                patch.lines.insert(line, None);
            }
        }
        for (line, row) in raw.entries("TunnelReverse") {
            let reverse_key = std::str::from_utf8(raw.value(line)).unwrap_or_default();
            if !retained_tubes.contains(row.key.as_ref().unwrap())
                || !retained_tubes.contains(reverse_key)
            {
                patch.lines.insert(line, None);
            }
        }
        // Editor-owned portal underlays use absolute coordinates in both the
        // key and the value. Move them with their tube, or discard backups
        // belonging to clipped tubes instead of restoring unrelated cells.
        for (line, row) in raw.entries("TunnelPortalBackup") {
            let key = row.key.as_deref().unwrap();
            let (owner, _) = key
                .rsplit_once('_')
                .context(tr!(settings.invalid_tunnel_entrance_backup_key))?;
            let (owner, _) = owner
                .rsplit_once('_')
                .context(tr!(settings.invalid_tunnel_entrance_backup_key))?;
            let owner = owner
                .strip_prefix('T')
                .context(tr!(settings.invalid_tunnel_entrance_backup_key))?;
            let bytes = raw.value(line);
            let fields: Vec<_> = bytes.split(|b| *b == b',').collect();
            ensure!(
                matches!(fields.len(), 3 | 6 | 10),
                tr!(settings.invalid_tunnel_entrance_backup_fields)
            );
            let at = [
                u16::try_from(number(fields[0])?)?,
                u16::try_from(number(fields[1])?)?,
            ];
            patch.lines.insert(line, None);
            if retained_tubes.contains(owner)
                && let Some(at) = options.translated(at, delta)
            {
                patch
                    .append
                    .entry("TunnelPortalBackup".into())
                    .or_default()
                    .push((
                        format!("T{owner}_{}_{}", at[0], at[1]),
                        patch_columns(bytes, &[(0, i32::from(at[0])), (1, i32::from(at[1]))])?,
                    ));
            }
        }
        for script in mission::ids(&scratch, Kind::Script) {
            for (line, row) in raw
                .entries(&script)
                .filter(|(_, l)| l.key.as_ref().is_some_and(|k| k.parse::<u32>().is_ok()))
            {
                let f: Vec<_> = raw.value(line).split(|b| *b == b',').collect();
                ensure!(
                    f.len() == 2,
                    tr!(settings.format_script_script_ambiguous, script = script)
                );
                if number(f[0])? != 4 {
                    continue;
                }
                let n = u32::try_from(number(f[1])?)?;
                let at = [(n % 128) as u16, (n / 128) as u16];
                if let Some(next) = options.translated(at, delta).filter(|a| a[0] < 128) {
                    patch.lines.insert(
                        line,
                        Some(patch_columns(
                            raw.value(line),
                            &[(1, i32::from(next[1]) * 128 + i32::from(next[0]))],
                        )?),
                    );
                    summary.references_moved += 1;
                } else {
                    lost(
                        &mut summary,
                        format!("{script}/{}：脚本 4 旧 128 坐标", row.key.as_ref().unwrap()),
                        at,
                        true,
                    )
                    .detail = Some(Box::new(AffectedDetail::ScriptCell {
                        script: script.clone(),
                        key: row.key.clone().unwrap(),
                    }));
                }
            }
        }
        for (line, row) in raw.entries("Actions") {
            let fields: Vec<_> = raw.value(line).split(|b| *b == b',').collect();
            let count = usize::try_from(number(fields[0])?)?;
            ensure!(
                count <= 40
                    && fields.len() == 1 + 8 * count
                    && fields.iter().all(|f| !f.trim_ascii().is_empty()),
                tr!(settings.actions_list_truncated_contains_ambiguous)
            );
            let mut edits = Vec::new();
            let mut changed = false;
            for (index, action) in fields[1..].as_chunks::<8>().0.iter().enumerate() {
                number(action[1])?;
                if number(action[0])? != 40 {
                    continue;
                }
                let mut rect = [0; 4];
                for i in 0..4 {
                    rect[i] = number(action[i + 3])?;
                }
                rect[0] += options.offset[0];
                rect[1] += options.offset[1];
                if rect[0] < 0
                    || rect[1] < 0
                    || rect[2] <= 0
                    || rect[3] <= 0
                    || rect[0] + rect[2] > i32::from(options.width)
                    || rect[1] + rect[3] > i32::from(options.height)
                {
                    lost(
                        &mut summary,
                        format!("Actions/{}：动作 40 可视矩形", row.key.as_ref().unwrap()),
                        [0, 0],
                        true,
                    )
                    .detail = Some(Box::new(AffectedDetail::Viewport {
                        key: row.key.clone().unwrap(),
                    }));
                }
                for (i, value) in rect.iter().enumerate() {
                    edits.push((1 + index * 8 + i + 3, *value));
                }
                changed = true;
                summary.references_moved += 1;
            }
            if changed {
                patch
                    .lines
                    .insert(line, Some(patch_columns(raw.value(line), &edits)?));
            }
        }
    }
    let unchanged = !structural && options.local == Options::from_document(doc).local;
    let bytes = if unchanged {
        source.clone()
    } else {
        raw.patch(&patch.lines, &packs, &patch.append, true)
    };
    let map = map_file::load_from_bytes(bytes.clone())
        .context(tr!(settings.engine_could_not_parse_migrated_map))?;
    let bytes = if clipped_buildings.is_empty() {
        bytes
    } else {
        let mut cropped = MapDocument::new(crate::document::Baseline::parse_with_ares(
            bytes.into(),
            &map,
            reads_ares,
        )?);
        crate::startup_garrison::remove_clipped(&mut cropped, &clipped_buildings)?;
        crate::derelicts::remove_clipped(&mut cropped, &clipped_buildings)?;
        cropped.snapshot().bytes()?
    };
    Ok(Plan {
        summary,
        bytes,
        options,
        identity: (doc.id, doc.state_id),
        source,
    })
}

/// Effective native clipping, shown alongside the raw LocalSize form.
pub fn bounds(doc: &MapDocument) -> PlayfieldBounds {
    PlayfieldBounds::from_map_header(&doc.base.header)
}

#[cfg(test)]
mod tests;
