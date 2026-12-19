//! Room defaults and forced options shared by the GUI and external Agents.
use crate::document::MapDocument;
use ra2_map_i18n::{source, tr};
use std::collections::BTreeMap;
pub const FIELDS: [(&str, &str, i32, i32, i32, bool); 15] = [
    ("GameSpeed", source!(playtest.game_speed), 1, 0, 6, false),
    (
        "Credits",
        source!(settings.starting_credits),
        10000,
        0,
        1_000_000,
        false,
    ),
    (
        "UnitCount",
        source!(settings.starting_units),
        0,
        0,
        100,
        false,
    ),
    ("TechLevel", source!(playtest.tech_level), 10, 1, 10, false),
    ("ShortGame", source!(settings.short_game), 0, 0, 1, true),
    ("Bases", source!(settings.start_mcv), 1, 0, 1, true),
    (
        "BridgeDestroy",
        source!(settings.destroyable_bridges_hint),
        1,
        0,
        1,
        true,
    ),
    (
        "Superweapons",
        source!(playtest.superweapons),
        1,
        0,
        1,
        true,
    ),
    (
        "BuildOffAlly",
        source!(settings.build_near_allied_structures),
        0,
        0,
        1,
        true,
    ),
    ("Crates", source!(common.random_crates), 0, 0, 1, true),
    (
        "MCVRedeploy",
        source!(settings.redeployable_mcv),
        1,
        0,
        1,
        true,
    ),
    ("FogOfWar", source!(settings.fog_war), 0, 0, 1, true),
    (
        "MultiEngineer",
        source!(settings.multi_engineer_capture),
        0,
        0,
        1,
        true,
    ),
    (
        "HarvesterTruce",
        source!(settings.harvester_truce_hint),
        0,
        0,
        1,
        true,
    ),
    (
        "AlliesAllowed",
        source!(settings.game_allying),
        0,
        0,
        1,
        true,
    ),
];
const CHECKS: [(&str, &str); 8] = [
    ("chkShortGame", "ShortGame"),
    ("chkRedeplMCV", "MCVRedeploy"),
    ("chkCrates", "Crates"),
    ("chkMultiEng", "MultiEngineer"),
    ("chkIngameAllying", "AlliesAllowed"),
    ("chkDestrBridges", "BridgeDestroy"),
    ("chkSuperWeapons", "Superweapons"),
    ("chkBuildOffAlly", "BuildOffAlly"),
];
const DROPS: [(&str, &str); 3] = [
    ("cmbCredits", "Credits"),
    ("cmbStartingUnits", "UnitCount"),
    ("cmbGameSpeedCap", "GameSpeed"),
];
const CREDIT: [i32; 9] = [100000, 30000, 20000, 15000, 12500, 10000, 7500, 5000, 2500];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub defaults: BTreeMap<String, Option<i32>>,
    pub forced: BTreeMap<String, Option<i32>>,
    original_defaults: BTreeMap<String, Option<i32>>,
    original_forced: BTreeMap<String, Option<i32>>,
}
fn switch(raw: &str) -> Option<i32> {
    match raw.trim().chars().next()?.to_ascii_lowercase() {
        '1' | 'y' | 't' => Some(1),
        '0' | 'n' | 'f' => Some(0),
        _ => None,
    }
}
fn parse_value(raw: &str, field: &(&str, &str, i32, i32, i32, bool)) -> Option<i32> {
    let (_, _, _, min, max, boolean) = *field;
    let value = if boolean {
        switch(raw)
    } else {
        raw.trim().parse().ok()
    }?;
    (min..=max).contains(&value).then_some(value)
}
impl Draft {
    /// None restores inheritance. Values use semantic units, never legacy drop-down indexes.
    pub fn set(&mut self, forced: bool, key: &str, value: Option<i32>) -> anyhow::Result<()> {
        let field = FIELDS
            .iter()
            .find(|f| f.0.eq_ignore_ascii_case(key))
            .ok_or_else(|| anyhow::anyhow!(tr!(settings.unknown_room_option_key, key = key)))?;
        anyhow::ensure!(
            value.is_none_or(|v| (field.3..=field.4).contains(&v)),
            tr!(
                settings.room_option_key_min_max,
                key = field.0,
                min = field.3,
                max = field.4
            )
        );
        let values = if forced {
            &mut self.forced
        } else {
            &mut self.defaults
        };
        values.insert(field.0.into(), value);
        Ok(())
    }
    pub fn read(doc: &MapDocument) -> Self {
        let parse_section = |section: &str| {
            let mut out = BTreeMap::new();
            for (_, key, bytes) in doc.ini_entries(section) {
                if let Some(field) = FIELDS.iter().find(|f| f.0.eq_ignore_ascii_case(&key))
                    && let Some(v) = parse_value(&String::from_utf8_lossy(&bytes), field)
                {
                    out.insert(field.0.to_owned(), v);
                }
            }
            out
        };
        let defaults = parse_section("DefaultSpawnIniOptions");
        let mut forced = BTreeMap::new();
        for (control, name) in CHECKS {
            if let Some((_, _, bytes)) = doc
                .ini_entries("ForcedOptions")
                .into_iter()
                .find(|(_, k, _)| k.eq_ignore_ascii_case(control))
                && let Some(v) = switch(&String::from_utf8_lossy(&bytes))
            {
                forced.insert(name.into(), v);
            }
        }
        for (control, name) in DROPS {
            if let Some((_, _, bytes)) = doc
                .ini_entries("ForcedOptions")
                .into_iter()
                .find(|(_, k, _)| k.eq_ignore_ascii_case(control))
                && let Ok(i) = String::from_utf8_lossy(&bytes).trim().parse::<usize>()
            {
                let value = match name {
                    "Credits" => CREDIT.get(i).copied(),
                    "UnitCount" => {
                        if i <= 10 {
                            Some(10 - i as i32)
                        } else {
                            None
                        }
                    }
                    _ => {
                        if i <= 6 {
                            Some(i as i32)
                        } else {
                            None
                        }
                    }
                };
                if let Some(v) = value {
                    forced.insert(name.into(), v);
                }
            }
        }
        for (key, value) in parse_section("ForcedSpawnIniOptions") {
            forced.insert(key, value);
        }
        for name in ["Credits", "UnitCount", "Bases"] {
            let raw = doc.ini_text("Basic", name);
            if (name == "Bases" || raw.trim() != "-1")
                && let Some(field) = FIELDS.iter().find(|f| f.0 == name)
                && let Some(v) = parse_value(&raw, field)
            {
                forced.insert(name.into(), v);
            }
        }
        let mut defaults = defaults
            .into_iter()
            .map(|(k, v)| (k, Some(v)))
            .collect::<BTreeMap<_, _>>();
        let mut forced = FIELDS
            .iter()
            .map(|(k, ..)| (k.to_string(), forced.get(*k).copied()))
            .collect::<BTreeMap<_, _>>();
        let original_defaults = defaults.clone();
        let original_forced = forced.clone();
        // Keep all rows present in each draft so the UI can edit any field.
        for (key, ..) in FIELDS {
            defaults.entry(key.into()).or_insert(None);
            forced.entry(key.into()).or_insert(None);
        }
        Self {
            defaults,
            forced,
            original_defaults,
            original_forced,
        }
    }
    pub fn apply(&self, doc: &mut MapDocument) -> anyhow::Result<()> {
        for values in [&self.defaults, &self.forced] {
            for (key, value) in values {
                let field = FIELDS.iter().find(|f| f.0 == key).ok_or_else(|| {
                    anyhow::anyhow!(tr!(settings.unknown_room_option_key, key = key))
                })?;
                anyhow::ensure!(
                    value.is_none_or(|v| (field.3..=field.4).contains(&v)),
                    tr!(settings.room_option_key_out_range, key = key)
                );
            }
        }
        doc.atomic(|doc| {
            for (key, value) in &self.defaults {
                if self.original_defaults.get(key).copied().flatten() != *value {
                    doc.set_ini(
                        "DefaultSpawnIniOptions",
                        key,
                        value.map(|v| v.to_string().into_bytes()),
                    )?;
                }
            }
            for (key, value) in &self.forced {
                if self.original_forced.get(key).copied().flatten() != *value {
                    // Legacy controls and Basic can otherwise shadow a newly edited
                    // ForcedSpawnIniOptions value, or resurrect an explicitly removed lock.
                    for (control, name) in CHECKS.into_iter().chain(DROPS) {
                        if name == key {
                            for (_, old, _) in doc.ini_entries("ForcedOptions") {
                                if old.eq_ignore_ascii_case(control) {
                                    doc.set_ini("ForcedOptions", &old, None)?;
                                }
                            }
                        }
                    }
                    if matches!(key.as_str(), "Credits" | "UnitCount" | "Bases") {
                        for (_, old, _) in doc.ini_entries("Basic") {
                            if old.eq_ignore_ascii_case(key) {
                                doc.set_ini("Basic", &old, None)?;
                            }
                        }
                    }
                    doc.set_ini(
                        "ForcedSpawnIniOptions",
                        key,
                        value.map(|v| v.to_string().into_bytes()),
                    )?;
                }
            }
            Ok(())
        })
    }
}
