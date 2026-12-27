//! Existing cliff topology is read from complete disk templates, not UI state.
use crate::{
    cliff_tools::{self, PlateauPlan},
    map::MapScene,
    terrain_tools::value,
};
use anyhow::{Context, Result, ensure};
use ra2_map_document::document::{Cell, MapDocument, TerrainValue, cell_line};
use ra2_map_i18n::tr;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use vera20k_core::map::cell_index::MAX_CELL_SIDE;

mod cut;
pub use cut::{CliffCut, CutSide};

mod grade;
pub use grade::{RampOptions, graded_ramp};

mod repair;
pub use repair::plan as repair;

fn tile(scene: &MapScene, raw: i32) -> Option<u16> {
    scene.palette.raw_ids.get(&raw).copied()
}
fn offset(at: Cell, dx: i32, dy: i32) -> Option<Cell> {
    let x = i32::from(at[0]) + dx;
    let y = i32::from(at[1]) + dy;
    ((0..i32::from(MAX_CELL_SIDE)).contains(&x) && (0..i32::from(MAX_CELL_SIDE)).contains(&y))
        .then_some([x as u16, y as u16])
}

pub(crate) fn clear(scene: &MapScene, old: TerrainValue, level: u8) -> Result<TerrainValue> {
    let id = scene
        .palette
        .tile_ids
        .with_context(|| tr!(landscape.missing_terrain_configuration))?
        .clear;
    let raw = scene
        .catalog
        .raw_tiles
        .get(&(id as u16))
        .with_context(|| tr!(landscape.missing_flat_ground_template))?;
    Ok(TerrainValue {
        tile: *raw,
        sub: 0,
        level,
        ..old
    })
}

fn cliff(scene: &MapScene, v: TerrainValue, at: Cell) -> Option<(u16, Cell, u8)> {
    let id = tile(scene, v.tile)?;
    crate::coastal_cliffs::piece(scene, id)?;
    let t = scene.palette.templates.get(&(id, 0))?;
    let s = t.cells.get(usize::from(v.sub))?.as_ref()?;
    let origin = offset(
        at,
        -(i32::from(v.sub) % i32::from(t.width)),
        -(i32::from(v.sub) / i32::from(t.width)),
    )?;
    Some((id, origin, v.level.checked_sub(s.height)?))
}

// Adjacent cells and seed footprints overlap. Mark cells when enqueued so
// each is read at most once, and preserve the order of first discovery.
struct CellQueue {
    side: usize,
    queued: Vec<u64>,
    cells: VecDeque<Cell>,
}

impl CellQueue {
    fn new(doc: &MapDocument) -> Self {
        let side = usize::from(doc.base.header.cell_grid().side());
        Self {
            side,
            queued: vec![0; (side * side).div_ceil(64)],
            cells: VecDeque::new(),
        }
    }

    fn push(&mut self, at: Cell) {
        let [x, y] = at.map(usize::from);
        if x >= self.side || y >= self.side {
            return;
        }
        let index = y * self.side + x;
        let mask = 1 << (index % 64);
        let word = &mut self.queued[index / 64];
        if *word & mask == 0 {
            *word |= mask;
            self.cells.push_back(at);
        }
    }

    fn pop(&mut self) -> Option<Cell> {
        self.cells.pop_front()
    }
}

pub(super) struct ExistingCliffs {
    pub core: BTreeSet<Cell>,
    pub walls: BTreeSet<Cell>,
    pub foreign: BTreeMap<Cell, (u16, u8)>,
}

/// Follow only the touched elevation component; unrelated plateaus are untouched.
fn existing(
    doc: &MapDocument,
    scene: &MapScene,
    seeds: &BTreeSet<Cell>,
    base: u8,
    padding: i32,
) -> Result<ExistingCliffs> {
    let mut queue = CellQueue::new(doc);
    let limit = queue.side as i32 - 1;
    // Seeds are sorted by (x, y). Within each column, expand only the
    // part of the y interval that the previous seed did not already cover.
    let mut previous_x = None;
    let mut next_y = 0;
    for &[x, y] in seeds {
        let [x, y] = [x, y].map(i32::from);
        if previous_x != Some(x) {
            previous_x = Some(x);
            next_y = 0;
        }
        let last_y = (y + padding).min(limit);
        for cy in (y - padding).max(next_y)..=last_y {
            for cx in (x - padding).max(0)..=(x + padding).min(limit) {
                queue.push([cx as u16, cy as u16]);
            }
        }
        next_y = last_y + 1;
    }
    let mut core = BTreeSet::new();
    let mut old = BTreeSet::new();
    let mut stamps = BTreeSet::new();
    let mut foreign: BTreeMap<Cell, (u16, u8)> = BTreeMap::new();
    while let Some(at) = queue.pop() {
        if !doc.contains_cell(at) {
            continue;
        }
        let v = value(doc, scene, at);
        match cliff(scene, v, at) {
            Some((id, origin, cliff_base)) if cliff_base == base => {
                stamps.insert((id, origin));
                old.insert(at);
            }
            // A neighboring tier can have cliff subtiles at this plateau's
            // high-ground level. They are a boundary, not part of its core.
            Some((id, origin, cliff_base)) => {
                foreign.insert(origin, (id, cliff_base));
                continue;
            }
            None if v.level == base + 4 => {
                core.insert(at);
            }
            None => continue,
        }
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(p) = offset(at, dx, dy) {
                    queue.push(p);
                }
            }
        }
    }
    // The selector's high neighbours recover the logical boundary. A raised
    // TMP pixel at the stamp origin is a cliff lip, not another interior cell.
    for (id, origin) in stamps {
        collect_existing_cliff(doc, scene, id, origin, base, &mut old)?;
        core.extend(
            cliff_rim(scene, id, origin, base)
                .filter(|&at| doc.contains_cell(at) && value(doc, scene, at).level == base + 4),
        );
    }
    for (&origin, &(id, stamp_base)) in &foreign {
        collect_existing_cliff(doc, scene, id, origin, stamp_base, &mut BTreeSet::new())?;
    }
    Ok(ExistingCliffs {
        core,
        walls: old,
        foreign,
    })
}

/// Recover the logical high-side cells of an existing standard cliff stamp.
fn collect_existing_cliff(
    doc: &MapDocument,
    scene: &MapScene,
    id: u16,
    origin: Cell,
    base: u8,
    old: &mut BTreeSet<Cell>,
) -> Result<()> {
    let t = &scene.palette.templates[&(id, 0)];
    let raw = scene.catalog.raw_tiles[&id];
    let width = usize::from(t.width);
    for (sub, s) in t.cells.iter().enumerate() {
        let Some(s) = s else { continue };
        let Some(at) = offset(origin, (sub % width) as i32, (sub / width) as i32)
            .filter(|&at| doc.contains_cell(at))
        else {
            continue;
        };
        let v = value(doc, scene, at);
        ensure!(
            v.tile == raw && usize::from(v.sub) == sub && v.level == base + s.height,
            tr!(
                landscape.cliff_template_x_y_incomplete_repair,
                x = at[0],
                y = at[1]
            )
        );
        old.insert(at);
    }
    Ok(())
}

fn cliff_rim(scene: &MapScene, id: u16, origin: Cell, base: u8) -> impl Iterator<Item = Cell> {
    let piece = crate::coastal_cliffs::piece(scene, id)
        .expect("recognized cliff stamp")
        .0
        + 1;
    let dirs: &[(i32, i32)] = match piece {
        1 | 3..=4 | 35..=38 => &[(1, 0)],
        2 => &[(1, -1)],
        5..=8 => &[(0, -1)],
        9..=11 | 34 => &[(0, -1), (-1, 0)],
        12..=14 => &[(-1, -1)],
        15..=18 => &[(-1, 0)],
        19..=21 | 23..=26 => &[(0, 1)],
        22 => &[(-1, 1)],
        27..=30 => &[(1, 1)],
        31..=33 => &[(1, 0), (0, 1)],
        39 => &[(1, 0), (0, -1)],
        40 => &[(-1, 0), (0, 1)],
        _ => &[],
    };
    let stamp = cliff_tools::CliffStamp {
        tile: id,
        origin,
        base,
    };
    let second = crate::cliff_variants::narrow_halves(scene, &stamp).map(|halves| halves[1].origin);
    std::iter::once(origin)
        .chain(second)
        .flat_map(move |anchor| {
            dirs.iter()
                .filter_map(move |&(dx, dy)| offset(anchor, dx, dy))
        })
}

pub fn infer_base(doc: &MapDocument, scene: &MapScene, at: Cell) -> u8 {
    if let Some(base) = ramp_join::infer_base(doc, scene, at) {
        return base;
    }
    let start = value(doc, scene, at);
    if let Some((_, _, base)) = cliff(scene, start, at) {
        return base;
    }
    let level = start.level;
    let mut queue = CellQueue::new(doc);
    queue.push(at);
    while let Some(p) = queue.pop() {
        if !doc.contains_cell(p) {
            continue;
        }
        let v = if p == at { start } else { value(doc, scene, p) };
        if v.level != level {
            continue;
        }
        if let Some((_, _, base)) = cliff(scene, v, p) {
            return base;
        }
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            if let Some(n) = offset(p, dx, dy) {
                queue.push(n);
            }
        }
    }
    level
}

/// Resolve the base of the high-ground tier selected for rectangular cutting.
/// A lower wall of a nested terrace can share the clicked surface height, so
/// ordinary ground must use its own four-level plateau relation instead of a
/// breadth-first search that may encounter that foreign wall first.
fn infer_cut_base(doc: &MapDocument, scene: &MapScene, at: Cell) -> u8 {
    if let Some(base) = ramp_join::infer_base(doc, scene, at) {
        return base;
    }
    let start = value(doc, scene, at);
    if let Some((_, _, base)) = cliff(scene, start, at) {
        return base;
    }
    start.level.checked_sub(4).unwrap_or(start.level)
}

/// Prefer the lowest wall tier inside the rectangle, independent of drag
/// direction. Higher tiers in the same selection are then rejected by the cut
/// guard. Without a selected wall, fall back to the terrace picked at mouse-down.
pub fn rectangle_cut(
    doc: &MapDocument,
    scene: &MapScene,
    start: Cell,
    selection: BTreeSet<Cell>,
    explicit_base: Option<u8>,
) -> Result<PlateauPlan> {
    let base = if let Some(base) = explicit_base {
        base
    } else if let Some(base) = selection
        .iter()
        .filter_map(|&at| cliff(scene, value(doc, scene, at), at).map(|(_, _, base)| base))
        .min()
    {
        base
    } else {
        let picked = value(doc, scene, start);
        let base = infer_cut_base(doc, scene, start);
        if picked.level.checked_sub(4) == Some(base)
            && cliff(scene, picked, start).is_none()
            && (!doc.contains_cell(start)
                || cut::component(doc, scene, start, base)?.walls.is_empty())
        {
            picked.level
        } else {
            base
        }
    };
    reshape(doc, scene, selection, base, true)
}

fn finish(
    doc: &MapDocument,
    scene: &MapScene,
    mut p: PlateauPlan,
    old: BTreeSet<Cell>,
) -> Result<PlateauPlan> {
    let stamped: BTreeSet<_> = p
        .cliffs
        .iter()
        .flat_map(|s| {
            let t = &scene.palette.templates[&(s.tile, 0)];
            t.cells.iter().enumerate().filter_map(move |(i, c)| {
                c.as_ref().and_then(|_| {
                    offset(
                        s.origin,
                        i as i32 % i32::from(t.width),
                        i as i32 / i32::from(t.width),
                    )
                })
            })
        })
        .collect();
    for at in old {
        if !stamped.contains(&at) {
            let level = if p.interior.contains(&at) {
                p.base + 4
            } else {
                p.base
            };
            p.edits
                .insert(at, clear(scene, value(doc, scene, at), level)?);
        }
    }
    p.edits.retain(|&at, v| *v != value(doc, scene, at));
    Ok(p)
}

fn portals(
    doc: &MapDocument,
    scene: &MapScene,
    core: &mut BTreeSet<Cell>,
    selection: &BTreeSet<Cell>,
    base: u8,
) -> Result<BTreeSet<Cell>> {
    let ids = scene
        .palette
        .tile_ids
        .with_context(|| tr!(landscape.missing_terrain_configuration))?;
    let mut seen = BTreeSet::new();
    let mut protected = BTreeSet::new();
    let mut nearby = BTreeSet::new();
    for &at in core.iter().chain(selection) {
        if !doc.contains_cell(at) {
            continue;
        }
        for x in -1..=1 {
            for y in -1..=1 {
                if let Some(p) = offset(at, x, y) {
                    nearby.insert(p);
                }
            }
        }
    }
    for at in nearby.iter().copied() {
        if !doc.contains_cell(at) {
            continue;
        }
        let v = value(doc, scene, at);
        let Some(id) = tile(scene, v.tile) else {
            continue;
        };
        // (axis, first high coordinate relative to origin, high towards +axis)
        let profile = if ids.slope_set_pieces >= 0
            && (ids.slope_set_pieces..ids.slope_set_pieces + 10).contains(&i32::from(id))
        {
            Some(match i32::from(id) - ids.slope_set_pieces {
                0 | 1 => (1, 0, false),
                2 | 3 => (0, 0, false),
                4 | 5 => (1, 3, true),
                6 => (1, 1, true),
                7 | 8 => (0, 3, true),
                9 => (0, 1, true),
                _ => unreachable!(),
            })
        } else {
            let family = [ids.cliffs.bridge_set, ids.cliffs.wood_bridge_set]
                .into_iter()
                .flatten()
                .find(|&b| (b..b + 16).contains(&id));
            family.and_then(|_| crate::bridge_tools::head_profile(scene, id))
        };
        let Some((axis, edge, positive)) = profile else {
            continue;
        };
        let t = &scene.palette.templates[&(id, 0)];
        let sub = usize::from(v.sub);
        let h = t
            .cells
            .get(sub)
            .and_then(|s| *s)
            .with_context(|| tr!(landscape.invalid_subtile_existing_entrance))?
            .height;
        if v.level.checked_sub(h) != Some(base) {
            continue;
        }
        let origin = offset(
            at,
            -(sub as i32 % i32::from(t.width)),
            -(sub as i32 / i32::from(t.width)),
        )
        .with_context(|| tr!(landscape.entrance_out_bounds))?;
        if !seen.insert((id, origin)) {
            continue;
        }
        for (i, c) in t.cells.iter().enumerate() {
            if let Some(c) = c {
                let p = offset(
                    origin,
                    i as i32 % i32::from(t.width),
                    i as i32 / i32::from(t.width),
                )
                .with_context(|| tr!(landscape.entrance_out_bounds))?;
                let old = value(doc, scene, p);
                ensure!(
                    old.tile == v.tile && usize::from(old.sub) == i && old.level == base + c.height,
                    tr!(landscape.existing_ramp_bridgehead_template_incomplete)
                );
                ensure!(
                    !selection.contains(&p),
                    tr!(landscape.selection_touches_ramp_bridgehead_keep)
                );
                core.remove(&p);
                let relative = i32::from(p[axis]) - i32::from(origin[axis]);
                if if positive {
                    relative >= edge
                } else {
                    relative <= edge
                } {
                    core.insert(p);
                }
                protected.insert(p);
            }
        }
    }
    for at in ramp_join::slope_cells(doc, scene, nearby.iter().copied(), base)? {
        ensure!(
            !selection.contains(&at),
            tr!(landscape.selection_touches_ramp_adjust_plateau_keep)
        );
        core.remove(&at);
        protected.insert(at);
    }
    Ok(protected)
}

fn preserve_portals(scene: &MapScene, p: &mut PlateauPlan, protected: &BTreeSet<Cell>) {
    if protected.is_empty() {
        return;
    }
    let mut restore = protected.clone();
    p.cliffs.retain(|s| {
        let t = &scene.palette.templates[&(s.tile, 0)];
        let cells: Vec<_> = t
            .cells
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                c.as_ref().and_then(|_| {
                    offset(
                        s.origin,
                        i as i32 % i32::from(t.width),
                        i as i32 / i32::from(t.width),
                    )
                })
            })
            .collect();
        let keep = cells.iter().all(|p| !protected.contains(p));
        if !keep {
            restore.extend(cells);
        }
        keep
    });
    for at in restore {
        p.edits.remove(&at);
    }
}

/// Refuse plateau edits that touch an existing cliff entrance. Entrances are
/// composed of both endpoint CliffSet templates and single-cell ramp slopes;
/// checking only the endpoint templates can leave a broken slope behind.
fn reject_selected_ramp_slopes(
    doc: &MapDocument,
    scene: &MapScene,
    selected: &BTreeSet<Cell>,
    base: u8,
) -> Result<()> {
    let ids = scene
        .palette
        .tile_ids
        .with_context(|| tr!(landscape.missing_terrain_configuration))?;
    let end_base = u16::try_from(ids.slope_set_pieces)
        .ok()
        .or(ids.cliffs.cliff_ramps);

    for &at in selected {
        if !doc.contains_cell(at) {
            continue;
        }
        let v = value(doc, scene, at);
        let Some(id) = tile(scene, v.tile) else {
            continue;
        };
        let endpoint = end_base.is_some_and(|base| id.checked_sub(base).is_some_and(|n| n < 10));
        ensure!(
            !endpoint,
            tr!(landscape.selection_touches_ramp_adjust_plateau_keep)
        );
    }

    // ramp_base templates also represent ordinary terrain slopes. Only treat
    // them as an entrance when their complete saved shape and endpoint caps
    // recover as a ramp at this tier.
    let slopes = ramp_join::slope_cells(doc, scene, selected.iter().copied(), base)?;
    ensure!(
        selected.is_disjoint(&slopes),
        tr!(landscape.selection_touches_ramp_adjust_plateau_keep)
    );
    Ok(())
}

/// Union/subtraction rebuilds the touched connected components, including old
/// complete stamps, so expanding or cutting cannot leave a former cliff inside.
pub fn reshape(
    doc: &MapDocument,
    scene: &MapScene,
    selection: BTreeSet<Cell>,
    base: u8,
    cut: bool,
) -> Result<PlateauPlan> {
    ensure!(
        base <= cliff_tools::MAX_CLIFF_BASE,
        tr!(
            landscape.low_ground_between_levels_0_max,
            max = cliff_tools::MAX_CLIFF_BASE
        )
    );
    if cut {
        return cut::rectangle(doc, scene, selection, base);
    }
    reshape_tier(doc, scene, selection, base, false)
}

fn reshape_tier(
    doc: &MapDocument,
    scene: &MapScene,
    selection: BTreeSet<Cell>,
    base: u8,
    cut: bool,
) -> Result<PlateauPlan> {
    reject_selected_ramp_slopes(doc, scene, &selection, base)?;
    let mut topology = existing(doc, scene, &selection, base, 2)?;
    let protected = portals(doc, scene, &mut topology.core, &selection, base)?;
    if cut {
        ensure!(
            !topology.core.is_empty(),
            tr!(landscape.selection_contains_no_plateau_level_cut)
        );
        for at in &selection {
            topology.core.remove(at);
        }
        topology
            .walls
            .extend(selection.iter().copied().filter(|&at| {
                let v = value(doc, scene, at);
                v.level == base + 4 && cliff(scene, v, at).is_none()
            }));
    } else if topology.core.is_empty() {
        topology.core = selection;
    } else {
        topology.core.extend(selection);
    }
    let blocked_tiles: BTreeMap<_, _> = topology
        .foreign
        .iter()
        .map(|(&origin, &(id, _))| (origin, id))
        .collect();
    let plan = remesh(
        doc,
        scene,
        RemeshInput {
            core: topology.core,
            old: topology.walls,
            base,
            protected: &protected,
            lowered: None,
            blocked: &blocked_tiles,
        },
    )?;
    cliff_tools::validate(doc, scene, &plan.edits, base, true)?;
    Ok(plan)
}

struct RemeshInput<'a> {
    core: BTreeSet<Cell>,
    old: BTreeSet<Cell>,
    base: u8,
    protected: &'a BTreeSet<Cell>,
    lowered: Option<&'a BTreeSet<Cell>>,
    blocked: &'a BTreeMap<Cell, u16>,
}

fn remesh(doc: &MapDocument, scene: &MapScene, input: RemeshInput<'_>) -> Result<PlateauPlan> {
    let RemeshInput {
        core,
        old,
        base,
        protected,
        lowered,
        blocked,
    } = input;
    let mut p = if core.is_empty() {
        PlateauPlan {
            edits: BTreeMap::new(),
            overlays: BTreeMap::new(),
            cliffs: vec![],
            interior: core,
            base,
        }
    } else if lowered.is_some() {
        cliff_tools::cut_geometry_blocked(doc, scene, core, base, Some(blocked))?
    } else {
        cliff_tools::drag_geometry_blocked(doc, scene, core, base, Some(blocked))?
    };
    if let Some(lowered) = lowered {
        // Ordinary ground keeps its original material. Old wall pieces are
        // restored separately by finish, including any covered high cells.
        for &at in lowered {
            p.edits.entry(at).or_insert_with(|| TerrainValue {
                level: base,
                ..value(doc, scene, at)
            });
        }
    }
    p = finish(doc, scene, p, old)?;
    if p.cliffs.is_empty() {
        return Ok(p);
    }
    preserve_portals(scene, &mut p, protected);
    style_clipped_cliffs(doc, scene, &mut p)?;
    p.edits.retain(|&at, v| *v != value(doc, scene, at));
    Ok(p)
}

fn style_clipped_cliffs(doc: &MapDocument, scene: &MapScene, p: &mut PlateauPlan) -> Result<()> {
    // Edge stamps have only their in-map subtiles. Coastal substitutions
    // and wider variants require complete footprints, so keep those stamps.
    let clipped = p
        .cliffs
        .extract_if(.., |stamp| !stamp.fits(doc, scene))
        .collect::<Vec<_>>();
    crate::coastal_cliffs::adapt(doc, scene, p)?;
    crate::cliff_variants::apply(doc, scene, p);
    p.cliffs.extend(clipped);
    Ok(())
}

/// A snapped cliff stroke raises a narrow band on the selected high side.
/// Complete return faces close free ends and the rear boundary. Continuing a
/// stroke unions that band with existing high ground and removes internal faces.
/// Clicked vertices describe a directed edge; `high_left` selects the high
/// side as seen on the isometric canvas. Repeating the first vertex closes it.
/// Closed paths keep the reference exterior height and raise or lower the
/// interior by four levels according to the selected high side and winding.
pub fn polyline(
    doc: &MapDocument,
    scene: &MapScene,
    path: &[Cell],
    base: u8,
    high_left: bool,
) -> Result<PlateauPlan> {
    let mut path = path.to_vec();
    path.dedup();
    ensure!(
        path.len() >= 2,
        tr!(landscape.click_least_two_different_points_along)
    );
    // The full path can start outside Size. The geometry planners crop
    // the generated faces and interior before validating terrain edits.
    cliff_tools::validate_virtual_coords(&path)?;
    let closed = path.first() == path.last();
    cliff_tools::validate_polyline_path(
        &path,
        tr!(landscape.cliff_path_doubles_back_itself_undo),
        tr!(landscape.cliff_path_crosses_itself_revisits_point),
    )?;
    let pit = polyline_is_pit(&path, high_left);
    ensure!(
        base <= if pit {
            cliff_tools::MAX_CLIFF_LEVEL
        } else {
            cliff_tools::MAX_CLIFF_BASE
        },
        tr!(landscape.base_height_outside_cliff_range)
    );
    let mut p = if closed {
        ensure!(
            path.len() >= 4,
            tr!(landscape.closed_cliff_needs_least_three_different)
        );
        let interior = cliff_tools::enclose(&path)?;
        for at in interior
            .iter()
            .flat_map(|&at| crate::terrain_tools::neighbors(at))
        {
            if !interior.contains(&at) && doc.contains_cell(at) {
                ensure!(
                    value(doc, scene, at).level == base,
                    tr!(
                        landscape.adjust_ground_outside_outline_match_base,
                        base = base
                    )
                );
            }
        }
        if pit {
            let floor = base
                .checked_sub(4)
                .with_context(|| tr!(landscape.pit_needs_surrounding_ground_level_4))?;
            // The drawn contour is the high rim. Keep it on the same side
            // as an open stroke and lower only the area strictly inside it.
            let rim: BTreeSet<_> = path
                .windows(2)
                .flat_map(|ab| cell_line(ab[0], ab[1]))
                .collect();
            let floor_cells = interior.difference(&rim).copied().collect();
            cliff_tools::pit_geometry(doc, scene, floor_cells, floor)?
        } else {
            cliff_tools::drag_geometry(doc, scene, interior, base)?
        }
    } else {
        // Virtual high ground selects the facing of the cliff templates.
        // Only the finite edge is written; open paths never fill or grade land.
        let min = path
            .iter()
            .fold([u16::MAX; 2], |a, p| [a[0].min(p[0]), a[1].min(p[1])]);
        let max = path
            .iter()
            .fold([0; 2], |a, p| [a[0].max(p[0]), a[1].max(p[1])]);
        let lo = min.map(|v| v.saturating_sub(4));
        let hi = max.map(|v| v.saturating_add(4).min(cliff_tools::MAX_DRAG_COORD));
        let mut high = BTreeSet::new();
        let mut edge = BTreeSet::new();
        for at in cliff_tools::rectangle(lo, hi) {
            let mut nearest = (f64::INFINITY, 0., false, None);
            for (i, ab) in path.windows(2).enumerate() {
                let dx = f64::from(ab[1][0]) - f64::from(ab[0][0]);
                let dy = f64::from(ab[1][1]) - f64::from(ab[0][1]);
                let x = f64::from(at[0]) - f64::from(ab[0][0]);
                let y = f64::from(at[1]) - f64::from(ab[0][1]);
                let t = (x * dx + y * dy) / (dx * dx + dy * dy);
                let distance =
                    (x - t.clamp(0., 1.) * dx).powi(2) + (y - t.clamp(0., 1.) * dy).powi(2);
                let on_segment = (0. ..=1.).contains(&t);
                if distance < nearest.0 || distance == nearest.0 && on_segment && !nearest.2 {
                    nearest = (
                        distance,
                        dx * y - dy * x,
                        on_segment,
                        (!on_segment).then_some(if t < 0. { i } else { i + 1 }),
                    );
                }
            }
            let high_side = |cross: f64| if high_left { cross <= 0. } else { cross >= 0. };
            // Past a shared vertex both segment projections can be outside
            // their finite ranges. The turn's inner side is the intersection
            // of the two half-planes; its outer side is their union.
            let on_high_side = if let Some(i) = nearest.3.filter(|&i| i > 0 && i + 1 < path.len()) {
                let cross = |a: Cell, b: Cell, c: Cell| {
                    (f64::from(b[0]) - f64::from(a[0])) * (f64::from(c[1]) - f64::from(a[1]))
                        - (f64::from(b[1]) - f64::from(a[1])) * (f64::from(c[0]) - f64::from(a[0]))
                };
                let incoming = high_side(cross(path[i - 1], path[i], at));
                let outgoing = high_side(cross(path[i], path[i + 1], at));
                if (cross(path[i - 1], path[i], path[i + 1]) < 0.) == high_left {
                    incoming && outgoing
                } else {
                    incoming || outgoing
                }
            } else {
                high_side(nearest.1)
            };
            if on_high_side {
                high.insert(at);
            }
            // A convex joint lies past both finite segment projections. It
            // still needs its complete native corner; free endpoints do not.
            let joint = path[1..path.len() - 1].iter().any(|v| {
                let dx = i32::from(at[0]) - i32::from(v[0]);
                let dy = i32::from(at[1]) - i32::from(v[1]);
                dx * dx + dy * dy <= 4
            });
            if nearest.0 <= 4. && (nearest.2 || joint) {
                edge.insert(at);
            }
        }
        // Match the closed compiler's rasterized high rim. An oblique
        // segment can visit cells on either side of its mathematical line.
        high.extend(path.windows(2).flat_map(|ab| cell_line(ab[0], ab[1])));
        cliff_tools::open_geometry(doc, scene, high, base, &edge)?
    };
    ensure!(
        !p.edits.is_empty(),
        tr!(landscape.polyline_produces_no_cliff_terrain_inside)
    );
    style_clipped_cliffs(doc, scene, &mut p)?;
    if closed {
        cliff_tools::validate_polyline(doc, scene, &p.edits, p.base)?;
    } else {
        cliff_tools::validate(doc, scene, &p.edits, base, false)?;
    }
    Ok(p)
}

/// Winding is measured in screen coordinates: positive area is clockwise.
/// A clockwise loop has its interior on the drawing direction's right side.
pub fn polyline_is_pit(path: &[Cell], high_left: bool) -> bool {
    if path.len() < 4 || path.first() != path.last() {
        return false;
    }
    let area: i64 = path
        .windows(2)
        .map(|ab| {
            i64::from(ab[0][0]) * i64::from(ab[1][1]) - i64::from(ab[1][0]) * i64::from(ab[0][1])
        })
        .sum();
    area != 0 && (area < 0) != high_left
}

pub(crate) fn stamp(
    doc: &MapDocument,
    scene: &MapScene,
    id: u16,
    origin: Cell,
    base: u8,
) -> Result<BTreeMap<Cell, TerrainValue>> {
    stamp_impl(doc, scene, id, origin, base, false)
}

pub(crate) fn stamp_clipped(
    doc: &MapDocument,
    scene: &MapScene,
    id: u16,
    origin: Cell,
    base: u8,
) -> Result<BTreeMap<Cell, TerrainValue>> {
    stamp_impl(doc, scene, id, origin, base, true)
}

fn stamp_impl(
    doc: &MapDocument,
    scene: &MapScene,
    id: u16,
    origin: Cell,
    base: u8,
    clip: bool,
) -> Result<BTreeMap<Cell, TerrainValue>> {
    let t = scene
        .palette
        .templates
        .get(&(id, 0))
        .with_context(|| tr!(landscape.missing_complete_terrain_template))?;
    let raw = *scene
        .catalog
        .raw_tiles
        .get(&id)
        .with_context(|| tr!(landscape.template_cannot_saved))?;
    let mut edits = BTreeMap::new();
    for (sub, c) in t.cells.iter().enumerate() {
        if let Some(c) = c {
            let at = offset(
                origin,
                sub as i32 % i32::from(t.width),
                sub as i32 / i32::from(t.width),
            );
            if clip && at.is_none_or(|at| !doc.contains_cell(at)) {
                continue;
            }
            let at = at.with_context(|| tr!(landscape.template_out_bounds))?;
            if !clip {
                doc.check_cell(at)?;
            }
            ensure!(
                scene
                    .palette
                    .images
                    .contains_key(&vera20k_core::map::theater::TileKey {
                        tile_id: id,
                        sub_tile: sub as u8,
                        variant: 0
                    }),
                tr!(landscape.missing_template_image)
            );
            let level = base
                .checked_add(c.height)
                .filter(|&v| v <= cliff_tools::MAX_CLIFF_LEVEL)
                .with_context(|| tr!(landscape.template_height_exceeds_engine_positive))?;
            edits.insert(
                at,
                TerrainValue {
                    tile: raw,
                    sub: sub as u8,
                    level,
                    ..value(doc, scene, at)
                },
            );
        }
    }
    Ok(edits)
}

/// Preserve complete special terrain templates at the edge of ramps and bridges.
/// A compatible straight double-length cliff can keep one half as a narrow piece.
pub(crate) fn complete_replacement(
    doc: &MapDocument,
    scene: &MapScene,
    plan: &mut PlateauPlan,
) -> Result<()> {
    let ids = scene
        .palette
        .tile_ids
        .with_context(|| tr!(landscape.missing_terrain_configuration))?;
    let mut seen = BTreeSet::new();
    let mut remainders = Vec::new();
    for &at in plan.edits.keys() {
        let v = value(doc, scene, at);
        let Some(id) = tile(scene, v.tile) else {
            continue;
        };
        if scene.palette.morphable.contains(&id) || i32::from(id) == ids.clear {
            continue;
        }
        let t = scene
            .palette
            .templates
            .get(&(id, 0))
            .with_context(|| tr!(landscape.missing_original_terrain_template))?;
        let origin = offset(
            at,
            -(i32::from(v.sub) % i32::from(t.width)),
            -(i32::from(v.sub) / i32::from(t.width)),
        )
        .with_context(|| tr!(landscape.original_template_out_bounds))?;
        if !seen.insert((id, origin)) {
            continue;
        }
        let mut missing = None;
        for (sub, c) in t.cells.iter().enumerate() {
            if c.is_some() {
                let Some(p) = offset(
                    origin,
                    sub as i32 % i32::from(t.width),
                    sub as i32 / i32::from(t.width),
                )
                .filter(|&p| doc.contains_cell(p)) else {
                    continue;
                };
                if !plan.edits.contains_key(&p) {
                    missing = Some(p);
                }
                let old = value(doc, scene, p);
                ensure!(
                    old.tile == v.tile && old.sub == sub as u8,
                    tr!(landscape.existing_terrain_template_incomplete)
                );
            }
        }
        if let Some(p) = missing {
            let remainder = cliff(scene, v, at)
                .map(|(tile, origin, base)| cliff_tools::CliffStamp { tile, origin, base })
                .map(|stamp| crate::cliff_variants::split_remainder(doc, scene, stamp, &plan.edits))
                .transpose()?
                .flatten()
                .with_context(|| {
                    tr!(
                        landscape.split_template_x_y_avoid_corners,
                        x = p[0],
                        y = p[1]
                    )
                })?;
            remainders.push(remainder);
        }
    }
    for s in remainders {
        plan.edits
            .extend(stamp_clipped(doc, scene, s.tile, s.origin, s.base)?);
        plan.cliffs.push(s);
    }
    Ok(())
}

/// Infer the outward slope from the existing cliff, then extend the entrance
/// along its edge. Whole two-cell increments preserve the old cliff templates.
pub fn ramp(
    doc: &MapDocument,
    scene: &MapScene,
    start: Cell,
    end: Cell,
    base: u8,
) -> Result<PlateauPlan> {
    ensure!(
        base <= cliff_tools::MAX_CLIFF_BASE,
        tr!(landscape.ramp_height_exceeds_engine_positive)
    );
    if start == end
        && let Some(plan) = ramp_join::repair_shore(doc, scene, start, base)?
    {
        return Ok(plan);
    }
    if let Some(plan) = ramp_join::inner_corner(doc, scene, start, end, base) {
        return plan;
    }
    if let Some(corner) = ramp_corner(doc, scene, start, base) {
        return corner_ramp(doc, scene, start, end, base, corner);
    }
    ramp_straight(doc, scene, start, end, base)
}

struct RampCorner {
    center: Cell,
    outward: [i32; 2],
}

fn outer_corner(piece: u16, origin: Cell) -> Option<RampCorner> {
    let (outward, center) = match piece + 1 {
        1..=4 => ([-1, 1], offset(origin, 1, 0)?),
        12..=14 => ([1, 1], offset(origin, -1, -1)?),
        19..=22 => ([1, -1], offset(origin, 0, 1)?),
        27..=30 => ([-1, -1], offset(origin, 1, 1)?),
        _ => return None,
    };
    Some(RampCorner { center, outward })
}

fn ramp_corner(doc: &MapDocument, scene: &MapScene, start: Cell, base: u8) -> Option<RampCorner> {
    let mut nearby: Vec<_> = (-1i32..=1)
        .flat_map(|x| (-1i32..=1).map(move |y| (x, y)))
        .collect();
    nearby.sort_by_key(|(x, y)| x.abs() + y.abs());
    for (x, y) in nearby {
        let Some(at) = offset(start, x, y) else {
            continue;
        };
        let Some((id, origin, level)) = cliff(scene, value(doc, scene, at), at) else {
            continue;
        };
        if level != base {
            continue;
        }
        let (piece, _) = crate::coastal_cliffs::piece(scene, id)?;
        if let Some(corner) = outer_corner(piece, origin) {
            return Some(corner);
        }
    }
    None
}

/// A quarter of a four-level slope cone: two straight approaches meet a
/// diagonal of single-high-corner slopes. Each approach ends in its stock TMP
/// cap, including the sparse north/west corner pieces.
fn corner_ramp(
    doc: &MapDocument,
    scene: &MapScene,
    start: Cell,
    end: Cell,
    base: u8,
    corner: RampCorner,
) -> Result<PlateauPlan> {
    let extra = [start[0].abs_diff(end[0]), start[1].abs_diff(end[1])]
        .map(|n| i32::from(n.div_ceil(2)) * 2);
    let ramp = ramp_join::finish(
        doc,
        scene,
        ramp_join::Shape::Corner {
            center: corner.center,
            outward: corner.outward,
            extra,
        },
        base,
        start,
    )?;
    ramp_join::finish_shore(doc, scene, ramp)
}

pub(super) fn corner_geometry(
    doc: &MapDocument,
    scene: &MapScene,
    center: Cell,
    outward: [i32; 2],
    extra: [i32; 2],
    base: u8,
) -> Result<PlateauPlan> {
    let [ex, ey] = extra;
    let [ox, oy] = outward;
    let (slope, caps): (u16, &[(u16, i32, i32)]) = match (ox, oy) {
        (-1, -1) => (
            5,
            &[
                (5, 1 + ex, -3),
                (6, 2 + ex, -1),
                (8, -3, 1 + ey),
                (9, -1, 2 + ey),
            ],
        ),
        (1, -1) => (6, &[(4, -3 - ex, -3), (2, 0, 1 + ey)]),
        (-1, 1) => (8, &[(7, -3, -3 - ey), (1, 1 + ex, 0)]),
        _ => (7, &[(0, -3 - ex, 0), (3, 0, -3 - ey)]),
    };
    let ids = scene
        .palette
        .tile_ids
        .with_context(|| tr!(landscape.missing_terrain_configuration))?;
    let end_base = u16::try_from(ids.slope_set_pieces)
        .ok()
        .or(ids.cliffs.cliff_ramps)
        .with_context(|| tr!(landscape.theater_no_plateau_ramp_end_pieces))?;
    let ramp_base = u16::try_from(ids.ramp_base)
        .with_context(|| tr!(landscape.theater_no_corner_slope_template))?;
    let mut edits = BTreeMap::new();
    let mut cliffs = Vec::new();
    let mut add = |id, p, level| -> Result<()> {
        for (at, v) in stamp(doc, scene, id, p, level)? {
            ensure!(
                edits.insert(at, v).is_none(),
                tr!(landscape.corner_ramp_templates_overlap)
            );
        }
        cliffs.push(cliff_tools::CliffStamp {
            tile: id,
            origin: p,
            base: level,
        });
        Ok(())
    };
    for &(n, x, y) in caps {
        add(
            end_base
                .checked_add(n)
                .with_context(|| tr!(landscape.ramp_id_overflow))?,
            offset(center, x, y).with_context(|| tr!(landscape.corner_ramp_out_bounds))?,
            base,
        )?;
    }
    let slope_x = if ox < 0 { 1 } else { 3 };
    let slope_y = if oy < 0 { 2 } else { 4 };
    for shape in [slope, slope_x, slope_y] {
        let id = ramp_base
            .checked_add(shape - 1)
            .with_context(|| tr!(landscape.slope_id_overflow))?;
        let t = scene
            .palette
            .templates
            .get(&(id, 0))
            .with_context(|| tr!(landscape.missing_corner_slope_template))?;
        ensure!(
            t.width == 1
                && t.cells.len() == 1
                && t.cells[0].is_some_and(|s| s.height == 0 && u16::from(s.slope) == shape),
            tr!(landscape.corner_ramps_require_standard_single_cell)
        );
    }
    for k in 0..4 {
        let level = base + 3 - k as u8;
        let (x, y) = (ox * k, oy * k);
        add(
            ramp_base + slope - 1,
            offset(center, x, y).with_context(|| tr!(landscape.corner_ramp_out_bounds))?,
            level,
        )?;
        for j in 1..=k + ex {
            add(
                ramp_base + slope_y - 1,
                offset(center, x - ox * j, y)
                    .with_context(|| tr!(landscape.corner_ramp_out_bounds))?,
                level,
            )?;
        }
        for j in 1..=k + ey {
            add(
                ramp_base + slope_x - 1,
                offset(center, x, y - oy * j)
                    .with_context(|| tr!(landscape.corner_ramp_out_bounds))?,
                level,
            )?;
        }
    }
    Ok(PlateauPlan {
        edits,
        overlays: BTreeMap::new(),
        cliffs,
        interior: BTreeSet::new(),
        base,
    })
}

fn ramp_straight(
    doc: &MapDocument,
    scene: &MapScene,
    start: Cell,
    end: Cell,
    base: u8,
) -> Result<PlateauPlan> {
    let dx = i32::from(end[0]) - i32::from(start[0]);
    let dy = i32::from(end[1]) - i32::from(start[1]);
    // Prefer the drag direction when more than one edge could fit, but a drag
    // along the cliff must still find its perpendicular, outward-facing ramp.
    let preferred = if dy.abs() >= dx.abs() {
        if dy >= 0 { 0 } else { 2 }
    } else if dx >= 0 {
        1
    } else {
        3
    };
    for direction in std::iter::once(preferred).chain((0..4).filter(|&d| d != preferred)) {
        let mut best = None;
        for ox in -6..=1 {
            for oy in -6..=1 {
                let Some(origin) = offset(start, ox, oy) else {
                    continue;
                };
                let Ok(prepared) = ramp_candidate(doc, scene, start, origin, base, direction, 0)
                else {
                    continue;
                };
                let p = &prepared.plan;
                let cx =
                    p.edits.keys().map(|p| i32::from(p[0])).sum::<i32>() / p.edits.len() as i32;
                let cy =
                    p.edits.keys().map(|p| i32::from(p[1])).sum::<i32>() / p.edits.len() as i32;
                let score = (cx - i32::from(start[0])).abs() + (cy - i32::from(start[1])).abs();
                if best.as_ref().is_none_or(|(s, _, _)| score < *s) {
                    best = Some((score, origin, prepared));
                }
            }
        }
        if let Some((_, origin, p)) = best {
            let across_x = direction.is_multiple_of(2);
            let delta = if across_x { dx } else { dy };
            let extra = (delta.abs() + 1) / 2 * 2;
            if extra == 0 {
                return ramp_join::finish_shore(doc, scene, p);
            }
            let shift = if delta < 0 { -extra } else { 0 };
            let origin = offset(
                origin,
                if across_x { shift } else { 0 },
                if across_x { 0 } else { shift },
            )
            .with_context(|| tr!(landscape.ramp_out_bounds))?;
            // Once the starting edge is found, an obstructed wider entrance
            // must fail as a whole instead of silently choosing another edge.
            let ramp = ramp_candidate(doc, scene, start, origin, base, direction, extra)
                .with_context(|| tr!(landscape.cannot_widen_ramp_here_drag_along))?;
            return ramp_join::finish_shore(doc, scene, ramp);
        }
    }
    anyhow::bail!(tr!(landscape.cannot_connect_ramp_here_press_wide))
}

fn ramp_candidate(
    doc: &MapDocument,
    scene: &MapScene,
    start: Cell,
    origin: Cell,
    base: u8,
    direction: u8,
    extra: i32,
) -> Result<ramp_join::PreparedRamp> {
    ramp_join::finish(
        doc,
        scene,
        ramp_join::Shape::Straight {
            origin,
            direction,
            extra,
        },
        base,
        start,
    )
}

pub(super) fn straight_geometry(
    doc: &MapDocument,
    scene: &MapScene,
    origin: Cell,
    base: u8,
    direction: u8,
    extra: i32,
) -> Result<PlateauPlan> {
    let ids = scene
        .palette
        .tile_ids
        .with_context(|| tr!(landscape.missing_terrain_configuration))?;
    let end_base = u16::try_from(ids.slope_set_pieces)
        .ok()
        .or(ids.cliffs.cliff_ramps)
        .with_context(|| tr!(landscape.theater_no_plateau_ramp_end_pieces))?;
    // North and west ends are sparse pairs completed by a separate corner TMP.
    let patterns: &[(u16, i32, i32)] = match direction {
        0 => &[(0, 0, 0), (1, 3 + extra, 0)],
        1 => &[(3, 0, 0), (2, 0, 3 + extra)],
        2 => &[(4, 0, 0), (5, 3 + extra, 0), (6, 4 + extra, 2)],
        _ => &[(7, 0, 0), (8, 0, 3 + extra), (9, 2, 4 + extra)],
    };
    let mut edits = BTreeMap::new();
    let mut cliffs = Vec::new();
    let mut add = |id, p, level| -> Result<()> {
        for (at, v) in stamp(doc, scene, id, p, level)? {
            ensure!(
                edits.insert(at, v).is_none(),
                tr!(landscape.ramp_templates_overlap)
            );
        }
        cliffs.push(cliff_tools::CliffStamp {
            tile: id,
            origin: p,
            base: level,
        });
        Ok(())
    };
    for &(n, x, y) in patterns {
        let p = offset(origin, x, y).with_context(|| tr!(landscape.ramp_out_bounds))?;
        add(
            end_base
                .checked_add(n)
                .with_context(|| tr!(landscape.ramp_id_overflow))?,
            p,
            base,
        )?;
    }
    if extra > 0 {
        let slope = [4, 3, 2, 1][usize::from(direction)];
        let id = u16::try_from(ids.ramp_base)
            .ok()
            .and_then(|id| id.checked_add(slope - 1))
            .with_context(|| tr!(landscape.theater_no_slope_template_widening_ramps))?;
        let t = scene
            .palette
            .templates
            .get(&(id, 0))
            .with_context(|| tr!(landscape.missing_slope_template))?;
        ensure!(
            t.width == 1
                && t.cells.len() == 1
                && t.cells[0].is_some_and(|s| s.height == 0 && u16::from(s.slope) == slope),
            tr!(landscape.widening_ramp_requires_straight_single_cell)
        );
        for across in 3..3 + extra {
            for along in 0..4 {
                let (x, y) = if direction.is_multiple_of(2) {
                    (across, along)
                } else {
                    (along, across)
                };
                let height = if direction < 2 { 3 - along } else { along };
                add(
                    id,
                    offset(origin, x, y).with_context(|| tr!(landscape.ramp_out_bounds))?,
                    base + height as u8,
                )?;
            }
        }
    }
    Ok(PlateauPlan {
        edits,
        overlays: BTreeMap::new(),
        cliffs,
        interior: BTreeSet::new(),
        base,
    })
}

mod ramp_join;

#[cfg(test)]
mod tests;
