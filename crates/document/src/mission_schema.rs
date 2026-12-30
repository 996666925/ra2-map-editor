//! Authoring schemas audited against the pinned trigger dispatcher and TeamClass VM.
//! Only named handlers are offered. Other opcodes keep their original payload.
use super::{Kind, MapDocument};
use anyhow::{Result, ensure};
use ra2_map_i18n::{source, tr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParameterKind {
    Integer {
        min: i32,
        max: i32,
        unit: &'static str,
        /// False for engine registry ordinals and packed operands that cannot
        /// be copied safely between maps without remapping.
        portable: bool,
    },
    Reference(Kind),
    Waypoint {
        letters: bool,
    },
    Country,
    Type(&'static str),
    Csf,
    Sound,
    Eva,
    Theme,
    Cell128,
}
#[derive(Clone, Copy, Debug)]
pub struct Parameter {
    pub index: usize,
    pub label: &'static str,
    pub kind: ParameterKind,
}
#[derive(Clone, Copy, Debug)]
pub struct Opcode {
    pub id: i32,
    pub name: &'static str,
    pub parameter_type: i32,
    pub parameters: &'static [Parameter],
    pub hint: &'static str,
}
const fn int(
    index: usize,
    label: &'static str,
    min: i32,
    max: i32,
    unit: &'static str,
) -> Parameter {
    Parameter {
        index,
        label,
        kind: ParameterKind::Integer {
            min,
            max,
            unit,
            portable: true,
        },
    }
}
const fn opaque_int(
    index: usize,
    label: &'static str,
    min: i32,
    max: i32,
    unit: &'static str,
) -> Parameter {
    Parameter {
        index,
        label,
        kind: ParameterKind::Integer {
            min,
            max,
            unit,
            portable: false,
        },
    }
}
const fn reference(index: usize, label: &'static str, kind: Kind) -> Parameter {
    Parameter {
        index,
        label,
        kind: ParameterKind::Reference(kind),
    }
}
const fn wp(index: usize, letters: bool) -> Parameter {
    Parameter {
        index,
        label: source!(common.waypoints),
        kind: ParameterKind::Waypoint { letters },
    }
}
const COUNTRY: Parameter = Parameter {
    index: 2,
    label: source!(schema.country_index_8997_keeps_house_actions),
    kind: ParameterKind::Country,
};
const LOCAL: Parameter = reference(2, source!(mission.local_variables), Kind::Variable);
const GLOBAL: Parameter = reference(2, source!(mission.global_variables), Kind::Global);
const TEAM: Parameter = reference(2, source!(triggers.teams), Kind::Team);
const TRIGGER: Parameter = reference(2, source!(triggers.trigger), Kind::Trigger);
const SECONDS: Parameter = int(
    2,
    source!(common.time),
    0,
    i32::MAX / 15,
    source!(mission.seconds_15_logic_frames_s),
);
const CSF: Parameter = Parameter {
    index: 2,
    label: source!(schema.string_label),
    kind: ParameterKind::Csf,
};
macro_rules! opcode {
    ($id:literal,$name:expr,$ty:literal,[$($p:expr),*],$hint:expr) => {
        Opcode { id:$id,name:$name,parameter_type:$ty,parameters:&[$($p),*],hint:$hint }
    };
}
pub const EVENTS: &[Opcode] = &[
    opcode!(
        19,
        source!(schema.last_building_built),
        0,
        [opaque_int(
            2,
            source!(schema.building_type_index),
            0,
            i32::MAX,
            source!(schema.native_type_index)
        )],
        source!(schema.incoming_house_last_built_building)
    ),
    opcode!(
        20,
        source!(schema.last_vehicle_built),
        0,
        [opaque_int(
            2,
            source!(schema.vehicle_type_index),
            0,
            i32::MAX,
            source!(schema.native_type_index)
        )],
        source!(schema.incoming_house_last_built_native)
    ),
    opcode!(
        21,
        source!(schema.last_infantry_built),
        0,
        [opaque_int(
            2,
            source!(schema.infantry_type_index),
            0,
            i32::MAX,
            source!(schema.native_type_index)
        )],
        source!(schema.incoming_house_last_built_native)
    ),
    opcode!(
        22,
        source!(schema.last_aircraft_built),
        0,
        [opaque_int(
            2,
            source!(schema.aircraft_type_index),
            0,
            i32::MAX,
            source!(schema.native_type_index)
        )],
        source!(schema.incoming_house_last_built_native)
    ),
    opcode!(
        32,
        source!(schema.building_type_exists),
        0,
        [opaque_int(
            2,
            source!(schema.building_type_index),
            0,
            i32::MAX,
            source!(schema.native_type_index)
        )],
        source!(schema.incoming_house_active_count_positive)
    ),
    opcode!(
        54,
        source!(schema.spy_infantry_disguise),
        0,
        [opaque_int(
            2,
            source!(schema.infantry_type_index),
            0,
            i32::MAX,
            source!(schema.native_type_index)
        )],
        source!(schema.agent_enters_cell_tag_native_infantry)
    ),
    opcode!(
        57,
        source!(schema.building_type_does_not_exist),
        0,
        [opaque_int(
            2,
            source!(schema.building_type_index),
            0,
            i32::MAX,
            source!(schema.native_type_index)
        )],
        source!(schema.incoming_house_current_active_count)
    ),
    opcode!(
        4,
        source!(schema.object_discovered),
        0,
        [],
        source!(schema.requires_object_tag_native_kill_paths)
    ),
    opcode!(
        5,
        source!(schema.country_discovered),
        0,
        [COUNTRY],
        source!(schema.uses_first_house_specified_country_not)
    ),
    opcode!(
        6,
        source!(schema.attacked),
        0,
        [],
        source!(schema.object_house_attack_notification_source_not)
    ),
    opcode!(
        9,
        source!(schema.country_units_destroyed),
        0,
        [COUNTRY],
        source!(schema.first_house_map_vehicle_infantry)
    ),
    opcode!(
        10,
        source!(schema.country_buildings_destroyed),
        0,
        [COUNTRY],
        source!(schema.tracked_building_count_0)
    ),
    opcode!(
        11,
        source!(schema.country_destroyed),
        0,
        [COUNTRY],
        source!(schema.first_house_no_tracked_buildings_map)
    ),
    opcode!(
        12,
        source!(schema.credits_least),
        0,
        [int(2, source!(layout.credits), 0, i32::MAX, "credits")],
        source!(schema.reads_rule_incoming_house_s)
    ),
    opcode!(
        15,
        source!(schema.buildings_lost_least),
        0,
        [int(
            2,
            source!(common.count),
            0,
            i32::MAX,
            source!(schema.buildings)
        )],
        source!(schema.incoming_house_losses)
    ),
    opcode!(
        16,
        source!(schema.units_lost_least),
        0,
        [int(
            2,
            source!(common.count),
            0,
            i32::MAX,
            source!(mission.items)
        )],
        source!(schema.incoming_house_losses)
    ),
    opcode!(
        17,
        source!(schema.no_factories),
        0,
        [],
        source!(schema.rule_incoming_house_no_non)
    ),
    opcode!(
        23,
        source!(schema.team_leaves_map),
        1,
        [TEAM],
        source!(schema.empty_departing_team_specified_team_type)
    ),
    opcode!(
        25,
        source!(schema.crosses_horizontal_line),
        0,
        [COUNTRY],
        source!(schema.attach_cell_horizontal_takes_priority_if)
    ),
    opcode!(
        26,
        source!(schema.crosses_vertical_line),
        0,
        [COUNTRY],
        source!(schema.native_vertical_line_through_attached_cell)
    ),
    opcode!(
        29,
        source!(schema.object_destroyed_any_cause),
        0,
        [],
        source!(schema.includes_native_destruction_paths_without)
    ),
    opcode!(
        30,
        source!(schema.country_low_power),
        0,
        [COUNTRY],
        source!(schema.power_state_country_first_house)
    ),
    opcode!(
        33,
        source!(schema.object_selected),
        0,
        [],
        source!(schema.single_player_selection_path_not_emitted)
    ),
    opcode!(
        35,
        source!(schema.searchlight_detects_object),
        0,
        [],
        source!(schema.searchlight_illumination_notifies_attached)
    ),
    opcode!(
        38,
        source!(schema.first_damage_source),
        0,
        [],
        source!(schema.first_damage_full_health_source_need)
    ),
    opcode!(
        39,
        source!(schema.yellow_health_source),
        0,
        [],
        source!(schema.crosses_native_yellow_health_threshold_not)
    ),
    opcode!(
        40,
        source!(schema.red_health_source),
        0,
        [],
        source!(schema.crosses_condition_red_threshold)
    ),
    opcode!(
        41,
        source!(schema.first_damage),
        0,
        [],
        source!(schema.first_damage_full_health)
    ),
    opcode!(
        42,
        source!(schema.crosses_yellow_health),
        0,
        [],
        source!(schema.crosses_native_yellow_health_threshold)
    ),
    opcode!(
        43,
        source!(schema.crosses_red_health),
        0,
        [],
        source!(schema.crosses_condition_red_threshold)
    ),
    opcode!(
        45,
        source!(schema.ambient_brightness_most),
        0,
        [int(
            2,
            source!(schema.brightness),
            i32::MIN,
            i32::MAX,
            source!(schema.raw_integer)
        )],
        source!(schema.reads_current_ambient_not_percentage)
    ),
    opcode!(
        46,
        source!(schema.ambient_brightness_least),
        0,
        [int(
            2,
            source!(schema.brightness),
            i32::MIN,
            i32::MAX,
            source!(schema.raw_integer)
        )],
        source!(schema.reads_current_ambient_not_target_brightness)
    ),
    opcode!(
        48,
        source!(schema.destroyed_removed),
        0,
        [],
        source!(schema.emitted_destruction_entering_buildings)
    ),
    opcode!(
        49,
        source!(schema.object_collects_crate),
        0,
        [],
        source!(schema.attached_object_collects_crate_crate_trigger)
    ),
    opcode!(
        50,
        source!(schema.any_crate_collected),
        0,
        [],
        source!(schema.collecting_crate_crate_trigger_emits_global)
    ),
    opcode!(
        51,
        source!(schema.random_elapsed_time),
        0,
        [int(
            2,
            source!(schema.time_parameter),
            0,
            95_443_717,
            source!(schema.game_seconds)
        )],
        source!(schema.waits_floor_n_2_rng_0)
    ),
    opcode!(
        52,
        source!(schema.credits_most),
        0,
        [int(2, source!(layout.credits), 0, i32::MAX, "credits")],
        source!(schema.rule_incoming_house_available)
    ),
    opcode!(
        53,
        source!(schema.spy_country_disguise),
        0,
        [COUNTRY],
        source!(schema.agent_enters_attached_cell_compares)
    ),
    opcode!(
        55,
        source!(schema.country_navy_destroyed),
        0,
        [COUNTRY],
        source!(schema.first_house_tracked_naval_yes)
    ),
    opcode!(
        56,
        source!(schema.country_ground_forces_destroyed),
        0,
        [COUNTRY],
        source!(schema.first_house_tracked_vehicles_minus)
    ),
    opcode!(
        58,
        source!(schema.country_power_sufficient),
        0,
        [COUNTRY],
        source!(schema.power_state_country_first_house)
    ),
    opcode!(
        59,
        source!(schema.enters_flies_over_cell),
        0,
        [COUNTRY],
        source!(schema.high_altitude_objects_emit_notification)
    ),
    opcode!(
        7,
        source!(schema.attached_object_destroyed),
        0,
        [],
        source!(schema.object_destruction_event_requires_tag)
    ),
    opcode!(
        1,
        source!(schema.enters_attached_cell_object),
        0,
        [COUNTRY],
        source!(schema.attach_tag_cell_object_country_indices)
    ),
    opcode!(
        8,
        source!(schema.any_event_always_true),
        0,
        [],
        source!(schema.evaluated_through_reachable_tag_event_entry)
    ),
    opcode!(
        13,
        source!(schema.elapsed_time),
        0,
        [SECONDS],
        source!(schema.time_relative_trigger_reenabling_resetting)
    ),
    opcode!(
        14,
        source!(schema.countdown_expires),
        0,
        [],
        source!(schema.first_set_start_countdown_timer_action)
    ),
    opcode!(
        34,
        source!(schema.near_waypoint),
        0,
        [wp(2, false)],
        source!(schema.checks_attached_mobile_object_within_1280)
    ),
    opcode!(
        24,
        source!(schema.enters_connected_zone),
        0,
        [COUNTRY],
        source!(schema.checks_attached_cell_movement_zone)
    ),
    opcode!(
        27,
        source!(schema.global_variable_set),
        0,
        [GLOBAL],
        source!(schema.global_variables_persist_across_scenarios)
    ),
    opcode!(
        28,
        source!(schema.global_variable_cleared),
        0,
        [GLOBAL],
        source!(schema.global_id_range_follows_engine_s)
    ),
    opcode!(
        31,
        source!(schema.bridge_destroyed),
        0,
        [],
        source!(schema.bridge_callback_activates_attached_tag)
    ),
    opcode!(
        44,
        source!(schema.damage_specified_house),
        0,
        [opaque_int(
            2,
            source!(schema.source_house_index),
            0,
            i32::MAX,
            source!(mission.native_house_array_index)
        )],
        source!(schema.object_tag_damage_notification_parameter_not)
    ),
    opcode!(
        36,
        source!(schema.local_variable_set),
        0,
        [LOCAL],
        source!(schema.value_0_99_referencing_variable_names)
    ),
    opcode!(
        37,
        source!(schema.local_variable_cleared),
        0,
        [LOCAL],
        source!(schema.value_0_99_referencing_variable_names)
    ),
    opcode!(
        60,
        source!(schema.techno_type_exists),
        2,
        [Parameter {
            index: 3,
            label: source!(schema.techno_type),
            kind: ParameterKind::Type("")
        }],
        source!(schema.type_name_field_3_0_native)
    ),
    opcode!(
        61,
        source!(schema.techno_type_does_not_exist),
        2,
        [Parameter {
            index: 3,
            label: source!(schema.techno_type),
            kind: ParameterKind::Type("")
        }],
        source!(schema.choose_type_active_rules_catalog)
    ),
    opcode!(
        47,
        source!(schema.scenario_elapsed_time),
        0,
        [SECONDS],
        source!(schema.counts_scenario_logic_frames_not_separate)
    ),
];
pub const ACTIONS: &[Opcode] = &[
    opcode!(
        43,
        source!(schema.voxel_animation_waypoint),
        0,
        [
            opaque_int(
                2,
                source!(schema.voxel_animation_index),
                0,
                i32::MAX,
                source!(schema.native_voxel_anim_type_array)
            ),
            wp(7, true)
        ],
        source!(schema.uses_voxel_anims_registration_indices_not)
    ),
    opcode!(
        52,
        source!(schema.attached_searchlight_mode),
        0,
        [int(
            2,
            source!(schema.mode),
            0,
            3,
            source!(schema.native_enum)
        )],
        source!(schema.valid_searchlight_buildings_attached_active)
    ),
    opcode!(
        41,
        source!(schema.animation_waypoint),
        0,
        [
            opaque_int(
                2,
                source!(schema.animation_index),
                0,
                i32::MAX,
                source!(schema.native_anim_type_array)
            ),
            wp(7, true)
        ],
        source!(schema.includes_implicitly_registered_animations)
    ),
    opcode!(
        42,
        source!(schema.explosion_waypoint),
        0,
        [
            opaque_int(
                2,
                source!(schema.weapon_index),
                0,
                i32::MAX,
                source!(schema.native_weapon_type_array)
            ),
            wp(7, true)
        ],
        source!(schema.detonates_directly_using_weapon_damage)
    ),
    opcode!(
        88,
        source!(schema.particle_system_waypoint),
        0,
        [
            opaque_int(
                2,
                source!(schema.system_index),
                0,
                i32::MAX,
                source!(schema.native_particle_system_type_array)
            ),
            wp(7, true)
        ],
        source!(schema.native_particle_system_construction_path)
    ),
    opcode!(
        9,
        source!(schema.house_emergency_strategy),
        0,
        [COUNTRY],
        source!(schema.sets_state_4_normal_ai_frames)
    ),
    opcode!(
        12,
        source!(schema.delete_trigger_instances),
        2,
        [TRIGGER],
        source!(schema.defers_deletion_active_instances_target)
    ),
    opcode!(
        13,
        source!(schema.enable_autocreate_teams),
        0,
        [COUNTRY],
        source!(schema.independent_production_ai_trigger_selection)
    ),
    opcode!(
        30,
        source!(schema.automatic_base_construction),
        0,
        [int(
            2,
            source!(common.enable),
            0,
            1,
            source!(schema.boolean)
        )],
        source!(schema.base_construction_switch_incoming_house)
    ),
    opcode!(
        35,
        source!(schema.superweapon_target_category),
        0,
        [int(
            2,
            source!(schema.category),
            i32::MIN,
            i32::MAX,
            source!(schema.native_quarry_strategy)
        )],
        source!(schema.incoming_house_1_specifically_selects_best)
    ),
    opcode!(
        37,
        source!(schema.mutual_alliance),
        0,
        [COUNTRY],
        source!(schema.incoming_selected_houses_become_mutual)
    ),
    opcode!(
        38,
        source!(schema.mutual_hostility),
        0,
        [COUNTRY],
        source!(schema.mutual_hostility_hint)
    ),
    opcode!(
        58,
        source!(schema.meteor_shower),
        0,
        [
            int(
                2,
                source!(schema.intensity),
                0,
                3,
                source!(schema.native_setting)
            ),
            wp(7, true)
        ],
        source!(schema.base_counts_1_5_9_15)
    ),
    opcode!(
        59,
        source!(schema.reduce_ore),
        0,
        [wp(2, false)],
        source!(schema.shared_ore_reduction_path)
    ),
    opcode!(
        63,
        source!(schema.damage_bridge_waypoint),
        0,
        [wp(2, false)],
        source!(schema.shared_bridge_damage_path)
    ),
    opcode!(
        64,
        source!(schema.small_combat_lighting),
        0,
        [wp(2, false)],
        source!(schema.c4_impact_damage_50_lighting_request)
    ),
    opcode!(
        65,
        source!(schema.medium_combat_lighting),
        0,
        [wp(2, false)],
        source!(schema.c4_impact_damage_100_lighting_request)
    ),
    opcode!(
        66,
        source!(schema.large_combat_lighting),
        0,
        [wp(2, false)],
        source!(schema.c4_impact_damage_300_lighting_request)
    ),
    opcode!(
        69,
        source!(schema.end_scenario),
        0,
        [],
        source!(schema.single_player_result_exit_path)
    ),
    opcode!(
        70,
        source!(schema.delete_tag_instance),
        3,
        [reference(2, "Tag", Kind::Tag)],
        source!(schema.deletes_tag_immediately_associated_triggers)
    ),
    opcode!(
        71,
        source!(schema.ambient_change_step),
        0,
        [int(
            2,
            source!(schema.binary32_bits),
            i32::MIN,
            i32::MAX,
            source!(schema.floating_point_bit_encoding)
        )],
        source!(schema.interprets_integer_bits_binary32_converts)
    ),
    opcode!(
        72,
        source!(schema.ambient_change_rate),
        0,
        [int(
            2,
            source!(schema.binary32_bits),
            i32::MIN,
            i32::MAX,
            source!(schema.floating_point_bit_encoding)
        )],
        source!(schema.not_integer_ratio_follows_native_floating)
    ),
    opcode!(
        73,
        source!(schema.ambient_brightness),
        0,
        [int(
            2,
            source!(schema.brightness),
            i32::MIN,
            i32::MAX,
            source!(schema.percentage)
        )],
        source!(schema.normal_ambient_non_storm_target)
    ),
    opcode!(
        76,
        source!(schema.ai_trigger_team_ratio),
        0,
        [int(
            2,
            source!(schema.ratio),
            i32::MIN,
            i32::MAX,
            source!(schema.native_integer)
        )],
        source!(schema.incoming_house_does_not_restart_timer)
    ),
    opcode!(
        77,
        source!(schema.aircraft_team_ratio),
        0,
        [int(
            2,
            source!(schema.ratio),
            i32::MIN,
            i32::MAX,
            source!(schema.native_integer)
        )],
        source!(schema.incoming_house)
    ),
    opcode!(
        78,
        source!(schema.infantry_team_ratio),
        0,
        [int(
            2,
            source!(schema.ratio),
            i32::MIN,
            i32::MAX,
            source!(schema.native_integer)
        )],
        source!(schema.incoming_house)
    ),
    opcode!(
        79,
        source!(schema.vehicle_team_ratio),
        0,
        [int(
            2,
            source!(schema.ratio),
            i32::MIN,
            i32::MAX,
            source!(schema.native_integer)
        )],
        source!(schema.incoming_house)
    ),
    opcode!(
        85,
        source!(schema.vein_growth),
        0,
        [int(
            2,
            source!(common.enable),
            0,
            1,
            source!(schema.boolean)
        )],
        source!(schema.changes_scenario_switch)
    ),
    opcode!(
        86,
        source!(schema.ore_growth),
        0,
        [int(
            2,
            source!(common.enable),
            0,
            1,
            source!(schema.boolean)
        )],
        source!(schema.changes_ore_grower_switch)
    ),
    opcode!(
        87,
        source!(schema.ice_growth),
        0,
        [int(
            2,
            source!(common.enable),
            0,
            1,
            source!(schema.boolean)
        )],
        source!(schema.scenario_ice_switch_does_not_call)
    ),
    opcode!(
        89,
        source!(schema.end_particle_system_waypoint),
        0,
        [wp(7, true)],
        source!(schema.marks_complete_normal_lifecycle_cleanup)
    ),
    opcode!(
        94,
        source!(schema.ion_blast),
        0,
        [wp(7, true)],
        source!(schema.shared_effect_path)
    ),
    opcode!(
        95,
        source!(schema.nuclear_strike),
        0,
        [wp(7, true)],
        source!(schema.shared_nuclear_strike_path)
    ),
    opcode!(
        96,
        source!(schema.chemical_strike),
        0,
        [wp(7, true)],
        source!(schema.shared_chemical_strike_path)
    ),
    opcode!(
        97,
        source!(schema.toggle_train_crate),
        0,
        [],
        source!(schema.toggles_scenario_train_crate_flag)
    ),
    opcode!(
        106,
        source!(schema.type_tech_level),
        9,
        [
            Parameter {
                index: 2,
                label: source!(common.type_label),
                kind: ParameterKind::Type("")
            },
            int(
                7,
                source!(schema.tech),
                i32::MIN,
                i32::MAX,
                source!(schema.level)
            )
        ],
        source!(schema.exact_runtime_techno_type_name)
    ),
    opcode!(
        113,
        source!(schema.house_cheer),
        0,
        [COUNTRY],
        source!(schema.native_objects_determine_whether_members)
    ),
    opcode!(
        118,
        source!(schema.remove_all_smudges),
        0,
        [],
        source!(schema.clears_smudge_identities_requests_redraw)
    ),
    opcode!(
        142,
        source!(schema.lighting_red),
        0,
        [int(
            2,
            source!(schema.intensity),
            i32::MIN,
            i32::MAX,
            source!(schema.percentage)
        )],
        source!(schema.changes_normal_light_component_publishes)
    ),
    opcode!(
        143,
        source!(schema.lighting_green),
        0,
        [int(
            2,
            source!(schema.intensity),
            i32::MIN,
            i32::MAX,
            source!(schema.percentage)
        )],
        source!(schema.changes_normal_light_component)
    ),
    opcode!(
        144,
        source!(schema.lighting_blue),
        0,
        [int(
            2,
            source!(schema.intensity),
            i32::MIN,
            i32::MAX,
            source!(schema.percentage)
        )],
        source!(schema.changes_normal_light_component)
    ),
    opcode!(
        10,
        source!(schema.fullscreen_movie),
        0,
        [opaque_int(
            2,
            source!(schema.movie_index),
            0,
            i32::MAX,
            source!(schema.movie_registration_index)
        )],
        source!(schema.single_player_movie_service)
    ),
    opcode!(
        100,
        source!(schema.radar_movie),
        0,
        [opaque_int(
            2,
            source!(schema.movie_index),
            0,
            i32::MAX,
            source!(schema.movie_registration_index)
        )],
        source!(schema.campaign_does_not_pause_scenario)
    ),
    opcode!(
        117,
        source!(schema.pausing_radar_movie),
        0,
        [opaque_int(
            2,
            source!(schema.movie_index),
            0,
            i32::MAX,
            source!(schema.movie_registration_index)
        )],
        source!(schema.campaign_resumes_playback_ends)
    ),
    opcode!(
        98,
        source!(schema.sound_random_waypoint),
        7,
        [Parameter {
            index: 2,
            label: source!(schema.sound),
            kind: ParameterKind::Sound
        }],
        source!(schema.engine_rng_selects_existing_waypoint)
    ),
    opcode!(
        99,
        source!(schema.sound_waypoint),
        7,
        [
            Parameter {
                index: 2,
                label: source!(schema.sound),
                kind: ParameterKind::Sound
            },
            wp(7, true)
        ],
        source!(schema.native_positional_sound_path)
    ),
    opcode!(
        116,
        source!(schema.stop_sound_waypoint),
        0,
        [wp(7, true)],
        source!(schema.stops_custom_sources_matching_positional)
    ),
    opcode!(
        46,
        source!(schema.lock_input),
        0,
        [],
        source!(schema.scenario_input_lock)
    ),
    opcode!(
        47,
        source!(schema.unlock_input),
        0,
        [],
        source!(schema.scenario_input_lock)
    ),
    opcode!(
        110,
        source!(schema.pause_scenario),
        0,
        [int(
            2,
            source!(schema.duration),
            1,
            35_791_394,
            source!(schema.value_60_16ms_buckets)
        )],
        source!(schema.host_resumes_timer_expires_0_pauses)
    ),
    opcode!(
        127,
        source!(schema.chrono_screen_effect),
        0,
        [int(
            2,
            source!(schema.phase_duration),
            0,
            i32::MAX,
            source!(schema.service_frames)
        )],
        source!(schema.two_durations_45_frames_between_them)
    ),
    opcode!(
        105,
        source!(schema.speech_bubble),
        5,
        [
            TEAM,
            int(
                7,
                source!(schema.bubble),
                0,
                3,
                source!(schema.graphic_index)
            )
        ],
        source!(schema.first_member_first_team_team_1)
    ),
    opcode!(
        32,
        source!(schema.destroy_attached_objects),
        0,
        [],
        source!(schema.tagged_objects_active_trigger_uses_c4)
    ),
    opcode!(
        60,
        source!(schema.sell_attached_buildings),
        0,
        [],
        source!(schema.tagged_buildings_active_trigger)
    ),
    opcode!(
        61,
        source!(schema.attached_buildings_offline),
        0,
        [],
        source!(schema.affects_buildings_attached_current_tag)
    ),
    opcode!(
        62,
        source!(schema.attached_buildings_online),
        0,
        [],
        source!(schema.affects_buildings_attached_current_tag)
    ),
    opcode!(
        91,
        source!(schema.attached_infantry_psycho),
        0,
        [],
        source!(schema.affects_infantry_attached_current_tag)
    ),
    opcode!(
        81,
        source!(schema.wake_attached_objects),
        0,
        [],
        source!(schema.attached_mobile_objects_sleep_harmless)
    ),
    opcode!(
        82,
        source!(schema.wake_other_houses),
        0,
        [],
        source!(schema.sleep_mobile_objects_outside_incoming_house)
    ),
    opcode!(
        83,
        source!(schema.wake_house),
        0,
        [],
        source!(schema.harmless_mobile_objects_incoming_house)
    ),
    opcode!(
        84,
        source!(schema.wake_group),
        0,
        [int(2, "Group", i32::MIN, i32::MAX, source!(mission.id))],
        source!(schema.does_not_filter_house)
    ),
    opcode!(
        125,
        source!(schema.create_building),
        10,
        [
            Parameter {
                index: 2,
                label: source!(common.buildings),
                kind: ParameterKind::Type("BuildingTypes")
            },
            wp(7, true)
        ],
        source!(schema.incoming_house_native_foundation_clearing)
    ),
    opcode!(
        111,
        source!(schema.release_garrison),
        0,
        [],
        source!(schema.first_eligible_attached_building)
    ),
    opcode!(
        119,
        source!(schema.destroy_all_house_objects),
        0,
        [COUNTRY],
        source!(schema.native_house_blowup_all_set)
    ),
    opcode!(
        120,
        source!(schema.destroy_house_buildings),
        0,
        [COUNTRY],
        source!(schema.native_house_blowup_buildings_set)
    ),
    opcode!(
        121,
        source!(schema.destroy_house_ground_forces),
        0,
        [COUNTRY],
        source!(schema.selects_non_building_naval_no_objects)
    ),
    opcode!(
        122,
        source!(schema.destroy_house_navy),
        0,
        [COUNTRY],
        source!(schema.selects_non_building_naval_yes_objects)
    ),
    opcode!(
        123,
        source!(schema.control_house_buildings),
        0,
        [COUNTRY],
        source!(schema.incoming_house_captures_selected_house_s)
    ),
    opcode!(
        124,
        source!(schema.return_house_buildings),
        0,
        [COUNTRY],
        source!(schema.returns_buildings_controlled_incoming_house)
    ),
    opcode!(
        126,
        source!(schema.restore_starting_objects),
        0,
        [COUNTRY],
        source!(schema.recreates_four_object_categories_engine)
    ),
    opcode!(
        130,
        source!(schema.restore_starting_buildings),
        0,
        [COUNTRY],
        source!(schema.repairs_recreates_buildings_starting_history)
    ),
    opcode!(
        36,
        source!(schema.transfer_all_house_objects),
        0,
        [COUNTRY],
        source!(schema.transfers_incoming_house_objects_selected)
    ),
    opcode!(
        131,
        source!(schema.flash_house_buildings),
        9,
        [
            Parameter {
                index: 2,
                label: source!(common.buildings),
                kind: ParameterKind::Type("BuildingTypes")
            },
            int(
                7,
                source!(common.time),
                i32::MIN,
                i32::MAX,
                source!(object_preview.logic_frames)
            )
        ],
        source!(schema.exact_type_id)
    ),
    opcode!(
        33,
        source!(schema.grant_one_shot_superweapon),
        0,
        [opaque_int(
            2,
            source!(schema.superweapon_index),
            0,
            i32::MAX,
            source!(schema.super_weapon_types_index)
        )],
        source!(schema.superweapon_instance_incoming_house)
    ),
    opcode!(
        34,
        source!(schema.grant_repeating_superweapon),
        0,
        [opaque_int(
            2,
            source!(schema.superweapon_index),
            0,
            i32::MAX,
            source!(schema.super_weapon_types_index)
        )],
        source!(schema.does_not_bypass_target_launch_checks)
    ),
    opcode!(
        129,
        source!(schema.set_superweapon_charge),
        11,
        [
            opaque_int(
                2,
                source!(schema.superweapon_index),
                0,
                i32::MAX,
                source!(mission.index)
            ),
            int(7, source!(schema.charge), 0, 100, source!(schema.percent))
        ],
        source!(schema.granted_trailing_parameter_not_waypoint)
    ),
    opcode!(
        132,
        source!(schema.override_superweapon_recharge_time),
        11,
        [
            opaque_int(
                2,
                source!(schema.superweapon_index),
                0,
                i32::MAX,
                source!(mission.index)
            ),
            int(
                7,
                source!(common.time),
                0,
                i32::MAX,
                source!(object_preview.logic_frames)
            )
        ],
        source!(schema.does_not_restart_current_timer)
    ),
    opcode!(
        133,
        source!(schema.restore_superweapon_recharge_time),
        0,
        [opaque_int(
            2,
            source!(schema.superweapon_index),
            0,
            i32::MAX,
            source!(mission.index)
        )],
        source!(schema.restores_type_time_without_restarting)
    ),
    opcode!(
        134,
        source!(schema.reset_superweapon),
        0,
        [opaque_int(
            2,
            source!(schema.superweapon_index),
            0,
            i32::MAX,
            source!(mission.index)
        )],
        source!(schema.shared_super_class_reset_path)
    ),
    opcode!(
        135,
        source!(schema.preferred_superweapon_target),
        0,
        [wp(7, true)],
        source!(schema.incoming_house_does_not_launch_immediately)
    ),
    opcode!(
        136,
        source!(schema.clear_superweapon_target),
        0,
        [],
        source!(schema.incoming_house)
    ),
    opcode!(
        140,
        source!(schema.superweapon_defense_position),
        0,
        [wp(7, true)],
        source!(schema.sets_incoming_house_defense_position)
    ),
    opcode!(
        141,
        source!(schema.clear_superweapon_defense),
        0,
        [],
        source!(schema.clears_position_restores_native_frame_stamp)
    ),
    opcode!(
        90,
        source!(schema.lightning_cloud_bolt),
        0,
        [wp(7, true)],
        source!(schema.native_create_cloud_bolt_path)
    ),
    opcode!(
        44,
        source!(schema.global_lightning_storm),
        0,
        [int(
            2,
            source!(schema.duration),
            1,
            i32::MAX,
            source!(object_preview.logic_frames)
        )],
        source!(schema.no_house_delay_comes_rules)
    ),
    opcode!(
        45,
        source!(schema.stop_lightning_storm),
        0,
        [],
        source!(schema.requests_active_storm_end_without)
    ),
    opcode!(
        102,
        source!(schema.lightning_storm_waypoint),
        0,
        [wp(7, true)],
        source!(schema.incoming_house_duration_delay_come_rules)
    ),
    opcode!(
        128,
        source!(schema.chronoshift_house),
        0,
        [wp(7, true)],
        source!(schema.movable_objects_incoming_house)
    ),
    opcode!(
        109,
        source!(schema.iron_curtain_waypoint),
        0,
        [wp(7, true)],
        source!(schema.native_iron_curtain_area_effect)
    ),
    opcode!(
        17,
        source!(schema.reveal_around_waypoint),
        0,
        [wp(2, false)],
        source!(schema.current_player_native_fixed_radius)
    ),
    opcode!(
        18,
        source!(schema.reveal_waypoint_zone),
        0,
        [wp(2, false)],
        source!(schema.native_zone_not_custom_radius)
    ),
    opcode!(
        31,
        source!(schema.grow_shroud),
        0,
        [],
        source!(schema.native_whole_map_shroud_growth_service)
    ),
    opcode!(
        40,
        source!(schema.change_view_rectangle),
        0,
        [
            int(3, "X", 0, 65535, source!(editing.cells)),
            int(4, "Y", 0, 65535, source!(editing.cells)),
            int(5, source!(layout.width), 1, 65535, source!(editing.cells)),
            int(6, source!(layout.height), 1, 65535, source!(editing.cells))
        ],
        source!(schema.uses_four_coordinate_fields_not_primary)
    ),
    opcode!(
        48,
        source!(schema.pan_camera),
        0,
        [
            int(
                2,
                source!(schema.speed),
                0,
                4,
                source!(schema.native_speed_setting)
            ),
            wp(7, true)
        ],
        source!(schema.client_camera_request)
    ),
    opcode!(
        51,
        source!(schema.reshroud_map),
        0,
        [],
        source!(schema.affects_rule_incoming_house)
    ),
    opcode!(
        55,
        source!(schema.radar_event),
        0,
        [
            int(2, source!(schema.kind), 0, 16, source!(schema.enum_label)),
            wp(7, true)
        ],
        source!(schema.client_eligibility_checks_deduplication)
    ),
    opcode!(
        101,
        source!(schema.shroud_around_waypoint),
        0,
        [wp(2, false)],
        source!(schema.native_fixed_radius_current_player)
    ),
    opcode!(
        112,
        source!(schema.jump_camera),
        0,
        [wp(7, true)],
        source!(schema.jumps_waypoint_immediately)
    ),
    opcode!(
        114,
        source!(schema.sidebar_tab),
        0,
        [int(
            2,
            source!(schema.tab),
            0,
            3,
            source!(schema.enum_label)
        )],
        source!(schema.client_rejects_empty_tabs)
    ),
    opcode!(
        115,
        source!(schema.flash_sidebar_icon),
        9,
        [
            Parameter {
                index: 2,
                label: source!(schema.techno_type),
                kind: ParameterKind::Type("")
            },
            int(
                7,
                source!(common.time),
                i32::MIN,
                i32::MAX,
                source!(object_preview.logic_frames)
            )
        ],
        source!(schema.type_9_name_field_2_duration)
    ),
    opcode!(
        139,
        source!(schema.radar_outage),
        0,
        [int(
            2,
            source!(common.time),
            0,
            i32::MAX,
            source!(object_preview.logic_frames)
        )],
        source!(schema.affects_rule_incoming_house)
    ),
    opcode!(
        145,
        source!(schema.camera_home),
        0,
        [],
        source!(schema.local_player_home_path)
    ),
    opcode!(
        1,
        source!(schema.country_wins),
        0,
        [COUNTRY],
        source!(schema.country_index_matching_current_player_s)
    ),
    opcode!(
        2,
        source!(schema.country_loses),
        0,
        [COUNTRY],
        source!(schema.matching_current_player_country_loses)
    ),
    opcode!(
        3,
        source!(schema.begin_production),
        0,
        [COUNTRY],
        source!(schema.activates_production_selected_house)
    ),
    opcode!(
        74,
        source!(schema.enable_house_ai_triggers),
        0,
        [COUNTRY],
        source!(schema.enables_house_ai_selection_aitrigger_types)
    ),
    opcode!(
        75,
        source!(schema.disable_house_ai_triggers),
        0,
        [COUNTRY],
        source!(schema.disables_house_ai_selection_without)
    ),
    opcode!(
        4,
        source!(schema.create_team_recruit),
        1,
        [TEAM],
        source!(schema.recruits_existing_objects_without_spawning)
    ),
    opcode!(
        5,
        source!(schema.delete_team),
        1,
        [TEAM],
        source!(schema.destroys_active_teams_selected_type)
    ),
    opcode!(
        6,
        source!(schema.all_hunt),
        0,
        [COUNTRY],
        source!(schema.all_hunt_selected_house)
    ),
    opcode!(
        7,
        source!(schema.reinforce_team),
        1,
        [TEAM],
        source!(schema.uses_team_waypoint_action_trailing)
    ),
    opcode!(
        8,
        source!(schema.drop_zone_beacon),
        0,
        [wp(7, true)],
        source!(schema.letter_encoded_waypoint_visibility_decided)
    ),
    opcode!(
        11,
        source!(schema.display_text),
        4,
        [CSF],
        source!(schema.uses_csf_label_up_31_bytes)
    ),
    opcode!(
        16,
        source!(schema.reveal_entire_map),
        0,
        [],
        source!(schema.removes_map_shroud)
    ),
    opcode!(
        14,
        source!(schema.change_attached_object_house),
        0,
        [COUNTRY],
        source!(schema.changes_all_valid_objects_attached_trigger)
    ),
    opcode!(
        19,
        source!(schema.play_sound),
        7,
        [Parameter {
            index: 2,
            label: source!(schema.sound),
            kind: ParameterKind::Sound
        }],
        source!(schema.uses_sound_ids_active_sound_root)
    ),
    opcode!(
        20,
        source!(schema.play_music),
        8,
        [Parameter {
            index: 2,
            label: source!(campaign.music),
            kind: ParameterKind::Theme
        }],
        source!(schema.uses_track_ids_active_theme_root)
    ),
    opcode!(
        21,
        source!(schema.play_eva),
        6,
        [Parameter {
            index: 2,
            label: source!(schema.eva_event),
            kind: ParameterKind::Eva
        }],
        source!(schema.uses_event_ids_active_eva_root)
    ),
    opcode!(
        22,
        source!(schema.force_trigger),
        2,
        [TRIGGER],
        source!(schema.executes_through_trigger_definition)
    ),
    opcode!(
        23,
        source!(schema.start_countdown),
        0,
        [],
        source!(schema.resumes_current_scenario_countdown)
    ),
    opcode!(
        24,
        source!(schema.stop_countdown),
        0,
        [],
        source!(schema.stops_keeping_remaining_time)
    ),
    opcode!(
        25,
        source!(schema.extend_countdown),
        0,
        [SECONDS],
        source!(schema.native_seconds_converted_logic_frames)
    ),
    opcode!(
        26,
        source!(schema.shorten_countdown),
        0,
        [SECONDS],
        source!(schema.native_seconds_converted_logic_frames)
    ),
    opcode!(
        27,
        source!(schema.set_countdown),
        0,
        [SECONDS],
        source!(schema.sets_remaining_time_starts_timer_clears)
    ),
    opcode!(
        28,
        source!(schema.set_global_variable),
        0,
        [GLOBAL],
        source!(schema.changes_shared_scenario_global_variables)
    ),
    opcode!(
        29,
        source!(schema.clear_global_variable),
        0,
        [GLOBAL],
        source!(schema.changes_shared_scenario_global_variables)
    ),
    opcode!(
        53,
        source!(schema.enable_trigger),
        2,
        [TRIGGER],
        source!(schema.enables_active_triggers_definition)
    ),
    opcode!(
        54,
        source!(schema.disable_trigger),
        2,
        [TRIGGER],
        source!(schema.disables_active_triggers_definition)
    ),
    opcode!(
        56,
        source!(schema.set_local_variable),
        0,
        [LOCAL],
        source!(schema.changes_corresponding_variable_names_id)
    ),
    opcode!(
        57,
        source!(schema.clear_local_variable),
        0,
        [LOCAL],
        source!(schema.changes_corresponding_variable_names_id)
    ),
    opcode!(
        67,
        source!(schema.declare_victory),
        0,
        [],
        source!(schema.uses_current_player_mission_victory)
    ),
    opcode!(
        68,
        source!(schema.declare_defeat),
        0,
        [],
        source!(schema.uses_current_player_mission_defeat)
    ),
    opcode!(
        80,
        source!(schema.reinforce_team_waypoint),
        1,
        [TEAM, wp(7, true)],
        source!(schema.overrides_team_waypoint_field_7_uses)
    ),
    opcode!(
        103,
        source!(schema.set_countdown_title),
        4,
        [CSF],
        source!(schema.references_csf_label)
    ),
    opcode!(
        104,
        source!(schema.flash_team_members),
        5,
        [
            TEAM,
            int(
                7,
                source!(schema.flash_duration),
                i32::MIN,
                i32::MAX,
                source!(schema.signed_logic_frames)
            )
        ],
        source!(schema.type_5_stores_integer_trailing_field)
    ),
    opcode!(
        107,
        source!(schema.chrono_team_reinforcement),
        1,
        [TEAM, wp(7, true)],
        source!(schema.deploys_through_chrono_reinforcement_path)
    ),
    opcode!(
        108,
        source!(schema.create_crate),
        0,
        [
            int(
                2,
                source!(schema.crate_type),
                0,
                20,
                source!(schema.value_20_means_random)
            ),
            wp(7, true)
        ],
        source!(schema.uses_active_overlay_crate_rules)
    ),
    opcode!(
        137,
        source!(schema.set_alternate_base),
        0,
        [wp(7, true)],
        source!(schema.changes_active_trigger_house_alternate)
    ),
    opcode!(
        138,
        source!(schema.clear_alternate_base),
        0,
        [],
        source!(schema.clears_active_trigger_house_alternate)
    ),
    opcode!(
        506,
        source!(schema.phobos_launch_at_waypoint),
        0,
        [
            opaque_int(
                3,
                source!(schema.superweapon_index),
                0,
                i32::MAX,
                source!(schema.super_weapon_types_index)
            ),
            opaque_int(
                4,
                source!(schema.phobos_launch_house),
                -3,
                i32::MAX,
                source!(schema.phobos_house_selectors)
            ),
            wp(5, false)
        ],
        source!(schema.phobos_launch_hint)
    ),
    opcode!(
        901,
        source!(schema.dropship_transport),
        1,
        [
            TEAM,
            int(
                3,
                source!(schema.dropship_index),
                0,
                2,
                source!(schema.dropship_slot)
            ),
            int(
                4,
                source!(schema.dropship_override),
                0,
                1,
                source!(schema.dropship_bool)
            ),
            opaque_int(
                5,
                source!(schema.dropship_owner),
                0,
                i32::MAX,
                source!(schema.dropship_slot)
            ),
            int(
                6,
                source!(schema.dropship_persist),
                0,
                1,
                source!(schema.dropship_bool)
            )
        ],
        source!(schema.dropship_hint)
    ),
];
#[path = "mission_ares.rs"]
pub mod ares;

pub fn opcodes(event: bool) -> impl Iterator<Item = &'static Opcode> {
    (if event { EVENTS } else { ACTIONS })
        .iter()
        .chain((if event { ares::EVENTS } else { ares::ACTIONS }).iter())
}

pub fn opcode(event: bool, id: i32) -> Option<&'static Opcode> {
    opcodes(event).find(|s| s.id == id)
}
pub fn row(event: bool, id: i32) -> Option<Vec<String>> {
    let schema = opcode(event, id)?;
    let mut row = if event {
        if schema.parameter_type == 2 {
            vec![id.to_string(), "2".into(), "0".into(), "E1".into()]
        } else {
            vec![
                id.to_string(),
                schema.parameter_type.to_string(),
                "0".into(),
            ]
        }
    } else {
        vec![
            id.to_string(),
            schema.parameter_type.to_string(),
            "0".into(),
            "0".into(),
            "0".into(),
            "0".into(),
            "0".into(),
            "A".into(),
        ]
    };
    for parameter in schema.parameters {
        row[parameter.index] = match parameter.kind {
            ParameterKind::Reference(_) => "<none>".into(),
            ParameterKind::Waypoint { letters: true } => "A".into(),
            ParameterKind::Type(_) => "E1".into(),
            ParameterKind::Integer { min, .. } if min > 0 => min.to_string(),
            _ => "0".into(),
        };
    }
    Some(row)
}
/// The last map-authored waypoint is ZZZ (VERA20k map format).
pub const MAX_WAYPOINT_INDEX: u32 = 18_277;

pub fn waypoint_token(index: u32) -> Result<String> {
    ensure!(
        index <= MAX_WAYPOINT_INDEX,
        tr!(
            schema.waypoint_number_between_0_max,
            max = MAX_WAYPOINT_INDEX
        )
    );
    let mut ordinal = index + 1;
    let mut letters = ['A'; 3];
    let mut start = letters.len();
    while ordinal != 0 {
        ordinal -= 1;
        start -= 1;
        letters[start] = char::from(b'A' + (ordinal % 26) as u8);
        ordinal /= 26;
    }
    Ok(letters[start..].iter().collect())
}
pub fn waypoint_index(value: &str, letters: bool) -> Option<u32> {
    if letters {
        vera20k_core::map::waypoints::decode_waypoint_token(value)
    } else {
        value
            .parse()
            .ok()
            .filter(|&index| index <= MAX_WAYPOINT_INDEX)
    }
}
pub fn parameter_error(doc: &MapDocument, kind: ParameterKind, value: &str) -> Option<String> {
    match kind {
        ParameterKind::Integer { min, max, unit, .. } => {
            if value.parse::<i32>().ok().is_none_or(|n| n < min || n > max) {
                return Some(tr!(
                    schema.integer_min_max_unit,
                    min = min,
                    max = max,
                    unit = ra2_map_i18n::text(unit)
                ));
            }
        }
        ParameterKind::Reference(Kind::Variable) => {
            if value.parse::<u32>().ok().is_none_or(|n| n >= 100) {
                return Some(tr!(schema.local_variable_0_99).into());
            }
        }
        ParameterKind::Reference(Kind::Global) => {
            if value
                .parse::<usize>()
                .ok()
                .is_none_or(|n| n >= crate::campaign::GLOBAL_COUNT)
            {
                return Some(tr!(common.global_variable_0_49).into());
            }
        }
        ParameterKind::Waypoint { letters } => {
            let id = waypoint_index(value, letters);
            if id.is_none_or(|id| {
                !doc.record_iter()
                    .any(|(_, r)| r.section == "Waypoints" && r.key.parse::<u32>().ok() == Some(id))
            }) {
                return Some(
                    if letters {
                        tr!(schema.waypoint_not_found_use_b_aa)
                    } else {
                        tr!(schema.numeric_waypoint_not_found)
                    }
                    .into(),
                );
            }
        }
        ParameterKind::Country => {
            if value.parse::<i32>().ok().is_none_or(|n| n < -1) {
                return Some(tr!(schema.country_index_1_nonnegative).into());
            }
        }
        ParameterKind::Cell128 => {
            if value.parse::<i32>().ok().is_none_or(|n| {
                n < 0
                    || n / 128 > i32::from(u16::MAX)
                    || doc
                        .check_cell([(n % 128) as u16, (n / 128) as u16])
                        .is_err()
            }) {
                return Some(tr!(schema.coordinates_y_128_x_inside_map).into());
            }
        }
        ParameterKind::Type(_) if value.is_empty() || value.len() > 24 => {
            return Some(tr!(schema.type_id_1_24_bytes).into());
        }
        ParameterKind::Csf if value.is_empty() || value.len() > 31 => {
            return Some(tr!(schema.csf_label_1_31_bytes).into());
        }
        _ => {}
    }
    None
}

#[path = "mission_scripts.rs"]
pub mod scripts;
