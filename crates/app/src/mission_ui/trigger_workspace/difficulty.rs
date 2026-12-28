//! Explicit, reviewed global-variable changes for new difficulty variants only.
use super::*;
use mission::difficulty::{
    self, Blocker, Dependencies, GlobalMapping, Instruction, Preview, Request,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct State {
    rows: Vec<Row>,
    preview: Option<Preview>,
    stamp: Option<Stamp>,
    confirmed: bool,
    error: String,
}
#[derive(Default)]
struct Row {
    source: String,
    target: String,
    declared: bool,
}
#[derive(PartialEq, Eq)]
struct Stamp {
    document: (u64, u64, u64),
    trigger: String,
    difficulty: usize,
    dependencies: bool,
    rows: Vec<(String, String, bool)>,
    catalog: BTreeMap<u32, String>,
}

fn catalog(scene: &MapScene) -> BTreeMap<u32, String> {
    scene.catalog.installation_global_names.clone()
}

pub(super) fn show(
    ui: &mut egui::Ui,
    doc: &MapDocument,
    scene: &MapScene,
    trigger: &str,
    dependencies: bool,
    difficulty: usize,
    state: &mut State,
) -> Option<Preview> {
    let names = catalog(scene);
    let mut apply = None;
    egui::CollapsingHeader::new(tr!(triggers.explicit_difficulty_global_migration))
        .id_salt("difficulty-global-migration")
        .show(ui, |ui| {
            ui.small(tr!(triggers.new_copies_changed_difficulty_variables_not));
            ui.small(tr!(triggers.indices_range_0_49_candidate_names));
            let mut remove = None;
            for (index, row) in state.rows.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    let mut edited = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr!(triggers.source_global));
                        edited |= ui
                            .add(egui::TextEdit::singleline(&mut row.source).desired_width(60.))
                            .accessible_name(tr!(triggers.source_global_index, index = index + 1))
                            .changed();
                        ui.label("→");
                        ui.label(tr!(triggers.destination_global));
                        edited |= ui
                            .add(egui::TextEdit::singleline(&mut row.target).desired_width(60.))
                            .accessible_name(tr!(
                                triggers.destination_global_index,
                                index = index + 1
                            ))
                            .changed();
                        if !names.is_empty() {
                            egui::ComboBox::from_id_salt("target-global")
                                .selected_text(tr!(triggers.rules_catalog))
                                .show_ui(ui, |ui| {
                                    crate::mission_ui::picker_spacing(ui);
                                    for (id, name) in &names {
                                        edited |= ui
                                            .selectable_value(
                                                &mut row.target,
                                                id.to_string(),
                                                format!("{id} · {name}"),
                                            )
                                            .changed();
                                    }
                                });
                        }
                        if ui.button(tr!(triggers.remove_mapping)).clicked() {
                            remove = Some(index);
                        }
                    });
                    if edited {
                        row.declared = false;
                    }
                    if row
                        .target
                        .trim()
                        .parse::<u32>()
                        .is_ok_and(|id| !names.contains_key(&id))
                    {
                        crate::ui_theme::check(
                            ui,
                            &mut row.declared,
                            tr!(triggers.i_verified_purpose_destination_slot_mission),
                        );
                        ui.small(tr!(triggers.destination_not_named_rules_catalog_verify));
                    }
                });
            }
            if let Some(index) = remove {
                state.rows.remove(index);
            }
            if ui.button(tr!(triggers.add_variable_mapping)).clicked() {
                state.rows.push(Row::default());
            }
            let stamp = Stamp {
                document: (doc.id, doc.state_id, doc.edit_revision()),
                trigger: trigger.into(),
                difficulty,
                dependencies,
                rows: state
                    .rows
                    .iter()
                    .map(|r| (r.source.clone(), r.target.clone(), r.declared))
                    .collect(),
                catalog: names.clone(),
            };
            if state.stamp.as_ref() != Some(&stamp) {
                state.preview = None;
                state.confirmed = false;
                state.error.clear();
                state.stamp = Some(stamp);
            }
            if ui
                .add_enabled(
                    !state.rows.is_empty(),
                    egui::Button::new(tr!(triggers.preview_variable_migration)),
                )
                .clicked()
            {
                let result = (|| -> anyhow::Result<Preview> {
                    let mut global_catalog: BTreeSet<u32> = names.keys().copied().collect();
                    let mut mappings = Vec::new();
                    for row in &state.rows {
                        let source = row.source.trim().parse::<u32>().map_err(|_| {
                            anyhow::anyhow!(tr!(triggers.enter_valid_global_variable_index))
                        })?;
                        let target = row.target.trim().parse::<u32>().map_err(|_| {
                            anyhow::anyhow!(tr!(triggers.enter_valid_global_variable_index))
                        })?;
                        anyhow::ensure!(
                            target < 50 && source < 50,
                            tr!(triggers.global_variable_indices_between_0_49)
                        );
                        anyhow::ensure!(
                            names.contains_key(&target) || row.declared,
                            tr!(triggers.verify_purpose_unnamed_destination_slot)
                        );
                        if row.declared {
                            global_catalog.insert(target);
                        }
                        mappings.push(GlobalMapping { source, target });
                    }
                    difficulty::preview(
                        doc,
                        &Request {
                            trigger: trigger.into(),
                            difficulty,
                            dependencies: if dependencies {
                                Dependencies::Independent
                            } else {
                                Dependencies::Shared
                            },
                            mappings,
                            global_catalog,
                        },
                    )
                })();
                match result {
                    Ok(preview) => {
                        state.preview = Some(preview);
                        state.error.clear();
                    }
                    Err(error) => state.error = format!("{error:#}"),
                }
                state.confirmed = false;
            }
            if let Some(preview) = state.preview.as_ref() {
                ui.separator();
                ui.strong(tr!(triggers.difficulty_migration_preview));
                ui.label(tr!(
                    triggers.change_count_global_variable_references_new,
                    count = preview.changes().len()
                ));
                egui::ScrollArea::vertical()
                    .id_salt("difficulty-changes")
                    .max_height(180.)
                    .show(ui, |ui| {
                        for change in preview.changes() {
                            ui.label(format!(
                                "{} / {} / {} / {}: {} → {}",
                                change.location.definition.id,
                                change.location.section,
                                match &change.location.instruction {
                                    Instruction::Event { row } | Instruction::Action { row } =>
                                        tr!(triggers.row_row, row = row + 1),
                                    Instruction::Script { key } =>
                                        tr!(triggers.script_line_key, key = key),
                                },
                                tr!(triggers.csv_column, column = change.location.parameter + 1),
                                change.source,
                                change.target
                            ));
                        }
                        for blocker in preview.blockers() {
                            match blocker {
                                Blocker::SharedReference(change) => {
                                    ui.colored_label(
                                        crate::ui_theme::WARNING,
                                        tr!(
                                            triggers.shared_dependency_id_needs_changes_select,
                                            id = change.location.definition.id
                                        ),
                                    );
                                }
                                Blocker::UnresolvedDependency(def) => {
                                    ui.colored_label(
                                        crate::ui_theme::WARNING,
                                        tr!(
                                            triggers.dependency_id_cannot_inspected_safe,
                                            id = def.id
                                        ),
                                    );
                                }
                            }
                        }
                        for opaque in preview.opaque_instructions() {
                            ui.colored_label(
                                crate::ui_theme::WARNING,
                                format!(
                                    "{} / {}: {}",
                                    opaque.definition.id,
                                    opaque.key,
                                    crate::i18n::text(&opaque.reason)
                                ),
                            );
                        }
                    });
                if !preview.opaque_instructions().is_empty() {
                    ui.small(tr!(triggers.opaque_instructions_remain_unchanged_unknown));
                }
                if !preview.unused_mappings().is_empty() {
                    ui.small(tr!(triggers.mappings_match_no_known_references_check));
                }
                crate::ui_theme::check(
                    ui,
                    &mut state.confirmed,
                    tr!(triggers.i_reviewed_these_changes_apply_new),
                );
                if ui
                    .add_enabled(
                        state.confirmed && preview.can_apply(),
                        egui::Button::new(tr!(triggers.confirm_create_migrated_copy)),
                    )
                    .clicked()
                {
                    apply = Some(preview.clone());
                }
            }
            if !state.error.is_empty() {
                ui.colored_label(crate::ui_theme::ERROR, &state.error);
            }
        });
    apply
}
