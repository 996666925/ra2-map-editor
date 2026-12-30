//! Map-wide settings read by the pinned engine, independent of geometry and lighting.
//!
//! Owners: map::basic::{parse_basic_section, parse_special_flags_section},
//! map::skirmish_scenarios::SkirmishScenarioRecord::concrete_from_ini,
//! sim::scenario_bootstrap::initialize_campaign_current_house and
//! sim::game_options::GameOptions::from_multiplayer_dialog_settings.
//! MultiplayerOnly is the editor's existing mission/skirmish classification.
use crate::document::MapDocument;
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::{source, tr};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Listing,
    Environment,
    Special,
    Campaign,
    Media,
    Multiplayer,
    Loadout,
    LoadoutOverrides,
}

impl Group {
    pub const ALL: [Self; 8] = [
        Self::Listing,
        Self::Environment,
        Self::Special,
        Self::Campaign,
        Self::Media,
        Self::Multiplayer,
        Self::Loadout,
        Self::LoadoutOverrides,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::LoadoutOverrides => source!(settings.loadout_overrides),
            Self::Loadout => source!(settings.loadout),
            Self::Listing => source!(settings.basic_information),
            Self::Environment => source!(settings.resources_scenario_rules),
            Self::Special => source!(settings.special_rules),
            Self::Campaign => source!(settings.missions_campaign_flow),
            Self::Media => source!(settings.music_movies),
            Self::Multiplayer => source!(settings.multiplayer_defaults),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Boolean,
    Integer(i32, i32),
    Fraction,
    Text(usize),
    Briefing,
    Speed,
    Choice(&'static [&'static str]),
    Units,
    Limits,
    NonNegativeNumber,
}

pub struct Field {
    pub group: Group,
    pub snow_only: bool,
    pub section: &'static str,
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
}

const fn basic(group: Group, key: &'static str, label: &'static str, kind: Kind) -> Field {
    Field {
        snow_only: false,
        group,
        section: "Basic",
        key,
        label,
        kind,
    }
}
const fn ice(section: &'static str, key: &'static str, label: &'static str, kind: Kind) -> Field {
    Field {
        snow_only: true,
        group: Group::Environment,
        section,
        key,
        label,
        kind,
    }
}

const fn loadout(
    section: &'static str,
    key: &'static str,
    label: &'static str,
    kind: Kind,
) -> Field {
    Field {
        snow_only: false,
        group: Group::Loadout,
        section,
        key,
        label,
        kind,
    }
}

const fn loadout_override(
    section: &'static str,
    key: &'static str,
    label: &'static str,
    kind: Kind,
) -> Field {
    Field {
        snow_only: false,
        group: Group::LoadoutOverrides,
        section,
        key,
        label,
        kind,
    }
}

const fn special(key: &'static str, label: &'static str) -> Field {
    Field {
        snow_only: false,
        group: Group::Special,
        section: "SpecialFlags",
        key,
        label,
        kind: Kind::Boolean,
    }
}
const fn multiplayer(key: &'static str, label: &'static str, kind: Kind) -> Field {
    Field {
        snow_only: false,
        group: Group::Multiplayer,
        section: "MultiplayerDialogSettings",
        key,
        label,
        kind,
    }
}

// Name/Author and MaxPlayers/start waypoints remain owned by the existing
// map-information controls. NewINIFormat is structural, never a metadata edit.
pub const FIELDS: &[Field] = &[
    basic(
        Group::Listing,
        "Briefing",
        source!(settings.map_description),
        Kind::Briefing,
    ),
    basic(
        Group::Listing,
        "GameMode",
        source!(settings.allowed_game_modes),
        Kind::Text(255),
    ),
    basic(
        Group::Listing,
        "MinPlayers",
        source!(settings.minimum_players),
        Kind::Integer(2, crate::new_map::MAX_PLAYERS as i32),
    ),
    basic(
        Group::Listing,
        "Official",
        source!(settings.mark_official_map),
        Kind::Boolean,
    ),
    basic(
        Group::Listing,
        "MultiplayerOnly",
        source!(settings.multiplayer_map),
        Kind::Boolean,
    ),
    basic(
        Group::Environment,
        "TiberiumGrowthEnabled",
        source!(settings.enable_ore_growth_system),
        Kind::Boolean,
    ),
    ice(
        "Map",
        "VeraIce",
        source!(settings.use_vera_breakable_ice),
        Kind::Boolean,
    ),
    basic(
        Group::Environment,
        "IceGrowthEnabled",
        source!(settings.enable_ice_growth),
        Kind::Boolean,
    ),
    ice(
        "General",
        "VeraIceRisk",
        source!(settings.ice_risk),
        Kind::Boolean,
    ),
    ice(
        "General",
        "IceCrackingWeight",
        source!(settings.ice_cracking_weight),
        Kind::NonNegativeNumber,
    ),
    ice(
        "General",
        "IceBreakingWeight",
        source!(settings.ice_breaking_weight),
        Kind::NonNegativeNumber,
    ),
    ice(
        "AudioVisual",
        "IceGrowthRate",
        source!(settings.ice_growth_rate),
        Kind::NonNegativeNumber,
    ),
    ice(
        "AudioVisual",
        "IceSolidifyFrameTime",
        source!(settings.ice_solidify_frames),
        Kind::Integer(0, i32::MAX),
    ),
    ice(
        "AudioVisual",
        "VeraThinIceFrames",
        source!(settings.thin_ice_frames),
        Kind::Integer(0, i32::MAX),
    ),
    basic(
        Group::Environment,
        "VeinGrowthEnabled",
        source!(settings.enable_vein_growth),
        Kind::Boolean,
    ),
    basic(
        Group::Environment,
        "TiberiumDeathToVisceroid",
        source!(settings.ore_deaths_spawn_visceroids_ares),
        Kind::Boolean,
    ),
    basic(
        Group::Environment,
        "FreeRadar",
        source!(settings.free_radar),
        Kind::Boolean,
    ),
    basic(
        Group::Environment,
        "FillSilos",
        source!(settings.fill_silos_start),
        Kind::Boolean,
    ),
    basic(
        Group::Environment,
        "TrainCrate",
        source!(settings.trains_carry_crates),
        Kind::Boolean,
    ),
    basic(
        Group::Environment,
        "TruckCrate",
        source!(settings.trucks_carry_crates),
        Kind::Boolean,
    ),
    basic(
        Group::Environment,
        "IgnoreGlobalAITriggers",
        source!(settings.ignore_global_ai_triggers),
        Kind::Boolean,
    ),
    Field {
        snow_only: false,
        group: Group::Environment,
        section: "General",
        key: "SpySatPasses",
        label: source!(settings.spy_sat_passes),
        kind: Kind::Boolean,
    },
    loadout(
        "Basic",
        "StartingDropships",
        source!(settings.starting_dropships),
        Kind::Integer(0, 3),
    ),
    loadout(
        "Basic",
        "AllowableUnits",
        source!(settings.allowable_units),
        Kind::Units,
    ),
    loadout(
        "Basic",
        "AllowableUnitMaximums",
        source!(settings.unit_limits),
        Kind::Limits,
    ),
    loadout(
        "General",
        "DropshipDelivery",
        source!(settings.dropship_delivery),
        Kind::Choice(&["Default", "Trigger", "Paradrop", "Chrono"]),
    ),
    loadout(
        "General",
        "DropshipMoney",
        source!(settings.dropship_money),
        Kind::Integer(-1, i32::MAX),
    ),
    loadout(
        "General",
        "DropshipCostMultiplier",
        source!(settings.dropship_multiplier),
        Kind::NonNegativeNumber,
    ),
    loadout(
        "General",
        "DropshipAddUnusedMoney",
        source!(settings.dropship_unused),
        Kind::Boolean,
    ),
    loadout(
        "General",
        "DropshipOpenAtStart",
        source!(settings.dropship_open),
        Kind::Boolean,
    ),
    loadout(
        "General",
        "DropshipWait",
        source!(settings.dropship_wait),
        Kind::Choice(&["Countdown", "All"]),
    ),
    loadout(
        "General",
        "DropshipCountdown",
        source!(settings.dropship_timer),
        Kind::Integer(5, 300),
    ),
    loadout(
        "General",
        "DropshipStartCountdown",
        source!(settings.dropship_start_timer),
        Kind::Integer(0, 10),
    ),
    loadout(
        "General",
        "DropshipType",
        source!(settings.dropship_type),
        Kind::Choice(&["Modern", "Legacy", "Sidebar"]),
    ),
    loadout(
        "General",
        "DropshipStyle",
        source!(settings.dropship_style),
        Kind::Choice(&[
            "Auto",
            "Flightline",
            "CoastalAirbase",
            "SignalCorps",
            "RedAlert",
            "WinterDepot",
            "Dominion",
            "PsiGrid",
            "CliffsideDock",
            "TransportHarbor",
            "Hangar",
        ]),
    ),
    loadout(
        "General",
        "DropshipTheme",
        source!(settings.dropship_theme),
        Kind::Text(127),
    ),
    loadout(
        "General",
        "Dropship1FixedUnits",
        source!(settings.dropship_1_fixed),
        Kind::Units,
    ),
    loadout(
        "General",
        "Dropship1InitialUnits",
        source!(settings.dropship_1_initial),
        Kind::Units,
    ),
    loadout(
        "General",
        "Dropship2FixedUnits",
        source!(settings.dropship_2_fixed),
        Kind::Units,
    ),
    loadout(
        "General",
        "Dropship2InitialUnits",
        source!(settings.dropship_2_initial),
        Kind::Units,
    ),
    loadout(
        "General",
        "Dropship3FixedUnits",
        source!(settings.dropship_3_fixed),
        Kind::Units,
    ),
    loadout(
        "General",
        "Dropship3InitialUnits",
        source!(settings.dropship_3_initial),
        Kind::Units,
    ),
    loadout(
        "General",
        "DropshipCarriers",
        source!(settings.dropship_carriers),
        Kind::Units,
    ),
    loadout(
        "General",
        "DropshipCarrierSizeLimit",
        source!(settings.dropship_capacity),
        Kind::Limits,
    ),
    loadout_override(
        "General",
        "DropshipCount",
        source!(settings.dropship_count_override),
        Kind::Integer(0, 3),
    ),
    loadout_override(
        "General",
        "DropshipAllowableUnits",
        source!(settings.dropship_units_override),
        Kind::Units,
    ),
    loadout_override(
        "General",
        "DropshipAllowableUnitMaximums",
        source!(settings.dropship_limits_override),
        Kind::Limits,
    ),
    loadout_override(
        "Basic",
        "DropshipLoadout.StartingDropships",
        source!(settings.phobos_count),
        Kind::Integer(0, 3),
    ),
    loadout_override(
        "Basic",
        "DropshipLoadout.Money",
        source!(settings.phobos_budget),
        Kind::Integer(-1, i32::MAX),
    ),
    loadout_override(
        "Basic",
        "DropshipLoadout.CostMultiplier",
        source!(settings.phobos_cost),
        Kind::NonNegativeNumber,
    ),
    loadout_override(
        "Basic",
        "DropshipLoadout.OpenAtStart",
        source!(settings.phobos_open),
        Kind::Boolean,
    ),
    loadout_override(
        "Basic",
        "DropshipLoadout.AddUnusedMoneyToPlayer",
        source!(settings.phobos_unused),
        Kind::Boolean,
    ),
    special("MCVDeploy", source!(settings.deploy_starting_mcvs)),
    special(
        "InitialVeteran",
        source!(settings.elite_starting_combat_units),
    ),
    special("TiberiumGrows", source!(settings.ore_grows_denser)),
    special(
        "TiberiumSpreads",
        source!(settings.ore_spreads_adjacent_cells),
    ),
    special("DestroyableBridges", source!(settings.destroyable_bridges)),
    special("Inert", source!(settings.disable_world_damage)),
    special("FogOfWar", source!(settings.special_rule_fog_war)),
    special(
        "HarvesterImmune",
        source!(settings.exclude_harvesters_automatic_targeting),
    ),
    basic(
        Group::Campaign,
        "Player",
        source!(settings.mission_player_house),
        Kind::Text(19),
    ),
    basic(
        Group::Campaign,
        "HomeCell",
        source!(settings.initial_camera_waypoint),
        Kind::Integer(0, i32::MAX),
    ),
    basic(
        Group::Campaign,
        "AltHomeCell",
        source!(settings.alternate_camera_waypoint),
        Kind::Integer(0, i32::MAX),
    ),
    basic(
        Group::Campaign,
        "NextScenario",
        source!(settings.next_mission_map),
        Kind::Text(259),
    ),
    basic(
        Group::Campaign,
        "AltNextScenario",
        source!(settings.alternate_next_mission_map),
        Kind::Text(259),
    ),
    basic(
        Group::Campaign,
        "TimerInherit",
        source!(settings.inherit_previous_mission_timer),
        Kind::Boolean,
    ),
    basic(
        Group::Campaign,
        "CarryOverMoney",
        source!(settings.money_carry_over_fraction),
        Kind::Fraction,
    ),
    basic(
        Group::Campaign,
        "CarryOverCap",
        source!(settings.money_carry_over_cap),
        Kind::Integer(-1, i32::MAX),
    ),
    basic(
        Group::Campaign,
        "SkipScore",
        source!(settings.skip_mission_score),
        Kind::Boolean,
    ),
    basic(
        Group::Campaign,
        "EndOfGame",
        source!(settings.end_campaign_victory),
        Kind::Boolean,
    ),
    basic(
        Group::Campaign,
        "OneTimeOnly",
        source!(settings.return_menu_victory),
        Kind::Boolean,
    ),
    basic(
        Group::Campaign,
        "SkipMapSelect",
        source!(settings.skip_campaign_map_selection),
        Kind::Boolean,
    ),
    basic(
        Group::Media,
        "Theme",
        source!(settings.starting_theme),
        Kind::Text(127),
    ),
    basic(
        Group::Media,
        "Intro",
        source!(settings.intro_movie),
        Kind::Text(127),
    ),
    basic(
        Group::Media,
        "Brief",
        source!(settings.briefing_movie),
        Kind::Text(127),
    ),
    basic(
        Group::Media,
        "Action",
        source!(settings.mission_start_movie),
        Kind::Text(127),
    ),
    basic(
        Group::Media,
        "Win",
        source!(settings.victory_movie),
        Kind::Text(127),
    ),
    basic(
        Group::Media,
        "Lose",
        source!(settings.defeat_movie),
        Kind::Text(127),
    ),
    basic(
        Group::Media,
        "PostScore",
        source!(settings.post_score_movie),
        Kind::Text(127),
    ),
    basic(
        Group::Media,
        "PreMapSelect",
        source!(settings.pre_map_selection_movie),
        Kind::Text(127),
    ),
    multiplayer("Bases", source!(settings.start_mcvs), Kind::Boolean),
    multiplayer(
        "Money",
        source!(settings.default_starting_credits),
        Kind::Integer(0, i32::MAX),
    ),
    multiplayer(
        "UnitCount",
        source!(settings.default_starting_unit_count),
        Kind::Integer(0, i32::MAX),
    ),
    multiplayer(
        "TechLevel",
        source!(settings.default_tech_level),
        Kind::Integer(0, 10),
    ),
    multiplayer(
        "GameSpeed",
        source!(settings.default_game_speed),
        Kind::Speed,
    ),
    multiplayer(
        "BridgeDestruction",
        source!(settings.multiplayer_bridge_destruction),
        Kind::Boolean,
    ),
    multiplayer("Shroud", source!(settings.initial_shroud), Kind::Boolean),
    multiplayer(
        "TiberiumGrows",
        source!(settings.multiplayer_ore_growth),
        Kind::Boolean,
    ),
    multiplayer("Crates", source!(common.random_crates), Kind::Boolean),
    multiplayer(
        "HarvesterTruce",
        source!(settings.harvester_truce),
        Kind::Boolean,
    ),
    multiplayer(
        "MultiEngineer",
        source!(settings.multi_engineer_capture),
        Kind::Boolean,
    ),
    multiplayer(
        "AllyChangeAllowed",
        source!(settings.allow_alliance_changes),
        Kind::Boolean,
    ),
    multiplayer("ShortGame", source!(playtest.short_game), Kind::Boolean),
    multiplayer(
        "SuperWeaponsAllowed",
        source!(settings.allow_superweapons),
        Kind::Boolean,
    ),
    multiplayer(
        "BuildOffAlly",
        source!(settings.build_off_allies),
        Kind::Boolean,
    ),
    multiplayer(
        "FogOfWar",
        source!(settings.multiplayer_fog_war),
        Kind::Boolean,
    ),
    multiplayer(
        "MCVRedeploys",
        source!(settings.allow_mcv_redeployment),
        Kind::Boolean,
    ),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub values: BTreeMap<(&'static str, &'static str), String>,
}

impl Draft {
    pub fn read(doc: &MapDocument) -> Self {
        Self {
            values: FIELDS
                .iter()
                .map(|field| {
                    let mut value = doc.ini_text(field.section, field.key);
                    if matches!(field.kind, Kind::Briefing) {
                        value = value.replace('@', "\n");
                    }
                    ((field.section, field.key), value)
                })
                .collect(),
        }
    }

    /// Preserve existing Mod/legacy values; validate only deliberate changes.
    pub fn validate(&self, original: &Self) -> Result<()> {
        ensure!(
            self.values.len() == FIELDS.len(),
            tr!(settings.map_information_fields_incomplete)
        );
        for field in FIELDS {
            let value = self
                .values
                .get(&(field.section, field.key))
                .context(tr!(settings.map_information_field_missing))?;
            if Some(value) == original.values.get(&(field.section, field.key)) {
                continue;
            }
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            ensure!(
                !value.contains(';')
                    && !value.chars().any(|c| c.is_control()
                        && !(matches!(field.kind, Kind::Briefing) && matches!(c, '\n' | '\r'))),
                tr!(
                    settings.field_contains_unsupported_semicolon_control,
                    field = ra2_map_i18n::text(field.label)
                )
            );
            match field.kind {
                Kind::Boolean => ensure!(
                    matches!(value, "yes" | "no"),
                    tr!(
                        settings.field_off_default,
                        field = ra2_map_i18n::text(field.label)
                    )
                ),
                Kind::Integer(min, max) => {
                    let number = value.parse::<i32>().with_context(|| {
                        tr!(
                            settings.field_integer,
                            field = ra2_map_i18n::text(field.label)
                        )
                    })?;
                    ensure!(
                        (min..=max).contains(&number),
                        tr!(
                            settings.field_between_min_max,
                            field = ra2_map_i18n::text(field.label),
                            min = min,
                            max = max
                        )
                    );
                }
                Kind::Choice(choices) => ensure!(
                    choices
                        .iter()
                        .any(|choice| choice.eq_ignore_ascii_case(value)),
                    tr!(
                        settings.invalid_choice,
                        field = ra2_map_i18n::text(field.label),
                        choices = choices.join(", ")
                    )
                ),
                Kind::NonNegativeNumber => ensure!(
                    value.parse::<f64>().is_ok_and(|n| n.is_finite() && n >= 0.),
                    tr!(
                        settings.invalid_nonnegative_number,
                        field = ra2_map_i18n::text(field.label)
                    )
                ),
                Kind::Units | Kind::Limits => {
                    // The engine reads at most 511 bytes per INI line, including the key.
                    let max = 511 - field.key.len() - 1;
                    ensure!(
                        value.len() <= max,
                        tr!(
                            settings.field_cannot_exceed_max_bytes,
                            field = ra2_map_i18n::text(field.label),
                            max = max
                        )
                    );
                    ensure!(
                        value
                            .split(',')
                            .map(str::trim)
                            .all(|token| match field.kind {
                                Kind::Units => !token.is_empty(),
                                _ => token.parse::<i32>().is_ok_and(|n| n >= -1),
                            }),
                        tr!(
                            settings.invalid_list,
                            field = ra2_map_i18n::text(field.label)
                        )
                    );
                }
                Kind::Fraction => {
                    let number = value.trim_end_matches('%').parse::<f64>()?
                        / if value.ends_with('%') { 100. } else { 1. };
                    ensure!(
                        number.is_finite() && (0.0..=1.0).contains(&number),
                        tr!(settings.money_carryover_ratio_between_0_1)
                    );
                }
                Kind::Text(max) => ensure!(
                    value.len() <= max,
                    tr!(
                        settings.field_cannot_exceed_max_bytes,
                        field = ra2_map_i18n::text(field.label),
                        max = max
                    )
                ),
                Kind::Briefing => {
                    ensure!(
                        value.chars().count() <= 2000,
                        tr!(settings.map_description_cannot_exceed_2000)
                    )
                }
                Kind::Speed => {
                    let speed = value
                        .parse::<u8>()
                        .context(tr!(settings.game_speed_0_6_8_90))?;
                    ensure!(
                        vera20k_core::sim::game_options::is_selectable_game_speed(speed),
                        tr!(settings.game_speed_0_6_8_90)
                    );
                }
            }
        }
        Ok(())
    }

    pub fn apply(&self, doc: &mut MapDocument) -> Result<()> {
        let original = Self::read(doc);
        self.validate(&original)?;
        let min_id = ("Basic", "MinPlayers");
        if self.values[&min_id] != original.values[&min_id]
            && let Ok(min) = self.values[&min_id].trim().parse::<i32>()
        {
            let maximum = doc.ini_text("Basic", "MaxPlayers");
            let ini = vera20k_core::rules::ini_parser::IniFile::from_str(&format!(
                "[Basic]\nMaxPlayers={maximum}\n"
            ));
            let max = ini.section_or_empty("Basic").read_int("MaxPlayers", -1);
            ensure!(
                max < 2 || min <= max,
                tr!(settings.minimum_player_count_cannot_exceed_number)
            );
        }
        doc.atomic(|doc| {
            for field in FIELDS {
                let id = (field.section, field.key);
                if self.values.get(&id) == original.values.get(&id) {
                    continue;
                }
                let value = self.values[&id]
                    .trim()
                    .replace("\r\n", "\n")
                    .replace('\r', "\n");
                let value = if matches!(field.kind, Kind::Briefing) {
                    value.replace('\n', "@")
                } else if matches!(field.kind, Kind::Units | Kind::Limits) {
                    // The engine splits on commas without trimming individual IDs.
                    value
                        .split(',')
                        .map(str::trim)
                        .collect::<Vec<_>>()
                        .join(",")
                } else {
                    value
                };
                doc.set_ini(
                    field.section,
                    field.key,
                    (!value.is_empty()).then(|| value.into_bytes()),
                )?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
