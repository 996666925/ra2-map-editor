//! Static appearance selection for a completed, closed and unoccupied map building.
use std::{cmp::Ordering, collections::BTreeMap, sync::Arc};
use vera20k_core::{
    assets::{asset_manager::AssetManager, pal_file::Palette},
    rules::{object_type::ObjectCategory, ruleset::RuleSet},
    sim::{
        building_art::{BodyFrameInput, body_frame, requested_damage_state},
        combat::Health,
    },
    util::native_x87::{NativeF64Bits, X87Chop53 as X87},
};

/// Effective rule and ART inputs from the production scenario Rules owner.
#[derive(Clone, Debug)]
pub struct BuildingAppearance {
    pub(crate) custom_palette: Option<Arc<Palette>>,
    light: vera20k_core::rules::building_light::BuildingLightRules,
    foundation: (u16, u16),
    /// Only the engine's opt-in 4x4 construction yard correction.
    pub fix_yard_pad: bool,
    strength: i32,
    yellow: f64,
    red: f64,
    powered_special: bool,
    body: BodyFrameInput,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildingAppearanceSelection {
    pub current_hp: i32,
    /// Signed GetCurrentFrame result. Validate against the selected asset before indexing.
    pub body_frame: i32,
    /// Damage state for attached animation slots, independent of the body frame.
    pub damaged: bool,
}

impl BuildingAppearance {
    /// Building GetCoords is the centre of its foundation, including even widths.
    pub fn point_light(&self, at: [u16; 2]) -> Option<vera20k_core::map::lighting::PointLight> {
        let center = [
            i32::from(at[0]) * 256 + i32::from(self.foundation.0) * 128,
            i32::from(at[1]) * 256 + i32::from(self.foundation.1) * 128,
        ];
        vera20k_core::map::lighting::point_light_from_object(
            center,
            self.light.visibility_leptons(),
            self.light.intensity_units(),
            self.light.tint_units(),
        )
    }

    pub fn strength(&self) -> i32 {
        self.strength
    }

    pub(crate) fn powered_special(&self) -> bool {
        self.powered_special
    }

    pub fn can_be_occupied(&self) -> bool {
        self.body.occupants.is_some()
    }

    /// Candidate asset keys for the completed body and its resting attachments.
    pub(crate) fn sprite_keys(&self) -> impl Iterator<Item = (i32, bool)> {
        let damaged_frame = body_frame(self.body, Health::new(0), 1, 0.5, 0.5);
        let occupiable = self.body.occupants.is_some() && damaged_frame != 0;
        let threshold_order = self.red.partial_cmp(&self.yellow);
        [
            Some((0, false)),
            Some((damaged_frame, true)),
            (occupiable
                && self.body.tech_level <= 0
                && matches!(threshold_order, Some(Ordering::Less) | None))
            .then_some((0, true)),
            (occupiable && matches!(threshold_order, Some(Ordering::Greater) | None))
                .then_some((damaged_frame, false)),
        ]
        .into_iter()
        .flatten()
    }

    /// `authored_health` is the signed `[Structures]` field parsed with `crt_atoi`.
    /// 256 denotes full Strength. The selection does not require a live simulation.
    pub fn select(&self, authored_health: i32) -> BuildingAppearanceSelection {
        let current_hp = authored_building_hp(authored_health, self.strength);
        let health = Health::new(current_hp);
        BuildingAppearanceSelection {
            current_hp,
            body_frame: body_frame(self.body, health, self.strength, self.yellow, self.red),
            damaged: requested_damage_state(health, self.strength, self.yellow),
        }
    }
}

fn authored_building_hp(authored: i32, strength: i32) -> i32 {
    // CCINIClass::ReadScenarioBuildings 0x0044FB67. The core's scenario-load
    // adapter is private, but its x87 arithmetic is shared here.
    let fraction = X87::load_f64(NativeF64Bits::from_bits(0x3f70_0000_0000_0000))
        .expect("exact binary fraction 1/256");
    let authored = X87::load_i32(authored.min(256));
    let maximum = X87::load_i32(strength);
    let current = X87::ftol_i32_low_masked(X87::mul(X87::mul(authored, fraction), maximum));
    if current > strength.wrapping_sub(3) {
        strength
    } else {
        current
    }
}

pub(crate) fn project(
    rules: &RuleSet,
    manager: &AssetManager,
    extension: &str,
) -> BTreeMap<String, BuildingAppearance> {
    // Only the Rules owner knows the retained Palette across Image changes
    // and which custom group was admitted in a game without Ares.
    let mut palettes = BTreeMap::new();
    rules
        .all_objects()
        .filter(|object| object.category == ObjectCategory::Building)
        .map(|object| {
            let custom_palette = object.custom_palette_name().and_then(|name| {
                palettes
                    .entry(name.to_ascii_uppercase())
                    .or_insert_with(|| {
                        rules
                            .load_extra_building_palette(manager, extension, Some(name))
                            .map(|(_, palette)| Arc::new(palette))
                    })
                    .clone()
            });
            let art = rules
                .art()
                .resolve_metadata_entry(&object.id, &object.image);
            let static_wall = if rules.ares_form() {
                let ext = object.building_type_ext();
                // Frame zero is the unpowered, unconnected Ares firewall pose.
                ext.firestorm_wall || ext.is_trench.is_some()
            } else {
                object.firestorm_wall
            };
            let body = BodyFrameInput {
                state: 1,
                base_frame: 0,
                laser_frame: object.laser_fence.then_some(0),
                firestorm_frame: static_wall.then_some(0),
                gate_stages: object
                    .gate
                    .then(|| art.map_or(9, |entry| entry.building_gate_stages)),
                occupants: object.can_be_occupied.then_some(0),
                tech_level: object.tech_level,
                selling: false,
                buildup: [0; 2],
                ordinary: [[0, 1]; 4],
            };
            (
                object.id.to_ascii_uppercase(),
                BuildingAppearance {
                    custom_palette,
                    light: object.building_light(),
                    foundation: object.foundation.dimensions(),
                    fix_yard_pad: rules.fixes_original_bugs()
                        && object.construction_yard
                        && object.foundation.dimensions() == (4, 4)
                        && art.is_some_and(|a| {
                            a.normal_z_adjust == 0 && a.z_shape_point_move == (0, 0)
                        }),
                    strength: object.strength,
                    yellow: rules.general.condition_yellow,
                    red: rules.general.condition_red,
                    powered_special: object.powered_special,
                    body,
                },
            )
        })
        .collect()
}

#[cfg(test)]
#[path = "building_appearance_tests.rs"]
mod tests;
