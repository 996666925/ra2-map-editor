//! Editable IDs share authoritative picker candidates; unknown mod values stay editable.
use crate::i18n::tr;
use eframe::egui;

/// A searchable picker opens even for an empty ID. Explicit custom entry reuses
/// the same completion owner, so save and focus handling see its popup too.
pub fn picker(
    ui: &mut egui::Ui,
    id: egui::Id,
    value: &mut String,
    choices: &[(String, String)],
    name: &str,
) {
    let custom_id = id.with("custom");
    let mut custom = ui.data(|d| d.get_temp::<bool>(custom_id).unwrap_or(false));
    let selected = if value.is_empty() {
        tr!(common.use_default).to_owned()
    } else {
        choices
            .iter()
            .find(|(token, _)| token.eq_ignore_ascii_case(value))
            .map_or_else(
                || value.clone(),
                |(token, label)| format!("{token} · {label}"),
            )
    };
    let button_text = tr!(common.custom);
    let button_width = (ui
        .painter()
        .layout_no_wrap(
            button_text.to_owned(),
            egui::TextStyle::Button.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + ui.spacing().button_padding.x * 2.)
        .max(80.);
    let picker_width =
        (ui.available_width() - button_width - ui.spacing().item_spacing.x).clamp(100., 235.);
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            let picker = ui
                .allocate_ui_with_layout(
                    egui::vec2(picker_width, ui.spacing().interact_size.y),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        egui::ComboBox::from_id_salt(id)
                            .width(picker_width)
                            .height(250.)
                            .wrap_mode(egui::TextWrapMode::Truncate)
                            .selected_text(&selected)
                            .show_ui(ui, |ui| {
                                let search_id = id.with("filter");
                                let mut filter = ui
                                    .data(|d| d.get_temp::<String>(search_id).unwrap_or_default());
                                ui.add(
                                    egui::TextEdit::singleline(&mut filter)
                                        .hint_text(tr!(common.search_name_id)),
                                )
                                .accessible_name(tr!(common.search_field, arg0 = name));
                                ui.selectable_value(value, String::new(), tr!(common.use_default));
                                let lower = filter.to_lowercase();
                                for (token, label) in choices
                                    .iter()
                                    .filter(|(token, label)| {
                                        token.to_lowercase().contains(&lower)
                                            || label.to_lowercase().contains(&lower)
                                    })
                                    .take(250)
                                {
                                    ui.selectable_value(
                                        value,
                                        token.clone(),
                                        format!("{token} · {label}"),
                                    );
                                }
                                ui.data_mut(|d| d.insert_temp(search_id, filter));
                            })
                            .response
                            .accessible_name(name)
                            .on_hover_text(&selected)
                    },
                )
                .inner;
            if ui
                .add_sized(
                    egui::vec2(button_width, picker.rect.height()),
                    egui::Button::new(button_text)
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .selected(custom),
                )
                .clicked()
            {
                custom = !custom;
            }
        });
        if custom {
            reference(ui, id.with("text"), value, choices, name, picker_width);
        }
    });
    ui.data_mut(|d| d.insert_temp(custom_id, custom));
}

#[derive(Clone, Default)]
struct OpenPopups(std::collections::HashMap<egui::Id, u64>);

fn popup_state_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique("reference-completions").with(ctx.viewport_id())
}

/// CompletionPopup owns its open state, so Popup::is_any_open cannot see it.
/// Keep the previous pass visible to pre-widget commit and shortcut handling.
pub fn is_open(ctx: &egui::Context) -> bool {
    let oldest = ctx.cumulative_pass_nr().saturating_sub(1);
    let state_id = popup_state_id(ctx);
    ctx.data(|data| data.get_temp::<OpenPopups>(state_id))
        .is_some_and(|popups| popups.0.values().any(|pass| *pass >= oldest))
}

pub fn reference(
    ui: &mut egui::Ui,
    id: egui::Id,
    value: &mut String,
    choices: &[(String, String)],
    name: &str,
    width: f32,
) -> egui::Response {
    let output = egui::CompletionPopup::new(id)
        // An ID (including a CSF key or a name with spaces) is one operand.
        .word_boundary(|_| false)
        .show(
            ui,
            egui::TextEdit::singleline(value)
                .hint_text(name)
                .desired_width(width),
            |query| suggestions(query.text, choices),
        );
    let pass = ui.ctx().cumulative_pass_nr();
    let state_id = popup_state_id(ui.ctx());
    ui.data_mut(|data| {
        let popups = data.get_temp_mut_or_default::<OpenPopups>(state_id);
        popups.0.retain(|_, last| *last >= pass.saturating_sub(1));
        if output.is_open && output.accepted.is_none() {
            popups.0.insert(id, pass);
        } else {
            popups.0.remove(&id);
        }
    });
    let mut response = output.text_edit.response.response;
    if let Some(accepted) = output.accepted {
        // CompletionPopup replaces up to the cursor. References replace the
        // whole operand, including any suffix when editing in the middle.
        *value = accepted.insert;
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(egui::text::CharIndex(value.chars().count())),
            )));
        state.store(ui.ctx(), id);
        response.mark_changed();
    }
    response.accessible_name(name)
}

fn suggestions(text: &str, choices: &[(String, String)]) -> Vec<egui::Suggestion> {
    if text.is_empty() {
        return Vec::new();
    }
    let query = text.to_lowercase();
    choices
        .iter()
        .filter(|(token, label)| {
            !token.eq_ignore_ascii_case(text)
                && (token.to_lowercase().contains(&query) || label.to_lowercase().contains(&query))
        })
        .take(50)
        .map(|(token, label)| {
            egui::Suggestion::new(token.clone()).content(format!("{token} · {label}"))
        })
        .collect()
}

#[cfg(test)]
mod tests;
