//! Static building lights. The editor has no running simulation or radiation sites.
use super::*;
use vera20k_render::render::smooth_lightmap::SmoothLightmapGrid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LampMode {
    Cell,
    TerrainDepth,
    Scheme,
}

impl LampMode {
    pub(super) fn terrain(depth: &[u8]) -> Self {
        if depth.iter().any(|&z| z != 0) {
            Self::TerrainDepth
        } else {
            Self::Cell
        }
    }
}

pub struct Lamps {
    sources: Vec<lighting::PointLight>,
    pub grid: SmoothLightmapGrid,
    pub rgb: [f32; 3],
    profile: lighting::CellRelightProfile,
}

impl Lamps {
    pub(super) fn build(
        scene: &MapScene,
        records: &BTreeMap<u64, ra2_map_document::document::Record>,
        profile: lighting::CellRelightProfile,
        previous: Option<&Arc<Self>>,
    ) -> Option<Arc<Self>> {
        // Invisible light posts have no sprite, so collect before filtering draws.
        let sources: Vec<_> = records
            .values()
            .filter(|r| r.section == "Structures")
            .filter_map(|r| {
                scene
                    .catalog
                    .building_appearance(&r.type_id())?
                    .point_light(r.cell()?)
            })
            .collect();
        if sources.is_empty() {
            return None;
        }
        if let Some(old) = previous
            && old.sources == sources
            && old.profile == profile
        {
            return Some(old.clone());
        }
        let size = scene.cells.iter().fold([1u16; 2], |[x, y], c| {
            [x.max(c.rx.saturating_add(2)), y.max(c.ry.saturating_add(2))]
        });
        let mut grid = SmoothLightmapGrid::new(size, 2048);
        grid.update(&sources);
        let u = profile.units;
        let rgb = [u.red_percent, u.green_percent, u.blue_percent].map(|c| c as f32 / 100.);
        Some(Arc::new(Self {
            sources,
            grid,
            rgb,
            profile,
        }))
    }

    pub fn intensity(&self, level: i16) -> f32 {
        let u = self.profile.units;
        u.ambient_percent
            .wrapping_mul(10)
            .wrapping_add(self.profile.top_level_units.wrapping_mul(i32::from(level)))
            .wrapping_sub(u.ground_units) as f32
            / lighting::LIGHT_UNIT as f32
    }

    fn tint(&self, p: egui::Pos2, level: i16, mode: LampMode) -> [f32; 3] {
        let row = p.y - 15.;
        let x = (2. * row + p.x) * (256. / 60.);
        let y = (2. * row - p.x) * (256. / 60.);
        let delta = self.grid.sample_bilinear(x, y);
        let center = |c: f32| (c / 256.).floor() * 256. + 128.;
        let classic = self.grid.sample_bilinear(center(x), center(y));
        let light = |i: usize| delta[i] * 0.97 + classic[i] * 0.03;
        let rgb: [f32; 3] = std::array::from_fn(|i| (self.rgb[i] + light(i)).clamp(0., 2.));
        let intensity = (self.intensity(level) + light(3)).clamp(0., 2.);
        if mode == LampMode::Scheme {
            // ColorScheme bodies receive local intensity but retain the scenario hue.
            return self.rgb.map(|c| c * intensity);
        }
        let maximum = rgb.into_iter().fold(0.001f32, f32::max);
        rgb.map(|v| v * intensity.min(2. / maximum))
    }
}

impl VisualScene {
    pub(super) fn pixel_tint(&self, draw: &Draw, x: usize, y: usize) -> [f32; 3] {
        let (Some(lamps), Some((level, mode))) = (&self.lamps, draw.light_level) else {
            return draw.tint;
        };
        let ground = if mode == LampMode::TerrainDepth {
            // Invert the editor's depth origin including its 15px canvas offset.
            let s = &self.surfaces[draw.surface];
            32782.5 - (draw.base + i32::from(s.depth[y * s.size[0] as usize + x])) as f32
        } else {
            draw.position[1] + y as f32 + 0.5 + f32::from(level) * 15.
        };
        lamps.tint(
            egui::pos2(draw.position[0] + x as f32 + 0.5, ground),
            level,
            mode,
        )
    }
}
