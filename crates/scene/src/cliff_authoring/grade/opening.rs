use super::super::ramp_join::{Shape, StraightEnd, straight_end};
use super::*;

fn normal(direction: u8) -> usize {
    usize::from(direction.is_multiple_of(2))
}

fn wall_shape(scene: &MapScene, at: Cell, v: TerrainValue) -> Result<(Shape, u8)> {
    let (id, mut origin, base) = cliff(scene, v, at).with_context(|| blocked(at))?;
    let (piece, water) = crate::coastal_cliffs::piece(scene, id).unwrap();
    ensure!(
        !water && base <= cliff_tools::MAX_CLIFF_BASE,
        tr!(landscape.ramp_crossing)
    );
    let shape = if let Some(RampCorner { center, outward }) = outer_corner(piece, origin) {
        Shape::Corner {
            center,
            outward,
            extra: [0; 2],
        }
    } else if let Some(inner) = ramp_join::inner_from_piece(piece, origin, [0; 2]) {
        inner
    } else {
        let direction = match piece + 1 {
            5..=8 => 0,
            15..=18 => 1,
            23..=26 => 2,
            35..=38 => 3,
            _ => anyhow::bail!(tr!(landscape.ramp_crossing)),
        };
        let axis = normal(direction);
        origin[axis] = origin[axis]
            .checked_sub(if direction < 2 { 1 } else { 2 })
            .with_context(|| tr!(landscape.ramp_out_bounds))?;
        origin[1 - axis] = at[1 - axis]
            .checked_sub(3)
            .with_context(|| tr!(landscape.ramp_out_bounds))?;
        Shape::Straight {
            origin,
            direction,
            extra: 1,
        }
    };
    Ok((shape, base))
}

// A pair of perpendicular ends determines both the original corner and
// which side of it was raised, even after grading flattened the diagonal.
fn between(a: StraightEnd, b: StraightEnd) -> Option<Shape> {
    if a.base != b.base {
        return None;
    }
    let axis = normal(a.direction);
    if axis == normal(b.direction) {
        let (left, right) = if a.right { (b, a) } else { (a, b) };
        let extra = i32::from(right.origin[1 - axis]) - i32::from(left.origin[1 - axis]) - 3;
        return (!left.right
            && right.right
            && extra >= 0
            && left.direction == right.direction
            && left.origin[axis] == right.origin[axis])
            .then_some(Shape::Straight {
                origin: left.origin,
                direction: left.direction,
                extra,
            });
    }
    let arms = if axis == 1 { [a, b] } else { [b, a] };
    let outward = [0, 1].map(|i| if arms[1 - i].direction < 2 { 1 } else { -1 });
    let center = [0, 1].map(|i| arms[1 - i].origin[i] + if outward[i] < 0 { 3 } else { 0 });
    let inner = [0, 1].map(|i| arms[i].right == (outward[i] > 0));
    if inner[0] != inner[1] {
        return None;
    }
    let extra = [0, 1].map(|i| {
        let delta = i32::from(arms[i].origin[i]) - i32::from(center[i]);
        let nearest = if arms[i].right { delta } else { -delta - 2 };
        nearest - if inner[0] { 4 } else { 1 }
    });
    if extra.iter().any(|&n| n < 0) {
        return None;
    }
    Some(if inner[0] {
        Shape::Inner {
            center,
            outward,
            extra,
        }
    } else {
        Shape::Corner {
            center,
            outward,
            extra,
        }
    })
}

// Follow the contour halfway up the entrance, including its bend. The
// adjacent flat stretches of a graded ramp need not carry slope tile IDs.
fn saved_opening(
    doc: &MapDocument,
    scene: &MapScene,
    end: StraightEnd,
) -> Result<(Shape, PlateauPlan)> {
    ensure!(
        end.base <= cliff_tools::MAX_CLIFF_BASE,
        tr!(landscape.ramp_crossing)
    );
    let axis = normal(end.direction);
    let mut first = end.origin;
    first[axis] += if end.direction < 2 { 2 } else { 1 };
    first[1 - axis] = first[1 - axis]
        .checked_add_signed(if end.right { -1 } else { 3 })
        .with_context(|| tr!(landscape.ramp_out_bounds))?;
    let level = end.base + 2;
    let mut queue = VecDeque::from([first]);
    let mut seen = BTreeSet::new();
    while let Some(at) = queue.pop_front() {
        if !seen.insert(at) || !doc.contains_cell(at) {
            continue;
        }
        if let Some(heights) = ground(scene, value(doc, scene, at)) {
            if heights.iter().any(|&h| h < level) && heights.iter().any(|&h| h >= level) {
                queue.extend(crate::terrain_tools::neighbors(at));
            }
            continue;
        }
        let Some(shape) = straight_end(doc, scene, at).and_then(|other| between(end, other)) else {
            continue;
        };
        let saved = shape.geometry(doc, scene, end.base)?;
        if saved.edits.iter().all(|(&p, &expected)| {
            let actual = value(doc, scene, p);
            if ground(scene, expected).is_some() {
                ground(scene, actual).is_some()
            } else {
                actual == expected
            }
        }) {
            return Ok((shape, saved));
        }
    }
    anyhow::bail!(tr!(landscape.existing_ramp_bridgehead_template_incomplete))
}

// Each end has five fixed vertices along its four slope cells. Every
// vertex of the stroke must be able to reach all five, even diagonally.
// A normal slope moves one level per king move, a steep one per edge.
fn extents(run: &Run, axis: usize, origin: u16, positive: bool, base: u8) -> [i32; 2] {
    let mut left = i32::MAX;
    let mut right = i32::MIN;
    for &at in &run.strip {
        if (origin..origin + 4).contains(&at[axis]) {
            left = left.min(i32::from(at[1 - axis]));
            right = right.max(i32::from(at[1 - axis]) + 1);
        }
        for v in corners(at) {
            let height = run.height(v);
            for i in 0..=4 {
                let lip = base + if positive { 4 - i } else { i };
                let diff = u16::from(height.abs_diff(lip));
                let distance = v[axis].abs_diff(origin + u16::from(i));
                if distance >= diff {
                    continue;
                }
                let margin = i32::from(if run.steep { diff - distance } else { diff });
                let across = i32::from(v[1 - axis]);
                left = left.min(across - margin);
                right = right.max(across + margin);
            }
        }
    }
    [left, right]
}

fn fit(run: &Run, mut shape: Shape, base: u8) -> Result<Shape> {
    let inner = matches!(shape, Shape::Inner { .. });
    match &mut shape {
        Shape::Straight {
            origin,
            direction,
            extra,
        } => {
            let axis = normal(*direction);
            ensure!(
                axis == run.axis && (run.low[axis] > run.high[axis]) == (*direction < 2),
                tr!(landscape.ramp_crossing)
            );
            let [lo, hi] = extents(run, axis, origin[axis], *direction < 2, base);
            let start = i32::from(origin[1 - axis]) + 3;
            let left = lo.min(start);
            *extra = hi.max(start + *extra) - left;
            origin[1 - axis] =
                u16::try_from(left - 3).with_context(|| tr!(landscape.ramp_out_bounds))?;
        }
        Shape::Corner {
            center,
            outward,
            extra,
        }
        | Shape::Inner {
            center,
            outward,
            extra,
        } => {
            ensure!(
                (0..2).any(|i| (i32::from(run.low[i]) - i32::from(run.high[i])) * outward[i] > 0),
                tr!(landscape.ramp_crossing)
            );
            for arm in 0..2 {
                let axis = 1 - arm;
                let positive = outward[axis] > 0;
                let origin = center[axis]
                    .checked_sub(if positive { 0 } else { 3 })
                    .with_context(|| tr!(landscape.corner_ramp_out_bounds))?;
                let [lo, hi] = extents(run, axis, origin, positive, base);
                // The convex arms extend back from the crest. In a notch
                // they start beyond the four-cell diagonal and extend out.
                let right = (outward[arm] > 0) == inner;
                let c = i32::from(center[arm]);
                let distance = if right {
                    hi.saturating_sub(c + 1)
                } else {
                    c - lo
                };
                extra[arm] = extra[arm].max(distance.saturating_sub(if inner { 3 } else { 0 }));
            }
        }
    }
    Ok(shape)
}

#[derive(Default)]
struct Crossing {
    shape: Option<Shape>,
    base: Option<u8>,
    caps: BTreeSet<Cell>,
    body: BTreeSet<Cell>,
}

impl Crossing {
    fn include(&mut self, shape: Shape, base: u8) -> Result<()> {
        ensure!(
            self.base.is_none_or(|b| b == base),
            tr!(landscape.ramp_crossing)
        );
        self.base = Some(base);
        self.shape = Some(match self.shape {
            None => shape,
            Some(old) => old
                .union(shape)
                .with_context(|| tr!(landscape.ramp_crossing))?,
        });
        Ok(())
    }

    fn include_end(&mut self, doc: &MapDocument, scene: &MapScene, end: StraightEnd) -> Result<()> {
        let (shape, saved) = saved_opening(doc, scene, end)?;
        self.include(shape, end.base)?;
        for (cell, v) in saved.edits {
            if ground(scene, v).is_some() {
                self.body.insert(cell);
            } else {
                self.caps.insert(cell);
            }
        }
        Ok(())
    }
}

pub(super) fn opening(
    doc: &MapDocument,
    scene: &MapScene,
    run: &Run,
    shoulder: Option<StraightEnd>,
) -> Result<PlateauPlan> {
    let mut crossing = Crossing::default();
    if let Some(end) = shoulder {
        crossing.include_end(doc, scene, end)?;
    }
    // Identify the bend before combining any perpendicular wall segments.
    let mut walls = Vec::new();
    for &at in &run.strip {
        let v = value(doc, scene, at);
        if ground(scene, v).is_some() || crossing.caps.contains(&at) {
            continue;
        }
        if let Some(end) = straight_end(doc, scene, at) {
            crossing.include_end(doc, scene, end)?;
            continue;
        }
        let (shape, base) = wall_shape(scene, at, v)?;
        ensure!(
            base == run.base && run.rise == 4,
            tr!(landscape.ramp_crossing)
        );
        if matches!(shape, Shape::Straight { .. }) {
            walls.push(shape);
        } else {
            crossing.include(shape, base)?;
        }
    }
    for wall in walls {
        crossing.include(wall, run.base)?;
    }
    let Some(base) = crossing.base else {
        return Ok(PlateauPlan {
            edits: BTreeMap::new(),
            overlays: BTreeMap::new(),
            cliffs: vec![],
            interior: BTreeSet::new(),
            base: run.base,
        });
    };
    // Expand until every intersecting cap fits as a whole. Retain the old
    // body for blending, including adjustments made by earlier strokes.
    let mut plan = loop {
        let shape = fit(run, crossing.shape.unwrap(), base)?;
        crossing.shape = Some(shape);
        let p = shape.geometry(doc, scene, base)?;
        for &at in p.edits.keys() {
            if crossing.caps.contains(&at) {
                continue;
            }
            if let Some(end) = straight_end(doc, scene, at) {
                crossing.include_end(doc, scene, end)?;
            } else if matches!(shape, Shape::Straight { .. }) {
                let v = value(doc, scene, at);
                if cliff(scene, v, at).is_some() {
                    let (wall, tier) = wall_shape(scene, at, v)?;
                    if !matches!(wall, Shape::Straight { .. }) {
                        ensure!(
                            run.base == tier && run.rise == 4,
                            tr!(landscape.ramp_crossing)
                        );
                        crossing.include(wall, tier)?;
                    }
                }
            }
        }
        if crossing.shape == Some(shape) {
            break p;
        }
    };
    let Crossing {
        caps, body, shape, ..
    } = crossing;
    ensure!(
        caps.iter()
            .chain(&body)
            .all(|at| plan.edits.contains_key(at)),
        tr!(landscape.ramp_crossing)
    );
    plan.edits.retain(|at, _| !body.contains(at));
    plan.cliffs.retain(|s| !body.contains(&s.origin));
    for (&at, &v) in &plan.edits {
        let old = value(doc, scene, at);
        if !caps.contains(&at) && ground(scene, old).is_none() {
            let (wall, tier) = wall_shape(scene, at, old)?;
            ensure!(
                tier == base && shape.unwrap().union(wall).is_some(),
                tr!(landscape.ramp_crossing)
            );
        }
        if ground(scene, v).is_none() {
            let id = tile(scene, v.tile).unwrap();
            let c = scene.palette.templates[&(id, 0)].cells[usize::from(v.sub)].unwrap();
            ensure!(
                c.slope != 0 || old.level == v.level,
                tr!(landscape.heights_either_side_ramp_do_not)
            );
        }
    }
    complete_replacement(doc, scene, &mut plan)?;
    let mut validation = doc.fork();
    for at in caps {
        let old = value(doc, scene, at);
        if plan.edits.get(&at).is_some_and(|&v| v != old) {
            validation.set(
                Target::Terrain(at),
                Some(Value::Terrain(clear(scene, old, old.level)?)),
            )?;
        }
    }
    cliff_tools::validate(&validation, scene, &plan.edits, base, true)?;
    plan.base = run.base;
    Ok(plan)
}
