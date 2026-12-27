//! Continue the actual lower surface into a cliff, with one footprint shared
//! by all of its subtiles. Distances are measured on the ground plane.
use super::*;
use blend::{Texture, noise, smooth};

#[derive(Clone, Default, Eq, PartialEq, Ord, PartialOrd)]
pub(in super::super) struct Foot {
    pub(super) phase: Cell,
    // Offsets in logical cells from the TMP origin. No absolute coordinates
    // in the key: equivalent stretches of the same bank reuse one tile.
    neighbors: Vec<([i16; 2], Cover)>,
}

pub(in super::super) fn group(
    scene: &MapScene,
    edits: &BTreeMap<Cell, TerrainValue>,
    textures: &[Texture],
    pieces: BTreeMap<u16, Vec<Cell>>,
    top: Cover,
    mut lower: impl FnMut(Cell, Cell, u8) -> Option<Cover>,
) -> BTreeMap<(u16, Foot), Vec<Cell>> {
    let mut groups = BTreeMap::<_, Vec<Cell>>::new();
    for (source, cells) in pieces {
        let template = &scene.palette.templates[&(source, 0)];
        let mut stamps = BTreeMap::<_, Vec<Cell>>::new();
        for at in cells {
            let sub = u16::from(edits[&at].sub);
            // These origins have already been checked by cliff_materials.
            let origin = [at[0] - sub % template.width, at[1] - sub / template.width];
            stamps.entry(origin).or_default().push(at);
        }
        for (origin, cells) in stamps {
            let mut neighbors = BTreeMap::new();
            for &at in &cells {
                let v = edits[&at];
                if !template.cells[v.sub as usize].is_some_and(|m| m.height == 0) {
                    continue;
                }
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        if (dx, dy) == (0, 0) {
                            continue;
                        }
                        let Some(x) = at[0].checked_add_signed(dx) else {
                            continue;
                        };
                        let Some(y) = at[1].checked_add_signed(dy) else {
                            continue;
                        };
                        if let Some(material) = lower([x, y], at, v.level) {
                            let offset = [x as i16 - origin[0] as i16, y as i16 - origin[1] as i16];
                            neighbors.insert(offset, material);
                        }
                    }
                }
            }
            let foot = Foot {
                phase: blend::phase(
                    origin,
                    neighbors.values().copied().chain([top]),
                    textures,
                    1,
                ),
                neighbors: neighbors.into_iter().collect(),
            };
            groups.entry((source, foot)).or_default().extend(cells);
        }
    }
    groups
}

impl Foot {
    pub(super) fn apply(&self, textures: &[Texture], x: i32, y: i32, rock: [u8; 3]) -> [u8; 3] {
        // Invert the 60x30 projection at pixel centers on the *lower* plane,
        // even for pixels in a TMP extra plane extending across cell borders.
        let u = (2. * y as f32 + x as f32 + 1.5) / 60.;
        let v = (2. * y as f32 - x as f32 + 0.5) / 60.;
        let distance = |[i, j]: [i16; 2]| {
            let dx = ((u - i as f32 - 0.5).abs() - 0.5).max(0.);
            let dy = ((v - j as f32 - 0.5).abs() - 0.5).max(0.);
            (dx * dx + dy * dy).sqrt()
        };
        let d = self
            .neighbors
            .iter()
            .map(|&(at, _)| distance(at))
            .fold(f32::INFINITY, f32::min);
        if d >= 1.3 {
            return rock;
        }

        let uv = [u - u.floor(), v - v.floor()];
        let cell = [
            self.phase[0] as i32 + u.floor() as i32,
            self.phase[1] as i32 + v.floor() as i32,
        ];
        // 840 is the common period of texture repeats 1..8. Remap negative
        // coordinates at overhangs before sampling the same UVs as flat tiles.
        let phase = cell.map(|c| c.rem_euclid(840) as u16);
        let mut rgb = [0.; 3];
        let mut total = 0.;
        let mut water = 0.;
        for &(at, cover) in &self.neighbors {
            let weight = 1. - smooth((distance(at) - d) / 0.48);
            if weight <= 0. {
                continue;
            }
            total += weight;
            if cover.water(textures) {
                water += weight;
            }
            let color = cover.rgb(textures, phase, uv);
            for i in 0..3 {
                rgb[i] += color[i] as f32 * weight;
            }
        }
        let water = water / total;
        // Break up the rock/soil boundary while locking the outer edge to
        // the adjacent material. Water has a narrower, damp contact line.
        let grain = |scale, seed| noise(uv[0], uv[1], 1, scale, seed);
        let rough = 0.2 * grain(3, 71) + 0.13 * grain(8, 29) + 0.09 * grain(17, 83);
        let width = (1.06 - water * 0.24 + rough).clamp(0.55, 1.3);
        let t = smooth(1. - d / width);
        let contact = 4. * t * (1. - t);
        let foam =
            water * (1. - smooth((d / width - 0.44).abs() / 0.15)) * (0.26 + 0.16 * grain(9, 61));
        std::array::from_fn(|i| {
            let surface = rgb[i] / total;
            let shade = 1. - contact * (0.12 + water * [0.18, 0.10, 0.03][i]);
            let color = (rock[i] as f32 * (1. - t) + surface * t) * shade;
            (color + (255. - color) * foam).round() as u8
        })
    }
}

#[cfg(test)]
mod tests;
