//! Analysis belongs to the view. Its coordinates, selection and search never
//! become editor gestures, document records or history entries.
use super::{MapScene, MapView};
use crate::{editing::Editor, i18n::tr};
use eframe::egui;
use ra2_map_scene::navigation::*;
use std::sync::Arc;

mod draw;
mod panel;
mod sync;
mod worker;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layer {
    #[default]
    Off,
    Blocked,
    Reachable,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pick {
    #[default]
    Auto,
    Ground,
    Deck,
}

#[derive(Default)]
pub(super) struct Analysis {
    pub(super) open: bool,
    pub(super) folded: bool,
    pub(super) layer: Layer,
    pick: Pick,
    opacity: f32,
    pub(super) grid: Option<Arc<Grid>>,
    pub(super) search: Option<Arc<Search>>,
    pub(super) start: Option<Endpoint>,
    pub(super) goal: Option<Endpoint>,
    pub(super) hover: Option<Endpoint>,
    pub(super) route: Option<Route>,
    barrier: Option<(Endpoint, Reason)>,
    routed_to: Option<(Endpoint, bool)>,
    options: Options,
    panel: panel::Panel,
    drawing: draw::Cache,
    pub(super) error: Option<String>,
    busy: bool,
    pub(super) picking: bool,
    sampling: bool,
    pub(super) focus: Option<Endpoint>,
    previous_layer: Layer,
    hidden_layer: Layer,
    repicking: Option<bool>,
    pressed: Option<Endpoint>,
    hover_handle: Option<bool>,
    drag_handle: Option<bool>,
    handle_press: Option<egui::Pos2>,
    sample_only: bool,
    sample_missed: bool,
    engine: sync::Engine,
}

impl Analysis {
    fn open(&mut self) {
        self.open = true;
        if self.opacity == 0. {
            self.opacity = 0.45;
        }
    }

    // Hiding the overlay releases the search and textures, while the next
    // F8/F9 in this document should use the same unit and display settings.
    fn hide(&mut self) {
        *self = Self {
            options: std::mem::take(&mut self.options),
            opacity: self.opacity,
            pick: self.pick,
            ..Self::default()
        };
    }

    pub(super) fn toggle_layer(&mut self) {
        self.open();
        self.layer = match self.layer {
            Layer::Off
                if self.hidden_layer == Layer::Reachable
                    && (self.picking || self.start.is_some()) =>
            {
                Layer::Reachable
            }
            Layer::Off => Layer::Blocked,
            layer => {
                self.hidden_layer = layer;
                Layer::Off
            }
        };
        if !self.picking && self.layer == Layer::Off && self.start.is_none() {
            self.hide();
        }
    }

    pub(super) fn toggle_measure(&mut self) {
        if self.sample_only {
            self.finish_sample();
        }
        if self.picking {
            self.keep();
        } else {
            self.begin();
        }
    }

    fn begin(&mut self) {
        self.open();
        self.folded = false;
        if !self.picking {
            // Adjusting a pinned measurement must keep the chosen display.
            if self.start.is_none() {
                self.previous_layer = self.layer;
                self.layer = Layer::Reachable;
            }
            self.picking = true;
        }
    }

    pub(super) fn cancel_drag(&mut self) {
        self.pressed = None;
        self.drag_handle = None;
        self.handle_press = None;
    }

    fn reset_input(&mut self) {
        self.cancel_drag();
        self.hover_handle = None;
        self.repicking = None;
        self.sampling = false;
        self.sample_only = false;
        self.sample_missed = false;
    }

    pub(super) fn keep(&mut self) {
        if self.sample_only {
            self.finish_sample();
            return;
        }
        if !self.picking {
            return;
        }
        self.picking = false;
        self.reset_input();
        if self.goal.is_none() {
            self.clear();
            self.layer = self.previous_layer;
            if self.layer == Layer::Off {
                self.hide();
            }
        }
    }

    pub(super) fn back(&mut self) {
        if self.pressed.is_some() {
            self.cancel_drag();
            return;
        }
        if self.sampling {
            self.finish_sample();
            return;
        }
        // Old endpoints remain valid until the replacement is accepted.
        if self.repicking.take().is_some() {
            return;
        }
        if self.goal.take().is_some() {
            self.forget_route();
        } else if self.start.is_some() {
            self.clear();
        } else {
            self.keep();
        }
    }

    fn forget_route(&mut self) {
        self.route = None;
        self.barrier = None;
        self.routed_to = None;
    }

    fn clear(&mut self) {
        self.reset_input();
        self.start = None;
        self.goal = None;
        self.focus = None;
        self.search = None;
        self.forget_route();
        if !self.picking {
            self.layer = Layer::Blocked;
        }
    }

    fn set_start(&mut self, at: Endpoint) {
        self.reset_input();
        if self.start != Some(at) {
            self.start = Some(at);
            self.search = None;
            self.forget_route();
        }
    }

    fn set_goal(&mut self, at: Endpoint) {
        self.reset_input();
        self.goal = Some(at);
        self.forget_route();
    }

    fn swap(&mut self) {
        if let (Some(a), Some(b)) = (self.start, self.goal) {
            self.set_start(b);
            self.set_goal(a);
        }
    }

    fn repick(&mut self, start: bool) {
        let cancel = self.repicking == Some(start);
        self.reset_input();
        if !cancel {
            self.begin();
            self.repicking = Some(start);
        }
    }

    fn pick_unit(&mut self) {
        if self.sampling {
            self.finish_sample();
            return;
        }
        self.cancel_drag();
        self.hover_handle = None;
        self.sample_only = !self.picking;
        self.picking = true;
        self.sampling = true;
    }

    fn finish_sample(&mut self) {
        self.picking = !self.sample_only;
        self.cancel_drag();
        self.sampling = false;
        self.sample_only = false;
        self.sample_missed = false;
        if !self.picking && self.start.is_none() && self.layer == Layer::Off {
            self.layer = Layer::Blocked;
        }
    }

    fn sample(&mut self, scene: &MapScene, editor: &Editor, at: Endpoint) {
        let Some(grid) = &self.grid else { return };
        let unit = editor
            .records()
            .values()
            .chain(scene.included_records())
            .filter(|r| {
                matches!(r.section.as_str(), "Units" | "Infantry")
                    && r.cell() == Some(at.cell)
                    && ra2_map_scene::visual::object_on_bridge(r) == at.deck
            })
            .find_map(|r| {
                let id = r.type_id();
                grid.units.iter().find(|u| u.id.eq_ignore_ascii_case(&id))
            });
        if let Some(unit) = unit {
            self.options.profile = unit.profile;
            self.options.unit = Some(unit.id.clone());
            self.finish_sample();
            self.invalidate();
        } else {
            self.sample_missed = true;
        }
    }

    fn target(&self) -> Option<Endpoint> {
        if self.picking && !self.sampling && self.start.is_some() && self.repicking != Some(true) {
            if self.repicking == Some(false) || self.drag_handle == Some(false) {
                return self.hover.or(self.goal);
            }
            if self.hover_handle == Some(true) || self.drag_handle == Some(true) {
                return self.goal;
            }
            return self.goal.or(self.hover);
        }
        self.goal
    }

    fn update_route(&mut self) {
        let (Some(grid), Some(search), Some(target)) = (&self.grid, &self.search, self.target())
        else {
            self.forget_route();
            return;
        };
        let fixed = self.goal == Some(target);
        if self.routed_to != Some((target, fixed)) {
            self.route = Some(search.route(grid, target));
            self.barrier = if fixed {
                search.barrier(grid, target)
            } else {
                None
            };
            self.routed_to = Some((target, fixed));
        }
    }

    pub(super) fn accepts_handles(&self) -> bool {
        self.picking && !self.sampling && self.repicking.is_none() && self.pressed.is_none()
    }

    pub(super) fn update_hover(
        &mut self,
        cell: Option<Endpoint>,
        pos: Option<egui::Pos2>,
        handle: Option<bool>,
    ) {
        // A handle can be offset from the terrain, particularly on bridges.
        // A click on its label must never pick the unrelated cell behind it.
        if let (Some(origin), Some(pos)) = (self.handle_press, pos) {
            if origin.distance(pos) < 4. {
                self.hover = self.pressed;
                return;
            }
            self.handle_press = None;
        }
        self.hover_handle = handle;
        self.hover = match handle {
            Some(true) => self.start,
            Some(false) => self.goal,
            None => cell,
        };
    }

    pub(super) fn cursor(&self) -> egui::CursorIcon {
        if self.drag_handle.is_some() {
            egui::CursorIcon::Grabbing
        } else if self.hover_handle.is_some() {
            egui::CursorIcon::Grab
        } else {
            egui::CursorIcon::Crosshair
        }
    }

    pub(super) fn pointer(
        &mut self,
        scene: &MapScene,
        editor: &Editor,
        press: Option<egui::Pos2>,
        down: bool,
        released: bool,
    ) {
        if let Some(pos) = press {
            if self.accepts_handles() && self.hover.is_some() {
                self.handle_press = self.hover_handle.map(|_| pos);
                self.drag_handle = self.hover_handle.or_else(|| {
                    if self.hover == self.goal {
                        Some(false)
                    } else if self.hover == self.start {
                        Some(true)
                    } else {
                        None
                    }
                });
            }
            self.pressed = self.hover;
        }
        if released
            && self.handle_press.is_none()
            && let (Some(origin), Some(at)) = (self.pressed, self.hover)
        {
            if self.sampling {
                self.sample(scene, editor, at);
            } else if self.repicking.unwrap_or(
                self.start.is_none()
                    || (self.drag_handle == Some(true) && (origin != at || self.goal.is_some())),
            ) {
                self.set_start(at);
            } else {
                self.set_goal(at);
            }
        }
        if !down {
            self.cancel_drag();
        }
        self.update_route();
    }
}
