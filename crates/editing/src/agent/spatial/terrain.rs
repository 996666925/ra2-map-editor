//! One terrain dispatcher for plain and explicitly symmetric edits.
use super::mirrored::TerrainScope;
use super::*;
use crate::editing::{erase_edit, height_edit, tunnel_edit};
use TerrainOperation as Op;
use ra2_map_scene::{coastal_cliffs, flatten_tools, height_tools, ice_tools, terrain_catalog};

pub(super) fn apply_operation(
    doc: &mut MapDocument,
    scene: &MapScene,
    op: &TerrainOperation,
    cells: &BTreeSet<Cell>,
    protection: ProtectionPolicy,
    path: Option<&crate::editing::PreparedTerrainPath>,
) -> Result<Json> {
    let scope = |symmetry| TerrainScope::new(scene, cells, symmetry);
    match *op {
        Op::PathDraft { .. } => {
            let prepared = path.context("Terrain path requires an exact captured GUI draft")?;
            return Ok(json!({"operation":op,"result":prepared.apply(doc)?}));
        }
        Op::Resources {
            resource,
            quantity,
            seed,
            distribution,
            ref avoid,
            replace,
        } => {
            let plan = resource_scatter::prepare(
                doc,
                scene,
                cells,
                resource,
                quantity,
                seed,
                distribution,
                avoid,
                replace,
                protection,
            )?;
            let result = plan.apply(doc)?;
            return Ok(json!({"operation":op,"result":result}));
        }
        Op::Tunnel {
            source_draft_id: _,
            ref path,
            ref replace_key,
            exit_facing,
            auto_art,
            art_family,
        } => {
            let output = tunnel_edit::author(
                doc,
                scene,
                path.clone(),
                replace_key.as_deref(),
                exit_facing,
                auto_art,
                art_family,
            )?;
            return Ok(json!({"operation":op,"result":output}));
        }
        Op::TunnelFacing {
            ref key,
            exit_facing,
            auto_art,
            art_family,
        } => tunnel_edit::facing(doc, scene, key, exit_facing, auto_art, art_family)?,
        Op::TunnelDelete {
            ref key,
            reciprocal,
        } => tunnel_edit::delete(doc, scene, key, reciprocal)?,
        Op::Ground {
            material,
            ref material_ref,
            auto_lat,
            symmetry,
        } => scope(symmetry)?.ground(doc, None, material, material_ref.as_deref(), auto_lat)?,
        Op::GroundFill {
            seed,
            material,
            ref material_ref,
            auto_lat,
            symmetry,
        } => {
            scope(symmetry)?.ground(doc, Some(seed), material, material_ref.as_deref(), auto_lat)?
        }
        Op::Stamp {
            tile_id,
            ref template_ref,
            variant,
            subtile,
            cell,
            whole_template,
            base_level,
            auto_lat,
            symmetry,
        } => {
            let scope = scope(symmetry)?;
            let brush = terrain_catalog::stamp_brush(
                scene,
                tile_id,
                variant,
                subtile,
                template_ref.as_deref(),
            )?;
            scope.stamp(doc, brush, cell, whole_template, base_level, auto_lat)?;
        }
        Op::Height {
            mode,
            change,
            smooth,
            auto_lat,
            origin,
            connected,
            steep,
            vertices,
            force,
            symmetry,
        } => {
            let settings = height_edit::Settings {
                mode: match mode {
                    HeightMode::Set => terrain_tools::TerrainMode::Flatten,
                    HeightMode::Raise => terrain_tools::TerrainMode::Raise,
                    HeightMode::Lower => terrain_tools::TerrainMode::Lower,
                },
                change: match change {
                    HeightChange::Step { steps } => terrain_tools::HeightChange::Step(steps),
                    HeightChange::To { level } => terrain_tools::HeightChange::To(level),
                },
                smooth,
                lat: auto_lat,
                origin,
                connected,
                steep,
                vertices,
                force,
            };
            scope(symmetry)?.height(doc, settings)?;
        }
        Op::HeightFill {
            seed,
            level,
            symmetry,
        } => {
            let scope = scope(symmetry)?;
            ensure!(
                cells.contains(&seed),
                "Height fill seed must be inside the frozen scope"
            );
            scope.apply_delta(doc, |doc| {
                height_tools::fill(doc, scene, seed, level)?.apply(doc)
            })?;
        }
        Op::CliffHeightRepair { base, symmetry } => {
            scope(symmetry)?.apply_delta(doc, |doc| {
                height_tools::repair(doc, scene, cells, base)?.apply(doc)
            })?;
        }
        Op::Plateau {
            base,
            cut,
            symmetry,
        } => {
            let scope = scope(symmetry)?;
            ensure!(
                !scope.active() || !cut,
                "Explicit symmetric plateau cuts are unsupported; use the dedicated cut operations"
            );
            let source = cliff_authoring::reshape(doc, scene, cells.clone(), base, cut)?;
            scope.contour(doc, source)?;
        }
        Op::PlateauCutRectangle { start, end, base } => {
            let resolved = cut_rectangle(doc, scene, start, end, base)?;
            return Ok(json!({"operation":op,"status":"prepared","resolved":resolved}));
        }
        Op::CliffCutLine {
            start,
            end,
            side,
            target,
        } => {
            let resolved = cut_line(doc, scene, start, end, side, target)?;
            return Ok(json!({"operation":op,"status":"prepared","resolved":resolved}));
        }
        Op::CliffPolyline {
            ref path,
            base,
            high_left,
            symmetry,
        } => {
            let scope = scope(symmetry)?;
            ensure!(
                !scope.active()
                    || (path.first() == path.last()
                        && !cliff_authoring::polyline_is_pit(path, high_left)),
                "Explicit symmetric cliffs require a closed raised contour; use terrain_path drafts for open or pit contours"
            );
            let source = cliff_authoring::polyline(doc, scene, path, base, high_left)?;
            scope.contour(doc, source)?;
        }
        Op::CliffRepair => {
            cliff_authoring::repair(doc, scene, cells)?.apply(doc)?;
        }
        Op::Ramp {
            start,
            end,
            base,
            symmetry,
        } => {
            scope(symmetry)?.apply_delta(doc, |doc| {
                cliff_authoring::ramp(doc, scene, start, end, base)?.apply(doc)
            })?;
        }
        Op::GradedRamp {
            start,
            end,
            width,
            start_level,
            end_level,
            steep,
            symmetry,
        } => {
            let options = cliff_authoring::RampOptions {
                width,
                start_level,
                end_level,
                steep,
            };
            let plan = scope(symmetry)?.with_mirror(doc, |mirror| {
                Editor::fit_ramp([start, end], mirror, |start, end| {
                    cliff_authoring::graded_ramp(doc, scene, start, end, options)
                })
            })?;
            plan.apply(doc)?;
        }
        Op::Bridge {
            start,
            end,
            kind,
            repair_huts,
            symmetry,
        } => scope(symmetry)?.bridge(doc, [start, end], bridge_kind(kind), repair_huts)?,
        Op::BridgeErase { cell } => {
            bridge_tools::erase_head(doc, scene, cell)?
                .context("No bridge head at this cell")?
                .apply(doc)?;
        }
        Op::Road {
            ref path,
            style,
            cut,
            symmetry,
        } => scope(symmetry)?.road(doc, path, road_style(style), cut)?,
        Op::RoadSegment {
            start,
            end,
            style,
            cut,
            axis_lock,
            symmetry,
        } => scope(symmetry)?.road_segment(doc, start, end, road_style(style), cut, axis_lock)?,
        Op::Water { cut, symmetry } => scope(symmetry)?.water(doc, Some(!cut))?,
        Op::ShoreRepair { symmetry } => scope(symmetry)?.water(doc, None)?,
        Op::WaterPolyline { ref path, symmetry } => {
            let scope = scope(symmetry)?;
            ensure!(
                (3..=256).contains(&path.len()),
                "Water polyline requires 3..256 points"
            );
            let selection = shore_tools::polyline_selection(doc, path)?;
            scope.water_path(doc, selection)?;
        }
        Op::WaterOutline { ref path, symmetry } => {
            let scope = scope(symmetry)?;
            ensure!(
                (3..=4096).contains(&path.len()),
                "Water outline requires 3..4096 points"
            );
            let selection = shore_tools::outline_selection(doc, path)?;
            scope.water_path(doc, selection)?;
        }
        Op::CoastalCliff => {
            coastal_cliffs::plan(doc, scene, cells.clone())?.apply(doc)?;
        }
        Op::Ice {
            mark_growth,
            soften_shore,
            symmetry,
        } => {
            let options = ice_tools::Options {
                mark_growth,
                soften_shore,
            };
            scope(symmetry)?.apply_delta(doc, |doc| {
                ice_tools::plan(doc, scene, cells.clone(), options)?.apply(doc)
            })?;
        }
        Op::IceGrowth { enabled, symmetry } => {
            scope(symmetry)?.apply_selection(doc, |doc, selection| {
                ra2_map_document::region::set_ice_growth(doc, selection, enabled)
            })?;
        }
        Op::Overlay {
            ref type_id,
            frame,
            auto_walls,
            symmetry,
        } => scope(symmetry)?.overlay(doc, type_id, frame, auto_walls)?,
        Op::RemoveOverlays {
            auto_walls,
            symmetry,
        } => {
            scope(symmetry)?.apply_selection(doc, |doc, selection| {
                remove_overlays(doc, scene, selection, auto_walls)
            })?;
        }
        Op::Erase {
            layers,
            auto_walls,
            symmetry,
        } => scope(symmetry)?.erase(doc, layers, auto_walls)?,
    }
    Ok(json!({"operation":op,"status":"prepared"}))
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

fn remove_overlays(
    doc: &mut MapDocument,
    scene: &MapScene,
    cells: &BTreeSet<Cell>,
    walls: bool,
) -> Result<()> {
    let mut touched = cells.clone();
    for &cell in cells {
        if let Some(plan) = bridge_tools::erase_head(doc, scene, cell)? {
            touched.extend(plan.apply(doc)?);
        }
        doc.set(
            Target::Overlay(cell),
            Some(Value::Overlay(NO_OVERLAY_ID, 0)),
        )?;
    }
    if walls {
        terrain_tools::connect_walls(doc, scene, &touched)?;
    }
    Ok(())
}

fn cut_rectangle(
    doc: &mut MapDocument,
    scene: &MapScene,
    start: Cell,
    end: Cell,
    base: Option<u8>,
) -> Result<Json> {
    doc.check_cell(start)?;
    doc.check_cell(end)?;
    ensure!(
        base.is_none_or(|level| level <= 123),
        "Cut base must be 0..123"
    );
    let selection = ra2_map_scene::cliff_tools::rectangle(start, end)
        .into_iter()
        .filter(|&at| doc.contains_cell(at))
        .collect();
    let plan = cliff_authoring::rectangle_cut(doc, scene, start, selection, base)?;
    plan.apply(doc)?;
    Ok(json!({"base":plan.base}))
}

fn cut_line(
    doc: &mut MapDocument,
    scene: &MapScene,
    start: Cell,
    end: Cell,
    side: CliffCutSide,
    target: Option<u8>,
) -> Result<Json> {
    ensure!(
        target.is_none_or(|level| level <= 127),
        "Cut target must be 0..127"
    );
    let wall = cliff_authoring::CliffCut::first_wall(doc, scene, start, end)?;
    let selected = cliff_authoring::CliffCut::select(doc, scene, wall)?;
    let side = match side {
        CliffCutSide::Left => cliff_authoring::CutSide::Left,
        CliffCutSide::Right => cliff_authoring::CutSide::Right,
    };
    let base = selected.base();
    let target = target.map(|level| level.clamp(base, base + 3));
    selected
        .plan_line(doc, scene, [start, end], side, target)?
        .apply(doc)?;
    Ok(json!({"wall":wall,"base":base,"target":target.unwrap_or(base)}))
}

impl TerrainScope<'_> {
    fn ground(
        &self,
        doc: &mut MapDocument,
        seed: Option<Cell>,
        material: Option<i32>,
        material_ref: Option<&str>,
        auto_lat: bool,
    ) -> Result<()> {
        ensure!(
            seed.is_none_or(|at| self.cells.contains(&at)),
            "Ground fill seed must be inside the frozen scope"
        );
        let brush = terrain_catalog::ground_brush(self.scene, material, material_ref)?;
        self.apply_delta(doc, |doc| {
            let selected = match seed {
                Some(seed) => fill_tools::connected(doc, self.scene, seed)?,
                None => self.cells.clone(),
            };
            fill_tools::plan(doc, self.scene, brush, selected, auto_lat)?.apply(doc)
        })
    }

    fn height(&self, doc: &mut MapDocument, settings: height_edit::Settings) -> Result<()> {
        let (scene, cells) = (self.scene, self.cells);
        ensure!(
            settings.origin.is_none_or(|at| cells.contains(&at)),
            "Height origin must be inside the frozen scope"
        );
        self.apply_delta(doc, |doc| {
            if settings.mode == terrain_tools::TerrainMode::Flatten {
                let terrain_tools::HeightChange::To(level) = settings.change else {
                    bail!("Set height requires change.op=to");
                };
                let plan = flatten_tools::plan_with_options(
                    doc,
                    scene,
                    cells,
                    level,
                    settings.smooth,
                    flatten_tools::Options {
                        steep: settings.steep,
                        vertices: settings.vertices,
                        force: settings.force,
                        paved_roads: true,
                    },
                )?;
                let touched = plan.apply(doc)?;
                if settings.lat && !touched.is_empty() {
                    terrain_tools::recalculate(doc, scene, &touched.into_iter().collect())?;
                }
            } else {
                height_edit::HeightEdit::default()
                    .plan(doc, scene, cells, settings)
                    .map_err(anyhow::Error::msg)?
                    .apply(doc)?;
            }
            Ok(())
        })
    }

    fn contour(&self, doc: &mut MapDocument, source: PlateauPlan) -> Result<()> {
        // As in the GUI, resolve existing connected high ground before fitting the union.
        let plan = if self.active() {
            let interior = self.expand(doc, source.interior)?;
            cliff_authoring::reshape(doc, self.scene, interior, source.base, false)?
        } else {
            source
        };
        plan.apply(doc)?;
        Ok(())
    }

    fn bridge(
        &self,
        doc: &mut MapDocument,
        [start, end]: [Cell; 2],
        kind: bridge_tools::BridgeKind,
        repair_huts: bool,
    ) -> Result<()> {
        let scene = self.scene;
        let (plan, huts) = self.with_mirror(doc, |mirror| {
            let plan = if let Some(mirror) = mirror {
                bridge_tools::plan_mirrored(doc, scene, start, end, kind, mirror)?.plan
            } else {
                bridge_tools::plan(doc, scene, start, end, kind)?
            };
            if !repair_huts {
                return Ok((plan, Vec::new()));
            }
            let mut huts = bridge_tools::repair_hut_records(doc, scene, start, end, kind)?;
            if let Some(mirror) = mirror {
                huts.extend(bridge_tools::repair_hut_records(
                    doc,
                    scene,
                    mirror(start)?,
                    mirror(end)?,
                    kind,
                )?);
                let mut anchors = BTreeSet::new();
                huts.retain(|record| record.cell().is_some_and(|at| anchors.insert(at)));
                placement::validate(doc, scene, &huts, &BTreeSet::new(), false, &plan.edits)?;
            }
            Ok((plan, huts))
        })?;
        plan.apply(doc)?;
        if !huts.is_empty() {
            doc.insert_records(huts)?;
        }
        Ok(())
    }

    fn road(
        &self,
        doc: &mut MapDocument,
        path: &[Cell],
        style: road_tools::RoadStyle,
        cut: bool,
    ) -> Result<()> {
        ensure!(
            (2..=256).contains(&path.len()),
            "Road path requires 2..256 points"
        );
        if !cut {
            let (_, plan) = self.with_mirror(doc, |mirror| {
                road_tools::plan_route_with_mirror(doc, self.scene, path, style, mirror)
            })?;
            plan.apply(doc)?;
            return Ok(());
        }
        // Each leg sees prior removals, but a failed leg must leave the route intact.
        doc.atomic(|doc| {
            for ends in path.windows(2) {
                self.road_segment(doc, ends[0], ends[1], style, true, true)?;
            }
            Ok(())
        })
    }

    fn road_segment(
        &self,
        doc: &mut MapDocument,
        start: Cell,
        end: Cell,
        style: road_tools::RoadStyle,
        cut: bool,
        axis_lock: bool,
    ) -> Result<()> {
        let plan = self.with_mirror(doc, |mirror| {
            road_tools::plan_segment_with_mirror(
                doc, self.scene, start, end, style, cut, axis_lock, mirror,
            )
        })?;
        plan.apply(doc)?;
        Ok(())
    }

    fn water(&self, doc: &mut MapDocument, water: Option<bool>) -> Result<()> {
        let selection = self.expand(doc, self.cells.clone())?;
        shore_tools::plan(doc, self.scene, selection, water)?.apply(doc)?;
        Ok(())
    }

    fn water_path(&self, doc: &mut MapDocument, selection: BTreeSet<Cell>) -> Result<()> {
        shore_tools::fit_outline(doc, self.scene, selection, |cells| self.expand(doc, cells))?
            .apply(doc)?;
        Ok(())
    }

    fn overlay(
        &self,
        doc: &mut MapDocument,
        type_id: &str,
        frame: u8,
        auto_walls: bool,
    ) -> Result<()> {
        let id = self
            .scene
            .catalog
            .overlays
            .iter()
            .position(|id| id == type_id)
            .and_then(|id| u16::try_from(id).ok())
            .filter(|id| *id < NO_OVERLAY_ID)
            .context("Unknown overlay type; query overlay_types")?;
        self.apply_selection(doc, |doc, selection| {
            for &cell in selection {
                doc.set(Target::Overlay(cell), Some(Value::Overlay(id, frame)))?;
            }
            if auto_walls {
                terrain_tools::connect_walls(doc, self.scene, selection)?;
            }
            Ok(())
        })
    }

    fn erase(&self, doc: &mut MapDocument, layers: EraseLayers, auto_walls: bool) -> Result<()> {
        let layers = erase_edit::EraseLayers {
            overlays: layers.overlays,
            terrain: layers.terrain,
            height: layers.height,
            objects: layers.objects,
        };
        ensure!(layers.any(), "Select at least one erase layer");
        self.apply_selection(doc, |doc, selection| {
            if layers.overlays {
                remove_overlays(doc, self.scene, selection, auto_walls)?;
            }
            layers.finish(doc, self.scene, selection, selection, auto_walls)?;
            Ok(())
        })
    }
}
