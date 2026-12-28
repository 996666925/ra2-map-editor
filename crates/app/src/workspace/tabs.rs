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
    let pane = tiles.get_pane(&tile_id).copied();
    let tight =
        ui.ctx().content_rect().width() < COMPACT_WIDTH && !pane.is_some_and(Pane::is_canvas);
    let title = if tight && pane == Some(Pane::Tools) {
        tr!(workspace.tools_short).into()
    } else {
        behavior.tab_title_for_tile(tiles, tile_id)
    };
    let galley = title.into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontId::proportional(12.),
    );
    let margin = if tight { 5. } else { 7. };
    let icon_space = if tight || pane.is_none() { 0. } else { 19. };
    let close_size = 20.; // Keep a generous hit area around the smaller glyph.
    let close_space = if state.closable {
        close_size + if tight { 0. } else { 4. }
    } else {
        0.
    };
    let width = galley.size().x + 2. * margin + close_space + icon_space;
    ui.add_space(2.);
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
            pane.map_or(galley.text(), |pane| pane.title()),
        )
    });
    if !ui.is_rect_visible(rect) || state.is_being_dragged {
        return response;
    }
    let hovered = response.hovered() || response.contains_pointer() || response.has_focus();
    ui.painter().rect_filled(
        rect,
        egui::CornerRadius {
            nw: 5,
            ne: 5,
            sw: 0,
            se: 0,
        },
        if state.active {
            theme::PANEL
        } else if hovered {
            theme::SURFACE
        } else {
            theme::CHROME
        },
    );
    let text_color = if state.active {
        egui::Color32::WHITE
    } else if hovered {
        theme::TEXT
    } else {
        theme::MUTED
    };
    if icon_space > 0.
        && let Some(pane) = pane
    {
        let color = if state.active {
            theme::ICON
        } else {
            theme::MUTED
        };
        pane.glyph().paint(
            ui.painter(),
            rect.left_center() + egui::vec2(margin + 8., 0.),
            color,
        );
    }
    ui.painter().galley(
        egui::pos2(
            rect.left() + margin + icon_space,
            rect.center().y - galley.size().y / 2.,
        ),
        galley,
        text_color,
    );
    if state.closable {
        let close_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - margin - close_size / 2., rect.center().y),
            egui::Vec2::splat(close_size),
        );
        let close = ui
            .interact(close_rect, id.with("close"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::Default);
        close.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tr!(common.close))
        });
        if close.hovered() {
            ui.painter()
                .rect_filled(close_rect.shrink(1.), 2., theme::BORDER);
        }
        let color = if close.hovered() || close.has_focus() {
            theme::TEXT
        } else if hovered {
            theme::MUTED
        } else {
            egui::Color32::TRANSPARENT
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
