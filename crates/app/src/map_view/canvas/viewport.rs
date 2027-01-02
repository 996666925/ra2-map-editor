use super::{Canvas, DragFrame, MapCamera, Mode, Tool, map_management};
use eframe::egui;

pub(super) struct Viewport {
    pub rect: egui::Rect,
    pub response: egui::Response,
    pub painter: egui::Painter,
    pub camera: MapCamera,
    pub world: egui::Rect,
    pub drag: DragFrame,
    pub can_edit: bool,
    pub keyboard: bool,
    pub pointer: Pointer,
}

pub(super) struct Pointer {
    pub pressed: bool,
    pub down: bool,
    pub release: bool,
    pub space: bool,
}

impl Viewport {
    pub(super) fn panning(&self) -> bool {
        self.drag != DragFrame::Free
    }

    pub(super) fn pressed_here(&self) -> bool {
        self.pointer.pressed && self.response.contains_pointer()
    }

    pub(super) fn pixel_size(&self) -> [u32; 2] {
        let scale = self.response.ctx.pixels_per_point();
        [self.rect.width(), self.rect.height()].map(|n| (n * scale).round().max(1.) as u32)
    }
}

impl Canvas<'_> {
    pub(super) fn navigate(
        &mut self,
        ui: &mut egui::Ui,
        mut mode: Mode,
        selected: Option<usize>,
    ) -> Viewport {
        let editing = self.editing;
        let (rect, response) = ui.allocate_exact_size(
            ui.available_size().max(egui::vec2(1., 1.)),
            egui::Sense::click_and_drag(),
        );
        self.workbench.canvas_extent = Some(rect.size());
        self.workbench.canvas_rect = Some(rect);
        self.workbench.pan_region = response
            .enabled()
            .then_some((response.interact_rect, response.layer_id));
        let keyboard = ui.is_enabled()
            && (editing || self.workbench.management.open)
            && !ui.ctx().text_edit_focused()
            && !crate::form_edit::popup_open(ui.ctx());
        if keyboard && !self.workbench.management.open && !self.editor.gesture_active() {
            mode.shortcuts(ui.ctx());
        }
        mode.apply(ui.ctx(), self);
        if let Some(at) = self.workbench.analysis.focus.take() {
            *self.center = self
                .workbench
                .analysis
                .center_at(self.scene, self.editor.flat_view, at);
            *self.fit = false;
        }

        let map_bounds = self.map_bounds();
        if keyboard && (response.hovered() || response.has_focus()) {
            self.camera_shortcuts(ui, selected);
        }
        let (camera, drag, pointer) = self.update_camera(ui, &response, map_bounds, rect.size());
        let world =
            camera
                .world_rect(rect)
                .translate(if self.workbench.management.presenting_layers() {
                    map_management::translation(self.workbench.management.published_shift)
                        - self.workbench.management.presentation_shift()
                } else {
                    egui::Vec2::ZERO
                });
        Viewport {
            rect,
            response,
            painter: ui.painter().with_clip_rect(rect),
            camera,
            world,
            drag,
            can_edit: editing && drag == DragFrame::Free,
            keyboard,
            pointer,
        }
    }

    fn update_camera(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        map_bounds: egui::Rect,
        size: egui::Vec2,
    ) -> (MapCamera, DragFrame, Pointer) {
        let (pointer, secondary_press) = ui.input(|input| {
            (
                Pointer {
                    pressed: input.pointer.primary_pressed(),
                    down: input.pointer.primary_down(),
                    release: input.pointer.primary_released(),
                    space: input.key_down(egui::Key::Space),
                },
                input.pointer.button_pressed(egui::PointerButton::Secondary),
            )
        });
        if pointer.pressed && response.contains_pointer() {
            response.request_focus();
        }
        let measuring = self.workbench.analysis.picking;
        let cancel = self.editing
            && if measuring {
                self.workbench
                    .canvas_drag
                    .cancel_requested(response, self.workbench.pan_motion)
            } else {
                self.cancel_requested(response)
            };
        if cancel {
            if measuring {
                self.workbench.analysis.back();
                ui.ctx().request_repaint();
            } else {
                self.editor.cancel_operation(self.scene);
            }
        }
        let mut camera = if std::mem::take(self.fit) {
            MapCamera::fit(map_bounds, size)
        } else {
            MapCamera {
                center: *self.center,
                zoom: *self.zoom,
            }
        };
        let drag = self.workbench.canvas_drag.navigate(
            response,
            cancel || secondary_press && self.workbench.management.dragging(),
            &mut camera,
            self.workbench.pan_motion,
        );
        *self.center = camera.center;
        *self.zoom = camera.zoom;
        (camera, drag, pointer)
    }

    fn map_bounds(&mut self) -> egui::Rect {
        let scene = self.scene;
        if self.workbench.management.presenting_layers() {
            self.workbench
                .management
                .world_bounds()
                .translate(self.workbench.management.presentation_shift())
                .union(scene.bounds.translate(
                    -map_management::translation(self.workbench.management.published_shift)
                        + self.workbench.management.presentation_shift(),
                ))
        } else if self.editor.flat_view {
            self.workbench.flat_view.prepare(scene);
            self.workbench.flat_view.bounds
        } else {
            scene.bounds
        }
    }

    fn camera_shortcuts(&mut self, ui: &egui::Ui, selected: Option<usize>) {
        let scene = self.scene;
        ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::Home) {
                *self.fit = true;
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::Num1) {
                *self.zoom = 1. / i.pixels_per_point();
                *self.fit = false;
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::F) {
                let at = self
                    .editor
                    .selected
                    .and_then(|id| self.editor.records().get(&id))
                    .and_then(|r| r.cell());
                let cell = at
                    .and_then(|at| scene.cells.iter().find(|c| [c.rx, c.ry] == at))
                    .or_else(|| selected.and_then(|n| scene.cells.get(n)));
                if let Some(c) = cell {
                    *self.center = ra2_map_scene::radar::current_cell_position(
                        scene,
                        self.editor.document(),
                        [c.rx, c.ry],
                        self.editor.flat_view,
                    )
                    .unwrap_or(*self.center);
                    *self.fit = false;
                }
            }
        });
    }

    fn cancel_requested(&self, response: &egui::Response) -> bool {
        self.workbench
            .canvas_drag
            .cancel_requested(response, self.workbench.pan_motion)
            && (self.editor.gesture_active()
                || !self.editor.sketch.active
                    && matches!(
                        self.editor.tool,
                        Tool::Paste
                            | Tool::RegionMove
                            | Tool::Clone
                            | Tool::Move
                            | Tool::Place
                            | Tool::Pick
                            | Tool::Tunnel
                    ))
    }
}
