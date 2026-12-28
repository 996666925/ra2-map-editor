use super::*;
use egui::{Color32, Rect, Response, Stroke, Ui, pos2, vec2};

pub(super) fn view_button(ui: &mut Ui, name: &str, list: bool, active: bool) -> Response {
    let button = ui.add_sized([26., 22.], egui::Button::selectable(active, ""));
    let painter = ui.painter();
    let origin = button.rect.center() - vec2(7., 6.);
    let color = if active { theme::ACCENT } else { theme::TEXT };
    if list {
        for y in [0., 5., 10.] {
            for (x, width) in [(0., 3.), (5., 9.)] {
                painter.rect_filled(
                    Rect::from_min_size(origin + vec2(x, y), vec2(width, 2.)),
                    0,
                    color,
                );
            }
        }
    } else {
        for y in [0., 7.] {
            for x in [0., 8.] {
                painter.rect_filled(
                    Rect::from_min_size(origin + vec2(x, y), vec2(6., 5.)),
                    1,
                    color,
                );
            }
        }
    }
    button.accessible_name(name).on_hover_text(name)
}

fn paint_image(ui: &Ui, bounds: Rect, texture: &egui::TextureHandle) {
    let size = texture.resolution_vec2();
    let scale = (bounds.width() / size.x)
        .min(bounds.height() / size.y)
        .min(8.);
    let dest = Rect::from_center_size(bounds.center(), size * scale);
    ui.painter().image(
        texture.id(),
        dest,
        Rect::from_min_max(egui::Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
}

pub(super) fn file_button(
    ui: &Ui,
    response: Response,
    entry: &preview::CatalogEntry,
    image: Option<&Option<egui::TextureHandle>>,
    selected: bool,
    keyboard: bool,
    compact: bool,
) -> Response {
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, &entry.name)
    });
    let tile = response.rect;
    let painter = ui.painter().with_clip_rect(tile);
    let highlighted = keyboard || response.has_focus() || response.hovered();
    let fill = if selected {
        ui.visuals().selection.bg_fill
    } else if highlighted {
        theme::HOVER
    } else {
        Color32::TRANSPARENT
    };
    painter.rect_filled(tile, if compact { 0 } else { 2 }, fill);
    let mut slot = tile.shrink(3.);
    if compact {
        slot.set_width(52.);
    } else {
        slot.max.y -= 18.;
    }
    painter.rect_filled(slot, 2, theme::TAB_BAR);
    let texture = image.and_then(Option::as_ref);
    if let Some(texture) = texture {
        paint_image(ui, slot.shrink(2.), texture);
    } else {
        let label = if thumbnails::supported(entry.kind) && image.is_none() {
            "…".to_owned()
        } else {
            entry
                .name
                .rsplit('.')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase()
        };
        painter.text(
            slot.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::monospace(12.),
            theme::MUTED,
        );
    }
    let label = |text: &str, y: f32, size: f32, color| {
        let left = if compact {
            slot.right() + 8.
        } else {
            tile.left() + 2.
        };
        let galley = egui::WidgetText::from(egui::RichText::new(text).size(size)).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            tile.right() - left - 2.,
            egui::TextStyle::Body,
        );
        let x = if compact {
            left
        } else {
            tile.center().x - galley.size().x / 2.
        };
        painter.galley(pos2(x, y - galley.size().y / 2.), galley, color);
    };
    let title = if selected {
        Color32::WHITE
    } else if keyboard {
        theme::ACCENT
    } else {
        theme::TEXT
    };
    if compact {
        label(&entry.name, tile.center().y - 8., 13., title);
        label(
            short_source(&entry.source),
            tile.center().y + 9.,
            11.,
            theme::MUTED,
        );
    } else {
        label(&entry.name, tile.bottom() - 11., 11., title);
    }
    if selected || highlighted {
        painter.rect_stroke(
            tile,
            3,
            Stroke::new(
                1.,
                if selected || keyboard || response.has_focus() {
                    theme::ACCENT
                } else {
                    theme::MUTED
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    // Keep neighboring images visible while inspecting one resource.
    let mut tooltip = egui::Tooltip::for_enabled(&response).gap(12.);
    let anchor = Rect::from_x_y_ranges(ui.max_rect().x_range(), tile.y_range());
    tooltip.popup = tooltip
        .popup
        .anchor(anchor)
        .align(egui::RectAlign::RIGHT)
        .align_alternatives(&[egui::RectAlign::RIGHT_START, egui::RectAlign::RIGHT_END]);
    tooltip.show(|ui| {
        if let Some(texture) = texture {
            let (bounds, _) = ui.allocate_exact_size(vec2(168., 128.), egui::Sense::hover());
            ui.painter().rect_filled(bounds, 2, theme::BACKGROUND);
            paint_image(ui, bounds.shrink(4.), texture);
        } else if matches!(image, Some(None)) {
            ui.weak(tr!(preview.thumbnail_unavailable));
        }
        ui.strong(&entry.name);
        ui.weak(source_label(&entry.source));
    });
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
