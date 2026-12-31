use super::{Canvas, Cell, Editor, MapScene, Tool, Viewport};
use eframe::egui;
use ra2_map_scene::terrain_tools::TerrainMode;

#[derive(Default)]
pub(super) struct Hit {
    pub hover_pos: Option<egui::Pos2>,
    pub hover: Option<usize>,
    pub hover_cell: Option<Cell>,
    // A drag may still have a projected target outside the hovered terrain.
    pub pointer_at: Option<Cell>,
}

impl Canvas<'_> {
    fn canvas_hit(&mut self, view: &Viewport) -> Hit {
        let editor = &*self.editor;
        let scene = self.scene;
        let response = &view.response;
        let camera = &view.camera;
        let rect = response.rect;
        let pointer = &view.pointer;
        let continuing_drag = view.can_edit
            && editor.tracks_projected_drag()
            && !pointer.pressed
            && (pointer.down || pointer.release);
        let drag_pos = continuing_drag
            .then(|| response.ctx.input(|i| i.pointer.interact_pos()))
            .flatten()
            .filter(|&pos| !editor.fill_brushing() || rect.contains(pos));
        let mut pick = |p| {
            let world = camera.world_point(rect, p);
            if editor.flat_view {
                self.workbench.flat_view.pick(world)
            } else if let Some(at) = editor.flatten_hover(scene, world) {
                self.workbench.flat_view.prepare(scene);
                self.workbench.flat_view.cell_index(at)
            } else {
                scene.pick(world)
            }
        };
        let hover_pos = response.hover_pos();
        let hover = hover_pos.and_then(&mut pick);
        let drag_hit = if hover_pos.is_some() {
            hover
        } else {
            drag_pos.and_then(pick)
        };
        let cliff_polyline = editor.cliff_polyline_selected();
        let projected_cliff_start = cliff_polyline && !editor.gesture_active();
        // Keep the projection plane fixed for off-map cliff vertices so
        // returning to the first point still closes a draft over uneven land.
        if let Some(index) = drag_hit
            && (!cliff_polyline || projected_cliff_start)
            && (continuing_drag || view.pressed_here())
        {
            self.workbench.drag_level = scene.cells[index].z;
        }
        // Ongoing gestures and cliff polyline starts also accept points on
        // empty canvas. Picking for selection still uses actual terrain.
        let drag_at = drag_hit.map(|i| [scene.cells[i].rx, scene.cells[i].ry]);
        let pointer_at = drag_at.or_else(|| {
            let draft_pos = hover_pos.filter(|_| {
                view.can_edit && (projected_cliff_start || editor.tracks_projected_hover())
            });
            let mut world = camera.world_point(rect, drag_pos.or(draft_pos)?);
            if !editor.flat_view {
                let level = if projected_cliff_start {
                    let flat = editor.projected_drag_cell(world)?;
                    editor.cliff_polyline_reference_level(scene, flat)
                } else {
                    self.workbench.drag_level
                };
                world.y += f32::from(level as i8) * vera20k_core::map::terrain::HEIGHT_STEP;
                if projected_cliff_start && view.pressed_here() {
                    self.workbench.drag_level = level;
                }
            }
            editor.projected_drag_cell(world)
        });
        Hit {
            hover_pos,
            hover,
            hover_cell: hover.map(|i| [scene.cells[i].rx, scene.cells[i].ry]),
            pointer_at,
        }
    }

    pub(super) fn sketch(&mut self, view: &Viewport) -> Option<usize> {
        let pointer = &view.pointer;
        view.set_cursor(self.editor);
        let hover = view
            .response
            .hover_pos()
            .filter(|_| !view.panning())
            .and_then(|pos| {
                self.workbench
                    .flat_view
                    .pick(view.camera.world_point(view.rect, pos))
            });
        let at = hover.map(|i| [self.scene.cells[i].rx, self.scene.cells[i].ry]);
        if !view.can_edit || !view.response.ctx.input(|i| i.focused) {
            if self.editor.sketch.drawing() {
                self.editor.sketch.cancel();
            }
        } else {
            self.editor.sketch_pointer(
                at,
                view.pressed_here() && !pointer.space,
                pointer.down,
                pointer.release,
            );
        }
        self.workbench.flat_view.draw_sketch(
            &view.painter,
            self.scene,
            self.editor,
            view.rect,
            &view.camera,
            at,
        );
        if self.editor.sketch.boundaries {
            self.workbench.size_guide.draw(
                &view.painter,
                self.scene,
                true,
                view.rect,
                &view.camera,
            );
        }
        hover
    }

    pub(super) fn map_input(&mut self, view: &Viewport, selected: &mut Option<usize>) -> Hit {
        view.set_cursor(self.editor);
        // Navigation keeps drafts visible, without projecting edits under passing cells.
        let hit = if view.panning() {
            Hit::default()
        } else {
            self.canvas_hit(view)
        };
        // Space on a focused canvas also generates a keyboard click.
        if !view.panning()
            && view.response.clicked()
            && (view.pointer.release
                || !view.response.ctx.input(|i| i.key_pressed(egui::Key::Space)))
        {
            *selected = hit.hover;
        }
        if self.editor.map_boundaries {
            self.workbench.size_guide.draw(
                &view.painter,
                self.scene,
                self.editor.flat_view,
                view.rect,
                &view.camera,
            );
        }
        self.editor
            .brush_modifiers(view.response.ctx.input(|i| i.modifiers));
        self.flatten_shortcuts(view, hit.hover_cell);
        hit
    }

    fn flatten_shortcuts(&mut self, view: &Viewport, at: Option<Cell>) {
        if view.keyboard
            && !view.panning()
            && view.response.hovered()
            && !self.editor.gesture_active()
            && self.editor.tool == Tool::Terrain
            && self.editor.terrain_mode == TerrainMode::Flatten
            && let Some(at) = at
        {
            let direction = view.response.ctx.input_mut(|i| {
                if i.modifiers.ctrl || i.modifiers.command || i.modifiers.alt {
                    return 0;
                }
                let mods = i.modifiers;
                i8::from(i.consume_key(mods, egui::Key::ArrowUp))
                    - i8::from(i.consume_key(mods, egui::Key::ArrowDown))
            });
            if direction != 0 {
                self.editor
                    .nudge_flatten_height(self.scene, at, direction > 0);
            }
        }
    }
}

impl Viewport {
    pub(super) fn dispatch_pointer(
        &self,
        editor: &mut Editor,
        scene: &MapScene,
        hit: &Hit,
        marker: Option<u64>,
    ) {
        editor.pointer(
            scene,
            hit.pointer_at,
            self.pressed_here(),
            self.pointer.down,
            self.pointer.release,
            marker,
        );
    }

    fn set_cursor(&self, editor: &Editor) {
        if self.response.hovered() {
            self.response.ctx.set_cursor_icon(if self.panning() {
                egui::CursorIcon::Grabbing
            } else if self.pointer.space && (editor.sketch.active || self.keyboard) {
                egui::CursorIcon::Grab
            } else if !editor.sketch.active && editor.tool == Tool::Select {
                egui::CursorIcon::Default
            } else {
                egui::CursorIcon::Crosshair
            });
        }
    }
}
