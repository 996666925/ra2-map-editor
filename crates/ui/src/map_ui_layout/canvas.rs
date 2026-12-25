//! Artboard, view controls and canvas-only commands for the map UI workspace.
use super::*;

pub(super) const CUSTOM_SIZE_ID: &str = "map-interface-custom-screen-size";
const LAST_SCALE_ID: &str = "map-interface-canvas-scale";
const LAST_FIT_ID: &str = "map-interface-canvas-fit";
pub(super) const PREVIEW_ONLY_ID: &str = "map-interface-preview-only";
pub(super) const PRESETS: &[(f32, f32, &str)] = &[
    (800., 600., "800 × 600"),
    (1024., 768., "1024 × 768"),
    (1280., 720., "1280 × 720"),
    (1920., 1080., "1920 × 1080"),
];

pub(super) fn screen_size(ctx: &egui::Context) -> egui::Vec2 {
    let preset = ctx
        .data(|data| data.get_temp::<usize>(egui::Id::unique(PREVIEW_SIZE_ID)))
        .unwrap_or(0);
    if let Some(&(w, h, _)) = PRESETS.get(preset) {
        egui::vec2(w, h)
    } else {
        ctx.data(|data| data.get_temp::<egui::Vec2>(egui::Id::unique(CUSTOM_SIZE_ID)))
            .unwrap_or(egui::vec2(1280., 720.))
            .clamp(egui::vec2(320., 200.), egui::vec2(7680., 4320.))
    }
}

fn toolbar_row(ui: &mut egui::Ui, id: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    ui.push_id(id, |ui| {
        ui.horizontal_wrapped(add_contents);
    });
}

pub(super) fn show(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
) {
    let ctx = ui.ctx().clone();
    let art = PreviewArt::read(&ctx, draft, resources);
    let initial = view::Configuration::read(&ctx);
    let mut zoom = initial.zoom;
    let mut pan = egui::vec2(initial.pan_points[0], initial.pan_points[1]);
    let mut preview_only = initial.preview_only;
    let mut grid = initial.grid;
    let mut snap = initial.snap;
    let mut grid_step = [4, 8, 16]
        .iter()
        .position(|v| *v == initial.grid_step)
        .unwrap_or(1);
    let mut fit_view = false;
    let old_size = screen_size(&ctx);
    egui::Frame::new()
        .fill(crate::ui_theme::PANEL)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            let compact = ui.available_width() < 865.;
            let narrow = ui.available_width() < 540.;
            ui.spacing_mut().item_spacing.x = 4.;
            ui.spacing_mut().button_padding = egui::vec2(if compact { 5. } else { 8. }, 4.);
            ui.spacing_mut().interact_size = egui::vec2(26., 28.);
            toolbar_row(ui, "interface-artboard-toolbar", |ui| {
                ui.add_enabled_ui(!preview_only, |ui| {
                    ui.menu_button(tr!(layout.edit_selection), |ui| {
                        editing::menu(ui, draft, &art);
                    });
                    ui.menu_button(tr!(layout.insert), |ui| {
                        if palette::components(ui, draft, None) {
                            ui.close();
                        }
                        ui.separator();
                        palette::templates(ui, draft);
                    });
                    ui.menu_button(tr!(layout.arrange_selection), |ui| {
                        editing::arrange_controls(ui, draft, &art);
                    });
                });
                ui.separator();
                if ui
                    .add_sized(
                        [48., 32.],
                        egui::Button::selectable(!preview_only, tr!(layout.design)),
                    )
                    .clicked()
                {
                    preview_only = false;
                }
                if ui
                    .add_sized(
                        [48., 32.],
                        egui::Button::selectable(preview_only, tr!(common.preview)),
                    )
                    .on_hover_text(tr!(layout.hide_editing_guides_preview_interface_layout))
                    .clicked()
                {
                    preview_only = true;
                }
                ui.separator();
                let mut preset = ctx
                    .data(|data| data.get_temp::<usize>(egui::Id::unique(PREVIEW_SIZE_ID)))
                    .unwrap_or(0)
                    .min(PRESETS.len());
                let label = PRESETS.get(preset).map_or_else(
                    || format!("{:.0} × {:.0}", old_size.x, old_size.y),
                    |entry| entry.2.to_owned(),
                );
                egui::ComboBox::from_id_salt("map-interface-preview-resolution")
                    .width(if narrow { 98. } else { 110. })
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for (index, &(_, _, name)) in PRESETS.iter().enumerate() {
                            ui.selectable_value(&mut preset, index, name);
                        }
                        ui.separator();
                        ui.selectable_value(&mut preset, PRESETS.len(), tr!(layout.custom_size));
                        if preset == PRESETS.len() {
                            let mut size = screen_size(&ctx);
                            ui.horizontal(|ui| {
                                ui.label(tr!(layout.width));
                                ui.add(
                                    egui::DragValue::new(&mut size.x)
                                        .range(320.0..=7680.0)
                                        .speed(1.0),
                                )
                                .accessible_name(tr!(layout.artboard_width));
                                ui.label(tr!(layout.height));
                                ui.add(
                                    egui::DragValue::new(&mut size.y)
                                        .range(200.0..=4320.0)
                                        .speed(1.0),
                                )
                                .accessible_name(tr!(layout.artboard_height));
                            });
                            ctx.data_mut(|data| {
                                data.insert_temp(egui::Id::unique(CUSTOM_SIZE_ID), size)
                            });
                        }
                    })
                    .response
                    .accessible_name(tr!(layout.artboard_size));
                ctx.data_mut(|data| data.insert_temp(egui::Id::unique(PREVIEW_SIZE_ID), preset));
                if ui
                    .add_sized([66., 32.], egui::Button::new(tr!(layout.fit)))
                    .on_hover_text(tr!(layout.fit_window_home))
                    .clicked()
                {
                    fit_view = true;
                }
                ui.separator();
                let actual_scale = ctx
                    .data(|data| data.get_temp::<f32>(egui::Id::unique(LAST_SCALE_ID)))
                    .unwrap_or(1.);
                let fit_scale = ctx
                    .data(|data| data.get_temp::<f32>(egui::Id::unique(LAST_FIT_ID)))
                    .unwrap_or(1.);
                if !narrow
                    && ui
                        .add_sized(
                            [32., 32.],
                            egui::Button::new(egui::RichText::new("−").size(18.)),
                        )
                        .accessible_name(tr!(layout.zoom_out))
                        .on_hover_text(tr!(layout.zoom_out))
                        .clicked()
                {
                    zoom = (zoom / 1.25).max(0.1);
                }
                egui::ComboBox::from_id_salt("map-interface-preview-zoom")
                    .width(76.)
                    .selected_text(format!("{:.0}%", actual_scale * 100.))
                    .show_ui(ui, |ui| {
                        for percent in [25, 50, 75, 100, 150, 200, 300] {
                            if ui
                                .selectable_label(
                                    (actual_scale * 100. - percent as f32).abs() < 0.5,
                                    format!("{percent}%"),
                                )
                                .clicked()
                            {
                                zoom =
                                    (percent as f32 / 100. / fit_scale.max(0.01)).clamp(0.1, 16.);
                            }
                        }
                    })
                    .response
                    .accessible_name(tr!(layout.artboard_zoom));
                if !narrow
                    && ui
                        .add_sized(
                            [32., 32.],
                            egui::Button::new(egui::RichText::new("+").size(18.)),
                        )
                        .accessible_name(tr!(layout.zoom))
                        .on_hover_text(tr!(layout.zoom))
                        .clicked()
                {
                    zoom = (zoom * 1.25).min(16.);
                }
                let mut guides = |ui: &mut egui::Ui| {
                    if ui
                        .add_sized([48., 32.], egui::Button::selectable(grid, tr!(layout.grid)))
                        .clicked()
                    {
                        grid = !grid;
                    }
                    if ui
                        .add_sized([48., 32.], egui::Button::selectable(snap, tr!(layout.snap)))
                        .clicked()
                    {
                        snap = !snap;
                    }
                    egui::ComboBox::from_id_salt("map-interface-grid-step")
                        .width(72.)
                        .selected_text(["4 px", "8 px", "16 px"][grid_step])
                        .show_ui(ui, |ui| {
                            for (index, label) in ["4 px", "8 px", "16 px"].into_iter().enumerate()
                            {
                                ui.selectable_value(&mut grid_step, index, label);
                            }
                        })
                        .response
                        .accessible_name(tr!(layout.grid_spacing));
                };
                if compact {
                    ui.menu_button(tr!(layout.guides), &mut guides);
                } else {
                    ui.separator();
                    guides(ui);
                }
            });
        });
    editing::message(ui);
    let size = screen_size(&ctx);
    if size != old_size {
        fit_view = true;
    }

    let available = ui.available_size().max(egui::vec2(1., 1.));
    let footer_height =
        (ui.spacing().interact_size.y + 6. + ui.spacing().item_spacing.y).min(available.y);
    let (area, response) = ui.allocate_exact_size(
        egui::vec2(available.x, (available.y - footer_height).max(1.)),
        egui::Sense::click_and_drag(),
    );
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 0., egui::Color32::from_rgb(17, 21, 27));
    let bounds = egui::Rect::from_min_max(
        area.min + egui::vec2(36., 30.),
        area.max - egui::vec2(18., 18.),
    );
    let fit_scale = (bounds.width().max(1.) / size.x)
        .min(bounds.height().max(1.) / size.y)
        .max(0.001);
    let pointer_over_canvas = ui
        .input(|input| input.pointer.hover_pos())
        .is_some_and(|pointer| area.contains(pointer));
    if pointer_over_canvas
        && !ctx.text_edit_focused()
        && !super::modal_open(&ctx)
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Home))
    {
        fit_view = true;
    }
    if fit_view {
        zoom = 1.;
        pan = egui::Vec2::ZERO;
    }
    if pointer_over_canvas && !super::modal_open(&ctx) {
        let (wheel, pointer) = ui.input(|input| {
            let wheel = input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::MouseWheel { unit, delta, .. } => Some(
                        delta.y
                            * match unit {
                                egui::MouseWheelUnit::Point => 1.,
                                egui::MouseWheelUnit::Line => 50.,
                                egui::MouseWheelUnit::Page => area.height(),
                            },
                    ),
                    _ => None,
                })
                .sum::<f32>();
            (wheel, input.pointer.hover_pos())
        });
        if wheel.abs() > f32::EPSILON
            && let Some(pointer) = pointer
        {
            let next = (zoom * (wheel * 0.003).exp()).clamp(0.1, 16.);
            pan = preview_zoom_pan(bounds.center(), pointer, pan, zoom, next);
            zoom = next;
        }
    }
    let space_pan = !ctx.text_edit_focused() && ui.input(|input| input.key_down(egui::Key::Space));
    if response.dragged_by(egui::PointerButton::Middle)
        || response.dragged_by(egui::PointerButton::Secondary)
        || (space_pan && response.dragged_by(egui::PointerButton::Primary))
    {
        pan += ui.input(|input| input.pointer.delta());
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if space_pan && response.hovered() {
        ctx.set_cursor_icon(egui::CursorIcon::Grab);
    }
    let requested_pan = pan;
    pan = clamp_preview_pan(pan, bounds, size.x, size.y, fit_scale, zoom);
    let scale = fit_scale * zoom;
    if ctx
        .data(|data| data.get_temp::<f32>(egui::Id::unique(LAST_SCALE_ID)))
        .is_some_and(|previous| (previous - scale).abs() > 0.0001)
    {
        // The toolbar paints before canvas layout computes the current fit.
        // Refresh once after a resize so it reports the scale now on screen.
        ctx.request_repaint();
    }
    view::Configuration {
        screen: [size.x as u32, size.y as u32],
        zoom,
        pan_points: [requested_pan.x, requested_pan.y],
        preview_only,
        grid,
        snap,
        grid_step: [4, 8, 16][grid_step],
    }
    .publish(&ctx)
    .expect("GUI view controls are bounded");
    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::unique(PREVIEW_PAN_ID), pan);
        data.insert_temp(egui::Id::unique("map-interface-last-actual-pan"), pan);
        data.insert_temp(egui::Id::unique(LAST_SCALE_ID), scale);
        data.insert_temp(egui::Id::unique(LAST_FIT_ID), fit_scale);
    });
    let screen = egui::Rect::from_center_size(bounds.center() + pan, size * scale);
    painter.rect_filled(
        screen.translate(egui::vec2(0., 5.)),
        0.,
        egui::Color32::from_black_alpha(90),
    );
    painter.rect_filled(screen, 0., egui::Color32::from_rgb(31, 38, 46));
    let grid_step_px = [4., 8., 16.][grid_step];
    if grid && !preview_only {
        paint_grid(&painter, screen, area, scale, grid_step_px);
    }
    painter.rect_stroke(
        screen,
        0.,
        egui::Stroke::new(1., crate::ui_theme::BORDER),
        egui::StrokeKind::Inside,
    );
    if !preview_only {
        paint_rulers(&painter, area, screen, size, scale);
    }
    // Positioned canvas overlays must not advance the parent cursor: the
    // artboard allocation already reserves the space above the status strip.
    let mut canvas_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("map-interface-artboard")
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    canvas_ui.set_clip_rect(area.intersect(screen));
    if !preview_only && !space_pan && editing::accept_shortcuts(ui) {
        if let Some(command) = editing::shortcut(&ctx) {
            editing::run(&ctx, draft, command, &art);
        }
        if pointer_over_canvas && selected_part(&ctx).is_some() {
            nudge_selection(ui, draft, grid_step_px);
        }
    }
    if !preview_only && canvas_ui.is_enabled() && !super::modal_open(&ctx) {
        palette::canvas_drop(&canvas_ui, draft, screen, scale);
    }
    let mut selected = selected_part(&ctx).filter(|index| *index < draft.parts.len());
    if response.clicked()
        && !space_pan
        && !preview_only
        && !ctx
            .input(|input| input.modifiers.shift || input.modifiers.command || input.modifiers.ctrl)
    {
        set_selected_part(&ctx, None);
        selected = None;
    }
    if draft.roots.is_empty() && !preview_only {
        empty_artboard(&mut canvas_ui, screen.intersect(area), draft);
        selected = selected_part(&ctx);
    }
    let mut draw_selected = if preview_only { None } else { selected };
    let roots = draft.roots.clone();
    let middle_pan = ui.input(|input| input.pointer.button_down(egui::PointerButton::Middle));
    canvas_ui.scope(|ui| {
        if preview_only || space_pan || middle_pan {
            ui.disable();
        }
        for root in roots {
            if let Some(index) = find_part_index(draft, &root) {
                PreviewRenderer::new(&painter, screen, scale, &art, &mut draw_selected)
                    .paint_part(ui, draft, index, None, 0);
            }
        }
    });
    if !preview_only {
        selected = draw_selected;
    }
    if selected != selected_part(&ctx) {
        set_selected_part(&ctx, selected);
    }
    if !preview_only && !space_pan {
        marquee(ui, draft, &art, &response, screen, scale, &painter);
        selected = selected_part(&ctx);
        let selection = editing::indices(&ctx, draft);
        if selection.len() > 1 {
            let mut bounds = egui::Rect::NOTHING;
            for index in editing::top_level(draft, &selection) {
                if let Ok(rect) = art.component_rect(draft, index, size) {
                    bounds = bounds.union(egui::Rect::from_min_size(
                        screen.min + rect.min.to_vec2() * scale,
                        rect.size() * scale,
                    ));
                }
            }
            painter.with_clip_rect(screen.intersect(area)).rect_stroke(
                bounds.expand(3.),
                0.,
                egui::Stroke::new(1., crate::ui_theme::ACCENT),
                egui::StrokeKind::Outside,
            );
        }
    }
    if !preview_only {
        if response.secondary_clicked()
            && let Some(pointer) = ctx.pointer_hover_pos()
        {
            ctx.data_mut(|data| {
                data.insert_temp(
                    egui::Id::unique("map-interface-insertion-point"),
                    ((pointer - screen.min) / scale).to_pos2(),
                )
            });
        }
        response.context_menu(|ui| {
            editing::menu(ui, draft, &art);
            ui.separator();
            ui.menu_button(tr!(layout.add_component), |ui| {
                let point = ctx.data(|data| {
                    data.get_temp::<egui::Pos2>(egui::Id::unique("map-interface-insertion-point"))
                });
                if palette::components(ui, draft, point) {
                    ui.close();
                }
            });
            ui.menu_button(tr!(layout.layout_templates), |ui| {
                palette::templates(ui, draft);
            });
        });
    }
    if let Some(command) = ctx.data_mut(|data| {
        let id = egui::Id::unique("map-interface-canvas-command");
        let command = data.get_temp::<editing::Command>(id);
        data.remove::<editing::Command>(id);
        command
    }) {
        editing::run(&ctx, draft, command, &art);
    }
    editing::confirm_delete(&ctx, draft);
    let (art_pending, art_unavailable) = art.status();
    view::PaintedCanvas {
        frame: ctx.cumulative_frame_nr(),
        viewport: ctx.viewport_id(),
        layer: ui.layer_id(),
        visible: area.intersect(ui.clip_rect()).intersect(screen),
        screen,
        pixels_per_point: ctx.pixels_per_point(),
        configuration: view::Configuration::read(&ctx),
        draft: draft.clone(),
        selected: view::selected(&ctx, draft),
        selected_components: view::selected_components(&ctx, draft),
        art_pending,
        art_unavailable,
    }
    .publish(&ctx);
    egui::Frame::new()
        .fill(crate::ui_theme::PANEL)
        .inner_margin(egui::Margin::symmetric(10, 3))
        .show(ui, |ui| {
            toolbar_row(ui, "interface-artboard-status", |ui| {
                ui.label(
                    egui::RichText::new(format!("{:.0} × {:.0}", size.x, size.y))
                        .monospace()
                        .size(10.)
                        .color(crate::ui_theme::MUTED),
                );
                ui.separator();
                let count = editing::indices(&ctx, draft).len();
                if count > 1 {
                    ui.label(tr!(layout.selected_count, count = count));
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(tr!(layout.selection_help))
                                .weak()
                                .small(),
                        )
                        .truncate(),
                    )
                    .on_hover_text(tr!(layout.selection_help));
                } else if let Some(index) = selected
                    && let Some(part) = draft.parts.get(index)
                {
                    if let Some(parent) = part.parent.as_ref() {
                        if ui.small_button(parent).clicked() {
                            set_selected_part(&ctx, find_part_index(draft, parent));
                        }
                        ui.label("/");
                    }
                    ui.label(egui::RichText::new(&part.name).size(11.));
                    let extent = art.size(draft, index, 0);
                    ui.label(
                        egui::RichText::new(format!("{:.0} × {:.0}", extent.x, extent.y))
                            .monospace()
                            .size(10.)
                            .color(crate::ui_theme::MUTED),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(tr!(layout.artboard))
                            .size(11.)
                            .color(crate::ui_theme::MUTED),
                    );
                }
            });
        });
}

fn paint_grid(
    painter: &egui::Painter,
    screen: egui::Rect,
    area: egui::Rect,
    scale: f32,
    step: f32,
) {
    let clip = painter.with_clip_rect(screen.intersect(area));
    let spacing = step * scale;
    if spacing < 4. {
        return;
    }
    let color = egui::Color32::from_white_alpha(10);
    let first_x = ((area.left() - screen.left()) / spacing).max(0.).floor();
    let first_y = ((area.top() - screen.top()) / spacing).max(0.).floor();
    let mut x = screen.left() + first_x * spacing;
    while x < screen.right().min(area.right()) {
        clip.line_segment(
            [egui::pos2(x, screen.top()), egui::pos2(x, screen.bottom())],
            egui::Stroke::new(1., color),
        );
        x += spacing;
    }
    let mut y = screen.top() + first_y * spacing;
    while y < screen.bottom().min(area.bottom()) {
        clip.line_segment(
            [egui::pos2(screen.left(), y), egui::pos2(screen.right(), y)],
            egui::Stroke::new(1., color),
        );
        y += spacing;
    }
}

fn paint_rulers(
    painter: &egui::Painter,
    area: egui::Rect,
    screen: egui::Rect,
    size: egui::Vec2,
    scale: f32,
) {
    let background = egui::Color32::from_rgb(23, 28, 35);
    painter.rect_filled(
        egui::Rect::from_min_max(area.min, egui::pos2(area.right(), area.top() + 20.)),
        0.,
        background,
    );
    painter.rect_filled(
        egui::Rect::from_min_max(area.min, egui::pos2(area.left() + 26., area.bottom())),
        0.,
        background,
    );
    let step = if scale > 1.5 {
        50.
    } else if scale > 0.65 {
        100.
    } else if scale > 0.3 {
        200.
    } else {
        400.
    };
    let ink = egui::Color32::from_rgb(112, 126, 142);
    let font = egui::FontId::monospace(9.);
    let mut x = 0.;
    while x <= size.x {
        let point = screen.left() + x * scale;
        if point >= area.left() + 28. && point <= area.right() {
            painter.line_segment(
                [
                    egui::pos2(point, area.top() + 14.),
                    egui::pos2(point, area.top() + 20.),
                ],
                egui::Stroke::new(1., ink),
            );
            painter.text(
                egui::pos2(point + 3., area.top() + 4.),
                egui::Align2::LEFT_TOP,
                format!("{x:.0}"),
                font.clone(),
                ink,
            );
        }
        x += step;
    }
    let mut y = 0.;
    while y <= size.y {
        let point = screen.top() + y * scale;
        if point >= area.top() + 22. && point <= area.bottom() {
            painter.line_segment(
                [
                    egui::pos2(area.left() + 20., point),
                    egui::pos2(area.left() + 26., point),
                ],
                egui::Stroke::new(1., ink),
            );
            painter.text(
                egui::pos2(area.left() + 3., point + 3.),
                egui::Align2::LEFT_TOP,
                format!("{y:.0}"),
                font.clone(),
                ink,
            );
        }
        y += step;
    }
}

#[derive(Clone)]
struct Marquee {
    origin: egui::Pos2,
    previous: Vec<usize>,
}

fn marquee(
    ui: &egui::Ui,
    draft: &Draft,
    art: &PreviewArt,
    response: &egui::Response,
    screen: egui::Rect,
    scale: f32,
    painter: &egui::Painter,
) {
    let ctx = ui.ctx();
    let id = egui::Id::unique("map-interface-marquee");
    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some((point, delta)) = response
            .interact_pointer_pos()
            .zip(response.total_drag_delta())
    {
        let additive = ui.input(|input| {
            input.modifiers.shift || input.modifiers.command || input.modifiers.ctrl
        });
        let start = Marquee {
            origin: point - delta,
            previous: if additive {
                editing::indices(ctx, draft)
            } else {
                Vec::new()
            },
        };
        ctx.data_mut(|data| data.insert_temp(id, start));
    }
    if (response.dragged_by(egui::PointerButton::Primary)
        || response.drag_stopped_by(egui::PointerButton::Primary))
        && let Some(start) = ctx.data(|data| data.get_temp::<Marquee>(id))
        && let Some(point) = response.interact_pointer_pos()
    {
        let bounds = egui::Rect::from_two_pos(start.origin, point);
        let mut selection = start.previous;
        for name in &draft.roots {
            let Some(index) = find_part_index(draft, name) else {
                continue;
            };
            if let Ok(rect) = art.component_rect(draft, index, screen.size() / scale) {
                let hit = egui::Rect::from_min_size(
                    screen.min + rect.min.to_vec2() * scale,
                    (rect.size() * scale).max(egui::vec2(8., 8.)),
                );
                if bounds.intersects(hit) && !selection.contains(&index) {
                    selection.push(index);
                }
            }
        }
        editing::select(ctx, draft, &selection);
        let painter = painter.with_clip_rect(screen.intersect(painter.clip_rect()));
        painter.rect_filled(bounds, 0., crate::ui_theme::ACCENT.gamma_multiply(0.12));
        painter.rect_stroke(
            bounds,
            0.,
            egui::Stroke::new(1., crate::ui_theme::ACCENT),
            egui::StrokeKind::Inside,
        );
    }
    if !ui.input(|input| input.pointer.primary_down()) {
        ctx.data_mut(|data| data.remove::<Marquee>(id));
    }
}

fn nudge_selection(ui: &egui::Ui, draft: &mut Draft, grid_step: f32) {
    let shift = ui.input(|input| input.modifiers.shift);
    let modifiers = if shift {
        egui::Modifiers::SHIFT
    } else {
        egui::Modifiers::NONE
    };
    let step = if shift { grid_step } else { 1. };
    let delta = ui.ctx().input_mut(|input| {
        let mut delta = egui::Vec2::ZERO;
        for (key, vector) in [
            (egui::Key::ArrowLeft, egui::vec2(-1., 0.)),
            (egui::Key::ArrowRight, egui::vec2(1., 0.)),
            (egui::Key::ArrowUp, egui::vec2(0., -1.)),
            (egui::Key::ArrowDown, egui::vec2(0., 1.)),
        ] {
            if input.consume_key(modifiers, key) {
                delta += vector * step;
            }
        }
        delta
    });
    if delta == egui::Vec2::ZERO {
        return;
    }
    editing::report(
        ui.ctx(),
        editing::translate(draft, &editing::indices(ui.ctx(), draft), delta),
    );
}

fn empty_artboard(ui: &mut egui::Ui, screen: egui::Rect, draft: &mut Draft) {
    if screen.width() < 165. || screen.height() < 100. {
        return;
    }
    let width = (screen.width() - 36.).min(340.);
    let card = egui::Rect::from_center_size(screen.center(), egui::vec2(width, 146.));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(card)
            .layout(egui::Layout::top_down(egui::Align::Center)),
        |ui| {
            ui.add_space(12.);
            ui.label(
                egui::RichText::new(tr!(layout.blank_interface))
                    .size(19.)
                    .color(crate::ui_theme::TEXT),
            );
            ui.add_space(12.);
            let add_buttons = |ui: &mut egui::Ui| {
                if width >= 280. {
                    ui.add_space(((ui.available_width() - 254.) * 0.5).max(0.));
                }
                if ui.button(tr!(layout.add_text)).clicked() {
                    palette::insert(ui.ctx(), draft, ComponentKind::Text, None, None);
                }
                if ui.button(tr!(layout.add_button)).clicked() {
                    palette::insert(ui.ctx(), draft, ComponentKind::Button, None, None);
                }
            };
            if width < 280. {
                ui.vertical_centered(add_buttons);
            } else {
                ui.horizontal(add_buttons);
            }
            ui.add_space(8.);
            ui.menu_button(tr!(layout.start_layout_template), |ui| {
                palette::templates(ui, draft);
            });
        },
    );
}

pub(super) fn add_template(draft: &mut Draft, template: usize) -> usize {
    let (kind, hold, labels) = match template {
        1 => (
            ComponentKind::Row,
            "Bottom",
            vec!["行动一", "行动二", "行动三"],
        ),
        2 => (ComponentKind::Row, "TopRight", vec!["资金", "电力"]),
        _ => (
            ComponentKind::Column,
            "TopLeft",
            vec!["任务目标", "在此填写任务内容"],
        ),
    };
    let root = add_part(draft, None, kind);
    let root_name = draft.parts[root].name.clone();
    for (key, value) in [("Hold", hold), ("X", "24"), ("Y", "24"), ("Gap", "8")] {
        *field_mut_or_insert(&mut draft.parts[root], key, value) = value.to_owned();
    }
    for (offset, label) in labels.into_iter().enumerate() {
        let parent = find_part_index(draft, &root_name).unwrap();
        let child_kind = if template == 1 {
            ComponentKind::Button
        } else {
            ComponentKind::Text
        };
        let child = add_part(draft, Some(parent), child_kind);
        *field_mut_or_insert(&mut draft.parts[child], "Label", label) = label.to_owned();
        if template == 2 {
            let value = if offset == 0 { "Credits" } else { "Power" };
            *field_mut_or_insert(&mut draft.parts[child], "Value", value) = value.to_owned();
        }
    }
    find_part_index(draft, &root_name).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_are_valid_and_preserve_existing_components() {
        let mut draft = Draft::default();
        let existing = add_part(&mut draft, None, ComponentKind::Text);
        let original = draft.parts[existing].clone();
        for template in 0..3 {
            let root = add_template(&mut draft, template);
            assert!(draft.parts[root].parent.is_none());
            draft.validate().unwrap();
        }
        assert_eq!(draft.parts[0], original);
        assert_eq!(draft.roots.len(), 4);
    }
}
