//! Additional map information follows the document's engine-backed field inventory.
use crate::i18n::tr;
use crate::map::MapScene;
use eframe::egui;
use ra2_map_document::map_information::{Draft, FIELDS, Group, Kind};
use ra2_map_document::{
    document::MapDocument,
    mission::{self, schema::ParameterKind},
};

pub(crate) struct IdentityFields<'a> {
    pub name: &'a mut String,
    pub author: &'a mut String,
    pub players: &'a mut u8,
}

pub(crate) fn show(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    original: &Draft,
    doc: &MapDocument,
    scene: &MapScene,
    mut identity: IdentityFields<'_>,
) {
    let label_width = (ui.available_width() * 0.28).clamp(140., 210.);
    for group in Group::ALL {
        crate::ui_theme::section_frame().show(ui, |ui| {
            // Frame has already subtracted padding AND border strokes.
            // Using the parent's width minus padding grows the outer frame
            // by its border each pass, and Resize then grows the window.
            ui.set_min_width(ui.available_width());
            let help = match group {
                Group::Listing => tr!(settings.descriptions_support_multiple_lines_game),
                Group::Environment => tr!(settings.ice_growth_applies_snowy_maps_ice),
                Group::Special => tr!(settings.special_rules_apply_campaign_editor_loads),
                Group::Campaign => tr!(settings.missions_campaigns_select_house_waypoints),
                Group::Media => tr!(settings.select_themes_movies_current_game_mod),
                Group::Multiplayer => tr!(settings.multiplayer_defaults_stored_map_launcher),
            };
            let section = egui::CollapsingHeader::new(
                egui::RichText::new(crate::i18n::text(group.label()))
                    .strong()
                    .size(13.),
            )
            .id_salt(("map-information-section-v2", group as u8))
            .default_open(group == Group::Listing)
            .show(ui, |ui| {
                egui::Grid::new(("map-information-fields", group as u8))
                    .num_columns(2)
                    .spacing([16., 8.])
                    .show(ui, |ui| {
                        if group == Group::Listing {
                            identity_fields(ui, &mut identity, label_width);
                        }
                        for field in FIELDS.iter().filter(|f| {
                            f.group == group
                                && (f.key != "VeraIce"
                                    || doc.base.header.theater.eq_ignore_ascii_case("SNOW"))
                        }) {
                            let label = crate::i18n::text(field.label);
                            field_label(ui, label, label_width)
                                .on_hover_text(format!("[{}] {}", field.section, field.key));
                            let value = draft.values.get_mut(&(field.section, field.key)).unwrap();
                            match field.kind {
                                Kind::Boolean => {
                                    let parsed =
                                        vera20k_core::rules::ini_parser::IniFile::from_str(
                                            &format!("[Value]\nKey={value}\n"),
                                        )
                                        .section_or_empty("Value")
                                        .read_bool_value("Key");
                                    let selected = if value.trim().is_empty() {
                                        tr!(common.use_default)
                                    } else {
                                        match parsed {
                                            Some(true) => tr!(settings.enabled),
                                            Some(false) => tr!(common.off),
                                            None => tr!(settings.keep_original_value),
                                        }
                                    };
                                    egui::ComboBox::from_id_salt((field.section, field.key))
                                        .width(235.)
                                        .selected_text(selected)
                                        .show_ui(ui, |ui| {
                                            for (raw, text) in [
                                                ("", tr!(common.use_default)),
                                                ("yes", tr!(settings.enabled)),
                                                ("no", tr!(common.off)),
                                            ] {
                                                ui.selectable_value(value, raw.to_owned(), text);
                                            }
                                        })
                                        .response
                                        .accessible_name(label);
                                }
                                Kind::Briefing => {
                                    ui.add(
                                        egui::TextEdit::multiline(value)
                                            .desired_rows(3)
                                            .desired_width(320.)
                                            .hint_text(
                                                tr!(settings.description_displayed_map_list),
                                            ),
                                    )
                                    .accessible_name(label);
                                }
                                Kind::Speed => speed(ui, value, label),
                                _ if field.key == "GameMode" => modes(ui, value, scene, label),
                                _ if matches!(field.key, "Player" | "HomeCell" | "AltHomeCell") => {
                                    let kind = if field.key == "Player" {
                                        ParameterKind::Reference(mission::Kind::House)
                                    } else {
                                        ParameterKind::Waypoint { letters: false }
                                    };
                                    let choices =
                                        crate::mission_ui::choices::get(ui.ctx(), kind, doc, scene);
                                    crate::completion::picker(
                                        ui,
                                        ui.make_persistent_id((field.section, field.key)),
                                        value,
                                        &choices,
                                        label,
                                    );
                                }
                                _ if field.group == Group::Media => {
                                    let resource = if field.key == "Theme" {
                                        "Theme"
                                    } else {
                                        "Movie"
                                    };
                                    let choices = scene
                                        .mission_resources
                                        .choices
                                        .get(resource)
                                        .map_or(&[][..], Vec::as_slice);
                                    crate::completion::picker(
                                        ui,
                                        ui.make_persistent_id((field.section, field.key)),
                                        value,
                                        choices,
                                        label,
                                    );
                                }
                                Kind::Integer(min, max) => {
                                    integer(ui, field.key, value, label, min, max)
                                }
                                Kind::Fraction => fraction(ui, value, label),
                                _ => {
                                    if map_file(ui, value, label)
                                        && let Some(path) = rfd::FileDialog::new()
                                            .add_filter(tr!(common.map), &["map", "yrm", "mpr"])
                                            .pick_file()
                                        && let Some(name) = path.file_name()
                                    {
                                        *value = name.to_string_lossy().into_owned();
                                    }
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
            section.header_response.on_hover_text(help);
        });
        ui.add_space(8.);
    }
    let starts = ra2_map_document::player_starts::from_document(doc);
    let mut reused: Vec<_> = doc
        .record_iter()
        .filter_map(|(_, record)| {
            let slot = record.key.parse::<u8>().ok()?;
            (record.section == "Waypoints"
                && slot >= 8
                && slot < *identity.players
                && !starts.contains(&slot))
            .then_some(slot)
        })
        .collect();
    reused.sort_unstable();
    reused.dedup();
    if !reused.is_empty() {
        ui.colored_label(
            egui::Color32::YELLOW,
            tr!(
                settings.waypoints_ids_become_player_starts_still,
                ids = reused
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }
    if let Err(error) = draft.validate(original) {
        ui.colored_label(egui::Color32::LIGHT_RED, error.to_string());
    }
}

fn field_label(ui: &mut egui::Ui, label: &str, width: f32) -> egui::Response {
    ui.allocate_ui_with_layout(
        egui::vec2(width, ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| ui.add(egui::Label::new(label).wrap()),
    )
    .inner
}

fn identity_fields(ui: &mut egui::Ui, identity: &mut IdentityFields<'_>, label_width: f32) {
    field_label(ui, tr!(common.map_name), label_width)
        .on_hover_text(tr!(settings.edit_map_display_name_chinese_supported));
    ui.vertical(|ui| {
        ui.add_sized(
            [320., ui.spacing().interact_size.y],
            egui::TextEdit::singleline(identity.name),
        )
        .accessible_name(tr!(common.map_name));
        if let Err(error) = ra2_map_document::new_map::validate_title(identity.name) {
            ui.colored_label(egui::Color32::LIGHT_RED, error.to_string());
        }
    });
    ui.end_row();
    field_label(ui, tr!(common.author), label_width).on_hover_text(tr!(common.author_optional));
    ui.vertical(|ui| {
        ui.add_sized(
            [320., ui.spacing().interact_size.y],
            egui::TextEdit::singleline(identity.author),
        )
        .accessible_name(tr!(common.author));
        if let Err(error) = ra2_map_document::new_map::validate_author(identity.author) {
            ui.colored_label(egui::Color32::LIGHT_RED, error.to_string());
        }
    });
    ui.end_row();
    field_label(ui, tr!(settings.player_start_count), label_width)
        .on_hover_text(tr!(settings.supports_2_120_starts_using_consecutive));
    crate::form_edit::number(
        ui,
        egui::DragValue::new(identity.players).range(2..=ra2_map_document::new_map::MAX_PLAYERS),
        tr!(settings.player_start_count),
    );
    ui.end_row();
}

fn map_file(ui: &mut egui::Ui, value: &mut String, label: &str) -> bool {
    let text = tr!(settings.choose_map);
    let button_width = (ui
        .painter()
        .layout_no_wrap(
            text.to_owned(),
            egui::TextStyle::Button.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + ui.spacing().button_padding.x * 2.)
        .max(90.);
    let text_width =
        (ui.available_width() - button_width - ui.spacing().item_spacing.x).clamp(100., 200.);
    ui.horizontal(|ui| {
        let input = ui
            .add_sized(
                egui::vec2(text_width, ui.spacing().interact_size.y),
                egui::TextEdit::singleline(value).hint_text(tr!(common.use_default)),
            )
            .accessible_name(label);
        ui.add_sized(
            egui::vec2(button_width, input.rect.height()),
            egui::Button::new(text).wrap_mode(egui::TextWrapMode::Extend),
        )
        .clicked()
    })
    .inner
}

fn default_toggle(ui: &mut egui::Ui, value: &mut String, initial: &str, label: &str) -> bool {
    let mut inherit = value.trim().is_empty();
    if ui
        .checkbox(&mut inherit, tr!(common.use_default))
        .accessible_name(tr!(settings.use_default_field, field = label))
        .changed()
    {
        *value = if inherit {
            String::new()
        } else {
            initial.to_owned()
        };
    }
    inherit
}

fn integer(ui: &mut egui::Ui, key: &str, value: &mut String, label: &str, min: i32, max: i32) {
    let defaults = vera20k_core::sim::game_options::GameOptions::default();
    let initial = match key {
        "Money" => defaults.starting_credits,
        "UnitCount" => defaults.unit_count,
        "TechLevel" => defaults.tech_level,
        "MinPlayers" => 2,
        _ => 0,
    }
    .clamp(min, max);
    ui.horizontal_wrapped(|ui| {
        let inherit = default_toggle(ui, value, &initial.to_string(), label);
        // A legacy value stays intact until the user deliberately replaces it.
        let parsed = value.trim().parse::<i32>();
        if !inherit && parsed.is_err() {
            ui.add(egui::TextEdit::singleline(value).desired_width(140.))
                .accessible_name(label);
        } else {
            let mut number = parsed.unwrap_or(initial);
            ui.add_enabled_ui(!inherit, |ui| {
                if key == "CarryOverCap" {
                    let mut unlimited = number == -1;
                    if ui
                        .checkbox(&mut unlimited, tr!(settings.unlimited))
                        .changed()
                    {
                        number = if unlimited { -1 } else { 0 };
                        *value = number.to_string();
                    }
                }
                let enabled = key != "CarryOverCap" || number != -1;
                ui.add_enabled_ui(enabled, |ui| {
                    let speed = if matches!(key, "Money" | "CarryOverCap") {
                        100.
                    } else {
                        1.
                    };
                    if crate::form_edit::number(
                        ui,
                        egui::DragValue::new(&mut number)
                            .range(min.max(0)..=max)
                            .clamp_existing_to_range(false)
                            .speed(speed),
                        label,
                    )
                    .changed()
                    {
                        *value = number.to_string();
                    }
                });
            });
        }
    });
}

fn fraction(ui: &mut egui::Ui, value: &mut String, label: &str) {
    ui.horizontal_wrapped(|ui| {
        let inherit = default_toggle(ui, value, "0", label);
        let parsed = value
            .trim()
            .trim_end_matches('%')
            .parse::<f64>()
            .ok()
            .map(|number| {
                if value.trim().ends_with('%') {
                    number
                } else {
                    number * 100.
                }
            });
        if !inherit && parsed.is_none_or(|n| !n.is_finite()) {
            ui.add(egui::TextEdit::singleline(value).desired_width(140.))
                .accessible_name(label);
        } else {
            let mut percent = parsed.unwrap_or(0.);
            ui.add_enabled_ui(!inherit, |ui| {
                if crate::form_edit::number(
                    ui,
                    egui::DragValue::new(&mut percent)
                        .range(0.0..=100.)
                        .clamp_existing_to_range(false)
                        .speed(1.)
                        .suffix("%"),
                    label,
                )
                .changed()
                {
                    *value = format!("{percent}%");
                }
            });
        }
    });
}

fn speed(ui: &mut egui::Ui, value: &mut String, label: &str) {
    let selected = value
        .parse::<u8>()
        .ok()
        .and_then(|speed| {
            crate::editing::SPEEDS
                .iter()
                .find(|(_, number)| *number == speed)
                .map(|(name, _)| crate::i18n::text(name))
        })
        .unwrap_or_else(|| {
            if value.is_empty() {
                tr!(common.use_default)
            } else {
                value.as_str()
            }
        });
    egui::ComboBox::from_id_salt("map-default-speed")
        .height(300.)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, String::new(), tr!(common.use_default));
            for (name, speed) in crate::editing::SPEEDS {
                ui.selectable_value(value, speed.to_string(), crate::i18n::text(name));
            }
        })
        .response
        .accessible_name(label);
}

fn modes(ui: &mut egui::Ui, value: &mut String, scene: &MapScene, label: &str) {
    let choices = scene
        .mission_resources
        .choices
        .get("GameMode")
        .map_or(&[][..], Vec::as_slice);
    ui.vertical(|ui| {
        let mut selected: Vec<_> = value
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect();
        let title = if selected.is_empty() {
            tr!(common.use_default).to_owned()
        } else {
            tr!(settings.count_selected, count = selected.len())
        };
        egui::ComboBox::from_id_salt("map-game-modes")
            .width(235.)
            .selected_text(title)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(selected.is_empty(), tr!(common.use_default))
                    .clicked()
                {
                    value.clear();
                    selected.clear();
                }
                for (id, name) in choices {
                    let mut checked = selected.iter().any(|v| v.eq_ignore_ascii_case(id));
                    if ui
                        .checkbox(&mut checked, format!("{name} · {id}"))
                        .changed()
                    {
                        selected.retain(|v| !v.eq_ignore_ascii_case(id));
                        if checked {
                            selected.push(id.clone());
                        }
                        *value = selected.join(",");
                    }
                }
                for id in selected.iter().filter(|id| {
                    !choices
                        .iter()
                        .any(|(known, _)| known.eq_ignore_ascii_case(id))
                }) {
                    ui.label(tr!(settings.custom_mode_id, id = id));
                }
            })
            .response
            .accessible_name(label);
        egui::CollapsingHeader::new(tr!(settings.custom_modes))
            .id_salt("map-custom-modes")
            .show(ui, |ui| {
                ui.add(egui::TextEdit::singleline(value).desired_width(235.))
                    .accessible_name(label);
            });
    });
}

#[cfg(test)]
mod tests;
