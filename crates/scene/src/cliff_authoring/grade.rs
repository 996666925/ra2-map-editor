//! Two anchored landings, with a shared height for every vertex of the run.
//! The shoulders follow the old surface as closely as the stock TMPs allow.
use super::ramp_join::{StraightEnd, straight_end};
use super::*;
use crate::flatten_tools::RAMPS;
use ra2_map_document::document::{Target, TerrainValue, Value};
use std::collections::HashMap;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RampOptions {
    /// Width of the graded strip, before blending the shoulders.
    pub width: u16,
    pub start_level: Option<u8>,
    pub end_level: Option<u8>,
    pub steep: bool,
}

impl Default for RampOptions {
    fn default() -> Self {
        Self {
            width: 3,
            start_level: None,
            end_level: None,
            steep: false,
        }
    }
}

const CORNERS: [(i32, i32); 4] = [(0, 0), (1, 0), (1, 1), (0, 1)];

fn corners(at: Cell) -> [Cell; 4] {
    CORNERS.map(|(dx, dy)| [at[0] + dx as u16, at[1] + dy as u16])
}

fn ground(scene: &MapScene, v: TerrainValue) -> Option<[u8; 4]> {
    let ids = scene.palette.tile_ids?;
    let t = tile(scene, v.tile).or_else(|| {
        matches!(v.tile, -1 | 65535)
            .then(|| u16::try_from(ids.clear).ok())
            .flatten()
    })?;
    let id = i32::from(t);
    if !(id == ids.clear
        || scene.palette.morphable.contains(&t)
        || ids.ramp_base >= 0 && (ids.ramp_base..ids.ramp_base + 20).contains(&id)
        || ids.ramp_smooth >= 0 && (ids.ramp_smooth..ids.ramp_smooth + 12).contains(&id))
    {
        return None;
    }
    let template = scene.palette.templates.get(&(t, 0))?;
    if template.width != 1 || template.height != 1 || v.sub != 0 {
        return None;
    }
    let sub = template.cells.first()?.as_ref()?;
    let heights = RAMPS
        .get(usize::from(sub.slope))?
        .map(|h| v.level.saturating_add(h));
    (sub.height == 0 && heights.iter().all(|&h| h <= cliff_tools::MAX_CLIFF_LEVEL))
        .then_some(heights)
}

struct Run {
    low: Cell,
    high: Cell,
    base: u8,
    rise: i32,
    axis: usize,
    steep: bool,
    strip: BTreeSet<Cell>,
}

impl Run {
    fn new(
        doc: &MapDocument,
        scene: &MapScene,
        start: Cell,
        end: Cell,
        options: RampOptions,
    ) -> Result<Self> {
        ensure!(
            (1..=50).contains(&options.width),
            tr!(landscape.ramp_anchor_width)
        );
        ensure!(start != end, tr!(landscape.ramp_grade_start));
        let sample = |at, level: Option<u8>| -> Result<u8> {
            doc.check_cell(at)?;
            let old = value(doc, scene, at);
            ensure!(
                ground(scene, old).is_some(),
                tr!(landscape.ramp_anchor_ground)
            );
            let height = level.unwrap_or(old.level);
            ensure!(
                height <= cliff_tools::MAX_CLIFF_LEVEL,
                tr!(landscape.ramp_height_exceeds_engine_positive)
            );
            Ok(height)
        };
        let a = sample(start, options.start_level)?;
        let b = sample(end, options.end_level)?;
        ensure!(a != b, tr!(landscape.ramp_equal_levels));
        // Canonicalize direction so reversed drags also give identical rounding
        // and the same centre line for even widths.
        let (low, high) = if a < b { (start, end) } else { (end, start) };
        let steps = [0, 1].map(|i| i32::from(low[i].abs_diff(high[i])).saturating_sub(1).max(0));
        let axis = usize::from(low[1].abs_diff(high[1]) > low[0].abs_diff(high[0]));
        let rise = i32::from(a.abs_diff(b));
        let limit = if options.steep {
            steps[0] + steps[1]
        } else {
            steps[axis]
        };
        ensure!(rise <= limit, tr!(landscape.ramp_anchor_span));
        let mut strip = BTreeSet::new();
        for at in cell_line(low, high) {
            for lane in 0..i32::from(options.width) {
                let mut delta = [0, 0];
                delta[1 - axis] = lane - i32::from(options.width / 2);
                let p = offset(at, delta[0], delta[1])
                    .filter(|&p| doc.contains_cell(p))
                    .with_context(|| tr!(landscape.ramp_out_bounds))?;
                strip.insert(p);
            }
        }
        Ok(Self {
            low,
            high,
            base: a.min(b),
            rise,
            axis,
            steep: options.steep,
            strip,
        })
    }

    fn height(&self, vertex: Cell) -> u8 {
        // The inner edge of each landing is the start/end of the incline.
        // Use a projection along the stroke where possible. Near the maximum
        // grade, run along the long axis (or both axes for steep diagonals).
        let delta = [0, 1].map(|i| i32::from(self.high[i]) - i32::from(self.low[i]));
        let span = delta.map(|d| (d.abs() - 1).max(0));
        let along = [0, 1].map(|i| {
            let d = (i32::from(vertex[i]) - i32::from(self.low[i])) * delta[i].signum();
            d - i32::from(delta[i] > 0)
        });
        let projection = |weights: [i32; 2]| {
            let dot = |a: [i32; 2]| a[0] * weights[0] + a[1] * weights[1];
            (dot(along), dot(span))
        };
        let weights = delta.map(i32::abs);
        let projected = projection(weights);
        let step = if self.steep {
            weights[self.axis]
        } else {
            weights[0] + weights[1]
        };
        let (pos, length) = if self.rise * step <= projected.1 {
            projected
        } else if self.steep && self.rise > span[self.axis] {
            projection(span.map(|d| i32::from(d > 0)))
        } else {
            (along[self.axis], span[self.axis])
        };
        self.base + ((self.rise * pos.clamp(0, length) + length / 2) / length) as u8
    }
}

fn blocked(at: Cell) -> String {
    tr!(landscape.ramp_grade_blocked, x = at[0], y = at[1])
}

mod opening;
use opening::opening;

/// Constrain the four corners of each cell, propagating only as far as
/// necessary to meet the original surface. Fixed TMPs cannot be reshaped.
fn blend(
    doc: &MapDocument,
    scene: &MapScene,
    run: &Run,
    plan: &mut PlateauPlan,
) -> Result<Option<StraightEnd>> {
    let ids = scene
        .palette
        .tile_ids
        .with_context(|| tr!(landscape.missing_terrain_configuration))?;
    ensure!(
        ids.clear >= 0 && ids.ramp_base >= 0,
        tr!(landscape.theater_no_usable_slope_templates)
    );
    let mut occupied = BTreeSet::new();
    for (_, record) in doc
        .record_iter()
        .filter(|(_, r)| !matches!(r.section.as_str(), "Waypoints" | "Smudge"))
    {
        occupied.extend(crate::placement::footprint(scene, record)?);
    }
    let mut bounds = HashMap::new();
    let mut pending = VecDeque::new();
    let mut affected = BTreeSet::new();
    for &at in &run.strip {
        ensure!(
            !occupied.contains(&at) && doc.overlay(at).0 == NO_OVERLAY_ID,
            "{}",
            blocked(at)
        );
        for v in corners(at) {
            let level = run.height(v);
            if bounds.insert(v, [level, level]).is_none() {
                pending.push_back(v);
            }
        }
    }
    let after = |at| {
        plan.edits
            .get(&at)
            .copied()
            .unwrap_or_else(|| value(doc, scene, at))
    };
    let mut surface = HashMap::new();
    while let Some(v) = pending.pop_front() {
        let [lo, hi] = bounds[&v];
        let mut changed = false;
        let mut barrier = None;
        for (i, (dx, dy)) in CORNERS.into_iter().enumerate() {
            let Some(at) = offset(v, -dx, -dy).filter(|&at| doc.contains_cell(at)) else {
                continue;
            };
            let Some(old) = *surface
                .entry(at)
                .or_insert_with(|| ground(scene, after(at)))
            else {
                barrier = Some(at);
                continue;
            };
            if (lo..=hi).contains(&old[i]) {
                continue;
            }
            changed = true;
            affected.insert(at);
            for (j, next) in corners(at).into_iter().enumerate() {
                if i == j || run.steep && i.abs_diff(j) == 2 {
                    continue;
                }
                let span = bounds
                    .entry(next)
                    .or_insert([0, cliff_tools::MAX_CLIFF_LEVEL]);
                let limited = [span[0].max(lo.saturating_sub(1)), span[1].min(hi + 1)];
                ensure!(limited[0] <= limited[1], tr!(landscape.ramp_anchor_span));
                if *span != limited {
                    *span = limited;
                    pending.push_back(next);
                }
            }
        }
        if changed && let Some(at) = barrier {
            if plan.edits.is_empty()
                && let Some(end) = straight_end(doc, scene, at)
            {
                return Ok(Some(end));
            }
            anyhow::bail!(blocked(at));
        }
    }

    let mut edits = BTreeMap::new();
    for at in affected {
        let old = after(at);
        let original = surface[&at].unwrap();
        let vertices = corners(at);
        let levels: [u8; 4] = std::array::from_fn(|i| {
            let [lo, hi] = bounds
                .get(&vertices[i])
                .copied()
                .unwrap_or([0, cliff_tools::MAX_CLIFF_LEVEL]);
            original[i].clamp(lo, hi)
        });
        let level = *levels.iter().min().unwrap();
        let relative = levels.map(|h| h - level);
        let slope = RAMPS
            .iter()
            .position(|&pattern| pattern == relative)
            .with_context(|| tr!(landscape.ramp_anchor_span))?;
        ensure!(
            !occupied.contains(&at) && doc.overlay(at).0 == NO_OVERLAY_ID,
            "{}",
            blocked(at)
        );
        let next = if slope == 0 && original == [old.level; 4] {
            TerrainValue { level, ..old }
        } else {
            let id = if slope == 0 {
                ids.clear
            } else {
                ids.ramp_base + slope as i32 - 1
            };
            let id = u16::try_from(id).with_context(|| tr!(landscape.slope_id_overflow))?;
            let patch = stamp(doc, scene, id, at, level)?;
            *patch
                .get(&at)
                .filter(|&&v| patch.len() == 1 && ground(scene, v) == Some(levels))
                .with_context(|| tr!(landscape.slope_assets_missing_map_left_intact))?
        };
        edits.insert(at, next);
    }
    // A shaped body can contain flat stretches. Do not leave any obsolete
    // single-cell slope stamps in the preview metadata.
    plan.cliffs.retain(|s| {
        !edits.contains_key(&s.origin) || scene.palette.templates[&(s.tile, 0)].cells.len() > 1
    });
    plan.edits.extend(edits);
    Ok(None)
}

/// Grade an arbitrary strip of ground or open a single four-level land cliff.
/// Endpoints are flat cells. Explicit heights can also create a ramp on flat land.
pub fn graded_ramp(
    doc: &MapDocument,
    scene: &MapScene,
    start: Cell,
    end: Cell,
    options: RampOptions,
) -> Result<PlateauPlan> {
    let run = Run::new(doc, scene, start, end, options)?;
    let mut plan = opening(doc, scene, &run, None)?;
    // A longer stroke can fit inside the old opening while its shoulders
    // need more room. Refit once against the original, unmodified document.
    if let Some(end) = blend(doc, scene, &run, &mut plan)? {
        plan = opening(doc, scene, &run, Some(end))?;
        ensure!(
            blend(doc, scene, &run, &mut plan)?.is_none(),
            tr!(landscape.ramp_crossing)
        );
    }
    plan.interior = run.strip;
    Ok(plan)
}
