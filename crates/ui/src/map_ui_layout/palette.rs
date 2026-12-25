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

fn tool(
    ui: &mut egui::Ui,
    width: f32,
    kind: ComponentKind,
    parent: Option<usize>,
    draft: &mut Draft,
) -> bool {
    let label = kind.label();
    let response = ui
        .add_sized(
            [width, 48.],
            egui::Button::new("").sense(egui::Sense::click_and_drag()),
        )
        .accessible_name(tr!(layout.insert_component, kind = label))
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text(if let Some(index) = parent {
            format!(
                "{} · {}\n{}",
                tr!(layout.add_selected_container),
                draft.parts[index].name,
                tr!(layout.drag_to_insert)
            )
        } else {
            tr!(layout.drag_to_insert).to_owned()
        });
    let center = response.rect.center();
    panel::icon(ui.painter(), center - egui::vec2(0., 9.), kind.name());
    ui.painter_at(response.rect).text(
        center + egui::vec2(0., 11.),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(12.),
        crate::ui_theme::TEXT,
    );
    response.dnd_set_drag_payload(kind);
    response.clicked() && insert(ui.ctx(), draft, kind, parent, None)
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
        let pos = position
            .map_or(center, |p| p.to_vec2())
            .clamp(egui::Vec2::ZERO, (screen - size).max(egui::Vec2::ZERO));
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

// A palette drag only writes to the document on a valid release. Hovering
// elsewhere, dropping outside the artboard and Escape leave no partial part.
pub(super) fn canvas_drop(ui: &egui::Ui, draft: &mut Draft, screen: egui::Rect, scale: f32) {
    let ctx = ui.ctx();
    let Some(kind) = egui::DragAndDrop::payload::<ComponentKind>(ctx) else {
        return;
    };
    let Some(cursor) = ctx
        .pointer_hover_pos()
        .filter(|p| screen.intersect(ui.clip_rect()).contains(*p))
    else {
        return;
    };
    let mut pos = (cursor - screen.min) / scale;
    let view = view::Configuration::read(ctx);
    if view.snap {
        let grid = view.grid_step as f32;
        pos = (pos / grid).round() * grid;
    }
    let point = screen.min + pos * scale;
    let painter = ui
        .painter()
        .with_clip_rect(screen.intersect(ui.clip_rect()));
    let stroke = egui::Stroke::new(1., crate::ui_theme::ACCENT);
    painter.vline(point.x, screen.y_range(), stroke);
    painter.hline(screen.x_range(), point.y, stroke);
    painter.text(
        point + egui::vec2(6., 6.),
        egui::Align2::LEFT_TOP,
        format!("{}  {:.0}, {:.0}", kind.label(), pos.x, pos.y),
        egui::FontId::proportional(13.),
        crate::ui_theme::ACCENT,
    );
    if ui.input(|input| input.pointer.primary_released()) {
        insert(ctx, draft, *kind, None, Some(pos.to_pos2()));
        egui::DragAndDrop::clear_payload(ctx);
    }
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

pub(super) fn library(ui: &mut egui::Ui, draft: &mut Draft) -> bool {
    let mut changed = false;
    let parent = selected_container(ui.ctx(), draft);
    // Selection only changes insertion targets, never the positions of tree rows.
    egui::CollapsingHeader::new(tr!(layout.component_library))
        .default_open(true)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4., 4.);
            let width = ((ui.available_width() - 12.) / 4.).floor();
            ui.add_enabled_ui(draft.parts.len() < 512, |ui| {
                for row in [&ComponentKind::ALL[..4], &ComponentKind::ALL[4..]] {
                    ui.horizontal(|ui| {
                        for &kind in row {
                            let target = parent.filter(|_| ComponentKind::CHILDREN.contains(&kind));
                            changed |= tool(ui, width, kind, target, draft);
                        }
                    });
                }
            });
            ui.add_space(2.);
            ui.menu_button(tr!(layout.layout_templates), |ui| {
                changed |= templates(ui, draft);
            });
        });
    changed
}
