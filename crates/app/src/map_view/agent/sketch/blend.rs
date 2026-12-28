//! Bake transitions in logical map coordinates, before the TMP palette conversion.
//! A tile sees the same four materials as its neighbour at every shared corner.
use super::*;
#[cfg(test)]
mod tests;
use image::RgbImage;
use ra2_map_scene::flatten_tools::RegionCell;

pub(super) struct Texture {
    pub pixels: RgbImage,
    pub terrain: u8,
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum Cover {
    Paint(u16),
    Margin { color: [u8; 3], water: bool },
}
impl Cover {
    pub(super) fn water(self, textures: &[Texture]) -> bool {
        match self {
            Self::Paint(id) => textures[id as usize].terrain == 9,
            Self::Margin { water, .. } => water,
        }
    }
    pub(super) fn rgb(self, textures: &[Texture], phase: Cell, uv: [f32; 2]) -> [u8; 3] {
        match self {
            Self::Margin { color, .. } => color,
            Self::Paint(id) => {
                let img = &textures[id as usize].pixels;
                let coordinate =
                    |i: usize| (u32::from(phase[i]) * 48 + (uv[i] * 48.) as u32) % img.width();
                img.get_pixel(coordinate(0), coordinate(1)).0
            }
        }
    }
}

// Only use the existing tile's mean opaque color. Never replace neighbouring
// cells or include their artwork in the generated texture set.
pub(super) fn surrounding(scene: &MapScene, v: TerrainValue) -> Option<Cover> {
    let palette = &scene.palette;
    let tile_id = if matches!(v.tile, -1 | 65535) {
        u16::try_from(palette.tile_ids?.clear).ok()?
    } else {
        *palette.raw_ids.get(&v.tile)?
    };
    let meta = palette
        .templates
        .get(&(tile_id, 0))?
        .cells
        .get(v.sub as usize)?
        .as_ref()?;
    let image = palette.images.get(&TileKey {
        tile_id,
        sub_tile: v.sub,
        variant: 0,
    })?;
    let mut sum = [0u64; 3];
    let mut count = 0;
    for (i, p) in image.rgba.as_chunks::<4>().0.iter().enumerate() {
        if p[3] == 0 || image.indices.get(i) == Some(&0) {
            continue;
        }
        for c in 0..3 {
            sum[c] += u64::from(p[c]);
        }
        count += 1;
    }
    (count != 0).then(|| Cover::Margin {
        color: sum.map(|s| (s / count) as u8),
        water: meta.terrain == 9,
    })
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct Variant {
    pub slope: u8,
    pub terrain: u8,
    phase: Cell,
    neighbors: [Cover; 9],
    noise_period: u16,
}

pub(super) struct Groups<'a> {
    pub variants: BTreeMap<&'a str, BTreeMap<Variant, Vec<Cell>>>,
    pub count: usize,
    pub blended: usize,
    pub shore: usize,
}

pub(super) fn group<'a>(
    ground: &'a SketchGround,
    surface: &BTreeMap<Cell, RegionCell>,
    textures: &[Texture],
    mut cover: impl FnMut(Cell) -> Option<Cover>,
    cliff_count: usize,
) -> Result<Groups<'a>> {
    // Reduce the noise period before refusing a complex layout. Texture scale
    // and the actual neighbourhood are never dropped to meet the variant limit.
    for period in [4, 2, 1] {
        let mut groups = Groups {
            variants: BTreeMap::new(),
            count: 0,
            blended: 0,
            shore: 0,
        };
        for (&at, id) in &ground.regions {
            if surface[&at].cliff {
                continue;
            }
            let center = cover(at).context("Missing painted material")?;
            let neighbors = std::array::from_fn(|i| {
                let dx = (i % 3) as i16 - 1;
                let dy = (i / 3) as i16 - 1;
                at[0]
                    .checked_add_signed(dx)
                    .zip(at[1].checked_add_signed(dy))
                    .and_then(|(x, y)| cover([x, y]))
                    .unwrap_or(center)
            });
            let key = Variant::new(at, surface[&at].slope, neighbors, textures, period);
            if key.noise_period != 0 {
                groups.blended += 1;
                if neighbors
                    .iter()
                    .any(|n| n.water(textures) != (key.terrain == 9))
                {
                    groups.shore += 1;
                }
            }
            let cells = groups
                .variants
                .entry(id)
                .or_default()
                .entry(key)
                .or_default();
            if cells.is_empty() {
                groups.count += 1;
                if groups.count + cliff_count > 512 {
                    break;
                }
            }
            cells.push(at);
        }
        if groups.count + cliff_count <= 512 {
            return Ok(groups);
        }
    }
    anyhow::bail!("More than 512 tile variants. Reduce repeat or simplify the region boundaries")
}

pub(super) fn smooth(t: f32) -> f32 {
    let x = t.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

// Reconcile opposite borders in a narrow strip, leaving the interior intact.
pub(super) fn close_seams(img: &mut RgbImage) {
    let size = img.width();
    let band = size / 12;
    for vertical in [false, true] {
        for i in 0..band {
            let weight = 0.5 * (1. - smooth(i as f32 / band as f32));
            for j in 0..size {
                let at = |d| if vertical { (j, d) } else { (d, j) };
                let a = at(i);
                let b = at(size - 1 - i);
                let p = img[a].0;
                let q = img[b].0;
                let mix = |x: [u8; 3], y: [u8; 3]| {
                    image::Rgb(std::array::from_fn(|k| {
                        (x[k] as f32 * (1. - weight) + y[k] as f32 * weight).round() as u8
                    }))
                };
                img[a] = mix(p, q);
                img[b] = mix(q, p);
            }
        }
    }
}

// Periodic value noise, shared by both sides of the seam even if their
// texture repeat lengths differ. The warp fades at cell centers to preserve narrow channels.
pub(super) fn noise(x: f32, y: f32, period: u16, scale: u32, seed: u32) -> f32 {
    let n = u32::from(period) * scale;
    let rand = |i: u32, j: u32| {
        let mut h = (i % n).wrapping_mul(0x9e3779b1) ^ (j % n).wrapping_mul(0x85ebca77) ^ seed;
        h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
        h = (h ^ (h >> 15)).wrapping_mul(0x846ca68b);
        (h >> 8) as f32 / 8388608. - 1.
    };
    let x = x * scale as f32;
    let y = y * scale as f32;
    let (i, j) = (x as u32, y as u32);
    let row = |j| rand(i, j) * (1. - smooth(x.fract())) + rand(i + 1, j) * smooth(x.fract());
    row(j) * (1. - smooth(y.fract())) + row(j + 1) * smooth(y.fract())
}

pub(super) fn phase(
    at: Cell,
    covers: impl IntoIterator<Item = Cover>,
    textures: &[Texture],
    period: u16,
) -> Cell {
    // LCM(1..8) is only 840. Interior cells reuse the original texture period.
    let mut repeat = period.max(1);
    for n in covers {
        if let Cover::Paint(id) = n {
            let r = (textures[id as usize].pixels.width() / 48) as u16;
            let (mut a, mut b) = (repeat, r);
            while b != 0 {
                (a, b) = (b, a % b);
            }
            repeat = repeat / a * r;
        }
    }
    at.map(|x| x % repeat)
}

impl Variant {
    pub(super) fn new(
        at: Cell,
        slope: u8,
        neighbors: [Cover; 9],
        textures: &[Texture],
        period: u16,
    ) -> Self {
        let Cover::Paint(center) = neighbors[4] else {
            unreachable!("unpainted center")
        };
        let terrain = textures[center as usize].terrain;
        let noise_period = if neighbors.iter().all(|&n| n == neighbors[4]) {
            0
        } else {
            period
        };
        let phase = phase(at, neighbors, textures, noise_period);
        Self {
            slope,
            terrain,
            neighbors,
            noise_period,
            phase,
        }
    }

    pub(super) fn sample(&self, textures: &[Texture], u: f32, v: f32) -> [u8; 3] {
        let center = self.neighbors[4];
        let uv = [u, v];
        let period = self.noise_period;
        if period == 0 {
            return center.rgb(textures, self.phase, uv);
        }
        let x = f32::from(self.phase[0] % period) + u;
        let y = f32::from(self.phase[1] % period) + v;
        let warp = |seed| {
            let bend = if period > 1 {
                0.075 * noise(x, y, period, 1, seed + 4)
            } else {
                0.
            };
            (bend
                + 0.112 * noise(x, y, period, 2, seed)
                + 0.045 * noise(x, y, period, 6, seed + 1)
                + 0.021 * noise(x, y, period, 16, seed + 2))
            .clamp(-0.18, 0.18)
        };
        // Compact support means even one-cell islands keep an unmixed center.
        let axis = |t: f32, d: f32| {
            let offset = d * smooth((t - 0.5).abs() / 0.35);
            if t < 0.5 {
                (0, smooth(t + offset + 0.5))
            } else {
                (1, smooth(t + offset - 0.5))
            }
        };
        let (i, s) = axis(u, warp(25));
        let (j, t) = axis(v, warp(79));
        let k = i + 3 * j;
        let mut weights = [0.; 2];
        let mut rgb = [[0.; 3]; 2];
        for (index, w) in [
            (k, (1. - s) * (1. - t)),
            (k + 1, s * (1. - t)),
            (k + 3, (1. - s) * t),
            (k + 4, s * t),
        ] {
            if w == 0. {
                continue;
            }
            let cover = self.neighbors[index];
            let side = cover.water(textures) as usize;
            // Unpainted cells cannot contribute a matching half of the fade.
            let w = if matches!(cover, Cover::Margin { .. }) {
                w * (1. + 6. * smooth(w / 0.2))
            } else {
                w
            };
            weights[side] += w;
            let color = cover.rgb(textures, self.phase, uv);
            for c in 0..3 {
                rgb[side][c] += color[c] as f32 * w;
            }
        }
        let water = weights[1] / (weights[0] + weights[1]);
        let surf =
            (1. - smooth((water - 0.5).abs() / 0.14)) * (0.35 + 0.18 * noise(x, y, period, 5, 47));
        let wet = smooth(water / 0.45);
        let shallow = 1. - smooth((water - 0.45) / 0.55);
        let mix = smooth((water - 0.32) / 0.36);
        std::array::from_fn(|c| {
            let land = rgb[0][c] / weights[0].max(1e-6);
            let lake = rgb[1][c] / weights[1].max(1e-6);
            let bank = land * (1. - 0.19 * wet);
            let edge = lake + shallow * (land * 0.22 + [6., 23., 17.][c]);
            let value = bank * (1. - mix) + edge * mix;
            (value + (255. - value) * surf).round() as u8
        })
    }
}
