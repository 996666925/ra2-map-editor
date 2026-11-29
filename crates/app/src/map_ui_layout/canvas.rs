//! Artboard, view controls and canvas-only commands for the map UI workspace.
use super::*;

const CUSTOM_SIZE_ID: &str = "map-interface-custom-screen-size";
const LAST_SCALE_ID: &str = "map-interface-canvas-scale";
const LAST_FIT_ID: &str = "map-interface-canvas-fit";
const PREVIEW_ONLY_ID: &str = "map-interface-preview-only";
const PRESETS: &[(f32, f32, &str)] = &[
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
    let width = ui.available_width();
    egui::ScrollArea::horizontal()
        .id_salt(id)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.set_width(width);
            ui.horizontal(add_contents);
        });
}

pub(super) fn show(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
) {
    let ctx = ui.ctx().clone();
    let art = PreviewArt::read(&ctx, draft, resources);
    let mut zoom = ctx
        .data(|data| data.get_temp::<f32>(egui::Id::unique(PREVIEW_ZOOM_ID)))
        .unwrap_or(1.)
        .clamp(0.1, 16.);
    let mut pan = ctx
        .data(|data| data.get_temp::<egui::Vec2>(egui::Id::unique(PREVIEW_PAN_ID)))
        .unwrap_or(egui::Vec2::ZERO);
    let mut preview_only = ctx
        .data(|data| data.get_temp::<bool>(egui::Id::unique(PREVIEW_ONLY_ID)))
        .unwrap_or(false);
    let mut grid = ctx
        .data(|data| data.get_temp::<bool>(egui::Id::unique(PREVIEW_GRID_ID)))
        .unwrap_or(true);
    let mut snap = ctx
        .data(|data| data.get_temp::<bool>(egui::Id::unique(PREVIEW_SNAP_ID)))
        .unwrap_or(true);
    let mut grid_step = ctx
        .data(|data| data.get_temp::<usize>(egui::Id::unique(PREVIEW_GRID_STEP_ID)))
        .unwrap_or(1)
        .min(2);
    let mut fit_view = false;
    let old_size = screen_size(&ctx);
    egui::Frame::new()
        .fill(crate::ui_theme::PANEL)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.spacing_mut().button_padding = egui::vec2(8., 6.);
            ui.spacing_mut().interact_size = egui::vec2(32., 32.);
            toolbar_row(ui, "interface-artboard-toolbar", |ui| {
                if ui
                    .add_sized(
                        [48., 32.],
                        egui::Button::selectable(!preview_only, tr!("设计")),
                    )
                    .clicked()
                {
                    preview_only = false;
                }
                if ui
                    .add_sized(
                        [48., 32.],
                        egui::Button::selectable(preview_only, tr!("预览")),
                    )
                    .on_hover_text(tr!("隐藏编辑辅助线，查看界面布局"))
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
                    .width(120.)
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for (index, &(_, _, name)) in PRESETS.iter().enumerate() {
                            ui.selectable_value(&mut preset, index, name);
                        }
                        ui.separator();
                        ui.selectable_value(&mut preset, PRESETS.len(), tr!("自定义尺寸"));
                        if preset == PRESETS.len() {
                            let mut size = screen_size(&ctx);
                            ui.horizontal(|ui| {
                                ui.label(tr!("宽"));
                                ui.add(
                                    egui::DragValue::new(&mut size.x)
                                        .range(320.0..=7680.0)
                                        .speed(1.0),
                                )
                                .accessible_name(tr!("画布宽度"));
                                ui.label(tr!("高"));
                                ui.add(
                                    egui::DragValue::new(&mut size.y)
                                        .range(200.0..=4320.0)
                                        .speed(1.0),
                                )
                                .accessible_name(tr!("画布高度"));
                            });
                            ctx.data_mut(|data| {
                                data.insert_temp(egui::Id::unique(CUSTOM_SIZE_ID), size)
                            });
                        }
                    })
                    .response
                    .accessible_name(tr!("画布尺寸"));
                ctx.data_mut(|data| data.insert_temp(egui::Id::unique(PREVIEW_SIZE_ID), preset));
                if ui
                    .add_sized([80., 32.], egui::Button::new(tr!("适合窗口")))
                    .on_hover_text(tr!("适合窗口 · Home"))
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
                if ui
                    .add_sized(
                        [32., 32.],
                        egui::Button::new(egui::RichText::new("−").size(18.)),
                    )
                    .accessible_name(tr!("缩小"))
                    .on_hover_text(tr!("缩小"))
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
                    .accessible_name(tr!("画布缩放"));
                if ui
                    .add_sized(
                        [32., 32.],
                        egui::Button::new(egui::RichText::new("+").size(18.)),
                    )
                    .accessible_name(tr!("放大"))
                    .on_hover_text(tr!("放大"))
                    .clicked()
                {
                    zoom = (zoom * 1.25).min(16.);
                }
                ui.separator();
                if ui
                    .add_sized([48., 32.], egui::Button::selectable(grid, tr!("网格")))
                    .clicked()
                {
                    grid = !grid;
                }
                if ui
                    .add_sized([48., 32.], egui::Button::selectable(snap, tr!("吸附")))
                    .clicked()
                {
                    snap = !snap;
                }
                egui::ComboBox::from_id_salt("map-interface-grid-step")
                    .width(72.)
                    .selected_text(["4 px", "8 px", "16 px"][grid_step])
                    .show_ui(ui, |ui| {
                        for (index, label) in ["4 px", "8 px", "16 px"].into_iter().enumerate() {
                            ui.selectable_value(&mut grid_step, index, label);
                        }
                    })
                    .response
                    .accessible_name(tr!("网格间距"));
            });
        });
    let size = screen_size(&ctx);
    if size != old_size {
        fit_view = true;
    }
    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::unique(PREVIEW_ONLY_ID), preview_only);
        data.insert_temp(egui::Id::unique(PREVIEW_GRID_ID), grid);
        data.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), snap);
        data.insert_temp(egui::Id::unique(PREVIEW_GRID_STEP_ID), grid_step);
    });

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
    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::unique(PREVIEW_ZOOM_ID), zoom);
        data.insert_temp(egui::Id::unique(PREVIEW_PAN_ID), pan);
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
    let mut selected = selected_part(&ctx).filter(|index| *index < draft.parts.len());
    if response.clicked() && !space_pan && !preview_only {
        selected = None;
    }
    if draft.roots.is_empty() && !preview_only {
        empty_artboard(&mut canvas_ui, screen.intersect(area), draft, &mut selected);
    }
    if !preview_only && !space_pan {
        nudge_selection(ui, draft, selected, &response, grid_step_px);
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
                paint_part(
                    ui,
                    &painter,
                    draft,
                    index,
                    None,
                    screen,
                    scale,
                    &mut HashSet::new(),
                    0,
                    &mut draw_selected,
                    &art,
                );
            }
        }
    });
    if !preview_only {
        selected = draw_selected;
    }
    set_selected_part(&ctx, selected);
    if !preview_only {
        response.context_menu(|ui| {
            ui.label(tr!("添加组件"));
            for (kind, label) in [
                (ComponentKind::Text, tr!("文本")),
                (ComponentKind::Button, tr!("按钮")),
                (ComponentKind::Image, tr!("图片")),
                (ComponentKind::Bar, tr!("进度条")),
                (ComponentKind::List, tr!("列表")),
                (ComponentKind::Row, tr!("横向容器")),
                (ComponentKind::Column, tr!("纵向容器")),
            ] {
                if ui.button(label).clicked() {
                    let index = add_part(draft, None, kind);
                    set_selected_part(&ctx, Some(index));
                    ui.close();
                }
            }
        });
    }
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
                if let Some(index) = selected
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
                        egui::RichText::new(tr!("画布"))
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

fn nudge_selection(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    selected: Option<usize>,
    response: &egui::Response,
    grid_step: f32,
) {
    let pointer_over_canvas = ui
        .input(|input| input.pointer.hover_pos())
        .is_some_and(|pointer| response.rect.contains(pointer));
    if !pointer_over_canvas || ui.ctx().text_edit_focused() || super::modal_open(ui.ctx()) {
        return;
    }
    let Some(index) = selected.filter(|index| draft.parts[*index].parent.is_none()) else {
        return;
    };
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
    let part = &mut draft.parts[index];
    let hold = field(part, "Hold")
        .unwrap_or("TopLeft")
        .to_ascii_lowercase();
    let dx = if matches!(hold.as_str(), "topright" | "right" | "bottomright") {
        -delta.x
    } else {
        delta.x
    };
    let dy = if matches!(hold.as_str(), "bottomleft" | "bottom" | "bottomright") {
        -delta.y
    } else {
        delta.y
    };
    for (key, increment) in [("X", dx), ("Y", dy)] {
        if increment != 0. {
            let value = field(part, key)
                .and_then(|value| value.parse::<f32>().ok())
                .unwrap_or(0.);
            *field_mut_or_insert(part, key, "0") = (value + increment).round().to_string();
        }
    }
}

fn empty_artboard(
    ui: &mut egui::Ui,
    screen: egui::Rect,
    draft: &mut Draft,
    selected: &mut Option<usize>,
) {
    if screen.width() < 165. || screen.height() < 100. {
        return;
    }
    let width = (screen.width() - 36.).min(340.);
    let card = egui::Rect::from_center_size(screen.center(), egui::vec2(width, 146.));
    let mut added = None;
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(card)
            .layout(egui::Layout::top_down(egui::Align::Center)),
        |ui| {
            ui.add_space(12.);
            ui.label(
                egui::RichText::new(tr!("空白界面"))
                    .size(19.)
                    .color(crate::ui_theme::TEXT),
            );
            ui.add_space(12.);
            let add_buttons = |ui: &mut egui::Ui| {
                if width >= 280. {
                    ui.add_space(((ui.available_width() - 254.) * 0.5).max(0.));
                }
                if ui.button(tr!("＋ 添加文本组件")).clicked() {
                    added = Some(add_part(draft, None, ComponentKind::Text));
                }
                if ui.button(tr!("＋ 添加按钮组件")).clicked() {
                    added = Some(add_part(draft, None, ComponentKind::Button));
                }
            };
            if width < 280. {
                ui.vertical_centered(add_buttons);
            } else {
                ui.horizontal(add_buttons);
            }
            ui.add_space(8.);
            ui.menu_button(tr!("从布局模板开始"), |ui| {
                for (template, label) in [
                    (0, tr!("任务信息")),
                    (1, tr!("底部操作栏")),
                    (2, tr!("资源状态")),
                ] {
                    if ui.button(label).clicked() {
                        added = Some(add_template(draft, template));
                        ui.close();
                    }
                }
            });
        },
    );
    if let Some(index) = added {
        *selected = Some(index);
    }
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
