//! Narrow, semantic property forms. Opening the inspector never inserts defaults.
use super::*;

use panel::kind_label;

mod button_commands;
mod controls;
use controls::{caption, dimension, entry, number, property, text_field};

// match_layout::read_parts rejects Group/CameoGrid children, not Image/Bar/List.
fn is_leaf_kind(kind: &str) -> bool {
    matches!(
        kind.to_ascii_lowercase().as_str(),
        "button" | "text" | "image" | "bar" | "list"
    )
}
fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(2.0);
    panel::heading(ui, title);
}

fn batch(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
    selected: &[usize],
) -> bool {
    let original = draft.clone();
    let art = PreviewArt::read(ui.ctx(), draft, resources);
    ui.add_space(6.);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(28., 28.), egui::Sense::hover());
        panel::icon(ui.painter(), rect.center(), "Row");
        ui.strong(tr!(layout.selected_count, count = selected.len()))
            .on_hover_text(tr!(layout.batch_edit_help));
    });
    let mut bounds = egui::Rect::NOTHING;
    for &index in selected {
        if let Ok(rect) = art.component_rect(draft, index, canvas::screen_size(ui.ctx())) {
            bounds = bounds.union(rect);
        }
    }
    if bounds.is_finite() {
        caption(
            ui,
            &format!("{:.0} × {:.0} px", bounds.width(), bounds.height()),
        );
    }
    section(ui, tr!(layout.arrange_selection));
    editing::arrange_controls(ui, draft, &art);
    let movable = editing::top_level(draft, selected)
        .iter()
        .all(|index| draft.parts[*index].parent.is_none());
    section(ui, tr!(layout.move_selection));
    if !movable {
        ui.add(
            egui::Label::new(
                egui::RichText::new(tr!(layout.batch_flow_position))
                    .small()
                    .color(crate::ui_theme::MUTED),
            )
            .wrap(),
        );
    }
    ui.add_enabled_ui(movable, |ui| {
        let id = egui::Id::unique("map-interface-batch-offset");
        let mut offset = ui
            .ctx()
            .data(|data| data.get_temp::<[i32; 2]>(id))
            .unwrap_or([0, 0]);
        ui.columns(2, |cols| {
            for (axis, label) in [tr!(layout.batch_move_x), tr!(layout.batch_move_y)]
                .into_iter()
                .enumerate()
            {
                let ui = &mut cols[axis];
                ui.add_sized(
                    [ui.available_width(), 28.],
                    egui::DragValue::new(&mut offset[axis])
                        .speed(1.)
                        .prefix(if axis == 0 { "ΔX   " } else { "ΔY   " })
                        .range(-GEOMETRY_LIMIT..=GEOMETRY_LIMIT)
                        .min_size(egui::vec2(0., 28.))
                        .clip_text(true),
                )
                .accessible_name(label);
            }
        });
        ui.ctx().data_mut(|data| data.insert_temp(id, offset));
        if ui
            .add_sized(
                [ui.available_width(), 26.],
                egui::Button::new(tr!(layout.apply_offset)),
            )
            .clicked()
        {
            editing::report(
                ui.ctx(),
                editing::translate(
                    draft,
                    selected,
                    egui::vec2(offset[0] as f32, offset[1] as f32),
                ),
            );
        }
    });
    section(ui, tr!(layout.shared_size));
    ui.columns(2, |cols| {
        for (axis, key, label) in [
            (0, "Width", tr!(layout.field_width)),
            (1, "Height", tr!(common.height)),
        ] {
            let ui = &mut cols[axis];
            ui.push_id(key, |ui| {
                let first = field(&draft.parts[selected[0]], key);
                let measured = art.size(draft, selected[0], 0)[axis].round() as i32;
                let mixed = selected.iter().any(|&index| {
                    field(&draft.parts[index], key).is_some() != first.is_some()
                        || art.size(draft, index, 0)[axis].round() as i32 != measured
                });
                let mode = if mixed {
                    tr!(layout.mixed_values)
                } else if first.is_some() {
                    tr!(layout.fixed)
                } else {
                    tr!(layout.auto_content)
                };
                let mut value = measured;
                let mut reset = false;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    let width = (ui.available_width() - controls::SIZE_MENU_WIDTH - 2.).max(0.);
                    let response = ui
                        .add_sized(
                            [width, 28.],
                            egui::DragValue::new(&mut value)
                                .speed(1.)
                                .prefix(if axis == 0 { "W   " } else { "H   " })
                                .custom_formatter(move |value, _| {
                                    if mixed {
                                        "—".into()
                                    } else {
                                        format!("{value:.0}")
                                    }
                                })
                                .range(1..=GEOMETRY_LIMIT)
                                .clamp_existing_to_range(false)
                                .min_size(egui::vec2(0., 28.))
                                .clip_text(true),
                        )
                        .accessible_name(format!("{} {label}", tr!(layout.shared_size)));
                    if response.changed() {
                        for &index in selected {
                            *field_mut_or_insert(&mut draft.parts[index], key, "") =
                                value.to_string();
                        }
                    }
                    controls::size_menu(ui, &format!("{label}{}", tr!(layout.size_mode)), |ui| {
                        let has_override = selected
                            .iter()
                            .any(|&index| field(&draft.parts[index], key).is_some());
                        if ui
                            .add_enabled(
                                has_override,
                                egui::Button::new(tr!(layout.restore_natural_size)),
                            )
                            .accessible_name(format!(
                                "{} {label}",
                                tr!(layout.restore_natural_size)
                            ))
                            .clicked()
                        {
                            reset = true;
                            ui.close();
                        }
                    });
                });
                caption(ui, mode);
                if reset {
                    for &index in selected {
                        draft.parts[index]
                            .fields
                            .retain(|(name, _)| !name.eq_ignore_ascii_case(key));
                    }
                }
            });
        }
    });
    if selected.iter().all(|index| {
        matches!(
            field(&draft.parts[*index], "Type")
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "text" | "button"
        )
    }) {
        section(ui, tr!(layout.content));
        property(ui, tr!(layout.display_text), |ui| {
            let first = field(&draft.parts[selected[0]], "Label").unwrap_or("");
            let same = selected
                .iter()
                .all(|index| field(&draft.parts[*index], "Label").unwrap_or("") == first);
            let mut label = if same {
                first.to_owned()
            } else {
                String::new()
            };
            if entry(
                ui,
                &mut label,
                tr!(layout.batch_display_text),
                tr!(layout.mixed_values),
            )
            .changed()
            {
                for index in selected {
                    *field_mut_or_insert(&mut draft.parts[*index], "Label", "") = label.clone();
                }
            }
        });
    }
    section(ui, tr!(layout.edit_selection));
    ui.horizontal_wrapped(|ui| {
        for (label, command) in [
            (tr!(layout.duplicate_selection), editing::Command::Duplicate),
            (tr!(layout.delete_selection), editing::Command::Delete),
        ] {
            if ui.button(label).clicked() {
                editing::run(ui.ctx(), draft, command, &art);
            }
        }
    });
    editing::message(ui);
    if let Err(error) = draft.validate() {
        ui.colored_label(egui::Color32::LIGHT_RED, error.to_string());
    }
    *draft != original
}

fn overview(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
) -> bool {
    section(ui, tr!(layout.canvas_overview));
    let screen = canvas::screen_size(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 128.), egui::Sense::click());
    let response = response.accessible_name(tr!(layout.overview_help));
    let pointer = response.hover_pos();
    let mut hovered = None;
    let scale = ((rect.width() - 24.) / screen.x).min((rect.height() - 24.) / screen.y);
    let screen_rect = egui::Rect::from_center_size(rect.center(), screen * scale);
    let p = ui.painter_at(rect);
    p.rect_filled(screen_rect, 2., crate::ui_theme::BACKGROUND);
    p.rect_stroke(
        screen_rect,
        2.,
        egui::Stroke::new(1., crate::ui_theme::BORDER),
        egui::StrokeKind::Inside,
    );
    let art = PreviewArt::read(ui.ctx(), draft, resources);
    for name in &draft.roots {
        if let Some(index) = find_part_index(draft, name)
            && let Ok(bounds) = art.component_rect(draft, index, screen)
        {
            let target = egui::Rect::from_min_size(
                screen_rect.min + bounds.min.to_vec2() * scale,
                bounds.size() * scale,
            )
            .intersect(screen_rect);
            if !target.is_positive() {
                continue;
            }
            // Last painted root wins when bounds overlap.
            if pointer.is_some_and(|pos| target.contains(pos)) {
                hovered = Some((index, target));
            }
            let color = panel::tint(field(&draft.parts[index], "Type").unwrap_or(""));
            p.rect_filled(target, 1., color.gamma_multiply(0.25));
            p.rect_stroke(
                target,
                1.,
                egui::Stroke::new(1., color),
                egui::StrokeKind::Inside,
            );
        }
    }
    if let Some((index, target)) = hovered {
        p.rect_stroke(
            target,
            1.,
            egui::Stroke::new(1.5, crate::ui_theme::ACCENT),
            egui::StrokeKind::Outside,
        );
        if response.clicked() {
            set_selected_part(ui.ctx(), Some(index));
            ui.ctx().request_repaint();
        }
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(&draft.parts[index].name);
    } else {
        response.on_hover_text(tr!(layout.overview_help));
    }
    ui.horizontal_wrapped(|ui| {
        panel::badge(ui, format!("{:.0} × {:.0}", screen.x, screen.y));
        panel::badge(ui, tr!(layout.component_count, count = draft.parts.len()));
    });
    caption(ui, &tr!(layout.root_count, count = draft.roots.len()));
    ui.add_space(6.);
    ui.add(egui::Label::new(tr!(layout.select_to_edit)).wrap());
    ui.add(
        egui::Label::new(
            egui::RichText::new(tr!(layout.canvas_help))
                .small()
                .color(crate::ui_theme::MUTED),
        )
        .wrap(),
    );
    let mut changed = false;
    ui.menu_button(tr!(layout.layout_templates), |ui| {
        changed |= palette::templates(ui, draft);
    });
    section(ui, tr!(layout.quick_help));
    for text in [
        tr!(layout.multi_help),
        tr!(layout.drag_help),
        tr!(layout.measure_help),
        tr!(layout.canvas_navigation),
        tr!(layout.move_help),
        tr!(layout.history_help),
        tr!(layout.outline_help),
    ] {
        ui.add(
            egui::Label::new(
                egui::RichText::new(text)
                    .small()
                    .color(crate::ui_theme::MUTED),
            )
            .wrap(),
        );
        ui.add_space(3.);
    }
    changed
}

pub(super) fn show(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
) -> bool {
    panel::heading(ui, tr!(layout.properties));
    let selection = editing::indices(ui.ctx(), draft);
    if selection.len() > 1 {
        return batch(ui, draft, resources, &selection);
    }
    let Some(index) = selected_part(ui.ctx()).filter(|&index| index < draft.parts.len()) else {
        return overview(ui, draft, resources);
    };
    let mut changed = false;
    ui.add_space(6.);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(28., 28.), egui::Sense::hover());
        let part = &mut draft.parts[index];
        let kind = field(part, "Type").unwrap_or("Text");
        ui.painter()
            .rect_filled(rect, 4., panel::tint(kind).gamma_multiply(0.12));
        panel::icon(ui.painter(), rect.center(), kind);
        changed |= entry(
            ui,
            &mut part.name,
            tr!(layout.component_name),
            tr!(layout.letters_numbers_underscores),
        )
        .on_hover_text(tr!(layout.ini_component_identifier_use_unique_name))
        .changed();
    });
    property(ui, tr!(layout.component_type), |ui| {
        let part = &mut draft.parts[index];
        let kind = field(part, "Type").unwrap_or("Text").to_owned();
        let mut next_kind = kind.clone();
        egui::ComboBox::from_id_salt(("map-interface-inspector-type", index))
            .width(ui.available_width().max(0.))
            .wrap_mode(egui::TextWrapMode::Truncate)
            .selected_text(kind_label(&kind))
            .show_ui(ui, |ui| {
                for candidate in ComponentKind::ALL {
                    let allowed = (part.parent.is_none() || is_leaf_kind(candidate.name()))
                        && (part.children.is_empty()
                            || matches!(candidate, ComponentKind::Row | ComponentKind::Column));
                    let response = ui.add_enabled(
                        allowed,
                        egui::Button::new(candidate.label())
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
            if next_kind == "Image" && field(part, "Art").is_none_or(|name| name.trim().is_empty())
            {
                *field_mut_or_insert(part, "Art", "") = DEFAULT_ART.into();
            }
            *field_mut_or_insert(part, "Type", "Text") = next_kind;
            changed = true;
        }
    });
    let reparent = parent_picker(ui, draft, index);
    let art = PreviewArt::read(ui.ctx(), draft, resources);
    let size = art.size(draft, index, 0);
    let part = &mut draft.parts[index];
    let kind = field(part, "Type").unwrap_or("Text").to_ascii_lowercase();
    let group = matches!(kind.as_str(), "row" | "column");
    let child = part.parent.is_some();

    // Keep content accessible and retain each section's expansion state across selections.
    changed |= controls::group(
        ui,
        "content",
        if group {
            tr!(layout.container_layout)
        } else {
            tr!(layout.content)
        },
        |ui| {
            let mut changed = false;
            match kind.as_str() {
                "button" => {
                    changed |= text_field(
                        ui,
                        part,
                        "Label",
                        tr!(layout.button_label),
                        tr!(layout.enter_button_text),
                    );
                    changed |= art_picker::show(ui, part, resources);
                }
                "text" => {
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
                    changed |= art_picker::show(ui, part, resources);
                }
                "bar" | "list" => {
                    ui.add(
                        egui::Label::new(if kind == "bar" {
                            tr!(layout.updated_script_through_fill_0_100)
                        } else {
                            tr!(layout.updated_script_through_items)
                        })
                        .wrap(),
                    );
                }
                "row" | "column" => {
                    property(ui, tr!(layout.layout_direction), |ui| {
                        let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.;
                        for (value, label) in [
                            ("Row", tr!(layout.horizontal)),
                            ("Column", tr!(layout.vertical)),
                        ] {
                            if ui
                                .add_sized(
                                    [width, 26.],
                                    egui::Button::new(label)
                                        .selected(kind.eq_ignore_ascii_case(value)),
                                )
                                .clicked()
                            {
                                *field_mut_or_insert(part, "Type", "Row") = value.into();
                                changed = true;
                            }
                        }
                    });
                    changed |= property(ui, tr!(layout.component_gap), |ui| {
                        number(
                            ui,
                            part,
                            "Gap",
                            tr!(layout.component_gap),
                            0,
                            0..=GEOMETRY_LIMIT,
                        )
                    });
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(if kind == "row" {
                                tr!(layout.flows_horizontally_fixed_width_wraps_another)
                            } else {
                                tr!(layout.flows_vertically_fixed_height_wraps_another)
                            })
                            .small()
                            .color(crate::ui_theme::MUTED),
                        )
                        .wrap(),
                    );
                }
                _ => {}
            }

            changed
        },
    );
    changed |= controls::group(ui, "geometry", tr!(layout.position_size), |ui| {
        let mut changed = false;
        if child {
            panel::badge(ui, tr!(layout.flow_child));
            ui.add(
                egui::Label::new(
                    egui::RichText::new(tr!(layout.position_follows_parent_layout_screen))
                        .small()
                        .color(crate::ui_theme::MUTED),
                )
                .wrap(),
            );
        } else {
            ui.columns(2, |cols| {
                changed |= number(
                    &mut cols[0],
                    part,
                    "X",
                    tr!(layout.x_offset),
                    0,
                    -GEOMETRY_LIMIT..=GEOMETRY_LIMIT,
                );
                changed |= number(
                    &mut cols[1],
                    part,
                    "Y",
                    tr!(layout.y_offset),
                    0,
                    -GEOMETRY_LIMIT..=GEOMETRY_LIMIT,
                );
            });
        }
        ui.columns(2, |cols| {
            changed |= dimension(
                &mut cols[0],
                part,
                "Width",
                tr!(layout.field_width),
                size.x.round() as i32,
                group,
            );
            changed |= dimension(
                &mut cols[1],
                part,
                "Height",
                tr!(common.height),
                size.y.round() as i32,
                group,
            );
        });

        changed
    });
    if !child {
        changed |= controls::group(ui, "constraints", tr!(layout.constraints), |ui| {
            anchors(ui, part, size)
        });
    }
    if kind == "button" {
        changed |= controls::group(ui, "interaction", tr!(layout.interaction), |ui| {
            button_commands::show(ui, part, resources)
        });
    }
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
    let index = selected_part(ui.ctx()).unwrap_or(index);
    if group {
        controls::group(ui, "children", tr!(layout.container_items), |ui| {
            let children = draft.parts[index].children.clone();
            if children.is_empty() {
                caption(ui, &tr!(layout.child_count, count = 0));
            }
            for name in children {
                if let Some(child) = find_part_index(draft, &name) {
                    let part = &draft.parts[child];
                    let response = ui
                        .add_sized(
                            [ui.available_width(), 30.],
                            egui::Button::new("").frame(false),
                        )
                        .accessible_name(tr!(layout.inspect_child, name = part.name))
                        .on_hover_text(panel::summary(part));
                    panel::icon(
                        ui.painter(),
                        response.rect.left_center() + egui::vec2(14., 0.),
                        field(part, "Type").unwrap_or("Text"),
                    );
                    panel::clipped_text(
                        ui.painter(),
                        egui::Rect::from_min_max(
                            response.rect.min + egui::vec2(32., 7.),
                            response.rect.max - egui::vec2(8., 0.),
                        ),
                        &part.name,
                        13.,
                        crate::ui_theme::TEXT,
                    );
                    if response.clicked() {
                        set_selected_part(ui.ctx(), Some(child));
                        ui.ctx().request_repaint();
                    }
                }
            }
            false
        });
    }
    ui.add_space(6.);
    changed |= advanced(ui, &mut draft.parts[index], &kind, index);
    editing::message(ui);
    if let Err(error) = draft.validate() {
        ui.add_space(8.);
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
        ("TopLeft", tr!(layout.top_left_anchor)),
        ("Top", tr!(layout.top_center_anchor)),
        ("TopRight", tr!(layout.top_right_anchor)),
        ("Left", tr!(layout.middle_left_anchor)),
        ("Middle", tr!(layout.center_anchor)),
        ("Right", tr!(layout.middle_right_anchor)),
        ("BottomLeft", tr!(layout.bottom_left_anchor)),
        ("Bottom", tr!(layout.bottom_center_anchor)),
        ("BottomRight", tr!(layout.bottom_right_anchor)),
    ];
    let current = field(part, "Hold").unwrap_or("TopLeft").to_owned();
    let mut hold = current.clone();
    let mut center = false;
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(78., 66.), egui::Sense::hover());
        ui.painter()
            .rect_filled(rect.shrink(9.), 2., crate::ui_theme::BACKGROUND);
        ui.painter().rect_stroke(
            rect.shrink(9.),
            2.,
            egui::Stroke::new(1., crate::ui_theme::BORDER),
            egui::StrokeKind::Inside,
        );
        for (index, &(name, label)) in anchors.iter().enumerate() {
            let center = rect.min
                + egui::vec2(
                    13. + (index % 3) as f32 * 26.,
                    11. + (index / 3) as f32 * 22.,
                );
            let hit = egui::Rect::from_center_size(center, egui::vec2(24., 21.));
            let active = current.eq_ignore_ascii_case(name);
            let response = ui
                .interact(
                    hit,
                    ui.scope_id().with(("anchor", name)),
                    egui::Sense::click(),
                )
                .accessible_name(label)
                .on_hover_text(label);
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::accesskit::Role::Button,
                    ui.is_enabled(),
                    active,
                    label,
                )
            });
            if active || response.hovered() {
                ui.painter().rect_filled(
                    hit.shrink(2.),
                    3.,
                    if active {
                        crate::ui_theme::ACCENT.gamma_multiply(0.3)
                    } else {
                        crate::ui_theme::SURFACE
                    },
                );
            }
            ui.painter().circle_filled(
                center,
                if active { 3.5 } else { 2.5 },
                if active {
                    crate::ui_theme::ACCENT
                } else {
                    crate::ui_theme::MUTED
                },
            );
            if response.clicked() {
                hold = name.to_owned();
            }
        }
        ui.vertical(|ui| {
            caption(ui, tr!(layout.screen_anchor));
            let label = anchors
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&current))
                .map_or(current.as_str(), |(_, label)| *label);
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
    property(ui, tr!(layout.dynamic_value), |ui| {
        dynamic_value_control(ui, part, index)
    })
}

fn dynamic_value_control(ui: &mut egui::Ui, part: &mut Part, index: usize) -> bool {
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
    property(ui, tr!(layout.parent_container), |ui| {
        parent_control(ui, draft, index)
    })
}

fn parent_control(ui: &mut egui::Ui, draft: &Draft, index: usize) -> Option<Option<usize>> {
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
    fn batch_inspector_marks_different_natural_sizes_as_mixed_without_creating_overrides() {
        use egui_kittest::kittest::Queryable as _;
        let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
        let mut original = Draft::default();
        for label in ["A", "Much longer text"] {
            let index = add_part(&mut original, None, ComponentKind::Text);
            *field_mut_or_insert(&mut original.parts[index], "Label", "") = label.into();
            original.parts[index]
                .fields
                .retain(|(key, _)| !matches!(key.as_str(), "Width" | "Height"));
        }
        let selection = original.clone();
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(move |ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
                editing::select(ctx, &selection, &[0, 1]);
            })
            .with_accessibility_check(false)
            .with_size([300., 850.])
            .build_ui_state(
                |ui, draft| {
                    show(ui, draft, None);
                },
                original.clone(),
            );
        h.run();
        assert!(h.query_by_label("多个不同值").is_some());
        assert_eq!(h.state(), &original);
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "批量尺寸 宽度")
            .increment_accesskit();
        h.run();
        assert!(h.query_by_label("多个不同值").is_none());
        assert_eq!(
            field(&h.state().parts[0], "Width"),
            field(&h.state().parts[1], "Width")
        );
        assert!(field(&h.state().parts[0], "Width").is_some());
        assert!(field(&h.state().parts[0], "Height").is_none());
        assert!(field(&h.state().parts[1], "Height").is_none());
    }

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
