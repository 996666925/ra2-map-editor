//! The map canvas coordinates view controls, navigation and one drawing path per frame.
use super::{
    CutPreview, MapScene, MapView, Target, TerrainGpu, map_management, navigation::DragFrame,
    presentation, workbench::Workbench,
};
use crate::{
    camera::MapCamera,
    document::Cell,
    editing::{Editor, MarkerLabels, Tool},
};
use eframe::{egui, egui_wgpu};

mod controls;
mod input;
mod overlays;
mod terrain;
mod viewport;

use controls::Mode;
use input::Hit;
use terrain::TerrainPass;
use viewport::Viewport;

struct Canvas<'a> {
    scene: &'a MapScene,
    editor: &'a mut Editor,
    workbench: &'a mut Workbench,
    center: &'a mut egui::Pos2,
    zoom: &'a mut f32,
    fit: &'a mut bool,
    editing: bool,
    loading_stage: Option<&'static str>,
}

impl MapView {
    pub(super) fn canvas_inner(
        &mut self,
        ui: &mut egui::Ui,
        state: Option<&egui_wgpu::RenderState>,
    ) {
        let Some(scene) = &self.scene else {
            return;
        };
        if self.scene_preparing() {
            self.loading_ui_frames += 1;
        }
        let editing = ui.is_enabled() && !self.editing_blocked();
        let loading_stage = self.loading.then(|| self.stage_label());
        let mut canvas = Canvas {
            scene,
            editor: &mut self.editor,
            workbench: &mut self.workbench,
            center: &mut self.center,
            zoom: &mut self.zoom,
            fit: &mut self.fit,
            editing,
            loading_stage,
        };
        let Some(mode) = canvas.controls(ui, &self.name, &mut self.status) else {
            return;
        };
        let viewport = canvas.navigate(ui, mode, self.selected);
        if canvas.workbench.management.presenting_layers()
            && canvas.draw_layers(ui, &viewport, state, &self.directory, &mut self.status)
        {
            canvas.layer_outline(&viewport);
            return;
        }
        if canvas.editor.sketch.active {
            self.hover = canvas.sketch(&viewport);
            return;
        }
        let terrain =
            canvas.draw_background(ui, &viewport, self.gpu.as_ref(), state, &mut self.target);
        if canvas.workbench.management.presenting_layers() {
            canvas.layer_outline(&viewport);
            return;
        }

        let hit = canvas.map_input(&viewport, &mut self.selected);
        self.hover = hit.hover;
        canvas.edit(
            &viewport,
            hit,
            self.selected,
            terrain,
            &mut self.cut_preview,
        );
    }
}

impl Canvas<'_> {
    fn edit(
        &mut self,
        view: &Viewport,
        hit: Hit,
        selected: Option<usize>,
        terrain: Option<TerrainPass<'_>>,
        cut_preview: &mut Option<CutPreview>,
    ) {
        let mut labels = MarkerLabels::new(view.rect);
        let scene = self.scene;
        let mut draw_preview = |editor: &mut Editor, labels: &mut MarkerLabels| {
            let replaced = terrain.as_ref().is_some_and(|pass| {
                pass.paint(&view.painter, scene, editor, hit.pointer_at, cut_preview)
            });
            editor.draw_terrain_preview(
                &view.painter,
                scene,
                labels,
                &view.camera,
                hit.pointer_at,
                replaced,
            );
        };
        let after_pointer = preview_after_pointer(self.editor);
        if !after_pointer {
            draw_preview(self.editor, &mut labels);
        }
        let tunnels = self
            .editor
            .prepare_tunnels(&view.painter, scene, &mut labels, &view.camera);
        if self.editor.flat_view {
            self.flat_feedback(view);
            if view.can_edit {
                view.dispatch_pointer(self.editor, scene, &hit, None);
            }
            if after_pointer {
                draw_preview(self.editor, &mut labels);
            }
            self.flat_labels(view, &hit, selected, &mut labels);
            tunnels.paint(&view.painter, &mut labels);
            return;
        }

        let markers = self.mission_overlays(view, &hit, &mut labels, tunnels);
        if view.can_edit && !markers.consumed {
            if view.pressed_here() {
                self.editor
                    .region_modifiers(view.response.ctx.input(|i| i.modifiers));
            }
            view.dispatch_pointer(self.editor, scene, &hit, markers.object);
        }
        if after_pointer {
            draw_preview(self.editor, &mut labels);
        }
        if view.can_edit && !self.editor.gesture_active() {
            if view.response.secondary_clicked() && markers.object.is_some() {
                self.editor.select_from_canvas(markers.object);
            }
            view.response
                .context_menu(|ui| self.editor.context_actions(ui, scene));
        }
        self.region_guides(view, &hit, selected, markers.selecting, &mut labels);
    }
}

// These guides need the current press or drag sample. Other previews precede tool input.
fn preview_after_pointer(editor: &Editor) -> bool {
    use ra2_map_scene::terrain_tools::TerrainMode;
    editor.tool == Tool::Erase
        || editor.rectangular_plateau_cut_selected()
        || editor.fill_brushing()
        || (editor.tool == Tool::Terrain
            && matches!(
                editor.terrain_mode,
                TerrainMode::ShoreRepair | TerrainMode::CliffRepair
            ))
}
