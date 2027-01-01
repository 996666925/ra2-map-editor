//! Display text only. INI keys, resource IDs and editable values stay unchanged.
use std::borrow::Cow;
use std::path::{Component, Path, Prefix};

/// Display canonical Windows paths in Explorer notation. Keep the original
/// path for I/O and comparisons, including when reopening recent maps.
pub fn path(value: impl AsRef<Path>) -> String {
    let path = value.as_ref();
    let text = path.to_string_lossy();
    if let Some(Component::Prefix(prefix)) = path.components().next() {
        match prefix.kind() {
            Prefix::VerbatimDisk(_) => return text[r"\\?\".len()..].to_owned(),
            Prefix::VerbatimUNC(_, _) => return format!(r"\\{}", &text[r"\\?\UNC\".len()..]),
            _ => {}
        }
    }
    text.into_owned()
}

#[test]
fn path_labels_only_simplify_windows_drive_and_share_prefixes() {
    for name in [
        r"H:\map\测试.yrm",
        r"\\server\share\test.map",
        r"\\?\Volume{abc}\map",
        "XMP03T4.MAP",
    ] {
        assert_eq!(path(name), name);
    }
    for (raw, display) in [
        (r"\\?\C:\maps\example.yrm", r"C:\maps\example.yrm"),
        (r"\\?\UNC\server\share\测试.yrm", r"\\server\share\测试.yrm"),
    ] {
        assert_eq!(path(raw), if cfg!(windows) { display } else { raw });
    }
}

/// Keep unfamiliar extension fields readable under their original name.
pub fn field(key: &str) -> &str {
    match key {
        "Name" => crate::tr!(common.name),
        "Author" => crate::tr!(fields.author),
        "Player" => crate::tr!(fields.player_house),
        "House" => crate::tr!(common.house),
        "Country" => crate::tr!(triggers.country),
        "Color" => crate::tr!(fields.color),
        "PlayerControl" => crate::tr!(fields.player_controlled),
        "IQ" => crate::tr!(fields.iq_level),
        "Credits" => crate::tr!(settings.starting_credits),
        "TechLevel" => crate::tr!(playtest.tech_level),
        "Allies" => crate::tr!(fields.allies),
        "Edge" => crate::tr!(fields.reinforcement_entry_edge),
        "ActsLike" => crate::tr!(fields.acts_like_country),
        "PercentBuilt" => crate::tr!(fields.base_prebuilt_percentage),
        "NodeCount" => crate::tr!(fields.base_node_count),
        "MultiplayerOnly" => crate::tr!(fields.multiplayer),
        "HomeCell" => crate::tr!(fields.initial_camera_position),
        "AltHomeCell" => crate::tr!(fields.alternate_camera_position),
        "Intro" => crate::tr!(fields.intro_movie),
        "Brief" => crate::tr!(fields.briefing_movie),
        "Action" => crate::tr!(fields.mission_start_movie),
        "Theme" => crate::tr!(fields.music_theme),
        "Win" => crate::tr!(campaign.victory_movie),
        "Lose" => crate::tr!(fields.defeat_movie),
        "NextScenario" => crate::tr!(fields.next_mission_map),
        "AltNextScenario" => crate::tr!(fields.alternate_mission_map),
        "SkipMapSelect" => crate::tr!(fields.skip_map_selection),
        "TimerInherit" => crate::tr!(fields.inherit_countdown),
        "CarryOverMoney" => crate::tr!(fields.credit_carryover_percentage),
        "CarryOverCap" => crate::tr!(fields.credit_carryover_cap),
        "PostScore" => crate::tr!(fields.post_score_movie),
        "PreMapSelect" => crate::tr!(fields.pre_map_selection_movie),
        "EndOfGame" => crate::tr!(fields.final_campaign_mission),
        "OneTimeOnly" => crate::tr!(fields.one_time),
        "SkipScore" => crate::tr!(fields.skip_score_screen),
        "Script" => crate::tr!(triggers.script),
        "TaskForce" => crate::tr!(mission.task_force),
        "Trigger" => crate::tr!(triggers.trigger),
        "Tag" => crate::tr!(campaign.tag),
        "Group" => crate::tr!(common.group),
        "Waypoint" => crate::tr!(common.starting_waypoint),
        "TransportWaypoint" => crate::tr!(fields.transport_waypoint),
        "Max" => crate::tr!(fields.maximum_simultaneous_count),
        "Priority" => crate::tr!(fields.priority),
        "VeteranLevel" => crate::tr!(fields.veterancy),
        "MindControlDecision" => crate::tr!(fields.mind_control_decision),
        "Autocreate" => crate::tr!(fields.autocreate),
        "Full" => crate::tr!(fields.depart_full),
        "Recruiter" => crate::tr!(fields.allow_recruitment),
        "Prebuild" => crate::tr!(fields.prebuild),
        "Reinforce" => crate::tr!(fields.allow_reinforcements),
        "Suicide" => crate::tr!(fields.suicide_mission),
        "Aggressive" => crate::tr!(fields.aggressive),
        "Annoyance" => crate::tr!(fields.harassment_team),
        "AreTeamMembersRecruitable" => crate::tr!(fields.members_recruitable),
        "AvoidThreats" => crate::tr!(fields.avoid_threats),
        "Droppod" => crate::tr!(fields.drop_pods),
        "GuardSlower" => crate::tr!(fields.slower_guard),
        "IonImmune" => crate::tr!(fields.lightning_storm_immunity),
        "IsBaseDefense" => crate::tr!(fields.base_defense_team),
        "IsTilter" => crate::tr!(fields.allow_tilting),
        "LooseRecruit" => crate::tr!(fields.loose_recruitment),
        "OnTransOnly" => crate::tr!(fields.transports),
        "OnlyTargetHouseEnemy" => crate::tr!(fields.target_house_enemies),
        "TransportsReturnOnUnload" => crate::tr!(fields.return_transports_after_unloading),
        "UseTransportOrigin" => crate::tr!(fields.use_transport_origin),
        "Whiner" => crate::tr!(fields.call_help_attacked),
        "Triggers" => crate::tr!(triggers.trigger_settings),
        "Events" => crate::tr!(fields.events),
        "Actions" => crate::tr!(common.actions),
        "AITriggerTypes" => crate::tr!(fields.ai_trigger_definitions),
        "AITriggerTypesEnable" => crate::tr!(fields.ai_trigger_enabled_state),
        "VariableNames" => crate::tr!(mission.local_variables),
        "EditorGlobalNames" => crate::tr!(fields.global_variable_comments),
        "Structures" => crate::tr!(common.buildings),
        "Units" => crate::tr!(editing.vehicles),
        "Infantry" => crate::tr!(editing.infantry),
        "Aircraft" => crate::tr!(editing.aircraft),
        "UIName" => crate::tr!(fields.display_name),
        "Briefing" => crate::tr!(fields.mission_briefing),
        "LSLoadMessage" => crate::tr!(fields.loading_title),
        "LSLoadBriefing" => crate::tr!(fields.loading_briefing),
        "Ambient" | "IonAmbient" | "DominatorAmbient" => crate::tr!(schema.ambient_brightness),
        "Red" | "IonRed" | "DominatorRed" => crate::tr!(fields.red_component),
        "Green" | "IonGreen" | "DominatorGreen" => crate::tr!(fields.green_component),
        "Blue" | "IonBlue" | "DominatorBlue" => crate::tr!(fields.blue_component),
        "Ground" | "IonGround" | "DominatorGround" => {
            crate::tr!(fields.ground_brightness_compensation)
        }
        "Level" | "IonLevel" | "DominatorLevel" => {
            crate::tr!(fields.brightness_compensation_per_level)
        }
        "DominatorAmbientChangeRate" => crate::tr!(fields.psychic_dominator_lighting_transition),
        "NukeAmbientChangeRate" => crate::tr!(fields.nuclear_lighting_transition_interval),
        _ => key,
    }
}

/// Translate known terrain words without guessing names supplied by mods.
pub fn terrain(name: &str) -> Cow<'_, str> {
    if crate::i18n::selected_language() != crate::i18n::Language::Chinese {
        return Cow::Borrowed(name);
    }
    if let Some(label) = include_str!("terrain_names_zh.tsv")
        .lines()
        .find_map(|line| {
            let (original, label) = line.split_once('\t')?;
            original.eq_ignore_ascii_case(name.trim()).then_some(label)
        })
    {
        return Cow::Borrowed(label);
    }
    let mut translated = String::new();
    for word in name.split_whitespace() {
        let lower = word.to_ascii_lowercase();
        let label = match lower.as_str() {
            "clear" => crate::tr!(fields.clear),
            "rough" => crate::tr!(fields.rough),
            "sand" => crate::tr!(fields.sand),
            "green" | "grass" => crate::tr!(fields.grass),
            "dirt" => crate::tr!(fields.dirt),
            "pave" | "pavement" | "paved" => crate::tr!(fields.pavement),
            "road" | "roads" => crate::tr!(terrain.roads),
            "highway" | "highways" => crate::tr!(assets.highway),
            "rail" | "railroad" | "railroads" => crate::tr!(fields.railroad),
            "track" | "tracks" => crate::tr!(fields.tracks),
            "cliff" | "cliffs" => crate::tr!(terrain.cliffs),
            "ramp" | "ramps" => crate::tr!(terrain.ramps),
            "slope" | "slopes" => crate::tr!(fields.slopes),
            "water" => crate::tr!(assets.water),
            "shore" | "shores" => crate::tr!(fields.shore),
            "beach" | "beaches" => crate::tr!(fields.beach),
            "waterfall" | "waterfalls" => crate::tr!(assets.waterfall),
            "bridge" | "bridges" => crate::tr!(assets.bridge),
            "wood" | "wooden" => crate::tr!(fields.wooden),
            "concrete" => crate::tr!(fields.concrete),
            "destroyable" | "destructible" => crate::tr!(fields.destructible),
            "cave" | "caves" => crate::tr!(fields.cave),
            "tunnel" | "tunnels" => crate::tr!(common.tunnel),
            "entrance" | "entrances" => crate::tr!(fields.entrance),
            "ice" => crate::tr!(fields.ice),
            "snow" => crate::tr!(fields.snow),
            "rock" | "rocks" => crate::tr!(fields.rocks),
            "lat" => crate::tr!(fields.lat),
            "to" => crate::tr!(fields.to),
            "transition" | "transitions" => crate::tr!(fields.transition),
            "misc" | "misc." | "miscellaneous" => crate::tr!(fields.miscellaneous),
            "fix" | "fixes" => crate::tr!(fields.fix),
            "end" | "ends" => crate::tr!(fields.end),
            "piece" | "pieces" => crate::tr!(fields.piece),
            "median" | "medians" => crate::tr!(fields.median),
            "junction" | "junctions" => crate::tr!(fields.junction),
            "curve" | "curves" => crate::tr!(fields.curve),
            "straight" => crate::tr!(fields.straight),
            "small" => crate::tr!(fields.small),
            "large" => crate::tr!(fields.large),
            "low" => crate::tr!(fields.low),
            "high" => crate::tr!(fields.high),
            "broken" | "damaged" => crate::tr!(fields.damaged),
            "slopepieces" => crate::tr!(fields.slope_pieces),
            "north" => crate::tr!(fields.north),
            "south" => crate::tr!(fields.south),
            "east" => crate::tr!(fields.east),
            "west" => crate::tr!(fields.west),
            _ if word
                .bytes()
                .all(|b| b.is_ascii_digit() || b"-+/()".contains(&b)) =>
            {
                word
            }
            _ => return Cow::Borrowed(name),
        };
        translated.push_str(label);
    }
    if translated.is_empty() {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(translated)
    }
}

pub fn terrain_brush(label: &str) -> Cow<'_, str> {
    if let Some((group, detail)) = label.split_once(" · ")
        && let Cow::Owned(group) = terrain(group)
    {
        return Cow::Owned(format!("{group} · {detail}"));
    }
    Cow::Borrowed(label)
}
