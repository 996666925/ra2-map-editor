//! Terrain hit testing and the map pass underneath the editor's guides.
use super::{
    CutPreview, MapScene, Target, TerrainGpu, navigation::DragFrame, workbench::Workbench,
};
use crate::{camera::MapCamera, document::Cell, editing::Editor};
use eframe::{egui, egui_wgpu};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Hit {
    pub hover_pos: Option<egui::Pos2>,
    pub hover: Option<usize>,
    pub pointer_at: Option<Cell>,
}

impl Workbench {
    pub(super) fn canvas_hit(
        &mut self,
        editor: &Editor,
        scene: &MapScene,
        camera: &MapCamera,
        response: &egui::Response,
        editing: bool,
    ) -> Hit {
        let rect = response.rect;
        let (primary_press, held_or_released) = response.ctx.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down() || i.pointer.primary_released(),
            )
        });
        let continuing_drag =
            editing && editor.tracks_projected_drag() && !primary_press && held_or_released;
        let drag_pos = continuing_drag
            .then(|| response.ctx.input(|i| i.pointer.interact_pos()))
            .flatten()
            .filter(|&pos| !editor.fill_brushing() || rect.contains(pos));
        let mut pick = |p| {
            let world = camera.world_point(rect, p);
            if editor.flat_view {
                self.flat_view.pick(world)
            } else if let Some(at) = editor.flatten_hover(scene, world) {
                self.flat_view.prepare(scene);
                self.flat_view.cell_index(at)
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
            && (continuing_drag || primary_press && response.contains_pointer())
        {
            self.drag_level = scene.cells[index].z;
        }
        // Ongoing gestures and cliff polyline starts also accept points on
        // empty canvas. Picking for selection still uses actual terrain.
        let drag_at = drag_hit.map(|i| [scene.cells[i].rx, scene.cells[i].ry]);
        let pointer_at = drag_at.or_else(|| {
            let draft_pos = hover_pos
                .filter(|_| editing && (projected_cliff_start || editor.tracks_projected_hover()));
            let mut world = camera.world_point(rect, drag_pos.or(draft_pos)?);
            if !editor.flat_view {
                let level = if projected_cliff_start {
                    let flat = editor.projected_drag_cell(world)?;
                    editor.cliff_polyline_reference_level(scene, flat)
                } else {
                    self.drag_level
                };
                world.y += f32::from(level as i8) * vera20k_core::map::terrain::HEIGHT_STEP;
                if projected_cliff_start && primary_press && response.contains_pointer() {
                    self.drag_level = level;
                }
            }
            editor.projected_drag_cell(world)
        });
        Hit {
            hover_pos,
            hover,
            pointer_at,
        }
    }
}

pub(super) struct TerrainPass<'a> {
    pub slot: egui::layers::ShapeIdx,
    pub gpu: &'a Arc<TerrainGpu>,
    pub state: &'a egui_wgpu::RenderState,
    pub target: &'a Arc<Target>,
    pub rect: egui::Rect,
    pub world: egui::Rect,
    pub drag: DragFrame,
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
