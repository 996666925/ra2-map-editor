//! Compact instruction lists keep selection, reuse and parameter editing in one place.
use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct LogicState {
    pub selected: [usize; 2],
    pub(super) checked: [BTreeSet<usize>; 2],
    clipboard: Option<Snippet>,
    notice: String,
    record: Option<(u64, String)>,
    inherited: [Vec<Vec<u8>>; 2],
    focus_selected: [bool; 2],
}
impl LogicState {
    pub(super) fn preserve_pasted_bytes(&self, key: &str, value: &[u8]) -> Vec<u8> {
        let pool = match key {
            "Events" => &self.inherited[0],
            "Actions" => &self.inherited[1],
            _ => return value.to_vec(),
        };
        value
            .split(|b| *b == b',')
            .map(|token| {
                pool.iter()
                    .find(|raw| {
                        std::str::from_utf8(raw).is_err()
                            && String::from_utf8_lossy(raw).trim().as_bytes() == token.trim_ascii()
                    })
                    .map_or_else(|| token.to_vec(), Clone::clone)
            })
            .collect::<Vec<_>>()
            .join(&b',')
    }
    pub(super) fn select_record(&mut self, document: u64, id: &str) {
        if self
            .record
            .as_ref()
            .is_none_or(|(doc, key)| *doc != document || key != id)
        {
            if self
                .record
                .as_ref()
                .is_some_and(|(doc, _)| *doc != document)
            {
                self.clipboard = None;
                self.notice.clear();
            }
            self.selected = [0; 2];
            self.checked = Default::default();
            self.inherited = Default::default();
            self.focus_selected = [false; 2];
            self.record = Some((document, id.into()));
        }
    }
}
struct Snippet {
    event: bool,
    rows: Vec<Vec<String>>,
    raw_tokens: Vec<Vec<u8>>,
}
pub(super) enum Target {
    Definition(Kind, String),
    Create(Kind, usize, usize),
    Waypoint(u32),
}

pub(super) fn show(
    ui: &mut egui::Ui,
    event: bool,
    value: &mut String,
    doc: &MapDocument,
    scene: &MapScene,
    pick: &mut Option<forms::Pick>,
    state: &mut LogicState,
) -> Option<Target> {
    let mut rows = match mission::decode_list(value, event) {
        Ok(rows) => rows,
        Err(_) if value.trim().is_empty() => Vec::new(),
        Err(error) => {
            ui.colored_label(crate::ui_theme::WARNING, error.to_string());
            ui.label(tr!(mission.extended_unrecognized_fields_found_raw_text));
            ui.text_edit_multiline(value)
                .accessible_name(tr!(common.raw_text_including_count));
            return None;
        }
    };
    let before = rows.clone();
    let slot = usize::from(!event);
    state.selected[slot] = state.selected[slot].min(rows.len().saturating_sub(1));
    state.checked[slot].retain(|index| *index < rows.len());
    let mut selected = state.selected[slot];
    let compact = ui.available_width() < 580.;
    ui.horizontal_wrapped(|ui| {
        // The selected page already labels this section on narrow windows.
        // Use the saved width for normal-height actions rather than thin ones.
        if !compact {
            ui.strong(if event {
                tr!(triggers.value_1_events)
            } else {
                tr!(triggers.value_2_actions)
            });
        }
        if rows.len() < 40
            && let Some(opcode) = opcode_picker(
                ui,
                event,
                if event {
                    tr!(common.add_event)
                } else {
                    tr!(common.add_action)
                },
                None,
            )
        {
            rows.push(mission::schema::row(event, opcode).unwrap());
            selected = rows.len() - 1;
            state.checked[slot].clear();
        }
        let has_selection = !rows.is_empty();
        if ui
            .add_enabled(
                has_selection,
                egui::Button::new(tr!(triggers.copy_selected)),
            )
            .clicked()
        {
            apply_command(Command::Copy, event, &mut rows, &mut selected, doc, state);
        }
        let can_paste = can_paste(state, event, rows.len());
        if ui
            .add_enabled(can_paste, egui::Button::new(tr!(triggers.paste_here)))
            .clicked()
        {
            apply_command(Command::Paste, event, &mut rows, &mut selected, doc, state);
        }
        if ui
            .add_enabled(
                has_selection,
                egui::Button::new(tr!(triggers.delete_selected)),
            )
            .clicked()
        {
            apply_command(Command::Delete, event, &mut rows, &mut selected, doc, state);
        }
    });
    if !state.notice.is_empty() {
        ui.small(&state.notice);
    }
    if rows.is_empty() {
        ui.label(if event {
            tr!(common.no_events_yet_add_event_below)
        } else {
            tr!(mission.no_actions_yet_add_action_below)
        });
    }
    let mut target = None;
    let height = ui.available_height().max(120.);
    let mut structural_change = false;
    let mut row_ids = Vec::new();
    let focus_selected = std::mem::take(&mut state.focus_selected[slot]);
    let list_scope = ui.make_persistent_id(("instruction-list-body", event));
    if ui.available_width() >= 580. {
        let total = ui.available_width();
        let width = (total * 0.43).clamp(220., 340.);
        let inspector_width = (total - width - 20.).max(200.);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(width, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(width);
                    row_ids = list(
                        ui,
                        &rows,
                        event,
                        &mut selected,
                        &mut state.checked[slot],
                        ListLayout {
                            height,
                            compact: false,
                            focus_selected,
                            scope: list_scope,
                        },
                    );
                },
            );
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt(("logic-inspector", event))
                .max_width(inspector_width)
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(inspector_width);
                        (target, structural_change) =
                            inspector(ui, &mut rows, event, &mut selected, doc, scene, pick);
                    });
                });
        });
    } else {
        row_ids = list(
            ui,
            &rows,
            event,
            &mut selected,
            &mut state.checked[slot],
            ListLayout {
                height: (height * 0.36).clamp(76., 170.),
                compact: true,
                focus_selected,
                scope: list_scope,
            },
        );
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt(("logic-inspector-narrow", event))
            .max_height(ui.available_height().max(90.))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                (target, structural_change) =
                    inspector(ui, &mut rows, event, &mut selected, doc, scene, pick);
            });
    }
    // Positional checkmarks must not survive insertion, deletion or reordering,
    // including moving two otherwise identical rows.
    if structural_change {
        state.checked[slot].clear();
    }
    for command in keyboard_commands(ui.ctx(), &row_ids) {
        if apply_command(command, event, &mut rows, &mut selected, doc, state) {
            // New rows were not rendered yet. Restore focus to the current item
            // on the next pass, rather than leaving it on an old numeric index.
            state.focus_selected[slot] = true;
            ui.ctx().request_repaint();
        }
        if command == Command::Copy
            && let Some(clip) = &state.clipboard
        {
            // Native Ctrl/Cmd+V produces no paste event for an empty OS clipboard.
            // Keep the lossless internal snippet, but also publish a text copy.
            ui.ctx().copy_text(mission::encode_list(&clip.rows));
        }
    }
    state.selected[slot] = selected;
    if rows != before {
        *value = mission::encode_list(&rows);
    }
    // The full raw payload is available in the advanced page; it does not occupy
    // space under every instruction in the common editing path.
    target
}
pub(super) fn selected_indices(
    checked: &BTreeSet<usize>,
    selected: usize,
    count: usize,
) -> Vec<usize> {
    if checked.is_empty() {
        (selected < count).then_some(selected).into_iter().collect()
    } else {
        checked.iter().copied().filter(|i| *i < count).collect()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Copy,
    Paste,
    Duplicate,
    Delete,
    MoveUp,
    MoveDown,
}

fn can_paste(state: &LogicState, event: bool, count: usize) -> bool {
    state.clipboard.as_ref().is_some_and(|clip| {
        clip.event == event && !clip.rows.is_empty() && clip.rows.len() + count <= 40
    })
}

/// The toolbar and keyboard share selection, limits and byte-preserving clipboard behavior.
/// Returns whether row positions changed, not whether parameter text changed.
fn apply_command(
    command: Command,
    event: bool,
    rows: &mut Vec<Vec<String>>,
    selected: &mut usize,
    doc: &MapDocument,
    state: &mut LogicState,
) -> bool {
    let slot = usize::from(!event);
    let indices = selected_indices(&state.checked[slot], *selected, rows.len());
    let changed = match command {
        Command::Copy => {
            if indices.is_empty() {
                return false;
            }
            let copied: Vec<_> = indices.iter().map(|&i| rows[i].clone()).collect();
            let field = if event { "Events" } else { "Actions" };
            let original = state
                .record
                .as_ref()
                .and_then(|(_, id)| doc.ini_value(field, id));
            let raw = preserve_csv(original.as_deref(), &mission::encode_list(&copied));
            let raw = state.preserve_pasted_bytes(field, &raw);
            state.clipboard = Some(Snippet {
                event,
                rows: copied,
                raw_tokens: raw
                    .split(|b| *b == b',')
                    .skip(1)
                    .map(<[u8]>::to_vec)
                    .collect(),
            });
            state.notice = tr!(triggers.copied_switch_another_trigger_paste).into();
            false
        }
        Command::Paste if can_paste(state, event, rows.len()) => {
            let clip = state.clipboard.as_ref().unwrap();
            let at = if rows.is_empty() {
                0
            } else {
                (*selected + 1).min(rows.len())
            };
            rows.splice(at..at, clip.rows.clone());
            state.inherited[slot].extend(clip.raw_tokens.clone());
            *selected = at;
            true
        }
        Command::Paste => false,
        _ => edit_rows(command, rows, selected, &indices),
    };
    if changed {
        state.checked[slot].clear();
    }
    changed
}

fn edit_rows(
    command: Command,
    rows: &mut Vec<Vec<String>>,
    selected: &mut usize,
    indices: &[usize],
) -> bool {
    if *selected >= rows.len() {
        return false;
    }
    match command {
        Command::Duplicate if rows.len() < 40 => {
            rows.insert(*selected + 1, rows[*selected].clone());
            *selected += 1;
        }
        Command::Delete if !indices.is_empty() => {
            for &index in indices.iter().rev() {
                rows.remove(index);
            }
            *selected = (*selected).min(rows.len().saturating_sub(1));
        }
        Command::MoveUp if *selected > 0 => {
            rows.swap(*selected, *selected - 1);
            *selected -= 1;
        }
        Command::MoveDown if *selected + 1 < rows.len() => {
            rows.swap(*selected, *selected + 1);
            *selected += 1;
        }
        _ => return false,
    }
    true
}

fn keyboard_event(event: &egui::Event) -> Option<Command> {
    match event {
        // Native integrations translate Ctrl/Cmd+C/V into semantic events.
        egui::Event::Copy => Some(Command::Copy),
        egui::Event::Paste(_) => Some(Command::Paste),
        egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => {
            let command = modifiers.command || modifiers.ctrl || modifiers.mac_cmd;
            if command && !modifiers.alt && !modifiers.shift {
                match key {
                    egui::Key::C => Some(Command::Copy),
                    egui::Key::V => Some(Command::Paste),
                    egui::Key::D => Some(Command::Duplicate),
                    _ => None,
                }
            } else if modifiers.alt && !command && !modifiers.shift {
                match key {
                    egui::Key::ArrowUp => Some(Command::MoveUp),
                    egui::Key::ArrowDown => Some(Command::MoveDown),
                    _ => None,
                }
            } else if modifiers.is_none() && *key == egui::Key::Delete {
                Some(Command::Delete)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn keyboard_commands(ctx: &egui::Context, row_ids: &[egui::Id]) -> Vec<Command> {
    if ctx.text_edit_focused()
        || egui::Popup::is_any_open(ctx)
        || !ctx.memory(|memory| row_ids.iter().any(|id| memory.has_focus(*id)))
    {
        return Vec::new();
    }
    ctx.input_mut(|input| {
        let mut commands = Vec::new();
        input.events.retain(|event| {
            if let Some(command) = keyboard_event(event) {
                // Some integrations supply both the key and semantic event.
                // Never double-paste (or double-copy) in that frame.
                if !matches!(command, Command::Copy | Command::Paste)
                    || !commands.contains(&command)
                {
                    commands.push(command);
                }
                false
            } else {
                true
            }
        });
        commands
    })
}

struct ListLayout {
    height: f32,
    compact: bool,
    focus_selected: bool,
    scope: egui::Id,
}
fn list(
    ui: &mut egui::Ui,
    rows: &[Vec<String>],
    event: bool,
    selected: &mut usize,
    checked: &mut BTreeSet<usize>,
    layout: ListLayout,
) -> Vec<egui::Id> {
    let ListLayout {
        height,
        compact,
        focus_selected,
        scope,
    } = layout;
    let mut row_ids = Vec::with_capacity(rows.len() * 2);
    let shortcut_hint = tr!(triggers.list_shortcuts_focus_row_ctrl_cmd);
    // The notice and responsive inspector change auto IDs in the parent layout.
    // Give the list its own stable namespace so Copy cannot drop keyboard focus.
    ui.scope_builder(egui::UiBuilder::new().scope_id(scope), |ui| {
        egui::ScrollArea::vertical()
            .id_salt(("instruction-list", event))
            .max_height(height)
            .min_scrolled_height(0.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (i, row) in rows.iter().enumerate() {
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            let mut marked = checked.contains(&i);
                            let checkbox = crate::ui_theme::check(ui, &mut marked, "")
                                .accessible_name(tr!(triggers.select_item_index, index = i + 1));
                            row_ids.push(checkbox.id);
                            if checkbox.changed() {
                                // Multi-selection must not change the inspector's current row.
                                checkbox.request_focus();
                                if marked {
                                    checked.insert(i);
                                } else {
                                    checked.remove(&i);
                                }
                            }
                            let spec = mission::schema::opcode(event, row[0].parse().unwrap_or(-1));
                            let name = spec.map_or_else(
                                || row[0].clone(),
                                |s| format!("{} · {}", s.id, crate::i18n::text(s.name)),
                            );
                            let operands = row
                                .iter()
                                .skip(2)
                                .filter(|s| !matches!(s.as_str(), "0" | "<none>"))
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(" · ");
                            let label = if compact {
                                format!("{}. {} · {}", i + 1, name, operands)
                            } else {
                                format!("{}. {}\n{}", i + 1, name, operands)
                            };
                            let button = egui::Button::new(&label).selected(*selected == i);
                            let button = if compact {
                                button.truncate()
                            } else {
                                button.wrap()
                            };
                            let response = ui
                                .add_sized(
                                    [
                                        ui.available_width(),
                                        if compact { CONTROL_HEIGHT } else { 42. },
                                    ],
                                    button,
                                )
                                .on_hover_text(format!("{label}\n\n{shortcut_hint}"))
                                .accessible_name(tr!(triggers.edit_item_index, index = i + 1));
                            row_ids.push(response.id);
                            if response.clicked() {
                                *selected = i;
                                response.request_focus();
                            } else if focus_selected && *selected == i {
                                response.request_focus();
                            } else if !focus_selected && response.has_focus() {
                                *selected = i;
                            }
                        });
                    });
                }
            });
    });
    row_ids
}

fn inspector(
    ui: &mut egui::Ui,
    rows: &mut Vec<Vec<String>>,
    event: bool,
    selected: &mut usize,
    doc: &MapDocument,
    scene: &MapScene,
    pick: &mut Option<forms::Pick>,
) -> (Option<Target>, bool) {
    let index = *selected;
    if index >= rows.len() {
        return (None, false);
    }
    let mut target = None;
    let mut structural_change = false;
    let count = rows.len();
    let mut movement = None;
    let mut duplicate = false;
    let mut remove = false;
    let row = &mut rows[index];
    ui.push_id((event, index), |ui| {
        let current = row[0].parse().unwrap_or(-1);
        let spec = mission::schema::opcode(event, current);
        let title = spec.map_or_else(
            || format!("{} {}", tr!(common.raw_id), row[0]),
            |s| format!("{} · {}", s.id, crate::i18n::text(s.name)),
        );
        if let Some(opcode) = opcode_picker(ui, event, &title, Some(current))
            && opcode != current
        {
            *row = mission::schema::row(event, opcode).unwrap();
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    index > 0,
                    egui::Button::new("↑").min_size(egui::vec2(CONTROL_HEIGHT, CONTROL_HEIGHT)),
                )
                .on_hover_text(tr!(common.move_up))
                .clicked()
            {
                movement = Some(Command::MoveUp);
            }
            if ui
                .add_enabled(
                    index + 1 < count,
                    egui::Button::new("↓").min_size(egui::vec2(CONTROL_HEIGHT, CONTROL_HEIGHT)),
                )
                .on_hover_text(tr!(common.move_down))
                .clicked()
            {
                movement = Some(Command::MoveDown);
            }
            duplicate = ui
                .add_enabled(count < 40, egui::Button::new(tr!(common.copy)))
                .clicked();
            remove = ui.button(tr!(common.remove_item)).clicked();
        });
        if let Some(spec) = mission::schema::opcode(event, row[0].parse().unwrap_or(-1)) {
            ui.small(crate::i18n::text(spec.hint));
            if row[1].parse::<i32>().ok() == Some(spec.parameter_type) {
                for parameter in spec.parameters {
                    if let Some(value) = row.get_mut(parameter.index) {
                        if forms::parameter(ui, *parameter, value, doc, scene) {
                            *pick = Some(forms::Pick {
                                key: if event { "Events" } else { "Actions" }.into(),
                                row: Some(index),
                                index: parameter.index,
                                kind: parameter.kind,
                            });
                        }
                        match parameter.kind {
                            mission::schema::ParameterKind::Reference(kind) => {
                                ui.horizontal_wrapped(|ui| {
                                    if !value.is_empty()
                                        && value != "<none>"
                                        && ui
                                            .button(tr!(common.open_referenced_definition))
                                            .clicked()
                                    {
                                        target = Some(Target::Definition(kind, value.clone()));
                                    }
                                    if inline::supported(kind)
                                        && ui
                                            .button(tr!(triggers.create_related_definition))
                                            .clicked()
                                    {
                                        target = Some(Target::Create(kind, index, parameter.index));
                                    }
                                });
                            }
                            mission::schema::ParameterKind::Waypoint { letters } => {
                                if ui.button(tr!(triggers.locate_waypoint)).clicked()
                                    && let Some(number) =
                                        mission::schema::waypoint_index(value, letters)
                                {
                                    target = Some(Target::Waypoint(number));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            } else {
                ui.colored_label(
                    crate::ui_theme::WARNING,
                    tr!(mission.parameter_type_differs_verified_schema),
                );
                if ui.button(tr!(common.reset_standard_parameters)).clicked() {
                    *row = mission::schema::row(event, spec.id).unwrap();
                }
            }
        } else {
            ui.label(tr!(mission.unknown_extension_instruction_all_original));
        }
        egui::CollapsingHeader::new(tr!(common.all_raw_fields))
            .id_salt("trigger-raw-fields")
            .show(ui, |ui| {
                for (col, token) in row.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(tr!(common.field_col, col = col));
                        ui.text_edit_singleline(token)
                            .accessible_name(tr!(common.field_col, col = col));
                    });
                }
            });
    });
    if let Some(command) = movement {
        structural_change |= edit_rows(command, rows, selected, &[index]);
    }
    if duplicate {
        structural_change |= edit_rows(Command::Duplicate, rows, selected, &[index]);
    }
    if remove {
        structural_change |= edit_rows(Command::Delete, rows, selected, &[index]);
    }
    (target, structural_change)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multi_selection_keeps_source_order_and_ignores_removed_rows() {
        assert_eq!(
            selected_indices(&BTreeSet::from([3, 1, 7]), 0, 4),
            vec![1, 3]
        );
        assert_eq!(selected_indices(&BTreeSet::new(), 2, 3), vec![2]);
        assert!(selected_indices(&BTreeSet::new(), 0, 0).is_empty());
    }
}

#[cfg(test)]
#[path = "logic/keyboard_tests.rs"]
mod keyboard_tests;
