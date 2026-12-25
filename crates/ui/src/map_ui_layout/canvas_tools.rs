//! Keep document commands, view controls and cursor feedback separate.
use super::canvas::{PRESETS, request_focus};
use super::*;
use crate::ui_theme as theme;
use egui::{Button, ComboBox, Frame, RichText, Ui};

pub(super) fn toolbar(
    ui: &mut Ui,
    draft: &mut Draft,
    art: &PreviewArt,
    view: &mut view::Configuration,
) {
    Frame::new()
        .fill(theme::PANEL)
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            theme::toolbar_style(ui);
            let width = ui.available_width();
            ui.set_min_width(width);
            ui.spacing_mut().interact_size.y = 26.;
            ui.horizontal_wrapped(|ui| {
                for (preview, label) in [(false, tr!(layout.design)), (true, tr!(common.preview))] {
                    let response =
                        theme::navigation_tab(ui, label, view.preview_only == preview, true);
                    if response.clicked() {
                        view.set_preview(ui.ctx(), preview);
                    }
                    if preview {
                        response.on_hover_text(tr!(
                            layout.hide_editing_guides_preview_interface_layout
                        ));
                    }
                }
                ui.separator();
                if !view.preview_only && width >= 390. {
                    ui.menu_button(tr!(layout.edit_selection), |ui| {
                        editing::menu(ui, draft, art);
                        if width < 540. {
                            arrange_menu(ui, draft, art);
                        }
                    });
                    if width >= 540. {
                        arrange_menu(ui, draft, art);
                    }
                    ui.separator();
                }
                resolution(ui, &mut view.screen);
                if view.preview_only {
                    return;
                }
                if width >= 690. {
                    ui.separator();
                    guides(ui, view);
                } else if width >= 390. {
                    ui.menu_button(tr!(layout.guides), |ui| guides(ui, view));
                } else {
                    ui.menu_button("⋯", |ui| {
                        ui.menu_button(tr!(layout.edit_selection), |ui| {
                            editing::menu(ui, draft, art)
                        });
                        arrange_menu(ui, draft, art);
                        ui.separator();
                        guides(ui, view);
                    })
                    .response
                    .accessible_name(tr!(layout.guides))
                    .on_hover_text(format!(
                        "{} · {}",
                        tr!(layout.edit_selection),
                        tr!(layout.guides)
                    ));
                }
            });
        });
}

fn arrange_menu(ui: &mut Ui, draft: &mut Draft, art: &PreviewArt) {
    ui.menu_button(tr!(layout.arrange_selection), |ui| {
        ui.set_width(220.);
        editing::arrange_controls(ui, draft, art);
    });
}

fn resolution(ui: &mut Ui, screen: &mut [u32; 2]) {
    ComboBox::from_id_salt("map-interface-preview-resolution")
        .width(106.)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .selected_text(format!("{} × {}", screen[0], screen[1]))
        .show_ui(ui, |ui| {
            ui.set_min_width(185.);
            for &(w, h, name) in PRESETS {
                if ui
                    .selectable_value(screen, [w as u32, h as u32], name)
                    .clicked()
                {
                    ui.close();
                }
            }
            ui.separator();
            ui.weak(tr!(layout.custom_size));
            ui.horizontal(|ui| {
                ui.label(tr!(layout.width));
                ui.add(egui::DragValue::new(&mut screen[0]).range(320..=7680))
                    .accessible_name(tr!(layout.artboard_width));
                ui.label(tr!(layout.height));
                ui.add(egui::DragValue::new(&mut screen[1]).range(200..=4320))
                    .accessible_name(tr!(layout.artboard_height));
            });
        })
        .response
        .accessible_name(tr!(layout.artboard_size));
}

fn guides(ui: &mut Ui, view: &mut view::Configuration) {
    ui.toggle_value(&mut view.grid, tr!(layout.grid));
    ui.toggle_value(&mut view.snap, tr!(layout.snap))
        .on_hover_text(tr!(layout.grid_help));
    ComboBox::from_id_salt("map-interface-grid-step")
        .width(68.)
        .selected_text(format!("{} px", view.grid_step))
        .show_ui(ui, |ui| {
            for step in [4, 8, 16] {
                ui.selectable_value(&mut view.grid_step, step, format!("{step} px"));
            }
        })
        .response
        .accessible_name(tr!(layout.grid_spacing));
}

/// Paint after the canvas so the readout uses this frame's scale and geometry.
/// Zoom changes repaint the next frame around the current viewport center.
pub(super) fn status(
    ui: &mut Ui,
    draft: &Draft,
    art: &PreviewArt,
    coordinates: Option<egui::Vec2>,
    fit_scale: f32,
) {
    let ctx = ui.ctx().clone();
    let mut view = view::Configuration::read(&ctx);
    let old_zoom = view.zoom;
    let mut fit = false;
    let size = canvas::screen_size(&ctx);
    let selection = editing::indices(&ctx, draft);
    let scale = old_zoom * fit_scale;
    Frame::new()
        .fill(theme::PANEL)
        .inner_margin(egui::Margin::symmetric(6, 3))
        .show(ui, |ui| {
            theme::toolbar_style(ui);
            ui.set_min_width(ui.available_width());
            let width = ui.available_width();
            ui.spacing_mut().interact_size.y = 24.;
            ui.horizontal(|ui| {
                if view.preview_only && width > 390. {
                    ui.weak(format!("{} × {} px", view.screen[0], view.screen[1]));
                } else if width > 390. {
                    if selection.len() == 1 {
                        let index = selection[0];
                        let part = &draft.parts[index];
                        if let Some(parent) = &part.parent
                            && width > 640.
                        {
                            if ui
                                .add_sized([72., 24.], Button::new(parent).truncate())
                                .on_hover_text(parent)
                                .clicked()
                            {
                                set_selected_part(&ctx, find_part_index(draft, parent));
                            }
                            ui.weak("/");
                        }
                        ui.add_sized(
                            [94., 24.],
                            egui::Label::new(&part.name)
                                .truncate()
                                .halign(egui::Align::Min),
                        )
                        .on_hover_text(&part.name);
                        if width > 540.
                            && let Ok(rect) = art.component_rect(draft, index, size)
                        {
                            ui.label(
                                RichText::new(format!(
                                    "X {:.0}   Y {:.0}",
                                    rect.left(),
                                    rect.top()
                                ))
                                .monospace()
                                .size(11.)
                                .color(theme::MUTED),
                            )
                            .on_hover_text(tr!(layout.actual_bounds));
                        }
                    } else {
                        ui.label(
                            RichText::new(if selection.is_empty() {
                                tr!(layout.component_count, count = draft.parts.len())
                            } else {
                                tr!(layout.selected_count, count = selection.len())
                            })
                            .small()
                            .color(theme::MUTED),
                        )
                        .on_hover_text(tr!(layout.selection_help));
                    }
                }
                theme::right_to_left(ui, |ui| {
                    if width >= 260.
                        && ui
                            .button(tr!(layout.fit))
                            .on_hover_text(tr!(layout.fit_window_home))
                            .clicked()
                    {
                        fit = true;
                    }
                    if width >= 260.
                        && ui
                            .button("+")
                            .accessible_name(tr!(layout.zoom))
                            .on_hover_text(tr!(layout.zoom))
                            .clicked()
                    {
                        view.zoom = (old_zoom * 1.25).min(16.);
                    }
                    ComboBox::from_id_salt("map-interface-preview-zoom")
                        .width(72.)
                        .selected_text(format!("{:.0}%", scale * 100.))
                        .show_ui(ui, |ui| {
                            if ui
                                .button(tr!(layout.fit))
                                .on_hover_text(tr!(layout.fit_window_home))
                                .clicked()
                            {
                                fit = true;
                                ui.close();
                            }
                            if ui
                                .add_enabled(
                                    !selection.is_empty(),
                                    Button::new(tr!(layout.focus_selection)),
                                )
                                .on_hover_text(tr!(layout.focus_help))
                                .clicked()
                            {
                                request_focus(&ctx);
                                ui.close();
                            }
                            ui.separator();
                            for percent in [25, 50, 75, 100, 150, 200, 300] {
                                if ui
                                    .selectable_label(
                                        (scale * 100. - percent as f32).abs() < 0.5,
                                        format!("{percent}%"),
                                    )
                                    .clicked()
                                {
                                    view.zoom = (percent as f32 / 100. / fit_scale).clamp(0.1, 16.);
                                }
                            }
                        })
                        .response
                        .accessible_name(tr!(layout.artboard_zoom))
                        .on_hover_text(tr!(layout.canvas_navigation));
                    if width >= 260.
                        && ui
                            .button("−")
                            .accessible_name(tr!(layout.zoom_out))
                            .on_hover_text(tr!(layout.zoom_out))
                            .clicked()
                    {
                        view.zoom = (old_zoom / 1.25).max(0.1);
                    }
                    if ui.available_width() >= 126.
                        && let Some(at) = coordinates
                    {
                        ui.separator();
                        ui.label(
                            RichText::new(format!("{:.0}, {:.0} px", at.x, at.y))
                                .monospace()
                                .size(11.)
                                .color(theme::BLUE),
                        );
                    }
                });
            });
        });
    if fit {
        view.fit();
    } else if view.zoom != old_zoom {
        let pan = ctx
            .data(|d| d.get_temp::<egui::Vec2>(egui::Id::unique(PREVIEW_PAN_ID)))
            .unwrap_or_default();
        view.pan_points = (pan * (view.zoom / old_zoom)).into();
    } else {
        return;
    }
    view.publish(&ctx).expect("bounded zoom");
}
