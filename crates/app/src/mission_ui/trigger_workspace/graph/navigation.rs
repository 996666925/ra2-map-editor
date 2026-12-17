//! Independent view transform: graph navigation never edits map definitions.
use super::*;

/// Zoom at a viewport-local point, retaining the same graph coordinate beneath it.
pub(super) fn zoom_at(state: &mut GraphState, anchor: egui::Vec2, factor: f32) {
    let previous = state.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    let next = (previous * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    state.pan = anchor - (anchor - state.pan) * (next / previous);
    state.zoom = next;
    state.fit = false;
}

pub(super) fn canvas(
    ui: &mut egui::Ui,
    state: &mut GraphState,
    graph_size: egui::Vec2,
) -> (egui::Rect, egui::Pos2, f32) {
    let size = egui::vec2(
        ui.available_width().max(1.0),
        ui.available_height().clamp(1.0, 380.0),
    );
    let (viewport, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    // Only the clipped, visible portion may consume input from the outer scroller.
    let visible = viewport.intersect(ui.clip_rect());
    if state.reset_camera {
        state.pan = egui::Vec2::ZERO;
        state.reset_camera = false;
    }
    if state.fit {
        state.zoom = fit_zoom(graph_size, size);
        state.pan = (size - graph_size * state.zoom) * 0.5;
    }

    let dragging = response.dragged_by(egui::PointerButton::Secondary)
        || response.dragged_by(egui::PointerButton::Middle);
    if dragging {
        state.fit = false;
        state.pan += response.drag_delta();
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }

    // Container hit-testing deliberately includes child nodes/edge labels, but
    // excludes covering popup windows. The wheel must not also scroll the page.
    if response.container_contains_pointer()
        && let Some(pointer) = ui.input(|i| i.pointer.hover_pos())
        && visible.contains(pointer)
    {
        let factor = ui.input_mut(|i| {
            let factor = (i.smooth_scroll_delta.y * 0.003).exp() * i.zoom_delta();
            i.smooth_scroll_delta = egui::Vec2::ZERO;
            factor
        });
        if factor.is_finite() && factor > 0.0 && factor != 1.0 {
            zoom_at(state, pointer - viewport.min, factor);
        }
    }
    #[cfg(test)]
    {
        state.viewport = visible;
    }
    (
        viewport,
        viewport.min + state.pan,
        state.zoom.clamp(MIN_ZOOM, MAX_ZOOM),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_limits_preserve_the_anchor_and_finite_camera_coordinates() {
        let mut state = GraphState {
            zoom: 0.8,
            pan: egui::vec2(-25.0, 30.0),
            ..Default::default()
        };
        let anchor = egui::vec2(180.0, 150.0);
        let world = (anchor - state.pan) / state.zoom;
        for factor in [1.5, 0.5, 1e9, 1e-9, 1e9] {
            zoom_at(&mut state, anchor, factor);
            assert!((MIN_ZOOM..=MAX_ZOOM).contains(&state.zoom));
            assert!(state.pan.is_finite());
            assert!(((anchor - state.pan) / state.zoom - world).length() < 0.05);
            assert!(!state.fit);
        }
    }
}
