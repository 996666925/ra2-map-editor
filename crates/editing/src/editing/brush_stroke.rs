//! State and sampling rules for a single continuous brush gesture.
use super::{Cell, Editor, EraseLayers, MapScene, TerrainMode, Tool, height_edit::HeightEdit, tr};
use crate::document::{EditCheckpoint, MapDocument, cell_line};
use anyhow::Result;
use ra2_map_scene::terrain_tools;
use std::collections::BTreeSet;

mod paint;
pub(super) use paint::brush_cells;

#[derive(Clone, Copy)]
pub(super) struct StrokeSettings {
    pub(super) tool: Tool,
    pub(super) mode: TerrainMode,
    pub(super) erase_layers: EraseLayers,
    pub(super) brush: usize,
    pub(super) radius: u16,
    pub(super) lat: bool,
    pub(super) smooth: bool,
    pub(super) level: u8,
    pub(super) height_change: terrain_tools::HeightChange,
    pub(super) height_origin: Option<Cell>,
    pub(super) height_connected: bool,
    pub(super) height_steep: bool,
    pub(super) height_vertices: bool,
    pub(super) height_force: bool,
    pub(super) walls: bool,
    pub(super) overlay: u16,
    pub(super) frame: u8,
    pub(super) template_level: Option<u8>,
}

struct SegmentCheckpoint {
    document: EditCheckpoint,
    cells: BTreeSet<Cell>,
    feedback: BTreeSet<Cell>,
}

/// Owns the settings snapshot and per-cell history for one brush gesture.
/// Rewinding a constrained segment restores both the document savepoint and
/// the gesture's sampled/feedback sets, so a rerouted line can be replayed.
pub(super) struct BrushStroke {
    pub(super) interaction_id: String,
    settings: StrokeSettings,
    cells: BTreeSet<Cell>,
    last: Option<Cell>,
    segment: Option<SegmentCheckpoint>,
}

struct StrokeSummary {
    name: &'static str,
    feedback_count: usize,
    mirrors_at_commit: bool,
    clear_feedback: bool,
}

impl BrushStroke {
    fn new(settings: StrokeSettings) -> Self {
        Self {
            interaction_id: ra2_map_mcp::identity("interaction"),
            settings,
            cells: BTreeSet::new(),
            last: None,
            segment: None,
        }
    }

    pub(super) fn settings(&self) -> StrokeSettings {
        self.settings
    }

    pub(super) fn cells(&self) -> &BTreeSet<Cell> {
        &self.cells
    }

    pub(super) fn clear_line_segment(&mut self) {
        self.segment = None;
    }

    fn rewind_line_if_pointer_moved(
        &mut self,
        document: &mut MapDocument,
        feedback: &mut BTreeSet<Cell>,
        origin: Option<Cell>,
        at: Option<Cell>,
    ) -> Result<bool> {
        let Some(origin) = origin else {
            self.clear_line_segment();
            return Ok(false);
        };
        let segment = self.segment.get_or_insert_with(|| SegmentCheckpoint {
            document: document.edit_checkpoint(),
            cells: self.cells.clone(),
            feedback: feedback.clone(),
        });
        if at.is_none() || self.last == at {
            return Ok(false);
        }
        document.restore_edit(&segment.document)?;
        self.cells.clone_from(&segment.cells);
        feedback.clone_from(&segment.feedback);
        self.last = Some(origin);
        Ok(true)
    }

    /// Return every grid cell between the prior sample and `at`, inclusive.
    /// Leaving the canvas resets interpolation so re-entry starts a new leg.
    fn sample_line(&mut self, at: Option<Cell>) -> Vec<Cell> {
        let Some(at) = at else {
            self.last = None;
            return Vec::new();
        };
        let line = cell_line(self.last.unwrap_or(at), at);
        self.last = Some(at);
        line
    }

    /// Apply the final document edits for this gesture before the Editor
    /// creates its single undo transaction and publishes cache/UI effects.
    fn finish(
        self,
        document: &mut MapDocument,
        scene: &MapScene,
        height_edit: &mut HeightEdit,
        feedback: &mut BTreeSet<Cell>,
    ) -> Result<StrokeSummary> {
        let settings = self.settings;
        if settings.tool == Tool::Terrain {
            let planned_height = matches!(settings.mode, TerrainMode::Raise | TerrainMode::Lower);
            if planned_height {
                let plan = height_edit
                    .plan(document, scene, &self.cells, settings.into())
                    .map_err(anyhow::Error::msg)?;
                *feedback = plan.apply(document)?.into_iter().collect();
            } else if settings.mode.edits_height() {
                *feedback = terrain_tools::height_with_change(
                    document,
                    scene,
                    &self.cells,
                    settings.mode,
                    settings.level,
                    settings.smooth,
                    settings.height_change,
                )?
                .into_iter()
                .collect();
            }
            if settings.lat && !planned_height && !feedback.is_empty() {
                let recalculated = terrain_tools::recalculate(document, scene, feedback)?;
                feedback.extend(recalculated);
            }
        } else if settings.tool == Tool::Erase {
            let changed = settings.erase_layers.finish(
                document,
                scene,
                &self.cells,
                feedback,
                settings.walls,
            )?;
            feedback.extend(changed);
        } else if settings.walls {
            let changed = terrain_tools::connect_walls(document, scene, feedback)?;
            feedback.extend(changed);
        }

        Ok(StrokeSummary {
            name: if settings.tool == Tool::Terrain {
                settings.mode.name()
            } else {
                settings.tool.name_key()
            },
            feedback_count: feedback.len(),
            mirrors_at_commit: settings.tool == Tool::Terrain && settings.mode.edits_height(),
            clear_feedback: settings.tool == Tool::Erase,
        })
    }
}

impl Editor {
    pub(super) fn brush_pointer(
        &mut self,
        scene: &MapScene,
        at: Option<Cell>,
        press: bool,
        down: bool,
        release: bool,
    ) {
        // Keep the press-time settings through release, including off-canvas releases.
        let mut stroke = match self.gesture.stroke.take() {
            Some(stroke) => stroke,
            None if press => self.begin_brush(at),
            None => return,
        };
        if (press || down || release)
            && let Err(error) = self.update_brush(scene, &mut stroke, at)
        {
            self.abort_stroke(scene, error);
            return;
        }
        if down && !release {
            self.gesture.stroke = Some(stroke);
        } else if let Err(error) = self.finish_brush(scene, stroke) {
            self.abort_stroke(scene, error);
        }
    }

    fn begin_brush(&mut self, at: Option<Cell>) -> BrushStroke {
        self.gesture.feedback.clear();
        BrushStroke::new(StrokeSettings {
            tool: self.tool,
            mode: self.terrain_mode,
            erase_layers: self.erase_layers,
            brush: self.brush,
            radius: if self.tool == Tool::Terrain && self.terrain_mode == TerrainMode::Template {
                1
            } else {
                self.brush_size()
            },
            lat: self.auto_lat && !(self.gesture.brush_ctrl && self.gesture.brush_shift),
            smooth: self.smooth_heights,
            level: self.flatten_level,
            height_change: self.height_change(),
            height_origin: at,
            height_connected: self.gesture.brush_ctrl,
            height_steep: self.gesture.brush_shift,
            height_vertices: self.height_vertices && self.smooth_heights,
            height_force: self.gesture.brush_ctrl
                && self.gesture.brush_shift
                && self.smooth_heights,
            walls: self.auto_walls,
            overlay: self.overlay_id,
            frame: self.overlay_frame,
            template_level: self.template_level,
        })
    }

    fn update_brush(
        &mut self,
        scene: &MapScene,
        stroke: &mut BrushStroke,
        at: Option<Cell>,
    ) -> Result<()> {
        if stroke.rewind_line_if_pointer_moved(
            self.session.document.as_mut().unwrap(),
            &mut self.gesture.feedback,
            self.gesture.brush_direction.line_origin(),
            at,
        )? {
            self.cache(scene);
        }
        stroke.paint(
            self.session.document.as_mut().unwrap(),
            scene,
            at,
            self.gesture
                .pending_symmetry
                .map(|(mode, offset, _)| (mode, offset)),
            &mut self.gesture.feedback,
            &mut self.overlays,
        )
    }

    fn finish_brush(&mut self, scene: &MapScene, stroke: BrushStroke) -> Result<()> {
        let summary = stroke.finish(
            self.session.document.as_mut().unwrap(),
            scene,
            &mut self.gesture.height_edit,
            &mut self.gesture.feedback,
        )?;
        if !summary.mirrors_at_commit {
            // Both halves were already edited, including LAT, wall and bridge repairs.
            self.gesture.pending_symmetry = None;
        }
        self.commit(scene, summary.name);
        self.status = tr!(
            common.cells,
            arg0 = crate::i18n::text(summary.name),
            arg1 = summary.feedback_count
        );
        if summary.clear_feedback {
            self.gesture.feedback.clear();
        }
        Ok(())
    }
}
