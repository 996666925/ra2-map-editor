//! Shared viewport-first layout. Inspector scrolling never changes the canvas.
use super::*;

pub(super) struct PreviewPanes {
    pub settings: Option<egui::Ui>,
    pub canvas: egui::Ui,
}

pub(super) fn preview_panes(
    ui: &mut egui::Ui,
    salt: &'static str,
    selection: Option<&PreviewSelection>,
) -> PreviewPanes {
    let id = ui.make_persistent_id(("preview-panes", salt));
    let mut open = ui.ctx().data_mut(|data| {
        data.get_persisted::<bool>(id)
            .unwrap_or(ui.available_width() >= 560.)
    });
    egui::Frame::new()
        .fill(theme::TAB_BAR)
        .inner_margin(egui::Margin::symmetric(4, 1))
        .show(ui, |ui| {
            theme::toolbar_style(ui);
            theme::right_to_left(ui, |ui| {
                if ui
                    .add(theme::workspace_tab(
                        (
                            theme::Glyph::Settings.atom(theme::ICON),
                            tr!(common.preview_settings),
                        ),
                        open,
                    ))
                    .clicked()
                {
                    open = !open;
                }
                let title = selection.map_or(tr!(common.preview), |s| s.name.as_str());
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    theme::panel_title(ui, theme::Glyph::Canvas, title).on_hover_text(title);
                });
            });
        });
    ui.ctx().data_mut(|data| data.insert_persisted(id, open));
    let area = ui.available_rect_before_wrap();
    ui.allocate_rect(area, egui::Sense::hover());
    let mut canvas_rect = area;
    let settings = if open && area.width() > 248. {
        let width_id = id.with("width");
        let max_width = (area.width() * 0.46).clamp(240., 420.);
        let mut width = ui
            .ctx()
            .data_mut(|data| data.get_persisted::<f32>(width_id).unwrap_or(280.))
            .clamp(240., max_width);
        let divider_x = area.right() - width - 8.;
        let divider = egui::Rect::from_min_max(
            egui::pos2(divider_x, area.top()),
            egui::pos2(divider_x + 8., area.bottom()),
        );
        let drag = ui.interact(divider, id.with("resize"), egui::Sense::drag());
        if drag.dragged() {
            width = (width - ui.input(|input| input.pointer.delta().x)).clamp(240., max_width);
        }
        let resizing = drag.hovered() || drag.dragged();
        drag.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        ui.ctx()
            .data_mut(|data| data.insert_persisted(width_id, width));
        let rect = egui::Rect::from_min_max(egui::pos2(area.right() - width, area.top()), area.max);
        canvas_rect.max.x = rect.left() - 8.;
        ui.painter().rect_filled(rect, 0., theme::PANEL);
        ui.painter().vline(
            rect.left() - 4.,
            area.y_range(),
            egui::Stroke::new(1., theme::BORDER.gamma_multiply(0.72)),
        );
        if resizing {
            ui.painter().vline(
                rect.left() - 4.,
                area.y_range(),
                egui::Stroke::new(1., theme::ACCENT),
            );
        }
        let rect = rect.shrink(6.);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(id.with("settings"))
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        child.set_width(rect.width());
        child.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        child.spacing_mut().slider_width = (rect.width() - 90.).clamp(48., 140.);
        Some(child)
    } else {
        None
    };
    let mut canvas = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id.with("canvas"))
            .max_rect(canvas_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    canvas.set_clip_rect(canvas_rect.intersect(ui.clip_rect()));
    PreviewPanes { settings, canvas }
}

/// Keep transient worker/export messages out of wrapped control rows.
/// Even the empty state owns one line, so rapid requests cannot move widgets.
pub(super) fn status_line(ui: &mut egui::Ui, text: &str) {
    let size = egui::vec2(
        ui.available_width(),
        ui.text_style_height(&egui::TextStyle::Small),
    );
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    if !text.is_empty() {
        ui.put(
            rect,
            egui::Label::new(egui::RichText::new(text).small()).truncate(),
        )
        .on_hover_text(text);
    }
}
