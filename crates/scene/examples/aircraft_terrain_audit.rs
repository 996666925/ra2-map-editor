//! Bounded, authored FITDRONE terrain fixture; not a retail map/model oracle.
//!
//! Usage: aircraft_terrain_audit GAME_DIR INPUT_MAP OUTPUT_DIR MODEL_ASSET_DIR
//! MODEL_ASSET_DIR contains fit-drone.glb, fit-rules.ini and fit-art.ini.
//! Alternatively pass retail:SPYP (or another published VXL Aircraft Rules ID)
//! as argument four. This preserves input resources without Rules/ART/model patches.
//! No simulation, catalog injection, decoded-cell fabrication or terrain-grid writes.
//! Outputs: aircraft-terrain.map, its .assets.json sidecar, assets/, manifest.json,
//! and (when CPU rasterization succeeds) aircraft-terrain.png. Reuse with any
//! bridge orientation/material by changing INPUT_MAP and OUTPUT_DIR.
use anyhow::{Context, Result, bail, ensure};
use ra2_map_assets::{
    assets::{Install, read_art_ini, read_ini},
    map_resources::{MapResources, ResourcePath},
    resource_view::encode_ini,
};
use ra2_map_document::document::{Cell, MapDocument, Target, Value};
use ra2_map_scene::{
    map::{MapScene, load_scene, load_scene_bytes},
    terrain_tools,
    visual::ViewOptions,
};
use ra2_map_voxel::aircraft_shadow::{
    AircraftShadowContext, static_aircraft_shadow, static_aircraft_surface,
};
use serde_json::{Value as Json, json};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    time::Instant,
};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;
use vera20k_core::{
    assets::tmp_file::TmpFile,
    map::{
        cell_index::NativeCellIdentity,
        resolved_terrain::{BridgeDirection, ResolvedTerrainGrid},
    },
    rules::ini_parser::IniFile,
    util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS,
};

const TYPE: &str = "FITDRONE";
const MAX_ASSET_BYTES: u64 = 64 << 20;
const MAX_RAMP_CELLS: usize = 64;
const MAX_PLACEMENT_ATTEMPTS: usize = 8192;
const MAX_PNG_SIDE: u32 = 2048;

fn bounded_read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .with_context(|| format!("reading {}", path.display()))?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "{} exceeds {limit} bytes",
        path.display()
    );
    Ok(bytes)
}

fn document(scene: &MapScene) -> Result<MapDocument> {
    Ok(MapDocument::new(
        scene
            .source
            .edit_base
            .as_ref()
            .map_err(|e| anyhow::anyhow!(e.clone()))?
            .clone(),
    ))
}

fn grid(scene: &MapScene) -> Result<&ResolvedTerrainGrid> {
    Ok(scene
        .resolved_terrain()
        .context("map did not publish resolved terrain")?
        .as_ref())
}

fn xy(at: Cell) -> [i32; 2] {
    at.map(|n| i32::from(n) * 256 + 128)
}

fn distance(a: Cell, b: Cell) -> u32 {
    u32::from(a[0].abs_diff(b[0])) + u32::from(a[1].abs_diff(b[1]))
}

// Exactly the negative-axis neighbor used by the public production shadow pose.
fn bridge_neighbor(at: Cell, flags: u32, forward: bool) -> Option<Cell> {
    let axis = if flags & 0x800 != 0 { 1 } else { 0 };
    let mut neighbor = at;
    neighbor[axis] = if forward {
        at[axis].checked_add(1)?
    } else {
        at[axis].checked_sub(1)?
    };
    Some(neighbor)
}

fn usable(scene: &MapScene, doc: &MapDocument, at: Cell) -> bool {
    doc.check_cell(at).is_ok()
        && scene
            .playfield
            .contains_geometry_packed(i32::from(at[0]), i32::from(at[1]))
        && scene
            .resolved_terrain()
            .is_some_and(|g| g.cell(at[0], at[1]).is_some())
}

fn high_bridge(scene: &MapScene, doc: &MapDocument) -> Result<Option<Cell>> {
    let terrain = grid(scene)?;
    let mut choices = Vec::new();
    let occupied: BTreeSet<_> = doc.record_iter().filter_map(|(_, r)| r.cell()).collect();
    for cell in &scene.cells {
        let at = [cell.rx, cell.ry];
        let Some(real) = terrain.cell(at[0], at[1]) else {
            continue;
        };
        let flags = real.bridge_facts.raw_flags;
        if flags & 0x100 == 0 || !usable(scene, doc, at) || occupied.contains(&at) {
            continue;
        }
        let g = static_aircraft_surface(terrain, xy(at), false).context("bridge ground height")?;
        let d = static_aircraft_surface(terrain, xy(at), true).context("bridge deck height")?;
        if d - g < GROUND_LEVEL_HEIGHT_LEPTONS {
            continue;
        }
        // Both neighbors, not just the one shadow probing happens to use: no end cell.
        if [false, true].into_iter().all(|forward| {
            bridge_neighbor(at, flags, forward).is_some_and(|n| {
                usable(scene, doc, n)
                    && terrain.cell(n[0], n[1]).is_some_and(|c| {
                        c.bridge_facts.raw_flags & 0x100 != 0
                            && (c.bridge_facts.raw_flags & 0x800) == (flags & 0x800)
                    })
            })
        }) {
            choices.push(at);
        }
    }
    choices.sort_unstable();
    // Prefer the middle of the available span rather than its first eligible cell.
    Ok(choices.get(choices.len() / 2).copied())
}

/// Real structural span ends, classified by the caller's negative-axis probe.
/// Do not substitute an interior bridge, fabricate flags, or move anchors.
fn bridge_ends(scene: &MapScene, doc: &MapDocument) -> Result<[Option<Cell>; 2]> {
    let terrain = grid(scene)?;
    let occupied: BTreeSet<_> = doc.record_iter().filter_map(|(_, r)| r.cell()).collect();
    let mut ends = [None, None];
    for c in &scene.cells {
        let at = [c.rx, c.ry];
        let Some(real) = terrain.cell(at[0], at[1]) else {
            continue;
        };
        if real.bridge_facts.raw_flags & 0x100 == 0
            || !usable(scene, doc, at)
            || occupied.contains(&at)
        {
            continue;
        }
        let present = |forward| {
            bridge_neighbor(at, real.bridge_facts.raw_flags, forward)
                .and_then(|p| terrain.cell(p[0], p[1]))
                .is_some_and(|n| n.bridge_facts.raw_flags & 0x100 != 0)
        };
        match (present(false), present(true)) {
            (false, true) if ends[0].is_none() => ends[0] = Some(at),
            (true, false) if ends[1].is_none() => ends[1] = Some(at),
            _ => {}
        }
    }
    Ok(ends)
}

fn installed_tmp(install: &Install, tile: u16) -> Result<(String, String, TmpFile)> {
    let name = install
        .theater
        .lookup
        .filename(i32::from(tile))
        .context("template has no installed TMP filename")?;
    let (bytes, source) = install
        .manager
        .get_with_source_ref(name)
        .context("template TMP is not an installed resource")?;
    ensure!(
        bytes.len() as u64 <= MAX_ASSET_BYTES,
        "TMP exceeds fixture read budget"
    );
    Ok((
        name.to_owned(),
        source.to_owned(),
        TmpFile::from_bytes(bytes)?,
    ))
}

fn same_loaded_terrain(a: &MapScene, b: &MapScene) -> Result<()> {
    ensure!(
        a.cells.len() == b.cells.len(),
        "resource composition changed the terrain cell count"
    );
    let old = grid(a)?;
    let new = grid(b)?;
    for c in &a.cells {
        let x = old
            .cell(c.rx, c.ry)
            .context("original terrain cell missing")?;
        let y = new
            .cell(c.rx, c.ry)
            .context("composed terrain cell missing")?;
        ensure!(
            (
                x.source_tile_index,
                x.source_sub_tile,
                x.final_tile_index,
                x.final_sub_tile,
                x.level,
                x.slope_type,
                x.land_type,
                x.bridge_facts
            ) == (
                y.source_tile_index,
                y.source_sub_tile,
                y.final_tile_index,
                y.final_sub_tile,
                y.level,
                y.slope_type,
                y.land_type,
                y.bridge_facts
            ),
            "resource composition changed original terrain at {},{}",
            c.rx,
            c.ry
        );
    }
    Ok(())
}

fn terrain_evidence(install: &Install, scene: &MapScene, at: Cell) -> Result<Json> {
    let cell = grid(scene)?
        .cell(at[0], at[1])
        .context("missing evidence cell")?;
    let template_id = u16::try_from(cell.final_tile_index).context("non-palette final tile")?;
    let filename = install.theater.lookup.filename(cell.final_tile_index);
    let source = filename.and_then(|name| {
        install
            .manager
            .get_with_source_ref(name)
            .map(|(_, source)| source)
    });
    let metadata = scene
        .palette
        .templates
        .get(&(template_id, 0))
        .and_then(|t| t.cells.get(usize::from(cell.final_sub_tile)))
        .and_then(|s| *s);
    Ok(json!({
        "source_raw_tile":cell.source_tile_index, "source_sub_tile":cell.source_sub_tile,
        "resolved_tile":cell.final_tile_index, "resolved_sub_tile":cell.final_sub_tile,
        "variant":cell.variant, "tmp_filename":filename, "tmp_resource_source":source,
        "installed_pristine_tmp":metadata.map(|m| json!({"slope":m.slope,"height":m.height,"terrain":m.terrain})),
        "raw_map_tile_for_template":scene.catalog.raw_tiles.get(&template_id),
    }))
}

/// Prefer an existing real slope. Otherwise stamp one complete, small installed
/// TMP template through the same public document authoring API as the editor.
fn slope_case(
    install: &Install,
    scene: &MapScene,
    doc: &mut MapDocument,
    slopes: RangeInclusive<u8>,
    reserved: &mut BTreeSet<Cell>,
    reference: Option<Cell>,
) -> Result<Option<(Cell, Json)>> {
    let terrain = grid(scene)?;
    let occupied: BTreeSet<_> = doc.record_iter().filter_map(|(_, r)| r.cell()).collect();
    let all_bridges: Vec<_> = scene
        .cells
        .iter()
        .filter_map(|c| {
            terrain
                .cell(c.rx, c.ry)
                .filter(|r| r.bridge_facts.raw_flags & 0x100 != 0)
                .map(|_| [c.rx, c.ry])
        })
        .collect();
    let free = |at: Cell| {
        usable(scene, doc, at)
            && !occupied.contains(&at)
            && reserved.iter().all(|&other| distance(at, other) >= 5)
            && all_bridges.iter().all(|&other| distance(at, other) >= 5)
    };
    let mut existing: Vec<_> = scene
        .cells
        .iter()
        .filter_map(|c| {
            let at = [c.rx, c.ry];
            let real = terrain.cell(c.rx, c.ry)?;
            (slopes.contains(&real.slope_type)
                && real.bridge_facts.raw_flags & 0x100 == 0
                && doc.terrain(at).is_some_and(|v| {
                    v.tile == real.source_tile_index && v.sub == real.source_sub_tile
                })
                && free(at))
            .then_some(at)
        })
        .collect();
    existing.sort_unstable_by_key(|&at| (reference.map_or(0, |r| distance(at, r)), at));
    if let Some(&at) = existing.first() {
        let cell = terrain
            .cell(at[0], at[1])
            .context("existing slope cell missing")?;
        let (_, _, tmp) = installed_tmp(install, u16::try_from(cell.final_tile_index)?)?;
        ensure!(
            tmp.tiles
                .get(usize::from(cell.final_sub_tile))
                .and_then(|s| s.as_ref())
                .is_some_and(|s| s.ramp_type == cell.slope_type),
            "existing slope does not match installed TMP bytes"
        );
        reserved.insert(at);
        return Ok(Some((at, json!({"origin":"existing input terrain"}))));
    }
    let installed_count = scene
        .palette
        .templates
        .iter()
        .filter(|((_, variant), t)| {
            *variant == 0 && t.cells.iter().flatten().any(|s| slopes.contains(&s.slope))
        })
        .count();
    if installed_count == 0 {
        return Ok(None);
    }
    let mut brushes: Vec<_> = scene
        .brushes
        .iter()
        .filter(|b| {
            if b.key.variant != 0 {
                return false;
            }
            let Some(t) = scene.palette.templates.get(&(b.key.tile_id, 0)) else {
                return false;
            };
            t.width <= 12
                && t.height <= 12
                && t.cells.len() <= MAX_RAMP_CELLS
                && t.cells
                    .get(usize::from(b.key.sub_tile))
                    .and_then(|s| *s)
                    .is_some_and(|s| slopes.contains(&s.slope))
                && scene.catalog.raw_tiles.get(&b.key.tile_id) == Some(&b.raw)
                && scene.palette.raw_ids.get(&b.raw) == Some(&b.key.tile_id)
        })
        .collect();
    brushes.sort_unstable_by_key(|b| {
        (
            scene.palette.templates[&(b.key.tile_id, 0)].cells.len(),
            b.key.tile_id,
            b.key.sub_tile,
        )
    });
    let mut sites: Vec<_> = scene
        .cells
        .iter()
        .map(|c| [c.rx, c.ry])
        .filter(|&at| {
            free(at)
                && doc.terrain(at).is_some_and(|v| v.level <= 110)
                && terrain
                    .cell(at[0], at[1])
                    .is_some_and(|c| c.slope_type == 0)
        })
        .collect();
    sites.sort_unstable_by_key(|&at| (reference.map_or(0, |r| distance(at, r)), at));
    let mut attempts = 0;
    for brush in brushes {
        let Ok((name, source, tmp)) = installed_tmp(install, brush.key.tile_id) else {
            continue;
        };
        let template = &scene.palette.templates[&(brush.key.tile_id, 0)];
        if tmp.template_width != u32::from(template.width)
            || tmp.template_height != u32::from(template.height)
            || tmp.tiles.len() != template.cells.len()
            || !tmp
                .tiles
                .iter()
                .zip(&template.cells)
                .all(|(a, b)| match (a, b) {
                    (None, None) => true,
                    (Some(a), Some(b)) => {
                        a.height == b.height
                            && a.ramp_type == b.slope
                            && a.terrain_type == b.terrain
                    }
                    _ => false,
                })
        {
            continue;
        }
        for &at in &sites {
            attempts += 1;
            if attempts > MAX_PLACEMENT_ATTEMPTS {
                bail!(
                    "installed slopes {slopes:?} exist, but no safe full-TMP site within {MAX_PLACEMENT_ATTEMPTS} attempts"
                );
            }
            let base = doc.terrain(at).context("ramp site missing")?.level;
            let Ok(edits) = terrain_tools::template_placement(doc, scene, brush, at, Some(base))
            else {
                continue;
            };
            // Include a one-cell flat apron and leave existing objects/bridges untouched.
            if !edits.iter().all(|(p, _)| {
                (-1_i32..=1).all(|dx| {
                    (-1_i32..=1).all(|dy| {
                        let Ok(x) = u16::try_from(i32::from(p[0]) + dx) else {
                            return false;
                        };
                        let Ok(y) = u16::try_from(i32::from(p[1]) + dy) else {
                            return false;
                        };
                        let n = [x, y];
                        free(n)
                            && doc.overlay(n).0 == NO_OVERLAY_ID
                            && doc.terrain(n).is_some_and(|v| v.level == base)
                            && terrain
                                .cell(x, y)
                                .is_some_and(|c| c.slope_type == 0 && !c.ground_walk_blocked)
                    })
                })
            }) {
                continue;
            }
            let evidence = json!({
                "origin":"authored complete installed TMP template", "template_id":brush.key.tile_id,
                "raw_map_tile":brush.raw, "anchor_sub_tile":brush.key.sub_tile, "anchor":at,
                "base_level":base, "tmp_filename":name, "tmp_resource_source":source,
                "verified_against_installed_tmp_bytes":true, "edits":edits.iter().map(|(cell,v)| json!({"cell":cell,"terrain":v})).collect::<Vec<_>>(),
            });
            // End the read-only closure borrow before changing the document.
            for (cell, value) in &edits {
                doc.set(Target::Terrain(*cell), Some(Value::Terrain(*value)))?;
            }
            reserved.extend(edits.iter().map(|(cell, _)| *cell));
            return Ok(Some((at, evidence)));
        }
    }
    bail!(
        "{installed_count} installed templates contain slopes {slopes:?}, but none can be safely placed as a bounded full template"
    );
}

fn compose_resources(
    install: &Install,
    original: &MapResources,
    assets: &Path,
    output_assets: &Path,
) -> Result<(MapResources, Json)> {
    let rules_bytes = bounded_read(&assets.join("fit-rules.ini"), 1 << 20)?;
    let art_bytes = bounded_read(&assets.join("fit-art.ini"), 1 << 20)?;
    let model = bounded_read(&assets.join("fit-drone.glb"), MAX_ASSET_BYTES)?;
    ensure!(model.starts_with(b"glTF"), "fit-drone.glb is not a GLB");
    ensure!(
        assets != output_assets && output_assets.canonicalize().ok().as_deref() != Some(assets),
        "output assets must not replace supplied assets"
    );
    let patch = IniFile::from_bytes(&rules_bytes)?;
    ensure!(
        patch
            .section_names()
            .iter()
            .all(|n| n.eq_ignore_ascii_case(TYPE) || n.eq_ignore_ascii_case("AircraftTypes")),
        "fixture Rules may only contain FITDRONE and AircraftTypes sections"
    );
    ensure!(
        patch.section(TYPE).is_some(),
        "fit-rules.ini lacks [{TYPE}]"
    );
    ensure!(
        patch
            .section_or_empty("AircraftTypes")
            .raw_entries()
            .any(|(_, v)| v.eq_ignore_ascii_case(TYPE)),
        "FITDRONE is not registered in supplied AircraftTypes"
    );
    let mut rules = read_ini(&install.manager, install.manager.ini_roots().rules())?;
    // Preserve even an occupied supplied index (e.g. 99): allocate a fresh key.
    let keys: BTreeSet<_> = rules
        .section_or_empty("AircraftTypes")
        .raw_entries()
        .map(|(k, _)| k.to_ascii_lowercase())
        .collect();
    let index = (0..100_000)
        .map(|n| n.to_string())
        .find(|s| !keys.contains(s))
        .context("no free AircraftTypes index")?;
    ensure!(
        rules.section(TYPE).is_none(),
        "input already defines FITDRONE; refusing to replace its identity"
    );
    rules.merge(&IniFile::from_sections(
        patch
            .section_names()
            .into_iter()
            .filter(|name| !name.eq_ignore_ascii_case("AircraftTypes") && !name.starts_with('#'))
            .filter_map(|name| patch.section(name).cloned()),
    ));
    rules.merge(&IniFile::from_str(&format!(
        "[AircraftTypes]\n{index}={TYPE}\n"
    )));
    let mut art = read_art_ini(&install.manager)?;
    let art_patch = IniFile::from_bytes(&art_bytes)?;
    ensure!(
        art_patch
            .section_names()
            .iter()
            .all(|n| n.eq_ignore_ascii_case(TYPE)),
        "fixture ART may only contain FITDRONE"
    );
    ensure!(
        art_patch.section(TYPE).is_some(),
        "fit-art.ini lacks [{TYPE}]"
    );
    art.merge(&IniFile::from_sections(
        art_patch
            .section_names()
            .into_iter()
            .filter(|name| !name.starts_with('#'))
            .filter_map(|name| art_patch.section(name).cloned()),
    ));
    fs::create_dir_all(output_assets)?;
    let rules_name = "aircraft-terrain-rules.ini";
    let art_name = "aircraft-terrain-art.ini";
    fs::write(output_assets.join(rules_name), encode_ini(&rules))?;
    fs::write(output_assets.join(art_name), encode_ini(&art))?;
    fs::write(output_assets.join("fit-drone.glb"), model)?;
    let mut resources = original.clone();
    resources
        .high_priority
        .insert(0, ResourcePath::map(output_assets.canonicalize()?));
    resources
        .ini
        .retain(|key, _| !key.eq_ignore_ascii_case("rules") && !key.eq_ignore_ascii_case("art"));
    resources
        .incremental_ini
        .retain(|key| !key.eq_ignore_ascii_case("rules") && !key.eq_ignore_ascii_case("art"));
    resources.ini.insert("rules".into(), rules_name.into());
    resources.ini.insert("art".into(), art_name.into());
    Ok((
        resources,
        json!({
            "method":"resolved input Rules/ART plus supplied patch, saved as full roots",
            "original_rules_root":install.manager.ini_roots().rules(),
            "original_art_root":install.manager.ini_roots().art(),
            "original_rules_resource":source_info(install,install.manager.ini_roots().rules())?,
            "original_art_resource":source_info(install,install.manager.ini_roots().art())?,
            "aircraft_types_allocated_key":index, "supplied_directory":assets,
            "copied_assets_directory":output_assets, "model_is_authored_fixture":true,
        }),
    ))
}

fn source_info(install: &Install, name: &str) -> Result<Json> {
    let (bytes, source) = install
        .manager
        .get_with_source_ref(name)
        .with_context(|| format!("resource is not published: {name}"))?;
    Ok(json!({"name":name,"source":source,"bytes":bytes.len()}))
}

fn case_manifest(
    install: &Install,
    scene: &MapScene,
    kind: &str,
    at: Cell,
    key: &str,
    authored: Json,
    type_id: &str,
) -> Result<Json> {
    let terrain = grid(scene)?;
    let cell = terrain
        .cell(at[0], at[1])
        .context("reloaded record has no terrain")?;
    let g = static_aircraft_surface(terrain, xy(at), false).context("surface_z(false)")?;
    let d = static_aircraft_surface(terrain, xy(at), true).context("surface_z(true)")?;
    let fixed_deck_z = vera20k_core::sim::movement::ground_pose::corrected_deck_z(
        terrain,
        NativeCellIdentity::Real(terrain.index(at[0], at[1]).context("real cell index")?),
    );
    let appearance = scene
        .catalog
        .aircraft_appearance(type_id)
        .context("Requested Aircraft Rules identity not published")?;
    let threshold = d - g;
    let heights = BTreeSet::from([
        0,
        threshold.saturating_sub(1).max(0),
        threshold.max(0),
        threshold.saturating_add(1).max(0),
        2 * GROUND_LEVEL_HEIGHT_LEPTONS,
    ]);
    let mut shadows = Vec::new();
    for on_bridge in [false, true] {
        for &height in &heights {
            let world = [
                xy(at)[0],
                xy(at)[1],
                (if on_bridge { d } else { g }) + height,
            ];
            let pose = static_aircraft_shadow(
                terrain,
                AircraftShadowContext {
                    xyz: world,
                    on_bridge,
                    locomotor: appearance.locomotor,
                    is_dropship: appearance.is_dropship,
                    primary_facing: 0,
                    secondary_facing: 0,
                },
            );
            shadows.push(json!({"on_bridge":on_bridge,"height_above_selected_surface":height,"xyz":world,
                "pose":pose.map(|p| json!({"anchor":p.anchor,"world_z":p.world_z,"facing":p.facing,"slope":p.slope}))}));
        }
    }
    let negative = bridge_neighbor(at, cell.bridge_facts.raw_flags, false);
    let positive = bridge_neighbor(at, cell.bridge_facts.raw_flags, true);
    let neighbor = |at: Option<Cell>| {
        at.map(|p| {
            json!({"cell":p,
        "rawflags":terrain.cell(p[0],p[1]).map(|c| c.bridge_facts.raw_flags)})
        })
    };
    Ok(json!({
        "case":kind,"section":"Aircraft","key":key,"type":type_id,"cell":at,
        "rawflags":cell.bridge_facts.raw_flags,"rawflags_hex":format!("0x{:x}",cell.bridge_facts.raw_flags),
        "level":cell.level,"slope":cell.slope_type,"fixed_deck_level":cell.bridge_facts.fixed_deck_level,
        "low_bridge_layer":cell.bridge_layer.as_ref().is_some_and(|layer| layer.direction == BridgeDirection::Low),
        "low_bridge_tube":cell.is_low_bridge_tube_cell() && terrain.tube_at_cell(at[0],at[1]).is_some(),
        "fixed_deck_z":fixed_deck_z,"surface_z_false":g,"surface_z_true":d,
        "bridge_threshold_D_minus_G":threshold,"ground_G":g,"deck_D":d,
        "shadow_neighbor":neighbor(negative),"opposite_neighbor":neighbor(positive),
        "shadow_samples":shadows,"authoring":authored,
        "resource_provenance":{"terrain":terrain_evidence(install,scene,at)?,
            "rules":source_info(install,install.manager.ini_roots().rules())?,
            "art":source_info(install,install.manager.ini_roots().art())?,
            "model":source_info(install,appearance.model_file.as_deref().context("Aircraft model file unavailable")?)?},
    }))
}

fn render(scene: &MapScene, cases: &[Json], path: &Path) -> Result<Json> {
    let rect = scene.bounds.expand(24.);
    ensure!(
        rect.is_finite() && rect.width() > 0. && rect.height() > 0.,
        "invalid raster bounds"
    );
    let scale = (MAX_PNG_SIDE as f32 / rect.width().max(rect.height())).min(1.);
    let size = [
        (rect.width() * scale).ceil().max(1.) as u32,
        (rect.height() * scale).ceil().max(1.) as u32,
    ];
    let pixels = scene.visual.raster(rect, size, ViewOptions::default())?;
    let mut image = image::RgbaImage::from_raw(size[0], size[1], pixels)
        .context("invalid raster byte length")?;
    let colors = [
        [240, 80, 255, 255],
        [255, 70, 70, 255],
        [60, 255, 90, 255],
        [255, 200, 40, 255],
        [60, 220, 255, 255],
    ];
    let mut markers = Vec::new();
    for (index, case) in cases.iter().enumerate() {
        let at: Cell = serde_json::from_value(case["cell"].clone())?;
        let cell = scene
            .cells
            .iter()
            .find(|c| [c.rx, c.ry] == at)
            .context("marker cell missing")?;
        let point = egui::pos2(cell.screen_x + 30., cell.screen_y + 15.);
        let px = ((point.x - rect.min.x) / rect.width() * size[0] as f32).round() as i32;
        let py = ((point.y - rect.min.y) / rect.height() * size[1] as f32).round() as i32;
        let color = colors[index % colors.len()];
        for dy in -9_i32..=9 {
            for dx in -9_i32..=9 {
                let radius = dx * dx + dy * dy;
                if (49..=81).contains(&radius) || dx == 0 || dy == 0 {
                    let (x, y) = (px + dx, py + dy);
                    if x >= 0 && y >= 0 && x < size[0] as i32 && y < size[1] as i32 {
                        image.put_pixel(x as u32, y as u32, image::Rgba(color));
                    }
                }
            }
        }
        markers.push(json!({"case":case["case"],"cell":at,"pixel":[px,py],"rgba":color}));
    }
    image.save(path)?;
    Ok(
        json!({"path":path,"size":size,"world_rect":[rect.min.x,rect.min.y,rect.max.x,rect.max.y],
        "markers":markers,"note":"CPU scene raster with explicit cell crosshairs; not proof of native GLB rendering"}),
    )
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ensure!(
        args.len() == 4,
        "usage: aircraft_terrain_audit GAME_DIR INPUT_MAP OUTPUT_DIR MODEL_ASSET_DIR"
    );
    let game = PathBuf::from(&args[0]).canonicalize()?;
    let input = PathBuf::from(&args[1]).canonicalize()?;
    let retail_type = args[3]
        .to_str()
        .and_then(|v| v.strip_prefix("retail:"))
        .map(str::to_owned);
    let type_id = retail_type.as_deref().unwrap_or(TYPE);
    ensure!(
        !type_id.is_empty()
            && type_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_'),
        "Invalid Aircraft Rules ID"
    );
    let asset_dir = if retail_type.is_some() {
        None
    } else {
        Some(PathBuf::from(&args[3]).canonicalize()?)
    };
    ensure!(
        input.is_file() && game.is_dir() && asset_dir.as_ref().is_none_or(|p| p.is_dir()),
        "expected map file and resource directories"
    );
    let out = PathBuf::from(&args[2]);
    fs::create_dir_all(&out)?;
    let out = out.canonicalize()?;
    let output = out.join("aircraft-terrain.map");
    ensure!(output != input, "output must not replace INPUT_MAP");
    let original = MapResources::read(&input)?.unwrap_or_default();
    let mut original_install =
        Install::open_with_resources(&game, Some(original.clone()), &|| false)?;
    let input_name = input.to_str().context("INPUT_MAP path must be UTF-8")?;
    let original_scene = load_scene(&mut original_install, input_name)?;
    ensure!(
        !original_scene.cells.is_empty(),
        "input has no terrain cells"
    );
    let (resources, composition) = if let Some(asset_dir) = &asset_dir {
        compose_resources(&original_install, &original, asset_dir, &out.join("assets"))?
    } else {
        (
            original.clone(),
            json!({"method":"unmodified input resources; published retail VXL Rules identity", "rules_id":type_id, "model_is_authored_fixture":false, "rules_art_or_model_overlay_created":false}),
        )
    };
    let mut install = Install::open_with_resources(&game, Some(resources.clone()), &|| false)?;
    let scene = load_scene(&mut install, input_name)?;
    same_loaded_terrain(&original_scene, &scene)?;
    let appearance = scene
        .catalog
        .aircraft_appearance(type_id)
        .context("Requested Aircraft appearance missing")?;
    if let Some(asset_dir) = &asset_dir {
        ensure!(
            install
                .manager
                .get_ref("fit-drone.glb")
                .context("Authored GLB unavailable")?
                == bounded_read(&asset_dir.join("fit-drone.glb"), MAX_ASSET_BYTES)?.as_slice(),
            "Published GLB differs from supplied bytes"
        );
        ensure!(
            appearance
                .model_file
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case("fit-drone.glb")),
            "FITDRONE does not bind the supplied GLB"
        );
    } else {
        ensure!(
            appearance.model_source
                == ra2_map_assets::mission_resources::AircraftModelSource::Voxel
                && appearance.model_file.is_some()
                && appearance.bound_voxels.is_some(),
            "Requested Aircraft must bind actual published VXL/HVA resources"
        );
    }
    drop(original_scene);
    let original_doc = document(&scene)?;
    let mut doc = document(&scene)?;
    let bridge = high_bridge(&scene, &doc)?;
    let ends = bridge_ends(&scene, &doc)?;
    let low_bridge = scene.cells.iter().map(|c| [c.rx, c.ry]).find(|&at| {
        usable(&scene, &doc, at)
            && grid(&scene).ok().is_some_and(|terrain| {
                terrain.cell(at[0], at[1]).is_some_and(|cell| {
                    cell.bridge_layer
                        .as_ref()
                        .is_some_and(|layer| layer.direction == BridgeDirection::Low)
                })
            })
    });
    let mut reserved = BTreeSet::new();
    let mut chosen = Vec::new();
    if let Some(at) = bridge {
        reserved.insert(at);
        let ground_before = doc.terrain(at).context("missing bridge ground")?;
        let level = ground_before
            .level
            .checked_add(1)
            .context("bridge ground overflow")?;
        doc.set(
            Target::Terrain(at),
            Some(Value::Terrain(ra2_map_document::document::TerrainValue {
                level,
                ..ground_before
            })),
        )?;
        chosen.push((
            "terrain-bridge", at,
            json!({"origin":"existing interior non-anchor high bridge; ground raised one level without editing bridge anchors",
                "ground_level_before":ground_before.level,"ground_level_after":level,
                "purpose":"retained deck must not become local ground + four levels"}),
        ));
    }
    if let Some(at) = low_bridge {
        reserved.insert(at);
        chosen.push(("terrain-low-bridge",at,json!({"origin":"existing input low-bridge overlay layer; tube registration recorded separately; not a structural high-bridge claim"})));
    }
    for (kind, at) in ["terrain-end-negative", "terrain-end-positive"]
        .into_iter()
        .zip(ends)
    {
        if let Some(at) = at {
            reserved.insert(at);
            chosen.push((kind, at, json!({"origin":"existing structural span end; no terrain or bridge-anchor changes"})));
        }
    }
    let (ramp, evidence) = slope_case(&install, &scene, &mut doc, 1..=4, &mut reserved, bridge)?.context(
        "installed palette contains no genuine slope 1..4; cannot create mandatory ordinary ramp",
    )?;
    chosen.push(("terrain-ramp", ramp, evidence));
    let high_ramp = slope_case(&install, &scene, &mut doc, 17..=20, &mut reserved, bridge)?;
    let high_ramp_available = high_ramp.is_some();
    if let Some((at, evidence)) = high_ramp {
        chosen.push(("terrain-ramp-high", at, evidence));
    }
    let terrain = grid(&scene)?;
    let occupied: BTreeSet<_> = doc.record_iter().filter_map(|(_, r)| r.cell()).collect();
    let mut flats: Vec<_> = scene
        .cells
        .iter()
        .filter_map(|c| {
            let at = [c.rx, c.ry];
            let real = terrain.cell(c.rx, c.ry)?;
            (real.slope_type == 0
                && real.bridge_facts.raw_flags & 0x100 == 0
                && !real.ground_walk_blocked
                && usable(&scene, &doc, at)
                && !occupied.contains(&at)
                && doc.overlay(at).0 == NO_OVERLAY_ID
                && doc.terrain(at).is_some_and(|v| {
                    v.tile == real.source_tile_index && v.sub == real.source_sub_tile
                })
                && reserved.iter().all(|&other| distance(at, other) >= 5))
            .then_some(at)
        })
        .collect();
    flats.sort_unstable_by_key(|&at| (distance(at, ramp), at));
    chosen.push((
        "terrain-flat",
        *flats.first().context("no unoccupied flat nonbridge cell")?,
        json!({"origin":"existing input terrain"}),
    ));
    doc.set_ini(
        "Basic",
        "Name",
        Some(format!("Authored {type_id} terrain audit fixture").into_bytes()),
    )?;
    doc.set_ini(
        "Basic",
        "Author",
        Some(b"Authored audit terrain, model provenance in manifest".to_vec()),
    )?;
    let mut keys = Vec::new();
    for (_, at, _) in &chosen {
        let id = doc.add_record("Aircraft", *at, "Neutral", type_id)?;
        keys.push(
            doc.record(id)
                .context("new aircraft record missing")?
                .key
                .clone(),
        );
    }
    doc.commit("Authored installed-TMP aircraft terrain audit");
    let bytes = doc.snapshot().bytes()?;
    // First verify the exact serialized bytes, then save and perform a fresh
    // sidecar/resource install + normal path load (no retained scene mutation).
    let probe = load_scene_bytes(
        &mut install,
        "aircraft-terrain.map",
        "serialized authored fixture".into(),
        bytes.clone(),
        Instant::now(),
    )?;
    ensure!(
        grid(&probe)?
            .cell(ramp[0], ramp[1])
            .is_some_and(|c| (1..=4).contains(&c.slope_type)),
        "normal reload did not retain ordinary TMP ramp"
    );
    drop(probe);
    fs::write(&output, bytes)?;
    resources.write(&output)?;
    let reopened = MapResources::read(&output)?.context("saved sidecar missing")?;
    ensure!(
        reopened == resources.for_map(&output)?,
        "sidecar resource round trip changed source selection"
    );
    let mut reopened_install = Install::open_with_resources_from_revision(
        &game,
        Some(reopened.clone()),
        original_install.base_revision().clone(),
        &|| false,
    )?;
    let reloaded = load_scene(
        &mut reopened_install,
        output.to_str().context("output path must be UTF-8")?,
    )?;
    let reloaded_doc = document(&reloaded)?;
    let mut cases = Vec::new();
    for ((kind, at, authoring), key) in chosen.into_iter().zip(keys) {
        ensure!(
            reloaded_doc
                .record_iter()
                .any(|(_, r)| r.section == "Aircraft"
                    && r.key == key
                    && r.type_id() == type_id
                    && r.cell() == Some(at)),
            "aircraft record {key} did not survive reload"
        );
        let mut case = case_manifest(
            &reopened_install,
            &reloaded,
            kind,
            at,
            &key,
            authoring,
            type_id,
        )?;
        let record = reloaded_doc
            .record_iter()
            .find_map(|(_, r)| (r.section == "Aircraft" && r.key == key).then_some(r))
            .context("reloaded Aircraft record missing")?;
        case["record_value"] = json!(String::from_utf8_lossy(&record.value));
        let slope = case["slope"].as_u64().context("slope evidence")?;
        match kind {
            "terrain-bridge" => ensure!(
                case["rawflags"].as_u64().unwrap_or(0) & 0x100 != 0
                    && ["shadow_neighbor", "opposite_neighbor"]
                        .iter()
                        .all(|key| case[*key]["rawflags"].as_u64().unwrap_or(0) & 0x100 != 0)
                    && case["bridge_threshold_D_minus_G"].as_i64().unwrap_or(0)
                        >= i64::from(GROUND_LEVEL_HEIGHT_LEPTONS)
                    && case["bridge_threshold_D_minus_G"].as_i64().unwrap_or(0)
                        != 4 * i64::from(GROUND_LEVEL_HEIGHT_LEPTONS),
                "interior bridge lost on reload"
            ),
            "terrain-end-negative" | "terrain-end-positive" => ensure!(
                case["rawflags"].as_u64().unwrap_or(0) & 0x100 != 0
                    && (case["shadow_neighbor"]["rawflags"].as_u64().unwrap_or(0) & 0x100 != 0)
                        == (kind == "terrain-end-positive")
                    && (case["opposite_neighbor"]["rawflags"].as_u64().unwrap_or(0) & 0x100 != 0)
                        == (kind == "terrain-end-negative"),
                "span-end topology did not survive reload"
            ),
            "terrain-low-bridge" => ensure!(
                grid(&reloaded)?.cell(at[0], at[1]).is_some_and(|c| c
                    .bridge_layer
                    .as_ref()
                    .is_some_and(|layer| layer.direction == BridgeDirection::Low)),
                "low bridge did not survive reload"
            ),
            "terrain-ramp" => ensure!((1..=4).contains(&slope), "ordinary ramp changed on reload"),
            "terrain-ramp-high" => ensure!(
                (17..=20).contains(&slope),
                "high TMP slope changed on reload"
            ),
            "terrain-flat" => ensure!(
                slope == 0 && case["rawflags"].as_u64().unwrap_or(0) & 0x100 == 0,
                "flat cell changed on reload"
            ),
            _ => unreachable!(),
        }
        cases.push(case);
    }
    // Save/reload must retain all original records and all unedited raw terrain.
    for (_, old) in original_doc.record_iter() {
        ensure!(
            reloaded_doc.record_iter().any(|(_, new)| old == new),
            "original map record changed: {}:{}",
            old.section,
            old.key
        );
    }
    for cell in &scene.cells {
        let at = [cell.rx, cell.ry];
        if !reserved.contains(&at) {
            ensure!(
                original_doc.terrain(at) == reloaded_doc.terrain(at),
                "unedited map terrain changed at {at:?}"
            );
        }
    }
    let raster = match render(&reloaded, &cases, &out.join("aircraft-terrain.png")) {
        Ok(report) => report,
        Err(error) => {
            json!({"unavailable":format!("{error:#}"),"positions":"see exact record cells in cases"})
        }
    };
    let structural = grid(&reloaded)?;
    let high_bridge_cells = reloaded
        .cells
        .iter()
        .filter(|c| {
            structural
                .cell(c.rx, c.ry)
                .is_some_and(|r| r.bridge_facts.raw_flags & 0x100 != 0)
        })
        .count();
    let manifest = json!({
        "schema":2,"authored_fixture":true,"retail_map":false,"retail_model_binding":retail_type.is_some(),"model_is_authored_fixture":asset_dir.is_some(),
        "scope":"Real input map and installed TMPs; public resource loading, document records, save/reload and static shadow queries. No native application/render parity claim.",
        "input_map":input,"output_map":output,"output_sidecar":MapResources::sidecar(&output),
        "game_directory":game,"input_resources":original,"output_resources":reopened,
        "resource_composition":composition,"theater":reloaded.source.header.theater,
        "case_availability":{"terrain-bridge":bridge.is_some(),"structural_high_bridge_cells":high_bridge_cells,
            "bridge_unavailable_reason":if bridge.is_none() {Some("No eligible interior structural high bridge with both span neighbors and D-G >= one level; low bridges do not imply a high-bridge case")} else {None},
            "terrain-end-negative":ends[0].is_some(),"terrain-end-positive":ends[1].is_some(),
            "terrain-low-bridge":low_bridge.is_some(),"terrain-ramp":true,"terrain-ramp-high":high_ramp_available,
            "high_ramp_unavailable_reason":if high_ramp_available {None} else {Some("No slope 17..20 found in the installed pristine palette")},"terrain-flat":true},
        "cases":cases,"raster":raster,"diagnostics":reloaded.diagnostics,
        "preservation_checks":{"resource_composition_kept_input_terrain":true,"original_records_retained":true,"unedited_raw_terrain_retained":true},
        "bounds":{"png_max_side":MAX_PNG_SIDE,"tmp_footprint_max_cells":MAX_RAMP_CELLS,
            "placement_attempts_per_slope_family":MAX_PLACEMENT_ATTEMPTS,"model_max_bytes":MAX_ASSET_BYTES},
    });
    let manifest_path = out.join("manifest.json");
    fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest)?)?;
    println!(
        "Authored fixture: {}\nManifest: {}",
        output.display(),
        manifest_path.display()
    );
    Ok(())
}
