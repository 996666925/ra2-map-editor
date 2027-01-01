//! Symmetry for terrain operations uses only the axes captured in the request.
use super::*;
use crate::editing::{Editor, SymmetryMode, symmetry};
use ra2_map_assets::catalog::TerrainBrush;
use ra2_map_mcp::contracts::{SymmetryConfiguration, SymmetryMode as ContractMode};

/// The original selection stays fixed even when a planner expands its footprint.
pub(super) struct TerrainScope<'a> {
    pub(super) scene: &'a MapScene,
    pub(super) cells: &'a BTreeSet<Cell>,
    mode: SymmetryMode,
    offset: i16,
}

impl<'a> TerrainScope<'a> {
    pub(super) fn new(
        scene: &'a MapScene,
        cells: &'a BTreeSet<Cell>,
        configuration: Option<SymmetryConfiguration>,
    ) -> Result<Self> {
        let (mode, offset) = if let Some(config) = configuration {
            // Even an explicitly disabled axis must have valid offsets.
            Editor::validate_symmetry_configuration(scene, config)?;
            match config.mode {
                ContractMode::Off => (SymmetryMode::Off, 0),
                ContractMode::Horizontal => (SymmetryMode::Horizontal, config.horizontal_offset),
                ContractMode::Vertical => (SymmetryMode::Vertical, config.vertical_offset),
            }
        } else {
            (SymmetryMode::Off, 0)
        };
        Ok(Self {
            scene,
            cells,
            mode,
            offset,
        })
    }

    pub(super) fn active(&self) -> bool {
        self.mode != SymmetryMode::Off
    }

    fn mapped_cell(&self, doc: &MapDocument, at: Cell) -> Option<Cell> {
        symmetry::mirror_cell(self.scene, at, self.mode, self.offset)
            .filter(|&to| doc.contains_cell(to))
    }

    fn input(&self, doc: &MapDocument, at: Cell) -> Result<Cell> {
        self.mapped_cell(doc, at)
            .context("Terrain input cannot map completely across the explicit symmetry axis")
    }

    /// Roads, ramps and bridges fit directional art after resolving both paths.
    pub(super) fn with_mirror<T>(
        &self,
        doc: &MapDocument,
        plan: impl FnOnce(Option<&dyn Fn(Cell) -> Result<Cell>>) -> Result<T>,
    ) -> Result<T> {
        let mirror = |at| self.input(doc, at);
        plan(self.active().then_some(&mirror))
    }

    pub(super) fn expand(
        &self,
        doc: &MapDocument,
        mut cells: BTreeSet<Cell>,
    ) -> Result<BTreeSet<Cell>> {
        if self.active() {
            let reflected = cells
                .iter()
                .map(|&at| self.input(doc, at))
                .collect::<Result<Vec<_>>>()?;
            cells.extend(reflected);
        }
        Ok(cells)
    }

    /// Apply selection-based tools once so shared cells and neighbors are processed together.
    pub(super) fn apply_selection(
        &self,
        doc: &mut MapDocument,
        edit: impl FnOnce(&mut MapDocument, &BTreeSet<Cell>) -> Result<()>,
    ) -> Result<()> {
        if !self.active() {
            return edit(doc, self.cells);
        }
        let both = self.expand(doc, self.cells.clone())?;
        doc.atomic(|doc| edit(doc, &both))
    }

    /// Fills and height tools resolve connectivity on the source side alone.
    /// A fresh fork isolates their changes from all earlier batch and parent edits.
    pub(super) fn apply_delta<T>(
        &self,
        doc: &mut MapDocument,
        edit: impl FnOnce(&mut MapDocument) -> Result<T>,
    ) -> Result<()> {
        if !self.active() {
            edit(doc)?;
            return Ok(());
        }
        // Validate the entire captured scope even when the edit produces no writes.
        for &at in self.cells {
            self.input(doc, at)?;
        }
        let authored = {
            let mut source = doc.fork();
            edit(&mut source)?;
            source
                .pending_targets()
                .filter_map(|target| {
                    let after = source.value(target);
                    (doc.value(target) != after).then(|| (target.clone(), after))
                })
                .collect::<BTreeMap<_, _>>()
        };
        let mut reflected = BTreeMap::new();
        for (target, value) in &authored {
            let (at, to, mapped) = self.reflect_change(doc, target, value)?;
            // A source edit takes precedence when the two footprints overlap.
            if !authored.contains_key(&to)
                && let Some(previous) = reflected.insert(to, mapped.clone())
            {
                ensure!(
                    previous == mapped,
                    "Reflected terrain results conflict at {},{}",
                    at[0],
                    at[1]
                );
            }
        }
        doc.atomic(|doc| {
            for (target, value) in authored.into_iter().chain(reflected) {
                doc.set(target, value)?;
            }
            Ok(())
        })
    }

    fn reflect_change(
        &self,
        doc: &MapDocument,
        target: &Target,
        value: &Option<Value>,
    ) -> Result<(Cell, Target, Option<Value>)> {
        match (target, value) {
            (Target::Terrain(at), Some(Value::Terrain(terrain))) => {
                let to = self.mapped_cell(doc, *at).context(
                    "Terrain result cannot map completely across the explicit symmetry axis",
                )?;
                let reflected = if to == *at {
                    *terrain
                } else {
                    Editor::mirror_terrain_value(self.scene, *terrain, *at, to, self.mode, self.offset)
                        .context("Directional terrain result cannot map completely across the explicit symmetry axis")?
                };
                Ok((to, Target::Terrain(to), Some(Value::Terrain(reflected))))
            }
            (Target::Overlay(at), Some(Value::Overlay(..))) => {
                let to = self.mapped_cell(doc, *at).context(
                    "Overlay result cannot map completely across the explicit symmetry axis",
                )?;
                Ok((to, Target::Overlay(to), value.clone()))
            }
            _ => bail!("Ordinary terrain symmetry produced an unsupported side effect"),
        }
    }

    /// A template must map completely, including unchanged source subtiles.
    /// Fit both footprints before recalculating transitions along their edges.
    pub(super) fn stamp(
        &self,
        doc: &mut MapDocument,
        brush: &TerrainBrush,
        cell: Cell,
        whole_template: bool,
        base_level: Option<u8>,
        auto_lat: bool,
    ) -> Result<()> {
        if !self.active() {
            let touched = terrain_tools::stamp_at_height(
                doc,
                self.scene,
                brush,
                cell,
                whole_template,
                base_level,
            )?;
            if auto_lat {
                terrain_tools::recalculate(doc, self.scene, &touched.into_iter().collect())?;
            }
            return Ok(());
        }
        let source = if whole_template {
            terrain_tools::template_placement(doc, self.scene, brush, cell, base_level)?
        } else {
            vec![(
                cell,
                terrain_tools::subtile_placement_at_height(
                    doc, self.scene, brush, cell, base_level,
                )?,
            )]
        };
        let mut edits: BTreeMap<_, _> = source.iter().copied().collect();
        for (at, value) in source {
            let to = self.input(doc, at)?;
            let reflected = if at == to && !whole_template {
                value
            } else {
                Editor::mirror_terrain_value(self.scene, value, at, to, self.mode, self.offset)
                    .context("Directional terrain template cannot map completely across the explicit symmetry axis")?
            };
            ensure!(
                edits.get(&to).is_none_or(|existing| *existing == reflected),
                "Mirrored terrain stamps overlap with conflicting values"
            );
            edits.insert(to, reflected);
        }
        doc.atomic(|doc| {
            let mut touched = BTreeSet::new();
            for (at, value) in edits {
                doc.set(Target::Terrain(at), Some(Value::Terrain(value)))?;
                touched.insert(at);
            }
            if auto_lat && !touched.is_empty() {
                terrain_tools::recalculate(doc, self.scene, &touched)?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
