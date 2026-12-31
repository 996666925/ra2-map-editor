//! Shared spatial command adapters; candidate scratch is the only mutation target.
use super::*;
use crate::editing::{
    object_commands,
    object_edit::{Draft, plan::Plan as ObjectPlan},
    region_edit::transfer,
};
use ra2_map_document::{mission, object_properties, startup_owner};
use ra2_map_mcp::{
    domains::{ProtectionPolicy, ScopePolicy},
    spatial::*,
};
use ra2_map_scene::{
    bridge_tools, cliff_authoring, cliff_tools::PlateauPlan, coastal_cliffs, height_tools,
    ice_tools, road_tools, shore_tools, terrain_catalog,
};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

mod clipboard;
mod mirrored;
mod object_brush;
mod object_scatter;
mod object_symmetry;
mod resource_scatter;
#[cfg(test)]
mod terrain_cuts_tests;
#[cfg(test)]
mod tunnel_completion_tests;
pub(super) use clipboard::freeze_clipboard;

fn identity(value: &str, aliases: &BTreeMap<String, u64>) -> Result<u64> {
    if let Some(alias) = value.strip_prefix('@') {
        aliases.get(alias).copied().context("Unknown object alias")
    } else {
        value
            .parse()
            .context("object_id must be a decimal identity or @alias")
    }
}
fn alias(aliases: &mut BTreeMap<String, u64>, name: &Option<String>, id: u64) -> Result<()> {
    if let Some(name) = name {
        ensure!(
            !name.is_empty()
                && name.len() <= 64
                && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
            "Alias must be an ASCII ID"
        );
        ensure!(!aliases.contains_key(name), "Object alias already exists");
        aliases.insert(name.clone(), id);
    }
    Ok(())
}
fn patch(
    doc: &mut MapDocument,
    scene: &MapScene,
    id: u64,
    properties: &ObjectProperties,
    overlap: bool,
    walls: bool,
) -> Result<()> {
    let record = doc.record(id).context("Object no longer exists")?.clone();
    ensure!(
        record.section != "Waypoints",
        "Use renumber_waypoint to change waypoint identity"
    );
    let techno = matches!(
        record.section.as_str(),
        "Structures" | "Units" | "Infantry" | "Aircraft"
    );
    ensure!(
        techno
            || properties.owner.is_none()
                && properties.health.is_none()
                && properties.facing.is_none()
                && properties.fields.is_empty()
                && properties.startup_owner.is_none(),
        "This category has only type properties"
    );
    ensure!(
        record.section == "Structures"
            || properties.derelict.is_none() && properties.startup_garrison.is_none(),
        "Derelict and startup garrison require a building"
    );
    let mut draft = Draft::default();
    draft.load(Some(doc), Some(&record));
    if let Some(value) = &properties.type_id {
        draft.type_id = value.clone();
    }
    if let Some(value) = &properties.owner {
        draft.owner = value.clone();
    }
    if let Some(value) = properties.health {
        ensure!(value <= 256, "Health must be 0..256");
        draft.health = value;
    }
    if let Some(value) = properties.facing {
        draft.facing = value;
    }
    if let Some(value) = properties.derelict {
        draft.derelict = value;
    }
    if let Some(value) = &properties.startup_owner {
        draft.startup_owner = match value {
            StartupOwner::Clear => None,
            StartupOwner::Set { slot } => Some(*slot),
        };
    }
    if let Some(value) = &properties.startup_garrison {
        draft.startup_garrison = value.value().map(str::to_owned);
    }
    let fields = object_properties::fields(&record.section);
    let mut seen = BTreeSet::new();
    for field in &properties.fields {
        let index = usize::from(field.index);
        ensure!(seen.insert(index), "Duplicate property index");
        ensure!(
            fields.iter().any(|f| f.index == index),
            "Field index is not writable for this category; query object_properties"
        );
        draft.extra.insert(index, field.value.clone());
    }
    ObjectPlan::prepare(doc, scene, &record, id, &draft, overlap, walls)?.apply(doc, scene)
}
fn no_references(doc: &MapDocument, record: &Record) -> Result<()> {
    if record.section == "Waypoints" {
        let index = record.key.parse::<u32>()?;
        let token = mission::schema::waypoint_token(index)?;
        for kind in [mission::Kind::Team, mission::Kind::Script] {
            for id in mission::ids(doc, kind) {
                for (key, value) in mission::fields(doc, kind, &id) {
                    let value = String::from_utf8_lossy(&value);
                    if kind == mission::Kind::Team
                        && matches!(key.as_str(), "Waypoint" | "TransportWaypoint")
                    {
                        ensure!(
                            !value.eq_ignore_ascii_case(&token) && value != index.to_string(),
                            "Waypoint is referenced by {id}.{key}; reference_policy=retain is explicit UI semantics"
                        );
                    }
                    if kind == mission::Kind::Script && key.parse::<usize>().is_ok() {
                        // Script parameters are not uniformly typed as references. Conservatively reject ambiguity.
                        ensure!(
                            value.split(',').nth(1) != Some(index.to_string().as_str()),
                            "Script {id} may reference this waypoint; inspect it before choosing reference_policy=retain"
                        );
                    }
                }
            }
        }
        for id in mission::ids(doc, mission::Kind::Trigger) {
            for section in ["Events", "Actions"] {
                let value = doc.ini_text(section, &id);
                ensure!(
                    !value
                        .split(',')
                        .skip(1)
                        .any(|v| v == token || v == index.to_string()),
                    "Trigger {id} may reference this waypoint; inspect it before choosing reference_policy=retain"
                );
            }
        }
    }
    if record.section == "Units" {
        ensure!(
            !doc.record_iter()
                .any(|(_, r)| r.section == "Units" && r.fields().get(11) == Some(&record.key)),
            "Other units follow this unit; choose reference_policy=retain explicitly or update them first"
        );
    }
    Ok(())
}
pub(super) fn objects(
    doc: &mut MapDocument,
    scene: &MapScene,
    ops: &[ObjectOperation],
    scope: &BTreeSet<Cell>,
    previous: &[Json],
) -> Result<Vec<Json>> {
    let mut aliases: BTreeMap<String, u64> = previous
        .iter()
        .filter_map(|r| {
            Some((
                r["alias"].as_str()?.to_owned(),
                r["object_id"].as_str()?.parse().ok()?,
            ))
        })
        .collect();
    let mut results = Vec::new();
    for (index, op) in ops.iter().enumerate() {
        (|| -> Result<()> {
        let mut result = json!({"operation":op,"status":"prepared"});
        match op {
            ObjectOperation::Brush {
                section,
                type_id,
                path,
                owner,
                properties,
                allow_overlap,
                auto_walls,
                symmetry,
            } => {
                let mirror_cell = |at| match symmetry {
                    Some(configuration) => {
                        object_symmetry::reflected_cell(scene, at, *configuration)
                    }
                    None => Ok(at),
                };
                let mirror_orientation = |record: &Record| match symmetry {
                    Some(configuration) => {
                        object_symmetry::reflected_facing(record, record, *configuration)
                    }
                    None => Ok(record.clone()),
                };
                let mirror = symmetry.map(|_| &mirror_cell as &dyn Fn(Cell) -> Result<Cell>);
                let mirror_record =
                    symmetry.map(|_| &mirror_orientation as &dyn Fn(&Record) -> Result<Record>);
                let report = object_brush::prepare_mirrored(
                    doc,
                    scene,
                    scope,
                    *section,
                    type_id,
                    path,
                    owner,
                    properties,
                    *allow_overlap,
                    *auto_walls,
                    mirror,
                    mirror_record,
                )?;
                ensure!(
                    symmetry.is_none() || report["skipped"].as_u64() == Some(0),
                    "Symmetric brush contains blocked placements: {}",
                    report["skips"]
                );
                result
                    .as_object_mut()
                    .unwrap()
                    .extend(report.as_object().unwrap().clone());
            }
            ObjectOperation::Scatter {
                section,
                types,
                count,
                seed,
                spacing,
                owner,
                properties,
                avoid,
                auto_walls,
            } => {
                let placed = object_scatter::prepare(
                    doc,
                    scene,
                    scope,
                    *section,
                    types,
                    *count,
                    *seed,
                    *spacing,
                    owner,
                    properties,
                    avoid,
                    *auto_walls,
                )?;
                result["object_ids"] = json!(
                    placed
                        .iter()
                        .map(|(id, _, _)| id.to_string())
                        .collect::<Vec<_>>()
                );
                result["placements"] = json!(
                    placed
                        .iter()
                        .map(|(_, cell, type_id)| json!({"cell":cell,"type_id":type_id}))
                        .collect::<Vec<_>>()
                );
                result["placed"] = json!(placed.len());
            }
            ObjectOperation::Place {
                section,
                type_id,
                cell,
                owner,
                alias: name,
                properties,
                allow_overlap,
                auto_walls,
                symmetry,
                mirror_alias,
            } => {
                ensure!(
                    symmetry.is_some() || mirror_alias.is_none(),
                    "mirror_alias requires symmetry"
                );
                let section = section.name();
                if !scene
                        .catalog
                        .object_types
                        .get(section)
                        .is_some_and(|types| types.contains(type_id)) {
                    return Err(diagnostics::InvalidType(type_id.clone()).into());
                }
                doc.check_cell(*cell)?;
                let occupancy = placement::Occupancy::new(doc, scene, &BTreeSet::new());
                ensure!(
                    section != "Terrain" || !occupancy.has_tree(*cell),
                    "A terrain object already occupies this cell"
                );
                let mut ids = vec![doc.add_record(section, *cell, owner, type_id)?];
                patch(doc, scene, ids[0], properties, *allow_overlap, false)?;
                if let Some(configuration) = symmetry {
                    let target = object_symmetry::reflected_cell(scene, *cell, *configuration)?;
                    if target != *cell {
                        let source = doc.record(ids[0]).unwrap().clone();
                        let id = doc.add_record(section, target, owner, type_id)?;
                        patch(doc, scene, id, properties, *allow_overlap, false)?;
                        let record = doc.record(id).unwrap().clone();
                        let mirrored =
                            object_symmetry::reflected_facing(&record, &source, *configuration)?;
                        doc.set(Target::Record(id), Some(Value::Record(mirrored)))?;
                        ids.push(id);
                    }
                }
                let records = ids
                    .iter()
                    .map(|id| doc.record(*id).unwrap().clone())
                    .collect::<Vec<_>>();
                ensure!(
                    ids.len() > 1 || mirror_alias.is_none(),
                    "mirror_alias was supplied but no mirrored object was created"
                );
                placement::validate(
                    doc,
                    scene,
                    &records,
                    &ids.iter().copied().collect(),
                    *allow_overlap,
                    &BTreeMap::new(),
                )?;
                if *auto_walls {
                    let cells: BTreeSet<Cell> = records
                        .iter()
                        .filter(|record| record.section == "Structures")
                        .map(|record| placement::footprint(scene, record))
                        .collect::<Result<Vec<_>>>()?
                        .into_iter()
                        .flatten()
                        .collect();
                    if !cells.is_empty() {
                        terrain_tools::connect_walls(doc, scene, &cells)?;
                    }
                }
                alias(&mut aliases, name, ids[0])?;
                if let Some(&mirror_id) = ids.get(1) {
                    alias(&mut aliases, mirror_alias, mirror_id)?;
                }
                result["object_id"] = json!(ids[0].to_string());
                result["object_ids"] = json!(ids.iter().map(u64::to_string).collect::<Vec<_>>());
                result["mirror_object_id"] = ids
                    .get(1)
                    .map(u64::to_string)
                    .map_or(Json::Null, Json::String);
                result["alias"] = json!(name);
            }
            ObjectOperation::Patch {
                object_id,
                properties,
                allow_overlap,
                auto_walls,
            } => {
                let id = identity(object_id, &aliases)?;
                patch(doc, scene, id, properties, *allow_overlap, *auto_walls)?;
                result["object_id"] = json!(id.to_string());
            }
            ObjectOperation::Move {
                objects,
                delta,
                allow_overlap,
                auto_walls,
                symmetry,
                counterpart_mapping,
            } => {
                object_symmetry::validate_mapping(counterpart_mapping, &aliases)?;
                ensure!(
                    symmetry.is_some() || counterpart_mapping.is_empty(),
                    "counterpart_mapping requires symmetry"
                );
                let selected = objects
                    .iter()
                    .map(|id| identity(id, &aliases))
                    .collect::<Result<BTreeSet<_>>>()?;
                ensure!(
                    selected.len() == objects.len(),
                    "Duplicate object identities"
                );
                let mut proposed = BTreeMap::new();
                for &id in &selected {
                    let record = doc.record(id).context("Object no longer exists")?;
                    let at = record.cell().context("Object coordinate is invalid")?;
                    let at = [
                        at[0]
                            .checked_add_signed(delta[0])
                            .context("Movement exceeds coordinates")?,
                        at[1]
                            .checked_add_signed(delta[1])
                            .context("Movement exceeds coordinates")?,
                    ];
                    proposed.insert(id, record.moved(at)?);
                }
                if let Some(configuration) = symmetry {
                    for &id in &selected {
                        let moved = proposed.get(&id).unwrap();
                        let at = moved.cell().context("Object coordinate is invalid")?;
                        if let Some(pair_id) = object_symmetry::find_counterpart(
                            doc,
                            scene,
                            id,
                            *configuration,
                            counterpart_mapping,
                            &aliases,
                        )? {
                            let current_pair = doc.record(pair_id).unwrap();
                            let pair_at =
                                object_symmetry::reflected_cell(scene, at, *configuration)?;
                            let moved_pair = object_symmetry::reflected_facing(
                                &current_pair.moved(pair_at)?,
                                moved,
                                *configuration,
                            )?;
                            if let Some(prior) = proposed.get(&pair_id) {
                                ensure!(
                                    prior == &moved_pair,
                                    "Selected counterpart identities imply conflicting mirrored moves"
                                );
                            } else {
                                proposed.insert(pair_id, moved_pair);
                            }
                        } else if object_symmetry::reflected_cell(scene, at, *configuration)? != at
                        {
                            bail!(
                                "Object {id} has no counterpart; add one at the reflected origin or move it without symmetry"
                            );
                        }
                    }
                }
                let proposed: Vec<_> = proposed.into_iter().collect();
                object_commands::move_records(doc, scene, &proposed, *allow_overlap, *auto_walls)?;
                result["object_ids"] = json!(
                    proposed
                        .iter()
                        .map(|(id, _)| id.to_string())
                        .collect::<Vec<_>>()
                );
            }
            ObjectOperation::Copy {
                object_id,
                cell,
                alias: name,
                allow_overlap,
                auto_walls,
                symmetry,
                mirror_alias,
            } => {
                ensure!(
                    symmetry.is_some() || mirror_alias.is_none(),
                    "mirror_alias requires symmetry"
                );
                let old = identity(object_id, &aliases)?;
                let record = doc
                    .record(old)
                    .context("Object no longer exists")?
                    .moved(*cell)?;
                let mut records = vec![record];
                if let Some(configuration) = symmetry {
                    let target = object_symmetry::reflected_cell(scene, *cell, *configuration)?;
                    if target != *cell {
                        records.push(object_symmetry::reflected_record(
                            &records[0],
                            target,
                            *configuration,
                        )?);
                    }
                }
                let mut ids = Vec::new();
                doc.atomic(|doc| {
                    for record in &records {
                        ids.push(object_commands::copy_record(
                            doc,
                            scene,
                            record.clone(),
                            *allow_overlap,
                            *auto_walls,
                        )?);
                    }
                    Ok(())
                })?;
                ensure!(
                    ids.len() > 1 || mirror_alias.is_none(),
                    "mirror_alias was supplied but no mirrored object was created"
                );
                let id = ids[0];
                alias(&mut aliases, name, id)?;
                if let Some(&mirror_id) = ids.get(1) {
                    alias(&mut aliases, mirror_alias, mirror_id)?;
                }
                result["object_id"] = json!(id.to_string());
                result["object_ids"] = json!(ids.iter().map(u64::to_string).collect::<Vec<_>>());
                result["mirror_object_id"] = ids
                    .get(1)
                    .map(u64::to_string)
                    .map_or(Json::Null, Json::String);
                result["alias"] = json!(name);
            }
            ObjectOperation::Delete {
                objects,
                reference_policy,
                auto_walls,
                symmetry,
                counterpart_mapping,
            } => {
                object_symmetry::validate_mapping(counterpart_mapping, &aliases)?;
                ensure!(
                    symmetry.is_some() || counterpart_mapping.is_empty(),
                    "counterpart_mapping requires symmetry"
                );
                let ids = objects
                    .iter()
                    .map(|id| identity(id, &aliases))
                    .collect::<Result<BTreeSet<_>>>()?;
                ensure!(ids.len() == objects.len(), "Duplicate object identities");
                let mut ids = ids;
                if let Some(configuration) = symmetry {
                    for id in ids.clone() {
                        if let Some(pair_id) = object_symmetry::find_counterpart(
                            doc,
                            scene,
                            id,
                            *configuration,
                            counterpart_mapping,
                            &aliases,
                        )? {
                            ids.insert(pair_id);
                        } else {
                            let record = doc.record(id).context("Object no longer exists")?;
                            let at = record.cell().context("Object has no spatial cell")?;
                            ensure!(
                                object_symmetry::reflected_cell(scene, at, *configuration)? == at,
                                "Object {id} has no counterpart to delete symmetrically"
                            );
                        }
                    }
                }
                if matches!(reference_policy, ObjectReferencePolicy::Reject) {
                    for id in &ids {
                        no_references(doc, doc.record(*id).context("Object no longer exists")?)?;
                    }
                }
                object_commands::delete_records(doc, scene, &ids, *auto_walls)?;
                result["object_ids"] = json!(ids.iter().map(u64::to_string).collect::<Vec<_>>());
            }
            ObjectOperation::Waypoint {
                index,
                cell,
                symmetry,
                mirror_index,
            } => {
                doc.check_cell(*cell)?;
                if let Some(configuration) = symmetry {
                    let target = object_symmetry::reflected_cell(scene, *cell, *configuration)?;
                    ensure!(
                        (target == *cell) == mirror_index.is_none_or(|other| other == *index),
                        "On-axis waypoint uses one index; off-axis symmetry requires a distinct mirror_index"
                    );
                    doc.atomic(|doc| {
                        doc.waypoint(*index, *cell)?;
                        if target != *cell {
                            doc.waypoint(
                                mirror_index
                                    .context("Explicit waypoint symmetry requires mirror_index")?,
                                target,
                            )?;
                        }
                        Ok(())
                    })?;
                } else {
                    ensure!(mirror_index.is_none(), "mirror_index requires symmetry");
                    doc.waypoint(*index, *cell)?;
                }
            }
            ObjectOperation::RenumberWaypoint {
                object_id,
                index,
                reference_policy,
            } => {
                let id = identity(object_id, &aliases)?;
                if matches!(reference_policy, ObjectReferencePolicy::Reject) {
                    no_references(doc, doc.record(id).context("Waypoint no longer exists")?)?;
                }
                doc.renumber_waypoint(id, *index)?;
            }
        }
        results.push(result);
        Ok(())
        })().map_err(|error| diagnostics::OperationFailure::wrap(index, op, error))?;
    }
    Ok(results)
}

fn apply(doc: &mut MapDocument, plan: PlateauPlan) -> Result<()> {
    plan.apply(doc)?;
    Ok(())
}
fn remove_overlays(
    doc: &mut MapDocument,
    scene: &MapScene,
    cells: &BTreeSet<Cell>,
    walls: bool,
) -> Result<()> {
    let mut touched = cells.clone();
    for &cell in cells {
        if let Some(plan) = bridge_tools::erase_head(doc, scene, cell)? {
            touched.extend(plan.apply(doc)?);
        }
        doc.set(
            Target::Overlay(cell),
            Some(Value::Overlay(NO_OVERLAY_ID, 0)),
        )?;
    }
    if walls {
        terrain_tools::connect_walls(doc, scene, &touched)?;
    }
    Ok(())
}
pub(super) fn terrain_with_path(
    doc: &mut MapDocument,
    scene: &MapScene,
    ops: &[TerrainOperation],
    cells: &BTreeSet<Cell>,
    protection: ProtectionPolicy,
    path: Option<&crate::editing::PreparedTerrainPath>,
) -> Result<Vec<Json>> {
    ensure!(
        !cells.is_empty(),
        "Capture an explicit spatial scope before terrain editing"
    );
    let mut results = Vec::new();
    for (index, op) in ops.iter().enumerate() {
        (|| -> Result<()> {
        if mirrored::apply_explicit(doc, scene, op, cells)? {
            results.push(json!({"operation":op,"status":"prepared"}));
            return Ok(());
        }
        match op {
            TerrainOperation::PathDraft { .. } => {
                let prepared = path.context("Terrain path requires an exact captured GUI draft")?;
                results.push(json!({"operation":op,"result":prepared.apply(doc)?}));
                return Ok(());
            }
            TerrainOperation::Resources {
                resource,
                quantity,
                seed,
                distribution,
                avoid,
                replace,
            } => {
                let plan = resource_scatter::prepare(
                    doc,
                    scene,
                    cells,
                    *resource,
                    *quantity,
                    *seed,
                    *distribution,
                    avoid,
                    *replace,
                    protection,
                )?;
                let result = plan.apply(doc)?;
                results.push(json!({"operation":op,"result":result}));
                return Ok(());
            }
            TerrainOperation::Tunnel {
                source_draft_id: _,
                path,
                replace_key,
                exit_facing,
                auto_art,
                art_family,
            } => {
                let output = crate::editing::tunnel_edit::author(
                    doc,
                    scene,
                    path.clone(),
                    replace_key.as_deref(),
                    *exit_facing,
                    *auto_art,
                    *art_family,
                )?;
                results.push(json!({"operation":op,"result":output}));
                return Ok(());
            }
            TerrainOperation::TunnelFacing {
                key,
                exit_facing,
                auto_art,
                art_family,
            } => crate::editing::tunnel_edit::facing(
                doc,
                scene,
                key,
                *exit_facing,
                *auto_art,
                *art_family,
            )?,
            TerrainOperation::TunnelDelete { key, reciprocal } => {
                crate::editing::tunnel_edit::delete(doc, scene, key, *reciprocal)?
            }
            TerrainOperation::Ground {
                material, material_ref, auto_lat, ..
            } => {
                let brush = terrain_catalog::ground_brush(scene, *material, material_ref.as_deref())?;
                fill_tools::plan(doc, scene, brush, cells.clone(), *auto_lat)?.apply(doc)?;
            }
            TerrainOperation::GroundFill {
                seed,
                material,
                material_ref,
                auto_lat,
                ..
            } => {
                ensure!(
                    cells.contains(seed),
                    "Ground fill seed must be inside the frozen scope"
                );
                let brush = terrain_catalog::ground_brush(scene, *material, material_ref.as_deref())?;
                let connected = fill_tools::connected(doc, scene, *seed)?;
                fill_tools::plan(doc, scene, brush, connected, *auto_lat)?.apply(doc)?;
            }
            TerrainOperation::Stamp {
                tile_id,
                template_ref,
                variant,
                subtile,
                cell,
                whole_template,
                base_level,
                auto_lat,
                ..
            } => {
                let brush = terrain_catalog::stamp_brush(scene, *tile_id, *variant, *subtile, template_ref.as_deref())?;
                let touched = terrain_tools::stamp_at_height(
                    doc,
                    scene,
                    brush,
                    *cell,
                    *whole_template,
                    *base_level,
                )?;
                if *auto_lat {
                    terrain_tools::recalculate(doc, scene, &touched.into_iter().collect())?;
                }
            }
            TerrainOperation::Height {
                mode,
                change,
                smooth,
                auto_lat,
                origin,
                connected,
                steep,
                vertices,
                force,
                ..
            } => {
                ensure!(
                    origin.is_none_or(|at| cells.contains(&at)),
                    "Height origin must be inside the frozen scope"
                );
                let change = match change {
                    HeightChange::Step { steps } => terrain_tools::HeightChange::Step(*steps),
                    HeightChange::To { level } => terrain_tools::HeightChange::To(*level),
                };
                if matches!(mode, HeightMode::Set) {
                    let terrain_tools::HeightChange::To(level) = change else {
                        bail!("Set height requires change.op=to");
                    };
                    let plan = ra2_map_scene::flatten_tools::plan_with_options(
                        doc,
                        scene,
                        cells,
                        level,
                        *smooth,
                        ra2_map_scene::flatten_tools::Options {
                            steep: *steep,
                            vertices: *vertices,
                            force: *force,
                            paved_roads: true,
                        },
                    )?;
                    let touched = plan.apply(doc)?.into_iter().collect();
                    if *auto_lat {
                        terrain_tools::recalculate(doc, scene, &touched)?;
                    }
                } else {
                    use crate::editing::height_edit::{HeightEdit, Settings};
                    let mode = if matches!(mode, HeightMode::Raise) {
                        terrain_tools::TerrainMode::Raise
                    } else {
                        terrain_tools::TerrainMode::Lower
                    };
                    let plan = HeightEdit::default()
                        .plan(
                            doc,
                            scene,
                            cells,
                            Settings {
                                mode,
                                change,
                                smooth: *smooth,
                                lat: *auto_lat,
                                origin: *origin,
                                connected: *connected,
                                steep: *steep,
                                vertices: *vertices,
                                force: *force,
                            },
                        )
                        .map_err(anyhow::Error::msg)?;
                    plan.apply(doc)?;
                }
            }
            TerrainOperation::HeightFill { seed, level, .. } => {
                apply(doc, height_tools::fill(doc, scene, *seed, *level)?)?
            }
            TerrainOperation::CliffHeightRepair { base, .. } => {
                apply(doc, height_tools::repair(doc, scene, cells, *base)?)?
            }
            TerrainOperation::Plateau { base, cut, .. } => apply(
                doc,
                cliff_authoring::reshape(doc, scene, cells.clone(), *base, *cut)?,
            )?,
            TerrainOperation::PlateauCutRectangle { start, end, base } => {
                doc.check_cell(*start)?;
                doc.check_cell(*end)?;
                ensure!(
                    base.is_none_or(|level| level <= 123),
                    "Cut base must be 0..123"
                );
                let selection = ra2_map_scene::cliff_tools::rectangle(*start, *end)
                    .into_iter()
                    .filter(|&at| doc.contains_cell(at))
                    .collect();
                let plan = cliff_authoring::rectangle_cut(doc, scene, *start, selection, *base)?;
                let resolved_base = plan.base;
                apply(doc, plan)?;
                results.push(
                    json!({"operation":op,"status":"prepared","resolved":{"base":resolved_base}}),
                );
                return Ok(());
            }
            TerrainOperation::CliffCutLine {
                start,
                end,
                side,
                target,
            } => {
                ensure!(
                    target.is_none_or(|level| level <= 127),
                    "Cut target must be 0..127"
                );
                let wall = cliff_authoring::CliffCut::first_wall(doc, scene, *start, *end)?;
                let selected = cliff_authoring::CliffCut::select(doc, scene, wall)?;
                let side = match side {
                    CliffCutSide::Left => cliff_authoring::CutSide::Left,
                    CliffCutSide::Right => cliff_authoring::CutSide::Right,
                };
                let target = target.map(|level| level.clamp(selected.base(), selected.base() + 3));
                apply(
                    doc,
                    selected.plan_line(doc, scene, [*start, *end], side, target)?,
                )?;
                results.push(json!({"operation":op,"status":"prepared","resolved":{"wall":wall,"base":selected.base(),"target":target.unwrap_or(selected.base())}}));
                return Ok(());
            }
            TerrainOperation::CliffPolyline {
                path,
                base,
                high_left,
                ..
            } => apply(
                doc,
                cliff_authoring::polyline(doc, scene, path, *base, *high_left)?,
            )?,
            TerrainOperation::CliffRepair => {
                apply(doc, cliff_authoring::repair(doc, scene, cells)?)?
            }
            TerrainOperation::Ramp {
                start, end, base, ..
            } => apply(doc, cliff_authoring::ramp(doc, scene, *start, *end, *base)?)?,
            TerrainOperation::GradedRamp {
                start, end, width, start_level, end_level, steep, symmetry,
            } => {
                let options = cliff_authoring::RampOptions {
                    width: *width,
                    start_level: *start_level,
                    end_level: *end_level,
                    steep: *steep,
                };
                let plan = mirrored::graded_ramp(doc, scene, [*start, *end], options, *symmetry)?;
                apply(doc, plan)?;
            }
            TerrainOperation::Bridge {
                start,
                end,
                kind,
                repair_huts,
                multilevel,
                ..
            } => {
                let kind = match kind {
                    BridgeKind::Concrete => bridge_tools::BridgeKind::HighConcrete,
                    BridgeKind::Wood => bridge_tools::BridgeKind::HighWood,
                    BridgeKind::LowConcrete => bridge_tools::BridgeKind::LowConcrete,
                    BridgeKind::LowWood => bridge_tools::BridgeKind::LowWood,
                };
                if *multilevel {
                    let (preview, transaction) = bridge_tools::plan_layers(
                        doc, scene, *start, *end, kind, *repair_huts, None,
                    )?;
                    transaction.apply(doc, &preview.plan)?;
                } else {
                    let plan = bridge_tools::plan(doc, scene, *start, *end, kind)?;
                    let huts = if *repair_huts {
                        bridge_tools::repair_hut_records(doc, scene, *start, *end, kind)?
                    } else {
                        Vec::new()
                    };
                    apply(doc, plan)?;
                    for hut in huts {
                        doc.insert_record(hut)?;
                    }
                }
            }
            TerrainOperation::BridgeErase { cell } => {
                let plan = bridge_tools::erase_head(doc, scene, *cell)?
                    .context("No bridge head at this cell")?;
                apply(doc, plan)?;
            }
            TerrainOperation::Road {
                path, style, cut, ..
            } => {
                let style = match style {
                    RoadStyle::Paved => road_tools::RoadStyle::Paved,
                    RoadStyle::Dirt => road_tools::RoadStyle::Dirt,
                };
                if *cut {
                    for segment in path.windows(2) {
                        apply(
                            doc,
                            road_tools::plan_segment(
                                doc, scene, segment[0], segment[1], style, true, true,
                            )?,
                        )?;
                    }
                } else {
                    apply(doc, road_tools::plan_polyline(doc, scene, path, style)?)?;
                }
            }
            TerrainOperation::RoadSegment {
                start,
                end,
                style,
                cut,
                axis_lock,
                ..
            } => {
                let style = match style {
                    RoadStyle::Paved => road_tools::RoadStyle::Paved,
                    RoadStyle::Dirt => road_tools::RoadStyle::Dirt,
                };
                apply(
                    doc,
                    road_tools::plan_segment(doc, scene, *start, *end, style, *cut, *axis_lock)?,
                )?;
            }
            TerrainOperation::Water { cut, .. } => apply(
                doc,
                shore_tools::plan(doc, scene, cells.clone(), Some(!cut))?,
            )?,
            TerrainOperation::WaterPolyline { path, .. } => {
                ensure!(
                    (3..=256).contains(&path.len()),
                    "Water polyline requires 3..256 points"
                );
                apply(doc, shore_tools::polyline(doc, scene, path)?)?;
            }
            TerrainOperation::WaterOutline { path, .. } => {
                ensure!(
                    (3..=4096).contains(&path.len()),
                    "Water outline requires 3..4096 points"
                );
                apply(doc, shore_tools::outline(doc, scene, path)?)?;
            }
            TerrainOperation::ShoreRepair { .. } => {
                apply(doc, shore_tools::plan(doc, scene, cells.clone(), None)?)?
            }
            TerrainOperation::CoastalCliff => {
                apply(doc, coastal_cliffs::plan(doc, scene, cells.clone())?)?
            }
            TerrainOperation::Ice {
                mark_growth,
                soften_shore,
                ..
            } => {
                ice_tools::plan(
                    doc,
                    scene,
                    cells.clone(),
                    ice_tools::Options {
                        mark_growth: *mark_growth,
                        soften_shore: *soften_shore,
                    },
                )?
                .apply(doc)?;
            }
            TerrainOperation::IceGrowth { enabled, .. } => {
                ra2_map_document::region::set_ice_growth(doc, cells, *enabled)?
            }
            TerrainOperation::Overlay {
                type_id,
                frame,
                auto_walls,
                ..
            } => {
                let id = scene
                    .catalog
                    .overlays
                    .iter()
                    .position(|id| id == type_id)
                    .and_then(|id| u16::try_from(id).ok())
                    .filter(|id| *id < NO_OVERLAY_ID)
                    .context("Unknown overlay type; query overlay_types")?;
                for &cell in cells {
                    doc.set(Target::Overlay(cell), Some(Value::Overlay(id, *frame)))?;
                }
                if *auto_walls {
                    terrain_tools::connect_walls(doc, scene, cells)?;
                }
            }
            TerrainOperation::RemoveOverlays { auto_walls, .. } => {
                remove_overlays(doc, scene, cells, *auto_walls)?
            }
            TerrainOperation::Erase {
                layers, auto_walls, ..
            } => {
                ensure!(
                    layers.overlays || layers.terrain || layers.height || layers.objects,
                    "Select at least one erase layer"
                );
                if layers.overlays {
                    remove_overlays(doc, scene, cells, *auto_walls)?;
                }
                crate::editing::erase_edit::EraseLayers {
                    overlays: layers.overlays,
                    terrain: layers.terrain,
                    height: layers.height,
                    objects: layers.objects,
                }
                .finish(doc, scene, cells, cells, *auto_walls)?;
            }
        }
        results.push(json!({"operation":op,"status":"prepared"}));
        Ok(())
        })().map_err(|error| diagnostics::OperationFailure::wrap(index, op, error))?;
    }
    Ok(results)
}
#[cfg(test)]
mod ground_fill_tests;
#[cfg(test)]
mod water_path_tests;

fn layers(value: &RegionLayers) -> ra2_map_document::region::RegionLayers {
    ra2_map_document::region::RegionLayers {
        terrain: value.terrain,
        overlays: value.overlays,
        objects: [
            value.structures,
            value.units,
            value.infantry,
            value.aircraft,
            value.trees,
            value.smudges,
        ],
        waypoints: value.waypoints,
        cell_tags: value.cell_tags,
    }
}
pub(super) fn region(
    doc: &mut MapDocument,
    scene: &MapScene,
    ops: &[RegionOperation],
    cells: &BTreeSet<Cell>,
    clipboard: Option<&ra2_map_document::region::Clipboard>,
) -> Result<Vec<Json>> {
    ensure!(
        !cells.is_empty(),
        "Capture a spatial scope before region editing"
    );
    let mut results = Vec::new();
    for op in ops {
        match op {
            RegionOperation::Paste {
                content_id,
                anchor,
                allow_overlap,
                auto_lat,
                auto_walls,
            } => {
                let clip = clipboard.context("No frozen clipboard for this paste")?;
                let pasted = transfer::paste(
                    doc,
                    scene,
                    clip,
                    *anchor,
                    false,
                    &transfer::Options {
                        auto_lat: *auto_lat,
                        auto_walls: *auto_walls,
                        allow_overlap: *allow_overlap,
                    },
                )?;
                results.push(
                    json!({"operation":op,"status":"prepared","content_id":content_id,
                    "pasted_cells":pasted.cells.len(),"touched_cells":pasted.touched.len()}),
                );
                continue;
            }
            RegionOperation::Mirror {
                axis,
                offset,
                layers: mask,
                allow_overlap,
                auto_lat,
                auto_walls,
            } => {
                let clip = ra2_map_document::region::Clipboard::capture(doc, cells, layers(mask))?;
                let plan = crate::editing::symmetry::mirror_region(scene, &clip, *axis, *offset)?;
                transfer::paste_plan(
                    doc,
                    scene,
                    &clip,
                    &plan,
                    false,
                    &transfer::Options {
                        auto_lat: *auto_lat,
                        auto_walls: *auto_walls,
                        allow_overlap: *allow_overlap,
                    },
                )?;
            }
            RegionOperation::IceGrowth { enabled } => {
                ra2_map_document::region::set_ice_growth(doc, cells, *enabled)?
            }
            RegionOperation::Copy {
                anchor,
                layers: mask,
                allow_overlap,
                auto_lat,
                auto_walls,
            }
            | RegionOperation::Move {
                anchor,
                layers: mask,
                allow_overlap,
                auto_lat,
                auto_walls,
            } => {
                let clip = ra2_map_document::region::Clipboard::capture(doc, cells, layers(mask))?;
                transfer::paste(
                    doc,
                    scene,
                    &clip,
                    *anchor,
                    matches!(op, RegionOperation::Move { .. }),
                    &transfer::Options {
                        auto_lat: *auto_lat,
                        auto_walls: *auto_walls,
                        allow_overlap: *allow_overlap,
                    },
                )?;
            }
            RegionOperation::Delete {
                layers: mask,
                auto_lat,
                auto_walls,
            } => {
                let clip = ra2_map_document::region::Clipboard::capture(doc, cells, layers(mask))?;
                transfer::cut(
                    doc,
                    scene,
                    &clip,
                    cells,
                    &transfer::Options {
                        auto_lat: *auto_lat,
                        auto_walls: *auto_walls,
                        allow_overlap: false,
                    },
                )?;
            }
        }
        results.push(json!({"operation":op,"status":"prepared"}));
    }
    Ok(results)
}

pub(super) fn guard(
    doc: &MapDocument,
    scene: &MapScene,
    changes: &[Delta],
    scope: &BTreeSet<Cell>,
    policy: ScopePolicy,
    protection: ProtectionPolicy,
) -> Result<BTreeSet<Cell>> {
    ensure!(
        !scope.is_empty(),
        "Capture an explicit spatial scope before spatial edits"
    );
    let mut touched = BTreeSet::new();
    let snapshot = doc.snapshot();
    for change in changes {
        match change.target {
            Target::Terrain(at) | Target::Overlay(at) => {
                touched.insert(at);
            }
            Target::Record(_) => {
                for value in [&change.before, &change.after] {
                    if let Some(Value::Record(r)) = value {
                        touched.extend(footprint(scene, r)?);
                    }
                }
            }
            _ => {
                if let Some((section, key)) = snapshot.ini_target(&change.target) {
                    if section == "CellTags" {
                        if let Some(at) = mission::cell_at(doc, key) {
                            touched.insert(at);
                        }
                    } else if section == "Tubes" {
                        for value in [&change.before, &change.after] {
                            if let Some(Value::Ini(bytes)) = value {
                                touched.extend(crate::editing::tunnel_edit::value_cells(bytes));
                            }
                        }
                    } else if section == "TunnelPortalFacing"
                        && let Some(bytes) = doc.ini_value("Tubes", key)
                    {
                        touched.extend(crate::editing::tunnel_edit::value_cells(&bytes));
                    }
                }
            }
        }
    }
    for &cell in &touched {
        doc.check_cell(cell)?;
    }
    let outside: Vec<_> = touched.difference(scope).copied().collect();
    if !matches!(policy, ScopePolicy::Expand) && !outside.is_empty() {
        return Err(diagnostics::ScopeExpansion {
            scope_cells: scope.len(),
            changed_cells: touched.len(),
            outside_cells: outside,
        }
        .into());
    }
    if matches!(protection, ProtectionPolicy::PreserveMission) {
        let mut protected = BTreeSet::new();
        for (_, key, _) in doc.ini_entries("CellTags") {
            if let Some(at) = mission::cell_at(doc, &key) {
                protected.insert(at);
            }
        }
        for (_, r) in doc.record_iter() {
            let bound = r.section == "Waypoints"
                || startup_owner::tag_column(&r.section)
                    .and_then(|index| r.fields().get(index).cloned())
                    .is_some_and(|tag| {
                        !tag.eq_ignore_ascii_case("none")
                            && !tag.eq_ignore_ascii_case("<none>")
                            && !tag.is_empty()
                    });
            if bound {
                protected.extend(footprint(scene, r)?);
            }
        }
        let conflicts: Vec<_> = touched.intersection(&protected).copied().collect();
        ensure!(
            conflicts.is_empty(),
            "mission_content_protected: {} cells; inspect task bindings and explicitly choose protection_policy=allow_mission to modify them; first cells {:?}",
            conflicts.len(),
            conflicts.iter().take(12).collect::<Vec<_>>()
        );
    }
    let mut effective = scope.clone();
    effective.extend(touched);
    Ok(effective)
}
