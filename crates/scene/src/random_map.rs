//! Asset-backed random-map construction. Runs on the map loader worker.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::assets::Install;
use ra2_map_document::random_map::RandomMapOptions;
use ra2_map_i18n::{source, tr};
use vera20k_core::{
    map::rmg::{
        self, Stage,
        build::{self, GenerationPoint, ResolvedTheaterInputs},
        phases::shore::TileBlocks,
        theater_blocks::TheaterTileBlocks,
    },
    rules::{ruleset::RuleSet, terrain_asset_catalog::TerrainAssetLoadPhase},
};
pub fn generate(
    install: &mut Install,
    options: &RandomMapOptions,
    cancelled: &dyn Fn() -> bool,
    progress: &dyn Fn(&'static str),
) -> Result<Vec<u8>> {
    options.validate()?;
    ensure!(!cancelled(), tr!(map.random_map_generation_canceled));
    let theater_name = rmg::emit::theater_name(options.terrain.theater);
    install.activate_theater(theater_name)?;
    let ares = install.manager.ships_ares();
    let _dialect = vera20k_core::rules::ares_switch::read_ares_way(ares);
    progress(source!(map.preparing_random_map_terrain_templates));
    let mut owner = ra2_map_assets::mission_resources::rules_process_owner(&install.manager, None)
        .map_err(anyhow::Error::msg)
        .with_context(|| tr!(map.could_not_prepare_random_map_rules))?;
    // The editor generates a standalone map without a selected game mode.
    owner.prepare_random_map_preview(None, theater_name, true)?;
    let processed = owner
        .prepared_random_map_rules()
        .with_context(|| tr!(map.missing_random_map_rules))?;
    let art = owner.fixed_art();
    let mut rules = RuleSet::from_processed_rules(processed)?;
    rules.install_art_data(vera20k_core::rules::art_data::ArtRegistry::from_ini(art));
    rules.bind_terrain_assets(
        &install.manager,
        install.theater.extension,
        TerrainAssetLoadPhase::Fresh,
    );
    let mut settings = rmg::RmgSettings::load(&install.manager);
    let ares_urban = (ares && options.terrain.urban_areas)
        .then(|| rmg::tech_catalog::resolve_ares_urban(&settings, processed, art));
    let resolved = ResolvedTheaterInputs::from_theater(
        &install.theater,
        &rules.terrain_rules,
        rules.overlay_registry(),
        rules.general.cliff_back_impassability,
        &settings.extras,
    );
    let blocks = TheaterTileBlocks::build(&install.theater.lookup, |name| {
        install.manager.get_ref(name)
    });
    if let Some(missing) =
        blocks.missing_cliff_tile(&install.theater.lookup, resolved.ids.cliffs.cliff_set)
    {
        return Err(missing).with_context(|| tr!(map.missing_cliff_terrain_templates_random_map));
    }
    let tech_types = rmg::tech_catalog::resolve(processed.neutral_tech_buildings(), art);
    let tech = if options.tech_buildings {
        tech_types.as_slice()
    } else {
        &[]
    };
    ensure!(!cancelled(), tr!(map.random_map_generation_canceled));
    let mut recipe = options.clone();
    let mut accepted = None;
    // Rejection sampling keeps the requested configuration and determinism,
    // while skipping native candidates whose surviving regions lack starts.
    // The odd step visits distinct 16-bit seeds. Never return a partial map.
    for attempt in 0..16 {
        ensure!(!cancelled(), tr!(map.random_map_generation_canceled));
        recipe.terrain.seed = (options.terrain.seed + attempt * 7919) & 0xffff;
        // The engine selects civilian style families from this candidate's
        // seed. Resolve again after a rejected candidate so the saved recipe
        // regenerates the same catalog as the engine's setup/load paths.
        if recipe.terrain.wants_vera_catalog() {
            settings.vera_urban = rmg::tech_catalog::resolve_vera_urban(
                &rules,
                art,
                &tech_types,
                &settings.extras,
                install.theater.extension,
                theater_name,
                recipe.terrain.seed_u16(),
                |file| install.manager.contains(file),
            );
        }
        // Keep the editor's retry seeds reproducible without borrowing the
        // running game's Main stream for Ares' urban unit picks.
        let main = vera20k_core::sim::rng::MainRng::new(u64::from(recipe.terrain.seed_u16()));
        let main_draw = || main.next_u32();
        let candidate = generate_candidate(
            &recipe,
            &settings,
            &resolved,
            &blocks,
            build::GenerationObjects {
                tech_types: tech,
                urban_areas: ares_urban.as_ref().map(|catalog| {
                    rmg::phases::urban_areas::UrbanInputs {
                        catalog,
                        main_draw: &main_draw,
                    }
                }),
                ares,
            },
            &mut |stage| {
                if cancelled() {
                    return;
                }
                progress(match stage {
                    GenerationPoint::Initial => source!(map.generating_terrain_water),
                    GenerationPoint::After(Stage::Starts) => {
                        source!(map.placing_player_starts_resources)
                    }
                    GenerationPoint::After(Stage::Tiberium) => {
                        source!(map.generating_hills_terrain_transitions)
                    }
                    GenerationPoint::After(Stage::Hills) => {
                        source!(map.generating_forests_terrain_details)
                    }
                    _ => return,
                });
            },
        );
        if valid_starts(&candidate, recipe.terrain.num_players) {
            accepted = Some(candidate);
            break;
        }
        progress(source!(map.trying_another_layout_fit_all_player));
    }
    ensure!(!cancelled(), tr!(map.random_map_generation_canceled));
    let mut generated = accepted.with_context(|| tr!(map.there_no_room_all_player_starts))?;
    normalize_water_levels(&mut generated.map_file, &resolved.ids, &blocks);
    if !options.ore {
        generated
            .map_file
            .overlays
            .retain(|e| !matches!(e.overlay_id, 27..=38 | 102..=113));
        generated
            .map_file
            .terrain_objects
            .retain(|t| !t.name.starts_with("TIBTRE"));
    } else if !options.gems {
        for entry in &mut generated.map_file.overlays {
            if matches!(entry.overlay_id, 27..=38) {
                entry.overlay_id += 75;
            }
        }
    }
    progress(source!(map.encoding_random_map));
    let bytes = recipe.map_bytes(&generated.map_file, ares, |tile| {
        let tile = if tile < 0 { resolved.ids.clear } else { tile };
        u16::try_from(tile)
            .ok()
            .and_then(|id| install.catalog.raw_tiles.get(&id).copied())
            .with_context(|| tr!(map.random_terrain_tile_tile_no_matching, tile = tile))
    })?;
    Ok(vera20k_core::util::ini_writer::set_ini_values(
        &bytes,
        "RandomMap",
        &[("EditorRequestedSeed", &options.terrain.seed.to_string())],
    ))
}

/// The engine finalizer assigns multi-cell water the TMP-relative height,
/// while single-cell water retains the initial map height (4). Anchor each
/// connected water surface to its shoreline, keeping elevated lakes separate.
fn normalize_water_levels(
    map: &mut vera20k_core::map::map_file::MapFile,
    ids: &rmg::TileIds,
    blocks: &dyn TileBlocks,
) {
    use std::collections::{HashMap, HashSet, VecDeque};
    if ids.water_base < 0 {
        return;
    }
    let index: HashMap<_, _> = map
        .cells
        .iter()
        .enumerate()
        .map(|(i, c)| ((i32::from(c.rx), i32::from(c.ry)), i))
        .collect();
    let water = |tile| (ids.water_base..ids.water_base + 14).contains(&tile);
    let relative_height = |tile, sub: u8| {
        blocks
            .block(tile)
            .and_then(|b| b.subtiles.get(sub as usize))
            .and_then(|s| *s)
            .map_or(0, |s| s.height)
    };
    let mut visited = HashSet::new();
    for first in 0..map.cells.len() {
        if !water(map.cells[first].tile_index) || !visited.insert(first) {
            continue;
        }
        let mut queue = VecDeque::from([first]);
        let mut component = vec![];
        let mut shores = [0usize; 128];
        let mut fallback = 0;
        while let Some(i) = queue.pop_front() {
            component.push(i);
            let cell = &map.cells[i];
            fallback = fallback.max(
                cell.z
                    .saturating_sub(relative_height(cell.tile_index, cell.sub_tile)),
            );
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let Some(&n) = index.get(&(i32::from(cell.rx) + dx, i32::from(cell.ry) + dy))
                else {
                    continue;
                };
                let next = &map.cells[n];
                if water(next.tile_index) {
                    if visited.insert(n) {
                        queue.push_back(n);
                    }
                } else if ids.shore >= 0 && (ids.shore..ids.shore + 42).contains(&next.tile_index) {
                    let base = next
                        .z
                        .saturating_sub(relative_height(next.tile_index, next.sub_tile));
                    if let Some(count) = shores.get_mut(base as usize) {
                        *count += 1;
                    }
                }
            }
        }
        let base = shores
            .iter()
            .enumerate()
            .filter(|(_, count)| **count > 0)
            .max_by_key(|(level, count)| (**count, *level))
            .map_or(fallback, |(level, _)| level as u8);
        for i in component {
            let cell = &mut map.cells[i];
            cell.z = base
                .saturating_add(relative_height(cell.tile_index, cell.sub_tile))
                .min(127);
        }
    }
}

struct Candidate {
    map_file: vera20k_core::map::map_file::MapFile,
    unfilled_start_slots: usize,
}

fn generate_candidate(
    recipe: &RandomMapOptions,
    settings: &rmg::RmgSettings,
    resolved: &ResolvedTheaterInputs,
    blocks: &(dyn TileBlocks + Sync),
    objects: build::GenerationObjects<'_>,
    observe: &mut dyn FnMut(GenerationPoint),
) -> Candidate {
    let (mut generated, _) = build::generate_map_observed(
        &recipe.terrain,
        settings,
        resolved,
        blocks,
        &objects,
        &mut |view| observe(view.point()),
    )
    .into_parts();
    // The game applies this trace after loading its synthetic INI. Bake
    // the final values into the exported scenario, which loads as a map.
    if let Some(light) = generated.construction_trace.lighting {
        let [red, green, blue] = light.rgb_percent.map(|value| f64::from(value) / 100.0);
        let level = f64::from(light.level_units)
            / f64::from(vera20k_core::map::lighting::GROUND_LEVEL_UNIT_SCALE);
        generated
            .map_file
            .ini
            .merge(&vera20k_core::rules::ini_parser::IniFile::from_str(
                &format!(
                    "[Lighting]\nRed={red:.6}\nGreen={green:.6}\nBlue={blue:.6}\nLevel={level:.6}\n"
                ),
            ));
    }
    Candidate {
        map_file: generated.map_file,
        unfilled_start_slots: generated.unfilled_start_slots,
    }
}

fn valid_starts(generated: &Candidate, players: i32) -> bool {
    use std::collections::BTreeSet;
    use vera20k_core::map::playfield::PlayfieldBounds;
    let map = &generated.map_file;
    if generated.unfilled_start_slots != 0 || map.waypoints.len() != players as usize {
        return false;
    }
    let bounds = PlayfieldBounds::from_map_header(&map.header);
    let mut unique = BTreeSet::new();
    (0..players as u32).all(|slot| {
        map.waypoints.get(&slot).is_some_and(|start| {
            unique.insert((start.rx, start.ry))
                && map.cells.iter().any(|cell| {
                    (cell.rx, cell.ry) == (start.rx, start.ry)
                        && bounds.contains_height_aware_packed(
                            cell.rx.into(),
                            cell.ry.into(),
                            cell.z as i8,
                            0,
                        )
                })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vera20k_core::map::{
        map_file::MapCell,
        rmg::phases::shore::{SubTile, TileBlock},
    };

    #[test]
    fn water_surfaces_follow_shores_without_flattening_separate_elevated_lakes() {
        struct Blocks(TileBlock);
        impl TileBlocks for Blocks {
            fn block(&self, _: i32) -> Option<&TileBlock> {
                Some(&self.0)
            }
        }
        let blocks = Blocks(TileBlock {
            width: 1,
            height: 1,
            subtiles: vec![Some(SubTile::default())],
        });
        let mut ids = rmg::TileIds::from_keys(&Default::default());
        ids.water_base = 100;
        ids.shore = 200;
        let mut map = rmg::emit::empty_map_file(&Default::default(), 70, 70);
        let cell = |rx, ry, tile_index, z| MapCell {
            rx,
            ry,
            tile_index,
            z,
            sub_tile: 0,
            legacy_ice_byte: 0,
        };
        map.cells = vec![
            cell(20, 20, 100, 0),
            cell(21, 20, 108, 4),
            cell(22, 20, 200, 4),
            cell(30, 30, 100, 0),
            cell(31, 30, 108, 4),
            cell(32, 30, 200, 8),
            cell(40, 40, 0, 9),
        ];
        normalize_water_levels(&mut map, &ids, &blocks);
        assert_eq!(
            map.cells.iter().map(|c| c.z).collect::<Vec<_>>(),
            [4, 4, 4, 8, 8, 8, 9]
        );
    }
}
