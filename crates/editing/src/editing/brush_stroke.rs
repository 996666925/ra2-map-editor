//! State and sampling rules for a single continuous brush gesture.
use super::{Cell, EraseLayers, Tool};
use super::{MapScene, height_edit::HeightEdit};
use crate::document::{EditCheckpoint, MapDocument, cell_line};
use ra2_map_scene::terrain_tools;
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
pub(super) struct StrokeSettings {
    pub(super) tool: Tool,
    pub(super) mode: terrain_tools::TerrainMode,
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

pub(super) struct StrokeSummary {
    pub(super) name: &'static str,
    pub(super) feedback_count: usize,
    pub(super) mirrors_at_commit: bool,
    pub(super) clear_feedback: bool,
}

impl BrushStroke {
    pub(super) fn new(settings: StrokeSettings) -> Self {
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

    pub(super) fn contains(&self, cell: &Cell) -> bool {
        self.cells.contains(cell)
    }

    pub(super) fn record(&mut self, cell: Cell) -> bool {
        self.cells.insert(cell)
    }

    pub(super) fn clear_line_segment(&mut self) {
        self.segment = None;
    }

    pub(super) fn remember_line_segment(
        &mut self,
        document: &MapDocument,
        feedback: &BTreeSet<Cell>,
    ) {
        self.segment.get_or_insert_with(|| SegmentCheckpoint {
            document: document.edit_checkpoint(),
            cells: self.cells.clone(),
            feedback: feedback.clone(),
        });
    }

    pub(super) fn rewind_line_if_pointer_moved(
        &mut self,
        document: &mut MapDocument,
        feedback: &mut BTreeSet<Cell>,
        origin: Cell,
        at: Option<Cell>,
    ) -> anyhow::Result<bool> {
        if at.is_none() || self.last == at {
            return Ok(false);
        }
        let segment = self
            .segment
            .as_ref()
            .expect("constrained segment checkpoint is present");
        document.restore_edit(&segment.document)?;
        self.cells.clone_from(&segment.cells);
        feedback.clone_from(&segment.feedback);
        self.last = Some(origin);
        Ok(true)
    }

    /// Return every grid cell between the prior sample and `at`, inclusive.
    /// Leaving the canvas resets interpolation so re-entry starts a new leg.
    pub(super) fn sample_line(&mut self, at: Option<Cell>) -> Vec<Cell> {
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
    pub(super) fn finish(
        self,
        document: &mut MapDocument,
        scene: &MapScene,
        height_edit: &mut HeightEdit,
        feedback: &mut BTreeSet<Cell>,
    ) -> anyhow::Result<StrokeSummary> {
        let settings = self.settings;
        if settings.tool == Tool::Terrain {
            let planned_height = matches!(
                settings.mode,
                terrain_tools::TerrainMode::Raise | terrain_tools::TerrainMode::Lower
            );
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
