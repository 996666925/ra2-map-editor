//! Infer a local binary high side from surviving TMP boundaries, not heights.
//! The min cut joins gaps while keeping existing high/low rim constraints.
use super::*;

#[derive(Clone, Copy)]
struct Edge {
    to: usize,
    reverse: usize,
    capacity: i32,
}

struct Cut {
    edges: Vec<Vec<Edge>>,
    level: Vec<i32>,
    next: Vec<usize>,
}
impl Cut {
    fn new(n: usize) -> Self {
        Self {
            edges: vec![vec![]; n],
            level: vec![0; n],
            next: vec![0; n],
        }
    }
    fn edge(&mut self, a: usize, b: usize, capacity: i32) {
        let (ar, br) = (self.edges[a].len(), self.edges[b].len());
        self.edges[a].push(Edge {
            to: b,
            reverse: br,
            capacity,
        });
        self.edges[b].push(Edge {
            to: a,
            reverse: ar,
            capacity: 0,
        });
    }
    fn send(&mut self, at: usize, sink: usize, limit: i32) -> i32 {
        if at == sink {
            return limit;
        }
        while self.next[at] < self.edges[at].len() {
            let i = self.next[at];
            let e = self.edges[at][i];
            if e.capacity > 0 && self.level[e.to] == self.level[at] + 1 {
                let sent = self.send(e.to, sink, limit.min(e.capacity));
                if sent > 0 {
                    self.edges[at][i].capacity -= sent;
                    self.edges[e.to][e.reverse].capacity += sent;
                    return sent;
                }
            }
            self.next[at] += 1;
        }
        0
    }
    fn source_side(&mut self, source: usize, sink: usize) -> Vec<bool> {
        loop {
            self.level.fill(-1);
            self.level[source] = 0;
            let mut queue = VecDeque::from([source]);
            while let Some(at) = queue.pop_front() {
                for e in &self.edges[at] {
                    if e.capacity > 0 && self.level[e.to] < 0 {
                        self.level[e.to] = self.level[at] + 1;
                        queue.push_back(e.to);
                    }
                }
            }
            if self.level[sink] < 0 {
                break;
            }
            self.next.fill(0);
            while self.send(source, sink, i32::MAX) != 0 {}
        }
        self.level.iter().map(|&level| level >= 0).collect()
    }
}

fn normals(scene: &MapScene, s: &CliffStamp) -> BTreeSet<(i32, i32)> {
    let halves = crate::cliff_variants::narrow_halves(scene, s);
    halves
        .as_ref()
        .map_or(std::slice::from_ref(s), |h| h.as_slice())
        .iter()
        .flat_map(|s| {
            cliff_rim(scene, s.tile, s.origin, s.base).map(|at| {
                (
                    i32::from(at[0]) - i32::from(s.origin[0]),
                    i32::from(at[1]) - i32::from(s.origin[1]),
                )
            })
        })
        .collect()
}

pub(super) fn repair(
    doc: &MapDocument,
    scene: &MapScene,
    selection: &BTreeSet<Cell>,
    zone: &BTreeSet<Cell>,
    stamps: &BTreeSet<(u16, Cell, u8)>,
    base: u8,
    plan: &mut PlateauPlan,
) -> Result<()> {
    let mut facings = BTreeSet::new();
    let mut planes = BTreeMap::<(i32, i32, i32), usize>::new();
    let mut rim_low = BTreeSet::new();
    let mut rim_high = BTreeSet::new();
    let mut low = BTreeSet::new();
    let mut high = BTreeSet::new();
    let mut existing = BTreeSet::new();
    let mut owners = Vec::new();
    let mut fixed = BTreeMap::new();
    for &(tile, origin, b) in stamps {
        if b != base {
            continue;
        }
        let cells = stamp_clipped(doc, scene, tile, origin, base)?;
        if cells.iter().any(|(&at, &v)| value(doc, scene, at) != v) {
            continue;
        }
        fixed.insert(origin, tile);
        existing.extend(cells.keys().copied());
        owners.push(cells.keys().copied().collect::<BTreeSet<_>>());
        let s = CliffStamp { tile, origin, base };
        let halves = crate::cliff_variants::narrow_halves(scene, &s);
        let second = halves.as_ref().map(|s| s[1].origin);
        facings.extend(normals(scene, &s));
        low.extend(std::iter::once(origin).chain(second));
        let rim: Vec<_> = cliff_rim(scene, tile, origin, base).collect();
        high.extend(rim.iter().copied());
        rim_low.extend(std::iter::once(origin).chain(second));
        rim_high.extend(rim.iter().copied());
        let index = crate::coastal_cliffs::piece(scene, tile).unwrap().0 + 1;
        let normal = match index {
            5..=8 => Some((0, -1)),
            15..=18 => Some((-1, 0)),
            23..=26 => Some((0, 1)),
            35..=38 => Some((1, 0)),
            1..=4 | 39 => Some((1, -1)),
            9..=14 | 34 => Some((-1, -1)),
            19..=22 | 40 => Some((-1, 1)),
            27..=33 => Some((1, 1)),
            _ => None,
        };
        if let Some((nx, ny)) = normal {
            for at in std::iter::once(origin).chain(second) {
                *planes
                    .entry((
                        nx,
                        ny,
                        nx * i32::from(at[0])
                            + ny * i32::from(at[1])
                            + i32::from(matches!(index, 2 | 12..=14 | 22 | 27..=30)),
                    ))
                    .or_default() += 1;
            }
        }
    }
    if owners.len() < 2 || high.is_empty() {
        return Ok(());
    }
    // Continue two established arms through an erased bend. Perimeter alone
    // prefers a bevel and can leave the original corner footprint unfilled.
    // Use a half-plane join only when it agrees with every surviving rim.
    let mut ranked: Vec<_> = planes
        .into_iter()
        .filter(|(_, count)| *count >= 3)
        .collect();
    ranked.sort_unstable_by_key(|&(plane, count)| (std::cmp::Reverse(count), plane));
    let mut corner = None;
    if let Some(&((nx, ny, c), _)) = ranked.first() {
        if let Some(&((mx, my, d), _)) = ranked.iter().find(|&&((mx, my, _), _)| nx * my != ny * mx)
        {
            let side = |at: Cell, union: bool| {
                let a = nx * i32::from(at[0]) + ny * i32::from(at[1]) > c;
                let b = mx * i32::from(at[0]) + my * i32::from(at[1]) > d;
                if union { a || b } else { a && b }
            };
            for union in [false, true] {
                if rim_low.iter().all(|&at| !side(at, union))
                    && rim_high.iter().all(|&at| side(at, union))
                {
                    corner = Some((nx, ny, c, mx, my, d, union));
                    break;
                }
            }
        }
    }
    // An open edge's high side continues beyond the brush. Without these
    // virtual continuations a finite min cut wraps around raised cliff lips,
    // and a second stroke adds a return wall behind an already sound line.
    let signs = [0, 1].map(|axis| {
        let negative = facings.iter().any(|&(x, y)| [x, y][axis] < 0);
        let positive = facings.iter().any(|&(x, y)| [x, y][axis] > 0);
        match (negative, positive) {
            (true, true) => None,
            (true, false) => Some(-1),
            (false, true) => Some(1),
            _ => Some(0),
        }
    });
    if corner.is_none()
        && let [Some(dx), Some(dy)] = signs
    {
        for (seeds, blocked, direction) in [(&rim_high, &rim_low, 1), (&rim_low, &rim_high, -1)] {
            let mut queue: VecDeque<_> = seeds.iter().copied().collect();
            let mut extended = seeds.clone();
            while let Some(at) = queue.pop_front() {
                for (x, y) in [(dx * direction, 0), (0, dy * direction)]
                    .into_iter()
                    .filter(|&(x, y)| x != 0 || y != 0)
                {
                    if let Some(p) =
                        offset(at, x, y).filter(|p| zone.contains(p) && !blocked.contains(p))
                    {
                        if extended.insert(p) {
                            queue.push_back(p);
                        }
                    }
                }
            }
            if direction == 1 {
                high.extend(extended);
            } else {
                low.extend(extended);
            }
        }
    }
    let points: Vec<_> = zone.iter().copied().collect();
    let indices: BTreeMap<_, _> = points.iter().enumerate().map(|(i, &at)| (at, i)).collect();
    let (source, sink) = (points.len(), points.len() + 1);
    let mut cut = Cut::new(points.len() + 2);
    let infinite = (points.len() as i32) * 32 + 1;
    for (i, &at) in points.iter().enumerate() {
        if high.contains(&at) && !low.contains(&at) {
            cut.edge(source, i, infinite);
        }
        if low.contains(&at) && !high.contains(&at) {
            cut.edge(i, sink, infinite);
        }
        if let Some((nx, ny, c, mx, my, d, union)) = corner {
            let a = nx * i32::from(at[0]) + ny * i32::from(at[1]) > c;
            let b = mx * i32::from(at[0]) + my * i32::from(at[1]) > d;
            if if union { a || b } else { a && b } {
                cut.edge(source, i, infinite);
            } else {
                cut.edge(i, sink, infinite);
            }
        }
        for (dx, dy) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
            if let Some(&j) = offset(at, dx, dy).and_then(|p| indices.get(&p)) {
                let weight = if dx != 0 && dy != 0 { 3 } else { 4 };
                cut.edge(i, j, weight);
                cut.edge(j, i, weight);
            }
        }
    }
    let side = cut.source_side(source, sink);
    let core: BTreeSet<_> = points
        .into_iter()
        .enumerate()
        .filter_map(|(i, at)| side[i].then_some(at))
        .collect();
    if core.is_empty() {
        return Ok(());
    }
    // Inferred masks can be ambiguous near an already closed contour or a
    // clipped brush boundary. Such a mask must not cancel deterministic
    // subtile/straight repairs or the actual-height fallback.
    let Ok(mut generated) = cliff_tools::repair_geometry(doc, scene, core, base, zone, &fixed)
    else {
        return Ok(());
    };
    crate::coastal_cliffs::adapt(doc, scene, &mut generated)?;
    let mut candidates = Vec::new();
    for s in generated.cliffs {
        // A missing join faces the same high side as its surviving arms.
        // Opposite-facing patches are return walls around TMP lips, not gaps.
        if normals(scene, &s).iter().any(|&(x, y)| {
            [x, y]
                .into_iter()
                .zip(signs)
                .any(|(d, sign)| d != 0 && sign.is_some_and(|sign| d.signum() != sign))
        }) {
            continue;
        }
        let cells = stamp_clipped(doc, scene, s.tile, s.origin, base)?;
        if !cells.keys().any(|at| selection.contains(at))
            || cells
                .keys()
                .any(|at| existing.contains(at) || plan.edits.contains_key(at))
        {
            continue;
        }
        candidates.push((s, cells));
    }
    // A repair must connect two separate local contacts. A lone free endpoint
    // is not a gap and must not grow a return face under the brush.
    while let Some(first) = candidates.pop() {
        let mut patch = vec![first];
        let mut patch_cells: BTreeSet<_> = patch[0].1.keys().copied().collect();
        loop {
            let near = neighborhood(doc, &patch_cells, 1);
            let mut changed = false;
            let mut i = 0;
            while i < candidates.len() {
                if candidates[i].1.keys().any(|at| near.contains(at)) {
                    let next = candidates.swap_remove(i);
                    patch_cells.extend(next.1.keys().copied());
                    patch.push(next);
                    changed = true;
                } else {
                    i += 1;
                }
            }
            if !changed {
                break;
            }
        }
        let near = neighborhood(doc, &patch_cells, 1);
        let mut contacts: Vec<_> = owners
            .iter()
            .filter(|cells| cells.iter().any(|at| near.contains(at)))
            .cloned()
            .collect();
        let mut groups = 0;
        while let Some(mut group) = contacts.pop() {
            groups += 1;
            loop {
                let near: BTreeSet<_> = group
                    .iter()
                    .copied()
                    .chain(
                        group
                            .iter()
                            .flat_map(|&at| crate::terrain_tools::neighbors(at)),
                    )
                    .collect();
                let mut changed = false;
                let mut i = 0;
                while i < contacts.len() {
                    if contacts[i].iter().any(|at| near.contains(at)) {
                        group.extend(contacts.swap_remove(i));
                        changed = true;
                    } else {
                        i += 1;
                    }
                }
                if !changed {
                    break;
                }
            }
        }
        if groups >= 2 {
            for (s, cells) in patch {
                add(doc, scene, plan, s, cells)?;
            }
        }
    }
    Ok(())
}
