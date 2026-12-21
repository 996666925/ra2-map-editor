//! Keep egui's pointer at the initiating press while the map receives
//! unbounded motion. All canvas pan gestures share this input path.
use super::{MapView, navigation::CanvasDrag};
use eframe::egui::{self, Event, Key, PointerButton, Pos2, Rect, Vec2};
use egui::PointerButton::{Middle, Primary, Secondary};
use std::sync::{Arc, Weak};
use winit::{
    dpi::PhysicalPosition,
    window::{CursorGrabMode, Window},
};

pub(crate) struct PanCapture {
    window: Weak<Window>,
    relative_available: bool,
    retry_release: bool,
    drag: Option<CapturedDrag>,
}

struct CapturedDrag {
    button: PointerButton,
    origin: Pos2,
    offset: Vec2,
    mode: CursorGrabMode,
    last_absolute: Pos2,
}

/// Motion ends at the first release. A new press in the same batch owns
/// the next frame, without inheriting any motion between the two presses.
#[derive(Clone, Copy)]
pub(super) struct PanMotion {
    pub button: PointerButton,
    pub offset: Vec2,
    pub held: Option<PointerButton>,
}

impl PanCapture {
    pub(crate) fn new(window: Option<&Arc<Window>>) -> Self {
        Self {
            window: window.map(Arc::downgrade).unwrap_or_default(),
            relative_available: false,
            retry_release: false,
            drag: None,
        }
    }

    pub(crate) fn release(&mut self) {
        let grabbed = self
            .drag
            .take()
            .is_some_and(|drag| drag.mode != CursorGrabMode::None);
        let retry = std::mem::take(&mut self.retry_release);
        if (grabbed || retry)
            && let Some(window) = self.window.upgrade()
            && let Err(error) = window.set_cursor_grab(CursorGrabMode::None)
        {
            if retry {
                log::error!("Could not release the canvas cursor after retry: {error}");
            } else {
                // The next output hook (or Drop) retries once, even after focus loss.
                self.retry_release = true;
                log::warn!("Could not release the canvas cursor: {error}");
            }
        }
    }

    fn sync_cursor(&mut self, scale: f32, starting: bool, first_relative: bool) {
        let Some(drag) = &mut self.drag else { return };
        if self.retry_release || drag.mode == CursorGrabMode::Locked {
            return;
        }
        let Some(window) = self.window.upgrade().filter(|w| w.has_focus()) else {
            return;
        };
        // Position before locking. A backend can support locking even if
        // positioning is unavailable. Only reset the absolute baseline on success.
        let point = drag.origin * scale;
        if (starting || drag.last_absolute != drag.origin)
            && window
                .set_cursor_position(PhysicalPosition::new(point.x, point.y))
                .is_ok()
        {
            drag.last_absolute = drag.origin;
        }
        if !(starting || first_relative) {
            return;
        }
        // Probe capabilities once on press and when relative input first arrives.
        // The virtual pointer works even without a native grab.
        if self.relative_available && window.set_cursor_grab(CursorGrabMode::Locked).is_ok() {
            drag.mode = CursorGrabMode::Locked;
        } else if starting && window.set_cursor_grab(CursorGrabMode::Confined).is_ok() {
            drag.mode = CursorGrabMode::Confined;
        }
    }
}

impl Drop for PanCapture {
    fn drop(&mut self) {
        self.release();
    }
}

impl MapView {
    pub(crate) fn pan_active(&self) -> bool {
        self.workbench.canvas_drag.panning() && self.workbench.pan_region.is_some()
    }

    fn pan_press(
        &self,
        ctx: &egui::Context,
        events: &[Event],
        from: usize,
    ) -> Option<(usize, CapturedDrag)> {
        let (rect, layer) = self.workbench.pan_region?;
        let index = from
            + events[from..]
                .iter()
                .position(|e| matches!(e, Event::PointerButton { .. }))?;
        let Event::PointerButton {
            button,
            pos,
            pressed: true,
            ..
        } = events[index]
        else {
            return None;
        };
        let eligible = match button {
            Middle | Secondary => true,
            Primary => {
                space_at_press(ctx, &events[..index])
                    && (!self.editing_blocked() || self.workbench.management.open)
                    && !ctx.text_edit_focused()
            }
            _ => false,
        };
        (eligible
            && rect.contains(pos)
            && ctx.layer_id_at(pos) == Some(layer)
            && !crate::form_edit::popup_open(ctx))
        .then_some((index + 1, CapturedDrag::new(button, pos)))
    }

    pub(crate) fn pan_input(
        &mut self,
        capture: &mut PanCapture,
        ctx: &egui::Context,
        input: &mut egui::RawInput,
    ) {
        if input.viewport_id != egui::ViewportId::ROOT {
            return;
        }
        self.workbench.pan_motion = None;
        let unfocused = !input.focused
            || input.viewport().visible() == Some(false)
            || input
                .events
                .iter()
                .any(|e| matches!(e, Event::WindowFocused(false)));
        // PointerGone can arrive in the same batch as the press. Wait until
        // egui has seen that batch before discarding the stale button state.
        let lost = matches!(self.workbench.canvas_drag, CanvasDrag::Cancelled)
            && ctx.pointer_latest_pos().is_none();
        if unfocused || lost {
            let owned = self.workbench.canvas_drag.active() || capture.drag.is_some();
            if owned {
                // A release outside the window may never reach egui.
                ctx.stop_dragging();
                ctx.input_mut(|i| i.pointer = Default::default());
            }
            capture.release();
            self.workbench.canvas_drag = CanvasDrag::Idle;
            if unfocused {
                // The press may be in this very batch, before egui has set
                // its down state. Discard button events for the lost pan.
                if owned
                    || !ctx.input(|i| i.pointer.any_down())
                        && self.pan_press(ctx, &input.events, 0).is_some()
                {
                    input
                        .events
                        .retain(|e| !matches!(e, Event::PointerButton { .. }));
                }
                return;
            }
        }
        let Some((rect, layer)) = self.workbench.pan_region else {
            self.workbench.canvas_drag = CanvasDrag::Idle;
            capture.release();
            return;
        };
        if let Some(drag) = &capture.drag
            && (!rect.contains(drag.origin)
                || ctx.layer_id_at(drag.origin) != Some(layer)
                || crate::form_edit::popup_open(ctx))
        {
            capture.release();
            self.workbench.canvas_drag = CanvasDrag::Cancelled;
            return;
        }
        let first_relative = !capture.relative_available
            && input
                .events
                .iter()
                .any(|e| matches!(e, Event::MouseMoved(_)));
        capture.relative_available |= first_relative;
        let events = &mut input.events;
        let escape = |e: &Event| {
            matches!(
                e,
                Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    ..
                }
            )
        };
        if events.iter().any(escape) {
            if capture.drag.is_some() {
                // Esc belongs to the pan. Passing it to the editor as well
                // would discard a draft that preceded the pan.
                events.retain(|e| !escape(e));
                capture.release();
                self.workbench.canvas_drag = CanvasDrag::Cancelled;
            }
            return;
        }

        // egui hit-tests the last position in the batch. Determine ownership
        // from the press instead, even when the entire flick fits in one frame.
        let start = if capture.drag.is_some() {
            0
        } else if let Some((start, drag)) = self.pan_press(ctx, events, 0)
            && !self.workbench.canvas_drag.active()
            && !ctx.input(|i| i.pointer.any_down())
        {
            capture.drag = Some(drag);
            start
        } else {
            return;
        };
        let scale = ctx.pixels_per_point();
        let Some(drag) = &mut capture.drag else {
            return;
        };
        let confirmed = start == 0 && self.workbench.canvas_drag.confirmed();
        let ended = drag.filter(events, start, rect, scale, confirmed);
        let button = drag.button;
        let offset = drag.offset;
        if ended {
            capture.release();
            // Only the initiating release can end a pan normally. A second
            // button can produce a complete click in this same batch.
            let transition = events[start..]
                .iter()
                .position(|e| matches!(e, Event::PointerButton { .. }))
                .map(|i| start + i);
            let Some(index) = transition.filter(|&i| {
                matches!(events[i], Event::PointerButton {button: b, pressed: false, ..} if b == button)
            }) else {
                self.workbench.canvas_drag = CanvasDrag::Cancelled;
                return;
            };
            if let Some((next, mut drag)) = self.pan_press(ctx, events, index + 1)
                && !events[next..]
                    .iter()
                    .any(|e| matches!(e, Event::PointerButton { .. }))
                && !drag.filter(events, next, rect, scale, false)
            {
                capture.drag = Some(drag);
            }
        }
        capture.sync_cursor(scale, start != 0 || ended, first_relative);
        self.workbench.pan_motion = Some(PanMotion {
            button,
            offset,
            held: capture.drag.as_ref().map(|drag| drag.button),
        });
    }
}

/// Inspect key transitions only up to the press. Releasing Space during a
/// pan must not turn the held primary button into a brush stroke.
fn space_at_press(ctx: &egui::Context, before: &[Event]) -> bool {
    before
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::Key {
                key: Key::Space,
                pressed,
                ..
            } => Some(*pressed),
            _ => None,
        })
        .unwrap_or_else(|| ctx.input(|i| i.key_down(Key::Space)))
}

impl CapturedDrag {
    fn new(button: PointerButton, origin: Pos2) -> Self {
        Self {
            button,
            origin,
            offset: Vec2::ZERO,
            mode: CursorGrabMode::None,
            last_absolute: origin,
        }
    }

    /// Consume only samples up to the first button transition.
    fn filter(
        &mut self,
        events: &mut Vec<Event>,
        start: usize,
        rect: Rect,
        scale: f32,
        confirmed: bool,
    ) -> bool {
        let end = events[start..]
            .iter()
            .position(|e| matches!(e, Event::PointerButton { .. }))
            .map_or(events.len(), |i| start + i);
        let held = &events[start..end];
        let lost = matches!(
            held.iter()
                .rev()
                .find(|e| matches!(e, Event::PointerMoved(_) | Event::PointerGone)),
            Some(Event::PointerGone)
        );
        let ended = end < events.len() || lost;
        let relative = self.mode == CursorGrabMode::Locked
            || held.iter().any(|e| matches!(e, Event::MouseMoved(_)));
        let mut farthest = Vec2::ZERO;
        let mut raw = Vec2::ZERO;
        for event in held {
            match *event {
                Event::MouseMoved(delta) => raw += delta,
                Event::PointerMoved(pos) => {
                    if !relative {
                        self.offset += pos - self.last_absolute;
                    }
                    self.last_absolute = pos;
                }
                _ => continue,
            }
            if !confirmed {
                let sample = self.offset + raw / scale;
                if sample.length_sq() > farthest.length_sq() {
                    farthest = sample;
                }
            }
        }
        self.offset += raw / scale;
        if let Some(Event::PointerButton {
            button,
            pressed: false,
            pos,
            ..
        }) = events.get_mut(end)
            && *button == self.button
        {
            *pos = self.origin;
        }
        let mut index = 0;
        events.retain(|event| {
            let held = (start..end).contains(&index);
            index += 1;
            !held
                || !matches!(event, Event::PointerMoved(_) | Event::MouseMoved(_))
                    && (lost || !matches!(event, Event::PointerGone))
        });
        // Until egui confirms a drag it needs to see the maximum excursion,
        // even on an out-and-back flick. Use the longer available direction
        // if a sample would cross both edges, then return to the press point.
        if farthest != Vec2::ZERO {
            let mut sample = rect.clamp(self.origin + farthest);
            let opposite = rect.clamp(self.origin - farthest);
            for axis in 0..2 {
                if (opposite[axis] - self.origin[axis]).abs()
                    > (sample[axis] - self.origin[axis]).abs()
                {
                    sample[axis] = opposite[axis];
                }
            }
            events.splice(
                start..start,
                [
                    Event::PointerMoved(sample),
                    Event::PointerMoved(self.origin),
                ],
            );
        }
        ended
    }
}
