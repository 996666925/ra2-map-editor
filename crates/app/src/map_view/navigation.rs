//! The main map canvas owns a drag until the initiating button is released.
use eframe::egui;
use egui::PointerButton::{Middle, Primary, Secondary};
use egui::{PointerButton, Pos2, Rect, Response, Vec2, emath::GuiRounding};

#[derive(Clone, Copy, Default)]
pub(super) enum CanvasDrag {
    #[default]
    Idle,
    Pan {
        button: PointerButton,
        wrap_to: Option<Pos2>,
    },
    Cancelled,
}

impl CanvasDrag {
    pub(super) fn active(self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub(super) fn pan(button: PointerButton) -> Self {
        Self::Pan {
            button,
            wrap_to: None,
        }
    }

    fn secondary(self) -> bool {
        matches!(
            self,
            Self::Pan {
                button: Secondary,
                ..
            }
        )
    }

    /// Interrupt a held left-button stroke before it can commit. Between
    /// strokes, keep the current tool or draft until a click is confirmed.
    pub(super) fn cancel_requested(self, response: &Response) -> bool {
        (!self.active() || self.secondary())
            && (response.secondary_clicked()
                || response.contains_pointer()
                    && response.ctx.input(|i| {
                        i.pointer.button_pressed(Secondary)
                            && (i.pointer.primary_down() || i.pointer.primary_released())
                    }))
    }

    /// Consume the release frame too, except for an ordinary right-click
    /// which belongs to the canvas context menu.
    pub(super) fn update(&mut self, response: &Response, space_pan: bool, cancel: bool) -> bool {
        let click = response.secondary_clicked();
        response.ctx.input(|i| {
            let pointer = &i.pointer;
            if !response.enabled() || !i.focused || pointer.latest_pos().is_none() {
                *self = Self::Idle;
                return false;
            }
            if cancel {
                *self = Self::Cancelled;
            } else if !self.active() && response.contains_pointer() {
                if pointer.primary_pressed() && space_pan {
                    *self = Self::pan(Primary);
                } else if !pointer.primary_down() && !pointer.primary_released() {
                    if pointer.button_pressed(Secondary) {
                        *self = Self::pan(Secondary);
                    } else if pointer.button_pressed(Middle) {
                        *self = Self::pan(Middle);
                    }
                }
            }
            let consume = self.active() && !(self.secondary() && click);
            if !pointer.any_down() {
                *self = Self::Idle;
            } else if let Self::Pan { button, .. } = *self
                && (!pointer.button_down(button)
                    || pointer.any_pressed() && !pointer.button_pressed(button))
            {
                // A second button changes egui's press origin. Wait for a fresh drag.
                *self = Self::Cancelled;
            }
            consume
        })
    }

    /// Screen-space travel due to the user's hand, excluding cursor warps.
    pub(super) fn delta(&mut self, response: &Response) -> Vec2 {
        let Self::Pan { button, wrap_to } = self else {
            return Vec2::ZERO;
        };
        if !response.dragged_by(*button) {
            return Vec2::ZERO;
        }
        let Some(pos) = response.interact_pointer_pos() else {
            return Vec2::ZERO;
        };
        let mut delta = if response.drag_started() {
            // Include motion before egui recognized the drag.
            response
                .ctx
                .input(|i| i.pointer.total_drag_delta().unwrap_or_default())
        } else {
            response.drag_delta()
        };
        let rect = response.interact_rect;
        if let Some(target) = *wrap_to {
            // CursorPosition is asynchronous. A frame can contain no motion,
            // further motion on the old side, or a warp plus real mouse travel.
            let warp = response.ctx.input(|i| {
                let mut previous = pos - delta;
                for event in &i.events {
                    if let egui::Event::PointerMoved(point) = *event {
                        if point.distance_sq(target) < point.distance_sq(previous) {
                            return Some(target - previous);
                        }
                        previous = point;
                    }
                }
                None
            });
            if let Some(warp) = warp {
                delta -= warp;
            } else if !rect.shrink(LANDING).contains(pos) {
                // Also handles window systems that decline cursor positioning.
                return delta;
            }
            *wrap_to = None;
        }
        if let Some(target) = wrap_target(rect, pos, delta) {
            let target = target.round_to_pixels(response.ctx.pixels_per_point());
            *wrap_to = Some(target);
            response
                .ctx
                .send_viewport_cmd(egui::ViewportCommand::CursorPosition(target));
        }
        delta
    }
}

// Land farther inside than the trigger strip to avoid bouncing at the edge.
const EDGE: f32 = 4.;
const LANDING: f32 = 16.;

fn wrap_target(rect: Rect, pos: Pos2, delta: Vec2) -> Option<Pos2> {
    if rect.width() <= 2. * LANDING || rect.height() <= 2. * LANDING {
        return None;
    }
    let mut target = pos;
    for axis in 0..2 {
        if delta[axis] < 0. && pos[axis] <= rect.min[axis] + EDGE {
            target[axis] = rect.max[axis] - LANDING;
        } else if delta[axis] > 0. && pos[axis] >= rect.max[axis] - EDGE {
            target[axis] = rect.min[axis] + LANDING;
        }
    }
    (target != pos).then(|| rect.clamp(target))
}
