//! A concave corner drains into the notch. The diagonal cells have one
//! low vertex and meet two perpendicular runs of stock straight slopes.
use super::*;

pub(in crate::cliff_authoring) fn from_piece(
    piece: u16,
    origin: Cell,
    extra: [i32; 2],
) -> Option<Shape> {
    let outward = match piece + 1 {
        9..=11 | 34 => [1, 1],
        31..=33 => [-1, -1],
        39 => [-1, 1],
        40 => [1, -1],
        _ => return None,
    };
    let center = offset(origin, -outward[0], -outward[1])?;
    Some(Shape::Inner {
        center,
        outward,
        extra,
    })
}

pub(super) fn pick(
    doc: &MapDocument,
    scene: &MapScene,
    start: Cell,
    end: Cell,
    base: u8,
) -> Option<Shape> {
    let extra = [0, 1].map(|i| i32::from(start[i].abs_diff(end[i]).div_ceil(2)) * 2);
    if let Some((id, origin, tier)) = cliff(scene, value(doc, scene, start), start)
        && tier == base
    {
        return from_piece(crate::coastal_cliffs::piece(scene, id)?.0, origin, extra);
    }
    if body_at(doc, scene, start).is_none() && end_at(doc, scene, start).is_none() {
        return None;
    }
    for shape in super::recover(doc, scene, [start], base) {
        if let Shape::Inner {
            center,
            outward,
            extra: old,
        } = shape
            && shape
                .geometry(doc, scene, base)
                .ok()?
                .edits
                .contains_key(&start)
        {
            return Some(Shape::Inner {
                center,
                outward,
                extra: [0, 1].map(|i| old[i] + extra[i]),
            });
        }
    }
    None
}

// Offsets of the first end piece on each arm relative to the top diagonal.
// The north and west pairs have a second, sparse end piece.
fn caps([ox, oy]: [i32; 2]) -> [(u16, [i32; 2]); 2] {
    let x = if ox > 0 { 4 } else { -6 };
    let y = if oy > 0 { 4 } else { -6 };
    match (ox, oy) {
        (1, 1) => [(1, [x, 0]), (2, [0, y])],
        (-1, 1) => [(0, [x, 0]), (8, [-3, y])],
        (1, -1) => [(5, [x, -3]), (3, [0, y])],
        _ => [(4, [x, -3]), (7, [-3, y])],
    }
}

const OUTWARD: [[i32; 2]; 4] = [[-1, -1], [1, -1], [1, 1], [-1, 1]];

pub(super) fn recover(
    center: Cell,
    slope: u16,
    ends: &BTreeMap<(u16, Cell), End>,
    accept: &mut impl FnMut(Shape),
) {
    let outward = OUTWARD[usize::from(slope - 9)];
    let caps = caps(outward);
    let [xs, ys] = [0, 1].map(|axis| {
        let (index, delta) = caps[axis];
        let normal = 1 - axis;
        ends.values()
            .filter(move |e| {
                e.index == index
                    && i32::from(e.origin[normal]) == i32::from(center[normal]) + delta[normal]
            })
            .filter_map(move |e| {
                let n = (i32::from(e.origin[axis]) - i32::from(center[axis]) - delta[axis])
                    * outward[axis];
                (n >= 0).then_some(n)
            })
    });
    for x in xs {
        for y in ys.clone() {
            accept(Shape::Inner {
                center,
                outward,
                extra: [x, y],
            });
        }
    }
}

pub(super) fn geometry(
    doc: &MapDocument,
    scene: &MapScene,
    center: Cell,
    outward: [i32; 2],
    extra: [i32; 2],
    base: u8,
) -> Result<PlateauPlan> {
    let ids = scene
        .palette
        .tile_ids
        .with_context(|| tr!(landscape.missing_terrain_configuration))?;
    let ends = u16::try_from(ids.slope_set_pieces)
        .ok()
        .or(ids.cliffs.cliff_ramps)
        .with_context(|| tr!(landscape.theater_no_plateau_ramp_end_pieces))?;
    let ramps = u16::try_from(ids.ramp_base)
        .with_context(|| tr!(landscape.theater_no_corner_slope_template))?;
    let mut edits = BTreeMap::new();
    let mut cliffs = Vec::new();
    let mut add = |id, x, y, level| -> Result<()> {
        let origin = offset(center, x, y).with_context(|| tr!(landscape.corner_ramp_out_bounds))?;
        for (at, v) in stamp(doc, scene, id, origin, level)? {
            ensure!(
                edits.insert(at, v).is_none(),
                tr!(landscape.corner_ramp_templates_overlap)
            );
        }
        cliffs.push(cliff_tools::CliffStamp {
            tile: id,
            origin,
            base: level,
        });
        Ok(())
    };
    for (axis, (index, mut delta)) in caps(outward).into_iter().enumerate() {
        delta[axis] += outward[axis] * extra[axis];
        let id = ends
            .checked_add(index)
            .with_context(|| tr!(landscape.ramp_id_overflow))?;
        let [x, y] = delta;
        add(id, x, y, base)?;
        if index == 5 || index == 8 {
            let id = id
                .checked_add(1)
                .with_context(|| tr!(landscape.ramp_id_overflow))?;
            let [dx, dy] = if index == 5 { [1, 2] } else { [2, 1] };
            add(id, x + dx, y + dy, base)?;
        }
    }
    let [ox, oy] = outward;
    let diagonal = OUTWARD.iter().position(|&o| o == outward).unwrap() as u16 + 9;
    let slopes = [
        diagonal,
        if oy < 0 { 2 } else { 4 },
        if ox < 0 { 1 } else { 3 },
    ];
    for slope in slopes {
        let id = ramps
            .checked_add(slope - 1)
            .with_context(|| tr!(landscape.slope_id_overflow))?;
        let t = scene
            .palette
            .templates
            .get(&(id, 0))
            .with_context(|| tr!(landscape.missing_corner_slope_template))?;
        ensure!(
            t.width == 1
                && t.cells.len() == 1
                && t.cells[0].is_some_and(|s| s.height == 0 && u16::from(s.slope) == slope),
            tr!(landscape.corner_ramps_require_standard_single_cell)
        );
    }
    for k in 0..4 {
        let level = base + 3 - k as u8;
        add(ramps + (diagonal - 1), ox * k, oy * k, level)?;
        for axis in 0..2 {
            for j in k + 1..=3 + extra[axis] {
                let mut at = [ox * k, oy * k];
                at[axis] = outward[axis] * j;
                add(ramps + (slopes[axis + 1] - 1), at[0], at[1], level)?;
            }
        }
    }
    Ok(PlateauPlan {
        edits,
        cliffs,
        base,
        interior: BTreeSet::new(),
        overlays: BTreeMap::new(),
    })
}
