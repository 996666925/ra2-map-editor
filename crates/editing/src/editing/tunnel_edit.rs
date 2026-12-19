//! Explicit `[Tubes]` route authoring and canvas markers.
use crate::{
    camera::MapCamera,
    document::{Cell, MapDocument, Target, TerrainValue, Value, cell_line},
    editing::{Editor, Tool},
    i18n::tr,
    map::MapScene,
};
use anyhow::{Context, Result, ensure};
use eframe::egui::{self, Color32, Stroke};
use ra2_map_assets::{catalog::TerrainBrush, terrain_library::TerrainCategory};
use std::collections::{BTreeMap, BTreeSet};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

const MAX_PATH_STEPS: usize = 99;
const PORTAL_BACKUP_SECTION: &str = "TunnelPortalBackup";
const PORTAL_FACING_SECTION: &str = "TunnelPortalFacing";
const REVERSE_SECTION: &str = "TunnelReverse";
const DIRECTIONS: [(i32, i32); 8] = [
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
];
const DIRECTION_NAMES: [&str; 8] = [
    crate::i18n::source!(terrain.north),
    crate::i18n::source!(terrain.northeast),
    crate::i18n::source!(terrain.east),
    crate::i18n::source!(terrain.southeast),
    crate::i18n::source!(terrain.south),
    crate::i18n::source!(terrain.southwest),
    crate::i18n::source!(terrain.west),
    crate::i18n::source!(terrain.northwest),
];

#[derive(Clone, Debug)]
struct TunnelRecord {
    target: Target,
    key: String,
    entry: Cell,
    exit: Cell,
    direction: i32,
    exit_facing: Option<u8>,
    reverse: Option<(Target, String)>,
    steps: Vec<i32>,
    error: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct TunnelEdit {
    selected: Option<Target>,
    draft: Option<TunnelDraft>,
    auto_art: bool,
    art_family: Option<u16>,
    change_id: String,
}

#[derive(Clone, PartialEq, Eq)]
struct TunnelDraft {
    interaction_id: String,
    replace: Option<Target>,
    points: Vec<Cell>,
    direction: u8,
}

/// Private candidate handoff: identity, complete state and mutation generation.
/// The generation prevents clearing a draft which changed and then changed back.
#[derive(Clone)]
pub(crate) struct TunnelDraftCompletion {
    document: u64,
    original: TunnelEdit,
    key: Option<String>,
    route: Option<Vec<u8>>,
    facing: Option<Vec<u8>>,
}

impl TunnelDraftCompletion {
    pub(crate) fn bind_result(&mut self, result: &serde_json::Value) -> Result<()> {
        let key = result["result"]["key"]
            .as_str()
            .context("Missing prepared tunnel key")?;
        let draft = self
            .original
            .draft
            .as_ref()
            .context("Missing captured tunnel draft")?;
        let steps = draft_steps(&draft.points)?;
        self.key = Some(key.to_owned());
        // Derive the expected publication from the captured draft, rather than
        // accepting a later operation's overwrite in the same candidate batch.
        self.route = Some(serialize(
            draft.points[0],
            *draft.points.last().unwrap(),
            steps[0] as u8,
            &steps,
        ));
        self.facing = Some(draft.direction.to_string().into_bytes());
        Ok(())
    }

    /// A stale handoff never blocks an otherwise valid immutable candidate.
    /// It merely preserves the user's current draft instead of completing it.
    pub(crate) fn complete(
        &self,
        doc: &MapDocument,
        current: &mut TunnelEdit,
    ) -> serde_json::Value {
        let key = self.key.as_deref();
        let target = key
            .and_then(|key| keyed(doc, key).ok())
            .map(|row| row.target);
        let unchanged = doc.id == self.document && current == &self.original;
        let published = key.is_some_and(|key| {
            doc.ini_value("Tubes", key) == self.route
                && doc.ini_value(PORTAL_FACING_SECTION, key) == self.facing
        }) && target.is_some();
        let completed = unchanged && published;
        if completed {
            current.selected = target;
            current.draft = None;
            current.change_id = ra2_map_mcp::identity("tunnel-change");
        }
        serde_json::json!({"source_draft_id":self.original.draft.as_ref().map(|d|&d.interaction_id),
            "key":key,"completed":completed,"reason":if completed {"published_exact_draft"} else if !unchanged {"draft_changed_or_replaced"} else {"route_changed_in_descendant"}})
    }
}

#[derive(Clone, Debug)]
struct PortalPiece {
    tile_id: u16,
    anchor_subtile: u8,
}

#[derive(Clone, Debug)]
struct TunnelArtFamily {
    group_id: u16,
    name: String,
    x_axis: PortalPiece,
    y_axis: PortalPiece,
}

#[derive(Clone)]
struct PortalTerrainBackup {
    target: Target,
    cell: Cell,
    terrain: Option<TerrainValue>,
    placed: Option<TerrainValue>,
}

struct RouteResult {
    target: Target,
    replacing: bool,
    art_warning: Option<String>,
    has_art: bool,
}
fn apply_route(
    doc: &mut MapDocument,
    scene: &MapScene,
    draft: TunnelDraft,
    encoded: Option<Vec<u8>>,
    auto_art: bool,
    art_family: Option<u16>,
) -> Result<RouteResult> {
    let direction_only = encoded.is_some();
    let replacing = draft.replace.is_some();
    let steps = draft_steps(&draft.points)?;
    let entry = *draft
        .points
        .first()
        .context(tr!(terrain.draw_entrance_first))?;
    let exit = *draft.points.last().context(tr!(terrain.draw_exit_first))?;
    ensure!(
        exit != [0, 0],
        "{}",
        tr!(terrain.tunnel_exit_cannot_map_coordinate_0)
    );
    let source_doc = &*doc;
    let target = match draft.replace.clone() {
        Some(target) => target,
        None => Target::IniNew("Tubes".into(), next_key(source_doc, None)?),
    };
    let replaced_tunnel = rows(source_doc)
        .into_iter()
        .find(|row| row.target == target);
    let previous_reverse = replaced_tunnel
        .as_ref()
        .and_then(|row| row.reverse.as_ref());
    let physical = physical_rows(source_doc);
    let foreign = |row: &&TunnelRecord| {
        row.target != target && previous_reverse.is_none_or(|(reverse, _)| row.target != *reverse)
    };
    ensure!(
        !physical
            .iter()
            .filter(foreign)
            .any(|row| row.entry == entry),
        "{}",
        tr!(terrain.another_tunnel_starts_cell)
    );
    ensure!(
        !replacing || replaced_tunnel.is_some(),
        "{}",
        tr!(terrain.selected_tunnel_no_longer_exists_select)
    );
    let mut placement_doc = source_doc.fork();
    if let Some(tunnel) = &replaced_tunnel {
        restore_portal_backups(&mut placement_doc, scene, tunnel)?;
    }
    let art_families = tunnel_art_families(scene);
    let art_result = if auto_art {
        // Changing facing should retain the portal's existing road/dirt
        // family even if the panel currently defaults to another family.
        let existing_family = if direction_only {
            source_doc.terrain(entry).and_then(|terrain| {
                art_families.iter().find(|family| {
                    [&family.x_axis, &family.y_axis].iter().any(|piece| {
                        portal_brush(scene, piece).is_ok_and(|brush| brush.raw == terrain.tile)
                    })
                })
            })
        } else {
            None
        };
        existing_family
            .or_else(|| {
                art_family.and_then(|group_id| {
                    art_families
                        .iter()
                        .find(|family| family.group_id == group_id)
                })
            })
            .or_else(|| art_families.first())
            .map(|family| {
                tunnel_portal_edits(
                    &placement_doc,
                    scene,
                    family,
                    &draft.points,
                    draft.direction,
                )
                .map_err(|error| error.to_string())
            })
    } else {
        None
    };
    let (art_edits, art_warning) = match art_result {
        Some(Ok(edits)) => (edits, None),
        Some(Err(error)) => (Vec::new(), Some(error)),
        None if auto_art => (
            Vec::new(),
            Some(tr!(terrain.theater_no_tunnel_entrance_terrain).to_owned()),
        ),
        None => (Vec::new(), None),
    };
    if direction_only && let Some(warning) = &art_warning {
        anyhow::bail!("{warning}");
    }
    let art_backups: Vec<_> = art_edits
        .iter()
        .map(|(cell, placed)| {
            (
                *cell,
                ra2_map_scene::terrain_tools::value(&placement_doc, scene, *cell),
                *placed,
            )
        })
        .collect();
    let encoded = encoded.unwrap_or_else(|| serialize(entry, exit, steps[0] as u8, &steps));
    let tunnel_key = match &target {
        Target::IniLine(_) => replaced_tunnel.as_ref().unwrap().key.clone(),
        Target::IniNew(_, key) => key.clone(),
        _ => unreachable!("tunnel targets are INI entries"),
    };
    let reverse = if direction_only {
        previous_reverse.cloned()
    } else {
        ensure!(
            entry != exit,
            "{}",
            tr!(terrain.tunnel_entrance_exit_different_cells)
        );
        if let Some(exit_row) = physical
            .iter()
            .filter(foreign)
            .rev()
            .find(|row| row.entry == exit)
        {
            // Native direction-8 admission reads the exit Cell's [Tubes]
            // record (Unit 0x0073F218, Infantry 0x0051BFFD).
            ensure!(
                admits_exit(exit_row),
                "{}",
                tr!(terrain.exit_cell_invalid_tunnel_record)
            );
            None
        } else if let Some(reverse) = previous_reverse {
            Some(reverse.clone())
        } else {
            let key = next_key(source_doc, Some(&tunnel_key))?;
            Some((Target::IniNew("Tubes".into(), key.clone()), key))
        }
    };

    doc.atomic(|doc| {
        if let Some(tunnel) = &replaced_tunnel {
            restore_portal_backups(doc, scene, tunnel)?;
        }
        for &cell in &draft.points {
            doc.check_cell(cell)
                .map_err(|_| anyhow::anyhow!(tr!(terrain.path_cell_outside_available_map_area)))?;
        }
        doc.set(target.clone(), Some(Value::Ini(encoded)))?;
        if !direction_only {
            if let Some((reverse_target, key)) = &reverse {
                let back: Vec<_> = reverse_steps(&steps).collect();
                doc.set(
                    reverse_target.clone(),
                    Some(Value::Ini(serialize(exit, entry, back[0] as u8, &back))),
                )?;
                doc.set_ini(REVERSE_SECTION, &tunnel_key, Some(key.as_bytes().to_vec()))?;
            } else {
                if let Some((reverse_target, _)) = previous_reverse {
                    doc.set(reverse_target.clone(), None)?;
                }
                doc.set_ini(REVERSE_SECTION, &tunnel_key, None)?;
            }
        }
        if !direction_only && let Some(tunnel) = &replaced_tunnel {
            check_exit_dependencies(&physical, &physical_rows(doc), tunnel)?;
        }
        doc.set_ini(
            PORTAL_FACING_SECTION,
            &tunnel_key,
            Some(draft.direction.to_string().into_bytes()),
        )?;
        for (cell, terrain) in &art_edits {
            doc.set(Target::Terrain(*cell), Some(Value::Terrain(*terrain)))?;
        }
        for (cell, terrain, placed) in &art_backups {
            let key = portal_backup_key(
                match &target {
                    Target::IniLine(_) => replaced_tunnel
                        .as_ref()
                        .map_or("0", |tunnel| tunnel.key.as_str()),
                    Target::IniNew(_, key) => key,
                    _ => unreachable!("tunnel targets are INI entries"),
                },
                *cell,
            );
            doc.set_ini(
                PORTAL_BACKUP_SECTION,
                &key,
                Some(serialize_portal_backup(*cell, *terrain, *placed)),
            )?;
        }
        Ok(())
    })?;
    Ok(RouteResult {
        target,
        replacing,
        art_warning,
        has_art: !art_edits.is_empty(),
    })
}

fn update_facing(
    doc: &mut MapDocument,
    scene: &MapScene,
    target: Target,
    direction: u8,
    auto_art: bool,
    art_family: Option<u16>,
) -> Result<()> {
    let value = doc.value(&target).context(tr!(terrain.select_tunnel))?;
    let Value::Ini(bytes) = value else {
        anyhow::bail!(tr!(terrain.invalid_tunnel_record_target))
    };
    let tunnel = rows(doc)
        .into_iter()
        .find(|row| row.target == target)
        .context(tr!(terrain.select_tunnel))?;
    // The record is attached to the ENTRY cell. Its direction gates
    // ordinary entry, so changing exit artwork must not rotate it.
    let encoded = bytes;
    let points = route(tunnel.entry, &tunnel.steps);
    // Imported records can have a path end different from their exit or a
    // zero-length automatic shell. Preserve those raw records verbatim.
    if auto_art
        && !tunnel_art_families(scene).is_empty()
        && tunnel.error.is_none()
        && points.len() >= 2
        && points.last() == Some(&tunnel.exit)
    {
        apply_route(
            doc,
            scene,
            TunnelDraft {
                interaction_id: ra2_map_mcp::identity("interaction"),
                replace: Some(target),
                points,
                direction,
            },
            Some(encoded),
            auto_art,
            art_family,
        )
        .map(|_| ())
    } else {
        doc.atomic(|doc| {
            doc.set(target, Some(Value::Ini(encoded)))?;
            doc.set_ini(
                PORTAL_FACING_SECTION,
                &tunnel.key,
                Some(direction.to_string().into_bytes()),
            )
        })?;
        Ok(())
    }
}

fn keyed(doc: &MapDocument, key: &str) -> Result<TunnelRecord> {
    let entries = rows(doc)
        .into_iter()
        .filter(|r| r.key == key)
        .collect::<Vec<_>>();
    ensure!(
        entries.len() == 1,
        "Tunnel key is absent or ambiguous; query tunnels"
    );
    Ok(entries.into_iter().next().unwrap())
}
pub(crate) fn author(
    doc: &mut MapDocument,
    scene: &MapScene,
    points: Vec<Cell>,
    replace_key: Option<&str>,
    exit_facing: u8,
    auto_art: bool,
    art_family: Option<u16>,
) -> Result<serde_json::Value> {
    ensure!(exit_facing < 8, "Tunnel facing must be 0..7");
    ensure!(
        (2..=100).contains(&points.len()),
        "Tunnel needs 2..100 path vertices"
    );
    for &at in &points {
        doc.check_cell(at)?;
    }
    let mut interpolated = vec![points[0]];
    for pair in points.windows(2) {
        interpolated.extend(cell_line(pair[0], pair[1]).into_iter().skip(1));
        ensure!(
            interpolated.len() <= MAX_PATH_STEPS + 1,
            "Tunnel exceeds 99 path steps"
        );
    }
    if let Some(family) = art_family {
        ensure!(
            tunnel_art_families(scene)
                .iter()
                .any(|f| f.group_id == family),
            "Unknown tunnel art family"
        );
    }
    let replace = replace_key
        .map(|key| keyed(doc, key).map(|r| r.target))
        .transpose()?;
    let result = apply_route(
        doc,
        scene,
        TunnelDraft {
            interaction_id: ra2_map_mcp::identity("interaction"),
            replace,
            points: interpolated,
            direction: exit_facing,
        },
        None,
        auto_art,
        art_family,
    )?;
    let key = rows(doc)
        .into_iter()
        .find(|r| r.target == result.target)
        .context("Created tunnel is not visible")?
        .key;
    Ok(serde_json::json!({"key":key,"art_warning":result.art_warning,"has_art":result.has_art}))
}
pub(crate) fn facing(
    doc: &mut MapDocument,
    scene: &MapScene,
    key: &str,
    direction: u8,
    auto_art: bool,
    art_family: Option<u16>,
) -> Result<()> {
    ensure!(direction < 8, "Tunnel facing must be 0..7");
    if let Some(family) = art_family {
        ensure!(
            tunnel_art_families(scene)
                .iter()
                .any(|f| f.group_id == family),
            "Unknown tunnel art family"
        );
    }
    let target = keyed(doc, key)?.target;
    update_facing(doc, scene, target, direction, auto_art, art_family)
}
pub(crate) fn delete(
    doc: &mut MapDocument,
    scene: &MapScene,
    key: &str,
    remove_reciprocal: bool,
) -> Result<()> {
    let selected = keyed(doc, key)?;
    let tunnels = rows(doc);
    let reciprocal = if remove_reciprocal {
        Some(
            reciprocal_tunnel(&tunnels, &selected)
                .context("No unambiguous imported reciprocal tunnel")?,
        )
    } else {
        None
    };
    delete_tunnel(doc, scene, &selected, reciprocal)
}
pub(crate) fn query(doc: &MapDocument) -> Vec<serde_json::Value> {
    rows(doc).iter().map(|r|serde_json::json!({"key":r.key,"entry":r.entry,"exit":r.exit,"entry_direction":r.direction,"exit_facing":r.exit_facing,"steps":r.steps,"path":route(r.entry,&r.steps),"generated_reverse_key":r.reverse.as_ref().map(|(_,key)|key),"error":r.error,"raw_bytes":doc.ini_value("Tubes",&r.key)})).collect()
}
pub(crate) fn art_families(scene: &MapScene) -> Vec<serde_json::Value> {
    tunnel_art_families(scene).iter().map(|f|serde_json::json!({"id":f.group_id,"name":f.name,"x_tile":f.x_axis.tile_id,"y_tile":f.y_axis.tile_id})).collect()
}
pub(crate) fn value_cells(value: &[u8]) -> BTreeSet<Cell> {
    let row = parse_record(
        Target::IniNew("Tubes".into(), String::new()),
        String::new(),
        value,
    );
    if row.error.is_some() {
        return BTreeSet::new();
    }
    let mut cells = route(row.entry, &row.steps)
        .into_iter()
        .collect::<BTreeSet<_>>();
    cells.extend([row.entry, row.exit]);
    cells
}

impl Default for TunnelEdit {
    fn default() -> Self {
        Self {
            selected: None,
            draft: None,
            auto_art: true,
            art_family: None,
            change_id: ra2_map_mcp::identity("tunnel-change"),
        }
    }
}

fn portal_anchor(scene: &MapScene, tile_id: u16, width: u16, height: u16) -> Option<u8> {
    let template = scene.palette.templates.get(&(tile_id, 0))?;
    let tunnel_cells: Vec<_> = template
        .cells
        .iter()
        .enumerate()
        .filter_map(|(index, cell)| cell.filter(|cell| cell.terrain == 5).map(|_| index as u8))
        .collect();
    if !tunnel_cells.is_empty() {
        return tunnel_cells.get(tunnel_cells.len() / 2).copied();
    }
    // Stock temperate/dirt arches put Railroad/Rock (TMP 6/7) on the
    // wall, and Road (11/12) just in front of it. Rock cannot be a tube
    // endpoint: the ordinary drive into the entry and out of the exit
    // still go through the land's speed/passability checks.
    let wall_cells: Vec<_> = template
        .cells
        .iter()
        .enumerate()
        .filter_map(|(index, cell)| {
            cell.filter(|cell| matches!(cell.terrain, 6 | 7))
                .map(|_| index as u8)
        })
        .collect();
    if let Some(&wall) = wall_cells.get(wall_cells.len() / 2) {
        let (wx, wy) = (u16::from(wall) % width, u16::from(wall) / width);
        if let Some(road) = template
            .cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.is_some_and(|cell| matches!(cell.terrain, 11 | 12)))
            .min_by_key(|(index, _)| {
                let index = *index as u16;
                (index % width).abs_diff(wx) + (index / width).abs_diff(wy)
            })
            .and_then(|(index, _)| u8::try_from(index).ok())
        {
            return Some(road);
        }
    }
    // Keep a sensible fallback for custom theaters that only encode the
    // mouth visually without one of the stock land types.
    let center_x = (width - 1) / 2;
    let center_y = (height - 1) / 2;
    (0..template.cells.len())
        .filter(|&index| {
            template.cells[index].is_some_and(|cell| {
                use vera20k_core::rules::terrain_rules::{LandType, tmp_terrain_to_land_type};
                !matches!(
                    tmp_terrain_to_land_type(cell.terrain),
                    LandType::Water | LandType::Rock | LandType::Wall
                )
            })
        })
        .min_by_key(|&index| {
            let x = index as u16 % width;
            let y = index as u16 / width;
            x.abs_diff(center_x) + y.abs_diff(center_y)
        })
        .and_then(|index| u8::try_from(index).ok())
}

fn tunnel_art_families(scene: &MapScene) -> Vec<TunnelArtFamily> {
    let mut groups = BTreeMap::<u16, (String, Vec<u16>)>::new();
    for (&tile_id, group) in &scene.palette.groups {
        if group.category == TerrainCategory::Tunnel {
            let entry = groups
                .entry(group.id)
                .or_insert_with(|| (group.name.clone(), Vec::new()));
            entry.1.push(tile_id);
        }
    }
    let mut families = Vec::new();
    for (group_id, (name, mut tiles)) in groups {
        tiles.sort_unstable();
        tiles.dedup();
        let mut x_axis = None;
        let mut y_axis = None;
        for tile_id in tiles {
            let Some(template) = scene.palette.templates.get(&(tile_id, 0)) else {
                continue;
            };
            let Some(anchor_subtile) =
                portal_anchor(scene, tile_id, template.width, template.height)
            else {
                continue;
            };
            let piece = PortalPiece {
                tile_id,
                anchor_subtile,
            };
            match (template.width, template.height) {
                (4, 3) => x_axis = Some(piece),
                (3, 4) => y_axis = Some(piece),
                _ => {}
            }
        }
        if let (Some(x_axis), Some(y_axis)) = (x_axis, y_axis) {
            families.push(TunnelArtFamily {
                group_id,
                name,
                x_axis,
                y_axis,
            });
        }
    }
    families.sort_by_key(|family| {
        (
            family.name.to_ascii_lowercase().contains("dirt"),
            family.group_id,
        )
    });
    families
}

fn tunnel_cardinal(direction: u8) -> u8 {
    let direction = direction & 7;
    if direction.is_multiple_of(2) {
        direction
    } else {
        direction.wrapping_add(1) & 7
    }
}

fn exit_facing(tunnel: &TunnelRecord) -> Option<u8> {
    tunnel
        .exit_facing
        .or_else(|| tunnel.steps.last().map(|step| (step & 7) as u8))
        .or_else(|| {
            u8::try_from(tunnel.direction)
                .ok()
                .filter(|&direction| direction < 8)
        })
}

fn portal_piece_for_facing(family: &TunnelArtFamily, direction: u8) -> &PortalPiece {
    match tunnel_cardinal(direction) {
        // The 3x4 TMP is the north/east-facing artwork; the 4x3 TMP faces
        // south/west. These are opposite directional pieces, not axis labels.
        0 | 2 => &family.y_axis,
        4 | 6 => &family.x_axis,
        _ => unreachable!("tunnel_cardinal returns a cardinal direction"),
    }
}

fn portal_brush<'a>(scene: &'a MapScene, piece: &PortalPiece) -> Result<&'a TerrainBrush> {
    scene
        .brushes
        .iter()
        .find(|brush| {
            brush.key.tile_id == piece.tile_id
                && brush.key.sub_tile == piece.anchor_subtile
                && brush.key.variant == 0
        })
        .context(tr!(terrain.tunnel_entrance_terrain_did_not_load))
}

fn tunnel_portal_edits(
    doc: &MapDocument,
    scene: &MapScene,
    family: &TunnelArtFamily,
    points: &[Cell],
    exit_direction: u8,
) -> Result<Vec<(Cell, TerrainValue)>> {
    let entry = *points.first().context(tr!(terrain.draw_entrance_first))?;
    let exit = *points.last().context(tr!(terrain.draw_exit_first))?;
    let steps = draft_steps(points)?;
    let entry_facing = (steps[0] as u8).wrapping_add(4) & 7;
    let endpoints = [
        (entry, portal_piece_for_facing(family, entry_facing)),
        (exit, portal_piece_for_facing(family, exit_direction)),
    ];
    let mut edits = BTreeMap::new();
    let mut occupied = BTreeSet::new();
    let other_portals: BTreeSet<_> = doc
        .ini_entries(PORTAL_BACKUP_SECTION)
        .into_iter()
        .filter_map(|(target, _, bytes)| parse_portal_backup(target, &bytes).ok())
        .map(|backup| backup.cell)
        .collect();
    let object_cells: BTreeSet<_> = doc
        .record_iter()
        .filter(|(_, record)| !matches!(record.section.as_str(), "Waypoints" | "Smudge"))
        .flat_map(|(_, record)| {
            ra2_map_scene::placement::footprint(scene, record)
                .unwrap_or_else(|_| record.cell().into_iter().collect())
        })
        .collect();
    for (cell, piece) in endpoints {
        let brush = portal_brush(scene, piece)?;
        for (at, value) in
            ra2_map_scene::terrain_tools::template_placement(doc, scene, brush, cell, None)?
        {
            ensure!(
                occupied.insert(at),
                tr!(terrain.tunnel_ends_too_close_together_their)
            );
            ensure!(
                !other_portals.contains(&at),
                "{}",
                tr!(terrain.portal_overlaps_another_tunnel_portal)
            );
            ensure!(
                doc.overlay(at).0 == NO_OVERLAY_ID && !object_cells.contains(&at),
                tr!(terrain.tunnel_entrance_terrain_cover_existing)
            );
            edits.insert(at, value);
        }
    }
    Ok(edits.into_iter().collect())
}

fn portal_backup_key(tunnel_key: &str, cell: Cell) -> String {
    format!("T{tunnel_key}_{}_{}", cell[0], cell[1])
}

fn portal_backup_owner(key: &str) -> Option<&str> {
    let (key, _) = key.rsplit_once('_')?;
    let (key, _) = key.rsplit_once('_')?;
    key.strip_prefix('T')
}

fn parse_portal_backup(target: Target, bytes: &[u8]) -> Result<PortalTerrainBackup> {
    let fields: Vec<_> = std::str::from_utf8(bytes)?.split(',').collect();
    ensure!(
        matches!(fields.len(), 3 | 6 | 10),
        tr!(terrain.invalid_tunnel_entrance_terrain_backup)
    );
    let cell = [fields[0].parse::<u16>()?, fields[1].parse::<u16>()?];
    let terrain = if fields.len() == 3 && fields[2] == "-1" {
        ensure!(
            fields.len() == 3,
            tr!(terrain.invalid_backup_empty_tunnel_entrance_cell)
        );
        None
    } else {
        ensure!(
            matches!(fields.len(), 6 | 10),
            tr!(terrain.incomplete_tunnel_entrance_terrain_backup)
        );
        Some(TerrainValue {
            tile: fields[2].parse()?,
            sub: fields[3].parse()?,
            level: fields[4].parse()?,
            ice: fields[5].parse()?,
        })
    };
    Ok(PortalTerrainBackup {
        target,
        cell,
        terrain,
        placed: if fields.len() == 10 {
            Some(TerrainValue {
                tile: fields[6].parse()?,
                sub: fields[7].parse()?,
                level: fields[8].parse()?,
                ice: fields[9].parse()?,
            })
        } else {
            None
        },
    })
}

fn serialize_portal_backup(cell: Cell, terrain: TerrainValue, placed: TerrainValue) -> Vec<u8> {
    let mut fields = vec![cell[0].to_string(), cell[1].to_string()];
    for value in [terrain, placed] {
        fields.extend([
            value.tile.to_string(),
            value.sub.to_string(),
            value.level.to_string(),
            value.ice.to_string(),
        ]);
    }
    fields.join(",").into_bytes()
}

fn restore_portal_backups(
    doc: &mut MapDocument,
    scene: &MapScene,
    tunnel: &TunnelRecord,
) -> Result<()> {
    let backups: Vec<_> = doc
        .ini_entries(PORTAL_BACKUP_SECTION)
        .into_iter()
        .filter(|(_, key, _)| portal_backup_owner(key) == Some(tunnel.key.as_str()))
        .map(|(target, _, bytes)| parse_portal_backup(target, &bytes))
        .collect::<Result<_>>()?;
    if !backups.is_empty() {
        for backup in backups {
            // Restore only cells that still contain our stamp. A manual edit
            // made after authoring the portal belongs to the user.
            if backup.placed.map_or_else(
                || is_portal_cell(doc, scene, backup.cell),
                |placed| doc.terrain(backup.cell) == Some(placed),
            ) {
                let terrain = backup.terrain.unwrap_or_else(|| clear_terrain(scene));
                doc.set(Target::Terrain(backup.cell), Some(Value::Terrain(terrain)))?;
            }
            doc.set(backup.target, None)?;
        }
        return Ok(());
    }

    // Maps saved before portal backups existed can still remove editor-stamped
    // tunnel TMP cells. Their former terrain is unknowable, so restore clear
    // ground while preserving height and ice.
    let Some(clear_tile) = scene
        .palette
        .tile_ids
        .and_then(|ids| u16::try_from(ids.clear).ok())
        .and_then(|clear| scene.catalog.raw_tiles.get(&clear).copied())
    else {
        return Ok(());
    };
    if tunnel.error.is_some() || tunnel.steps.is_empty() {
        return Ok(());
    }
    let endpoints = [tunnel.entry, tunnel.exit];
    let families = tunnel_art_families(scene);
    for cell in endpoints {
        let mut stamped_cells = BTreeSet::new();
        for family in &families {
            for piece in [&family.x_axis, &family.y_axis] {
                let Ok(default_brush) = portal_brush(scene, piece) else {
                    continue;
                };
                // Pre-fix versions anchored on the wall instead of its road.
                // Use the actual stamped subtile when removing that artwork.
                let brush = doc
                    .terrain(cell)
                    .filter(|terrain| terrain.tile == default_brush.raw)
                    .and_then(|terrain| {
                        scene.brushes.iter().find(|brush| {
                            brush.key.tile_id == piece.tile_id
                                && brush.key.sub_tile == terrain.sub
                                && brush.key.variant == 0
                        })
                    })
                    .unwrap_or(default_brush);
                let Ok(placement) =
                    ra2_map_scene::terrain_tools::template_placement(doc, scene, brush, cell, None)
                else {
                    continue;
                };
                // Check the entire template, including subtiles, before clearing
                // legacy art. Direction may have changed since it was stamped.
                if !placement
                    .iter()
                    .all(|(at, value)| doc.terrain(*at) == Some(*value))
                {
                    continue;
                }
                for (at, _) in placement {
                    if let Some(current) = doc.terrain(at)
                        && current.tile == brush.raw
                    {
                        stamped_cells.insert(at);
                    }
                }
            }
        }
        for at in stamped_cells {
            if let Some(current) = doc.terrain(at) {
                doc.set(
                    Target::Terrain(at),
                    Some(Value::Terrain(TerrainValue {
                        tile: clear_tile,
                        sub: 0,
                        ..current
                    })),
                )?;
            }
        }
    }
    Ok(())
}

fn clear_terrain(scene: &MapScene) -> TerrainValue {
    TerrainValue {
        tile: scene
            .palette
            .tile_ids
            .and_then(|ids| u16::try_from(ids.clear).ok())
            .and_then(|id| scene.catalog.raw_tiles.get(&id).copied())
            .unwrap_or(0),
        sub: 0,
        level: scene.source.header.level as u8,
        ice: 0,
    }
}

fn is_portal_cell(doc: &MapDocument, scene: &MapScene, at: Cell) -> bool {
    doc.terrain(at).is_some_and(|value| {
        tunnel_art_families(scene).iter().any(|family| {
            [&family.x_axis, &family.y_axis]
                .iter()
                .any(|piece| portal_brush(scene, piece).is_ok_and(|brush| brush.raw == value.tile))
        })
    })
}

fn parse_record(target: Target, key: String, bytes: &[u8]) -> TunnelRecord {
    let mut row = TunnelRecord {
        target,
        key,
        entry: [0, 0],
        exit: [0, 0],
        direction: 0,
        exit_facing: None,
        reverse: None,
        steps: Vec::new(),
        error: None,
    };
    let parsed = (|| -> Result<()> {
        let text = std::str::from_utf8(bytes).context(tr!(terrain.tunnel_record_not_utf_8))?;
        let fields: Vec<_> = text.split(',').map(str::trim).collect();
        ensure!(
            fields.len() >= 6,
            "{}",
            tr!(terrain.tunnel_record_missing_path_terminator)
        );
        let number = |index: usize| -> Result<i32> {
            fields
                .get(index)
                .context(tr!(terrain.tunnel_record_too_few_fields))?
                .parse::<i32>()
                .context(tr!(terrain.tunnel_record_fields_integers))
        };
        row.entry = [
            u16::try_from(number(0)?).context(tr!(terrain.entrance_x_coordinate_out_range))?,
            u16::try_from(number(1)?).context(tr!(terrain.entrance_y_coordinate_out_range))?,
        ];
        row.direction = number(2)?;
        row.exit = [
            u16::try_from(number(3)?).context(tr!(terrain.exit_x_coordinate_out_range))?,
            u16::try_from(number(4)?).context(tr!(terrain.exit_y_coordinate_out_range))?,
        ];
        let mut terminated = false;
        for (slot, field) in fields.iter().skip(5).take(100).enumerate() {
            let step = field
                .parse::<i32>()
                .context(tr!(terrain.path_steps_integers))?;
            if step == -1 {
                terminated = true;
                break;
            }
            // The engine's 100-iteration reader retains the first 99 steps.
            if slot == 99 {
                terminated = true;
                break;
            }
            row.steps.push(step);
        }
        ensure!(
            terminated,
            "{}",
            tr!(terrain.tunnel_path_missing_1_terminator)
        );
        Ok(())
    })();
    if parsed.is_err() {
        row.error = Some(tr!(terrain.tunnel_record_invalid_entrance_exit_path).into());
    }
    row
}

fn physical_rows(doc: &MapDocument) -> Vec<TunnelRecord> {
    doc.ini_entries("Tubes")
        .into_iter()
        .map(|(target, key, value)| {
            let facing = doc
                .ini_value(PORTAL_FACING_SECTION, &key)
                .and_then(|bytes| std::str::from_utf8(&bytes).ok()?.parse::<u8>().ok())
                .filter(|&facing| facing < 8);
            let mut tunnel = parse_record(target, key, &value);
            tunnel.exit_facing = facing;
            tunnel
        })
        .collect()
}

fn rows(doc: &MapDocument) -> Vec<TunnelRecord> {
    let mut entries = physical_rows(doc);
    let mut by_key = BTreeMap::new();
    for row in &entries {
        by_key
            .entry(row.key.as_str())
            .and_modify(|unique| *unique = None)
            .or_insert(Some(row));
    }
    let metadata = doc.ini_fields(REVERSE_SECTION);
    let mut claims = BTreeMap::<_, Vec<_>>::new();
    for (key, reverse_key) in &metadata {
        let Ok(reverse_key) = std::str::from_utf8(reverse_key) else {
            continue;
        };
        let (Some(Some(row)), Some(Some(reverse))) =
            (by_key.get(key.as_str()), by_key.get(reverse_key))
        else {
            continue;
        };
        // Only pair an exact, unambiguous generated counterpart. An edited
        // or imported record must remain visible and independently editable.
        if admits_exit(row)
            && admits_exit(reverse)
            && reverse.entry == row.exit
            && reverse.exit == row.entry
            && row.steps.iter().all(|step| (0..8).contains(step))
            && route(row.entry, &row.steps).last() == Some(&row.exit)
            && reverse.steps.first() == Some(&reverse.direction)
            && reverse.steps.iter().copied().eq(reverse_steps(&row.steps))
            && !metadata.contains_key(reverse_key)
        {
            claims
                .entry(reverse.target.clone())
                .or_default()
                .push((row, reverse));
        }
    }
    let mut companions = BTreeMap::new();
    let mut hidden = BTreeSet::new();
    for (target, claims) in claims {
        if let [(row, reverse)] = claims.as_slice() {
            companions.insert(row.target.clone(), (target.clone(), reverse.key.clone()));
            hidden.insert(target);
        }
    }
    entries.retain(|row| !hidden.contains(&row.target));
    for row in &mut entries {
        row.reverse = companions.remove(&row.target);
    }
    entries
}

fn reverse_steps(steps: &[i32]) -> impl Iterator<Item = i32> + '_ {
    steps.iter().rev().map(|step| (step & 7) ^ 4)
}

fn admits_exit(tunnel: &TunnelRecord) -> bool {
    tunnel.error.is_none() && tunnel.entry != tunnel.exit && tunnel.exit != [0, 0]
}

/// The engine uses the last record at a cell for direction-8 exit admission.
/// A route may share that record with another tunnel, including on old maps.
fn check_exit_dependencies(
    before: &[TunnelRecord],
    after: &[TunnelRecord],
    edited: &TunnelRecord,
) -> Result<()> {
    let portal_at = |rows: &[TunnelRecord], cell| {
        rows.iter()
            .rev()
            .find(|row| row.entry == cell)
            .is_some_and(admits_exit)
    };
    let cells = [
        Some(edited.entry),
        edited.reverse.as_ref().map(|_| edited.exit),
    ];
    for cell in cells.into_iter().flatten() {
        if !portal_at(before, cell) || portal_at(after, cell) {
            continue;
        }
        if let Some(dependent) = after
            .iter()
            .find(|row| admits_exit(row) && row.exit == cell)
        {
            anyhow::bail!(
                "{}",
                tr!(
                    terrain.block_exit_tunnel_tunnel_redraw_delete,
                    tunnel = dependent.key
                )
            );
        }
    }
    Ok(())
}

/// Imported reciprocal records remain separate in the list. Offer an explicit
/// pair removal when both mouths have a single visible, unowned record.
fn reciprocal_tunnel<'a>(
    tunnels: &'a [TunnelRecord],
    selected: &TunnelRecord,
) -> Option<&'a TunnelRecord> {
    if selected.reverse.is_some() || !admits_exit(selected) {
        return None;
    }
    let mut at_mouths = tunnels.iter().filter(|row| {
        row.target != selected.target && (row.entry == selected.entry || row.entry == selected.exit)
    });
    let other = at_mouths.next()?;
    (at_mouths.next().is_none()
        && other.reverse.is_none()
        && admits_exit(other)
        && other.entry == selected.exit
        && other.exit == selected.entry)
        .then_some(other)
}

fn delete_tunnel(
    doc: &mut MapDocument,
    scene: &MapScene,
    tunnel: &TunnelRecord,
    reciprocal: Option<&TunnelRecord>,
) -> Result<()> {
    let before = physical_rows(doc);
    let selection = || std::iter::once(tunnel).chain(reciprocal);
    doc.atomic(|doc| {
        for row in selection() {
            restore_portal_backups(doc, scene, row)?;
            doc.set_ini(PORTAL_FACING_SECTION, &row.key, None)?;
            doc.set_ini(REVERSE_SECTION, &row.key, None)?;
            if let Some((target, _)) = &row.reverse {
                doc.set(target.clone(), None)?;
            }
            doc.set(row.target.clone(), None)?;
        }
        let after = physical_rows(doc);
        for row in selection() {
            check_exit_dependencies(&before, &after, row)?;
        }
        Ok(())
    })
}

fn route(entry: Cell, steps: &[i32]) -> Vec<Cell> {
    let mut result = vec![entry];
    let mut at = entry;
    for &step in steps {
        let &(dx, dy) = &DIRECTIONS[(step as u32 & 7) as usize];
        let Some(x) = u16::try_from(i32::from(at[0]) + dx).ok() else {
            break;
        };
        let Some(y) = u16::try_from(i32::from(at[1]) + dy).ok() else {
            break;
        };
        at = [x, y];
        result.push(at);
    }
    result
}

fn draft_steps(points: &[Cell]) -> Result<Vec<i32>> {
    ensure!(
        points.len() >= 2,
        "{}",
        tr!(terrain.draw_entrance_least_one_additional_cell)
    );
    let steps: Vec<_> = points
        .windows(2)
        .map(|pair| {
            let dx = i32::from(pair[1][0]) - i32::from(pair[0][0]);
            let dy = i32::from(pair[1][1]) - i32::from(pair[0][1]);
            DIRECTIONS
                .iter()
                .position(|&delta| delta == (dx, dy))
                .context(tr!(terrain.adjacent_path_cells_one_eight_way))
                .map(|direction| direction as i32)
        })
        .collect::<Result<_>>()?;
    ensure!(
        steps.len() <= MAX_PATH_STEPS,
        "{}",
        tr!(
            terrain.tunnel_supports_most_path_steps,
            arg0 = MAX_PATH_STEPS
        )
    );
    Ok(steps)
}

fn serialize(entry: Cell, exit: Cell, direction: u8, steps: &[i32]) -> Vec<u8> {
    let mut fields = vec![
        entry[0].to_string(),
        entry[1].to_string(),
        direction.to_string(),
        exit[0].to_string(),
        exit[1].to_string(),
    ];
    fields.extend(steps.iter().map(ToString::to_string));
    fields.push("-1".into());
    fields.join(",").into_bytes()
}

/// Mirror newly authored tunnel routes as part of the caller's pending map transaction.
pub(super) fn mirror_created_routes(
    doc: &mut MapDocument,
    targets: &[Target],
    mut mirror: impl FnMut(Cell) -> Option<Cell>,
) -> Result<()> {
    let targets: BTreeSet<_> = targets.iter().cloned().collect();
    let entries = doc.ini_entries("Tubes");
    let reverse_map = doc.ini_fields(REVERSE_SECTION);
    let reverse_keys: BTreeSet<_> = reverse_map
        .values()
        .filter_map(|value| String::from_utf8(value.clone()).ok())
        .collect();

    // Process the forward record once. This includes both new routes and
    // existing routes being redrawn, whose physical INI target is IniLine.
    let sources: Vec<_> = entries
        .into_iter()
        .filter(|(target, key, _)| targets.contains(target) && !reverse_keys.contains(key))
        .collect();
    for (_source_target, key, value) in sources {
        let Some((mirrored_value, mirrored_points)) = mirror_tube_value(&value, &mut mirror, doc)?
        else {
            continue;
        };
        if mirrored_value == value {
            continue;
        }

        let reverse_key = reverse_map
            .get(&key)
            .and_then(|value| String::from_utf8(value.clone()).ok());
        let mirrored_key = upsert_mirrored_tube(doc, &mirrored_value, &[&key])?;
        let mirrored_reverse = if let Some(reverse_key) = reverse_key {
            let Some(reverse_value) = doc.ini_value("Tubes", &reverse_key) else {
                continue;
            };
            let Some((mirrored_reverse_value, _)) =
                mirror_tube_value(&reverse_value, &mut mirror, doc)?
            else {
                continue;
            };
            Some(upsert_mirrored_tube(
                doc,
                &mirrored_reverse_value,
                &[&key, &reverse_key, &mirrored_key],
            )?)
        } else {
            None
        };
        if let Some(reverse) = mirrored_reverse {
            doc.set_ini(REVERSE_SECTION, &mirrored_key, Some(reverse.into_bytes()))?;
        }
        if let Some(direction) = mirrored_points.windows(2).last().and_then(|pair| {
            let dx = i32::from(pair[1][0]) - i32::from(pair[0][0]);
            let dy = i32::from(pair[1][1]) - i32::from(pair[0][1]);
            DIRECTIONS.iter().position(|&delta| delta == (dx, dy))
        }) {
            doc.set_ini(
                PORTAL_FACING_SECTION,
                &mirrored_key,
                Some(direction.to_string().into_bytes()),
            )?;
        }
    }
    Ok(())
}

fn upsert_mirrored_tube(
    doc: &mut MapDocument,
    value: &[u8],
    excluded_keys: &[&str],
) -> Result<String> {
    let endpoints =
        tube_endpoints(value).context(tr!(terrain.invalid_mirrored_tunnel_record_format))?;
    let mut matches = doc
        .ini_entries("Tubes")
        .into_iter()
        .filter(|(_, key, candidate)| {
            !excluded_keys.contains(&key.as_str()) && tube_endpoints(candidate) == Some(endpoints)
        });
    if let Some((target, key, _)) = matches.next()
        && matches.next().is_none()
    {
        doc.set(target, Some(Value::Ini(value.to_vec())))?;
        return Ok(key);
    }
    let key = next_key(doc, None)?;
    doc.set(
        Target::IniNew("Tubes".into(), key.clone()),
        Some(Value::Ini(value.to_vec())),
    )?;
    Ok(key)
}

fn tube_endpoints(value: &[u8]) -> Option<(Cell, Cell)> {
    let fields: Vec<i32> = value
        .split(|byte| *byte == b',')
        .map(|field| std::str::from_utf8(field).ok()?.trim().parse().ok())
        .collect::<Option<_>>()?;
    if fields.len() < 5 {
        return None;
    }
    Some((
        [
            u16::try_from(fields[0]).ok()?,
            u16::try_from(fields[1]).ok()?,
        ],
        [
            u16::try_from(fields[3]).ok()?,
            u16::try_from(fields[4]).ok()?,
        ],
    ))
}

fn mirror_tube_value(
    value: &[u8],
    mirror: &mut impl FnMut(Cell) -> Option<Cell>,
    doc: &MapDocument,
) -> Result<Option<(Vec<u8>, Vec<Cell>)>> {
    let fields: Vec<i32> = value
        .split(|byte| *byte == b',')
        .map(|field| {
            std::str::from_utf8(field)
                .ok()
                .and_then(|s| s.trim().parse().ok())
        })
        .collect::<Option<_>>()
        .context(tr!(terrain.invalid_tunnel_record_format))?;
    ensure!(fields.len() >= 6, tr!(terrain.tunnel_record_no_path));
    let entry = [u16::try_from(fields[0])?, u16::try_from(fields[1])?];
    let steps: Vec<i32> = fields[5..]
        .iter()
        .copied()
        .take_while(|step| *step != -1)
        .collect();
    let points = route(entry, &steps);
    if points.len() < 2 {
        return Ok(None);
    }
    let mut mirrored_points = Vec::new();
    for &point in &points {
        let Some(next) = mirror(point) else {
            return Ok(None);
        };
        if doc.check_cell(next).is_err() {
            return Ok(None);
        }
        if mirrored_points.last().is_none_or(|last| *last != next) {
            if let Some(&last) = mirrored_points.last() {
                mirrored_points.extend(cell_line(last, next).into_iter().skip(1));
            } else {
                mirrored_points.push(next);
            }
        }
    }
    if mirrored_points
        .iter()
        .any(|&cell| doc.check_cell(cell).is_err())
    {
        return Ok(None);
    }
    let steps = draft_steps(&mirrored_points)?;
    let direction = *steps
        .first()
        .context(tr!(terrain.mirrored_tunnel_path_empty))? as u8;
    let mirrored = serialize(
        *mirrored_points.first().unwrap(),
        *mirrored_points.last().unwrap(),
        direction,
        &steps,
    );
    Ok(Some((mirrored, mirrored_points)))
}

fn next_key(doc: &MapDocument, reserved: Option<&str>) -> Result<String> {
    let mut used: BTreeSet<_> = doc
        .ini_entries("Tubes")
        .into_iter()
        .map(|(_, key, _)| key)
        .collect();
    // A dangling marker from an external edit must not claim a new record
    // that happens to reuse an old INI key.
    for (_, key, value) in doc.ini_entries(REVERSE_SECTION) {
        used.insert(key);
        if let Ok(key) = String::from_utf8(value) {
            used.insert(key);
        }
    }
    (0u32..=u32::MAX)
        .map(|n| n.to_string())
        .find(|key| Some(key.as_str()) != reserved && !used.contains(key))
        .context(tr!(terrain.no_tunnel_id_available))
}

impl TunnelEdit {
    fn changed_since(&mut self, before: &Self) {
        if self.selected != before.selected
            || self.draft != before.draft
            || self.auto_art != before.auto_art
            || self.art_family != before.art_family
        {
            self.change_id = ra2_map_mcp::identity("tunnel-change");
        }
    }

    pub(crate) fn capture_completion(
        &self,
        doc: &MapDocument,
        operation: &ra2_map_mcp::spatial::TerrainOperation,
    ) -> Result<Option<TunnelDraftCompletion>> {
        let ra2_map_mcp::spatial::TerrainOperation::Tunnel {
            source_draft_id: Some(id),
            path,
            replace_key,
            exit_facing,
            auto_art,
            art_family,
        } = operation
        else {
            return Ok(None);
        };
        let draft = self
            .draft
            .as_ref()
            .context("The source tunnel draft no longer exists")?;
        ensure!(
            &draft.interaction_id == id,
            "Source tunnel draft identity changed"
        );
        let replace = replace_key
            .as_deref()
            .map(|key| keyed(doc, key).map(|r| r.target))
            .transpose()?;
        ensure!(
            draft.points == *path
                && draft.replace == replace
                && draft.direction == *exit_facing
                && self.auto_art == *auto_art
                && self.art_family == *art_family,
            "Tunnel route/configuration differs from source draft; read editor_map_view_state again"
        );
        Ok(Some(TunnelDraftCompletion {
            document: doc.id,
            original: self.clone(),
            key: None,
            route: None,
            facing: None,
        }))
    }

    pub fn publish_configuration(
        &mut self,
        configuration: &ra2_map_mcp::contracts::TunnelConfiguration,
    ) {
        let before = self.clone();
        use ra2_map_mcp::contracts::TunnelArt;
        self.auto_art = configuration.auto_art;
        self.art_family = match configuration.art {
            TunnelArt::Auto => None,
            TunnelArt::Family { id } => Some(id),
        };
        self.changed_since(&before);
    }
    pub fn configuration(&self) -> ra2_map_mcp::contracts::TunnelConfiguration {
        use ra2_map_mcp::contracts::{TunnelArt, TunnelConfiguration};
        TunnelConfiguration {
            auto_art: self.auto_art,
            art: self
                .art_family
                .map_or(TunnelArt::Auto, |id| TunnelArt::Family { id }),
        }
    }
    pub fn state(&self, doc: &MapDocument, scene: &MapScene) -> serde_json::Value {
        let selected = self
            .selected
            .as_ref()
            .and_then(|target| rows(doc).into_iter().find(|row| &row.target == target))
            .map(|row| row.key);
        let draft=self.draft.as_ref().map(|draft| {
            let validation = (|| -> Result<()> {
                draft_steps(&draft.points)?;
                for &at in &draft.points { doc.check_cell(at)?; }
                ensure!(draft.points.last()!=Some(&[0,0]),"Tunnel exit cannot be 0,0");
                Ok(())
            })();
            serde_json::json!({"id":draft.interaction_id,"change_id":self.change_id,"path":draft.points,"exit_facing":draft.direction,
                "replace_key":draft.replace.as_ref().and_then(|target|rows(doc).into_iter().find(|row|&row.target==target)).map(|row|row.key),
                "path_valid":validation.is_ok(),"path_error":validation.err().map(|e|e.to_string()),
                "validation_scope":"path only; portal, entry conflicts and dependencies validated by terrain_edit.tunnel"})
        });
        serde_json::json!({"configuration":self.configuration(),"selected_key":selected,"draft":draft,"art_families":art_families(scene),"max_path_steps":99})
    }
    /// Plan against an isolated clone. Publication is owned by the application batch.
    pub fn plan_operation(
        &mut self,
        doc: &MapDocument,
        scene: &MapScene,
        operation: &ra2_map_mcp::contracts::TunnelDraftOperation,
    ) -> Result<bool> {
        let before = self.clone();
        use ra2_map_mcp::contracts::{TunnelArt, TunnelDraftOperation as Op};
        let activates = matches!(operation, Op::New | Op::Redraw { .. });
        match operation {
            Op::Configuration { configuration } => {
                let family = match configuration.art {
                    TunnelArt::Auto => None,
                    TunnelArt::Family { id } => Some(id),
                };
                if family != self.art_family
                    && let Some(id) = family
                {
                    ensure!(
                        tunnel_art_families(scene).iter().any(|f| f.group_id == id),
                        "Unknown tunnel art family; use state.tunnel.art_families"
                    );
                }
                self.publish_configuration(configuration);
            }
            Op::Select { key } => {
                if let Some(key) = key {
                    ensure!(
                        !key.is_empty() && key.len() <= 64,
                        "Tunnel key must contain 1..64 bytes"
                    );
                }
                self.selected = key
                    .as_deref()
                    .map(|key| keyed(doc, key).map(|row| row.target))
                    .transpose()?;
            }
            Op::New | Op::Redraw { .. } => {
                ensure!(
                    self.draft.as_ref().is_none_or(|d| d.points.is_empty()),
                    "Cancel the current nonempty tunnel draft before starting another"
                );
                match operation {
                    Op::Redraw { key } => {
                        let row = keyed(doc, key)?;
                        ensure!(
                            row.error.is_none(),
                            "Selected tunnel is invalid; query tunnels"
                        );
                        self.begin_redraw(&row);
                    }
                    _ => self.begin_new(),
                }
            }
            Op::Path {
                points,
                exit_facing,
            } => {
                ensure!(
                    *exit_facing < 8 && points.len() <= 100,
                    "Tunnel path/facing exceeds limits"
                );
                self.draft
                    .as_mut()
                    .context("Activate tunnel or begin a tunnel draft first")?
                    .points
                    .clear();
                for &at in points {
                    self.append_pointer(doc, at)?;
                }
                self.draft.as_mut().unwrap().direction = *exit_facing;
            }
            Op::Append { points } => {
                ensure!(
                    !points.is_empty() && points.len() <= 100,
                    "Append needs 1..100 vertices"
                );
                ensure!(
                    self.draft.is_some(),
                    "Activate tunnel or begin a tunnel draft first"
                );
                for &at in points {
                    self.append_pointer(doc, at)?;
                }
            }
            Op::Truncate { keep } => {
                let draft = self.draft.as_mut().context("No current tunnel draft")?;
                ensure!(
                    *keep <= 100 && usize::from(*keep) <= draft.points.len(),
                    "Truncate cannot extend the current path"
                );
                draft.points.truncate(usize::from(*keep));
            }
        }
        self.changed_since(&before);
        Ok(activates)
    }
    pub(super) fn interaction_summary(&self) -> Option<serde_json::Value> {
        let draft = self.draft.as_ref()?;
        Some(
            serde_json::json!({"id":draft.interaction_id,"change_id":self.change_id,"points":draft.points.len(),
            "content_id":super::gesture::interaction_cells(draft.points.iter().copied()),
            "replace":draft.replace,"direction":draft.direction,
            "auto_art":self.auto_art,"art_family":self.art_family}),
        )
    }
    pub fn has_draft(&self) -> bool {
        self.draft.is_some()
    }

    pub(super) fn begin_new(&mut self) {
        self.selected = None;
        self.draft = Some(TunnelDraft {
            interaction_id: ra2_map_mcp::identity("interaction"),
            replace: None,
            points: Vec::new(),
            direction: 2,
        });
    }

    pub(super) fn cancel_draft(&mut self) {
        self.draft = None;
    }

    fn begin_redraw(&mut self, entry: &TunnelRecord) {
        self.selected = Some(entry.target.clone());
        self.draft = Some(TunnelDraft {
            interaction_id: ra2_map_mcp::identity("interaction"),
            replace: Some(entry.target.clone()),
            points: Vec::new(),
            direction: exit_facing(entry).unwrap_or(2),
        });
    }

    pub(super) fn append_pointer(&mut self, doc: &MapDocument, at: Cell) -> Result<bool> {
        let Some(draft) = &mut self.draft else {
            return Ok(false);
        };
        doc.check_cell(at)
            .map_err(|_| anyhow::anyhow!(tr!(terrain.path_cell_outside_available_map_area)))?;
        if draft.points.last() == Some(&at) {
            return Ok(false);
        }
        let segment = draft.points.last().map_or_else(
            || vec![at],
            |&last| cell_line(last, at).into_iter().skip(1).collect(),
        );
        for &cell in &segment {
            doc.check_cell(cell)
                .map_err(|_| anyhow::anyhow!(tr!(terrain.path_cell_outside_available_map_area)))?;
        }
        ensure!(
            draft.points.len() + segment.len() <= MAX_PATH_STEPS + 1,
            "{}",
            tr!(
                terrain.tunnel_supports_most_path_steps,
                arg0 = MAX_PATH_STEPS
            )
        );
        draft.points.extend(segment);
        self.change_id = ra2_map_mcp::identity("tunnel-change");
        Ok(true)
    }

    pub(super) fn options(&mut self, ui: &mut egui::Ui, scene: &MapScene, editor: &mut Editor) {
        let before = self.clone();
        let entries = editor
            .session
            .document
            .as_ref()
            .map(rows)
            .unwrap_or_default();
        ui.small(tr!(terrain.edit_explicit_tubes_routes_click_drag));
        ui.small(tr!(terrain.up_99_steps_eight_directions_click));
        let art_families = tunnel_art_families(scene);
        let mut configuration = self.configuration();
        let mut family = self.art_family;
        if art_families.is_empty() {
            ui.small(tr!(terrain.theater_no_complete_tunnel_entrance_terrain));
        } else {
            ui.checkbox(
                &mut configuration.auto_art,
                tr!(terrain.place_tunnel_entrance_terrain_both_ends),
            );
            ui.add_enabled_ui(configuration.auto_art, |ui| {
                egui::ComboBox::from_id_salt("tunnel-art-family")
                    .selected_text(
                        family
                            .and_then(|id| art_families.iter().find(|item| item.group_id == id))
                            .or_else(|| art_families.first())
                            .map_or_else(
                                || tr!(terrain.tunnel_entrance_terrain).into(),
                                |family| crate::labels::terrain(&family.name),
                            ),
                    )
                    .show_ui(ui, |ui| {
                        for item in &art_families {
                            ui.selectable_value(
                                &mut family,
                                Some(item.group_id),
                                crate::labels::terrain(&item.name),
                            );
                        }
                    })
                    .response
                    .accessible_name(tr!(terrain.tunnel_entrance_terrain));
            });
            ui.small(tr!(terrain.redrawing_deleting_restores_terrain_saved));
        }
        configuration.art = family.map_or(ra2_map_mcp::contracts::TunnelArt::Auto, |id| {
            ra2_map_mcp::contracts::TunnelArt::Family { id }
        });
        self.publish_configuration(&configuration);

        let mut begin_new = false;
        let mut begin_redraw = false;
        let mut delete = None;
        let mut save = false;
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr!(terrain.new_tunnel)).clicked() {
                begin_new = true;
            }
            let selected = self
                .selected
                .as_ref()
                .and_then(|target| entries.iter().find(|entry| &entry.target == target));
            if ui
                .add_enabled(
                    selected.is_some_and(|entry| entry.error.is_none()),
                    egui::Button::new(tr!(terrain.redraw_selected)),
                )
                .clicked()
            {
                begin_redraw = true;
            }
            let reciprocal = selected.and_then(|entry| reciprocal_tunnel(&entries, entry));
            let delete_label = if reciprocal.is_some() {
                tr!(terrain.delete_both_directions)
            } else {
                tr!(terrain.delete_selected)
            };
            if ui
                .add_enabled(selected.is_some(), egui::Button::new(delete_label))
                .clicked()
            {
                delete = selected.map(|entry| (entry, reciprocal));
            }
        });

        if entries.is_empty() {
            ui.label(tr!(terrain.map_no_explicit_tunnels));
        } else {
            egui::ScrollArea::vertical()
                .id_salt("tunnel-list")
                .max_height(170.)
                .show(ui, |ui| {
                    for entry in &entries {
                        let label = if let Some(error) = &entry.error {
                            tr!(terrain.tunnel_cannot_edit, arg0 = entry.key, arg1 = error)
                        } else {
                            tr!(
                                terrain.tunnel_steps,
                                arg0 = entry.key,
                                arg1 = entry.entry[0],
                                arg2 = entry.entry[1],
                                arg3 = entry.exit[0],
                                arg4 = entry.exit[1],
                                arg5 = entry.steps.len()
                            )
                        };
                        if ui
                            .selectable_label(self.selected.as_ref() == Some(&entry.target), label)
                            .clicked()
                        {
                            self.selected = Some(entry.target.clone());
                        }
                    }
                });
        }

        let mut direction_update = None;
        if self.draft.is_none()
            && let Some(entry) = self
                .selected
                .as_ref()
                .and_then(|target| entries.iter().find(|entry| &entry.target == target))
            && exit_facing(entry).is_some()
        {
            let original_direction = exit_facing(entry).unwrap();
            let mut direction = original_direction;
            egui::ComboBox::from_id_salt("selected-tunnel-direction")
                .selected_text(tr!(
                    terrain.selected_tunnel_exit_facing,
                    arg0 = crate::i18n::text(DIRECTION_NAMES[usize::from(direction)])
                ))
                .show_ui(ui, |ui| {
                    for (index, name) in DIRECTION_NAMES.iter().enumerate() {
                        ui.selectable_value(&mut direction, index as u8, crate::i18n::text(name));
                    }
                })
                .response
                .accessible_name(tr!(
                    terrain.selected_tunnel_exit_facing,
                    arg0 = crate::i18n::text(DIRECTION_NAMES[usize::from(direction)])
                ));
            if direction != original_direction {
                direction_update = Some((entry.target.clone(), direction));
            }
        }

        if begin_new {
            self.begin_new();
        }
        if begin_redraw
            && let Some(entry) = self
                .selected
                .as_ref()
                .and_then(|target| entries.iter().find(|entry| &entry.target == target))
        {
            self.begin_redraw(entry);
        }
        if let Some((tunnel, reciprocal)) = delete {
            let result = (|| -> Result<()> {
                let doc = editor
                    .session
                    .document
                    .as_mut()
                    .context(tr!(common.no_editable_map))?;
                delete_tunnel(doc, scene, tunnel, reciprocal)?;
                editor.commit(scene, crate::i18n::source!(terrain.delete_tunnel));
                Ok(())
            })();
            if let Err(error) = result {
                editor.status = format!("{error:#}");
            } else {
                self.selected = None;
                self.draft = None;
                editor.status = tr!(terrain.tunnel_deleted_undo).into();
            }
        }

        if let Some((target, direction)) = direction_update {
            let result = self.change_direction(editor, scene, target, direction);
            if let Err(error) = result {
                editor.status = format!("{error:#}");
            }
        }
        if let Some(draft) = &mut self.draft {
            ui.separator();
            ui.label(if draft.replace.is_some() {
                tr!(terrain.redraw_selected_tunnel_saving_replaces)
            } else {
                tr!(terrain.new_route_click_entrance_first_draw)
            });
            egui::ComboBox::from_id_salt("tunnel-direction")
                .selected_text(tr!(
                    terrain.exit_facing,
                    arg0 = crate::i18n::text(DIRECTION_NAMES[usize::from(draft.direction)])
                ))
                .show_ui(ui, |ui| {
                    for (index, name) in DIRECTION_NAMES.iter().enumerate() {
                        ui.selectable_value(
                            &mut draft.direction,
                            index as u8,
                            crate::i18n::text(name),
                        );
                    }
                })
                .response
                .accessible_name(tr!(
                    terrain.exit_facing,
                    arg0 = crate::i18n::text(DIRECTION_NAMES[usize::from(draft.direction)])
                ));
            ui.small(tr!(terrain.exit_facing_selects_portal_artwork_arrow));
            ui.label(tr!(terrain.route_cells_100, arg0 = draft.points.len()));
            if let Ok(steps) = draft_steps(&draft.points) {
                save = ui.button(tr!(terrain.save_tunnel_route)).clicked();
                if save {
                    let _ = steps;
                }
            } else {
                ui.add_enabled(false, egui::Button::new(tr!(terrain.save_tunnel_route)));
            }
            if ui.button(tr!(terrain.discard_current_route)).clicked() {
                self.draft = None;
            }
        }

        if save {
            let result = self.save_draft(editor, scene);
            if let Err(error) = result {
                editor.status = format!("{error:#}");
            }
        }
        self.changed_since(&before);
    }

    fn save_draft(&mut self, editor: &mut Editor, scene: &MapScene) -> Result<()> {
        let draft = self
            .draft
            .as_ref()
            .context(tr!(terrain.there_no_tunnel_route_save))?
            .clone();
        self.apply_draft(editor, scene, draft, None)
    }

    fn change_direction(
        &mut self,
        editor: &mut Editor,
        scene: &MapScene,
        target: Target,
        direction: u8,
    ) -> Result<()> {
        update_facing(
            editor
                .session
                .document
                .as_mut()
                .context(tr!(common.no_editable_map))?,
            scene,
            target,
            direction,
            self.auto_art,
            self.art_family,
        )?;
        editor.commit(
            scene,
            crate::i18n::source!(terrain.change_tunnel_exit_direction),
        );
        editor.status = tr!(terrain.tunnel_exit_facing_updated_undo).into();
        self.draft = None;
        Ok(())
    }

    fn apply_draft(
        &mut self,
        editor: &mut Editor,
        scene: &MapScene,
        draft: TunnelDraft,
        encoded: Option<Vec<u8>>,
    ) -> Result<()> {
        let direction_only = encoded.is_some();
        let doc = editor
            .session
            .document
            .as_mut()
            .context(tr!(common.no_editable_map))?;
        let RouteResult {
            target,
            replacing,
            art_warning,
            has_art,
        } = apply_route(doc, scene, draft, encoded, self.auto_art, self.art_family)?;
        editor.commit(
            scene,
            if direction_only {
                crate::i18n::source!(terrain.change_tunnel_exit_direction)
            } else {
                crate::i18n::source!(terrain.draw_tunnel)
            },
        );
        self.selected = Some(target);
        self.draft = None;
        editor.status = if let Some(error) = art_warning {
            if replacing {
                tr!(
                    terrain.route_replaced_but_entrances_not_placed,
                    arg0 = error
                )
            } else {
                tr!(terrain.route_saved_but_entrances_not_placed, arg0 = error)
            }
        } else if !has_art {
            if replacing {
                tr!(terrain.selected_tunnel_route_replaced_undo).into()
            } else {
                tr!(terrain.tunnel_saved_undo).into()
            }
        } else {
            if replacing {
                tr!(terrain.tunnel_route_both_entrance_pieces_replaced).into()
            } else {
                tr!(terrain.tunnel_route_both_entrance_pieces_saved).into()
            }
        };
        Ok(())
    }

    pub fn draw(
        &self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &MapCamera,
        editor: &Editor,
    ) {
        if !editor.tunnels_visible && editor.tool != Tool::Tunnel {
            return;
        }
        let Some(doc) = &editor.session.document else {
            return;
        };
        let project = |at: Cell| {
            if editor.flat_view {
                let world = crate::flat_view::position(at);
                rect.min + (world - camera.world_rect(rect).min) * camera.zoom
            } else {
                let level = ra2_map_scene::terrain_tools::value(doc, scene, at).level;
                let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], level);
                let world = egui::pos2(x + 30., y + 15.);
                rect.min + (world - camera.world_rect(rect).min) * camera.zoom
            }
        };
        let scale = camera.zoom.clamp(0.55, 1.6);
        let draw_facing = |at: Cell, direction: i32, color: Color32| {
            let direction = (direction as u32 & 7) as usize;
            let (dx, dy) = DIRECTIONS[direction];
            let Some(x) = u16::try_from(i32::from(at[0]) + dx).ok() else {
                return;
            };
            let Some(y) = u16::try_from(i32::from(at[1]) + dy).ok() else {
                return;
            };
            let start = project(at);
            let end = project([x, y]);
            let delta = end - start;
            let length = delta.length();
            if length < 0.01 {
                return;
            }
            let unit = delta / length;
            let side = egui::vec2(-unit.y, unit.x);
            let head = end - unit * (11. * scale);
            painter.line_segment([start, end], Stroke::new(2.5 * scale, color));
            painter.line_segment(
                [end, head + side * (6. * scale)],
                Stroke::new(2.5 * scale, color),
            );
            painter.line_segment(
                [end, head - side * (6. * scale)],
                Stroke::new(2.5 * scale, color),
            );
        };
        let replaced_target = self.draft.as_ref().and_then(|draft| draft.replace.as_ref());
        for entry in rows(doc) {
            if replaced_target == Some(&entry.target) {
                continue;
            }
            if entry.error.is_some() {
                continue;
            }
            let points = route(entry.entry, &entry.steps);
            let selected = self.selected.as_ref() == Some(&entry.target);
            let color = if selected {
                Color32::from_rgb(255, 242, 96)
            } else {
                Color32::from_rgb(80, 230, 230)
            };
            for pair in points.windows(2) {
                painter.line_segment(
                    [project(pair[0]), project(pair[1])],
                    Stroke::new(if selected { 3.0 } else { 2.0 } * scale, color),
                );
            }
            let entry_pos = project(entry.entry);
            let exit_pos = project(entry.exit);
            painter.circle_filled(entry_pos, 5.0 * scale, Color32::from_rgb(70, 245, 120));
            painter.circle_filled(exit_pos, 5.0 * scale, Color32::from_rgb(255, 135, 70));
            let exit_direction = exit_facing(&entry);
            if let Some(direction) = exit_direction {
                let facing_color = Color32::from_rgb(255, 125, 70);
                draw_facing(entry.exit, i32::from(direction), facing_color);
            }
            if camera.zoom >= 0.32 || selected {
                painter.text(
                    entry_pos + egui::vec2(6., -7.),
                    egui::Align2::LEFT_BOTTOM,
                    tr!(terrain.key, key = entry.key),
                    egui::FontId::proportional(10. * scale),
                    color,
                );
                painter.text(
                    exit_pos + egui::vec2(6., 7.),
                    egui::Align2::LEFT_TOP,
                    exit_direction.map_or_else(
                        || tr!(terrain.key_out, key = entry.key),
                        |direction| {
                            tr!(
                                terrain.key_out_direction,
                                key = entry.key,
                                direction =
                                    crate::i18n::text(DIRECTION_NAMES[usize::from(direction)])
                            )
                        },
                    ),
                    egui::FontId::proportional(10. * scale),
                    color,
                );
            }
        }
        if let Some(draft) = &self.draft {
            let color = Color32::YELLOW;
            for pair in draft.points.windows(2) {
                painter.line_segment(
                    [project(pair[0]), project(pair[1])],
                    Stroke::new(3.0 * scale, color),
                );
            }
            if let Some(&entry) = draft.points.first() {
                painter.circle_filled(project(entry), 6.0 * scale, Color32::LIGHT_GREEN);
            }
            if let Some(&exit) = draft.points.last() {
                painter.circle_filled(project(exit), 6.0 * scale, color);
                draw_facing(
                    exit,
                    i32::from(draft.direction),
                    Color32::from_rgb(255, 125, 70),
                );
            }
        }
    }
}

impl Editor {
    pub(super) fn tunnel_options(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        let mut state = std::mem::take(&mut self.gesture.tunnel_edit);
        state.options(ui, scene, self);
        self.gesture.tunnel_edit = state;
    }

    pub fn tunnel_preview(
        &self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &MapCamera,
    ) {
        self.gesture
            .tunnel_edit
            .draw(painter, scene, rect, camera, self);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod gameplay_tests;
