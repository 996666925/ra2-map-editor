//! Recover complete entrances from saved TMP cells and rebuild touching runs.
//! No editor-only topology is needed after saving, reloading or undoing.
use super::*;
use ra2_map_document::document::{Target, Value};

mod inner;
pub(super) use inner::from_piece as inner_from_piece;

pub(super) fn inner_corner(
    doc: &MapDocument,
    scene: &MapScene,
    start: Cell,
    end: Cell,
    base: u8,
) -> Option<Result<PlateauPlan>> {
    let shape = inner::pick(doc, scene, start, end, base)?;
    Some(finish(doc, scene, shape, base, start).and_then(|p| finish_shore(doc, scene, p)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    Straight {
        origin: Cell,
        direction: u8,
        extra: i32,
    },
    Corner {
        center: Cell,
        outward: [i32; 2],
        extra: [i32; 2],
    },
    Inner {
        center: Cell,
        outward: [i32; 2],
        extra: [i32; 2],
    },
}
impl Shape {
    fn outward(self) -> [i32; 2] {
        match self {
            Self::Straight { direction, .. } => {
                [[0, 1], [1, 0], [0, -1], [-1, 0]][usize::from(direction)]
            }
            Self::Corner { outward, .. } | Self::Inner { outward, .. } => outward,
        }
    }

    pub(super) fn geometry(
        self,
        doc: &MapDocument,
        scene: &MapScene,
        base: u8,
    ) -> Result<PlateauPlan> {
        match self {
            Self::Straight {
                origin,
                direction,
                extra,
            } => straight_geometry(doc, scene, origin, base, direction, extra),
            Self::Corner {
                center,
                outward,
                extra,
            } => corner_geometry(doc, scene, center, outward, extra, base),
            Self::Inner {
                center,
                outward,
                extra,
            } => inner::geometry(doc, scene, center, outward, extra, base),
        }
    }
    pub(super) fn union(self, other: Self) -> Option<Self> {
        match (self, other) {
            (
                Self::Straight {
                    origin: a,
                    direction,
                    extra: ea,
                },
                Self::Straight {
                    origin: b,
                    direction: db,
                    extra: eb,
                },
            ) => {
                let axis = usize::from(!direction.is_multiple_of(2));
                if direction != db || a[1 - axis] != b[1 - axis] {
                    return None;
                }
                let lo = a[axis].min(b[axis]);
                let hi = (i32::from(a[axis]) + ea).max(i32::from(b[axis]) + eb);
                let mut origin = a;
                origin[axis] = lo;
                Some(Self::Straight {
                    origin,
                    direction,
                    extra: hi - i32::from(lo),
                })
            }
            (
                Self::Corner {
                    center,
                    outward,
                    extra: a,
                },
                Self::Corner {
                    center: cb,
                    outward: ob,
                    extra: b,
                },
            ) => (center == cb && outward == ob).then_some(Self::Corner {
                center,
                outward,
                extra: [a[0].max(b[0]), a[1].max(b[1])],
            }),
            (
                Self::Inner {
                    center,
                    outward,
                    extra: a,
                },
                Self::Inner {
                    center: cb,
                    outward: ob,
                    extra: b,
                },
            ) => (center == cb && outward == ob).then_some(Self::Inner {
                center,
                outward,
                extra: [a[0].max(b[0]), a[1].max(b[1])],
            }),
            (Self::Inner { .. }, Self::Corner { .. })
            | (Self::Corner { .. }, Self::Inner { .. }) => None,
            (Self::Straight { .. }, _) => other.union(self),
            (
                Self::Corner {
                    center,
                    outward,
                    mut extra,
                }
                | Self::Inner {
                    center,
                    outward,
                    mut extra,
                },
                Self::Straight {
                    origin,
                    direction,
                    extra: es,
                },
            ) => {
                let axis = usize::from(!direction.is_multiple_of(2));
                let normal = 1 - axis;
                let expected = if normal == 0 {
                    if outward[0] > 0 { 1 } else { 3 }
                } else if outward[1] > 0 {
                    0
                } else {
                    2
                };
                let line = i32::from(center[normal]) + if outward[normal] < 0 { -3 } else { 0 };
                if direction != expected || i32::from(origin[normal]) != line {
                    return None;
                }
                if matches!(self, Self::Inner { .. }) {
                    let extent = if outward[axis] > 0 {
                        i32::from(origin[axis]) + 2 + es - i32::from(center[axis]) - 3
                    } else {
                        i32::from(center[axis]) - 6 - i32::from(origin[axis])
                    };
                    extra[axis] = extra[axis].max(extent);
                    return Some(Self::Inner {
                        center,
                        outward,
                        extra,
                    });
                }
                let extent = if outward[axis] > 0 {
                    i32::from(center[axis]) - 3 - i32::from(origin[axis])
                } else {
                    i32::from(origin[axis]) + 2 + es - i32::from(center[axis])
                };
                extra[axis] = extra[axis].max(extent);
                Some(Self::Corner {
                    center,
                    outward,
                    extra,
                })
            }
        }
    }
}

#[derive(Clone, Copy)]
struct End {
    index: u16,
    origin: Cell,
    base: u8,
}
fn end_at(doc: &MapDocument, scene: &MapScene, at: Cell) -> Option<End> {
    let ids = scene.palette.tile_ids?;
    let first = u16::try_from(ids.slope_set_pieces)
        .ok()
        .or(ids.cliffs.cliff_ramps)?;
    let v = value(doc, scene, at);
    let id = tile(scene, v.tile)?;
    let index = id.checked_sub(first).filter(|&n| n < 10)?;
    let t = scene.palette.templates.get(&(id, 0))?;
    let sub = usize::from(v.sub);
    let s = t.cells.get(sub)?.as_ref()?;
    Some(End {
        index,
        origin: offset(
            at,
            -(sub as i32 % i32::from(t.width)),
            -(sub as i32 / i32::from(t.width)),
        )?,
        base: v.level.checked_sub(s.height)?,
    })
}

/// Normalize the small companion pieces on north/west ramps to their
/// principal end. The origin is the corner of the entire 3-by-4 end.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct StraightEnd {
    pub direction: u8,
    pub origin: Cell,
    pub base: u8,
    pub right: bool,
}

pub(super) fn straight_end(doc: &MapDocument, scene: &MapScene, at: Cell) -> Option<StraightEnd> {
    let End {
        index,
        mut origin,
        base,
    } = end_at(doc, scene, at)?;
    let (direction, right) = match index {
        0 | 1 => (0, index == 1),
        2 | 3 => (1, index == 2),
        4..=6 => {
            if index == 6 {
                origin = offset(origin, -1, -2)?;
            }
            (2, index != 4)
        }
        7..=9 => {
            if index == 9 {
                origin = offset(origin, -2, -1)?;
            }
            (3, index != 7)
        }
        _ => return None,
    };
    Some(StraightEnd {
        direction,
        origin,
        base,
        right,
    })
}

fn body_at(doc: &MapDocument, scene: &MapScene, at: Cell) -> Option<(u16, u8)> {
    let ids = scene.palette.tile_ids?;
    if ids.ramp_base < 0 {
        return None;
    }
    let v = value(doc, scene, at);
    let shape = i32::from(tile(scene, v.tile)?) - ids.ramp_base + 1;
    (v.sub == 0 && (1..=12).contains(&shape)).then_some((shape as u16, v.level))
}

pub(super) fn infer_base(doc: &MapDocument, scene: &MapScene, start: Cell) -> Option<u8> {
    if let Some(e) = end_at(doc, scene, start) {
        return Some(e.base);
    }
    body_at(doc, scene, start)?;
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::from([start]);
    while let Some(at) = queue.pop_front() {
        if !seen.insert(at) || doc.check_cell(at).is_err() {
            continue;
        }
        if let Some(e) = end_at(doc, scene, at) {
            return Some(e.base);
        }
        if body_at(doc, scene, at).is_none() {
            continue;
        }
        for (x, y) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            if let Some(n) = offset(at, x, y) {
                queue.push_back(n);
            }
        }
    }
    None
}

fn recover(
    doc: &MapDocument,
    scene: &MapScene,
    seeds: impl IntoIterator<Item = Cell>,
    base: u8,
) -> Vec<Shape> {
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::new();
    for at in seeds {
        for x in -1..=1 {
            for y in -1..=1 {
                if let Some(p) = offset(at, x, y) {
                    queue.push_back(p);
                }
            }
        }
    }
    let mut ends = BTreeMap::new();
    let mut centers = Vec::new();
    while let Some(at) = queue.pop_front() {
        if !seen.insert(at) || doc.check_cell(at).is_err() {
            continue;
        }
        if let Some(e) = end_at(doc, scene, at).filter(|e| e.base == base) {
            ends.insert((e.index, e.origin), e);
        } else if let Some((shape, level)) =
            body_at(doc, scene, at).filter(|&(_, h)| (base..base + 4).contains(&h))
        {
            if shape >= 5 && level == base + 3 {
                centers.push((at, shape));
            }
        } else {
            continue;
        }
        for x in -1..=1 {
            for y in -1..=1 {
                if let Some(n) = offset(at, x, y) {
                    queue.push_back(n);
                }
            }
        }
    }
    let mut shapes = Vec::new();
    let mut accept = |shape: Shape| {
        if let Ok(p) = shape.geometry(doc, scene, base)
            && p.edits.iter().all(|(&at, &v)| value(doc, scene, at) == v)
            && !shapes.contains(&shape)
        {
            shapes.push(shape);
        }
    };
    for a in ends.values() {
        let (direction, right, axis) = match a.index {
            0 => (0, 1, 0),
            3 => (1, 2, 1),
            4 => (2, 5, 0),
            7 => (3, 8, 1),
            _ => continue,
        };
        for b in ends
            .values()
            .filter(|b| b.index == right && b.origin[1 - axis] == a.origin[1 - axis])
        {
            let extra = i32::from(b.origin[axis]) - i32::from(a.origin[axis]) - 3;
            if extra >= 0 {
                accept(Shape::Straight {
                    origin: a.origin,
                    direction,
                    extra,
                });
            }
        }
    }
    for (center, slope) in centers {
        if slope >= 9 {
            inner::recover(center, slope, &ends, &mut accept);
            continue;
        }
        let (outward, xend, yend, xoffset, yoffset) = match slope {
            5 => ([-1, -1], 5, 8, [1, -3], [-3, 1]),
            6 => ([1, -1], 4, 2, [-3, -3], [0, 1]),
            7 => ([1, 1], 0, 3, [-3, 0], [0, -3]),
            _ => ([-1, 1], 1, 7, [1, 0], [-3, -3]),
        };
        for x in ends.values().filter(|e| {
            e.index == xend && i32::from(e.origin[1]) == i32::from(center[1]) + xoffset[1]
        }) {
            let ex = (i32::from(x.origin[0]) - i32::from(center[0]) - xoffset[0]) * -outward[0];
            if ex < 0 {
                continue;
            }
            for y in ends.values().filter(|e| {
                e.index == yend && i32::from(e.origin[0]) == i32::from(center[0]) + yoffset[0]
            }) {
                let ey = (i32::from(y.origin[1]) - i32::from(center[1]) - yoffset[1]) * -outward[1];
                if ey >= 0 {
                    accept(Shape::Corner {
                        center,
                        outward,
                        extra: [ex, ey],
                    });
                }
            }
        }
    }
    shapes
}

/// Find complete existing ramp bodies beside plateau cells being remeshed.
/// Their single-cell slope templates do not appear in the endpoint scan.
pub(super) fn slope_cells(
    doc: &MapDocument,
    scene: &MapScene,
    seeds: impl IntoIterator<Item = Cell>,
    base: u8,
) -> Result<BTreeSet<Cell>> {
    let Some(ids) = scene.palette.tile_ids else {
        return Ok(BTreeSet::new());
    };
    let seeds: BTreeSet<_> = seeds
        .into_iter()
        .filter(|&at| doc.contains_cell(at) && body_at(doc, scene, at).is_some())
        .collect();
    if seeds.is_empty() {
        return Ok(BTreeSet::new());
    }
    let mut cells = BTreeSet::new();
    let shapes = recover(doc, scene, seeds, base);
    for shape in &shapes {
        for (at, terrain) in (*shape).geometry(doc, scene, base)?.edits {
            let Some(id) = tile(scene, terrain.tile) else {
                continue;
            };
            if ids.ramp_base >= 0 && (ids.ramp_base..ids.ramp_base + 12).contains(&i32::from(id)) {
                cells.insert(at);
            }
        }
    }
    Ok(cells)
}

pub(super) struct PreparedRamp {
    shape: Shape,
    pub(super) plan: PlateauPlan,
    old_shore: BTreeSet<Cell>,
}

pub(super) fn finish(
    doc: &MapDocument,
    scene: &MapScene,
    mut shape: Shape,
    base: u8,
    start: Cell,
) -> Result<PreparedRamp> {
    let mut p = shape.geometry(doc, scene, base)?;
    ensure!(
        p.edits.contains_key(&start),
        tr!(landscape.drag_cliff_edge_existing_ramp_entrance)
    );
    let old = recover(doc, scene, p.edits.keys().copied(), base);
    let mut included = BTreeSet::new();
    loop {
        let mut changed = false;
        for (i, &other) in old.iter().enumerate() {
            if included.contains(&i) {
                continue;
            }
            let q = other.geometry(doc, scene, base)?;
            let touching = q.edits.keys().any(|at| {
                (-1..=1).any(|x| {
                    (-1..=1).any(|y| offset(*at, x, y).is_some_and(|n| p.edits.contains_key(&n)))
                })
            });
            if !touching {
                continue;
            }
            let Some(union) = shape.union(other) else {
                ensure!(
                    !q.edits.keys().any(|at| p.edits.contains_key(at)),
                    tr!(landscape.incompatible_slope_direction_existing_ramp)
                );
                continue;
            };
            let next = union.geometry(doc, scene, base)?;
            ensure!(
                q.edits.keys().all(|at| next.edits.contains_key(at)),
                tr!(landscape.ramp_direction_incompatible_existing)
            );
            shape = union;
            p = next;
            included.insert(i);
            changed = true;
        }
        if !changed {
            break;
        }
    }
    let mut touched = !included.is_empty();
    for (&at, &v) in &p.edits {
        let id = tile(scene, v.tile).with_context(|| tr!(landscape.invalid_ramp_id))?;
        let s = scene.palette.templates[&(id, 0)].cells[usize::from(v.sub)].unwrap();
        if s.slope == 0 {
            ensure!(
                value(doc, scene, at).level == v.level,
                tr!(landscape.heights_either_side_ramp_do_not)
            );
        }
        touched |= cliff(scene, value(doc, scene, at), at).is_some();
    }
    ensure!(touched, tr!(landscape.place_ramp_cliff_edge_existing_ramp));
    // A ramp replaces the flat water under its footprint cell by cell.
    // Normalize those cells for preflight while retaining the real heights
    // and occupancy. Shoreline templates still require complete replacement.
    let mut old_shore = BTreeSet::new();
    for i in included {
        let shape = old[i];
        let saved = shape.geometry(doc, scene, base)?;
        old_shore.extend(crate::shore_tools::ramp_shore_cells(
            doc,
            scene,
            &saved,
            shape.outward(),
        ));
    }
    let mut validation = doc.fork();
    for &at in p.edits.keys() {
        let old = value(doc, scene, at);
        if old_shore.contains(&at)
            || old.level == base && crate::shore_tools::flat_water(scene, old)
        {
            validation.set(
                Target::Terrain(at),
                Some(Value::Terrain(clear(scene, old, old.level)?)),
            )?;
        }
    }
    complete_replacement(&validation, scene, &mut p)?;
    // Admit only complete same-height endpoint TMPs for replacement here;
    // generic plateau authoring still protects existing entrances.
    for &at in p.edits.keys() {
        if let Some(e) = end_at(doc, scene, at) {
            ensure!(
                e.base == base,
                tr!(landscape.existing_ramp_different_base_height)
            );
            let old = value(doc, scene, at);
            if old == p.edits[&at] {
                continue;
            }
            validation.set(
                Target::Terrain(at),
                Some(Value::Terrain(clear(scene, old, old.level)?)),
            )?;
        }
    }
    cliff_tools::validate(&validation, scene, &p.edits, base, true)?;
    Ok(PreparedRamp {
        shape,
        plan: p,
        old_shore,
    })
}

pub(super) fn repair_shore(
    doc: &MapDocument,
    scene: &MapScene,
    start: Cell,
    base: u8,
) -> Result<Option<PlateauPlan>> {
    if end_at(doc, scene, start).is_none() && body_at(doc, scene, start).is_none() {
        return Ok(None);
    }
    for shape in recover(doc, scene, [start], base) {
        let plan = shape.geometry(doc, scene, base)?;
        if plan.edits.contains_key(&start) {
            let old_shore =
                crate::shore_tools::ramp_shore_cells(doc, scene, &plan, shape.outward());
            let already_coastal = !old_shore.is_empty();
            let mut plan = finish_shore(
                doc,
                scene,
                PreparedRamp {
                    shape,
                    plan,
                    old_shore,
                },
            )?;
            plan.edits.retain(|&at, v| value(doc, scene, at) != *v);
            if already_coastal || !plan.edits.is_empty() {
                return Ok(Some(plan));
            }
        }
    }
    Ok(None)
}

pub(super) fn finish_shore(
    doc: &MapDocument,
    scene: &MapScene,
    PreparedRamp {
        shape,
        mut plan,
        old_shore,
    }: PreparedRamp,
) -> Result<PlateauPlan> {
    crate::shore_tools::join_ramp(doc, scene, &mut plan, shape.outward(), old_shore)?;
    Ok(plan)
}
