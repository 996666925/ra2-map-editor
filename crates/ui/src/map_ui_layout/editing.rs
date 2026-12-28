//! Shared selection and editing commands for the tree, canvas and inspector.
use super::*;

const SELECTION: &str = "map-interface-selection";

#[cfg(test)]
mod tests;
const CLIPBOARD: &str = "map-interface-clipboard";
const DELETE_REQUEST: &str = "map-interface-hierarchy-delete-request";
const MESSAGE: &str = "map-interface-edit-message";

pub(super) fn identity(part: &Part) -> String {
    part.source_name
        .as_deref()
        .unwrap_or(&part.name)
        .to_ascii_lowercase()
}

// The draft's flat order only changes on structural edits. Such commands select
// their result explicitly. Undo/redo remap every surviving item by name.
pub(super) fn clear(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<Vec<usize>>(egui::Id::unique(SELECTION)));
}

pub(super) fn indices(ctx: &egui::Context, draft: &Draft) -> Vec<usize> {
    let mut out = ctx
        .data(|data| data.get_temp::<Vec<usize>>(egui::Id::unique(SELECTION)))
        .unwrap_or_else(|| selected_part(ctx).into_iter().collect());
    out.retain(|&index| index < draft.parts.len());
    out
}

pub(super) fn select(ctx: &egui::Context, draft: &Draft, indices: &[usize]) {
    let mut seen = HashSet::new();
    let unique: Vec<_> = indices
        .iter()
        .copied()
        .filter(|&index| index < draft.parts.len() && seen.insert(index))
        .collect();
    set_selected_part(ctx, unique.last().copied());
    if unique.len() > 1 {
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique(SELECTION), unique));
    }
    ctx.request_repaint();
}

pub(super) fn click(ctx: &egui::Context, draft: &Draft, index: usize, visible: Option<&[usize]>) {
    let modifiers = ctx.input(|input| input.modifiers);
    let mut selected = indices(ctx, draft);
    if modifiers.shift
        && let Some(rows) = visible
        && let Some(a) = rows.iter().position(|&i| Some(i) == selected_part(ctx))
        && let Some(b) = rows.iter().position(|&i| i == index)
    {
        if !modifiers.command && !modifiers.ctrl {
            selected.clear();
        }
        selected.extend_from_slice(&rows[a.min(b)..=a.max(b)]);
        selected.retain(|&i| i != index);
        selected.push(index);
    } else if modifiers.command || modifiers.ctrl || modifiers.shift {
        if let Some(at) = selected.iter().position(|item| *item == index) {
            selected.remove(at);
        } else {
            selected.push(index);
        }
    } else {
        selected = vec![index];
    }
    select(ctx, draft, &selected);
}

/// A selected container owns its selected descendants for copy/delete/move.
pub(super) fn top_level(draft: &Draft, selected: &[usize]) -> Vec<usize> {
    selected
        .iter()
        .copied()
        .filter(|index| {
            let mut parent = draft.parts[*index].parent.as_deref();
            let mut visited = HashSet::new();
            while let Some(at) = parent.and_then(|name| find_part_index(draft, name)) {
                if selected.contains(&at) {
                    return false;
                }
                if !visited.insert(at) {
                    break;
                }
                parent = draft.parts[at].parent.as_deref();
            }
            true
        })
        .collect()
}

#[derive(Clone, Copy)]
pub(super) enum Command {
    Copy,
    Cut,
    Paste,
    Duplicate,
    Delete,
    SelectAll,
}

pub(super) fn report(ctx: &egui::Context, result: anyhow::Result<()>) -> bool {
    let ok = result.is_ok();
    ctx.data_mut(|data| {
        let id = egui::Id::unique(MESSAGE);
        if let Err(error) = result {
            data.insert_temp(id, error.to_string());
        } else {
            data.remove::<String>(id);
        }
    });
    ok
}

pub(super) fn message(ui: &mut egui::Ui) {
    if let Some(message) = ui
        .ctx()
        .data(|data| data.get_temp::<String>(egui::Id::unique(MESSAGE)))
    {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(crate::ui_theme::ERROR, message);
            if ui.small_button("×").clicked() {
                ui.ctx()
                    .data_mut(|data| data.remove::<String>(egui::Id::unique(MESSAGE)));
            }
        });
    }
}

fn copied(
    draft: &Draft,
    selected: &[usize],
    art: &PreviewArt,
    screen: egui::Vec2,
) -> anyhow::Result<Draft> {
    let roots = top_level(draft, selected);
    let mut out = Draft::default();
    let mut pending = roots.clone();
    let mut seen = HashSet::new();
    while let Some(index) = pending.pop() {
        if !seen.insert(index) {
            continue;
        }
        let mut part = draft.parts[index].clone();
        pending.extend(
            part.children
                .iter()
                .filter_map(|child| find_part_index(draft, child)),
        );
        if roots.contains(&index) {
            out.roots.push(part.name.clone());
            if part.parent.take().is_some() {
                let rect = art.component_rect(draft, index, screen)?;
                for (key, value) in [
                    ("Hold", "TopLeft".to_owned()),
                    ("X", (rect.min.x as i32).to_string()),
                    ("Y", (rect.min.y as i32).to_string()),
                ] {
                    *field_mut_or_insert(&mut part, key, "") = value;
                }
            }
        }
        out.parts.push(part);
    }
    // Match draw order, regardless of the order in which the user selected nodes.
    out.roots = draft
        .parts
        .iter()
        .filter(|part| out.roots.contains(&part.name))
        .map(|part| part.name.clone())
        .collect();
    reorder_parts(&mut out);
    Ok(out)
}

fn paste(draft: &mut Draft, clipboard: &Draft, offset: f32) -> anyhow::Result<Vec<usize>> {
    anyhow::ensure!(
        draft.parts.len() + clipboard.parts.len() <= 512,
        "{}",
        tr!(layout.component_limit)
    );
    let mut next = draft.clone();
    let mut mapping = Vec::new();
    for part in &clipboard.parts {
        let name = next_name(&next);
        mapping.push((identity(part), name.clone()));
        next.parts.push(Part {
            name,
            source_name: None,
            ..part.clone()
        });
    }
    let mapped = |name: &str| -> Option<String> {
        let index = find_part_index(clipboard, name)?;
        mapping
            .iter()
            .find(|(old, _)| *old == identity(&clipboard.parts[index]))
            .map(|(_, new)| new.clone())
    };
    let mut roots = Vec::new();
    for original in &clipboard.parts {
        let name = mapped(&original.name).context("Missing copied component")?;
        let index = find_part_index(&next, &name).unwrap();
        let part = &mut next.parts[index];
        part.children = original
            .children
            .iter()
            .filter_map(|child| mapped(child))
            .collect();
        part.parent = original.parent.as_deref().and_then(mapped);
        if part.parent.is_none() {
            renderer::semantic_drag(part, egui::vec2(offset, offset), None)?;
            roots.push(name);
        }
    }
    next.roots
        .extend(clipboard.roots.iter().filter_map(|name| mapped(name)));
    reorder_parts(&mut next);
    next.validate()?;
    let selected = roots
        .iter()
        .filter_map(|name| find_part_index(&next, name))
        .collect();
    *draft = next;
    Ok(selected)
}

pub(super) fn run(
    ctx: &egui::Context,
    draft: &mut Draft,
    command: Command,
    art: &PreviewArt,
) -> bool {
    let selected = indices(ctx, draft);
    if matches!(command, Command::SelectAll) {
        select(ctx, draft, &(0..draft.parts.len()).collect::<Vec<_>>());
        return false;
    }
    if matches!(command, Command::Delete) {
        if selected.is_empty() {
            return false;
        }
        let targets = top_level(draft, &selected);
        if selected.len() == 1 && draft.parts[selected[0]].children.is_empty() {
            set_selected_part(ctx, hierarchy::delete_part(draft, selected[0]));
            return true;
        }
        let names: Vec<_> = targets.iter().map(|&i| identity(&draft.parts[i])).collect();
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique(DELETE_REQUEST), names));
        ctx.request_repaint();
        return false;
    }
    let mut changed = false;
    let result = (|| -> anyhow::Result<()> {
        if matches!(command, Command::Copy | Command::Cut | Command::Duplicate) {
            if selected.is_empty() {
                return Ok(());
            }
            let clipboard = copied(draft, &selected, art, canvas::screen_size(ctx))?;
            if matches!(command, Command::Duplicate) {
                anyhow::ensure!(
                    draft.parts.len() + clipboard.parts.len() <= 512,
                    "{}",
                    tr!(layout.component_limit)
                );
                let names: Vec<_> = top_level(draft, &selected)
                    .iter()
                    .map(|index| draft.parts[*index].name.clone())
                    .collect();
                let mut next = draft.clone();
                let mut copies = Vec::new();
                for name in names {
                    let index =
                        find_part_index(&next, &name).context("Missing selected component")?;
                    let copy = duplicate_part(&mut next, index)
                        .context("Unable to duplicate component")?;
                    if next.parts[copy].parent.is_none() {
                        renderer::semantic_drag(&mut next.parts[copy], egui::vec2(16., 16.), None)?;
                    }
                    copies.push(next.parts[copy].name.clone());
                }
                next.validate()?;
                *draft = next;
                let copies: Vec<_> = copies
                    .iter()
                    .filter_map(|name| find_part_index(draft, name))
                    .collect();
                select(ctx, draft, &copies);
                changed = true;
                return Ok(());
            }
            ctx.data_mut(|data| data.insert_temp(egui::Id::unique(CLIPBOARD), clipboard));
        }
        if matches!(command, Command::Cut) && !selected.is_empty() {
            remove_selected(ctx, draft, &top_level(draft, &selected));
            changed = true;
        }
        if matches!(command, Command::Paste)
            && let Some(clipboard) =
                ctx.data(|data| data.get_temp::<Draft>(egui::Id::unique(CLIPBOARD)))
        {
            let selected = paste(draft, &clipboard, 16.)?;
            select(ctx, draft, &selected);
            changed = true;
        }
        Ok(())
    })();
    report(ctx, result);
    changed
}

pub(super) fn confirm_delete(ctx: &egui::Context, draft: &mut Draft) {
    let id = egui::Id::unique(DELETE_REQUEST);
    let Some(names) = ctx.data(|data| data.get_temp::<Vec<String>>(id)) else {
        return;
    };
    let selected = indices(ctx, draft);
    let roots = top_level(draft, &selected);
    if roots.is_empty() || !roots.iter().map(|&i| identity(&draft.parts[i])).eq(names) {
        ctx.data_mut(|data| data.remove::<Vec<String>>(id));
        return;
    }
    let mut confirm = false;
    let mut cancel = false;
    crate::ui_theme::modal(ctx, "map-interface-delete-confirm", |ui| {
        ui.set_width(300.);
        ui.strong(tr!(layout.delete_selection));
        let targets = roots
            .iter()
            .map(|&i| draft.parts[i].name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        ui.add(egui::Label::new(format!("{} {}", tr!(layout.delete_subtree), targets)).truncate())
            .on_hover_text(targets);
        crate::ui_theme::dialog_footer(ui, |ui| {
            crate::ui_theme::right_to_left(ui, |ui| {
                confirm = ui
                    .add(crate::ui_theme::danger(tr!(layout.confirm_deletion)))
                    .accessible_name(tr!(layout.confirm_subtree_deletion))
                    .clicked();
                cancel = ui
                    .button(tr!(common.cancel))
                    .accessible_name(tr!(layout.cancel_component_deletion))
                    .clicked();
            });
        });
    });
    if confirm {
        if roots.len() == 1 {
            set_selected_part(ctx, hierarchy::delete_part(draft, roots[0]));
        } else {
            remove_selected(ctx, draft, &roots);
        }
    }
    if confirm
        || cancel
        || ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        ctx.data_mut(|data| data.remove::<Vec<String>>(id));
        ctx.request_repaint();
    }
}

fn remove_selected(ctx: &egui::Context, draft: &mut Draft, roots: &[usize]) {
    let names: Vec<_> = roots.iter().map(|&i| identity(&draft.parts[i])).collect();
    for name in names {
        if let Some(index) = find_part_index(draft, &name) {
            remove_part(draft, index);
        }
    }
    set_selected_part(ctx, None);
}

pub(super) fn accept_shortcuts(ui: &egui::Ui) -> bool {
    let ctx = ui.ctx();
    ui.is_enabled()
        && !ctx.text_edit_focused()
        && !modal_open(ctx)
        && !egui::Popup::is_any_open(ctx)
        && !ctx.input(|i| i.pointer.any_down())
        && !view::Configuration::read(ctx).preview_only
}

pub(super) fn shortcut(ctx: &egui::Context) -> Option<Command> {
    ctx.input_mut(|input| {
        for (key, command) in [
            (egui::Key::C, Command::Copy),
            (egui::Key::X, Command::Cut),
            (egui::Key::V, Command::Paste),
            (egui::Key::D, Command::Duplicate),
            (egui::Key::A, Command::SelectAll),
        ] {
            if input.consume_key(egui::Modifiers::COMMAND, key) {
                return Some(command);
            }
        }
        if input.consume_key(egui::Modifiers::NONE, egui::Key::Delete) {
            return Some(Command::Delete);
        }
        // Native integrations may send clipboard events instead of key presses.
        input.events.iter().find_map(|event| match event {
            egui::Event::Copy => Some(Command::Copy),
            egui::Event::Cut => Some(Command::Cut),
            egui::Event::Paste(_) => Some(Command::Paste),
            _ => None,
        })
    })
}

pub(super) fn menu(ui: &mut egui::Ui, draft: &mut Draft, art: &PreviewArt) {
    if let Some(command) = command_menu(ui, draft) {
        run(ui.ctx(), draft, command, art);
    }
}

pub(super) fn command_menu(ui: &mut egui::Ui, draft: &Draft) -> Option<Command> {
    let has_selection = !indices(ui.ctx(), draft).is_empty();
    for (label, shortcut, command, enabled) in [
        (
            tr!(layout.copy_selection),
            "Ctrl+C",
            Command::Copy,
            has_selection,
        ),
        (
            tr!(layout.cut_selection),
            "Ctrl+X",
            Command::Cut,
            has_selection,
        ),
        (
            tr!(layout.paste_selection),
            "Ctrl+V",
            Command::Paste,
            ui.ctx()
                .data(|data| data.get_temp::<Draft>(egui::Id::unique(CLIPBOARD)))
                .is_some(),
        ),
        (
            tr!(layout.duplicate_selection),
            "Ctrl+D",
            Command::Duplicate,
            has_selection,
        ),
        (
            tr!(layout.delete_selection),
            "Del",
            Command::Delete,
            has_selection,
        ),
        (
            tr!(layout.select_all),
            "Ctrl+A",
            Command::SelectAll,
            !draft.parts.is_empty(),
        ),
    ] {
        if ui
            .add_enabled(enabled, egui::Button::new(label).shortcut_text(shortcut))
            .clicked()
        {
            ui.close();
            return Some(command);
        }
    }
    None
}

pub(super) fn translate(
    draft: &mut Draft,
    selected: &[usize],
    delta: egui::Vec2,
) -> anyhow::Result<()> {
    let roots = top_level(draft, selected);
    anyhow::ensure!(
        roots
            .iter()
            .all(|index| draft.parts[*index].parent.is_none()),
        "{}",
        tr!(layout.batch_flow_position)
    );
    let mut next = draft.clone();
    for index in roots {
        renderer::semantic_drag(&mut next.parts[index], delta, None)?;
    }
    *draft = next;
    Ok(())
}

/// Arrange measured boxes without converting natural dimensions to fixed ones.
pub(super) fn arrange(
    draft: &mut Draft,
    selected: &[usize],
    art: &PreviewArt,
    screen: egui::Vec2,
    axis: usize,
    align: Option<i8>,
) -> anyhow::Result<()> {
    let selected = top_level(draft, selected);
    anyhow::ensure!(
        selected.len() >= if align.is_some() { 2 } else { 3 },
        "{}",
        tr!(layout.select_more_to_arrange)
    );
    anyhow::ensure!(
        selected
            .iter()
            .all(|index| draft.parts[*index].parent.is_none()),
        "{}",
        tr!(layout.batch_flow_position)
    );
    let mut boxes = selected
        .iter()
        .map(|index| {
            art.component_rect(draft, *index, screen)
                .map(|rect| (*index, rect.min[axis], rect.size()[axis]))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let lo = boxes.iter().map(|b| b.1).fold(f32::INFINITY, f32::min);
    let hi = boxes
        .iter()
        .map(|b| b.1 + b.2)
        .fold(f32::NEG_INFINITY, f32::max);
    let mut next = draft.clone();
    if let Some(align) = align {
        for (index, pos, size) in boxes {
            let target = match align {
                -1 => lo,
                0 => (lo + hi - size) / 2.,
                _ => hi - size,
            };
            let mut delta = egui::Vec2::ZERO;
            delta[axis] = target.round() - pos;
            renderer::semantic_drag(&mut next.parts[index], delta, None)?;
        }
    } else {
        boxes.sort_by(|a, b| a.1.total_cmp(&b.1));
        let total: f32 = boxes.iter().map(|b| b.2).sum();
        anyhow::ensure!(hi - lo >= total, "{}", tr!(layout.distribute_needs_space));
        let gap = (hi - lo - total) / (boxes.len() - 1) as f32;
        let mut target = lo;
        for (index, pos, size) in boxes {
            let mut delta = egui::Vec2::ZERO;
            delta[axis] = target.round() - pos;
            renderer::semantic_drag(&mut next.parts[index], delta, None)?;
            target += size + gap;
        }
    }
    *draft = next;
    Ok(())
}

pub(super) fn arrange_controls(ui: &mut egui::Ui, draft: &mut Draft, art: &PreviewArt) {
    let selected = indices(ui.ctx(), draft);
    let roots = top_level(draft, &selected);
    let allowed = roots.len() >= 2
        && roots
            .iter()
            .all(|index| draft.parts[*index].parent.is_none());
    ui.add_enabled_ui(allowed, |ui| {
        let width = ((ui.available_width() - 5. * 4.) / 6.).max(20.).floor();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            for (axis, labels) in [
                (
                    0,
                    [
                        tr!(layout.align_left),
                        tr!(layout.align_hcenter),
                        tr!(layout.align_right),
                    ],
                ),
                (
                    1,
                    [
                        tr!(layout.align_top),
                        tr!(layout.align_vcenter),
                        tr!(layout.align_bottom),
                    ],
                ),
            ] {
                for (align, label) in [-1, 0, 1].into_iter().zip(labels) {
                    let response = ui
                        .add_sized([width, 30.], egui::Button::new(""))
                        .accessible_name(label)
                        .on_hover_text(label);
                    panel::arrange_icon(
                        ui.painter(),
                        response.rect.center(),
                        axis,
                        Some(align),
                        allowed,
                    );
                    if response.clicked() {
                        report(
                            ui.ctx(),
                            arrange(
                                draft,
                                &selected,
                                art,
                                canvas::screen_size(ui.ctx()),
                                axis,
                                Some(align),
                            ),
                        );
                    }
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (axis, label) in [
                (0, tr!(layout.distribute_horizontal)),
                (1, tr!(layout.distribute_vertical)),
            ] {
                if ui
                    .add_enabled(roots.len() >= 3, egui::Button::new(label))
                    .clicked()
                {
                    report(
                        ui.ctx(),
                        arrange(
                            draft,
                            &selected,
                            art,
                            canvas::screen_size(ui.ctx()),
                            axis,
                            None,
                        ),
                    );
                }
            }
        });
    });
}
