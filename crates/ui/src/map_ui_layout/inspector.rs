//! Narrow, semantic property forms. Opening the inspector never inserts defaults.
use super::*;

fn kind_label(kind: &str) -> &str {
    match kind.to_ascii_lowercase().as_str() {
        "button" => tr!(layout.button),
        "text" => tr!(layout.text),
        "image" => tr!(layout.image),
        "bar" => tr!(layout.bar),
        "list" => tr!(layout.list),
        "row" => tr!(layout.row_container),
        "column" => tr!(layout.column),
        _ => kind,
    }
}

// match_layout::read_parts rejects Group/CameoGrid children, not Image/Bar/List.
fn is_leaf_kind(kind: &str) -> bool {
    matches!(
        kind.to_ascii_lowercase().as_str(),
        "button" | "text" | "image" | "bar" | "list"
    )
}
fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(8.0);
    ui.separator();
    ui.label(egui::RichText::new(title).strong());
}

fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .small()
            .color(crate::ui_theme::MUTED),
    );
}

fn entry(ui: &mut egui::Ui, value: &mut String, name: &str, hint: &str) -> egui::Response {
    ui.add_sized(
        [ui.available_width().max(0.0), 25.0],
        egui::TextEdit::singleline(value)
            .desired_width(0.0)
            .hint_text(hint),
    )
    .accessible_name(name)
}

fn text_field(ui: &mut egui::Ui, part: &mut Part, key: &str, label: &str, hint: &str) -> bool {
    caption(ui, label);
    let mut value = field(part, key).unwrap_or("").to_owned();
    if entry(ui, &mut value, label, hint).changed() {
        *field_mut_or_insert(part, key, "") = value;
        true
    } else {
        false
    }
}

fn number(
    ui: &mut egui::Ui,
    part: &mut Part,
    key: &str,
    label: &str,
    default: i32,
    range: std::ops::RangeInclusive<i32>,
) -> bool {
    ui.push_id(key, |ui| {
        caption(ui, label);
        let current = field(part, key)
            .and_then(|value| value.parse::<i32>().ok())
            .unwrap_or(default);
        let mut value = current;
        let response = ui
            .add_sized(
                [ui.available_width().max(0.0), 25.0],
                egui::DragValue::new(&mut value)
                    .speed(1.0)
                    .range(range)
                    .clamp_existing_to_range(false)
                    .min_size(egui::vec2(0.0, 25.0))
                    .clip_text(true),
            )
            .accessible_name(label);
        let mut reset = false;
        response.context_menu(|ui| {
            if ui
                .add_enabled(
                    field(part, key).is_some(),
                    egui::Button::new(tr!(layout.restore_default_value)),
                )
                .clicked()
            {
                reset = true;
                ui.close();
            }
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

fn dimension(
    ui: &mut egui::Ui,
    part: &mut Part,
    key: &str,
    label: &str,
    natural: i32,
    automatic: bool,
) -> bool {
    ui.push_id(key, |ui| {
        let mut changed = false;
        let explicit = field(part, key).is_some();
        let mut fixed = explicit;
        ui.horizontal(|ui| {
            caption(ui, label);
            ui.checkbox(&mut fixed, tr!(layout.fixed))
                .accessible_name(format!("{}{}", tr!(layout.fixed), label))
                .on_hover_text(tr!(layout.uncheck_remove_size_override_use_default));
        });
        if fixed != explicit {
            if fixed {
                *field_mut_or_insert(part, key, "") = natural.max(1).to_string();
            } else {
                part.fields
                    .retain(|(name, _)| !name.eq_ignore_ascii_case(key));
            }
            changed = true;
        }
        if fixed {
            let mut value = field(part, key)
                .and_then(|value| value.parse::<i32>().ok())
                .unwrap_or(natural.max(1));
            if ui
                .add_sized(
                    [ui.available_width().max(0.0), 25.0],
                    egui::DragValue::new(&mut value)
                        .range(1..=GEOMETRY_LIMIT)
                        .clamp_existing_to_range(false)
                        .speed(1.0)
                        .min_size(egui::vec2(0.0, 25.0))
                        .clip_text(true)
                        .suffix(" px"),
                )
                .accessible_name(label)
                .changed()
            {
                *field_mut_or_insert(part, key, "") = value.to_string();
                changed = true;
            }
        } else {
            let display = format!(
                "{} · {} px",
                if automatic {
                    tr!(layout.auto_content)
                } else {
                    tr!(common.default_value)
                },
                natural
            );
            ui.add(egui::Label::new(&display).truncate())
                .on_hover_text(display);
        }
        changed
    })
    .inner
}

pub(super) fn show(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
) -> bool {
    ui.label(
        egui::RichText::new(tr!(layout.properties))
            .strong()
            .size(15.0),
    );
    let Some(index) = selected_part(ui.ctx()).filter(|&index| index < draft.parts.len()) else {
        ui.add_space(8.0);
        ui.add(egui::Label::new(tr!(layout.select_component_hierarchy_artboard)).wrap());
        return false;
    };
    let mut changed = false;
    section(ui, tr!(layout.component_identity));
    {
        let part = &mut draft.parts[index];
        caption(ui, tr!(common.name));
        changed |= entry(
            ui,
            &mut part.name,
            tr!(layout.component_name),
            tr!(layout.letters_numbers_underscores),
        )
        .on_hover_text(tr!(layout.ini_component_identifier_use_unique_name))
        .changed();
        caption(ui, tr!(common.type_label));
        let kind = field(part, "Type").unwrap_or("Text").to_owned();
        let mut next_kind = kind.clone();
        egui::ComboBox::from_id_salt(("map-interface-inspector-type", index))
            .width(ui.available_width().max(0.0))
            .wrap_mode(egui::TextWrapMode::Truncate)
            .selected_text(kind_label(&kind))
            .show_ui(ui, |ui| {
                for candidate in ComponentKind::ALL {
                    let allowed = (part.parent.is_none() || is_leaf_kind(candidate.name()))
                        && (part.children.is_empty()
                            || matches!(candidate, ComponentKind::Row | ComponentKind::Column));
                    let response = ui.add_enabled(
                        allowed,
                        egui::Button::new(kind_label(candidate.name()))
                            .selected(candidate.name().eq_ignore_ascii_case(&kind)),
                    );
                    let response = if allowed {
                        response.on_hover_text(candidate.name())
                    } else {
                        response.on_hover_text(if part.children.is_empty() {
                            tr!(layout.containers_support_buttons_text_images_bars)
                        } else {
                            tr!(layout.container_children_switch_between_row_column)
                        })
                    };
                    if response.clicked() {
                        next_kind = candidate.name().to_owned();
                        ui.close();
                    }
                }
            })
            .response
            .accessible_name(tr!(layout.component_type));
        if next_kind != kind {
            *field_mut_or_insert(part, "Type", "Text") = next_kind;
            changed = true;
        }
    }
    let reparent = parent_picker(ui, draft, index);
    // Ask the existing preview model for the natural size, without writing dimensions.
    let art = PreviewArt::read(ui.ctx(), draft, resources);
    let natural = art.natural_size(draft, index);
    let size = art.size(draft, index, 0);
    let part = &mut draft.parts[index];
    let kind = field(part, "Type").unwrap_or("Text").to_ascii_lowercase();
    let group = matches!(kind.as_str(), "row" | "column");
    let child = part.parent.is_some();
    section(ui, tr!(layout.position_size));
    if child {
        ui.add(
            egui::Label::new(
                egui::RichText::new(tr!(layout.position_follows_parent_layout_screen))
                    .small()
                    .color(crate::ui_theme::MUTED),
            )
            .wrap(),
        );
    }
    ui.add_enabled_ui(!child, |ui| {
        changed |= anchors(ui, part, size);
        ui.columns(2, |columns| {
            changed |= number(
                &mut columns[0],
                part,
                "X",
                tr!(layout.x_offset),
                0,
                -GEOMETRY_LIMIT..=GEOMETRY_LIMIT,
            );
            changed |= number(
                &mut columns[1],
                part,
                "Y",
                tr!(layout.y_offset),
                0,
                -GEOMETRY_LIMIT..=GEOMETRY_LIMIT,
            );
        });
    });
    if ui.available_width() >= 270.0 {
        ui.columns(2, |columns| {
            changed |= dimension(
                &mut columns[0],
                part,
                "Width",
                tr!(layout.field_width),
                natural.x.round() as i32,
                group,
            );
            changed |= dimension(
                &mut columns[1],
                part,
                "Height",
                tr!(common.height),
                natural.y.round() as i32,
                group,
            );
        });
    } else {
        changed |= dimension(
            ui,
            part,
            "Width",
            tr!(layout.field_width),
            natural.x.round() as i32,
            group,
        );
        changed |= dimension(
            ui,
            part,
            "Height",
            tr!(common.height),
            natural.y.round() as i32,
            group,
        );
    }

    match kind.as_str() {
        "button" => {
            section(ui, tr!(layout.content));
            changed |= text_field(
                ui,
                part,
                "Label",
                tr!(layout.button_label),
                tr!(layout.enter_button_text),
            );
            changed |= art_picker::show(ui, part, resources);
            section(ui, tr!(layout.interaction));
            changed |= text_field(
                ui,
                part,
                "Command",
                tr!(layout.command),
                tr!(layout.enter_command_supported_game),
            );
        }
        "text" => {
            section(ui, tr!(layout.content));
            changed |= text_field(
                ui,
                part,
                "Label",
                tr!(layout.display_text),
                tr!(layout.enter_display_text),
            );
            changed |= dynamic_value(ui, part, index);
        }
        "image" => {
            section(ui, tr!(layout.content));
            changed |= art_picker::show(ui, part, resources);
        }
        "bar" => {
            section(ui, tr!(layout.content));
            ui.add(egui::Label::new(tr!(layout.updated_script_through_fill_0_100)).wrap());
        }
        "list" => {
            section(ui, tr!(layout.content));
            ui.add(egui::Label::new(tr!(layout.updated_script_through_items)).wrap());
        }
        "row" | "column" => {
            section(ui, tr!(layout.container_layout));
            ui.add(
                egui::Label::new(if kind == "row" {
                    tr!(layout.flows_horizontally_fixed_width_wraps_another)
                } else {
                    tr!(layout.flows_vertically_fixed_height_wraps_another)
                })
                .wrap(),
            );
            changed |= number(
                ui,
                part,
                "Gap",
                tr!(layout.component_gap),
                0,
                0..=GEOMETRY_LIMIT,
            );
        }
        _ => {}
    }
    ui.add_space(8.0);
    changed |= advanced(ui, part, &kind, index);
    if let Some(parent) = reparent {
        let name = draft.parts[index].name.clone();
        if move_to_parent(draft, index, parent) {
            set_selected_part(
                ui.ctx(),
                draft.parts.iter().position(|part| part.name == name),
            );
            changed = true;
            ui.ctx().request_repaint();
        }
    }
    if let Err(error) = draft.validate() {
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(error.to_string())
                    .color(egui::Color32::from_rgb(235, 119, 119)),
            )
            .wrap(),
        );
    }
    changed
}

fn anchors(ui: &mut egui::Ui, part: &mut Part, size: egui::Vec2) -> bool {
    let anchors = [
        ("TopLeft", "↖", tr!(layout.top_left_anchor)),
        ("Top", "↑", tr!(layout.top_center_anchor)),
        ("TopRight", "↗", tr!(layout.top_right_anchor)),
        ("Left", "←", tr!(layout.middle_left_anchor)),
        ("Middle", "•", tr!(layout.center_anchor)),
        ("Right", "→", tr!(layout.middle_right_anchor)),
        ("BottomLeft", "↙", tr!(layout.bottom_left_anchor)),
        ("Bottom", "↓", tr!(layout.bottom_center_anchor)),
        ("BottomRight", "↘", tr!(layout.bottom_right_anchor)),
    ];
    let current = field(part, "Hold").unwrap_or("TopLeft").to_owned();
    let mut hold = current.clone();
    let mut center = false;
    caption(ui, tr!(layout.screen_anchor));
    ui.horizontal(|ui| {
        egui::Grid::new("map-interface-inspector-anchors")
            .spacing(egui::vec2(2.0, 2.0))
            .show(ui, |ui| {
                for (index, &(name, glyph, label)) in anchors.iter().enumerate() {
                    if ui
                        .add_sized(
                            [24.0, 23.0],
                            egui::Button::new(glyph).selected(current.eq_ignore_ascii_case(name)),
                        )
                        .accessible_name(label)
                        .on_hover_text(label)
                        .clicked()
                    {
                        hold = name.to_owned();
                    }
                    if index % 3 == 2 {
                        ui.end_row();
                    }
                }
            });
        ui.vertical(|ui| {
            let label = anchors
                .iter()
                .find(|(name, _, _)| name.eq_ignore_ascii_case(&current))
                .map_or(current.as_str(), |(_, _, label)| *label);
            ui.add(egui::Label::new(label).truncate())
                .on_hover_text(label);
            if ui
                .button(tr!(common.center))
                .accessible_name(tr!(layout.center_component_screen))
                .on_hover_text(tr!(layout.anchor_screen_center_reset_x_y))
                .clicked()
            {
                center = true;
            }
        });
    });
    if center {
        let original = part.clone();
        *field_mut_or_insert(part, "Hold", "TopLeft") = "Middle".into();
        for key in ["X", "Y"] {
            if field(part, key).is_some_and(|value| value != "0") {
                *field_mut_or_insert(part, key, "0") = "0".into();
            }
        }
        *part != original
    } else {
        renderer::change_anchor(part, &hold, size, canvas::screen_size(ui.ctx()))
    }
}

fn dynamic_value(ui: &mut egui::Ui, part: &mut Part, index: usize) -> bool {
    caption(ui, tr!(layout.dynamic_value));
    let current = field(part, "Value").unwrap_or("").to_owned();
    let options = [
        ("", tr!(common.none)),
        ("Credits", tr!(layout.credits)),
        ("Power", tr!(layout.power)),
        ("Drain", tr!(layout.drain)),
        ("Name", tr!(layout.player_name)),
        ("Time", tr!(common.time)),
        ("Kills", tr!(layout.kills)),
        ("Losses", tr!(layout.losses)),
    ];
    let display = options
        .iter()
        .find(|(value, _)| value.eq_ignore_ascii_case(&current))
        .map_or(current.as_str(), |(_, label)| *label);
    let mut value = current.clone();
    egui::ComboBox::from_id_salt(("map-interface-inspector-value", index))
        .width(ui.available_width().max(0.0))
        .wrap_mode(egui::TextWrapMode::Truncate)
        .selected_text(display)
        .show_ui(ui, |ui| {
            for (key, label) in options {
                ui.selectable_value(&mut value, key.to_owned(), label)
                    .on_hover_text(key);
            }
        })
        .response
        .accessible_name(tr!(layout.dynamic_value));
    if value == current {
        return false;
    }
    if value.is_empty() {
        part.fields
            .retain(|(key, _)| !key.eq_ignore_ascii_case("Value"));
    } else {
        *field_mut_or_insert(part, "Value", "") = value;
    }
    true
}

fn parent_picker(ui: &mut egui::Ui, draft: &Draft, index: usize) -> Option<Option<usize>> {
    caption(ui, tr!(layout.parent_container));
    let current = draft.parts[index]
        .parent
        .as_deref()
        .and_then(|name| find_part_index(draft, name));
    let mut picked = current;
    let display = current.map_or(tr!(layout.interface_root), |index| {
        draft.parts[index].name.as_str()
    });
    egui::ComboBox::from_id_salt(("map-interface-inspector-parent", index))
        .width(ui.available_width().max(0.0))
        .wrap_mode(egui::TextWrapMode::Truncate)
        .selected_text(display)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut picked, None, tr!(layout.interface_root));
            for (parent, part) in draft.parts.iter().enumerate() {
                if can_move_to_parent(draft, index, Some(parent))
                    && ui
                        .add(
                            egui::Button::new(&part.name)
                                .selected(picked == Some(parent))
                                .truncate(),
                        )
                        .on_hover_text(format!(
                            "{} · {}",
                            part.name,
                            kind_label(field(part, "Type").unwrap_or(""))
                        ))
                        .clicked()
                {
                    picked = Some(parent);
                    ui.close();
                }
            }
        })
        .response
        .accessible_name(tr!(layout.parent_container));
    (picked != current).then_some(picked)
}

pub(super) fn can_move_to_parent(draft: &Draft, index: usize, parent: Option<usize>) -> bool {
    let Some(part) = draft.parts.get(index) else {
        return false;
    };
    let Some(parent) = parent else {
        return true;
    };
    let Some(container) = draft.parts.get(parent) else {
        return false;
    };
    if index == parent
        || !part.children.is_empty()
        || !field(part, "Type").is_some_and(is_leaf_kind)
        || !field(container, "Type").is_some_and(|kind| {
            kind.eq_ignore_ascii_case("Row") || kind.eq_ignore_ascii_case("Column")
        })
    {
        return false;
    }
    let mut cursor = Some(parent);
    let mut seen = HashSet::new();
    while let Some(ancestor) = cursor {
        if ancestor == index || !seen.insert(ancestor) {
            return false;
        }
        cursor = draft.parts[ancestor]
            .parent
            .as_deref()
            .and_then(|name| find_part_index(draft, name));
    }
    true
}

fn move_to_parent(draft: &mut Draft, index: usize, parent: Option<usize>) -> bool {
    if !can_move_to_parent(draft, index, parent) {
        return false;
    }
    let part = &draft.parts[index];
    let previous = part
        .parent
        .as_deref()
        .and_then(|name| find_part_index(draft, name));
    if previous == parent {
        return false;
    }
    let name = part.name.clone();
    let source = part.source_name.clone();
    let reference = source.clone().unwrap_or_else(|| name.clone());
    let new_parent = parent.map(|index| {
        draft.parts[index]
            .source_name
            .clone()
            .unwrap_or_else(|| draft.parts[index].name.clone())
    });
    let matches = |candidate: &String| {
        candidate.eq_ignore_ascii_case(&name)
            || source
                .as_deref()
                .is_some_and(|source| candidate.eq_ignore_ascii_case(source))
    };
    if let Some(previous) = previous {
        draft.parts[previous]
            .children
            .retain(|candidate| !matches(candidate));
    }
    draft.roots.retain(|candidate| !matches(candidate));
    if let Some(parent) = parent {
        draft.parts[parent].children.push(reference);
    } else {
        draft.roots.push(reference);
    }
    draft.parts[index].parent = new_parent;
    reorder_parts(draft);
    true
}

fn managed_field(key: &str, kind: &str) -> bool {
    ["Type", "X", "Y", "Width", "Height", "Hold", "Parts"]
        .iter()
        .any(|known| key.eq_ignore_ascii_case(known))
        || (matches!(kind, "button" | "text") && key.eq_ignore_ascii_case("Label"))
        || (matches!(kind, "button" | "image") && key.eq_ignore_ascii_case("Art"))
        || (kind == "text" && key.eq_ignore_ascii_case("Value"))
        || (kind == "button" && key.eq_ignore_ascii_case("Command"))
        || (matches!(kind, "row" | "column") && key.eq_ignore_ascii_case("Gap"))
}

fn reserved_key(key: &str) -> bool {
    [
        "Type", "X", "Y", "Width", "Height", "Hold", "Parts", "Label", "Art", "Value", "Command",
        "Gap",
    ]
    .iter()
    .any(|known| key.eq_ignore_ascii_case(known))
}

fn advanced(ui: &mut egui::Ui, part: &mut Part, kind: &str, index: usize) -> bool {
    let mut changed = false;
    egui::CollapsingHeader::new(tr!(layout.advanced_ini_fields))
        .id_salt(("map-interface-inspector-advanced", index))
        .default_open(false)
        .show(ui, |ui| {
            let fields = part
                .fields
                .iter()
                .enumerate()
                .filter_map(|(index, (key, _))| (!managed_field(key, kind)).then_some(index))
                .collect::<Vec<_>>();
            let mut remove = None;
            for field_index in fields {
                ui.push_id(("map-interface-ini", index, field_index), |ui| {
                    let original = part.fields[field_index].0.clone();
                    let id = ui.make_persistent_id("key-buffer");
                    let mut key = ui
                        .ctx()
                        .data(|data| data.get_temp::<(String, String)>(id))
                        .filter(|(baseline, _)| *baseline == original)
                        .map_or_else(|| original.clone(), |(_, buffer)| buffer);
                    let mut response = None;
                    ui.horizontal(|ui| {
                        let width =
                            (ui.available_width() - 26.0 - ui.spacing().item_spacing.x).max(0.0);
                        response = Some(
                            ui.add_sized(
                                [width, 25.0],
                                egui::TextEdit::singleline(&mut key)
                                    .desired_width(0.0)
                                    .hint_text(tr!(layout.field_name)),
                            )
                            .accessible_name(format!(
                                "{} {}",
                                tr!(layout.ini_field_name),
                                field_index + 1
                            )),
                        );
                        if ui
                            .add_sized([26.0, 25.0], egui::Button::new("×"))
                            .accessible_name(format!(
                                "{} {}",
                                tr!(layout.delete_ini_field),
                                field_index + 1
                            ))
                            .on_hover_text(tr!(layout.delete_this_ini_field))
                            .clicked()
                        {
                            remove = Some(field_index);
                        }
                    });
                    let key_valid = !key.trim().is_empty()
                        && (!reserved_key(&key) || key.eq_ignore_ascii_case(&original))
                        && !part.fields.iter().enumerate().any(|(other, (name, _))| {
                            other != field_index && name.eq_ignore_ascii_case(key.trim())
                        })
                        && ra2_map_document::ini_edit::validate_target("VeraUI.Part", key.trim())
                            .is_ok();
                    if response.is_some_and(|response| response.changed()) {
                        let baseline = if key_valid {
                            part.fields[field_index].0 = key.trim().to_owned();
                            changed = true;
                            key.trim().to_owned()
                        } else {
                            original.clone()
                        };
                        ui.ctx()
                            .data_mut(|data| data.insert_temp(id, (baseline, key.clone())));
                    }
                    if !key_valid && !key.is_empty() {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(tr!(
                                    layout.field_name_invalid_duplicated_managed_form
                                ))
                                .small()
                                .color(egui::Color32::from_rgb(235, 119, 119)),
                            )
                            .wrap(),
                        );
                    }
                    changed |= entry(
                        ui,
                        &mut part.fields[field_index].1,
                        &format!("{} {}", tr!(layout.ini_field_value), field_index + 1),
                        tr!(layout.value),
                    )
                    .changed();
                    ui.add_space(4.0);
                });
            }
            if let Some(index) = remove {
                part.fields.remove(index);
                changed = true;
            }
            if ui
                .button(tr!(common.add_field))
                .accessible_name(tr!(layout.add_ini_field))
                .clicked()
            {
                part.fields.push((String::new(), String::new()));
                changed = true;
            }
        });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passive_inspection_does_not_normalize_imported_out_of_range_geometry() {
        let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
        let original = Draft {
            roots: vec!["Imported".into()],
            parts: vec![Part {
                name: "Imported".into(),
                fields: [
                    ("Type", "Row"),
                    ("X", "200000"),
                    ("Y", "-200000"),
                    ("Width", "200000"),
                    ("Height", "200000"),
                    ("Gap", "200000"),
                ]
                .into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut harness = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
                set_selected_part(ctx, Some(0));
            })
            .with_accessibility_check(false)
            .with_size([360., 1400.])
            .build_ui_state(
                |ui, draft| {
                    show(ui, draft, None);
                },
                original.clone(),
            );
        harness.run();
        assert_eq!(
            harness.state(),
            &original,
            "merely selecting a component must not clamp or rewrite its source fields"
        );
    }
}
