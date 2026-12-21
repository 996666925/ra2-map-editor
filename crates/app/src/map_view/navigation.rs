//! The main map canvas owns a drag until the initiating button is released.
use super::pan_capture::PanMotion;
use crate::camera::MapCamera;
use eframe::egui;
use egui::{PointerButton, PointerButton::Secondary, Pos2, Response, Vec2};

/// Capturing a press or cancelling a tool suppresses editing, but only a
/// confirmed, held drag may use a temporary projection of the terrain.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DragFrame {
    Free,
    Captured,
    Panning,
}

#[derive(Clone, Copy)]
pub(super) struct PanAnchor {
    offset: Vec2,
    camera: MapCamera,
}

impl PanAnchor {
    fn center_at(self, offset: Vec2) -> Pos2 {
        self.camera.center - (offset - self.offset) / self.camera.zoom
    }
}

#[derive(Clone, Copy, Default)]
pub(super) enum CanvasDrag {
    #[default]
    Idle,
    Pan {
        button: PointerButton,
        last: Vec2,
        anchor: Option<PanAnchor>,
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
            last: Vec2::ZERO,
            anchor: None,
        }
    }

    pub(super) fn panning(self) -> bool {
        matches!(self, Self::Pan { .. })
    }

    pub(super) fn confirmed(self) -> bool {
        matches!(
            self,
            Self::Pan {
                anchor: Some(_),
                ..
            }
        )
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
    pub(super) fn cancel_requested(self, response: &Response, motion: Option<PanMotion>) -> bool {
        (!self.active() || self.secondary())
            && (response.secondary_clicked()
                || motion.is_none()
                    && response.contains_pointer()
                    && response.ctx.input(|i| {
                        i.pointer.button_pressed(Secondary)
                            && (i.pointer.primary_down() || i.pointer.primary_released())
                    }))
    }

    pub(super) fn navigate(
        &mut self,
        response: &Response,
        cancel: bool,
        camera: &mut MapCamera,
        motion: Option<PanMotion>,
    ) -> DragFrame {
        let frame = self.update(response, cancel, camera, motion);
        let rect = response.rect;
        if response.hovered() {
            let delta = response.ctx.input(|i| {
                if i.modifiers.ctrl || i.modifiers.command {
                    // egui consumes Ctrl+wheel as a zoom gesture rather than
                    // exposing it through smooth_scroll_delta.
                    i.events
                        .iter()
                        .filter_map(|event| {
                            if let egui::Event::MouseWheel { unit, delta, .. } = event {
                                Some(
                                    delta.y
                                        * match unit {
                                            egui::MouseWheelUnit::Point => 1.,
                                            egui::MouseWheelUnit::Line => 50.,
                                            egui::MouseWheelUnit::Page => rect.height(),
                                        },
                                )
                            } else {
                                None
                            }
                        })
                        .sum()
                } else {
                    i.smooth_scroll_delta.y
                }
            });
            let next = (camera.zoom * (delta * 0.003).exp()).clamp(0.01, 8.);
            if next != camera.zoom
                && let Some(pointer) = response.hover_pos()
            {
                camera.zoom_at(rect, pointer, next);
            }
            camera.zoom = next;
        }
        frame
    }

    /// Only a plain right-click may reach the canvas menu. Other pan
    /// gestures consume the release frame as well, even for a short click.
    fn update(
        &mut self,
        response: &Response,
        cancel: bool,
        camera: &mut MapCamera,
        motion: Option<PanMotion>,
    ) -> DragFrame {
        let click = response.secondary_clicked();
        response.ctx.input(|input| {
            let pointer = &input.pointer;
            if !response.enabled() || !input.focused {
                *self = Self::Idle;
                return DragFrame::Free;
            }
            if cancel {
                *self = Self::Cancelled;
            }
            if matches!(self, Self::Cancelled) {
                if !pointer.any_down() {
                    *self = Self::Idle;
                }
                return DragFrame::Captured;
            }
            let Some(motion) = motion else {
                *self = Self::Idle;
                return DragFrame::Free;
            };
            let button = motion.button;
            if !self.active() {
                *self = Self::pan(button);
            }
            let released = pointer.button_released(button);
            // egui stops reporting a drag on release, including a complete
            // press, flick and release delivered in one frame.
            if released && !pointer.button_clicked(button)
                || !released && motion.held == Some(button) && response.dragged()
            {
                self.move_camera(camera, motion.offset);
            }
            if let Some(next) = motion.held {
                if released {
                    *self = Self::pan(next);
                }
            } else if pointer.any_down() {
                // A second button took over. Do not start an edit mid-gesture.
                *self = Self::Cancelled;
            } else {
                *self = Self::Idle;
                if button == Secondary && click {
                    return DragFrame::Free;
                }
            }
            if self.confirmed() {
                DragFrame::Panning
            } else {
                DragFrame::Captured
            }
        })
    }

    fn move_camera(&mut self, camera: &mut MapCamera, offset: Vec2) {
        let Self::Pan { last, anchor, .. } = self else {
            return;
        };
        // Reproject from a fixed anchor to avoid accumulating f32 error at
        // fractional zoom. Rebase after a wheel, fit or navigator change.
        if anchor
            .is_none_or(|a| a.camera.zoom != camera.zoom || a.center_at(*last) != camera.center)
        {
            *anchor = Some(PanAnchor {
                offset: *last,
                camera: *camera,
            });
        }
        if let Some(anchor) = anchor {
            camera.center = anchor.center_at(offset);
        }
        *last = offset;
    }
}
