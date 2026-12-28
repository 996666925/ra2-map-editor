use super::*;
use crate::i18n::tr;
use ra2_map_document::ai_triggers;

pub(super) fn form(
    ui: &mut egui::Ui,
    value: &mut String,
    doc: &ra2_map_document::document::MapDocument,
    scene: &MapScene,
) {
    ui.small(tr!(mission.team_creation_requires_action_74_enable));
    if let Ok(mut f) = ai_triggers::decode(value) {
        let before = f.clone();
        for (i, label) in [
            (0, tr!(common.name)),
            (1, tr!(mission.primary_team)),
            (14, tr!(mission.secondary_team)),
            (2, tr!(mission.country_id_all)),
            (12, tr!(mission.side_0_all_1_allies_2)),
        ] {
            ui.push_id(i, |ui| {
                if matches!(i, 1 | 14) {
                    forms::parameter(
                        ui,
                        mission::schema::Parameter {
                            index: i,
                            label,
                            kind: mission::schema::ParameterKind::Reference(Kind::Team),
                        },
                        &mut f[i],
                        doc,
                        scene,
                    );
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(label);
                        ui.text_edit_singleline(&mut f[i]).accessible_name(label);
                    });
                }
            });
        }
        egui::ComboBox::from_id_salt("ai-condition")
            .selected_text(tr!(mission.condition, arg0 = f[4]))
            .show_ui(ui, |ui| {
                for (id, label) in ai_triggers::CONDITIONS {
                    ui.selectable_value(
                        &mut f[4],
                        id.to_string(),
                        format!("{id} · {}", crate::i18n::text(label)),
                    );
                }
            });
        // The Type chooser's canvas button is intentionally omitted here; the
        // scalar selection uses the same cached catalog as mission parameters.
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!(mission.object_type_count_conditions));
            let choices = choices::get(
                ui.ctx(),
                mission::schema::ParameterKind::Type(""),
                doc,
                scene,
            );
            crate::completion::reference(
                ui,
                ui.make_persistent_id("ai-type-text"),
                &mut f[5],
                &choices,
                tr!(mission.object_type_count_conditions),
                155.,
            );
            egui::ComboBox::from_id_salt("ai-type")
                .selected_text(tr!(mission.choose_type))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut f[5], "<none>".into(), tr!(common.none));
                    for (id, label) in choices.iter() {
                        ui.selectable_value(&mut f[5], id.clone(), label);
                    }
                });
        });
        if let Ok((mut amount, mut op)) = ai_triggers::compare_words(&f[6]) {
            let old = (amount, op);
            ui.horizontal_wrapped(|ui| {
                ui.label(tr!(mission.compare_count_credits));
                crate::form_edit::number(
                    ui,
                    egui::DragValue::new(&mut amount),
                    tr!(mission.compare_count_credits),
                );
                egui::ComboBox::from_id_salt("ai-comparison")
                    .selected_text(tr!(mission.operator_op, op = op))
                    .show_ui(ui, |ui| {
                        for (n, label) in ["<", "<=", "==", ">=", ">", "!="].iter().enumerate() {
                            ui.selectable_value(&mut op, n as i32, *label);
                        }
                    });
            });
            if (amount, op) != old
                && let Ok(hex) = ai_triggers::with_comparison(&f[6], amount, op)
            {
                f[6] = hex;
            }
        }
        for (i, label) in [
            (7, tr!(mission.current_weight)),
            (8, tr!(mission.minimum_weight)),
            (9, tr!(mission.maximum_weight)),
        ] {
            ui.horizontal(|ui| {
                ui.label(label);
                ui.text_edit_singleline(&mut f[i]);
            });
        }
        ui.small(tr!(mission.weights_use_native_integers_5000_priority));
        ui.horizontal_wrapped(|ui| {
            for (i, label) in [
                (10, tr!(mission.available_multiplayer)),
                (15, tr!(common.easy)),
                (16, tr!(common.normal)),
                (17, tr!(common.hard)),
            ] {
                let mut flag = f[i].parse::<i32>().is_ok_and(|n| n != 0);
                if crate::ui_theme::check(ui, &mut flag, label).changed() {
                    f[i] = u8::from(flag).to_string();
                }
            }
        });
        ui.small(tr!(mission.tech_requirements_follow_primary_secondary));
        for (i, error) in ai_triggers::errors(&f) {
            ui.colored_label(
                crate::ui_theme::WARNING,
                tr!(mission.field_i_error, i = i, error = error),
            );
        }
        if f != before {
            *value = f.join(",");
        }
    } else {
        ui.small(tr!(mission.cannot_interpret_verified_18_field_format));
    }
    egui::CollapsingHeader::new(tr!(mission.raw_ai_trigger))
        .id_salt("raw-ai-trigger")
        .show(ui, |ui| {
            ui.text_edit_singleline(value);
        });
}
pub(super) fn enable(ui: &mut egui::Ui, value: &mut String) {
    egui::ComboBox::from_id_salt("ai-enable")
        .selected_text(if value.is_empty() {
            tr!(mission.omit_enabled_entry)
        } else {
            match value.as_str() {
                "yes" => tr!(common.enable),
                "no" => tr!(mission.disabled_single_player),
                _ => value.as_str(),
            }
        })
        .show_ui(ui, |ui| {
            for (v, label) in [
                ("", tr!(mission.omit_enabled_entry_use_fixed_definition)),
                ("yes", tr!(common.enable)),
                ("no", tr!(mission.disabled_single_player)),
            ] {
                ui.selectable_value(value, v.into(), label);
            }
        });
    ui.small(tr!(mission.new_map_ai_triggers_require_explicit));
}
