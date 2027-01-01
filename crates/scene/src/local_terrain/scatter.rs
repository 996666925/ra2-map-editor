//! Separate random streams keep a layer stable when later layers change.
use super::*;

fn mix(mut value: u64) -> u64 {
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

pub(super) fn at(seed: u64, cell: Cell, stream: u64) -> u64 {
    mix(seed
        ^ u64::from(cell[0]).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ u64::from(cell[1]).rotate_left(29)
        ^ stream.wrapping_mul(0xd6e8_feb8_6659_fd93))
}

fn unit(seed: u64, x: i32, y: i32, stream: u64) -> f64 {
    let x = x.rem_euclid(i32::from(u16::MAX)) as u16;
    let y = y.rem_euclid(i32::from(u16::MAX)) as u16;
    (at(seed, [x, y], stream) >> 11) as f64 / (1_u64 << 53) as f64
}

fn warp(seed: u64, x: f64, y: f64, stream: u64) -> f64 {
    let smooth = |t: f64| t * t * (3. - 2. * t);
    let (a, b) = (x.floor() as i32, y.floor() as i32);
    let (u, v) = (smooth(x - x.floor()), smooth(y - y.floor()));
    let row = |j| unit(seed, a, j, stream) * (1. - u) + unit(seed, a + 1, j, stream) * u;
    row(b) * (1. - v) + row(b + 1) * v - 0.5
}

/// Return a value shared by a Worley cell and its proximity to a boundary.
fn region(seed: u64, x: f64, y: f64, stream: u64) -> (f64, f64) {
    let (a, b) = (x.floor() as i32, y.floor() as i32);
    let (mut nearest, mut second, mut value) = (f64::INFINITY, f64::INFINITY, 0.);
    for i in a - 1..=a + 1 {
        for j in b - 1..=b + 1 {
            let dx = x - f64::from(i) - unit(seed, i, j, stream);
            let dy = y - f64::from(j) - unit(seed, i, j, stream + 1);
            let distance = dx * dx + dy * dy;
            if distance < nearest {
                second = nearest;
                nearest = distance;
                value = unit(seed, i, j, stream + 2);
            } else {
                second = second.min(distance);
            }
        }
    }
    (value, nearest / second.max(f64::EPSILON))
}

fn patch(seed: u64, cell: Cell, scale: u8) -> f64 {
    let (x, y) = (f64::from(cell[0]), f64::from(cell[1]));
    let spacing = f64::from(scale) / 10.;
    let warp_scale = (spacing * 0.35).max(3.);
    let offset = |stream| warp(seed, x / warp_scale, y / warp_scale, stream) * 1.2;
    let (coarse, edge) = region(seed, x / spacing + offset(20), y / spacing + offset(21), 22);
    let r = unit(seed, i32::from(cell[0]), i32::from(cell[1]), 25);
    if edge > 0.7 && r < (edge - 0.7) / 0.3 {
        let detail = (spacing * 0.3).min(2.);
        region(seed, x / detail, y / detail, 26).0
    } else if r > 0.995 {
        unit(seed, i32::from(cell[0]), i32::from(cell[1]), 29)
    } else {
        coarse
    }
}

/// Half-open intervals. Below 100% the tail is empty, above 100% the
/// probabilities become relative weights. Each item within a group is equally likely.
pub(super) struct Distribution<T> {
    groups: Vec<(u32, Vec<T>)>,
    total: u32,
}

impl<T> Distribution<T> {
    pub(super) fn build<'a, I>(
        groups: &'a [Group<I>],
        mut resolve: impl FnMut(&'a Group<I>) -> Result<Vec<T>>,
    ) -> Result<Self> {
        let mut total = 0;
        let mut table = Vec::new();
        for group in groups.iter().filter(|g| g.chance > 0) {
            let items = resolve(group)?;
            ensure!(
                !items.is_empty(),
                tr!(terrain.local_generator_invalid_settings)
            );
            total += group.chance;
            table.push((total, items));
        }
        Ok(Self {
            groups: table,
            total: total.max(FULL),
        })
    }

    fn pick(&self, draw: u32, item: u64) -> Option<&T> {
        let (_, items) = self.groups.iter().find(|(limit, _)| draw < *limit)?;
        Some(&items[item as usize % items.len()])
    }

    fn random(&self, seed: u64, cell: Cell, stream: u64) -> Option<&T> {
        self.pick(
            (at(seed, cell, stream) % u64::from(self.total)) as u32,
            at(seed, cell, stream + 1),
        )
    }

    // Rank the spatial field so even a small selection gets the requested
    // proportions without depending on the noise's value distribution.
    pub(super) fn patches(
        &self,
        eligible: &BTreeMap<Cell, TerrainValue>,
        seed: u64,
        scale: u8,
    ) -> Vec<(Cell, &T)> {
        if self.groups.is_empty() {
            return Vec::new();
        }
        let mut ranked: Vec<_> = eligible
            .keys()
            .map(|&cell| (patch(seed, cell, scale), at(seed, cell, 30), cell))
            .collect();
        ranked.sort_unstable_by(|(a, h, left), (b, k, right)| {
            b.total_cmp(a)
                .then_with(|| h.cmp(k))
                .then_with(|| left.cmp(right))
        });
        ranked
            .into_iter()
            .enumerate()
            .filter_map(|(rank, (_, _, cell))| {
                let draw = ((2 * rank as u64 + 1) * u64::from(self.total)
                    / (2 * eligible.len() as u64)) as u32;
                self.pick(draw, at(seed, cell, 3)).map(|item| (cell, item))
            })
            .collect()
    }
}

fn spaced(chosen: &BTreeSet<Cell>, [x, y]: Cell, spacing: u8) -> bool {
    let radius = u16::from(spacing) - 1;
    (x.saturating_sub(radius)..=x.saturating_add(radius)).all(|col| {
        chosen
            .range([col, y.saturating_sub(radius)]..=[col, y.saturating_add(radius)])
            .next()
            .is_none()
    })
}

struct Overlay {
    id: u16,
    frames: Vec<u8>,
}

fn overlays(doc: &MapDocument, scene: &MapScene, config: &Config) -> Result<Distribution<Overlay>> {
    Distribution::build(&config.overlays, |group| {
        let requested = group.numbers::<u8>()?;
        group
            .items
            .iter()
            .map(|name| {
                let missing =
                    || anyhow::anyhow!(tr!(terrain.local_generator_missing_asset, id = name));
                let index = scene
                    .catalog
                    .overlays
                    .iter()
                    .position(|id| id == name && !id.is_empty())
                    .filter(|&i| i < doc.base.overlay_type_limit())
                    .ok_or_else(missing)?;
                let mut frames: Vec<_> = scene
                    .sprites
                    .overlay_frames
                    .keys()
                    .filter_map(|(id, frame)| {
                        (id == name && (requested.is_empty() || requested.contains(frame)))
                            .then_some(*frame)
                    })
                    .collect();
                frames.sort_unstable();
                for &frame in &requested {
                    ensure!(
                        frames.contains(&frame),
                        tr!(terrain.local_generator_bad_frame, id = name, frame = frame)
                    );
                }
                if frames.is_empty() {
                    // No explicit frame and no decoded art. Keep the cell-marker fallback.
                    frames.push(0);
                }
                Ok(Overlay {
                    id: index as u16,
                    frames,
                })
            })
            .collect()
    })
}

fn objects<'a, T>(
    scene: &MapScene,
    section: &str,
    groups: &'a [Group<String>],
    info: impl Fn(&'a str) -> Result<T>,
) -> Result<Distribution<T>> {
    Distribution::build(groups, |group| {
        group
            .items
            .iter()
            .map(|id| {
                ensure!(
                    scene
                        .catalog
                        .object_types
                        .get(section)
                        .is_some_and(|types| types.contains(id)),
                    tr!(terrain.local_generator_missing_asset, id = id)
                );
                info(id)
            })
            .collect()
    })
}

pub(super) fn populate(
    doc: &MapDocument,
    scene: &MapScene,
    eligible: &BTreeMap<Cell, TerrainValue>,
    config: &Config,
    seed: u64,
    plan: &mut Plan,
) -> Result<()> {
    let overlays = overlays(doc, scene, config)?;
    let terrain = objects(scene, "Terrain", &config.terrain, Ok)?;
    let smudges = objects(scene, "Smudge", &config.smudges, |id| {
        Ok((id, smudge_size(scene, id)?))
    })?;
    let mut occupied = BTreeSet::new();
    // Give overlays (including rocks) priority over trees.
    for &cell in eligible.keys() {
        if let Some(overlay) = overlays.random(seed, cell, 7) {
            let data = overlay.frames[at(seed, cell, 9) as usize % overlay.frames.len()];
            plan.overlays.push((cell, overlay.id, data));
            occupied.insert(cell);
        }
    }
    let mut candidates: Vec<_> = if config.clusters {
        terrain.patches(eligible, mix(seed), config.scale)
    } else {
        eligible
            .keys()
            .filter_map(|&cell| terrain.random(seed, cell, 4).map(|id| (cell, id)))
            .collect()
    };
    candidates.sort_unstable_by_key(|&(cell, _)| (at(seed, cell, 6), cell));
    let mut records = Vec::new();
    let mut trees = BTreeSet::new();
    for (cell, kind) in candidates {
        if !occupied.contains(&cell) && spaced(&trees, cell, config.spacing) {
            occupied.insert(cell);
            trees.insert(cell);
            records.push(doc.object_template("Terrain", cell, "Neutral", kind)?);
        }
    }
    let mut decals: Vec<_> = eligible
        .keys()
        .filter_map(|&cell| smudges.random(seed, cell, 10).map(|item| (cell, item)))
        .collect();
    decals.sort_unstable_by_key(|&(cell, _)| (at(seed, cell, 12), cell));
    for (cell, (kind, size)) in decals {
        if footprint(cell, *size).all(|c| {
            eligible
                .get(&c)
                .is_some_and(|v| v.level == eligible[&cell].level)
                && !occupied.contains(&c)
        }) {
            occupied.extend(footprint(cell, *size));
            records.push(doc.object_template("Smudge", cell, "Neutral", kind)?);
        }
    }
    plan.cells.extend(occupied);
    if !records.is_empty() {
        placement::validate(doc, scene, &records, &plan.removed, false, &plan.ground)?;
        records.sort_by_cached_key(|r| {
            let [x, y] = r.cell().expect("validated object template");
            (r.section != "Smudge", u32::from(x) + u32::from(y), x)
        });
        let split = records.partition_point(|r| r.section == "Smudge");
        plan.objects = records.split_off(split);
        plan.smudges = records;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distribution_leaves_gaps_and_normalizes_excess_weights() {
        let choose = |chances: [u32; 2]| {
            Distribution::build(
                &[
                    Group::new(chances[0], vec![1, 2]),
                    Group::new(chances[1], vec![3]),
                ],
                |g| Ok(g.items.clone()),
            )
            .unwrap()
        };
        let sparse = choose([5_000, 100_000]);
        assert_eq!(sparse.pick(4_999, 1), Some(&2));
        assert_eq!(sparse.pick(5_000, 0), Some(&3));
        assert_eq!(sparse.pick(105_000, 0), None);
        let dense = choose([FULL, 500_000]);
        assert_eq!(dense.total, 1_500_000);
        assert_eq!(dense.pick(dense.total - 1, 0), Some(&3));
    }

    #[test]
    fn larger_scale_produces_more_connected_regions() {
        let matching = |scale| {
            (0..50)
                .flat_map(|x| (0..50).map(move |y| [x, y]))
                .filter(|&[x, y]| patch(47, [x, y], scale) == patch(47, [x + 1, y], scale))
                .count()
        };
        assert!(matching(80) > matching(10) * 2);
    }

    #[test]
    fn coordinate_hash_is_stable_and_separated_by_stream() {
        assert_eq!(at(42, [10, 15], 3), at(42, [10, 15], 3));
        assert_ne!(at(42, [10, 15], 3), at(42, [10, 15], 4));
        assert_ne!(at(42, [10, 15], 3), at(42, [15, 10], 3));
    }

    #[test]
    fn patch_rank_is_stable_and_scale_changes_the_layout() {
        let cells: Vec<_> = (8..24).flat_map(|x| (8..24).map(move |y| [x, y])).collect();
        let large: Vec<_> = cells
            .iter()
            .map(|&cell| patch(7919, cell, 12).to_bits())
            .collect();
        let repeated: Vec<_> = cells
            .iter()
            .map(|&cell| patch(7919, cell, 12).to_bits())
            .collect();
        let small: Vec<_> = cells
            .iter()
            .map(|&cell| patch(7919, cell, 4).to_bits())
            .collect();
        assert_eq!(large, repeated);
        assert_ne!(large, small);
    }
}
