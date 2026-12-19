//! Selection and copy planning only: the parent executes document commands and commits history.
use crate::i18n::{self, tr};
use eframe::egui;
use ra2_map_document::{
    document::MapDocument,
    mission::{self, Kind, authoring},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Sort {
    #[default]
    Name,
    Id,
}

#[derive(Default)]
pub(super) struct Organizer {
    pub selected: BTreeSet<String>,
    pub request_batch: bool,
    /// Cancel notification; the parent consumes this to leave the batch page.
    pub closed: bool,
    sort: Sort,
    multiple: bool,
    patch: authoring::BatchEdit,
    collapsed: BTreeSet<String>,
    flat: bool,
    document: Option<u64>,
    last_current: String,
    last_entries: Vec<String>,
    last_total: usize,
    pub(super) reveal_current: bool,
}

struct Entry {
    id: String,
    label: String,
    name: String,
    color: Option<mission::markers::MarkerColor>,
}

#[derive(Default)]
struct Group {
    children: BTreeMap<String, Group>,
    entries: Vec<Entry>,
}

/// Invalid or incomplete prefixes remain ordinary names rather than disappearing.
fn group_name(name: &str) -> (Vec<&str>, &str) {
    if let Some(rest) = name.strip_prefix('[')
        && let Some((path, title)) = rest.split_once(']')
        && !path
            .chars()
            .any(|c| c.is_control() || matches!(c, '[' | ',' | ';'))
        && path
            .split('.')
            .all(|part| !part.is_empty() && part.trim() == part)
    {
        return (path.split('.').collect(), title);
    }
    (Vec::new(), name)
}

fn definition_name(doc: &MapDocument, kind: Kind, id: &str) -> String {
    if kind.section_definition() {
        return doc.ini_text(id, "Name");
    }
    let index = match kind {
        Kind::Trigger => 2,
        Kind::Tag => 1,
        Kind::AiTrigger | Kind::Variable => 0,
        _ => return String::new(),
    };
    mission::csv(&doc.ini_text(kind.registry(), id))
        .get(index)
        .cloned()
        .unwrap_or_default()
}

impl Group {
    fn insert(&mut self, entry: Entry) {
        let (path, _) = group_name(&entry.name);
        let mut group = self;
        for part in path {
            group = group.children.entry(part.to_owned()).or_default();
        }
        group.entries.push(entry);
    }

    fn sort(&mut self, sort: Sort) {
        self.entries.sort_by_cached_key(|entry| {
            let primary = match sort {
                Sort::Name => group_name(&entry.name).1.to_lowercase(),
                Sort::Id => entry.id.to_ascii_lowercase(),
            };
            (primary, entry.id.clone())
        });
        for group in self.children.values_mut() {
            group.sort(sort);
        }
    }

    fn count(&self) -> usize {
        self.entries.len() + self.children.values().map(Self::count).sum::<usize>()
    }

    fn flatten<'a>(
        &'a self,
        path: &str,
        depth: usize,
        collapsed: &BTreeSet<String>,
        rows: &mut Vec<BrowserRow<'a>>,
    ) {
        rows.extend(
            self.entries
                .iter()
                .map(|entry| BrowserRow::Trigger(entry, depth)),
        );
        for (name, group) in &self.children {
            let path = if path.is_empty() {
                name.clone()
            } else {
                format!("{path}.{name}")
            };
            rows.push(BrowserRow::Group {
                name,
                path: path.clone(),
                depth,
                count: group.count(),
            });
            if !collapsed.contains(&path) {
                group.flatten(&path, depth + 1, collapsed, rows);
            }
        }
    }
}

const ROW_HEIGHT: f32 = 44.0;
enum BrowserRow<'a> {
    Trigger(&'a Entry, usize),
    Group {
        name: &'a str,
        path: String,
        depth: usize,
        count: usize,
    },
}

fn reveal_path(name: &str, collapsed: &mut BTreeSet<String>) {
    let mut path = String::new();
    for part in group_name(name).0 {
        if !path.is_empty() {
            path.push('.');
        }
        path.push_str(part);
        collapsed.remove(&path);
    }
}

fn show_browser_row(
    ui: &mut egui::Ui,
    row: &BrowserRow<'_>,
    state: &mut Organizer,
    current: &str,
) -> Option<String> {
    let mut chosen = None;
    let depth = match row {
        BrowserRow::Trigger(_, depth) | BrowserRow::Group { depth, .. } => *depth,
    };
    ui.horizontal(|ui| {
        ui.set_height(ROW_HEIGHT);
        ui.spacing_mut().button_padding.y = 4.0;
        ui.add_space((depth.min(3) * 14) as f32);
        match row {
            BrowserRow::Group {
                name, path, count, ..
            } => {
                let closed = state.collapsed.contains(path);
                let text = format!("{} {name}  ({count})", if closed { "▸" } else { "▾" });
                let response = ui
                    .add_sized(
                        [ui.available_width(), ROW_HEIGHT],
                        egui::Button::new("").frame(false),
                    )
                    .accessible_name(tr!(triggers.toggle_trigger_group_path, path = path))
                    .on_hover_text(path);
                let galley = egui::WidgetText::from(text).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    response.rect.width() - 12.0,
                    egui::TextStyle::Body,
                );
                ui.painter().galley(
                    egui::pos2(
                        response.rect.left() + 6.0,
                        response.rect.center().y - galley.size().y * 0.5,
                    ),
                    galley,
                    ui.visuals().text_color(),
                );
                if response.clicked() {
                    if closed {
                        state.collapsed.remove(path);
                    } else {
                        state.collapsed.insert(path.clone());
                    }
                }
            }
            BrowserRow::Trigger(entry, _) => {
                if state.multiple {
                    let mut checked = state.selected.contains(&entry.id);
                    if ui
                        .checkbox(&mut checked, "")
                        .accessible_name(tr!(
                            triggers.select_trigger_id_batch_editing,
                            id = entry.id
                        ))
                        .changed()
                    {
                        if checked {
                            state.selected.insert(entry.id.clone());
                        } else {
                            state.selected.remove(&entry.id);
                        }
                    }
                }
                if let Some(color) = entry.color {
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(5.0, 34.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(rect, 2.0, super::markers::color32(color));
                    response.on_hover_text(i18n::text(super::markers::color_label(color)));
                }
                let title = if state.flat {
                    entry.name.as_str()
                } else {
                    group_name(&entry.name).1
                };
                let metadata = entry
                    .label
                    .split_once('\n')
                    .map_or("", |(_, metadata)| metadata);
                let selected = mission::same_id(Kind::Trigger, current, &entry.id);
                let response = ui
                    .add_sized(
                        [ui.available_width().max(0.0), ROW_HEIGHT],
                        egui::Button::new("").selected(selected),
                    )
                    .accessible_name(tr!(triggers.select_trigger_id, id = entry.id))
                    .on_hover_text(&entry.label);
                // Lay out each line separately: truncating a multiline Button
                // would elide the ID/owner line altogether.
                let rect = response.rect.shrink2(egui::vec2(10.0, 4.0));
                let color = if selected {
                    ui.visuals().selection.stroke.color
                } else {
                    ui.visuals().text_color()
                };
                for (text, y, style) in [
                    (title, rect.top(), egui::TextStyle::Body),
                    (metadata, rect.top() + 19.0, egui::TextStyle::Small),
                ] {
                    let galley = egui::WidgetText::from(text).into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        rect.width(),
                        style,
                    );
                    ui.painter()
                        .galley(egui::pos2(rect.left(), y), galley, color);
                }
                if response.clicked() {
                    chosen = Some(entry.id.clone());
                }
            }
        }
    });
    chosen
}

fn bounded_height(available: f32, cap: f32) -> f32 {
    if available.is_finite() {
        available.clamp(0.0, cap)
    } else {
        cap
    }
}

/// Entries have already been filtered by the caller. Hidden checked IDs are retained.
pub(super) fn choose(
    ui: &mut egui::Ui,
    doc: &MapDocument,
    entries: &[(String, String)],
    state: &mut Organizer,
    current: &str,
    filtering: bool,
    total: usize,
) -> Option<String> {
    let old_sort = state.sort;
    let old_flat = state.flat;
    let mut collapse_all = false;
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("trigger-organizer-sort")
            .width(84.0)
            .selected_text(match state.sort {
                Sort::Name => tr!(common.name),
                Sort::Id => "ID",
            })
            .show_ui(ui, |ui| {
                crate::mission_ui::picker_spacing(ui);
                ui.selectable_value(&mut state.sort, Sort::Name, tr!(common.name));
                ui.selectable_value(&mut state.sort, Sort::Id, "ID");
            })
            .response
            .on_hover_text(tr!(triggers.sort));
        ui.checkbox(&mut state.multiple, tr!(triggers.multi_select));
        ui.menu_button(tr!(common.group), |ui| {
            crate::mission_ui::picker_spacing(ui);
            if ui
                .selectable_value(&mut state.flat, false, tr!(triggers.group_name_prefix))
                .clicked()
            {
                ui.close();
            }
            if ui
                .selectable_value(&mut state.flat, true, tr!(triggers.flat_trigger_list))
                .clicked()
            {
                ui.close();
            }
            ui.separator();
            if ui.button(tr!(triggers.expand_all_groups)).clicked() {
                state.collapsed.clear();
                ui.close();
            }
            if ui.button(tr!(triggers.collapse_all_groups)).clicked() {
                collapse_all = true;
                ui.close();
            }
        });
    });
    if state.multiple {
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr!(triggers.select_all_filtered)).clicked() {
                state
                    .selected
                    .extend(entries.iter().map(|(id, _)| id.clone()));
            }
            if ui.button(tr!(triggers.clear_selection)).clicked() {
                state.selected.clear();
            }
            if ui
                .add_enabled(
                    !state.selected.is_empty(),
                    egui::Button::new(tr!(triggers.batch_edit)),
                )
                .clicked()
            {
                state.patch = authoring::BatchEdit::default();
                state.closed = false;
                state.request_batch = true;
            }
        });
        ui.small(tr!(
            triggers.count_selected_including_hidden_items,
            count = state.selected.len()
        ));
    }
    let mut root = Group::default();
    for (id, label) in entries {
        let name = label
            .split_once('\n')
            .map_or(label.as_str(), |(name, _)| name)
            .to_owned();
        let entry = Entry {
            id: id.clone(),
            label: label.clone(),
            name,
            color: mission::markers::color(doc, id),
        };
        if state.flat || filtering {
            root.entries.push(entry);
        } else {
            root.insert(entry);
        }
    }
    root.sort(state.sort);
    let ids: Vec<_> = entries.iter().map(|(id, _)| id.clone()).collect();
    let changed = state.last_entries != ids || old_sort != state.sort || old_flat != state.flat;
    let grew_large = state.last_total <= 100 && total > 100;
    state.last_total = total;
    state.last_entries = ids;
    let document_changed = state.document != Some(doc.id);
    if collapse_all || ((document_changed || grew_large) && total > 100) {
        // For a large map, start with an overview rather than hundreds of open leaves.
        state.collapsed.extend(root.children.keys().cloned());
    }
    state.document = Some(doc.id);
    let reveal = std::mem::take(&mut state.reveal_current)
        || document_changed
        || state.last_current != current;
    state.last_current = current.into();
    if reveal {
        reveal_path(
            &definition_name(doc, Kind::Trigger, current),
            &mut state.collapsed,
        );
    }
    let mut rows = Vec::new();
    root.flatten("", 0, &state.collapsed, &mut rows);
    let height = bounded_height(ui.available_height(), 2000.0);
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("trigger-organizer-list")
        .max_height(height)
        .min_scrolled_height(0.0)
        .auto_shrink([false, false]);
    if reveal && let Some(index) = rows.iter().position(|row| matches!(row, BrowserRow::Trigger(entry, _) if mission::same_id(Kind::Trigger, &entry.id, current))) {
        scroll = scroll.vertical_scroll_offset((index as f32 * (ROW_HEIGHT + 4.0) - height * 0.4).max(0.0));
    } else if changed || collapse_all { scroll = scroll.vertical_scroll_offset(0.0); }
    if rows.is_empty() {
        ui.weak(tr!(triggers.no_triggers_match_filter));
    }
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        scroll
            .show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
                let mut chosen = None;
                for index in range {
                    ui.push_id(index, |ui| {
                        if let Some(id) = show_browser_row(ui, &rows[index], state, current) {
                            chosen = Some(id);
                        }
                    });
                }
                chosen
            })
            .inner
    })
    .inner
}

fn changes(patch: &authoring::BatchEdit) -> bool {
    patch.owner.is_some()
        || patch.enabled.is_some()
        || patch.difficulties.is_some()
        || patch.group.is_some()
}

/// Returns a patch only on Apply. No map write occurs while this form is open.
pub(super) fn batch(
    ui: &mut egui::Ui,
    doc: &MapDocument,
    state: &mut Organizer,
) -> Option<(Vec<String>, authoring::BatchEdit)> {
    let mut all_exist = true;
    // Keep Apply and Cancel visible while expanded fields and target previews scroll.
    egui::ScrollArea::vertical()
        .id_salt("trigger-batch-fields")
        .auto_shrink([false, true])
        .max_height((ui.available_height() - 44.0).max(0.0))
        .min_scrolled_height(0.0)
        .show(ui, |ui| {
            ui.strong(tr!(triggers.batch_edit_triggers));
            ui.label(tr!(
                triggers.affects_count_triggers,
                count = state.selected.len()
            ));
            ui.small(tr!(triggers.all_selected_triggers_listed_below_including));
            let known = mission::ids(doc, Kind::Trigger);
            // Keep the target preview inspectable even when fields need to scroll.
            // A zero-height nested list hides every selected ID on narrow windows.
            let height = bounded_height(ui.available_height() - 230.0, 160.0).max(96.0);
            egui::ScrollArea::vertical()
                .id_salt("trigger-batch-targets")
                .max_height(height)
                .min_scrolled_height(0.0)
                .show(ui, |ui| {
                    for id in &state.selected {
                        if let Some(canonical) = known
                            .iter()
                            .find(|candidate| mission::same_id(Kind::Trigger, candidate, id))
                        {
                            ui.label(format!(
                                "{} · {id}",
                                definition_name(doc, Kind::Trigger, canonical)
                            ));
                        } else {
                            all_exist = false;
                            ui.colored_label(
                                egui::Color32::YELLOW,
                                tr!(triggers.trigger_not_found_id, id = id),
                            );
                        }
                    }
                });
            ui.small(tr!(triggers.checked_fields_change_other_fields_keep));
            let patch = &mut state.patch;
            let mut owner = patch.owner.is_some();
            if ui
                .checkbox(&mut owner, tr!(triggers.change_owner))
                .changed()
            {
                patch.owner = owner.then(|| "Neutral".into());
            }
            if let Some(owner) = &mut patch.owner {
                let mut owners: BTreeSet<_> = mission::ids(doc, Kind::House).into_iter().collect();
                owners.extend(["Neutral".into(), "Special".into()]);
                egui::ComboBox::from_id_salt("trigger-batch-owner")
                    .selected_text(owner.as_str())
                    .show_ui(ui, |ui| {
                        crate::mission_ui::picker_spacing(ui);
                        for candidate in owners {
                            ui.selectable_value(owner, candidate.clone(), candidate);
                        }
                    });
            }
            let mut enabled = patch.enabled.is_some();
            if ui
                .checkbox(&mut enabled, tr!(triggers.change_enabled_state))
                .changed()
            {
                patch.enabled = enabled.then_some(true);
            }
            if let Some(enabled) = &mut patch.enabled {
                ui.horizontal_wrapped(|ui| {
                    ui.radio_value(enabled, true, tr!(common.enable));
                    ui.radio_value(enabled, false, tr!(common.disabled));
                });
            }
            let mut difficulties = patch.difficulties.is_some();
            if ui
                .checkbox(&mut difficulties, tr!(triggers.change_difficulties))
                .changed()
            {
                patch.difficulties = difficulties.then_some([true; 3]);
            }
            if let Some(flags) = &mut patch.difficulties {
                ui.horizontal_wrapped(|ui| {
                    for (flag, label) in flags.iter_mut().zip([
                        tr!(common.easy),
                        tr!(common.normal),
                        tr!(common.hard),
                    ]) {
                        ui.checkbox(flag, label);
                    }
                });
            }
            let mut group = patch.group.is_some();
            if ui
                .checkbox(&mut group, tr!(triggers.change_group))
                .changed()
            {
                patch.group = group.then(String::new);
            }
            if let Some(group) = &mut patch.group {
                ui.text_edit_singleline(group)
                    .accessible_name(tr!(triggers.batch_group_path));
                ui.small(tr!(triggers.enter_b_use_name_prefix_b));
            }
        });
    let patch = &state.patch;
    let mut result = None;
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                !state.selected.is_empty() && all_exist && changes(patch),
                egui::Button::new(tr!(triggers.apply_batch_changes)),
            )
            .clicked()
        {
            result = Some((state.selected.iter().cloned().collect(), patch.clone()));
            state.request_batch = false;
        }
        if ui.button(tr!(common.cancel)).clicked() {
            state.request_batch = false;
            state.closed = true;
        }
    });
    result
}

#[derive(Default)]
pub(super) struct CopyOptions {
    pub dependencies: bool,
    pub difficulty: usize,
    migration: super::difficulty::State,
}

pub(super) enum CopyRequest {
    MigratedVariant(Box<mission::difficulty::Preview>),
    Copy {
        dependencies: bool,
    },
    Variant {
        difficulty: usize,
        dependencies: bool,
    },
}

type Definition = (Kind, String);

#[derive(Default, Debug)]
struct Preview {
    cloned: BTreeSet<Definition>,
    shared: BTreeSet<Definition>,
    external: BTreeSet<Definition>,
    missing: BTreeSet<Definition>,
}

fn clonable(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Trigger | Kind::Tag | Kind::Team | Kind::Script | Kind::TaskForce | Kind::AiTrigger
    )
}

fn canonical(local: &BTreeMap<Kind, Vec<String>>, target: &Definition) -> Option<Definition> {
    local
        .get(&target.0)?
        .iter()
        .find(|id| mission::same_id(target.0, id, &target.1))
        .map(|id| (target.0, id.clone()))
}

/// Match graph::copy's outgoing closure and mandatory incoming trigger tags.
/// A second visited set exposes shared downstream dependencies without looping.
fn preview(
    trigger: &str,
    dependencies: bool,
    local: &BTreeMap<Kind, Vec<String>>,
    references: &[mission::Reference],
) -> Preview {
    let mut result = Preview::default();
    let Some(root) = canonical(local, &(Kind::Trigger, trigger.into())) else {
        result.missing.insert((Kind::Trigger, trigger.into()));
        return result;
    };
    result.cloned.insert(root.clone());
    let mut queue = vec![root];
    while let Some(current) = queue.pop() {
        for reference in references {
            let target = if dependencies && reference.from == current {
                Some(&reference.to)
            } else if current.0 == Kind::Trigger
                && reference.to == current
                && reference.from.0 == Kind::Tag
            {
                Some(&reference.from)
            } else {
                None
            };
            if let Some(target) = target.filter(|target| clonable(target.0))
                && let Some(target) = canonical(local, target)
                && result.cloned.insert(target.clone())
            {
                queue.push(target);
            }
        }
    }
    let mut visited = BTreeSet::new();
    let mut queue: Vec<_> = result.cloned.iter().cloned().collect();
    while let Some(current) = queue.pop() {
        if !visited.insert(current.clone()) {
            continue;
        }
        for reference in references
            .iter()
            .filter(|reference| reference.from == current)
        {
            if let Some(target) = canonical(local, &reference.to) {
                if !result.cloned.contains(&target) {
                    result.shared.insert(target.clone());
                }
                queue.push(target);
            } else if reference.to.0 == Kind::House
                && matches!(reference.to.1.as_str(), "Neutral" | "Special")
            {
                result.shared.insert(reference.to.clone());
            } else if matches!(
                reference.to.0,
                Kind::Team | Kind::Script | Kind::TaskForce | Kind::AiTrigger
            ) {
                result.external.insert(reference.to.clone());
            } else {
                result.missing.insert(reference.to.clone());
            }
        }
    }
    result
}

fn preview_rows(
    ui: &mut egui::Ui,
    doc: &MapDocument,
    title: &str,
    entries: &BTreeSet<Definition>,
    local_names: bool,
) {
    if entries.is_empty() {
        return;
    }
    ui.strong(format!("{title} ({})", entries.len()));
    for (kind, id) in entries {
        let name = if local_names {
            definition_name(doc, *kind, id)
        } else {
            String::new()
        };
        let kind = i18n::text(kind.label());
        ui.label(if name.is_empty() {
            format!("{kind} · {id}")
        } else {
            format!("{kind} · {name} · {id}")
        });
    }
}

pub(super) fn copy_options(
    ui: &mut egui::Ui,
    doc: &MapDocument,
    scene: &ra2_map_scene::map::MapScene,
    trigger: &str,
    state: &mut CopyOptions,
) -> Option<CopyRequest> {
    ui.radio_value(
        &mut state.dependencies,
        false,
        tr!(triggers.share_dependencies_copy_trigger_tags),
    );
    ui.radio_value(
        &mut state.dependencies,
        true,
        tr!(triggers.independent_dependencies_copy_local),
    );
    ui.small(tr!(triggers.both_modes_create_independent_tags_inherit));
    state.difficulty = state.difficulty.min(2);
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!(triggers.variant_difficulty));
        for (index, label) in [tr!(common.easy), tr!(common.normal), tr!(common.hard)]
            .into_iter()
            .enumerate()
        {
            ui.radio_value(&mut state.difficulty, index, label);
        }
    });
    let local: BTreeMap<_, _> = Kind::ALL
        .into_iter()
        .map(|kind| (kind, mission::ids(doc, kind)))
        .collect();
    let plan = preview(
        trigger,
        state.dependencies,
        &local,
        &mission::references(doc),
    );
    let valid = plan
        .cloned
        .iter()
        .any(|(kind, id)| *kind == Kind::Trigger && mission::same_id(*kind, id, trigger));
    // Reserve room for explicit action buttons even when the dependency graph is large.
    let height = bounded_height((ui.available_height() - 64.0).max(0.0), 240.0);
    egui::ScrollArea::vertical()
        .id_salt(("trigger-copy-preview", trigger))
        .max_height(height)
        .min_scrolled_height(0.0)
        .show(ui, |ui| {
            preview_rows(
                ui,
                doc,
                tr!(triggers.local_definitions_copy),
                &plan.cloned,
                true,
            );
            preview_rows(
                ui,
                doc,
                tr!(triggers.shared_local_definitions_settings),
                &plan.shared,
                true,
            );
            preview_rows(
                ui,
                doc,
                tr!(triggers.shared_external_definitions_existence_not),
                &plan.external,
                false,
            );
            preview_rows(
                ui,
                doc,
                tr!(triggers.missing_local_references),
                &plan.missing,
                false,
            );
        });
    if !plan.external.is_empty() {
        ui.small(tr!(triggers.external_definitions_keep_their_original_ids));
    }
    ui.small(tr!(triggers.standard_difficulty_copies_keep_global));
    let mut request = None;
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(valid, egui::Button::new(tr!(triggers.copy_logic)))
            .clicked()
        {
            request = Some(CopyRequest::Copy {
                dependencies: state.dependencies,
            });
        }
        if ui
            .add_enabled(
                valid,
                egui::Button::new(tr!(triggers.copy_difficulty_variant)),
            )
            .clicked()
        {
            request = Some(CopyRequest::Variant {
                difficulty: state.difficulty,
                dependencies: state.dependencies,
            });
        }
    });
    if let Some(preview) = super::difficulty::show(
        ui,
        doc,
        scene,
        trigger,
        state.dependencies,
        state.difficulty,
        &mut state.migration,
    ) {
        request = Some(CopyRequest::MigratedVariant(Box::new(preview)));
    }
    request
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fa2sp_prefixes_build_paths_without_changing_plain_or_invalid_names() {
        assert_eq!(group_name("[A.B]Arrival"), (vec!["A", "B"], "Arrival"));
        assert_eq!(
            group_name("[第一组.第二组]增援"),
            (vec!["第一组", "第二组"], "增援")
        );
        for name in [
            "Arrival",
            "Name [A.B]",
            "[A..B]Arrival",
            "[]Arrival",
            "[A.B",
            "[A. B]Arrival",
            "[A;B]Arrival",
        ] {
            assert_eq!(group_name(name), (Vec::new(), name));
        }
    }

    #[test]
    fn leaf_sort_is_stable_by_name_or_id_with_group_prefix_removed() {
        let mut group = Group::default();
        for (id, name) in [("TRG2", "[A.B]Alpha"), ("TRG1", "[A.B]Zulu")] {
            group.insert(Entry {
                id: id.into(),
                name: name.into(),
                label: name.into(),
                color: None,
            });
        }
        group.sort(Sort::Name);
        assert_eq!(group.children["A"].children["B"].entries[0].id, "TRG2");
        group.sort(Sort::Id);
        assert_eq!(group.children["A"].children["B"].entries[0].id, "TRG1");
        let state = Organizer::default();
        assert!(!state.multiple && !state.request_batch && state.selected.is_empty());
        assert!(!changes(&state.patch));
    }

    fn edge(from: Definition, to: Definition) -> mission::Reference {
        mission::Reference {
            from,
            to,
            field: String::new(),
            cell: None,
        }
    }

    #[test]
    fn dependency_cycles_are_visited_once_and_tags_clone_in_both_modes() {
        let a = (Kind::Trigger, "TRGA".into());
        let b = (Kind::Trigger, "TRGB".into());
        let tag = (Kind::Tag, "TAGA".into());
        let team = (Kind::Team, "TEAM".into());
        let script = (Kind::Script, "SCRIPT".into());
        let external = (Kind::TaskForce, "EXTERNAL".into());
        let neutral = (Kind::House, "Neutral".into());
        let refs = vec![
            edge(a.clone(), b.clone()),
            edge(b.clone(), a.clone()),
            edge(tag.clone(), a.clone()),
            edge(a.clone(), team.clone()),
            edge(team.clone(), script.clone()),
            edge(team.clone(), external.clone()),
            edge(team.clone(), neutral.clone()),
        ];
        let local = BTreeMap::from([
            (Kind::Trigger, vec!["TRGA".into(), "TRGB".into()]),
            (Kind::Tag, vec!["TAGA".into()]),
            (Kind::Team, vec!["TEAM".into()]),
            (Kind::Script, vec!["SCRIPT".into()]),
        ]);
        let shared = preview("TRGA", false, &local, &refs);
        assert_eq!(shared.cloned, BTreeSet::from([a.clone(), tag.clone()]));
        assert_eq!(
            shared.shared,
            BTreeSet::from([b.clone(), team.clone(), script.clone(), neutral.clone()])
        );
        assert_eq!(shared.external, BTreeSet::from([external.clone()]));
        assert!(shared.missing.is_empty());
        let independent = preview("trga", true, &local, &refs);
        assert_eq!(
            independent.cloned,
            BTreeSet::from([a, b, tag, team, script])
        );
        assert_eq!(independent.shared, BTreeSet::from([neutral]));
        assert_eq!(independent.external, BTreeSet::from([external]));
        assert!(independent.missing.is_empty());
    }

    #[test]
    fn nonexistent_local_trigger_is_reported_without_claiming_an_external_definition() {
        let plan = preview("MISSING", true, &BTreeMap::new(), &[]);
        assert!(plan.cloned.is_empty() && plan.external.is_empty());
        assert_eq!(
            plan.missing,
            BTreeSet::from([(Kind::Trigger, "MISSING".into())])
        );
        assert_eq!(bounded_height(24.0, 600.0), 24.0);
        assert_eq!(bounded_height(-10.0, 600.0), 0.0);
        assert_eq!(bounded_height(f32::INFINITY, 600.0), 600.0);
    }
}
