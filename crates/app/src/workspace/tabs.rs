//! Low-contrast workspace tabs; egui_tiles still owns selection and docking.
use super::*;

pub(super) fn tab_ui(
    behavior: &mut WorkspaceBehavior<'_>,
    tiles: &mut Tiles<Pane>,
    ui: &mut egui::Ui,
    id: egui::Id,
    tile_id: TileId,
    state: &egui_tiles::TabState,
) -> egui::Response {
    let title = behavior.tab_title_for_tile(tiles, tile_id);
    let galley = title.into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontId::proportional(12.),
    );
    let margin = 12.;
    let close_size = 20.; // Keep a generous hit area around the smaller glyph.
    let close_space = if state.closable { close_size + 4. } else { 0. };
    let width = galley.size().x + 2. * margin + close_space;
    let (_, rect) = ui.allocate_space(egui::vec2(width, ui.available_height()));
    let draggable = behavior.is_tile_draggable(tiles, tile_id);
    let response = ui.interact(
        rect,
        id,
        if draggable {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::click()
        },
    );
    let response = if draggable {
        response.on_hover_cursor(egui::CursorIcon::Grab)
    } else {
        response
    };
    // Preserve the library's keyboard/screen-reader and test interface.
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            state.active,
            galley.text(),
        )
    });
    if !ui.is_rect_visible(rect) || state.is_being_dragged {
        return response;
    }
    let hovered = response.hovered() || response.contains_pointer();
    if state.active || hovered {
        ui.painter().rect_filled(
            rect.shrink2(egui::vec2(3., 2.)),
            4.,
            if state.active {
                theme::SURFACE
            } else {
                theme::SURFACE.gamma_multiply(0.6)
            },
        );
    }
    let text_color = if state.active || hovered {
        theme::TEXT
    } else {
        theme::MUTED
    };
    ui.painter().galley(
        egui::pos2(rect.left() + margin, rect.center().y - galley.size().y / 2.),
        galley,
        text_color,
    );
    if state.active {
        ui.painter().line_segment(
            [
                egui::pos2(rect.left(), rect.bottom() - 0.75),
                egui::pos2(rect.right(), rect.bottom() - 0.75),
            ],
            egui::Stroke::new(1.5, theme::ACCENT),
        );
    }
    if state.closable {
        let close_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - margin - close_size / 2., rect.center().y),
            egui::Vec2::splat(close_size),
        );
        let close = ui
            .interact(close_rect, id.with("close"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::Default);
        close.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), "Close")
        });
        if close.hovered() {
            ui.painter()
                .rect_filled(close_rect.shrink(1.), 4., theme::BORDER);
        }
        let color = if close.hovered() {
            theme::TEXT
        } else if state.active || hovered {
            theme::MUTED
        } else {
            theme::MUTED.gamma_multiply(0.55)
        };
        let glyph = close_rect.shrink(6.);
        let stroke = egui::Stroke::new(1.2, color);
        ui.painter()
            .line_segment([glyph.left_top(), glyph.right_bottom()], stroke);
        ui.painter()
            .line_segment([glyph.right_top(), glyph.left_bottom()], stroke);
        if (close.clicked() || response.clicked_by(egui::PointerButton::Middle))
            && behavior.on_tab_close(tiles, tile_id)
        {
            tiles.remove(tile_id);
        }
    }
    response
}
