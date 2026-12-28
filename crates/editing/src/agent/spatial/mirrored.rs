//! Explicit terrain symmetry compiles logical inputs jointly, before fitting art.
use super::*;
use crate::editing::{Editor, SymmetryMode, symmetry};
use ra2_map_mcp::contracts::{SymmetryConfiguration, SymmetryMode as ContractMode};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

fn axes(configuration: SymmetryConfiguration) -> (SymmetryMode, i16) {
    match configuration.mode {
        ContractMode::Off => (SymmetryMode::Off, 0),
        ContractMode::Horizontal => (SymmetryMode::Horizontal, configuration.horizontal_offset),
        ContractMode::Vertical => (SymmetryMode::Vertical, configuration.vertical_offset),
    }
}

fn bridge_kind(kind: BridgeKind) -> bridge_tools::BridgeKind {
    match kind {
        BridgeKind::Concrete => bridge_tools::BridgeKind::HighConcrete,
        BridgeKind::Wood => bridge_tools::BridgeKind::HighWood,
        BridgeKind::LowConcrete => bridge_tools::BridgeKind::LowConcrete,
        BridgeKind::LowWood => bridge_tools::BridgeKind::LowWood,
    }
}

fn road_style(style: RoadStyle) -> road_tools::RoadStyle {
    match style {
        RoadStyle::Paved => road_tools::RoadStyle::Paved,
        RoadStyle::Dirt => road_tools::RoadStyle::Dirt,
    }
}

fn mapped_cell(
    doc: &MapDocument,
    scene: &MapScene,
    at: Cell,
    mode: SymmetryMode,
    offset: i16,
) -> Result<Cell> {
    symmetry::mirror_cell(scene, at, mode, offset)
        .filter(|&to| doc.contains_cell(to))
        .context("Terrain input cannot map completely across the explicit symmetry axis")
}

pub(super) fn graded_ramp(
    doc: &MapDocument,
    scene: &MapScene,
    endpoints: [Cell; 2],
    options: cliff_authoring::RampOptions,
    configuration: Option<SymmetryConfiguration>,
) -> Result<PlateauPlan> {
    let (mode, offset) = if let Some(config) = configuration {
        Editor::validate_symmetry_configuration(scene, config)?;
        axes(config)
    } else {
        (SymmetryMode::Off, 0)
    };
    let mirror = |at| mapped_cell(doc, scene, at, mode, offset);
    let mirror = (mode != SymmetryMode::Off).then_some(&mirror as &dyn Fn(Cell) -> Result<Cell>);
    Editor::fit_ramp(endpoints, mirror, |start, end| {
        cliff_authoring::graded_ramp(doc, scene, start, end, options)
    })
}

fn expanded_cells(
    doc: &MapDocument,
    scene: &MapScene,
    mut cells: BTreeSet<Cell>,
    mode: SymmetryMode,
    offset: i16,
) -> Result<BTreeSet<Cell>> {
    let reflected = cells
        .iter()
        .map(|&at| mapped_cell(doc, scene, at, mode, offset))
        .collect::<Result<Vec<_>>>()?;
    cells.extend(reflected);
    Ok(cells)
}

fn apply_ordinary(
    doc: &mut MapDocument,
    scene: &MapScene,
    operation: &TerrainOperation,
    cells: &BTreeSet<Cell>,
    mode: SymmetryMode,
    offset: i16,
) -> Result<bool> {
    match operation {
        TerrainOperation::Ground {
            material,
            material_ref,
            auto_lat,
            ..
        }
        | TerrainOperation::GroundFill {
            material,
            material_ref,
            auto_lat,
            ..
        } => {
            let seed = match operation {
                TerrainOperation::GroundFill { seed, .. } => Some(*seed),
                _ => None,
            };
            if let Some(seed) = seed {
                ensure!(
                    cells.contains(&seed),
                    "Ground fill seed must be inside the frozen scope"
                );
            }
            let brush = terrain_catalog::ground_brush(scene, *material, material_ref.as_deref())?;
            // Validate the captured input even if the source plan has no writable cells.
            let _ = expanded_cells(doc, scene, cells.clone(), mode, offset)?;
            let selected = if let Some(seed) = seed {
                fill_tools::connected(doc, scene, seed)?
            } else {
                cells.clone()
            };
            let mut source = doc.fork();
            fill_tools::plan(doc, scene, brush, selected, *auto_lat)?.apply(&mut source)?;
            apply_reflected_delta(doc, scene, &source, mode, offset)?;
            Ok(true)
        }
        TerrainOperation::Stamp {
            tile_id,
            template_ref,
            variant,
            subtile,
            cell,
            whole_template,
            base_level,
            auto_lat,
            ..
        } => {
            let brush = terrain_catalog::stamp_brush(
                scene,
                *tile_id,
                *variant,
                *subtile,
                template_ref.as_deref(),
            )?;
            let source_edits: BTreeMap<_, _> = if *whole_template {
                terrain_tools::template_placement(doc, scene, brush, *cell, *base_level)?
                    .into_iter()
                    .collect()
            } else {
                BTreeMap::from([(
                    *cell,
                    terrain_tools::subtile_placement_at_height(
                        doc,
                        scene,
                        brush,
                        *cell,
                        *base_level,
                    )?,
                )])
            };
            let mut edits = source_edits.clone();
            for (&at, &value) in &source_edits {
                let to = mapped_cell(doc, scene, at, mode, offset)?;
                let reflected = if at == to && !*whole_template {
                    value
                } else {
                    Editor::mirror_terrain_value(scene, value, at, to, mode, offset)
                        .context("Directional terrain template cannot map completely across the explicit symmetry axis")?
                };
                ensure!(
                    edits.get(&to).is_none_or(|existing| *existing == reflected),
                    "Mirrored terrain stamps overlap with conflicting values"
                );
                edits.insert(to, reflected);
            }
            let mut candidate = doc.fork();
            let mut touched = BTreeSet::new();
            for (at, value) in edits {
                candidate.set(Target::Terrain(at), Some(Value::Terrain(value)))?;
                touched.insert(at);
            }
            if *auto_lat && !touched.is_empty() {
                terrain_tools::recalculate(&mut candidate, scene, &touched)?;
            }
            *doc = candidate;
            Ok(true)
        }
        TerrainOperation::Height {
            mode: height_mode,
            change,
            smooth,
            auto_lat,
            origin,
            connected,
            steep,
            vertices,
            force,
            ..
        } => {
            ensure!(
                origin.is_none_or(|at| cells.contains(&at)),
                "Height origin must be inside the frozen scope"
            );
            let _ = expanded_cells(doc, scene, cells.clone(), mode, offset)?;
            let change = match change {
                HeightChange::Step { steps } => terrain_tools::HeightChange::Step(*steps),
                HeightChange::To { level } => terrain_tools::HeightChange::To(*level),
            };
            let mut source = doc.fork();
            if matches!(height_mode, HeightMode::Set) {
                let terrain_tools::HeightChange::To(level) = change else {
                    bail!("Set height requires change.op=to");
                };
                let plan = ra2_map_scene::flatten_tools::plan_with_options(
                    doc,
                    scene,
                    cells,
                    level,
                    *smooth,
                    ra2_map_scene::flatten_tools::Options {
                        steep: *steep,
                        vertices: *vertices,
                        force: *force,
                        paved_roads: true,
                    },
                )?;
                let changed: BTreeSet<_> = plan.apply(&mut source)?.into_iter().collect();
                if *auto_lat && !changed.is_empty() {
                    terrain_tools::recalculate(&mut source, scene, &changed)?;
                }
            } else {
                use crate::editing::height_edit::{HeightEdit, Settings};
                let terrain_mode = if matches!(height_mode, HeightMode::Raise) {
                    terrain_tools::TerrainMode::Raise
                } else {
                    terrain_tools::TerrainMode::Lower
                };
                HeightEdit::default()
                    .plan(
                        doc,
                        scene,
                        cells,
                        Settings {
                            mode: terrain_mode,
                            change,
                            smooth: *smooth,
                            lat: *auto_lat,
                            origin: *origin,
                            connected: *connected,
                            steep: *steep,
                            vertices: *vertices,
                            force: *force,
                        },
                    )
                    .map_err(anyhow::Error::msg)?
                    .apply(&mut source)?;
            }
            apply_reflected_delta(doc, scene, &source, mode, offset)?;
            Ok(true)
        }
        TerrainOperation::HeightFill { seed, level, .. } => {
            ensure!(
                cells.contains(seed),
                "Height fill seed must be inside the frozen scope"
            );
            let _ = expanded_cells(doc, scene, cells.clone(), mode, offset)?;
            let mut source = doc.fork();
            height_tools::fill(doc, scene, *seed, *level)?.apply(&mut source)?;
            apply_reflected_delta(doc, scene, &source, mode, offset)?;
            Ok(true)
        }
        TerrainOperation::CliffHeightRepair { base, .. } => {
            let _ = expanded_cells(doc, scene, cells.clone(), mode, offset)?;
            let mut source = doc.fork();
            height_tools::repair(doc, scene, cells, *base)?.apply(&mut source)?;
            apply_reflected_delta(doc, scene, &source, mode, offset)?;
            Ok(true)
        }
        TerrainOperation::Overlay {
            type_id,
            frame,
            auto_walls,
            ..
        } => {
            let id = scene
                .catalog
                .overlays
                .iter()
                .position(|id| id == type_id)
                .and_then(|id| u16::try_from(id).ok())
                .filter(|id| *id < NO_OVERLAY_ID)
                .context("Unknown overlay type; query overlay_types")?;
            let both = expanded_cells(doc, scene, cells.clone(), mode, offset)?;
            let mut candidate = doc.fork();
            for &at in &both {
                candidate.set(Target::Overlay(at), Some(Value::Overlay(id, *frame)))?;
            }
            if *auto_walls {
                terrain_tools::connect_walls(&mut candidate, scene, &both)?;
            }
            *doc = candidate;
            Ok(true)
        }
        TerrainOperation::RemoveOverlays { auto_walls, .. } => {
            let both = expanded_cells(doc, scene, cells.clone(), mode, offset)?;
            let mut candidate = doc.fork();
            remove_overlays(&mut candidate, scene, &both, *auto_walls)?;
            *doc = candidate;
            Ok(true)
        }
        TerrainOperation::Erase {
            layers, auto_walls, ..
        } => {
            ensure!(
                layers.overlays || layers.terrain || layers.height || layers.objects,
                "Select at least one erase layer"
            );
            let both = expanded_cells(doc, scene, cells.clone(), mode, offset)?;
            let mut candidate = doc.fork();
            if layers.overlays {
                remove_overlays(&mut candidate, scene, &both, *auto_walls)?;
            }
            crate::editing::erase_edit::EraseLayers {
                overlays: layers.overlays,
                terrain: layers.terrain,
                height: layers.height,
                objects: layers.objects,
            }
            .finish(&mut candidate, scene, &both, &both, *auto_walls)?;
            *doc = candidate;
            Ok(true)
        }
        TerrainOperation::Ice {
            mark_growth,
            soften_shore,
            ..
        } => {
            let _ = expanded_cells(doc, scene, cells.clone(), mode, offset)?;
            let mut source = doc.fork();
            ice_tools::plan(
                doc,
                scene,
                cells.clone(),
                ice_tools::Options {
                    mark_growth: *mark_growth,
                    soften_shore: *soften_shore,
                },
            )?
            .apply(&mut source)?;
            apply_reflected_delta(doc, scene, &source, mode, offset)?;
            Ok(true)
        }
        TerrainOperation::Ramp {
            start, end, base, ..
        } => {
            let _ = expanded_cells(doc, scene, cells.clone(), mode, offset)?;
            let mut source = doc.fork();
            cliff_authoring::ramp(doc, scene, *start, *end, *base)?.apply(&mut source)?;
            apply_reflected_delta(doc, scene, &source, mode, offset)?;
            Ok(true)
        }
        TerrainOperation::IceGrowth { enabled, .. } => {
            let both = expanded_cells(doc, scene, cells.clone(), mode, offset)?;
            let mut candidate = doc.fork();
            ra2_map_document::region::set_ice_growth(&mut candidate, &both, *enabled)?;
            *doc = candidate;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Mirrors only this operation's output delta, never earlier batch or parent edits.
fn apply_reflected_delta(
    doc: &mut MapDocument,
    scene: &MapScene,
    source: &MapDocument,
    mode: SymmetryMode,
    offset: i16,
) -> Result<()> {
    let changes: Vec<_> = source
        .pending_targets()
        .filter_map(|target| {
            let before = doc.value(target);
            let after = source.value(target);
            (before != after).then(|| (target.clone(), after))
        })
        .collect();
    let authored: BTreeSet<_> = changes.iter().map(|(target, _)| target.clone()).collect();
    let mut writes = BTreeMap::new();
    for (target, value) in &changes {
        writes.insert(target.clone(), value.clone());
    }
    for (target, value) in &changes {
        let (at, reflected_target, reflected_value) = match (target, value) {
            (Target::Terrain(at), Some(Value::Terrain(value))) => {
                let to = symmetry::mirror_cell(scene, *at, mode, offset)
                    .filter(|&to| doc.contains_cell(to))
                    .context(
                        "Terrain result cannot map completely across the explicit symmetry axis",
                    )?;
                let reflected = if to == *at {
                    *value
                } else {
                    Editor::mirror_terrain_value(scene, *value, *at, to, mode, offset)
                        .context("Directional terrain result cannot map completely across the explicit symmetry axis")?
                };
                (to, Target::Terrain(to), Some(Value::Terrain(reflected)))
            }
            (Target::Terrain(at), None) => {
                let to = symmetry::mirror_cell(scene, *at, mode, offset)
                    .filter(|&to| doc.contains_cell(to))
                    .context(
                        "Terrain result cannot map completely across the explicit symmetry axis",
                    )?;
                (to, Target::Terrain(to), None)
            }
            (Target::Overlay(at), value) => {
                let to = symmetry::mirror_cell(scene, *at, mode, offset)
                    .filter(|&to| doc.contains_cell(to))
                    .context(
                        "Overlay result cannot map completely across the explicit symmetry axis",
                    )?;
                (to, Target::Overlay(to), value.clone())
            }
            _ => bail!("Ordinary terrain symmetry produced an unsupported side effect"),
        };
        if reflected_target != *target
            && !authored.contains(&reflected_target)
            && let Some(previous) = writes.insert(reflected_target, reflected_value.clone())
        {
            ensure!(
                previous == reflected_value,
                "Reflected terrain results conflict at {},{}",
                at[0],
                at[1]
            );
        }
    }
    let mut candidate = doc.fork();
    for (target, value) in writes {
        candidate.set(target, value)?;
    }
    *doc = candidate;
    Ok(())
}

/// Returns false when the operation has no active explicit symmetry configuration.
/// Reads no GUI preference; omitted and off requests keep their legacy behavior.
pub(super) fn apply_explicit(
    doc: &mut MapDocument,
    scene: &MapScene,
    operation: &TerrainOperation,
    cells: &BTreeSet<Cell>,
) -> Result<bool> {
    let configuration = match operation {
        TerrainOperation::Bridge { symmetry, .. }
        | TerrainOperation::Plateau { symmetry, .. }
        | TerrainOperation::CliffPolyline { symmetry, .. }
        | TerrainOperation::Water { symmetry, .. }
        | TerrainOperation::WaterPolyline { symmetry, .. }
        | TerrainOperation::WaterOutline { symmetry, .. }
        | TerrainOperation::ShoreRepair { symmetry }
        | TerrainOperation::Road { symmetry, .. }
        | TerrainOperation::RoadSegment { symmetry, .. }
        | TerrainOperation::Ground { symmetry, .. }
        | TerrainOperation::GroundFill { symmetry, .. }
        | TerrainOperation::Stamp { symmetry, .. }
        | TerrainOperation::Height { symmetry, .. }
        | TerrainOperation::HeightFill { symmetry, .. }
        | TerrainOperation::CliffHeightRepair { symmetry, .. }
        | TerrainOperation::Overlay { symmetry, .. }
        | TerrainOperation::RemoveOverlays { symmetry, .. }
        | TerrainOperation::Erase { symmetry, .. }
        | TerrainOperation::Ice { symmetry, .. }
        | TerrainOperation::IceGrowth { symmetry, .. }
        | TerrainOperation::Ramp { symmetry, .. } => *symmetry,
        _ => None,
    };
    let Some(configuration) = configuration else {
        return Ok(false);
    };
    Editor::validate_symmetry_configuration(scene, configuration)?;
    let (mode, offset) = axes(configuration);
    if mode == SymmetryMode::Off {
        return Ok(false);
    }
    if apply_ordinary(doc, scene, operation, cells, mode, offset)? {
        return Ok(true);
    }
    let mirror = |at| {
        symmetry::mirror_cell(scene, at, mode, offset)
            .filter(|&at| doc.contains_cell(at))
            .context("Terrain input cannot map completely across the explicit symmetry axis")
    };
    let expand = |mut selection: BTreeSet<Cell>| -> Result<BTreeSet<Cell>> {
        let reflected = selection
            .iter()
            .map(|&at| mirror(at))
            .collect::<Result<Vec<_>>>()?;
        selection.extend(reflected);
        Ok(selection)
    };
    let mut huts = Vec::new();
    let plan = match operation {
        TerrainOperation::Bridge {
            start,
            end,
            kind,
            repair_huts,
            multilevel,
            ..
        } => {
            let kind = bridge_kind(*kind);
            if *multilevel {
                let (preview, transaction) = bridge_tools::plan_layers(
                    doc,
                    scene,
                    *start,
                    *end,
                    kind,
                    *repair_huts,
                    Some(&mirror),
                )?;
                transaction.apply(doc, &preview.plan)?;
                return Ok(true);
            }
            let plan = bridge_tools::plan_mirrored(doc, scene, *start, *end, kind, mirror)?.plan;
            if *repair_huts {
                huts = bridge_tools::repair_hut_records(doc, scene, *start, *end, kind)?;
                huts.extend(bridge_tools::repair_hut_records(
                    doc,
                    scene,
                    mirror(*start)?,
                    mirror(*end)?,
                    kind,
                )?);
                let mut anchors = BTreeSet::new();
                huts.retain(|record| record.cell().is_some_and(|at| anchors.insert(at)));
                ra2_map_scene::placement::validate(
                    doc,
                    scene,
                    &huts,
                    &BTreeSet::new(),
                    false,
                    &plan.edits,
                )?;
            }
            plan
        }
        TerrainOperation::Plateau { base, cut, .. } => {
            ensure!(
                !cut,
                "Explicit symmetric plateau cuts are unsupported; use the dedicated cut operations"
            );
            // Match GUI planning: first resolve the source's existing connected
            // high ground, then compile the union as one complete contour.
            let source = cliff_authoring::reshape(doc, scene, cells.clone(), *base, false)?;
            cliff_authoring::reshape(doc, scene, expand(source.interior)?, source.base, false)?
        }
        TerrainOperation::CliffPolyline {
            path,
            base,
            high_left,
            ..
        } => {
            ensure!(
                path.first() == path.last() && !cliff_authoring::polyline_is_pit(path, *high_left),
                "Explicit symmetric cliffs require a closed raised contour; use terrain_path drafts for open or pit contours"
            );
            let source = cliff_authoring::polyline(doc, scene, path, *base, *high_left)?;
            cliff_authoring::reshape(doc, scene, expand(source.interior)?, source.base, false)?
        }
        TerrainOperation::Water { cut, .. } => {
            shore_tools::plan(doc, scene, expand(cells.clone())?, Some(!cut))?
        }
        TerrainOperation::ShoreRepair { .. } => {
            shore_tools::plan(doc, scene, expand(cells.clone())?, None)?
        }
        TerrainOperation::WaterPolyline { path, .. } => {
            ensure!(
                (3..=256).contains(&path.len()),
                "Water polyline requires 3..256 points"
            );
            shore_tools::fit_outline(
                doc,
                scene,
                shore_tools::polyline_selection(doc, path)?,
                expand,
            )?
        }
        TerrainOperation::WaterOutline { path, .. } => {
            ensure!(
                (3..=4096).contains(&path.len()),
                "Water outline requires 3..4096 points"
            );
            shore_tools::fit_outline(
                doc,
                scene,
                shore_tools::outline_selection(doc, path)?,
                expand,
            )?
        }
        TerrainOperation::Road {
            path, style, cut, ..
        } => {
            ensure!(
                (2..=256).contains(&path.len()),
                "Road path requires 2..256 points"
            );
            let style = road_style(*style);
            if *cut {
                // Each leg uses the same joint planner as a GUI road-cut gesture.
                let mut scratch = doc.fork();
                for ends in path.windows(2) {
                    road_tools::plan_segment_with_mirror(
                        &scratch,
                        scene,
                        ends[0],
                        ends[1],
                        style,
                        true,
                        true,
                        Some(&mirror),
                    )?
                    .apply(&mut scratch)?;
                }
                let values = scratch
                    .pending_targets()
                    .map(|target| (target.clone(), scratch.value(target)))
                    .collect::<Vec<_>>();
                for (target, value) in values {
                    doc.set(target, value)?;
                }
                return Ok(true);
            }
            road_tools::plan_route_with_mirror(doc, scene, path, style, Some(&mirror))?.1
        }
        TerrainOperation::RoadSegment {
            start,
            end,
            style,
            cut,
            axis_lock,
            ..
        } => road_tools::plan_segment_with_mirror(
            doc,
            scene,
            *start,
            *end,
            road_style(*style),
            *cut,
            *axis_lock,
            Some(&mirror),
        )?,
        _ => unreachable!("only the supported typed terrain subset has explicit symmetry"),
    };
    plan.apply(doc)?;
    if !huts.is_empty() {
        doc.insert_records(huts)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
