use super::{Canvas, Cell, CutPreview, DragFrame, Editor, MapScene, Target, TerrainGpu, Viewport};
use eframe::{egui, egui_wgpu};
use std::sync::Arc;

impl Canvas<'_> {
    pub(super) fn draw_layers(
        &mut self,
        ui: &egui::Ui,
        viewport: &Viewport,
        state: Option<&egui_wgpu::RenderState>,
        directory: &std::path::Path,
        status: &mut String,
    ) -> bool {
        let management = &mut self.workbench.management;
        if let Some(state) = state {
            management.bind_gpu(state);
            if let Err(error) = management.poll_layers(ui.ctx(), directory) {
                *status = format!("{error:#}");
            }
        }
        if management.open {
            management.canvas(
                ui,
                self.scene,
                viewport.rect,
                &viewport.response,
                &viewport.camera,
                viewport.panning(),
            );
        }
        management.draw_layers(
            &viewport.painter,
            viewport.rect,
            &viewport.camera,
            viewport.pixel_size(),
            self.editor.view_options(),
        )
    }

    pub(super) fn layer_outline(&self, viewport: &Viewport) {
        let management = &self.workbench.management;
        if management.open {
            management.outline(&viewport.painter, viewport.rect, &viewport.camera);
        }
    }

    pub(super) fn draw_background<'a>(
        &mut self,
        ui: &egui::Ui,
        viewport: &Viewport,
        gpu: Option<&'a Arc<TerrainGpu>>,
        state: Option<&'a egui_wgpu::RenderState>,
        target: &'a mut Option<Arc<Target>>,
    ) -> Option<TerrainPass<'a>> {
        if self.editor.flat_view {
            self.workbench.flat_view.draw(
                &viewport.painter,
                self.scene,
                self.editor,
                viewport.rect,
                &viewport.camera,
            );
            return None;
        }
        let (gpu, state) = (gpu?, state?);
        let size = viewport.pixel_size();
        let target = target.get_or_insert_with(|| gpu.target(&state.device, size));
        if target.size != size {
            *target = gpu.target(&state.device, size);
        }
        if self.workbench.management.presenting_layers() {
            ui.painter().add(gpu.callback(
                viewport.rect,
                target.clone(),
                viewport.world,
                self.editor.view_options(),
            ));
            return None;
        }
        // Reserve the terrain pass below guides until the current pointer sample is available.
        Some(TerrainPass {
            slot: ui.painter().add(egui::Shape::Noop),
            gpu,
            state,
            target,
            rect: viewport.rect,
            world: viewport.world,
            drag: viewport.drag,
        })
    }
}

pub(super) struct TerrainPass<'a> {
    slot: egui::layers::ShapeIdx,
    gpu: &'a Arc<TerrainGpu>,
    state: &'a egui_wgpu::RenderState,
    target: &'a Arc<Target>,
    rect: egui::Rect,
    world: egui::Rect,
    drag: DragFrame,
}

impl TerrainPass<'_> {
    /// A just-committed cut can still be waiting for scene publication.
    /// Keep that patch visible even when the user immediately starts panning.
    pub(super) fn paint(
        &self,
        painter: &egui::Painter,
        scene: &MapScene,
        editor: &mut Editor,
        pointer_at: Option<Cell>,
        cut_preview: &mut Option<CutPreview>,
    ) -> bool {
        let Self {
            slot,
            gpu,
            state,
            target,
            rect,
            world,
            drag,
        } = *self;
        let patch = if let Some(plan) = editor.cut_terrain_preview(scene, pointer_at) {
            if cut_preview.as_ref().is_none_or(|cached| {
                cached.plan.as_ptr() != Arc::as_ptr(&plan)
                    || cached.target.as_ptr() != Arc::as_ptr(target)
            }) {
                *cut_preview = scene
                    .visual
                    .terrain_preview(&scene.palette, &plan.edits)
                    .and_then(|preview| {
                        gpu.prepare_terrain_preview(&state.device, &state.queue, target, preview)
                            .ok()
                    })
                    .map(|gpu| CutPreview {
                        plan: Arc::downgrade(&plan),
                        target: Arc::downgrade(target),
                        gpu,
                    });
            }
            cut_preview.as_ref().map(|cached| cached.gpu.clone())
        } else {
            if !editor.gesture_active() {
                *cut_preview = None;
            }
            None
        };
        let replaced = patch.is_some();
        let options = editor.view_options();
        let callback = if drag == DragFrame::Panning && !replaced {
            gpu.pan_callback(&state.device, rect, target.clone(), world, options)
        } else {
            gpu.preview_callback(rect, target.clone(), world, options, patch)
        };
        painter.set(slot, callback);
        replaced
    }
}
