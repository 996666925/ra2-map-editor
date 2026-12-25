//! Artboard, view controls and canvas-only commands for the map UI workspace.
use super::*;

pub(super) const CUSTOM_SIZE_ID: &str = "map-interface-custom-screen-size";
const LAST_SCALE_ID: &str = "map-interface-canvas-scale";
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

pub(super) const FOCUS_SELECTION: &str = "map-interface-focus-selection";

pub(super) fn request_focus(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(FOCUS_SELECTION), true));
    ctx.request_repaint();
}

pub(super) fn show(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
) {
    let ctx = ui.ctx().clone();
    let art = PreviewArt::read(&ctx, draft, resources);
    let mut view = view::Configuration::read(&ctx);
    let old_screen = view.screen;
    let was_preview = view.preview_only;
    canvas_tools::toolbar(ui, draft, &art, &mut view);
    let mut zoom = view.zoom;
    let mut pan = egui::vec2(view.pan_points[0], view.pan_points[1]);
    let preview_only = view.preview_only;
    let size = egui::vec2(view.screen[0] as f32, view.screen[1] as f32);
    let mut fit_view = view.screen != old_screen && was_preview == preview_only;
    if !preview_only {
        editing::message(ui);
    }

    let available = ui.available_size().max(egui::vec2(1., 1.));
    let footer_height = (24. + 6. + ui.spacing().item_spacing.y).min(available.y);
    let (area, response) = ui.allocate_exact_size(
        egui::vec2(available.x, (available.y - footer_height).max(1.)),
        egui::Sense::click_and_drag(),
    );
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 0., crate::ui_theme::BACKGROUND);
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
    let can_navigate = ui.is_enabled()
        && !ctx.text_edit_focused()
        && !egui::Popup::is_any_open(&ctx)
        && !super::modal_open(&ctx)
        && !ctx.input(|input| input.pointer.any_down());
    let focus = ctx
        .data_mut(|data| data.remove_temp::<bool>(egui::Id::unique(FOCUS_SELECTION)))
        .unwrap_or(false)
        || (can_navigate
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::SHIFT, egui::Key::Num2)));
    if can_navigate
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Home))
    {
        fit_view = true;
    }
    if fit_view {
        zoom = 1.;
        pan = egui::Vec2::ZERO;
    }
    if focus && let Some(selection) = selection_rect(&ctx, draft, &art, size) {
        // Leave some surrounding context and avoid blowing up small text to fill the viewport.
        let extent = selection.size().max(egui::Vec2::splat(1.));
        let scale = (bounds.width() / extent.x).min(bounds.height() / extent.y) * 0.72;
        zoom = (scale.min(4.) / fit_scale).clamp(0.1, 16.);
        pan = (size * 0.5 - selection.center().to_vec2()) * (fit_scale * zoom);
        pan = clamp_preview_pan(pan, bounds, size.x, size.y, fit_scale, zoom);
    }
    if pointer_over_canvas
        && ui.is_enabled()
        && !super::modal_open(&ctx)
        && !egui::Popup::is_any_open(&ctx)
    {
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
    view::Configuration {
        zoom,
        pan_points: [requested_pan.x, requested_pan.y],
        ..view
    }
    .publish(&ctx)
    .expect("GUI view controls are bounded");
    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::unique(PREVIEW_PAN_ID), pan);
        data.insert_temp(egui::Id::unique("map-interface-last-actual-pan"), pan);
        data.insert_temp(egui::Id::unique(LAST_SCALE_ID), scale);
    });
    let screen = egui::Rect::from_center_size(bounds.center() + pan, size * scale);
    painter.rect_filled(
        screen.translate(egui::vec2(0., 5.)),
        0.,
        egui::Color32::from_black_alpha(90),
    );
    painter.rect_filled(screen, 0., egui::Color32::from_rgb(31, 38, 46));
    let grid_step_px = view.grid_step as f32;
    if view.grid && !preview_only {
        paint_grid(&painter, screen, area, scale, grid_step_px);
    }
    painter.rect_stroke(
        screen,
        0.,
        egui::Stroke::new(1., crate::ui_theme::BORDER),
        egui::StrokeKind::Inside,
    );
    let viewport = if preview_only {
        area
    } else {
        egui::Rect::from_min_max(area.min + egui::vec2(26., 20.), area.max)
    };
    let visible = viewport.intersect(ui.clip_rect()).intersect(screen);
    let content = painter.with_clip_rect(visible);
    // Positioned canvas overlays must not advance the parent cursor: the
    // artboard allocation already reserves the space above the status strip.
    let mut canvas_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("map-interface-artboard")
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    canvas_ui.set_clip_rect(visible);
    if !preview_only && !space_pan && editing::accept_shortcuts(ui) {
        if let Some(command) = editing::shortcut(&ctx) {
            editing::run(&ctx, draft, command, &art);
        }
        if pointer_over_canvas && selected_part(&ctx).is_some() {
            nudge_selection(ui, draft, grid_step_px);
        }
    }
    let drop_preview = if !preview_only && canvas_ui.is_enabled() && !super::modal_open(&ctx) {
        palette::canvas_drop(&canvas_ui, draft, screen, scale)
    } else {
        None
    };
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
    if draft.roots.is_empty() && !preview_only && drop_preview.is_none() {
        empty_artboard(&mut canvas_ui, visible, draft);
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
                PreviewRenderer::new(&content, screen, scale, &art, &mut draw_selected)
                    .paint_part(ui, draft, index, None, 0);
            }
        }
    });
    if !preview_only {
        paint_rulers(&painter, area, screen, size, scale);
        selected = draw_selected;
    }
    if selected != selected_part(&ctx) {
        set_selected_part(&ctx, selected);
    }
    let coordinates = drop_preview
        .as_ref()
        .map(|preview| preview.position)
        .or_else(|| {
            ctx.pointer_hover_pos()
                .filter(|p| visible.contains(*p))
                .map(|p| (p - screen.min) / scale)
        });
    if let Some(preview) = drop_preview {
        preview.paint(&content);
    } else if !preview_only && !space_pan {
        marquee(ui, draft, &art, &response, screen, scale, &content);
        if let Some(rect) = selection_rect(&ctx, draft, &art, size) {
            let bounds = egui::Rect::from_min_size(
                screen.min + rect.min.to_vec2() * scale,
                rect.size() * scale,
            );
            let selection = editing::indices(&ctx, draft);
            if selection.len() > 1 {
                content.rect_stroke(
                    bounds.expand(3.),
                    0.,
                    egui::Stroke::new(1., crate::ui_theme::ACCENT),
                    egui::StrokeKind::Outside,
                );
            }
            if renderer::preview_gesture_active(&ctx) {
                alignment_guides(&content, draft, &art, rect, screen, scale, &selection);
            }
            if bounds.intersects(visible) {
                let has_grip = selection
                    .iter()
                    .any(|&index| !draft.parts[index].children.is_empty());
                let measuring = can_navigate
                    && ctx.input(|i| i.modifiers.alt)
                    && canvas_ui.rect_contains_pointer(visible);
                paint_measurements(&painter, area, bounds, rect.size(), has_grip, measuring);
                if measuring {
                    let target = ctx
                        .interaction_snapshot(|state| {
                            (0..draft.parts.len()).rev().find(|i| {
                                !selection.contains(i)
                                    && state.hovered.contains(&renderer::part_id(*i))
                            })
                        })
                        .and_then(|i| art.component_rect(draft, i, size).ok())
                        .unwrap_or_else(|| egui::Rect::from_min_size(egui::Pos2::ZERO, size));
                    measure::distances(&content, screen.min, scale, rect, target);
                }
            }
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
        visible,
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
    canvas_tools::status(ui, draft, &art, coordinates, fit_scale);
}

fn selection_rect(
    ctx: &egui::Context,
    draft: &Draft,
    art: &PreviewArt,
    size: egui::Vec2,
) -> Option<egui::Rect> {
    editing::top_level(draft, &editing::indices(ctx, draft))
        .into_iter()
        .filter_map(|index| art.component_rect(draft, index, size).ok())
        .reduce(egui::Rect::union)
}

/// Compare edges in integer game pixels. Half-pixel centers must really coincide.
/// These guides are feedback only, never an extra rounding step in the document.
fn alignment_guides(
    p: &egui::Painter,
    draft: &Draft,
    art: &PreviewArt,
    rect: egui::Rect,
    screen: egui::Rect,
    scale: f32,
    selected: &[usize],
) {
    let size = (screen.size() / scale).round();
    let mut x = [false; 3];
    let mut y = [false; 3];
    let axes = |r: egui::Rect| [r.min, r.center(), r.max];
    let roots = draft
        .parts
        .iter()
        .enumerate()
        .filter(|(i, part)| part.parent.is_none() && !selected.contains(i))
        .filter_map(|(i, _)| art.component_rect(draft, i, size).ok());
    let points = axes(rect);
    for other in std::iter::once(egui::Rect::from_min_size(egui::Pos2::ZERO, size)).chain(roots) {
        for (i, point) in points.iter().enumerate() {
            for axis in axes(other) {
                x[i] |= point.x == axis.x;
                y[i] |= point.y == axis.y;
            }
        }
    }
    let stroke = egui::Stroke::new(1., crate::ui_theme::GREEN);
    for (i, point) in points.iter().enumerate() {
        let pos = screen.min + point.to_vec2() * scale;
        if x[i] {
            p.vline(pos.x, p.clip_rect().y_range(), stroke);
        }
        if y[i] {
            p.hline(p.clip_rect().x_range(), pos.y, stroke);
        }
    }
}

fn paint_measurements(
    p: &egui::Painter,
    area: egui::Rect,
    bounds: egui::Rect,
    size: egui::Vec2,
    has_grip: bool,
    measuring: bool,
) {
    use crate::ui_theme::{ACCENT, BACKGROUND};
    use egui::{Rect, pos2, vec2};
    let top = area.top() + 20.;
    let left = area.left() + 26.;
    let stroke = egui::Stroke::new(2., ACCENT);
    if bounds.right() > left && bounds.left() < area.right() {
        p.hline(
            bounds.left().max(left)..=bounds.right().min(area.right()),
            top - 1.,
            stroke,
        );
    }
    if bounds.bottom() > top && bounds.top() < area.bottom() {
        p.vline(
            left - 1.,
            bounds.top().max(top)..=bounds.bottom().min(area.bottom()),
            stroke,
        );
    }
    if measuring {
        return;
    }
    let text = p.layout_no_wrap(
        format!("{:.0} × {:.0}", size.x, size.y),
        egui::FontId::monospace(11.),
        BACKGROUND,
    );
    let extent = text.size() + vec2(12., 5.);
    let space = Rect::from_min_max(pos2(left, top), area.max).shrink(3.);
    if space.width() < extent.x || space.height() < extent.y {
        return;
    }
    let above = bounds.top() - extent.y - 9.;
    let y = if !has_grip && above >= space.top() {
        above
    } else {
        bounds.bottom() + 9.
    };
    if y < space.top() || y + extent.y > space.bottom() {
        return;
    }
    let x = (bounds.center().x - extent.x * 0.5).clamp(space.left(), space.right() - extent.x);
    let label = Rect::from_min_size(pos2(x, y), extent);
    p.rect_filled(label, 3., ACCENT);
    p.galley(label.center() - text.size() * 0.5, text, BACKGROUND);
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
    let color = egui::Color32::from_white_alpha(if spacing < 8. { 5 } else { 9 });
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
    let background = crate::ui_theme::TAB_BAR;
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
    // Follow the zoom level, keeping labels readable even on large custom screens.
    let step = [5., 10., 20., 50., 100., 200., 500., 1000., 2000., 5000.]
        .into_iter()
        .find(|step| step * scale >= 50.)
        .unwrap_or(10000.);
    let ink = crate::ui_theme::MUTED;
    let font = egui::FontId::monospace(9.);
    let minor = step / 5.;
    for tick in 0..=(size.x / minor) as usize {
        let x = tick as f32 * minor;
        let point = screen.left() + x * scale;
        if point >= area.left() + 28. && point <= area.right() {
            if !tick.is_multiple_of(5) {
                painter.vline(
                    point,
                    area.top() + 17. ..=area.top() + 20.,
                    egui::Stroke::new(1., crate::ui_theme::BORDER),
                );
                continue;
            }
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
    }
    for tick in 0..=(size.y / minor) as usize {
        let y = tick as f32 * minor;
        let point = screen.top() + y * scale;
        if point >= area.top() + 22. && point <= area.bottom() {
            if !tick.is_multiple_of(5) {
                painter.hline(
                    area.left() + 23. ..=area.left() + 26.,
                    point,
                    egui::Stroke::new(1., crate::ui_theme::BORDER),
                );
                continue;
            }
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
    if screen.width() < 165. || screen.height() < 112. {
        return;
    }
    let width = (screen.width() - 36.).min(340.);
    let row = width >= 264.;
    let height = if row { 113. } else { 143. };
    if screen.height() < height {
        return;
    }
    let card = egui::Rect::from_center_size(screen.center(), egui::vec2(width, height));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(card)
            .layout(egui::Layout::top_down(egui::Align::Center)),
        |ui| {
            ui.label(
                egui::RichText::new(tr!(layout.blank_interface))
                    .size(19.)
                    .color(crate::ui_theme::TEXT),
            );
            ui.add_space(12.);
            let add_buttons = |ui: &mut egui::Ui| {
                let button_size = egui::vec2(126., 30.);
                if row {
                    let inset =
                        (ui.available_width() - button_size.x * 2. - ui.spacing().item_spacing.x)
                            * 0.5;
                    ui.add_space(inset.max(0.));
                }
                for (kind, label) in [
                    (ComponentKind::Text, tr!(layout.add_text)),
                    (ComponentKind::Button, tr!(layout.add_button)),
                ] {
                    if ui
                        .add_sized(button_size, egui::Button::new(label))
                        .clicked()
                    {
                        palette::insert(ui.ctx(), draft, kind, None, None);
                    }
                }
            };
            if row {
                ui.horizontal(add_buttons);
            } else {
                ui.vertical_centered(add_buttons);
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
