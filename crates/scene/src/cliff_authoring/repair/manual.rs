//! Rebuild misplaced straight stamps as a finite native cliff edge.
use super::*;
type Identity = (u16, Cell, u8);

fn component(
    doc: &MapDocument,
    scene: &MapScene,
    seed: Identity,
    visited: &mut BTreeSet<Identity>,
) -> Result<BTreeSet<Identity>> {
    let mut found = BTreeSet::new();
    let mut queue = VecDeque::from([seed]);
    while let Some(s @ (id, origin, base)) = queue.pop_front() {
        if !visited.insert(s) {
            continue;
        }
        found.insert(s);
        let cells: BTreeSet<_> = stamp_clipped(doc, scene, id, origin, base)?
            .into_keys()
            .collect();
        for at in neighborhood(doc, &cells, 2) {
            if let Some(other) = cliff(scene, value(doc, scene, at), at)
                .filter(|other| other.2 == base && !visited.contains(other))
            {
                queue.push_back(other);
            }
        }
    }
    Ok(found)
}

pub(super) fn repair(
    doc: &MapDocument,
    scene: &MapScene,
    selection: &BTreeSet<Cell>,
    stamps: &BTreeSet<Identity>,
    plan: &mut PlateauPlan,
) -> Result<BTreeSet<Identity>> {
    let mut handled = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for &seed in stamps {
        if visited.contains(&seed) {
            continue;
        }
        let run = component(doc, scene, seed, &mut visited)?;
        let base = seed.2;
        let mut family = None;
        let mut anchors = BTreeSet::new();
        let mut owned = BTreeSet::new();
        let mut compatible = true;
        for &(tile, origin, _) in &run {
            let s = CliffStamp { tile, origin, base };
            let halves = crate::cliff_variants::narrow_halves(scene, &s)
                .map_or_else(|| vec![s], |halves| halves.into());
            for anchor in halves {
                let Some((index, false)) = crate::coastal_cliffs::piece(scene, anchor.tile) else {
                    compatible = false;
                    break;
                };
                if !matches!(index + 1, 8 | 18 | 26 | 38)
                    || family.is_some_and(|tile| tile != anchor.tile)
                {
                    compatible = false;
                    break;
                }
                family = Some(anchor.tile);
                anchors.insert(anchor.origin);
            }
            for (at, expected) in stamp_clipped(doc, scene, tile, origin, base)? {
                let old = value(doc, scene, at);
                if old.tile == expected.tile && old.sub == expected.sub {
                    owned.insert(at);
                }
            }
        }
        if !compatible || anchors.len() < 3 {
            continue;
        }
        let tile = family.unwrap();
        let span = |axis: usize| {
            anchors.iter().map(|at| at[axis]).max().unwrap()
                - anchors.iter().map(|at| at[axis]).min().unwrap()
        };
        let major = usize::from(span(1) > span(0));
        let minor = 1 - major;
        let span = span(major);
        let mut ordered: Vec<_> = anchors.into_iter().collect();
        ordered.sort_unstable_by_key(|at| (at[major], at[minor]));
        let (first, last) = (ordered[0], *ordered.last().unwrap());
        let delta = i32::from(last[minor]) - i32::from(first[minor]);
        // Correctly aligned native straights go through the ordinary gap
        // repair. Only a monotone misplaced run needs its joins recompiled.
        if span < 4
            || delta == 0
            || ordered.windows(2).any(|p| {
                let along = p[1][major] - p[0][major];
                let across = i32::from(p[1][minor]) - i32::from(p[0][minor]);
                along == 0 || along > 4 || across != 0 && across.signum() != delta.signum()
            })
            || ordered.iter().any(|at| {
                let along = i64::from(at[major]) - i64::from(first[major]);
                let across = i64::from(at[minor]) - i64::from(first[minor]);
                (across * i64::from(span) - i64::from(delta) * along).abs()
                    > i64::from(span) * 3 / 2
            })
        {
            continue;
        }

        // A filled plateau supplies real high ground and must retain its
        // original boundary. This path applies only to open hand assembly.
        if neighborhood(doc, &owned, 1).iter().any(|&at| {
            let v = value(doc, scene, at);
            cliff(scene, v, at).is_none() && v.level == base + 4
        }) {
            continue;
        }
        let normal = match crate::coastal_cliffs::piece(scene, tile).unwrap().0 + 1 {
            8 => (0, -1),
            18 => (-1, 0),
            26 => (0, 1),
            38 => (1, 0),
            _ => unreachable!(),
        };
        let Some(start) = offset(first, normal.0, normal.1) else {
            continue;
        };
        let Some(end) = offset(last, normal.0, normal.1) else {
            continue;
        };
        let mut cleared = doc.fork();
        for &at in &owned {
            cleared.set(
                ra2_map_document::document::Target::Terrain(at),
                Some(ra2_map_document::document::Value::Terrain(clear(
                    scene,
                    value(doc, scene, at),
                    base,
                )?)),
            )?;
        }
        let cross = (i32::from(last[0]) - i32::from(first[0])) * normal.1
            - (i32::from(last[1]) - i32::from(first[1])) * normal.0;
        let rebuilt = super::super::polyline(&cleared, scene, &[start, end], base, cross < 0)?;
        let mut edits = rebuilt.edits;
        for &at in &owned {
            edits
                .entry(at)
                .or_insert(clear(scene, value(doc, scene, at), base)?);
        }
        edits.retain(|&at, v| *v != value(doc, scene, at));
        if !edits.keys().any(|at| selection.contains(at)) {
            continue;
        }
        for (&at, &v) in &edits {
            let old = value(doc, scene, at);
            ensure!(
                old == v || !protected(scene, old),
                tr!(
                    landscape.ramp_bridgehead_occupies_x_y_cliff,
                    x = at[0],
                    y = at[1]
                )
            );
            ensure!(
                owned.contains(&at) || cliff(scene, old, at).is_none(),
                tr!(landscape.cliff_occupied_no_change, x = at[0], y = at[1])
            );
            ensure!(
                plan.edits.get(&at).is_none_or(|&old| old == v),
                tr!(
                    landscape.repair_templates_conflict_x_y,
                    x = at[0],
                    y = at[1]
                )
            );
        }
        cliff_tools::validate(doc, scene, &edits, base, true)?;
        plan.edits.extend(edits);
        plan.cliffs.extend(rebuilt.cliffs);
        handled.extend(run);
    }
    Ok(handled)
}
