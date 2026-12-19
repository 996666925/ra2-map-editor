//! Map-authored production restrictions and the original values needed to remove them.
use crate::document::MapDocument;
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::{source, tr};
use std::collections::{BTreeMap, BTreeSet};
use vera20k_core::rules::{
    locomotor_type::LocomotorKind,
    object_type::{BuildCategory, ObjectCategory},
    ruleset::RuleSet,
};

const SETTINGS: &str = "YRMapEditorProduction";
// Keep each original field independent so opaque bytes can round-trip unchanged.
const AI_BUILDINGS: &str = "YRMapEditorProductionAIBuildThis";
const TECH_LEVEL: &str = "TechLevel";
const BUILDING_TECH_LEVEL: &[u8] = b"2147483647";
const FIELDS: [(&str, &str, &[u8]); 3] = [
    ("YRMapEditorProductionTechLevel", TECH_LEVEL, b"-1"),
    ("YRMapEditorProductionBuildLimit", "BuildLimit", b"0"),
    (AI_BUILDINGS, "AIBuildThis", b"no"),
];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Restriction {
    Air,
    Naval,
    Land,
    Infantry,
    Buildings,
    Defenses,
    SuperweaponBuildings,
    Spies,
    StolenTech,
}

impl Restriction {
    pub const ALL: [Self; 9] = [
        Self::Air,
        Self::Naval,
        Self::Land,
        Self::Infantry,
        Self::Buildings,
        Self::Defenses,
        Self::SuperweaponBuildings,
        Self::Spies,
        Self::StolenTech,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Air => "Air",
            Self::Naval => "Naval",
            Self::Land => "LandVehicles",
            Self::Infantry => "Infantry",
            Self::Buildings => "Buildings",
            Self::Defenses => "Defenses",
            Self::SuperweaponBuildings => "SuperweaponBuildings",
            Self::Spies => "Spies",
            Self::StolenTech => "StolenTech",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Air => source!(settings.ban_air_unit_production),
            Self::Naval => source!(settings.ban_naval_unit_production),
            Self::Land => source!(settings.ban_land_vehicle_production),
            Self::Infantry => source!(settings.ban_infantry_production),
            Self::Buildings => source!(settings.ban_all_building_construction),
            Self::Defenses => source!(settings.ban_defense_construction),
            Self::SuperweaponBuildings => source!(settings.ban_superweapon_facility_construction),
            Self::Spies => source!(settings.ban_spy_production),
            Self::StolenTech => source!(settings.ban_stolen_tech_unit_production),
        }
    }
}

pub type Restrictions = BTreeSet<Restriction>;
pub type Inventory = BTreeMap<String, Restrictions>;

/// Project from the same processed Rules types the engine uses for production.
pub fn inventory(rules: &RuleSet) -> Inventory {
    use Restriction::*;
    let mut inventory = Inventory::new();
    for object in rules.all_objects() {
        let groups = inventory.entry(object.id.clone()).or_default();
        let flies = object.category == ObjectCategory::Aircraft
            || object.considered_aircraft
            || object.jumpjet
            || matches!(
                object.locomotor,
                LocomotorKind::Fly | LocomotorKind::Jumpjet
            );
        match object.category {
            ObjectCategory::Aircraft => {
                groups.insert(Air);
            }
            ObjectCategory::Vehicle if object.naval => {
                groups.insert(Naval);
            }
            ObjectCategory::Vehicle if !flies => {
                groups.insert(Land);
            }
            ObjectCategory::Infantry => {
                groups.insert(Infantry);
            }
            ObjectCategory::Building => {
                groups.insert(Buildings);
                if object.build_cat == Some(BuildCategory::Combat) {
                    groups.insert(Defenses);
                }
                // Mirror the shell's construction gate, including its BuildTech exception.
                if !rules.is_build_tech(&object.id)
                    && object
                        .super_weapon
                        .as_deref()
                        .and_then(|id| rules.super_weapon(id))
                        .is_some_and(|weapon| weapon.disableable_from_shell)
                {
                    groups.insert(SuperweaponBuildings);
                }
            }
            _ => {}
        }
        if flies && object.category != ObjectCategory::Building {
            groups.insert(Air);
        }
        if object.agent {
            groups.insert(Spies);
        }
        if object.requires_stolen_allied_tech
            || object.requires_stolen_soviet_tech
            || object.requires_stolen_third_tech
        {
            groups.insert(StolenTech);
        }
    }
    inventory
}

pub fn read(doc: &MapDocument) -> Restrictions {
    Restriction::ALL
        .into_iter()
        .filter(|item| doc.ini_text(SETTINGS, item.key()) == "yes")
        .collect()
}

fn targets<'a>(
    selected: &Restrictions,
    inventory: &'a Inventory,
) -> (BTreeSet<&'a str>, BTreeSet<&'a str>) {
    let mut wanted = BTreeSet::new();
    let mut buildings = BTreeSet::new();
    for (id, groups) in inventory {
        if !groups.is_disjoint(selected) {
            wanted.insert(id.as_str());
            if groups.contains(&Restriction::Buildings) {
                buildings.insert(id.as_str());
            }
        }
    }
    (wanted, buildings)
}

fn blocked_value<'a>(
    id: &str,
    key: &str,
    default: &'a [u8],
    buildings: &BTreeSet<&str>,
) -> &'a [u8] {
    // Defense and generated-base choosers use signed TechLevel comparisons.
    if key == TECH_LEVEL && buildings.contains(id) {
        BUILDING_TECH_LEVEL
    } else {
        default
    }
}

pub(crate) fn blocked_ai_buildings(doc: &MapDocument) -> BTreeSet<String> {
    doc.ini_entries(AI_BUILDINGS)
        .into_iter()
        .map(|(_, id, _)| id.to_ascii_uppercase())
        .collect()
}

/// Check the actual map overrides as well as the saved switches so a refreshed
/// inventory or direct INI edit can be synchronized without toggling a switch.
pub fn needs_apply(doc: &MapDocument, selected: &Restrictions, inventory: &Inventory) -> bool {
    let (wanted, buildings) = targets(selected, inventory);
    for (section, key, default) in FIELDS {
        let expected = if section == AI_BUILDINGS {
            &buildings
        } else {
            &wanted
        };
        let saved = doc.physical_ini_entries(section);
        if saved.len() != expected.len()
            || saved
                .iter()
                .any(|(_, id, _)| !expected.contains(id.as_str()))
            || expected.iter().any(|id| {
                physical_value(doc, id, key).ok().flatten().as_deref()
                    != Some(blocked_value(id, key, default, &buildings))
            })
        {
            return true;
        }
    }
    let blocked = buildings.into_iter().map(str::to_ascii_uppercase).collect();
    crate::mission::ids(doc, crate::mission::Kind::House)
        .iter()
        .any(|house| crate::base_nodes::has_blocked_active_node(doc, house, &blocked))
}

/// Restrict normal factory qualification and project authored AI base plans
/// without removing any placed objects from the scenario.
pub fn apply(
    doc: &mut MapDocument,
    selected: &Restrictions,
    inventory: Option<&Inventory>,
) -> Result<usize> {
    let (wanted, buildings) = if selected.is_empty() {
        (BTreeSet::new(), BTreeSet::new())
    } else {
        let inventory = inventory.context(tr!(settings.current_game_resources_no_available))?;
        ensure!(
            !inventory.is_empty(),
            tr!(settings.current_game_resources_no_available)
        );
        targets(selected, inventory)
    };
    doc.atomic(|doc| {
        let previous_buildings = blocked_ai_buildings(doc);
        for (section, key, default) in FIELDS {
            let expected = if section == AI_BUILDINGS {
                &buildings
            } else {
                &wanted
            };
            let mut retained = BTreeSet::new();
            for (_, id, backup) in doc.physical_ini_entries(section) {
                ensure!(
                    retained.insert(id.clone()),
                    tr!(
                        settings.duplicate_production_restriction_backup_id,
                        id = id,
                        key = key
                    )
                );
                let original = match backup.as_slice() {
                    b"-" => None,
                    [b'+', bytes @ ..] => Some(bytes.to_vec()),
                    _ => anyhow::bail!(tr!(
                        settings.invalid_production_restriction_backup_id_key,
                        id = id,
                        key = key
                    )),
                };
                let current = physical_value(doc, &id, key)?;
                let current = current.as_deref();
                let blocked = blocked_value(&id, key, default, &buildings);
                // Legacy maps used -1 even for buildings. Preserve the original
                // backup while migrating between the two limits.
                let managed = current == Some(default)
                    || (key == TECH_LEVEL
                        && previous_buildings.contains(&id.to_ascii_uppercase())
                        && current == Some(BUILDING_TECH_LEVEL));
                if !expected.contains(id.as_str()) {
                    if managed {
                        doc.set_ini(&id, key, original)?;
                    }
                    doc.set_ini(section, &id, None)?;
                } else if current != Some(blocked) {
                    if managed {
                        doc.set_ini(&id, key, Some(blocked.to_vec()))?;
                    } else {
                        apply_field(doc, section, &id, key, blocked)?;
                    }
                }
            }
            for &id in expected {
                if !retained.contains(id) {
                    apply_field(
                        doc,
                        section,
                        id,
                        key,
                        blocked_value(id, key, default, &buildings),
                    )?;
                }
            }
        }
        let blocked = blocked_ai_buildings(doc);
        for house in crate::mission::ids(doc, crate::mission::Kind::House) {
            if crate::base_nodes::has_production_nodes(doc, &house, &blocked) {
                let plan = crate::base_nodes::read(doc, &house).with_context(|| {
                    tr!(
                        settings.cannot_apply_production_restrictions_base,
                        house = house
                    )
                })?;
                crate::base_nodes::write(doc, &house, &plan)?;
            }
        }
        let previous = read(doc);
        for item in Restriction::ALL {
            if selected.contains(&item) != previous.contains(&item) {
                doc.set_ini(
                    SETTINGS,
                    item.key(),
                    selected.contains(&item).then(|| b"yes".to_vec()),
                )?;
            }
        }
        Ok(wanted.len())
    })
}

fn physical_value(doc: &MapDocument, id: &str, key: &str) -> Result<Option<Vec<u8>>> {
    let mut entries = doc
        .physical_ini_entries(id)
        .into_iter()
        .filter(|(_, name, _)| name == key);
    let value = entries.next().map(|(_, _, value)| value);
    ensure!(
        entries.next().is_none(),
        tr!(
            settings.duplicate_fields_id_key_prevent_saving,
            id = id,
            key = key
        )
    );
    Ok(value)
}

fn apply_field(
    doc: &mut MapDocument,
    section: &str,
    id: &str,
    key: &str,
    blocked: &[u8],
) -> Result<()> {
    let backup = match physical_value(doc, id, key)? {
        Some(value) => [b"+", value.as_slice()].concat(),
        None => b"-".to_vec(),
    };
    doc.set_ini(section, id, Some(backup))?;
    doc.set_ini(id, key, Some(blocked.to_vec()))?;
    Ok(())
}

#[cfg(test)]
mod tests;
