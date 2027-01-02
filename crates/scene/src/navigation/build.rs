//! Build a static description once per snapshot. A different mover or map
//! boundary only needs another projection of these facts, with no asset I/O.
use super::{Endpoint, Grid, Node, Options, Profile, Reason, Tube, Unit};
use crate::work::checkpoint;
use anyhow::Result;
use ra2_map_assets::{
    assets::Install,
    mission_resources::{load_scenario_rules, rules_process_owner},
};
use ra2_map_document::source::SourceMap;
use std::collections::HashMap;
use vera20k_core::{
    map::{
        bridge_facts::high_bridge_stamp_for_overlay,
        map_file::MapFile,
        playfield::size_diamond_contains,
        resolved_terrain::{ResolvedTerrainGrid, recalc_zone_type},
        tile_variant_selector::TileVariantSelectorCache,
        tubes::{NativeMapTubeReceipt, RawTubeSection, construct_raw_tube_section},
    },
    rules::{
        art_data::ArtRegistry,
        locomotor_type::SpeedType,
        object_type::ObjectCategory,
        process_owner::NativeScenarioRulesPrefix,
        ruleset::RuleSet,
        terrain_asset_catalog::TerrainAssetLoadPhase,
        terrain_rules::{LandType, SpeedCostProfile},
    },
    sim::{production::building_movement_blocking_cells, rng::SimRng},
    util::direction::direction_delta,
};

mod mover;
#[cfg(test)]
mod tests;
use mover::Mover;

pub struct World {
    width: u16,
    height: u16,
    cells: Vec<Cell>,
    objects: HashMap<[u16; 2], Vec<(Obstacle, String)>>,
    units: Vec<(Unit, Mover)>,
    tubes: HashMap<Endpoint, Tube>,
    incomplete: bool,
}

struct Cell {
    at: [u16; 2],
    level: i16,
    slope: u8,
    transition: bool,
    deck: Option<i16>,
    outside: bool,
    land: Option<LandType>,
    zone: u8,
    speeds: Speeds,
}

#[derive(Default)]
struct Speeds {
    known: u8,
    positive: u8,
}

impl From<&SpeedCostProfile> for Speeds {
    fn from(costs: &SpeedCostProfile) -> Self {
        let mut mask = Self::default();
        for &speed in SpeedType::ALL_WITH_LAND_ROWS {
            if let Some(bits) = costs.cost_for_speed_type(speed) {
                let value = f32::from_bits(bits.bits());
                if value.is_finite() {
                    mask.known |= 1 << speed as u8;
                    if value > 0. {
                        mask.positive |= 1 << speed as u8;
                    }
                }
            }
        }
        mask
    }
}

#[derive(Clone, Copy)]
enum Obstacle {
    Fixed(Reason),
    Tree(u8),
    Crushable,
}

pub fn build(
    install: &mut Install,
    name: &str,
    origin: String,
    bytes: Vec<u8>,
    options: &Options,
    cancelled: &dyn Fn() -> bool,
) -> Result<Grid> {
    prepare(install, name, origin, bytes, cancelled)?.project(options, cancelled)
}

pub fn prepare(
    install: &mut Install,
    name: &str,
    origin: String,
    bytes: Vec<u8>,
    cancelled: &dyn Fn() -> bool,
) -> Result<World> {
    checkpoint(cancelled)?;
    let _dialect = vera20k_core::rules::ares_switch::read_ares_way(install.manager.ships_ares());
    let (_, map) = SourceMap::parse_with_assets(
        name.into(),
        origin,
        bytes,
        install.manager.ships_ares(),
        &install.manager,
    )?;
    checkpoint(cancelled)?;
    install.activate_scenario_theater(&map)?;
    let mut owner = rules_process_owner(&install.manager, None).map_err(anyhow::Error::msg)?;
    let prefix = if map
        .ini
        .section_or_empty("Basic")
        .read_bool("MultiplayerOnly", false)
    {
        NativeScenarioRulesPrefix::NonCampaign(None)
    } else {
        NativeScenarioRulesPrefix::Campaign(None)
    };
    let (mut rules, _, art, _) = load_scenario_rules(&mut owner, prefix, &map.ini)
        .map_err(anyhow::Error::msg)?
        .into_parts();
    checkpoint(cancelled)?;
    rules.install_art_data(ArtRegistry::from_ini(&art));
    rules.bind_terrain_assets(
        &install.manager,
        install.theater.extension,
        TerrainAssetLoadPhase::Fresh,
    );
    checkpoint(cancelled)?;

    let mut cache = TileVariantSelectorCache::default();
    let mut rng = SimRng::new(0);
    let mut random = || rng.next_u32();
    let mut selector = cache.begin_load(&mut random);
    let terrain = ResolvedTerrainGrid::build_with_variant_selector(
        &map,
        Some(&install.theater),
        Some(&install.manager),
        Some(&rules.terrain_rules),
        Some(rules.overlay_registry()),
        Some(&rules.terrain_object_types),
        true,
        rules.general.cliff_back_impassability,
        &mut |low, _| low,
        &mut selector,
    );
    checkpoint(cancelled)?;
    let mut world = World {
        width: terrain.width(),
        height: terrain.height(),
        cells: Vec::new(),
        objects: HashMap::new(),
        units: rules
            .object_list
            .iter()
            .filter_map(Mover::from_object)
            .collect(),
        tubes: HashMap::new(),
        incomplete: false,
    };
    world.units.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    world.collect_objects(&map, &rules, &terrain, cancelled)?;
    world.collect_tubes(&map, &terrain);
    for (i, c) in terrain.iter().enumerate() {
        if i.is_multiple_of(2048) {
            checkpoint(cancelled)?;
        }
        if !size_diamond_contains(
            map.header.width as i32,
            map.header.height as i32,
            (c.rx as i16, c.ry as i16),
        ) {
            continue;
        }
        let deck = terrain.corrected_high_bridge_deck_level((c.rx, c.ry));
        if c.bridge_facts.has_structural_bridge() && deck.is_none() {
            world.incomplete = true;
        }
        // Recompute outside and object occupancy separately. The cached zone
        // class also includes zero-mask (passable) Phobos terrain objects.
        let zone = recalc_zone_type(
            false,
            c.overlay_zone_type,
            c.land_type,
            c.speed_costs.wheel,
            None,
        );
        let land =
            LandType::from_index(c.land_type).filter(|_| terrain.radar_color_valid(c.rx, c.ry));
        world.cells.push(Cell {
            at: [c.rx, c.ry],
            level: i16::from(c.level as i8),
            slope: c.slope_type,
            transition: c.bridge_transition,
            deck,
            outside: c.outside_playfield,
            land,
            zone,
            speeds: Speeds::from(&c.speed_costs),
        });
    }
    checkpoint(cancelled)?;
    Ok(world)
}

impl World {
    pub fn project(&self, options: &Options, cancelled: &dyn Fn() -> bool) -> Result<Grid> {
        checkpoint(cancelled)?;
        let mut grid = Grid::new(self.width, self.height);
        let (unit, mover) = Mover::select(&self.units, options);
        grid.unit_id = unit.map(|u| u.id.clone());
        grid.units = self.units.iter().map(|(unit, _)| unit.clone()).collect();
        grid.profile = unit.map_or(options.profile, |u| u.profile);
        grid.incomplete = self.incomplete || mover.is_none();
        if grid.profile != Profile::Naval {
            grid.tubes.clone_from(&self.tubes);
        }
        for (index, cell) in self.cells.iter().enumerate() {
            if index.is_multiple_of(2048) {
                checkpoint(cancelled)?;
            }
            let at = Endpoint {
                cell: cell.at,
                deck: false,
            };
            let outside = !options.full_map && cell.outside;
            let reason = if outside {
                Reason::Outside
            } else if let Some(mover) = mover {
                let ground = mover.ground(cell);
                if let Some(objects) = self.objects.get(&cell.at)
                    && let Some((reason, source)) = mover.obstacle(objects)
                    && (matches!(ground, Reason::Open | Reason::Unknown)
                        || !matches!(reason, Reason::Conditional | Reason::Unknown))
                {
                    grid.sources.insert(at, source.to_owned());
                    reason
                } else {
                    ground
                }
            } else {
                Reason::Unknown
            };
            grid.set(
                at,
                Node {
                    height: cell.level,
                    slope: cell.slope,
                    transition: cell.transition,
                    reason,
                },
            );
            if let Some(height) = cell.deck {
                let reason = if outside {
                    Reason::Outside
                } else {
                    mover.map_or(Reason::Unknown, |m| m.deck(cell))
                };
                grid.set(
                    Endpoint { deck: true, ..at },
                    Node {
                        height,
                        slope: 0,
                        transition: cell.transition,
                        reason,
                    },
                );
            }
        }
        checkpoint(cancelled)?;
        Ok(grid)
    }

    fn collect_objects(
        &mut self,
        map: &MapFile,
        rules: &RuleSet,
        terrain: &ResolvedTerrainGrid,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let registry = rules.overlay_registry();
        let in_map = |x: u16, y: u16| {
            size_diamond_contains(
                map.header.width as i32,
                map.header.height as i32,
                (x as i16, y as i16),
            )
        };
        for (i, overlay) in map.overlays.iter().enumerate() {
            if i.is_multiple_of(1024) {
                checkpoint(cancelled)?;
            }
            if !in_map(overlay.rx, overlay.ry) {
                continue;
            }
            let id = overlay.overlay_id;
            // An authored high bridge without a usable SHP or CellAnim
            // never stamps the structural flag. Its missing lanes can affect
            // connectivity beyond the cell that owns the overlay.
            if high_bridge_stamp_for_overlay(id).is_some()
                && terrain
                    .corrected_high_bridge_deck_level((overlay.rx, overlay.ry))
                    .is_none()
            {
                self.incomplete = true;
            }
            let block = match registry.flags(id) {
                None => Obstacle::Fixed(Reason::Unknown),
                Some(f) if f.crushable => Obstacle::Crushable,
                Some(f) if f.wall => Obstacle::Fixed(Reason::Wall),
                Some(f) if f.land_wheel_speed_zero || f.is_a_rock => {
                    Obstacle::Fixed(Reason::Overlay)
                }
                _ => continue,
            };
            let name = registry
                .name(id)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("#{id}"));
            self.objects
                .entry([overlay.rx, overlay.ry])
                .or_default()
                .push((block, name));
        }
        let snow = map.header.theater.eq_ignore_ascii_case("SNOW");
        for (i, tree) in map.terrain_objects.iter().enumerate() {
            if i.is_multiple_of(1024) {
                checkpoint(cancelled)?;
            }
            let Some((kind, offsets)) = rules
                .terrain_object_type_case_insensitive(&tree.name)
                .and_then(|kind| Some((kind, kind.occupied_cell_offsets().ok()?)))
                .filter(|(_, offsets)| !offsets.is_empty())
            else {
                if in_map(tree.rx, tree.ry) {
                    self.unknown_object([tree.rx, tree.ry], &tree.name);
                }
                continue;
            };
            let bits = (kind.raw_occupation_bits(snow) & 7) as u8;
            if bits == 0
                || kind.is_passable(
                    rules.general.tibtree_is_passable,
                    rules.general.terrain_is_passable,
                )
            {
                continue;
            }
            for (dx, dy) in offsets {
                if let Some((x, y)) = tree
                    .rx
                    .checked_add_signed(dx)
                    .zip(tree.ry.checked_add_signed(dy))
                    && in_map(x, y)
                {
                    self.objects
                        .entry([x, y])
                        .or_default()
                        .push((Obstacle::Tree(bits), tree.name.clone()));
                }
            }
        }
        for (i, entity) in map.entities.iter().enumerate() {
            if i.is_multiple_of(1024) {
                checkpoint(cancelled)?;
            }
            if !entity.category.is_structure() {
                continue;
            }
            let origin = (entity.cell_x, entity.cell_y);
            let Some(building) =
                rules.object_in_category(ObjectCategory::Building, &entity.type_id)
            else {
                if in_map(origin.0, origin.1) {
                    self.unknown_object(origin.into(), &entity.type_id);
                }
                continue;
            };
            // Object entry ignores these buildings before resolving their
            // footprint. A Firestorm wall depends on its owner's live state.
            if building.invisible_in_game
                || (rules.ares() && building.building_type_ext().is_passable)
            {
                continue;
            }
            if !building.foundation.valid() {
                if in_map(origin.0, origin.1) {
                    self.unknown_object(origin.into(), &entity.type_id);
                }
                continue;
            }
            let reason =
                if building.gate || (rules.ares() && building.building_type_ext().firestorm_wall) {
                    Reason::Conditional
                } else {
                    Reason::Building
                };
            for (x, y) in
                building_movement_blocking_cells(origin, &building.foundation, building.bib)
            {
                if !in_map(x, y) {
                    continue;
                }
                self.objects
                    .entry([x, y])
                    .or_default()
                    .push((Obstacle::Fixed(reason), entity.type_id.clone()));
            }
        }
        Ok(())
    }

    fn unknown_object(&mut self, at: [u16; 2], name: &str) {
        self.incomplete = true;
        self.objects
            .entry(at)
            .or_default()
            .push((Obstacle::Fixed(Reason::Unknown), name.to_owned()));
    }

    fn collect_tubes(&mut self, map: &MapFile, terrain: &ResolvedTerrainGrid) {
        let mut receipt = NativeMapTubeReceipt::default();
        if construct_raw_tube_section(
            RawTubeSection::from_ini(&map.ini),
            &mut receipt,
            &mut |_| true,
            &mut || 0,
        )
        .is_err()
        {
            self.incomplete = true;
        }
        let ground = |cell: (u16, u16)| Endpoint {
            cell: cell.into(),
            deck: false,
        };
        for row in receipt.entries {
            let fact = row.fact;
            let tube = Tube {
                exit: ground(fact.exit),
                direction: u8::try_from(fact.direction)
                    .ok()
                    .filter(|&d| d < 8)
                    .unwrap_or(8),
                length: tube_length(fact.entry, fact.exit, &fact.path_steps).unwrap_or(0),
            };
            self.tubes
                .entry(ground(fact.entry))
                .and_modify(|existing| {
                    self.incomplete = true;
                    existing.direction = 8;
                })
                .or_insert(tube);
        }
        // The engine creates a directional shell for a Tunnel tile without
        // an explicit entry. Its exit is itself, so it constrains adjacent
        // movement without introducing any new connection across the map.
        for fact in terrain.tube_facts() {
            self.tubes.entry(ground(fact.entry)).or_insert(Tube {
                exit: ground(fact.entry),
                direction: fact.direction as u8,
                length: 0,
            });
        }
    }
}

fn tube_length(start: (u16, u16), end: (u16, u16), steps: &[i32]) -> Option<u32> {
    let mut length = 0;
    let (mut x, mut y) = (i32::from(start.0), i32::from(start.1));
    for &step in steps {
        let (dx, dy) = direction_delta(step.try_into().ok()?)?;
        x += dx;
        y += dy;
        length += if dx != 0 && dy != 0 { 1414 } else { 1000 };
    }
    ((x, y) == (i32::from(end.0), i32::from(end.1)) && length > 0).then_some(length)
}
