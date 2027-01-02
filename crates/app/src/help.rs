//! Help text shared with Agent discovery.
use crate::{editing, i18n::tr};
use serde::Serialize;
#[derive(Serialize)]
pub(crate) struct Section {
    title: String,
    lines: Vec<String>,
}
pub(crate) fn sections() -> Vec<Section> {
    vec![
        Section {
            title: tr!(common.navigator).into(),
            lines: vec![
                tr!(help.middle_right_drag_space_left_drag),
                tr!(help.scroll_zoom_around_pointer_home_fit),
                tr!(help.f2_toggle_flat_2d_terrain_heights),
                tr!(help.ctrl_f_framework_view_simplifies_canvas),
                tr!(analysis.shortcuts),
                tr!(help.f_locate_selected_object_cell_click),
            ]
            .into_iter()
            .map(String::from)
            .collect(),
        },
        Section {
            title: tr!(help.tool_shortcuts).into(),
            lines: {
                let mut lines = editing::interaction::TOOL_KEYS
                    .iter()
                    .map(|(_, tool, key)| format!("{key}  —  {}: {}", tool.name(), tool.hint()))
                    .collect::<Vec<_>>();
                lines.push(tr!(help.b_terrain_brush_g_ground_fill).into());
                lines.push(tr!(help.decrease_increase_subtile_ore_overlay_brush).into());
                lines
            },
        },
        Section {
            title: tr!(help.selection_editing).into(),
            lines: vec![
                tr!(help.shift_selection_add_alt_selection_subtract),
                tr!(help.shift_placement_objects_resources_constrain),
                tr!(help.ctrl_c_x_v_copy_cut),
                tr!(help.delete_remove_selected_object_enabled_data),
                tr!(help.esc_right_click_cancel_drawing_placement),
                tr!(help.ctrl_z_undo_drawing_cancels_stroke),
                tr!(help.right_click_action_menu_right_drag),
            ]
            .into_iter()
            .map(String::from)
            .collect(),
        },
        Section {
            title: tr!(help.files_playtesting).into(),
            lines: vec![
                tr!(help.ctrl_n_o_new_open_map),
                tr!(help.ctrl_ctrl_shift_save),
                tr!(help.object_properties_mission_parameters),
                tr!(help.map_tool_shortcuts_pause_editing_text),
                tr!(help.losing_window_focus_cancels_unfinished),
            ]
            .into_iter()
            .map(String::from)
            .collect(),
        },
    ]
}
pub(crate) fn show(ui: &mut eframe::egui::Ui) {
    for section in sections() {
        crate::ui_theme::section(ui, &section.title, "");
        for line in section.lines {
            ui.label(line);
        }
        ui.add_space(4.);
    }
}
