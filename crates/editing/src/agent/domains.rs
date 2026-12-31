//! Domain commands call the document services used by the graphical editor.
use super::*;
use ra2_map_document::{
    crate_settings, lighting, map_settings,
    mission::{self, Kind},
};
use ra2_map_mcp::domains::*;

pub(super) fn mission_kind(kind: MissionKind) -> Kind {
    match kind {
        MissionKind::Basic => Kind::Basic,
        MissionKind::House => Kind::House,
        MissionKind::Trigger => Kind::Trigger,
        MissionKind::Tag => Kind::Tag,
        MissionKind::CellTag => Kind::CellTag,
        MissionKind::TaskForce => Kind::TaskForce,
        MissionKind::Script => Kind::Script,
        MissionKind::Team => Kind::Team,
        MissionKind::Variable => Kind::Variable,
        MissionKind::AiTrigger => Kind::AiTrigger,
        MissionKind::Global => Kind::Global,
    }
}
pub(super) fn kind_name(kind: Kind) -> String {
    match kind {
        Kind::Basic => "basic",
        Kind::House => "house",
        Kind::Trigger => "trigger",
        Kind::Tag => "tag",
        Kind::CellTag => "cell_tag",
        Kind::TaskForce => "task_force",
        Kind::Script => "script",
        Kind::Team => "team",
        Kind::Variable => "variable",
        Kind::AiTrigger => "ai_trigger",
        Kind::Global => "global",
    }
    .into()
}
fn enum_name(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .unwrap()
        .as_str()
        .unwrap()
        .into()
}
pub(super) fn diagnostic_row(diagnostic: mission::Diagnostic) -> Json {
    let issue = diagnostic.issue;
    json!({
        "category": kind_name(issue.kind),
        "id": issue.id,
        "field": diagnostic.field,
        "severity": format!("{:?}", diagnostic.severity),
        "message": issue.message,
        "cell": issue.cell,
    })
}

fn diagnostics(document: &MapDocument, scene: &MapScene) -> Vec<Json> {
    mission::diagnostics(document, Some(&scene.mission_definitions))
        .into_iter()
        .map(diagnostic_row)
        .collect()
}

pub(super) fn ini_source_sha256(document: &MapDocument) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(document.base.raw.bytes.as_ref()))
}
pub(super) fn ini_target(
    source_sha256: &str,
    section: &str,
    key: &str,
    target: &Target,
) -> IniEntryTarget {
    IniEntryTarget {
        source_sha256: source_sha256.into(),
        section: section.into(),
        key: key.into(),
        entry: match target {
            Target::IniLine(line) => IniEntryIdentity::Line { line: *line },
            Target::IniNew(_, _) => IniEntryIdentity::Pending,
            _ => unreachable!("physical INI entries only"),
        },
    }
}
pub(super) fn check_ini_edit(document: &MapDocument, section: &str, key: &str) -> Result<()> {
    ra2_map_document::ini_edit::validate_target(section, key)?;
    ensure!(
        !matches!(
            section,
            "Tubes"
                | "TunnelPortalBackup"
                | "TunnelPortalFacing"
                | "TunnelReverse"
                | "EditorStartupGarrison"
                | "VeraDerelicts"
                | "EditorTriggerInfo"
                | "YRMapEditorLayersPack"
                | "VeraWasmRulesPack"
                | "VeraWasmUIPack"
                | "YRMapEditorProduction"
                | "YRMapEditorProductionAIBuildThis"
                | "YRMapEditorProductionTechLevel"
                | "YRMapEditorProductionBuildLimit"
                | "YRMapEditorProductionBaseNodes"
        ) && section != vera20k_core::map::ext_module_pack::SECTION,
        "Use the dedicated typed editor command for this structured INI section"
    );
    ensure!(
        !mission::Kind::ALL
            .iter()
            .any(|kind| kind.registry() == section)
            && !["Events", "Actions", "AITriggerTypesEnable"].contains(&section)
            && !mission::Kind::ALL
                .iter()
                .filter(|kind| kind.section_definition())
                .any(|kind| mission::ids(document, *kind).iter().any(|id| id == section)),
        "Use mission_edit for mission definitions"
    );
    Ok(())
}
pub(super) fn ini_repeated_section(document: &MapDocument, section: &str) -> bool {
    document
        .base
        .raw
        .lines
        .iter()
        .filter(|row| {
            row.section == section
                && document.base.raw.bytes[row.bytes.clone()]
                    .trim_ascii_start()
                    .starts_with(b"[")
        })
        .take(2)
        .count()
        > 1
}
fn ini_native_ambiguous(document: &MapDocument, section: &str, key: &str) -> bool {
    ini_repeated_section(document, section)
        || !document.base.reads_ares
            && document
                .physical_ini_entries(section)
                .iter()
                .filter(|(_, candidate, _)| candidate == key)
                .take(2)
                .count()
                > 1
}
fn ini_effective_target(document: &MapDocument, section: &str, key: &str) -> Option<Target> {
    let mut entries = document
        .physical_ini_entries(section)
        .into_iter()
        .filter(|(_, candidate, bytes)| candidate == key && !bytes.is_empty());
    if document.base.reads_ares {
        entries.next_back()
    } else {
        entries.next()
    }
    .map(|(target, _, _)| target)
}

pub(super) fn map_ui(
    document: &mut MapDocument,
    scene: &MapScene,
    operations: &[MapUiOperation],
) -> Result<Vec<Json>> {
    use ra2_map_ui::map_ui_layout::Draft;
    let original = Draft::read(document);
    let mut draft = original.clone();
    let mut results = Vec::new();
    let layout_fields = |layout: &MapUiLayout| {
        let mut fields = Vec::new();
        if let Some(hold) = layout.hold {
            fields.push(("Hold".to_string(), Some(enum_name(hold))));
        }
        for (key, value) in [
            ("X", layout.x.map(|v| v.to_string())),
            ("Y", layout.y.map(|v| v.to_string())),
            ("Width", layout.width.map(|v| v.to_string())),
            ("Height", layout.height.map(|v| v.to_string())),
        ] {
            if let Some(value) = value {
                fields.push((key.to_string(), Some(value)));
            }
        }
        fields
    };
    for operation in operations {
        let patch = |fields: &[MissionField]| {
            fields
                .iter()
                .map(|f| (f.key.clone(), f.value.value().map(str::to_owned)))
                .collect::<Vec<_>>()
        };
        match operation {
            MapUiOperation::ArtReference { name, resource } => {
                let actual = resource.as_ref().map(|value| {
                    scene.mission_resources.choices.get("UiArt").into_iter().flatten()
                        .find(|(name,_)|name.eq_ignore_ascii_case(value))
                        .map(|(name,_)|name.as_str())
                        .context("UiArt resource is not loaded; refresh resources and query map_ui_art first")
                }).transpose()?;
                draft.set_art_reference(name, actual)?;
            }
            MapUiOperation::Drag { name, dx, dy, grid } => {
                draft.drag_component(name, [*dx, *dy], grid.map(MapUiGrid::pixels))?
            }
            MapUiOperation::Resize {
                name,
                screen,
                handle,
                dx,
                dy,
                grid,
            } => draft.resize_component(
                name,
                screen.pixels(),
                handle.edge(),
                [*dx, *dy],
                grid.map(MapUiGrid::pixels),
            )?,
            MapUiOperation::Reanchor {
                name,
                screen,
                anchor,
            } => draft.reanchor_component(name, screen.pixels(), &enum_name(anchor))?,
            MapUiOperation::Align {
                names,
                screen,
                alignment,
            } => {
                let (axis, along) = alignment.axis_and_along();
                draft.arrange_components(names, screen.pixels(), axis, Some(along))?;
            }
            MapUiOperation::Distribute {
                names,
                screen,
                axis,
            } => draft.arrange_components(
                names,
                screen.pixels(),
                if matches!(axis, MapUiAxis::Horizontal) {
                    0
                } else {
                    1
                },
                None,
            )?,
            MapUiOperation::Template { template, name } => draft.insert_template(
                match template {
                    MapUiTemplate::Objectives => 0,
                    MapUiTemplate::Actions => 1,
                    MapUiTemplate::Status => 2,
                },
                name,
            )?,
            MapUiOperation::Nudge { name, dx, dy } => {
                draft.nudge_component(name, *dx as f32, *dy as f32)?
            }
            MapUiOperation::Create {
                name,
                kind,
                parent,
                layout,
                fields,
            } => {
                ensure!(
                    !fields
                        .iter()
                        .any(|field| field.key.eq_ignore_ascii_case("Type")),
                    "Create kind declares Type; do not repeat it in fields"
                );
                let geometry = layout.as_ref().map(&layout_fields);
                if let Some(geometry) = &geometry {
                    ensure!(
                        !fields.iter().any(|field| geometry
                            .iter()
                            .any(|(key, _)| key.eq_ignore_ascii_case(&field.key))),
                        "Layout and fields repeat a geometry key; specify it once"
                    );
                }
                draft.create_component(name, &enum_name(kind), parent.as_deref())?;
                draft.patch_component(name, &patch(fields))?;
                if let Some(geometry) = geometry {
                    draft.patch_geometry(name, &geometry)?;
                }
            }
            MapUiOperation::Layout { name, layout } => {
                draft.patch_geometry(name, &layout_fields(layout))?
            }
            MapUiOperation::Patch { name, fields } => {
                draft.patch_component(name, &patch(fields))?
            }
            MapUiOperation::Rename { name, new_name } => draft.rename_component(name, new_name)?,
            MapUiOperation::Clone { name, new_name } => draft.clone_component(name, new_name)?,
            MapUiOperation::Delete { name, subtree } => draft.delete_component(name, *subtree)?,
            MapUiOperation::Move {
                name,
                parent,
                before,
            } => draft.move_component(name, parent.as_deref(), before.as_deref())?,
        }
        let opaque_anchor = match operation {
            MapUiOperation::Create { fields, .. } | MapUiOperation::Patch { fields, .. } => fields
                .iter()
                .any(|field| field.key.eq_ignore_ascii_case("Anchor")),
            _ => false,
        };
        let mut result = json!({"operation":operation,"status":"prepared"});
        if opaque_anchor {
            result["notes"] = json!([
                "Anchor is preserved as opaque data and does not set the built-in anchor. Use typed layout.hold or the actual INI key Hold. Query map_ui_geometry.hold to inspect the effective anchor."
            ]);
        }
        results.push(result);
    }
    draft.apply(&original, document)?;
    Ok(results)
}
pub(super) fn settings(
    document: &mut MapDocument,
    scene: &MapScene,
    operations: &[SettingsOperation],
) -> Result<Vec<Json>> {
    let mut results = Vec::new();
    let mut lights = false;
    let mut crates = false;
    // One baseline digest per physical-edit batch, never one digest per row.
    let ini_source = operations
        .iter()
        .any(|op| matches!(op, SettingsOperation::IniEntry { .. }))
        .then(|| ini_source_sha256(document));
    for op in operations {
        match op {
            SettingsOperation::RoomOption { key, target, value } => {
                let mut draft = ra2_map_document::room_options::Draft::read(document);
                draft.set(
                    matches!(target, RoomOptionTarget::Forced),
                    &enum_name(key),
                    *value,
                )?;
                draft.apply(document)?;
            }
            SettingsOperation::Players { count } => {
                ra2_map_document::player_starts::set_count(document, *count)?
            }
            SettingsOperation::Information {
                section,
                key,
                value,
            } => {
                use ra2_map_document::map_information::{Draft, FIELDS};
                let section = enum_name(section);
                let field = FIELDS
                    .iter()
                    .find(|f| f.section == section && f.key == *key)
                    .context("Unknown map information field; query information_fields")?;
                let mut draft = Draft::read(document);
                draft.values.insert(
                    (field.section, field.key),
                    value.value().unwrap_or_default().into(),
                );
                draft.apply(document)?;
            }
            SettingsOperation::Production { disabled } => {
                use ra2_map_document::production_settings::{self, Restriction as R};
                let restrictions = disabled
                    .iter()
                    .map(|r| match r {
                        ProductionRestriction::Air => R::Air,
                        ProductionRestriction::Naval => R::Naval,
                        ProductionRestriction::Land => R::Land,
                        ProductionRestriction::Infantry => R::Infantry,
                        ProductionRestriction::Buildings => R::Buildings,
                        ProductionRestriction::Defenses => R::Defenses,
                        ProductionRestriction::SuperweaponBuildings => R::SuperweaponBuildings,
                        ProductionRestriction::Spies => R::Spies,
                        ProductionRestriction::StolenTech => R::StolenTech,
                    })
                    .collect();
                production_settings::apply(
                    document,
                    &restrictions,
                    scene.catalog.production_inventory.as_deref(),
                )?;
            }
            SettingsOperation::Rename { title } => map_settings::rename(document, title)?,
            SettingsOperation::Author { author } => map_settings::set_author(document, author)?,
            SettingsOperation::StartingBases { enabled } => {
                map_settings::set_starting_bases(document, *enabled)?
            }
            SettingsOperation::Lighting { key, value } => {
                document.set_ini(
                    "Lighting",
                    &enum_name(key),
                    value.value().map(|v| v.as_bytes().to_vec()),
                )?;
                lights = true;
            }
            SettingsOperation::Crate { key, value } => {
                document.set_ini(
                    "CrateRules",
                    &enum_name(key),
                    value.value().map(|v| v.as_bytes().to_vec()),
                )?;
                crates = true;
            }
            SettingsOperation::Ini {
                section,
                key,
                value,
                expected,
            } => {
                check_ini_edit(document, section, key)?;
                if let Some(expected) = expected {
                    if let IniExpected::Bytes { bytes } = expected {
                        ensure!(bytes.len() <= 480, "INI expected bytes exceed 480 bytes");
                    }
                    let mut rows = document
                        .physical_ini_entries(section)
                        .into_iter()
                        .filter(|(_, candidate, _)| candidate == key);
                    let selected = if document.base.reads_ares {
                        rows.next_back()
                    } else {
                        rows.next()
                    };
                    ensure!(
                        match (expected, selected) {
                            (IniExpected::Missing, None) => true,
                            (IniExpected::Bytes { bytes }, Some((_, _, old))) => *bytes == old,
                            _ => false,
                        },
                        "INI expected raw bytes do not match the section/key target"
                    );
                }
                document.set_ini(section, key, value.value().map(|v| v.as_bytes().to_vec()))?;
                lights |= section == "Lighting";
                crates |= section == "CrateRules";
            }
            SettingsOperation::IniEntry {
                target,
                value,
                expected,
            } => {
                ensure!(expected.len() <= 480, "INI expected bytes exceed 480 bytes");
                ensure!(
                    Some(&target.source_sha256) == ini_source.as_ref(),
                    "INI physical target belongs to a different source baseline"
                );
                let physical = match target.entry {
                    IniEntryIdentity::Line { line } => Target::IniLine(line),
                    IniEntryIdentity::Pending => {
                        Target::IniNew(target.section.clone(), target.key.clone())
                    }
                };
                let (section, key, _) = document
                    .ini_entry(&physical)
                    .context("INI physical entry does not exist in this document/candidate")?;
                ensure!(
                    section == target.section && key == target.key,
                    "INI physical target section/key does not match"
                );
                check_ini_edit(document, &section, &key)?;
                let bytes = match value {
                    IniBytePatch::Set { bytes } => Some(bytes.clone()),
                    IniBytePatch::Delete => None,
                };
                document.set_ini_entry(physical, expected, bytes)?;
                lights |= section == "Lighting";
                crates |= section == "CrateRules";
            }
        }
        results.push(json!({"operation":op,"status":"prepared"}));
    }
    if lights {
        lighting::Draft::read(document).validate()?;
    }
    if crates {
        crate_settings::Draft::read(document).validate()?;
    }
    let ini_diagnostics = ini_source.as_ref().map(|_| {
        let issues = diagnostics(document,scene);
        json!({"error_count":issues.iter().filter(|issue|issue["severity"]=="Error").count(),"issue_count":issues.len(),"query":{"kind":"mission_diagnostics"}})
    });
    for (op, result) in operations.iter().zip(&mut results) {
        if let SettingsOperation::IniEntry { target, .. } = op {
            result["effective_raw_bytes"] = json!(document.ini_value(&target.section, &target.key));
            result["effective_source"] = json!("document_logical_reader");
            result["native_effective_ambiguous"] =
                json!(ini_native_ambiguous(document, &target.section, &target.key));
            result["effective_target"] = json!(
                ini_effective_target(document, &target.section, &target.key).map(|physical| {
                    ini_target(
                        ini_source.as_ref().unwrap(),
                        &target.section,
                        &target.key,
                        &physical,
                    )
                })
            );
            result["diagnostics"] = ini_diagnostics.clone().unwrap();
            result["validation_scope"] = json!("field_constraints_and_lighting_crates");
        }
    }
    Ok(results)
}
fn existing(document: &MapDocument, kind: Kind, id: &str) -> Result<()> {
    ensure!(
        mission::ids(document, kind)
            .iter()
            .any(|old| mission::same_id(kind, old, id)),
        "Mission definition does not exist: {id}"
    );
    Ok(())
}
fn list_value(list: TriggerList) -> (&'static str, bool) {
    match list {
        TriggerList::Events => ("Events", true),
        TriggerList::Actions => ("Actions", false),
    }
}
fn edit_rows(
    document: &mut MapDocument,
    trigger: &str,
    list: TriggerList,
    edit: impl FnOnce(&MapDocument, &mut Vec<Vec<String>>, bool) -> Result<()>,
) -> Result<()> {
    existing(document, Kind::Trigger, trigger)?;
    let (section, event) = list_value(list);
    let mut rows = mission::decode_list(&document.ini_text(section, trigger), event)?;
    edit(document, &mut rows, event)?;
    ensure!(rows.len() <= 40, "Trigger supports at most 40 rows");
    mission::write_fields(
        document,
        Kind::Trigger,
        trigger,
        &[(section.into(), mission::encode_list(&rows).into_bytes())],
    )
}
fn instruction_kind(kind: InstructionKind) -> Kind {
    match kind {
        InstructionKind::TaskForce => Kind::TaskForce,
        InstructionKind::Script => Kind::Script,
    }
}
// Only changed numeric slots are written. Opaque extension fields keep their exact bytes.
fn instruction_rows(
    document: &mut MapDocument,
    kind: InstructionKind,
    id: &str,
    edit: InstructionEdit,
) -> Result<()> {
    let category = instruction_kind(kind);
    existing(document, category, id)?;
    let raw = mission::fields(document, category, id);
    let mut fields: BTreeMap<_, _> = raw
        .iter()
        .map(|(k, v)| (k.clone(), String::from_utf8_lossy(v).into_owned()))
        .collect();
    use mission::schema::scripts::{self, Edit};
    let edit = match edit {
        InstructionEdit::Insert { index } => Edit::Insert(index.into()),
        InstructionEdit::Copy { index } => Edit::Copy(index.into()),
        InstructionEdit::Delete { index } => Edit::Remove(index.into()),
        InstructionEdit::Move { from, to } => Edit::Move(from.into(), to.into()),
    };
    scripts::edit(&mut fields, matches!(kind, InstructionKind::Script), edit)?;
    let keys: BTreeSet<_> = raw
        .iter()
        .map(|(k, _)| k)
        .chain(fields.keys())
        .filter(|k| k.parse::<usize>().is_ok())
        .collect();
    let changes = keys
        .into_iter()
        .filter_map(|key| {
            let old = raw
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_slice());
            let new = fields.get(key).map(|v| v.as_bytes());
            (old != new).then(|| (key.clone(), new.unwrap_or_default().to_vec()))
        })
        .collect::<Vec<_>>();
    mission::write_fields(document, category, id, &changes)
}
pub(super) fn mission(
    document: &mut MapDocument,
    scene: &MapScene,
    operations: &[MissionOperation],
) -> Result<Vec<Json>> {
    let old_errors: BTreeSet<_> = diagnostics(document, scene)
        .into_iter()
        .filter(|d| d["severity"] == "Error")
        .map(|d| d.to_string())
        .collect();
    let mut results = Vec::new();
    for op in operations {
        let output = match op {
            MissionOperation::InlineCreate { slot, definition } => {
                mission_reuse::inline(document, scene, slot, definition)?
            }
            MissionOperation::TriggerColor { triggers, color } => {
                let color = color.as_ref().map(|c| {
                    mission::markers::MarkerColor::from_name(enum_name(c).as_bytes())
                        .expect("typed marker name")
                });
                json!({"changed":mission::markers::set_colors(document,triggers,color)?})
            }
            MissionOperation::PackageImportTemplate { .. } => {
                bail!("Template reference requires the application library resolver")
            }
            MissionOperation::PackageImport {
                package_base64,
                remaps,
            } => mission_reuse::import(document, scene, package_base64, remaps)?,
            MissionOperation::BaseAppend {
                house,
                building,
                cell,
            } => {
                ensure!(
                    scene
                        .catalog
                        .object_types
                        .get("Structures")
                        .is_some_and(|types| types.contains(building)),
                    "Unknown building type; query object_types"
                );
                json!({"index":ra2_map_document::base_nodes::append(document,house,building,*cell)?})
            }
            MissionOperation::BaseMove { house, index, cell } => {
                ra2_map_document::base_nodes::move_node(
                    document,
                    house,
                    usize::from(*index),
                    *cell,
                )?;
                json!({"index":index})
            }
            MissionOperation::BaseDelete { house, index } => {
                ra2_map_document::base_nodes::remove(document, house, usize::from(*index))?;
                json!({"deleted":index})
            }
            MissionOperation::BaseReorder { house, from, to } => {
                ra2_map_document::base_nodes::reorder(
                    document,
                    house,
                    usize::from(*from),
                    usize::from(*to),
                )?;
                json!({"index":to})
            }
            MissionOperation::BaseRebuild {
                house,
                index,
                enabled,
            } => {
                ra2_map_document::base_nodes::set_rebuild(
                    document,
                    house,
                    usize::from(*index),
                    *enabled,
                )?;
                json!({"index":index,"rebuild":enabled})
            }
            MissionOperation::BaseImport { house } => {
                json!({"imported":ra2_map_document::base_nodes::import_structures(document,house)?})
            }
            MissionOperation::InstructionRows { kind, id, edit } => {
                instruction_rows(document, *kind, id, *edit)?;
                json!({"id":id})
            }
            MissionOperation::InstructionSet {
                kind,
                id,
                index,
                instruction,
            } => {
                let category = instruction_kind(*kind);
                existing(document, category, id)?;
                let key = index.to_string();
                ensure!(
                    mission::fields(document, category, id)
                        .iter()
                        .any(|(k, _)| k == &key),
                    "Instruction does not exist; insert a row first"
                );
                let value = match (kind, instruction) {
                    (InstructionKind::TaskForce, Instruction::Force { count, type_id }) => {
                        ensure!(
                            *index < 6 && *count > 0 && *count <= 1000,
                            "Invalid task force row or count"
                        );
                        ensure!(
                            scene.mission_definitions.object_types.contains(type_id),
                            "Unknown task force type; query object_types"
                        );
                        format!("{count},{type_id}")
                    }
                    (InstructionKind::Script, Instruction::Script { opcode, parameter }) => {
                        let schema = mission::schema::scripts::opcode(*opcode)
                            .context("Unknown script opcode; query script_opcodes")?;
                        for p in schema.parameters {
                            if let Some(error) = mission::schema::parameter_error(
                                document,
                                p.kind,
                                &parameter.to_string(),
                            ) {
                                bail!("{error}");
                            }
                        }
                        if *opcode == 6 {
                            ensure!(
                                *parameter > 0
                                    && mission::fields(document, category, id)
                                        .iter()
                                        .any(|(k, _)| k == &(*parameter - 1).to_string()),
                                "Script jump target does not exist"
                            );
                        }
                        format!("{opcode},{parameter}")
                    }
                    _ => bail!("Instruction kind does not match its list"),
                };
                mission::write_fields(document, category, id, &[(key, value.into_bytes())])?;
                json!({"id":id,"index":index})
            }
            MissionOperation::Create {
                kind,
                id,
                owner,
                cell,
            } => {
                mission::create(document, mission_kind(*kind), id, owner, *cell)?;
                json!({"id":id})
            }
            MissionOperation::Patch { kind, id, fields } => {
                let kind = mission_kind(*kind);
                existing(document, kind, id)?;
                let mut keys = BTreeSet::new();
                for field in fields {
                    ensure!(keys.insert(&field.key), "Repeated mission field");
                    ensure!(
                        kind.section_definition()
                            || mission::fields(document, kind, id)
                                .iter()
                                .any(|(key, _)| key == &field.key),
                        "Field does not belong to this mission definition"
                    );
                    if kind == Kind::Basic && field.key == "Name" {
                        ra2_map_document::new_map::validate_title(
                            field.value.value().unwrap_or(""),
                        )?;
                    }
                    if kind == Kind::Basic && field.key == "Author" {
                        ra2_map_document::new_map::validate_author(
                            field.value.value().unwrap_or(""),
                        )?;
                    }
                }
                mission::write_fields(
                    document,
                    kind,
                    id,
                    &fields
                        .iter()
                        .map(|f| {
                            (
                                f.key.clone(),
                                f.value.value().unwrap_or("").as_bytes().to_vec(),
                            )
                        })
                        .collect::<Vec<_>>(),
                )?;
                json!({"id":id})
            }
            MissionOperation::Delete { kind, id, .. } => {
                mission::delete(document, mission_kind(*kind), id)?;
                json!({"deleted":id})
            }
            MissionOperation::Rename { kind, id, new_id } => {
                mission::graph::rename(document, mission_kind(*kind), id, new_id)?;
                json!({"id":new_id})
            }
            MissionOperation::Copy {
                kind,
                id,
                new_id,
                dependencies,
            } => {
                let copies =
                    mission::graph::copy(document, mission_kind(*kind), id, new_id, *dependencies)?;
                json!({"copies":copies.into_iter().map(|(kind,old,new)|json!({"category":kind_name(kind),"source":old,"id":new})).collect::<Vec<_>>()})
            }
            MissionOperation::TriggerTemplate { template } => {
                use mission::authoring::Template as T;
                let template = match template {
                    TriggerTemplate::Empty => T::Empty,
                    TriggerTemplate::TimedVictory => T::TimedVictory,
                    TriggerTemplate::Reinforcement => T::Reinforcement,
                    TriggerTemplate::EnterCell => T::EnterCell,
                    TriggerTemplate::Destroyed => T::Destroyed,
                    TriggerTemplate::LocalVariable => T::LocalVariable,
                };
                json!({"id":mission::authoring::create(document,template)?})
            }
            MissionOperation::TriggerBatch {
                triggers,
                owner,
                enabled,
                difficulties,
                group,
            } => {
                mission::authoring::batch_edit(
                    document,
                    triggers,
                    &mission::authoring::BatchEdit {
                        owner: owner.clone(),
                        enabled: *enabled,
                        difficulties: *difficulties,
                        group: group.clone(),
                    },
                )?;
                json!({"triggers":triggers})
            }
            MissionOperation::TriggerDuplicate {
                id,
                dependencies,
                difficulty,
            } => {
                let id = if let Some(difficulty) = difficulty {
                    mission::authoring::duplicate_variant(
                        document,
                        id,
                        match difficulty {
                            Difficulty::Easy => 0,
                            Difficulty::Normal => 1,
                            Difficulty::Hard => 2,
                        },
                        *dependencies,
                    )?
                } else {
                    mission::authoring::duplicate_with_dependencies(document, id, *dependencies)?
                };
                json!({"id":id})
            }
            MissionOperation::TriggerDelete { id } => {
                mission::authoring::delete(document, id)?;
                json!({"deleted":id})
            }
            MissionOperation::Bind {
                tag,
                cell,
                object_ref,
                replace,
            } => {
                mission::authoring::bind(document, tag, *cell, *object_ref, *replace)?;
                json!({"tag":tag,"cell":cell})
            }
            MissionOperation::RowInsert {
                trigger,
                list,
                index,
                opcode,
            } => {
                edit_rows(document, trigger, *list, |_, rows, event| {
                    let index = usize::from(*index);
                    ensure!(index <= rows.len(), "Row index exceeds list length");
                    rows.insert(
                        index,
                        mission::schema::row(event, *opcode)
                            .context("Unknown opcode; query mission_opcodes")?,
                    );
                    Ok(())
                })?;
                json!({"trigger":trigger,"row":index})
            }
            MissionOperation::RowDelete {
                trigger,
                list,
                index,
            } => {
                edit_rows(document, trigger, *list, |_, rows, _| {
                    let index = usize::from(*index);
                    ensure!(index < rows.len(), "Row no longer exists");
                    rows.remove(index);
                    Ok(())
                })?;
                json!({"trigger":trigger})
            }
            MissionOperation::RowMove {
                trigger,
                list,
                from,
                to,
            } => {
                edit_rows(document, trigger, *list, |_, rows, _| {
                    let (from, to) = (usize::from(*from), usize::from(*to));
                    ensure!(from < rows.len() && to < rows.len(), "Row no longer exists");
                    let row = rows.remove(from);
                    rows.insert(to, row);
                    Ok(())
                })?;
                json!({"trigger":trigger})
            }
            MissionOperation::RowParameter {
                trigger,
                list,
                row,
                index,
                value,
            } => {
                edit_rows(document, trigger, *list, |doc, rows, event| {
                    let row = rows
                        .get_mut(usize::from(*row))
                        .context("Row no longer exists")?;
                    let opcode = mission::schema::opcode(event, row[0].parse()?)
                        .context("Unknown opcode remains opaque; use a supported row")?;
                    let parameter = opcode
                        .parameters
                        .iter()
                        .find(|p| p.index == usize::from(*index))
                        .context("Index is not an editable opcode parameter")?;
                    if let Some(error) =
                        mission::schema::parameter_error(doc, parameter.kind, value)
                    {
                        bail!("{error}");
                    }
                    ensure!(
                        !value.contains([',', ';', '\n', '\r']),
                        "Parameter contains a CSV delimiter or newline"
                    );
                    row[usize::from(*index)] = value.clone();
                    Ok(())
                })?;
                json!({"trigger":trigger})
            }
            MissionOperation::Reinforcement {
                name,
                owner,
                seconds,
                team,
                waypoint,
                members,
                script,
            } => {
                for member in members {
                    ensure!(
                        scene
                            .mission_definitions
                            .object_types
                            .contains(&member.type_id),
                        "Unknown reinforcement type {}; query real assets first",
                        member.type_id
                    );
                }
                json!({"id":mission::authoring::create_reinforcement(document,&mission::authoring::ReinforcementSpec {name:name.clone(),owner:owner.clone(),seconds:*seconds,team:team.clone(),waypoint:*waypoint,members:members.iter().map(|m|(m.count,m.type_id.clone())).collect(),script:script.clone()})?})
            }
        };
        // A package can be 4 MiB. Receipts carry its result, never another copy of its payload.
        let operation = if let MissionOperation::PackageImport {
            package_base64,
            remaps,
        } = op
        {
            json!({"op":"package_import","base64_length":package_base64.len(),"remap_count":remaps.len()})
        } else {
            serde_json::to_value(op)?
        };
        results.push(json!({"operation":operation,"result":output}));
    }
    let errors: Vec<_> = diagnostics(document, scene)
        .into_iter()
        .filter(|d| d["severity"] == "Error" && !old_errors.contains(&d.to_string()))
        .collect();
    ensure!(
        errors.is_empty(),
        "Mission validation failed: {}",
        serde_json::to_string(&errors)?
    );
    Ok(results)
}
