//! Apply sampled brush cells while the document transaction is still open.
use super::{BrushStroke, Cell, MapDocument, MapScene, TerrainMode, Tool, terrain_tools, tr};
use crate::document::{Target, TerrainValue, Value};
use crate::editing::{MAX_CELL_SIDE, NO_OVERLAY_ID, SymmetryMode, symmetry};
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The brush and its preview use the same center for even widths. The caller
/// filters the square against the document's Size diamond.
pub(in crate::editing) fn brush_cells(center: Cell, size: u16) -> impl Iterator<Item = Cell> {
    let size = i32::from(size);
    let axis = move |v: u16| {
        let start = i32::from(v) - size / 2;
        start.max(0)..(start + size).min(i32::from(MAX_CELL_SIDE))
    };
    axis(center[0]).flat_map(move |x| axis(center[1]).map(move |y| [x as u16, y as u16]))
}

impl BrushStroke {
    pub(super) fn paint(
        &mut self,
        doc: &mut MapDocument,
        scene: &MapScene,
        at: Option<Cell>,
        symmetry: Option<(SymmetryMode, i16)>,
        feedback: &mut BTreeSet<Cell>,
        overlays: &mut HashMap<Cell, (u16, u8)>,
    ) -> Result<()> {
        let settings = self.settings;
        for center in self.sample_line(at) {
            for cell in brush_cells(center, settings.radius) {
                if !doc.contains_cell(cell) {
                    continue;
                }
                if settings.tool == Tool::Terrain {
                    if settings.mode.edits_height() {
                        // Height changes need the entire stroke before planning.
                        self.cells.insert(cell);
                        feedback.insert(cell);
                    } else {
                        self.stamp_terrain(doc, scene, cell, symmetry, feedback)?;
                    }
                    continue;
                }
                let mirrored = symmetry
                    .and_then(|(mode, offset)| symmetry::mirror_cell(scene, cell, mode, offset));
                for at in std::iter::once(cell).chain(mirrored) {
                    if doc.contains_cell(at) && self.cells.insert(at) {
                        self.paint_overlay(doc, scene, at, feedback, overlays)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn paint_overlay(
        &self,
        doc: &mut MapDocument,
        scene: &MapScene,
        cell: Cell,
        feedback: &mut BTreeSet<Cell>,
        overlays: &mut HashMap<Cell, (u16, u8)>,
    ) -> Result<()> {
        let settings = self.settings;
        let mut repaired = Vec::new();
        let id = match settings.tool {
            Tool::Erase if !settings.erase_layers.overlays => {
                // Non-overlay layers are erased together at release.
                feedback.insert(cell);
                return Ok(());
            }
            Tool::Erase => {
                if let Some(plan) = ra2_map_scene::bridge_tools::erase_head(doc, scene, cell)? {
                    repaired = plan.apply(doc)?;
                }
                NO_OVERLAY_ID
            }
            Tool::Ore => scene
                .catalog
                .ore
                .context(tr!(editing.no_ore_overlay_registered_current_rules))?,
            Tool::Gems => scene
                .catalog
                .gems
                .context(tr!(editing.no_gem_overlay_registered_current_rules))?,
            Tool::Overlay => settings.overlay,
            _ => unreachable!("expected an overlay or erase brush"),
        };
        let frame = if id == NO_OVERLAY_ID {
            0
        } else {
            settings.frame
        };
        doc.set(Target::Overlay(cell), Some(Value::Overlay(id, frame)))?;
        for changed in repaired.into_iter().chain(std::iter::once(cell)) {
            feedback.insert(changed);
            let value = doc.overlay(changed);
            if value.0 == NO_OVERLAY_ID {
                overlays.remove(&changed);
            } else {
                overlays.insert(changed, value);
            }
        }
        Ok(())
    }

    fn stamp_terrain(
        &mut self,
        doc: &mut MapDocument,
        scene: &MapScene,
        cell: Cell,
        symmetry: Option<(SymmetryMode, i16)>,
        feedback: &mut BTreeSet<Cell>,
    ) -> Result<()> {
        let settings = self.settings;
        let brush = scene
            .brushes
            .get(settings.brush)
            .context(tr!(editing.choose_terrain))?;
        let whole = settings.mode == TerrainMode::Template;
        let mut edits: BTreeMap<Cell, TerrainValue> = if whole {
            let Some(footprint) = terrain_tools::drag_template_footprint(doc, scene, brush, cell)?
            else {
                return Ok(());
            };
            if footprint.iter().any(|(at, _, _)| self.cells.contains(at)) {
                return Ok(());
            }
            terrain_tools::template_placement(doc, scene, brush, cell, settings.template_level)?
                .into_iter()
                .collect()
        } else {
            if self.cells.contains(&cell) {
                return Ok(());
            }
            BTreeMap::from([(
                cell,
                terrain_tools::subtile_placement_at_height(
                    doc,
                    scene,
                    brush,
                    cell,
                    settings.template_level,
                )?,
            )])
        };
        if let Some((mode, offset)) = symmetry
            && mode != SymmetryMode::Off
        {
            // Plan the two stamps before either is written. Never leave a
            // partial reflected template at an edge or an overlapping stamp.
            let reflected = edits
                .iter()
                .map(|(&at, &value)| {
                    let to = symmetry::mirror_cell(scene, at, mode, offset)?;
                    doc.check_cell(to).ok()?;
                    let value = if at == to && !whole {
                        value
                    } else {
                        symmetry::mirror_terrain_value(scene, value, at, to, mode, offset)?
                    };
                    Some((to, value))
                })
                .collect::<Option<Vec<_>>>();
            if let Some(reflected) = reflected {
                if reflected.iter().any(|(at, value)| {
                    self.cells.contains(at) || edits.get(at).is_some_and(|v| v != value)
                }) {
                    return Ok(());
                }
                edits.extend(reflected);
            }
        }
        for (at, value) in edits {
            if !self.cells.insert(at) {
                continue;
            }
            if doc.terrain(at) != Some(value) {
                doc.set(Target::Terrain(at), Some(Value::Terrain(value)))?;
                feedback.insert(at);
            }
        }
        Ok(())
    }
}
