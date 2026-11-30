//! Commit a completed field edit, keeping typing and a drag in one undo step.
use eframe::egui;

pub fn popup_open(ctx: &egui::Context) -> bool {
    egui::Popup::is_any_open(ctx) || ctx.any_popup_open() || crate::completion::is_open(ctx)
}

/// Consume document save separately from canvas shortcuts. Text undo, delete,
/// copy and paste must continue to belong to the focused input widget.
pub fn take_save_shortcut(ctx: &egui::Context) -> Option<bool> {
    if popup_open(ctx) || ctx.input(|i| i.pointer.any_down()) {
        return None;
    }
    for (modifiers, as_new) in [
        (egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, true),
        (egui::Modifiers::COMMAND, false),
    ] {
        let shortcut = egui::KeyboardShortcut::new(modifiers, egui::Key::S);
        if (!ctx.text_edit_focused() || !shortcut.conflicts_with_text_editing())
            && ctx.input_mut(|i| i.consume_shortcut(&shortcut))
        {
            return Some(as_new);
        }
    }
    None
}

#[derive(Default)]
pub struct EditCompletion {
    text: Option<egui::Id>,
    cancel: Option<egui::Id>,
}

/// Finish pending numeric text before the owner captures a document save.
pub fn number(ui: &mut egui::Ui, value: egui::DragValue<'_>, name: &str) -> egui::Response {
    if ui.input(|i| i.modifiers.command && !i.modifiers.alt && i.key_pressed(egui::Key::S))
        && !popup_open(ui.ctx())
    {
        let id = ui.next_auto_id();
        ui.memory_mut(|memory| memory.surrender_focus(id));
    }
    ui.add(value.update_while_editing(false))
        .accessible_name(name)
}

impl EditCompletion {
    pub fn ready(&self, ctx: &egui::Context) -> bool {
        if popup_open(ctx) {
            return false;
        }
        // Widgets may update once more on release. Wait until the next frame
        // so the final slider value joins the same transaction as the drag.
        if ctx.input(|i| i.pointer.any_released()) {
            ctx.request_repaint();
            return false;
        }
        // Flush before drawing navigation buttons, so the very click that
        // finishes a text edit can also select a different record or save.
        let cancelling = self.cancel.is_some_and(|id| {
            ctx.read_response(id).is_some_and(|response| {
                ctx.input(|i| {
                    i.pointer
                        .interact_pos()
                        .is_some_and(|p| response.rect.contains(p))
                })
            })
        });
        let clicked_elsewhere = !cancelling
            && self.text.is_some_and(|id| {
                ctx.read_response(id).is_some_and(|response| {
                    ctx.input(|i| {
                        i.pointer.any_pressed()
                            && i.pointer
                                .interact_pos()
                                .is_some_and(|p| !response.rect.contains(p))
                    })
                })
            });
        clicked_elsewhere
            || (!ctx.input(|i| i.pointer.any_down())
                && (!ctx.text_edit_focused()
                    || self
                        .text
                        .is_some_and(|id| ctx.memory(|m| m.focused()) != Some(id))))
    }

    pub fn observe(&mut self, ctx: &egui::Context) {
        self.text = ctx
            .text_edit_focused()
            .then(|| ctx.memory(|m| m.focused()))
            .flatten();
    }

    pub fn cancel_button(&mut self, response: &egui::Response) {
        self.cancel = Some(response.id);
    }
}

#[cfg(test)]
mod tests;
