//! Draggable component tree with sibling insertion, container drops and subtree deletion.
use super::*;

use editing::{Command, identity};
const DETAILS: &str = "map-interface-layer-details";
const LAST_SELECTION: &str = "map-interface-hierarchy-last-selection";

use panel::kind_label;

// Static Row/Column flow accepts every leaf kind, but never another container.
fn leaf_kinds() -> impl Iterator<Item = ComponentKind> {
    ComponentKind::ALL.into_iter().filter(|kind| {
        matches!(
            kind,
            ComponentKind::Button
                | ComponentKind::Text
                | ComponentKind::Image
                | ComponentKind::Bar
                | ComponentKind::List
        )
    })
}
fn expanded_id(part: &Part) -> egui::Id {
    egui::Id::unique((TREE_EXPANDED_ID, part.name.to_ascii_lowercase()))
}

pub(super) fn row_id(part: &Part) -> egui::Id {
    egui::Id::unique(("map-interface-tree-row", identity(part)))
}

pub(super) fn show(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
) -> bool {
    let mut selected = selected_part(ui.ctx()).filter(|&index| index < draft.parts.len());
    let mut action = None;
    let mut drop = None;
    let mut changed = false;

    ui.horizontal(|ui| {
        crate::ui_theme::toolbar_style(ui);
        panel::heading(ui, tr!(common.component_hierarchy));
        panel::badge(ui, draft.parts.len().to_string());
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.menu_button("⋯", |ui| {
                    let id = egui::Id::unique(DETAILS);
                    let mut details = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
                    if ui
                        .checkbox(&mut details, tr!(layout.layer_details))
                        .changed()
                    {
                        ui.ctx().data_mut(|d| d.insert_temp(id, details));
                    }
                    ui.separator();
                    if ui.button(tr!(layout.expand_all_components)).clicked() {
                        action = Some(Action::ExpandAll(true));
                        ui.close();
                    }
                    if ui.button(tr!(layout.collapse_all_components)).clicked() {
                        action = Some(Action::ExpandAll(false));
                        ui.close();
                    }
                })
                .response
                .accessible_name(tr!(layout.hierarchy_options))
                .on_hover_text(tr!(layout.expand_collapse_all_components));
                ui.menu_button("+", |ui| {
                    let parent = selected.filter(|&index| {
                        field(&draft.parts[index], "Type").is_some_and(|kind| {
                            kind.eq_ignore_ascii_case("Row") || kind.eq_ignore_ascii_case("Column")
                        })
                    });
                    let kinds = if parent.is_some() {
                        ui.label(tr!(layout.add_selected_container));
                        ComponentKind::CHILDREN.as_slice()
                    } else {
                        ui.label(tr!(layout.add_interface));
                        ComponentKind::ALL.as_slice()
                    };
                    for &kind in kinds {
                        if ui
                            .button(kind_label(kind.name()))
                            .on_hover_text(kind.name())
                            .clicked()
                        {
                            action = Some(match parent {
                                Some(parent) => Action::AddChild(parent, kind),
                                None => Action::AddRoot(kind),
                            });
                            ui.close();
                        }
                    }
                })
                .response
                .accessible_name(tr!(layout.add_component))
                .on_hover_text(tr!(layout.add_component));
            },
        );
    });
    ui.separator();
    let filter_id = egui::Id::unique(COMPONENT_FILTER_ID);
    let mut filter = ui
        .ctx()
        .data(|data| data.get_temp::<String>(filter_id))
        .unwrap_or_default();
    // TextEdit can receive the first character during this pass. Reserve and
    // render the clear control from the same snapshot so that frame cannot
    // demand an extra button's width from a resizable dock.
    let show_clear = !filter.is_empty();
    ui.horizontal(|ui| {
        let reserve = if show_clear {
            24.0 + ui.spacing().item_spacing.x
        } else {
            0.0
        };
        ui.add_sized(
            [(ui.available_width() - reserve).max(0.0), 26.0],
            egui::TextEdit::singleline(&mut filter)
                .desired_width(0.0)
                .hint_text(tr!(layout.search_name_type)),
        )
        .accessible_name(tr!(layout.search_components));
        if show_clear
            && ui
                .add_sized([24.0, 26.0], egui::Button::new("×"))
                .accessible_name(tr!(layout.clear_component_search))
                .on_hover_text(tr!(common.clear_search))
                .clicked()
        {
            filter.clear();
        }
    });
    ui.ctx()
        .data_mut(|data| data.insert_temp(filter_id, filter.clone()));
    ui.add_space(4.0);

    let selected_identity = selected.map(|index| {
        let part = &draft.parts[index];
        format!("{}:{:?}", identity(part), part.parent)
    });
    let previous_selection = ui
        .ctx()
        .data(|data| data.get_temp::<String>(egui::Id::unique(LAST_SELECTION)));
    let reveal = selected_identity != previous_selection;
    if reveal {
        let mut parent = selected.and_then(|index| draft.parts[index].parent.clone());
        let mut visited = HashSet::new();
        while let Some(index) = parent
            .as_deref()
            .and_then(|name| find_part_index(draft, name))
        {
            if !visited.insert(index) {
                break;
            }
            ui.ctx()
                .data_mut(|data| data.insert_temp(expanded_id(&draft.parts[index]), true));
            parent = draft.parts[index].parent.clone();
        }
    }
    let footer_height = 37.0;
    let tree_height = (ui.available_height() - footer_height).max(0.0);
    let mut visible_rows = Vec::new();
    let mut tree_focused = false;
    egui::ScrollArea::vertical()
        .id_salt("map-interface-component-tree")
        .auto_shrink([false, false])
        .max_height(tree_height)
        .min_scrolled_height(0.0)
        .show(ui, |ui| {
            let root = ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 26.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(
                        egui::RichText::new(tr!(layout.interface_root))
                            .small()
                            .color(crate::ui_theme::MUTED),
                    );
                },
            );
            drop_zone(ui, draft, root.response.rect, DropTarget::Root, &mut drop);
            if draft.parts.is_empty() {
                ui.add(egui::Label::new(tr!(layout.no_components_yet_use_add_component)).wrap());
                return;
            }
            let mut visited = HashSet::new();
            let images = art_preview::Images::new(ui.ctx(), resources);
            for root in &draft.roots {
                if let Some(index) = find_part_index(draft, root) {
                    branch(
                        ui,
                        images,
                        draft,
                        index,
                        0,
                        filter.trim(),
                        &mut selected,
                        &mut action,
                        &mut drop,
                        &mut visited,
                        &mut visible_rows,
                        &mut tree_focused,
                        reveal,
                    );
                }
            }
            if visible_rows.is_empty() {
                ui.label(tr!(layout.no_matching_components));
            }
            // The unused viewport is a root drop target, not scrollable content.
            // Keep the empty drop target out of scroll content measurements.
            let blank = egui::Rect::from_min_max(
                egui::pos2(
                    ui.max_rect().left(),
                    ui.cursor().top().min(ui.clip_rect().bottom()),
                ),
                egui::pos2(ui.max_rect().right(), ui.clip_rect().bottom()),
            );
            let blank = ui.interact(
                blank,
                egui::Id::unique("map-interface-tree-root-drop"),
                egui::Sense::hover(),
            );
            drop_zone(ui, draft, blank.rect, DropTarget::Root, &mut drop);
            // Keep a long tree reachable while carrying an item near its edges.
            if (egui::DragAndDrop::has_payload_of_type::<TreePayload>(ui.ctx())
                || egui::DragAndDrop::has_payload_of_type::<ComponentKind>(ui.ctx()))
                && let Some(pos) = ui
                    .ctx()
                    .pointer_hover_pos()
                    .filter(|pos| ui.clip_rect().contains(*pos))
            {
                let clip = ui.clip_rect();
                let dy = if pos.y < clip.top() + 24.0 {
                    -10.0
                } else if pos.y > clip.bottom() - 24.0 {
                    10.0
                } else {
                    0.0
                };
                if dy != 0.0 {
                    ui.scroll_with_delta(egui::vec2(0.0, -dy));
                    ui.ctx().request_repaint();
                }
            }
        });
    ui.separator();
    ui.horizontal(|ui| {
        let count = editing::indices(ui.ctx(), draft).len();
        ui.label(
            egui::RichText::new(tr!(layout.selected_count, count = count))
                .small()
                .color(crate::ui_theme::MUTED),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for (column, label, name, hint) in [
                (
                    0,
                    tr!(common.copy),
                    tr!(layout.duplicate_component),
                    tr!(layout.duplicate_component_children_ctrl_d),
                ),
                (
                    1,
                    tr!(common.delete),
                    tr!(layout.delete_component),
                    tr!(layout.delete_component_confirm_children_del),
                ),
            ] {
                if ui
                    .add_enabled_ui(selected.is_some(), |ui| {
                        ui.add_sized([42.0, 26.0], egui::Button::new(label).truncate())
                    })
                    .inner
                    .accessible_name(name)
                    .on_hover_text(hint)
                    .clicked()
                {
                    action = Some(Action::Edit(if column == 0 {
                        Command::Duplicate
                    } else {
                        Command::Delete
                    }));
                }
            }
        });
    });
    if action.is_none()
        && let Some((source, target)) = drop
        && let Some(index) = apply_drop(draft, &source, target)
    {
        selected = Some(index);
        set_selected_part(ui.ctx(), selected);
        changed = true;
        ui.ctx().request_repaint();
    }

    let in_panel = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|p| ui.max_rect().contains(p));
    if action.is_none()
        && (tree_focused || in_panel)
        && editing::accept_shortcuts(ui)
        && editing::indices(ui.ctx(), draft).len() == 1
    {
        ui.ctx().input_mut(|input| {
            if input.consume_key(egui::Modifiers::ALT, egui::Key::ArrowUp) {
                action = selected.map(|index| Action::Move(index, -1));
            } else if input.consume_key(egui::Modifiers::ALT, egui::Key::ArrowDown) {
                action = selected.map(|index| Action::Move(index, 1));
            }
        });
    }
    match action {
        Some(Action::Edit(command)) => {
            let art = PreviewArt::read(ui.ctx(), draft, resources);
            changed |= editing::run(ui.ctx(), draft, command, &art);
        }
        Some(Action::Select(index)) => editing::click(ui.ctx(), draft, index, Some(&visible_rows)),
        Some(Action::AddRoot(kind)) => {
            changed |= palette::insert(ui.ctx(), draft, kind, None, None);
        }
        Some(Action::AddChild(parent, kind)) => {
            let id = expanded_id(&draft.parts[parent]);
            ui.ctx().data_mut(|data| data.insert_temp(id, true));
            changed |= palette::insert(ui.ctx(), draft, kind, Some(parent), None);
        }
        Some(Action::Move(index, offset)) => {
            if let Some(index) = move_sibling(draft, index, offset) {
                set_selected_part(ui.ctx(), Some(index));
                changed = true;
            }
        }
        Some(Action::ExpandAll(expanded)) => {
            ui.ctx().data_mut(|data| {
                data.insert_temp(egui::Id::unique(TREE_EXPANDED_ID), expanded);
                for part in &draft.parts {
                    data.insert_temp(expanded_id(part), expanded);
                }
            });
        }
        None => {}
    }
    // Remember what was rendered, so external selection and new nodes reveal next frame.
    ui.ctx().data_mut(|data| {
        let id = egui::Id::unique(LAST_SELECTION);
        if changed {
            data.remove::<String>(id);
        } else if let Some(name) = selected_identity {
            data.insert_temp(id, name);
        } else {
            data.remove::<String>(id);
        }
    });
    if changed {
        ui.ctx().request_repaint();
    }
    changed
}

#[allow(clippy::too_many_arguments)]
fn branch(
    ui: &mut egui::Ui,
    images: art_preview::Images<'_>,
    draft: &Draft,
    index: usize,
    depth: usize,
    filter: &str,
    selected: &mut Option<usize>,
    action: &mut Option<Action>,
    drop: &mut Option<(String, DropTarget)>,
    visited: &mut HashSet<usize>,
    visible_rows: &mut Vec<usize>,
    tree_focused: &mut bool,
    reveal: bool,
) {
    if !visited.insert(index) || !matches_filter(draft, index, filter, &mut HashSet::new()) {
        return;
    }
    let part = &draft.parts[index];
    let kind = field(part, "Type").unwrap_or("Text");
    let group = kind.eq_ignore_ascii_case("Row") || kind.eq_ignore_ascii_case("Column");
    let expanded = !filter.is_empty()
        || ui.ctx().data(|data| {
            data.get_temp::<bool>(expanded_id(part)).unwrap_or_else(|| {
                data.get_temp::<bool>(egui::Id::unique(TREE_EXPANDED_ID))
                    .unwrap_or(true)
            })
        });
    let details = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(egui::Id::unique(DETAILS)))
        .unwrap_or(false);
    let height = if details { 40. } else { 28. };
    visible_rows.push(index);
    ui.push_id(identity(part), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.add_space((depth as f32 * 18.0).min(72.0));
            if group {
                if ui
                    .add_sized(
                        [19.0, height],
                        egui::Button::new(if expanded { "⌄" } else { "›" }).frame(false),
                    )
                    .accessible_name(format!(
                        "{} {}",
                        if expanded {
                            tr!(layout.collapse_component)
                        } else {
                            tr!(layout.expand_component)
                        },
                        part.name
                    ))
                    .clicked()
                {
                    ui.ctx()
                        .data_mut(|data| data.insert_temp(expanded_id(part), !expanded));
                }
            } else {
                ui.add_space(19.0);
            }
            let title = panel::summary(part);
            let active =
                *selected == Some(index) || editing::indices(ui.ctx(), draft).contains(&index);
            let response = ui
                .add_sized(
                    [ui.available_width().max(0.0), height],
                    egui::Button::selectable(active, "").sense(egui::Sense::click_and_drag()),
                )
                .accessible_name(format!("{} {}", tr!(layout.select_component), part.name))
                .on_hover_text(format!(
                    "{} · {}\n{}",
                    part.name,
                    title,
                    tr!(layout.focus_help)
                ))
                .on_hover_cursor(egui::CursorIcon::Grab);
            let rect = response.rect;
            if !active
                && !ui.input(|i| i.pointer.any_down())
                && ui
                    .ctx()
                    .interaction_snapshot(|state| state.hovered.contains(&renderer::part_id(index)))
            {
                ui.painter()
                    .rect_filled(rect, 2., crate::ui_theme::ACCENT.gamma_multiply(0.14));
                ui.painter().rect_stroke(
                    rect,
                    2.,
                    egui::Stroke::new(1., crate::ui_theme::ACCENT),
                    egui::StrokeKind::Inside,
                );
            }
            let center = egui::pos2(rect.left() + 15., rect.center().y);
            if !kind.eq_ignore_ascii_case("Image") || !images.thumbnail(ui.painter(), center, part)
            {
                panel::icon(ui.painter(), center, kind);
            }
            let name = if part.name.is_empty() {
                tr!(layout.unnamed_component)
            } else {
                &part.name
            };
            let description = if group {
                part.children.len().to_string()
            } else {
                ["Label", "Art", "Value"]
                    .iter()
                    .find_map(|key| field(part, key).filter(|s| !s.is_empty()))
                    .unwrap_or_default()
                    .to_owned()
            };
            let text_left = rect.left() + 31.;
            let right = rect.right() - 6.;
            let name_width = ui
                .painter()
                .layout_no_wrap(
                    name.to_owned(),
                    egui::FontId::proportional(13.),
                    crate::ui_theme::TEXT,
                )
                .size()
                .x;
            let y = if details { 3. } else { 6. };
            panel::clipped_text(
                ui.painter(),
                egui::Rect::from_min_max(
                    egui::pos2(text_left, rect.top() + y),
                    egui::pos2(right, rect.top() + y + 19.),
                ),
                name,
                13.,
                crate::ui_theme::TEXT,
            );
            if details {
                panel::clipped_text(
                    ui.painter(),
                    egui::Rect::from_min_max(
                        egui::pos2(text_left, rect.top() + 22.),
                        rect.max - egui::vec2(6., 1.),
                    ),
                    title,
                    11.,
                    crate::ui_theme::MUTED,
                );
            } else if !description.is_empty() && text_left + name_width + 28. < right {
                let clip = egui::Rect::from_min_max(
                    egui::pos2(text_left + name_width + 12., rect.top()),
                    rect.max,
                );
                ui.painter_at(clip).text(
                    egui::pos2(right, rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    description,
                    egui::FontId::proportional(11.),
                    crate::ui_theme::MUTED,
                );
            }
            if active {
                ui.painter().vline(
                    rect.left() + 1.,
                    rect.y_range(),
                    egui::Stroke::new(2., crate::ui_theme::ACCENT),
                );
            }
            if depth > 0 {
                let x = ui.max_rect().left() + (depth as f32 - 1.0) * 18.0 + 9.0;
                let y = response.rect.center().y;
                let stroke =
                    egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color);
                let bottom = if next_sibling(draft, index).is_some() {
                    response.rect.bottom() + ui.spacing().item_spacing.y / 2.0
                } else {
                    y
                };
                ui.painter().vline(
                    x,
                    response.rect.top() - ui.spacing().item_spacing.y / 2.0..=bottom,
                    stroke,
                );
                ui.painter()
                    .hline(x..=response.rect.left() - 3.0, y, stroke);
            }
            *tree_focused |= response.has_focus();
            response.dnd_set_drag_payload(TreePayload(identity(part)));
            if response.drag_started() {
                // A drag does not count as a click: explicitly leave the search
                // field so drop edits commit and tree shortcuts own the focus.
                response.request_focus();
            }
            if response.double_clicked() && ui.input(|i| i.modifiers.is_none()) {
                canvas::request_focus(ui.ctx());
            }
            if response.clicked() {
                *action = Some(Action::Select(index));
            } else if response.drag_started()
                || (response.secondary_clicked()
                    && !editing::indices(ui.ctx(), draft).contains(&index))
            {
                *selected = Some(index);
                set_selected_part(ui.ctx(), *selected);
            }
            if reveal && *selected == Some(index) && !ui.clip_rect().contains_rect(response.rect) {
                response.scroll_to_me(Some(egui::Align::Center));
            }
            let row_rect = egui::Rect::from_min_max(
                egui::pos2(ui.max_rect().left(), response.rect.top()),
                response.rect.max,
            );
            let row = ui.interact(row_rect, row_id(part), egui::Sense::hover());
            if let Some(kind) = egui::DragAndDrop::payload::<ComponentKind>(ui.ctx())
                && ui.rect_contains_pointer(row.rect.intersect(ui.clip_rect()))
            {
                if group && ComponentKind::CHILDREN.contains(&kind) && draft.parts.len() < 512 {
                    ui.painter().rect_stroke(
                        row.rect,
                        3.,
                        egui::Stroke::new(2., crate::ui_theme::ACCENT),
                        egui::StrokeKind::Inside,
                    );
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
                    if ui.input(|i| i.pointer.primary_released()) {
                        *action = Some(Action::AddChild(index, *kind));
                        egui::DragAndDrop::clear_payload(ui.ctx());
                    }
                } else {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
                }
            } else if let Some(pos) = ui.ctx().pointer_hover_pos() {
                let target =
                    if group && pos.y > row.rect.top() + 7.0 && pos.y < row.rect.bottom() - 7.0 {
                        DropTarget::Inside(index)
                    } else if pos.y < row.rect.center().y {
                        DropTarget::Before(index)
                    } else {
                        DropTarget::After(index)
                    };
                drop_zone(ui, draft, row.rect, target, drop);
            }
            response.context_menu(|ui| {
                if group {
                    ui.menu_button(tr!(layout.add_child_component), |ui| {
                        for kind in leaf_kinds() {
                            if ui.button(kind_label(kind.name())).clicked() {
                                *action = Some(Action::AddChild(index, kind));
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                }
                if editing::indices(ui.ctx(), draft).len() == 1 {
                    for (label, enabled, offset) in [
                        (
                            tr!(layout.move_component_up),
                            previous_sibling(draft, index).is_some(),
                            -1,
                        ),
                        (
                            tr!(layout.move_component_down),
                            next_sibling(draft, index).is_some(),
                            1,
                        ),
                    ] {
                        if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                            *action = Some(Action::Move(index, offset));
                            ui.close();
                        }
                    }
                    ui.separator();
                }
                if let Some(command) = editing::command_menu(ui, draft) {
                    *action = Some(Action::Edit(command));
                }
            });
        });
    });
    if group && expanded && depth < 16 {
        for child in &part.children {
            if let Some(index) = find_part_index(draft, child) {
                branch(
                    ui,
                    images,
                    draft,
                    index,
                    depth + 1,
                    filter,
                    selected,
                    action,
                    drop,
                    visited,
                    visible_rows,
                    tree_focused,
                    reveal,
                );
            }
        }
    }
}

fn matches_filter(draft: &Draft, index: usize, filter: &str, seen: &mut HashSet<usize>) -> bool {
    if filter.is_empty() {
        return true;
    }
    let needle = filter.to_lowercase();
    let mut pending = vec![index];
    while let Some(index) = pending.pop() {
        if !seen.insert(index) {
            continue;
        }
        let part = &draft.parts[index];
        let kind = field(part, "Type").unwrap_or("");
        if part.name.to_lowercase().contains(&needle)
            || kind.to_lowercase().contains(&needle)
            || kind_label(kind).to_lowercase().contains(&needle)
            || ["Label", "Art", "Value"].iter().any(|key| {
                field(part, key).is_some_and(|value| value.to_lowercase().contains(&needle))
            })
        {
            return true;
        }
        pending.extend(
            part.children
                .iter()
                .filter_map(|name| find_part_index(draft, name)),
        );
    }
    false
}

pub(super) fn delete_part(draft: &mut Draft, index: usize) -> Option<usize> {
    let part = draft.parts.get(index)?;
    let fallback = [
        next_sibling(draft, index),
        previous_sibling(draft, index),
        part.parent
            .as_deref()
            .and_then(|name| find_part_index(draft, name)),
    ]
    .into_iter()
    .flatten()
    .map(|index| identity(&draft.parts[index]))
    .collect::<Vec<_>>();
    remove_part(draft, index);
    reorder_parts(draft);
    fallback
        .into_iter()
        .find_map(|name| draft.parts.iter().position(|part| identity(part) == name))
        .or_else(|| {
            (!draft.parts.is_empty()).then_some(index.min(draft.parts.len().saturating_sub(1)))
        })
}

#[derive(Clone)]
struct TreePayload(String);

#[derive(Clone, Copy, Debug)]
pub(super) enum DropTarget {
    Before(usize),
    After(usize),
    Inside(usize),
    Root,
}

impl DropTarget {
    fn parent(self, draft: &Draft) -> Option<usize> {
        match self {
            Self::Inside(index) => Some(index),
            Self::Before(index) | Self::After(index) => draft.parts[index]
                .parent
                .as_deref()
                .and_then(|name| find_part_index(draft, name)),
            Self::Root => None,
        }
    }
}

fn drop_zone(
    ui: &mut egui::Ui,
    draft: &Draft,
    rect: egui::Rect,
    target: DropTarget,
    drop: &mut Option<(String, DropTarget)>,
) {
    let gap = ui.spacing().item_spacing.y / 2.0;
    let hit_rect = if matches!(target, DropTarget::Before(_) | DropTarget::After(_)) {
        rect.expand2(egui::vec2(0.0, gap))
    } else {
        rect
    };
    if !ui.rect_contains_pointer(hit_rect.intersect(ui.clip_rect())) {
        return;
    }
    let Some(payload) = egui::DragAndDrop::payload::<TreePayload>(ui.ctx()) else {
        return;
    };
    let Some(source) = find_part_index(draft, &payload.0) else {
        return;
    };
    let same = matches!(target, DropTarget::Before(i) | DropTarget::After(i) | DropTarget::Inside(i) if i == source);
    if same || !inspector::can_move_to_parent(draft, source, target.parent(draft)) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
        return;
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let color = crate::ui_theme::ACCENT;
    match target {
        DropTarget::Before(_) | DropTarget::After(_) => {
            let y = if matches!(target, DropTarget::Before(_)) {
                rect.top() - gap
            } else {
                rect.bottom() + gap
            };
            let left = rect.left()
                + if target.parent(draft).is_some() {
                    34.0
                } else {
                    22.0
                };
            ui.painter()
                .hline(left..=rect.right(), y, egui::Stroke::new(2.0, color));
            ui.painter().circle_filled(egui::pos2(left, y), 3.0, color);
        }
        DropTarget::Inside(index) => {
            ui.painter().rect_stroke(
                rect,
                3.0,
                egui::Stroke::new(2.0, color),
                egui::StrokeKind::Inside,
            );
            // Expanding on hover exposes the insertion slots without a second click.
            ui.ctx()
                .data_mut(|data| data.insert_temp(expanded_id(&draft.parts[index]), true));
            ui.ctx().request_repaint();
        }
        DropTarget::Root => {
            ui.painter().rect_stroke(
                rect,
                3.0,
                egui::Stroke::new(1.0, color),
                egui::StrokeKind::Inside,
            );
        }
    }
    if ui.input(|input| input.pointer.primary_released()) {
        *drop = Some((payload.0.clone(), target));
        egui::DragAndDrop::clear_payload(ui.ctx());
    }
}

/// Commit only on release. Resolve identities before reordering the flat storage,
/// and compare complete sibling lists so adjacent/self drops create no history.
pub(super) fn apply_drop(draft: &mut Draft, source: &str, target: DropTarget) -> Option<usize> {
    let index = find_part_index(draft, source)?;
    if matches!(target, DropTarget::Before(i) | DropTarget::After(i) | DropTarget::Inside(i) if i == index)
    {
        return None;
    }
    let parent = target.parent(draft);
    if !inspector::can_move_to_parent(draft, index, parent) {
        return None;
    }
    let part = &draft.parts[index];
    let reference = part
        .source_name
        .clone()
        .unwrap_or_else(|| part.name.clone());
    let matches = |name: &String| {
        name.eq_ignore_ascii_case(&part.name)
            || part
                .source_name
                .as_deref()
                .is_some_and(|source| name.eq_ignore_ascii_case(source))
    };
    let old_parent = part
        .parent
        .as_deref()
        .and_then(|name| find_part_index(draft, name));
    let old_order = parent.map_or(&draft.roots, |p| &draft.parts[p].children);
    let mut order: Vec<_> = old_order
        .iter()
        .filter(|name| !matches(name))
        .cloned()
        .collect();
    let position = match target {
        DropTarget::Before(i) | DropTarget::After(i) => {
            sibling_index(&order, &draft.parts[i])?
                + usize::from(matches!(target, DropTarget::After(_)))
        }
        _ => order.len(),
    };
    order.insert(position, reference);
    if old_parent == parent && order == *old_order {
        return None;
    }
    let new_parent = parent.map(|p| {
        draft.parts[p]
            .source_name
            .clone()
            .unwrap_or_else(|| draft.parts[p].name.clone())
    });
    let identity = identity(part);
    let mut previous = sibling_order_mut(draft, index)?.clone();
    previous.retain(|name| find_part_index(draft, name) != Some(index));
    *sibling_order_mut(draft, index)? = previous;
    if let Some(parent) = parent {
        draft.parts[parent].children = order;
    } else {
        draft.roots = order;
    }
    draft.parts[index].parent = new_parent;
    reorder_parts(draft);
    draft
        .parts
        .iter()
        .position(|part| self::identity(part) == identity)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Draft {
        let mut draft = Draft::default();
        let leaf = add_part(&mut draft, None, ComponentKind::Text);
        draft.parts[leaf].name = "Renamed".into();
        draft.parts[leaf].source_name = Some("Part1".into());
        let first = add_part(&mut draft, None, ComponentKind::Row);
        add_part(&mut draft, Some(first), ComponentKind::Text);
        add_part(&mut draft, None, ComponentKind::Column);
        draft.validate().unwrap();
        draft
    }

    #[test]
    fn drops_between_containers_preserve_renamed_references_and_fields() {
        let mut draft = fixture();
        let original = draft.parts[0].clone();
        let first = find_part_index(&draft, "Part2").unwrap();
        apply_drop(&mut draft, "Part1", DropTarget::Inside(first)).unwrap();
        let second = find_part_index(&draft, "Part4").unwrap();
        apply_drop(&mut draft, "Renamed", DropTarget::Inside(second)).unwrap();
        draft.validate().unwrap();
        let renamed = &draft.parts[find_part_index(&draft, "Part1").unwrap()];
        assert_eq!(renamed.parent.as_deref(), Some("Part4"));
        assert_eq!(renamed.source_name, original.source_name);
        assert_eq!(renamed.fields, original.fields);
        assert_eq!(
            draft.parts[find_part_index(&draft, "Part2").unwrap()].children,
            ["Part3"]
        );
        assert_eq!(
            draft.parts[find_part_index(&draft, "Part4").unwrap()].children,
            ["Part1"]
        );
        apply_drop(&mut draft, "Part1", DropTarget::Root).unwrap();
        draft.validate().unwrap();
        assert_eq!(draft.roots, ["Part2", "Part4", "Part1"]);
        let before = draft.clone();
        assert!(apply_drop(&mut draft, "Part1", DropTarget::Root).is_none());
        assert_eq!(draft, before);
    }

    #[test]
    fn drops_reject_nested_containers_descendants_and_self_without_mutation() {
        let mut draft = fixture();
        let first = find_part_index(&draft, "Part2").unwrap();
        let child = find_part_index(&draft, "Part3").unwrap();
        let second = find_part_index(&draft, "Part4").unwrap();
        let before = draft.clone();
        for (source, target) in [
            ("Part2", DropTarget::Inside(second)),
            ("Part4", DropTarget::Inside(first)),
            ("Part2", DropTarget::Before(child)),
            ("Part2", DropTarget::Inside(first)),
            ("Part2", DropTarget::After(first)),
            ("Part1", DropTarget::Before(0)),
        ] {
            assert!(apply_drop(&mut draft, source, target).is_none());
            assert_eq!(draft, before);
        }
    }
}
