use super::*;

/// A validated, side-effect-free transaction for applying an object draft.
///
/// Preparing the plan checks field constraints, placement, startup metadata,
/// and wall effects before the document is changed. Applying it performs all
/// resulting document writes atomically.
pub(crate) struct Plan {
    id: u64,
    record: Record,
    startup_owner: Option<Option<u8>>,
    startup_garrison: Option<Option<(String, u16)>>,
    wall_cells: BTreeSet<Cell>,
}

impl Plan {
    pub(crate) fn prepare(
        doc: &MapDocument,
        scene: &MapScene,
        record: &Record,
        id: u64,
        draft: &Draft,
        allow_overlap: bool,
        auto_walls: bool,
    ) -> Result<Self> {
        if draft.type_id != record.type_id() {
            ensure!(
                scene
                    .catalog
                    .object_types
                    .get(&record.section)
                    .is_some_and(|types| types.contains(&draft.type_id)),
                tr!(editing.object_type_not_found_current_catalog)
            );
        }
        let old = record.fields();
        let mut edits = Vec::new();
        let type_index = if matches!(record.section.as_str(), "Terrain" | "Smudge") {
            0
        } else {
            1
        };
        if old.get(type_index) != Some(&draft.type_id) {
            edits.push((type_index, draft.type_id.clone()));
        }
        if !matches!(record.section.as_str(), "Terrain" | "Smudge" | "Waypoints") {
            ensure!(
                old.first() == Some(&draft.owner)
                    || (!draft.owner.is_empty()
                        && draft
                            .owner
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')),
                tr!(editing.house_ascii_id)
            );
            for (index, value) in [
                (0, draft.owner.clone()),
                (2, draft.health.to_string()),
                (
                    if record.section == "Infantry" { 7 } else { 5 },
                    draft.facing.to_string(),
                ),
            ] {
                if old.get(index).is_none_or(|old_value| *old_value != value) {
                    edits.push((index, value));
                }
            }
            for field in object_properties::fields(&record.section) {
                if let Some(value) = draft.extra.get(&field.index)
                    && old.get(field.index) != Some(value)
                {
                    match field.kind {
                        Kind::Number(min, max) => {
                            let number = value
                                .parse::<i32>()
                                .context(tr!(editing.property_integer))?;
                            ensure!(
                                (min..=max).contains(&number),
                                "{}",
                                tr!(editing.out_range, arg0 = crate::i18n::text(field.name))
                            );
                        }
                        Kind::Flag => {
                            ensure!(
                                matches!(value.as_str(), "0" | "1"),
                                tr!(editing.boolean_flags_0_1)
                            )
                        }
                        Kind::Text => {
                            if field.index == 6 && record.section != "Structures" {
                                ensure!(
                                    value.eq_ignore_ascii_case("None")
                                        || vera20k_core::rules::mission_data::MissionType::from_map_name(value).is_some(),
                                    tr!(editing.invalid_initial_mission_name)
                                );
                            }
                        }
                    }
                    edits.push((field.index, value.clone()));
                }
            }
        }

        let mut changed = record.patched(&edits)?;
        changed.derelict = record.section == "Structures" && draft.derelict;
        let geometry_changed = edits.iter().any(|(index, _)| {
            *index == type_index
                || (record.section == "Infantry" && matches!(index, 5 | 11))
                || (record.section == "Units" && *index == 10)
        });
        if geometry_changed {
            ra2_map_scene::placement::validate(
                doc,
                scene,
                std::slice::from_ref(&changed),
                &BTreeSet::from([id]),
                allow_overlap,
                &BTreeMap::new(),
            )?;
        }

        let startup_owner =
            (startup_owner::get(doc, record) != draft.startup_owner).then_some(draft.startup_owner);
        let garrison_changed = startup_garrison::infantry(doc, record) != draft.startup_garrison
            || (draft.startup_garrison.is_some() && record.type_id() != draft.type_id);
        let startup_garrison = if garrison_changed {
            let deployment = draft
                .startup_garrison
                .as_deref()
                .map(|infantry| -> Result<_> {
                    let count = garrison_capacity(scene, &draft.type_id)
                        .context(tr!(editing.building_type_no_usable_garrison_capacity))?;
                    ensure!(
                        can_garrison(scene, infantry),
                        tr!(editing.select_infantry_garrison_building)
                    );
                    Ok((infantry.to_owned(), count))
                })
                .transpose()?;
            Some(deployment)
        } else {
            None
        };

        let mut wall_cells = BTreeSet::new();
        if auto_walls && record.section == "Structures" {
            wall_cells.extend(ra2_map_scene::placement::footprint(scene, record)?);
            wall_cells.extend(ra2_map_scene::placement::footprint(scene, &changed)?);
        }
        Ok(Self {
            id,
            record: changed,
            startup_owner,
            startup_garrison,
            wall_cells,
        })
    }

    pub(crate) fn apply(self, doc: &mut MapDocument, scene: &MapScene) -> Result<()> {
        doc.atomic(|doc| {
            if self.startup_garrison == Some(None) {
                startup_garrison::set(doc, self.id, None)?;
            }
            doc.set(
                Target::Record(self.id),
                Some(Value::Record(self.record.clone())),
            )?;
            if let Some(owner) = self.startup_owner {
                startup_owner::set(doc, self.id, owner)?;
            }
            if let Some(Some((infantry, count))) = &self.startup_garrison {
                startup_garrison::set(doc, self.id, Some((infantry, *count)))?;
            }
            if !self.wall_cells.is_empty() {
                terrain_tools::connect_walls(doc, scene, &self.wall_cells)?;
            }
            Ok(())
        })
    }
}
