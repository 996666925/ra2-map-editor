//! Insertion is available throughout a session, including templates on used canvases.
use super::*;

fn selected_container(ctx: &egui::Context, draft: &Draft) -> Option<usize> {
    let selected = editing::indices(ctx, draft);
    let [index] = selected.as_slice() else {
        return None;
    };
    matches!(
        field(&draft.parts[*index], "Type").and_then(ComponentKind::parse),
        Some(ComponentKind::Row | ComponentKind::Column)
    )
    .then_some(*index)
}

/// Like the map tools, show captions when there is room and retain the
/// same drag sources when the workspace switches to compact mode.
pub fn insertion_tools(ui: &mut egui::Ui, draft: &mut Draft) -> bool {
    use crate::ui_theme as theme;
    let parent = selected_container(ui.ctx(), draft);
    let mut changed = false;
    let space = ui.available_width();
    let spacing = ui.spacing().item_spacing.x;
    let widths = ComponentKind::ALL.map(|kind| theme::icon_button_width(ui, kind.label(), 44.));
    let template_width = theme::icon_button_width(ui, tr!(layout.layout_templates), 0.);
    let tools_width = space - template_width - spacing * ComponentKind::ALL.len() as f32;
    let captions = tools_width >= widths.iter().sum::<f32>();
    let icons = tools_width >= 28. * ComponentKind::ALL.len() as f32;
    if icons {
        ui.add_enabled_ui(draft.parts.len() < 512, |ui| {
            for (kind, width) in ComponentKind::ALL.into_iter().zip(widths) {
                let parent = parent.filter(|_| ComponentKind::CHILDREN.contains(&kind));
                let name = tr!(layout.insert_component, kind = kind.label());
                let response = ui
                    .add_sized(
                        [if captions { width } else { 28. }, 26.],
                        egui::Button::selectable(false, "").sense(egui::Sense::click_and_drag()),
                    )
                    .accessible_name(&name)
                    .on_hover_cursor(egui::CursorIcon::Grab);
                let rect = response.rect;
                let painter = ui.painter_at(rect);
                panel::icon(
                    &painter,
                    rect.left_center() + egui::vec2(14., 0.),
                    kind.name(),
                );
                if captions {
                    painter.text(
                        rect.left_center() + egui::vec2(27., 0.),
                        egui::Align2::LEFT_CENTER,
                        kind.label(),
                        egui::FontId::proportional(12.),
                        theme::TEXT,
                    );
                }
                let target = parent.map_or(name, |index| {
                    format!(
                        "{} · {}",
                        tr!(layout.add_selected_container),
                        draft.parts[index].name
                    )
                });
                let mut hint = format!("{target}\n{}", tr!(layout.drag_to_insert));
                if ComponentKind::CHILDREN.contains(&kind) {
                    hint.push('\n');
                    hint.push_str(tr!(layout.drop_into_group));
                }
                let response = response.on_hover_text(hint);
                response.dnd_set_drag_payload(kind);
                if response.clicked() {
                    changed |= insert(ui.ctx(), draft, kind, parent, None);
                }
            }
        });
        ui.separator();
    }
    ui.menu_button(
        if icons {
            tr!(layout.layout_templates)
        } else {
            tr!(layout.insert)
        },
        |ui| {
            if !icons {
                if components(ui, draft, None) {
                    changed = true;
                    ui.close();
                }
                ui.separator();
            }
            changed |= templates(ui, draft);
        },
    );
    changed
}

fn placement(origin: egui::Vec2, size: egui::Vec2, screen: egui::Vec2) -> egui::Vec2 {
    origin
        .round()
        .clamp(egui::Vec2::ZERO, (screen - size).max(egui::Vec2::ZERO))
}

pub(super) fn insert(
    ctx: &egui::Context,
    draft: &mut Draft,
    kind: ComponentKind,
    parent: Option<usize>,
    position: Option<egui::Pos2>,
) -> bool {
    if draft.parts.len() >= 512 {
        return editing::report(ctx, Err(anyhow::anyhow!("{}", tr!(layout.component_limit))));
    }
    let index = add_part(draft, parent, kind);
    if parent.is_none() {
        let size = PreviewArt::default().size(draft, index, 0);
        let screen = canvas::screen_size(ctx);
        let cascade = (draft.roots.len() - 1) % 8;
        let center = (screen - size) * 0.5 + egui::Vec2::splat(cascade as f32 * 16.);
        let pos = placement(position.map_or(center, |p| p.to_vec2()), size, screen);
        for (key, value) in [("X", pos.x), ("Y", pos.y)] {
            *field_mut_or_insert(&mut draft.parts[index], key, "") =
                (value.round() as i32).to_string();
        }
    }
    set_selected_part(ctx, Some(index));
    ctx.data_mut(|d| d.remove::<String>(egui::Id::unique(COMPONENT_FILTER_ID)));
    ctx.request_repaint();
    true
}

pub(super) struct DropPreview {
    pub(super) position: egui::Vec2,
    bounds: egui::Rect,
    kind: ComponentKind,
}

impl DropPreview {
    pub(super) fn paint(self, painter: &egui::Painter) {
        use crate::ui_theme::{ACCENT, BACKGROUND};
        let clip = painter.clip_rect();
        let stroke = egui::Stroke::new(1., ACCENT);
        let bounds = self.bounds;
        painter.vline(bounds.left(), clip.y_range(), stroke);
        painter.hline(clip.x_range(), bounds.top(), stroke);
        painter.rect_filled(bounds, 1., ACCENT.gamma_multiply(0.20));
        painter.rect_stroke(bounds, 1., stroke, egui::StrokeKind::Inside);
        let label = format!(
            "{}   {:.0}, {:.0}",
            self.kind.label(),
            self.position.x,
            self.position.y
        );
        let text = painter.layout_no_wrap(label, egui::FontId::proportional(12.), BACKGROUND);
        let extent = text.size() + egui::vec2(12., 6.);
        let top = if bounds.top() - extent.y - 6. >= clip.top() {
            bounds.top() - extent.y - 6.
        } else {
            bounds.bottom() + 6.
        };
        let min = egui::pos2(bounds.left(), top)
            .min(clip.max - extent)
            .max(clip.min);
        painter.rect_filled(egui::Rect::from_min_size(min, extent), 3., ACCENT);
        painter.galley(min + egui::vec2(6., 3.), text, BACKGROUND);
    }
}

// Measure the same initial fields as insertion in an isolated one-part draft.
// No live draft changes or new names are needed until a valid release.
pub(super) fn canvas_drop(
    ui: &egui::Ui,
    draft: &mut Draft,
    screen: egui::Rect,
    scale: f32,
) -> Option<DropPreview> {
    let ctx = ui.ctx();
    let kind = egui::DragAndDrop::payload::<ComponentKind>(ctx)?;
    let cursor = ctx
        .pointer_hover_pos()
        .filter(|p| screen.intersect(ui.clip_rect()).contains(*p))?;
    let mut pos = (cursor - screen.min) / scale;
    let view = view::Configuration::read(ctx);
    if view.snap && !ctx.input(|i| i.modifiers.alt) {
        let grid = view.grid_step as f32;
        pos = (pos / grid).round() * grid;
    }
    let mut sample = Draft::default();
    let index = add_part(&mut sample, None, *kind);
    let size = PreviewArt::default().size(&sample, index, 0);
    let footprint = renderer::pick_size(size.max(egui::Vec2::splat(1.)) * scale);
    // Keep empty components reachable without letting viewport zoom change the saved position.
    pos = placement(pos, renderer::pick_size(size), canvas::screen_size(ctx));
    if ui.input(|input| input.pointer.primary_released()) {
        insert(ctx, draft, *kind, None, Some(pos.to_pos2()));
        egui::DragAndDrop::clear_payload(ctx);
        return None;
    }
    Some(DropPreview {
        position: pos,
        bounds: egui::Rect::from_min_size(screen.min + pos * scale, footprint),
        kind: *kind,
    })
}

pub(super) fn components(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    position: Option<egui::Pos2>,
) -> bool {
    let mut changed = false;
    let parent = position
        .is_none()
        .then(|| selected_container(ui.ctx(), draft))
        .flatten();
    ui.add_enabled_ui(draft.parts.len() < 512, |ui| {
        for kind in ComponentKind::ALL {
            let parent = parent.filter(|_| ComponentKind::CHILDREN.contains(&kind));
            if ui.button(kind.label()).clicked() {
                changed |= insert(ui.ctx(), draft, kind, parent, position);
            }
        }
    });
    changed
}

pub(super) fn templates(ui: &mut egui::Ui, draft: &mut Draft) -> bool {
    let mut changed = false;
    ui.add_enabled_ui(draft.parts.len() <= 508, |ui| {
        for (template, label) in [
            (0, tr!(layout.mission_information)),
            (1, tr!(layout.bottom_action_bar)),
            (2, tr!(layout.resource_status)),
        ] {
            if ui.button(label).clicked() {
                let index = canvas::add_template(draft, template);
                set_selected_part(ui.ctx(), Some(index));
                changed = true;
                ui.close();
            }
        }
    });
    changed
}
