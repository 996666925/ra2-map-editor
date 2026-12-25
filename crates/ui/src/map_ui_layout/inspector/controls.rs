//! Shared inspector rows. Displaying a fallback must never materialize a field.
use super::*;

pub(super) const SIZE_MENU_WIDTH: f32 = 26.;

pub(super) fn size_menu<R>(
    ui: &mut egui::Ui,
    label: &str,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::Response {
    // Use a measured icon button: a font-dependent arrow can exceed the width
    // reserved by a column and make a resizable inspector grow every frame.
    let response = ui
        .add_sized([SIZE_MENU_WIDTH, 28.], egui::Button::new(""))
        .accessible_name(label);
    let center = response.rect.center();
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            center + egui::vec2(-3., -1.5),
            center + egui::vec2(3., -1.5),
            center + egui::vec2(0., 2.),
        ],
        crate::ui_theme::MUTED,
        egui::Stroke::NONE,
    ));
    // Search fields and other controls inside the popup must remain clickable.
    // Actions close it explicitly after a selection.
    egui::Popup::menu(&response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(contents);
    response
}

pub(super) fn group(
    ui: &mut egui::Ui,
    key: &str,
    title: &str,
    contents: impl FnOnce(&mut egui::Ui) -> bool,
) -> bool {
    ui.add_space(6.);
    ui.separator();
    egui::CollapsingHeader::new(egui::RichText::new(title).strong().size(13.))
        .id_salt(("map-interface-property-group", key))
        .default_open(true)
        .show_unindented(ui, contents)
        .body_returned
        .unwrap_or(false)
}

pub(super) fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .small()
            .color(crate::ui_theme::MUTED),
    );
}

pub(super) fn property<R>(
    ui: &mut egui::Ui,
    label: &str,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let label_width = (ui.available_width() * 0.29).clamp(48., 76.);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.;
        ui.add_sized(
            [label_width, 26.],
            egui::Label::new(
                egui::RichText::new(label)
                    .size(12.)
                    .color(crate::ui_theme::MUTED),
            )
            .halign(egui::Align::Min)
            .truncate(),
        )
        .on_hover_text(label);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width().max(0.), 26.),
            egui::Layout::left_to_right(egui::Align::Center),
            contents,
        )
        .inner
    })
    .inner
}

pub(super) fn entry(
    ui: &mut egui::Ui,
    value: &mut String,
    name: &str,
    hint: &str,
) -> egui::Response {
    ui.add_sized(
        [ui.available_width().max(0.), 26.],
        egui::TextEdit::singleline(value)
            .desired_width(0.)
            .hint_text(hint),
    )
    .accessible_name(name)
}

pub(super) fn text_field(
    ui: &mut egui::Ui,
    part: &mut Part,
    key: &str,
    label: &str,
    hint: &str,
) -> bool {
    property(ui, label, |ui| {
        let mut value = field(part, key).unwrap_or("").to_owned();
        if entry(ui, &mut value, label, hint).changed() {
            *field_mut_or_insert(part, key, "") = value;
            true
        } else {
            false
        }
    })
}

fn reset_menu(ui: &mut egui::Ui, explicit: bool) -> bool {
    if ui
        .add_enabled(
            explicit,
            egui::Button::new(tr!(layout.restore_default_value)),
        )
        .clicked()
    {
        ui.close();
        true
    } else {
        false
    }
}

pub(super) fn number(
    ui: &mut egui::Ui,
    part: &mut Part,
    key: &str,
    label: &str,
    default: i32,
    range: std::ops::RangeInclusive<i32>,
) -> bool {
    ui.push_id(key, |ui| {
        let mut value = field(part, key)
            .and_then(|value| value.parse::<i32>().ok())
            .unwrap_or(default);
        let response = ui
            .add_sized(
                [ui.available_width().max(0.), 28.],
                egui::DragValue::new(&mut value)
                    .prefix(if matches!(key, "X" | "Y") {
                        format!("{key}   ")
                    } else {
                        String::new()
                    })
                    .speed(1.)
                    .range(range)
                    .clamp_existing_to_range(false)
                    .min_size(egui::vec2(0., 28.))
                    .clip_text(true),
            )
            .accessible_name(label)
            .on_hover_text(label);
        let mut reset = false;
        response.context_menu(|ui| {
            reset = reset_menu(ui, field(part, key).is_some());
        });
        if reset {
            part.fields
                .retain(|(name, _)| !name.eq_ignore_ascii_case(key));
            true
        } else if response.changed() {
            *field_mut_or_insert(part, key, "") = value.to_string();
            true
        } else {
            false
        }
    })
    .inner
}

pub(super) fn dimension(
    ui: &mut egui::Ui,
    part: &mut Part,
    key: &str,
    label: &str,
    measured: i32,
    automatic: bool,
) -> bool {
    ui.push_id(key, |ui| {
        let explicit = field(part, key).is_some();
        let auto_label = if automatic {
            tr!(layout.auto_content)
        } else {
            tr!(common.default_value)
        };
        let mode = if explicit {
            tr!(layout.fixed)
        } else {
            auto_label
        };
        let mut value = field(part, key)
            .and_then(|value| value.parse::<i32>().ok())
            .unwrap_or(measured);
        let mut changed = false;
        let mut next_fixed = explicit;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            let width = (ui.available_width() - SIZE_MENU_WIDTH - 2.).max(0.);
            let response = ui
                .add_sized(
                    [width, 28.],
                    egui::DragValue::new(&mut value)
                        .prefix(if key == "Width" { "W   " } else { "H   " })
                        .range(1..=GEOMETRY_LIMIT)
                        .clamp_existing_to_range(false)
                        .speed(1.)
                        .min_size(egui::vec2(0., 28.))
                        .clip_text(true),
                )
                .accessible_name(label)
                .on_hover_text(format!(
                    "{label} · {mode}\n{}",
                    tr!(layout.edit_size_to_fix)
                ));
            response.context_menu(|ui| {
                if reset_menu(ui, explicit) {
                    next_fixed = false;
                }
            });
            if response.changed() {
                *field_mut_or_insert(part, key, "") = value.max(1).to_string();
                next_fixed = true;
                changed = true;
            }
            size_menu(ui, &format!("{label}{}", tr!(layout.size_mode)), |ui| {
                ui.set_min_width(120.);
                for (fixed, title) in [(true, tr!(layout.fixed)), (false, auto_label)] {
                    if ui.selectable_label(explicit == fixed, title).clicked() {
                        next_fixed = fixed;
                        ui.close();
                    }
                }
            })
            .on_hover_text(format!("{label} · {mode}"));
        });
        if next_fixed != explicit {
            if next_fixed {
                *field_mut_or_insert(part, key, "") = value.max(1).to_string();
            } else {
                part.fields
                    .retain(|(name, _)| !name.eq_ignore_ascii_case(key));
            }
            changed = true;
        }
        ui.add(
            egui::Label::new(egui::RichText::new(mode).size(11.).color(if explicit {
                crate::ui_theme::MUTED
            } else {
                crate::ui_theme::ACCENT
            }))
            .truncate(),
        )
        .on_hover_text(format!("{label}: {measured} px"));
        changed
    })
    .inner
}
