//! Authoring diagnostics. Unknown extensions remain editable and round-trip unchanged.
use super::{
    ExternalDefinitions, Issue, Kind, cell_at, csv, decode_list, fields, ids, references, same_id,
    schema,
};
use crate::document::MapDocument;
use ra2_map_i18n::{source, tr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Capability,
}
impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Error => source!(common.error),
            Self::Warning => source!(media.warning),
            Self::Capability => source!(mission.capability_note),
        }
    }
}
#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub issue: Issue,
    pub severity: Severity,
    /// Physical form field, e.g. Events or Credits. Row details are in message.
    pub field: String,
}

pub fn diagnostics(doc: &MapDocument, external: Option<&ExternalDefinitions>) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut add = |kind, id: &str, field: &str, severity, message: String, cell| {
        out.push(Diagnostic {
            issue: Issue {
                kind,
                id: id.into(),
                message,
                cell,
            },
            severity,
            field: field.into(),
        });
    };
    if let Some(definitions) = external
        && let Some(error) = &definitions.error
    {
        add(
            Kind::Basic,
            "Basic",
            "",
            Severity::Warning,
            tr!(
                mission.could_not_read_source_fixed_ai,
                source = definitions.source,
                error = error
            ),
            None,
        );
    }
    for r in references(doc) {
        if ids(doc, r.to.0)
            .iter()
            .any(|id| same_id(r.to.0, id, &r.to.1))
            || external.is_some_and(|e| e.contains(r.to.0, &r.to.1))
            || (r.to.0 == Kind::House && matches!(r.to.1.as_str(), "Neutral" | "Special"))
        {
            continue;
        }
        let fixed = matches!(r.to.0, Kind::Team | Kind::Script | Kind::TaskForce);
        // Event Team names and object Tag display names have additional native
        // alias lookup paths; do not claim a definite missing ID for those.
        let alias = matches!(r.field.as_str(), "Event Team" | "对象 Tag");
        let uncertain = alias
            || (fixed && external.is_none_or(|e| e.source.is_empty() || e.error.is_some()))
            || (r.to.0 == Kind::House && ids(doc, Kind::House).is_empty());
        let field = match (r.from.0, r.field.as_str()) {
            (Kind::Trigger, "Action" | "Local" | "Global") => "Actions",
            (Kind::Trigger, "Event Team" | "Event Local" | "Event Global") => "Events",
            (Kind::Trigger, _) => "Triggers",
            (Kind::Tag, _) => "Tags",
            (Kind::CellTag, _) => "CellTags",
            (Kind::AiTrigger, _) => "AITriggerTypes",
            _ => &r.field,
        };
        add(
            r.from.0,
            &r.from.1,
            field,
            if uncertain {
                Severity::Warning
            } else {
                Severity::Error
            },
            if uncertain {
                tr!(
                    mission.field_kind_id_undefined_map_external,
                    field = r.field_label(),
                    kind = ra2_map_i18n::text(r.to.0.label()),
                    id = r.to.1
                )
            } else {
                tr!(
                    mission.field_kind_id_missing_map_loaded,
                    field = r.field_label(),
                    kind = ra2_map_i18n::text(r.to.0.label()),
                    id = r.to.1
                )
            },
            r.cell,
        );
    }
    let waypoint = |id: u32| {
        doc.records()
            .values()
            .any(|r| r.section == "Waypoints" && r.key == id.to_string())
    };
    for id in ids(doc, Kind::Trigger) {
        let header = csv(&doc.ini_text("Triggers", &id));
        if header.len() < 8 || header[..header.len().min(8)].iter().any(String::is_empty) {
            add(
                Kind::Trigger,
                &id,
                "Triggers",
                Severity::Warning,
                tr!(mission.trigger_header_fewer_than_8_nonempty).into(),
                None,
            );
        }
        for (index, label) in [
            (3, tr!(common.disabled)),
            (4, tr!(common.easy)),
            (5, tr!(common.normal)),
            (6, tr!(common.hard)),
            (7, tr!(mission.transfer_capture)),
        ] {
            if header
                .get(index)
                .is_some_and(|v| !matches!(v.as_str(), "0" | "1"))
            {
                add(
                    Kind::Trigger,
                    &id,
                    "Triggers",
                    Severity::Warning,
                    tr!(mission.use_0_1_label_engine_reads, label = label),
                    None,
                );
            }
        }
        for (section, event) in [("Events", true), ("Actions", false)] {
            let rows = match decode_list(&doc.ini_text(section, &id), event) {
                Ok(rows) => rows,
                Err(error) => {
                    add(
                        Kind::Trigger,
                        &id,
                        section,
                        Severity::Warning,
                        tr!(
                            mission.section_error_original_text_preserved,
                            section = section,
                            error = error
                        ),
                        None,
                    );
                    continue;
                }
            };
            for (index, row) in rows.iter().enumerate() {
                let number = row[0].parse::<i32>().unwrap_or(-1);
                let Some(spec) = schema::opcode(event, number) else {
                    add(
                        Kind::Trigger,
                        &id,
                        section,
                        Severity::Capability,
                        tr!(
                            mission.item_index_unknown_id_number_original,
                            index = index + 1,
                            number = number
                        ),
                        None,
                    );
                    continue;
                };
                if row[1].parse::<i32>().ok() != Some(spec.parameter_type) {
                    add(
                        Kind::Trigger,
                        &id,
                        section,
                        Severity::Warning,
                        tr!(
                            mission.item_index_parameter_type_actual_but,
                            index = index + 1,
                            actual = row[1],
                            expected = spec.parameter_type
                        ),
                        None,
                    );
                    continue;
                }
                for p in spec.parameters {
                    if let Some(error) = row
                        .get(p.index)
                        .and_then(|v| schema::parameter_error(doc, p.kind, v))
                    {
                        add(
                            Kind::Trigger,
                            &id,
                            section,
                            Severity::Error,
                            tr!(
                                mission.item_index_label_error,
                                index = index + 1,
                                label = ra2_map_i18n::text(p.label),
                                error = error
                            ),
                            None,
                        );
                    }
                }
            }
        }
    }
    for kind in [Kind::TaskForce, Kind::Script] {
        for id in ids(doc, kind) {
            for (key, value) in fields(doc, kind, &id) {
                if let Ok(index) = key.parse::<usize>() {
                    let value = String::from_utf8_lossy(&value);
                    let parts = csv(&value);
                    let valid = index < if kind == Kind::TaskForce { 6 } else { 50 }
                        && parts.len() == 2
                        && parts[0].parse::<i32>().is_ok()
                        && if kind == Kind::TaskForce {
                            !parts[1].is_empty() && parts[0].parse::<i32>().is_ok_and(|n| n > 0)
                        } else {
                            parts[1].parse::<i32>().is_ok()
                        };
                    if valid && kind == Kind::Script {
                        if let Some(spec) = schema::scripts::opcode(parts[0].parse().unwrap()) {
                            for p in spec.parameters {
                                let error = if spec.id == 6 {
                                    parts[1]
                                        .parse::<usize>()
                                        .ok()
                                        .filter(|n| {
                                            *n > 0
                                                && doc
                                                    .ini_value(&id, &(n - 1).to_string())
                                                    .is_some()
                                        })
                                        .is_none()
                                        .then(|| {
                                            tr!(mission.jump_target_row_does_not_exist).to_owned()
                                        })
                                } else {
                                    schema::parameter_error(doc, p.kind, &parts[p.index])
                                };
                                if let Some(error) = error {
                                    add(
                                        kind,
                                        &id,
                                        &key,
                                        Severity::Error,
                                        tr!(
                                            mission.label_error,
                                            label = ra2_map_i18n::text(p.label),
                                            error = error
                                        ),
                                        None,
                                    );
                                }
                            }
                        } else {
                            add(
                                kind,
                                &id,
                                &key,
                                Severity::Capability,
                                tr!(
                                    mission.script_action_opcode_no_verified_parameter,
                                    opcode = parts[0]
                                ),
                                None,
                            );
                        }
                    }
                    if !valid {
                        add(
                            kind,
                            &id,
                            &key,
                            Severity::Error,
                            tr!(mission.record_exceeds_engine_list_capacity).into(),
                            None,
                        );
                    }
                }
            }
        }
    }
    for id in ids(doc, Kind::CellTag) {
        if cell_at(doc, &id).is_none() {
            add(
                Kind::CellTag,
                &id,
                "CellTags",
                Severity::Error,
                tr!(mission.invalid_cell_coordinates_cell_outside_size).into(),
                None,
            );
        }
    }
    for id in ids(doc, Kind::Tag) {
        let f = csv(&doc.ini_text("Tags", &id));
        if f.len() < 3 || f[2].is_empty() || f[0].parse::<u8>().ok().is_none_or(|n| n > 2) {
            add(
                Kind::Tag,
                &id,
                "Tags",
                Severity::Warning,
                tr!(mission.use_repeat_mode_0_2_name).into(),
                None,
            );
        }
    }
    for id in ids(doc, Kind::Variable) {
        let f = csv(&doc.ini_text("VariableNames", &id));
        if id.parse::<u8>().ok().is_none_or(|n| n >= 100) {
            add(
                Kind::Variable,
                &id,
                "VariableNames",
                Severity::Error,
                tr!(mission.local_variable_id_between_0_99).into(),
                None,
            );
        }
        if f.get(1)
            .is_some_and(|value| !matches!(value.as_str(), "0" | "1"))
        {
            add(
                Kind::Variable,
                &id,
                "VariableNames",
                Severity::Warning,
                tr!(mission.use_0_1_initial_value_engine).into(),
                None,
            );
        }
    }
    for kind in [Kind::Basic, Kind::House, Kind::Team] {
        for id in ids(doc, kind) {
            for (key, raw) in fields(doc, kind, &id) {
                if raw.is_empty() {
                    continue;
                }
                let text = String::from_utf8_lossy(&raw);
                let boolean = match kind {
                    Kind::Basic => matches!(
                        key.as_str(),
                        "MultiplayerOnly" | "EndOfGame" | "OneTimeOnly" | "SkipScore"
                    ),
                    Kind::House => key == "PlayerControl",
                    Kind::Team => matches!(
                        key.as_str(),
                        "Autocreate"
                            | "Full"
                            | "Recruiter"
                            | "Prebuild"
                            | "Reinforce"
                            | "Suicide"
                            | "Aggressive"
                            | "LooseRecruit"
                            | "AreTeamMembersRecruitable"
                            | "OnTransOnly"
                            | "AvoidThreats"
                            | "UseTransportOrigin"
                            | "Whiner"
                            | "Droppod"
                            | "Annoyance"
                            | "IonImmune"
                            | "IsBaseDefense"
                            | "OnlyTargetHouseEnemy"
                            | "TransportsReturnOnUnload"
                    ),
                    _ => false,
                };
                // CCINI ReadBool uses the first byte, not a closed list of words.
                if boolean
                    && !matches!(
                        text.bytes().next().map(|b| b.to_ascii_uppercase()),
                        Some(b'0' | b'1' | b'F' | b'N' | b'T' | b'Y')
                    )
                {
                    add(
                        kind,
                        &id,
                        &key,
                        Severity::Warning,
                        tr!(mission.read_bool_cannot_recognize_value_engine).into(),
                        None,
                    );
                }
                let integer = match kind {
                    Kind::House => matches!(key.as_str(), "IQ" | "Credits" | "TechLevel"),
                    Kind::Team => matches!(
                        key.as_str(),
                        "Max" | "Priority" | "VeteranLevel" | "TechLevel" | "Group"
                    ),
                    _ => false,
                };
                if integer && text.parse::<i32>().is_err() {
                    add(
                        kind,
                        &id,
                        &key,
                        Severity::Warning,
                        tr!(mission.value_not_complete_32_bit_integer).into(),
                        None,
                    );
                }
                if kind == Kind::House
                    && key == "Credits"
                    && text
                        .parse::<i32>()
                        .is_ok_and(|n| n.checked_mul(100).is_none())
                {
                    add(
                        kind,
                        &id,
                        &key,
                        Severity::Warning,
                        tr!(mission.credits_100_exceeds_32_bit_funds).into(),
                        None,
                    );
                }
                if kind == Kind::Team
                    && key == "Waypoint"
                    && text != "-1"
                    && schema::waypoint_index(&text, true).is_none_or(|n| !waypoint(n))
                {
                    add(
                        kind,
                        &id,
                        &key,
                        Severity::Error,
                        tr!(mission.waypoint_text_does_not_exist, text = text),
                        None,
                    );
                }
            }
        }
    }
    for id in ids(doc, Kind::AiTrigger) {
        let raw = doc.ini_text("AITriggerTypes", &id);
        if raw.is_empty() {
            if !external.is_some_and(|e| e.contains(Kind::AiTrigger, &id)) {
                add(
                    Kind::AiTrigger,
                    &id,
                    "AITriggerTypesEnable",
                    Severity::Warning,
                    tr!(mission.no_matching_aitrigger_types_entry_found).into(),
                    None,
                );
            }
        } else {
            match crate::ai_triggers::decode(&raw) {
                Err(e) => add(
                    Kind::AiTrigger,
                    &id,
                    "AITriggerTypes",
                    Severity::Warning,
                    tr!(mission.e_original_text_preserved, e = format!("{e:#}")),
                    None,
                ),
                Ok(f) => {
                    if let Some(e) = external.filter(|e| e.error.is_none() && !e.source.is_empty())
                    {
                        for (i, known, registry) in [
                            (2, &e.countries, "Countries"),
                            (5, &e.object_types, "ObjectTypes"),
                        ] {
                            let token = &f[i];
                            let local = if registry == "Countries" {
                                doc.ini_entries(registry)
                                    .iter()
                                    .any(|(_, _, v)| v.eq_ignore_ascii_case(token.as_bytes()))
                            } else {
                                [
                                    "BuildingTypes",
                                    "VehicleTypes",
                                    "InfantryTypes",
                                    "AircraftTypes",
                                ]
                                .iter()
                                .any(|s| {
                                    doc.ini_entries(s)
                                        .iter()
                                        .any(|(_, _, v)| v.eq_ignore_ascii_case(token.as_bytes()))
                                })
                            };
                            if !matches!(token.as_str(), "<none>" | "<all>")
                                && !known.iter().any(|id| id.eq_ignore_ascii_case(token))
                                && !local
                            {
                                add(
                                    Kind::AiTrigger,
                                    &id,
                                    "AITriggerTypes",
                                    Severity::Error,
                                    tr!(
                                        mission.field_i_token_not_registered_current,
                                        i = i,
                                        token = token,
                                        registry = registry
                                    ),
                                    None,
                                );
                            }
                        }
                    }
                    for (i, error) in crate::ai_triggers::errors(&f) {
                        add(
                            Kind::AiTrigger,
                            &id,
                            "AITriggerTypes",
                            Severity::Warning,
                            tr!(mission.field_i_error, i = i, error = error),
                            None,
                        );
                    }
                    if f[1].eq_ignore_ascii_case("<none>") {
                        add(
                            Kind::AiTrigger,
                            &id,
                            "AITriggerTypes",
                            Severity::Error,
                            tr!(mission.ai_not_deploy_team_because_primary).into(),
                            None,
                        );
                    }
                    if f[4].parse::<i32>().is_ok_and(|n| !(-1..=7).contains(&n)) {
                        add(
                            Kind::AiTrigger,
                            &id,
                            "AITriggerTypes",
                            Severity::Capability,
                            tr!(mission.condition_outside_verified_engine_range).into(),
                            None,
                        );
                    }
                }
            }
        }
        let enabled = doc.ini_text("AITriggerTypesEnable", &id);
        if !enabled.is_empty()
            && !["yes", "no", "true", "false", "1", "0", "on", "off"]
                .iter()
                .any(|v| enabled.eq_ignore_ascii_case(v))
        {
            add(
                Kind::AiTrigger,
                &id,
                "AITriggerTypesEnable",
                Severity::Warning,
                tr!(mission.unrecognized_value_defaults_false).into(),
                None,
            );
        }
    }
    for house in ids(doc, Kind::House) {
        match crate::base_nodes::read(doc, &house) {
            Err(error) => add(
                Kind::House,
                &house,
                "NodeCount",
                Severity::Warning,
                tr!(
                    mission.base_plan_cannot_safely_edited_error,
                    error = format!("{error:#}")
                ),
                None,
            ),
            Ok(nodes) => {
                for (i, node) in nodes.iter().enumerate() {
                    if !node.control()
                        && let Some(e) =
                            external.filter(|e| e.error.is_none() && !e.source.is_empty())
                        && !e
                            .buildings
                            .iter()
                            .any(|id| id.eq_ignore_ascii_case(&node.building))
                        && !doc
                            .ini_entries("BuildingTypes")
                            .iter()
                            .any(|(_, _, v)| v.eq_ignore_ascii_case(node.building.as_bytes()))
                    {
                        add(
                            Kind::House,
                            &house,
                            &format!("{i:03}"),
                            Severity::Error,
                            tr!(
                                mission.base_node_building_type_building_not,
                                building = node.building
                            ),
                            Some(node.cell),
                        );
                    }
                    if node.cell != [0, 0] && doc.terrain(node.cell).is_none() {
                        add(
                            Kind::House,
                            &house,
                            &format!("{i:03}"),
                            Severity::Error,
                            tr!(mission.base_node_outside_map_grid).into(),
                            Some(node.cell),
                        );
                    }
                    if node.control() && !matches!(node.building.as_str(), "-1" | "-2" | "-3") {
                        add(
                            Kind::House,
                            &house,
                            &format!("{i:03}"),
                            Severity::Capability,
                            tr!(
                                mission.control_node_building_outside_verified_set,
                                building = node.building
                            ),
                            Some(node.cell),
                        );
                    }
                }
                for (_, key, _) in doc.ini_entries(&house) {
                    if let Ok(n) = key.parse::<usize>()
                        && key == format!("{n:03}")
                        && n >= doc
                            .ini_text(&house, "NodeCount")
                            .trim()
                            .parse::<usize>()
                            .unwrap_or(0)
                    {
                        add(
                            Kind::House,
                            &house,
                            &key,
                            Severity::Warning,
                            tr!(mission.engine_ignores_orphan_nodes_outside_node).into(),
                            None,
                        );
                    }
                }
            }
        }
    }
    for (key, value) in fields(doc, Kind::Basic, "Basic") {
        let value = String::from_utf8_lossy(&value);
        if value.is_empty() {
            continue;
        }
        let error = match key.as_str() {
            "CarryOverCap" if value.parse::<i32>().is_err() => {
                Some(tr!(mission.enter_32_bit_integer_use_1))
            }
            "CarryOverMoney"
                if value
                    .trim_end_matches('%')
                    .parse::<f64>()
                    .ok()
                    .is_none_or(|n| {
                        !n.is_finite() || n < 0. || n > if value.ends_with('%') { 100. } else { 1. }
                    }) =>
            {
                Some(tr!(mission.use_0_100_decimal_0_1))
            }
            "NextScenario" | "AltNextScenario" if value.len() > 259 => {
                Some(tr!(mission.target_filename_exceeds_engine_259))
            }
            _ => None,
        };
        if let Some(error) = error {
            add(
                Kind::Basic,
                "Basic",
                &key,
                Severity::Warning,
                error.into(),
                None,
            );
        }
    }
    if doc
        .ini_text("Basic", "SkipMapSelect")
        .eq_ignore_ascii_case("yes")
        && !doc
            .ini_text("Basic", "EndOfGame")
            .eq_ignore_ascii_case("yes")
        && !doc
            .ini_text("Basic", "OneTimeOnly")
            .eq_ignore_ascii_case("yes")
    {
        for key in ["NextScenario", "AltNextScenario"] {
            if doc.ini_text("Basic", key).is_empty() {
                add(
                    Kind::Basic,
                    "Basic",
                    key,
                    Severity::Warning,
                    tr!(mission.no_next_mission_specified_direct).into(),
                    None,
                );
            }
        }
    }
    out
}
