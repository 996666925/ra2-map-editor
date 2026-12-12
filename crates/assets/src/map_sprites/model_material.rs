//! GLB material sampling for the map's cached orthographic facings.
use crate::assets::Install;
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use std::{borrow::Cow, collections::HashMap, sync::LazyLock};
use vera20k_core::assets::{
    model_file::{self, AlphaMode, Model, ModelMaterial, ModelPrimitive},
    picture_file::{FrameStream, PictureHeader, find_picture},
};

// Match the engine's image color spaces. The LUT avoids a transcendental
// per texel when building mips or sampling possibly minified textures.
static SRGB_TO_LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|byte| {
        let encoded = byte as f32 / 255.;
        if encoded <= 0.04045 {
            encoded / 12.92
        } else {
            ((encoded + 0.055) / 1.055).powf(2.4)
        }
    })
});

fn encode_srgb(value: f32) -> f32 {
    let value = value.clamp(0., 1.);
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1. / 2.4) - 0.055
    }
}

fn byte(value: f32) -> u8 {
    (value.clamp(0., 1.) * 255.).round() as u8
}

struct Mip<'a> {
    size: [u32; 2],
    rgba: Cow<'a, [u8]>,
}

struct Texture<'a> {
    levels: Vec<Mip<'a>>,
    srgb: bool,
}

impl<'a> Texture<'a> {
    fn new(size: [u32; 2], rgba: Cow<'a, [u8]>, srgb: bool) -> Self {
        let mut levels = vec![Mip { size, rgba }];
        while let Some(previous) = levels.last() {
            let [w, h] = previous.size;
            if [w, h] == [1, 1] {
                break;
            }
            let size = [(w / 2).max(1), (h / 2).max(1)];
            let mut rgba = Vec::with_capacity((size[0] * size[1] * 4) as usize);
            for y in 0..size[1] {
                for x in 0..size[0] {
                    // Same alpha-weighted 2x2 reduction, including one-texel
                    // axes and odd-level edges, as the locked engine.
                    let mut sum = [0.; 3];
                    let mut alpha = 0.;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sample =
                            previous.texel((2 * x + dx).min(w - 1), (2 * y + dy).min(h - 1), srgb);
                        alpha += sample[3];
                        for c in 0..3 {
                            sum[c] += sample[c] * sample[3];
                        }
                    }
                    for channel in sum {
                        let linear = if alpha > 0. { channel / alpha } else { 0. };
                        rgba.push(byte(if srgb { encode_srgb(linear) } else { linear }));
                    }
                    rgba.push(byte(alpha * 0.25));
                }
            }
            levels.push(Mip {
                size,
                rgba: Cow::Owned(rgba),
            });
        }
        Self { levels, srgb }
    }

    fn bind(&self, gradients: [[f32; 2]; 2]) -> Sample<'_, 'a> {
        let [w, h] = self.levels[0].size.map(|n| n as f32);
        let footprint = |[u, v]: [f32; 2]| (u * w).hypot(v * h);
        let lod = footprint(gradients[0])
            .max(footprint(gradients[1]))
            .log2()
            .clamp(0., (self.levels.len() - 1) as f32);
        let low = lod.floor() as usize;
        Sample {
            texture: self,
            low,
            fraction: lod - low as f32,
        }
    }
}

impl Mip<'_> {
    fn texel(&self, x: u32, y: u32, srgb: bool) -> [f32; 4] {
        let at = ((y * self.size[0] + x) * 4) as usize;
        let rgba = &self.rgba[at..at + 4];
        std::array::from_fn(|i| {
            if srgb && i < 3 {
                SRGB_TO_LINEAR[usize::from(rgba[i])]
            } else {
                f32::from(rgba[i]) / 255.
            }
        })
    }

    fn bilinear(&self, uv: [f32; 2], srgb: bool) -> [f32; 4] {
        let axis = |value: f32, size: u32| {
            let at = value.rem_euclid(1.) * size as f32 - 0.5;
            let floor = at.floor();
            let first = (floor as i32).rem_euclid(size as i32) as u32;
            (first, (first + 1) % size, at - floor)
        };
        let (x0, x1, x) = axis(uv[0], self.size[0]);
        let (y0, y1, y) = axis(uv[1], self.size[1]);
        let top = mix(self.texel(x0, y0, srgb), self.texel(x1, y0, srgb), x);
        let bottom = mix(self.texel(x0, y1, srgb), self.texel(x1, y1, srgb), x);
        mix(top, bottom, y)
    }
}

fn mix(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
}

struct Sample<'t, 'a> {
    texture: &'t Texture<'a>,
    low: usize,
    fraction: f32,
}

impl Sample<'_, '_> {
    fn at(&self, uv: [f32; 2]) -> [f32; 4] {
        let read = |level: usize| self.texture.levels[level].bilinear(uv, self.texture.srgb);
        let low = read(self.low);
        if self.fraction > 0. {
            mix(low, read(self.low + 1), self.fraction)
        } else {
            low
        }
    }
}

pub(super) fn uv_gradients(
    [a, b, c]: [[f32; 2]; 3],
    [ta, tb, tc]: [[f32; 2]; 3],
    area: f32,
) -> [[f32; 2]; 2] {
    // Orthographic projection makes the derivatives constant per triangle.
    let dx = std::array::from_fn(|i| {
        ((tb[i] - ta[i]) * (c[1] - a[1]) - (tc[i] - ta[i]) * (b[1] - a[1])) / area
    });
    let dy = std::array::from_fn(|i| {
        ((tc[i] - ta[i]) * (b[0] - a[0]) - (tb[i] - ta[i]) * (c[0] - a[0])) / area
    });
    [dx, dy]
}

pub(super) struct Materials<'a> {
    textures: HashMap<usize, Texture<'a>>,
    normal_textures: HashMap<usize, Texture<'a>>,
    base: Option<Texture<'static>>,
    mask: Option<Texture<'static>>,
    normals: Option<Texture<'static>>,
    model: &'a Model,
}

impl<'a> Materials<'a> {
    pub(super) fn new(install: &Install, model: &'a Model, name: &str) -> Self {
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        let mut remaining_pixels = model_file::MODEL_IMAGE_PIXELS_MAX.saturating_sub(
            model
                .images
                .iter()
                .map(|image| u64::from(image.width) * u64::from(image.height))
                .sum(),
        );
        let base = sidecar(install, stem, "texture", true, &mut remaining_pixels);
        let mask = sidecar(install, stem, "mask", false, &mut remaining_pixels);
        let normals = sidecar(install, stem, "normals", false, &mut remaining_pixels);
        let mut textures = HashMap::new();
        let mut normal_textures = HashMap::new();
        for material in &model.materials {
            for reference in [
                material.base_color_texture.filter(|_| base.is_none()),
                material.emissive_texture,
            ]
            .into_iter()
            .flatten()
            {
                if let Some(image) = model.images.get(reference.image) {
                    textures.entry(reference.image).or_insert_with(|| {
                        Texture::new(
                            [image.width, image.height],
                            Cow::Borrowed(&image.rgba),
                            true,
                        )
                    });
                }
            }
            if normals.is_none()
                && let Some(reference) = material.normal_texture
                && let Some(image) = model.images.get(reference.image)
            {
                normal_textures.entry(reference.image).or_insert_with(|| {
                    Texture::new(
                        [image.width, image.height],
                        Cow::Borrowed(&image.rgba),
                        false,
                    )
                });
            }
        }
        Self {
            textures,
            normal_textures,
            base,
            mask,
            normals,
            model,
        }
    }

    pub(super) fn has_mask(&self) -> bool {
        self.mask.is_some()
    }

    pub(super) fn get(&self, index: Option<usize>, gradients: [[f32; 2]; 2]) -> Material<'_, 'a> {
        let definition = index.and_then(|idx| self.model.materials.get(idx));
        let base = self
            .base
            .as_ref()
            .or_else(|| self.textures.get(&definition?.base_color_texture?.image));
        let emissive = definition.and_then(|m| self.textures.get(&m.emissive_texture?.image));
        let normals = self
            .normals
            .as_ref()
            .or_else(|| self.normal_textures.get(&definition?.normal_texture?.image));
        Material {
            definition,
            base: base.map(|t| t.bind(gradients)),
            emissive: emissive.map(|t| t.bind(gradients)),
            mask: self.mask.as_ref().map(|t| t.bind(gradients)),
            normals: normals.map(|t| t.bind(gradients)),
        }
    }
}

fn sidecar(
    install: &Install,
    stem: &str,
    suffix: &str,
    srgb: bool,
    remaining_pixels: &mut u64,
) -> Option<Texture<'static>> {
    let png = format!("{stem}.{suffix}.png");
    let (name, bytes) = find_picture(&png, |candidate| install.manager.get_ref(candidate))?;
    let load = || -> Result<_> {
        ensure!(
            bytes.len() <= 64 << 20,
            "model sidecar input exceeds 64 MiB"
        );
        let header = PictureHeader::read(bytes)?;
        let pixels = u64::from(header.width) * u64::from(header.height);
        ensure!(
            header.width <= model_file::MODEL_IMAGE_SIDE_MAX
                && header.height <= model_file::MODEL_IMAGE_SIDE_MAX
                && pixels > 0
                && pixels <= *remaining_pixels,
            "model sidecar canvas exceeds image budget"
        );
        let mut stream = FrameStream::new(bytes)?;
        let rgba = stream
            .next_frame()
            .context("empty model sidecar")??
            .to_vec();
        ensure!(
            rgba.len() as u64 == pixels * 4,
            "model sidecar canvas mismatch"
        );
        Ok((header, pixels, rgba))
    };
    match load() {
        Ok((header, pixels, rgba)) => {
            *remaining_pixels -= pixels;
            Some(Texture::new(
                [header.width, header.height],
                Cow::Owned(rgba),
                srgb,
            ))
        }
        Err(error) => {
            log::warn!("{name} cannot be read ({error:#})");
            None
        }
    }
}

pub(super) struct Material<'t, 'a> {
    definition: Option<&'a ModelMaterial>,
    base: Option<Sample<'t, 'a>>,
    emissive: Option<Sample<'t, 'a>>,
    mask: Option<Sample<'t, 'a>>,
    normals: Option<Sample<'t, 'a>>,
}

impl Material<'_, '_> {
    pub(super) fn pixel(
        &self,
        uv: [f32; 2],
        vertex_color: [f32; 4],
        light: impl FnOnce(Option<Vec3>) -> f32,
    ) -> Option<([u8; 4], u8, f32)> {
        let factor = self.definition.map_or([1.; 4], |m| m.base_color_factor);
        let texture = self.base.as_ref().map_or([1.; 4], |s| s.at(uv));
        let base: [f32; 4] = std::array::from_fn(|c| factor[c] * vertex_color[c] * texture[c]);
        if let Some(material) = self.definition {
            let discarded = match material.alpha_mode {
                AlphaMode::Opaque => false,
                AlphaMode::Mask => base[3] < material.alpha_cutoff,
                AlphaMode::Blend => base[3] < 0.5,
            };
            if discarded {
                return None;
            }
        }
        let mask = self.mask.as_ref().map_or([0.; 4], |s| s.at(uv));
        let mut rgb = [base[0], base[1], base[2]];
        let mut index = if mask[0] >= 0.5 {
            let brightness = encode_srgb(rgb[0].max(rgb[1]).max(rgb[2])) * 255.;
            16 + ((255. - brightness) / 17.) as u8
        } else if mask[1] >= 0.5 {
            240
        } else {
            1
        };
        if let Some(material) = self.definition
            && material.emissive_factor.iter().any(|&c| c >= 0.5)
        {
            let texel = self.emissive.as_ref().map_or([1.; 4], |s| s.at(uv));
            let emission: [f32; 3] =
                std::array::from_fn(|c| material.emissive_factor[c] * texel[c]);
            if emission.iter().any(|&c| c >= 0.5) {
                rgb = emission;
                index = 240;
            }
        }
        let mut rgba = [255; 4];
        let gain = if index == 240 {
            1.
        } else {
            light(self.normals.as_ref().map(|normals| {
                let [x, y, z, _] = normals.at(uv);
                Vec3::new(x, y, z) * 2. - Vec3::ONE
            }))
        };
        for c in 0..3 {
            rgba[c] = byte(encode_srgb(rgb[c]) * gain);
        }
        Some((rgba, index, gain))
    }
}

/// Area-weighted vertex normals, as generated by the locked model renderer.
pub(super) fn normals(primitive: &ModelPrimitive) -> Cow<'_, [[f32; 3]]> {
    if let Some(normals) = &primitive.normals {
        return Cow::Borrowed(normals);
    }
    let mut normals = vec![[0.; 3]; primitive.positions.len()];
    for triangle in primitive.indices.as_chunks::<3>().0 {
        let [a, b, c] = triangle.map(|i| Vec3::from_array(primitive.positions[i as usize]));
        let face = (b - a).cross(c - a);
        for &vertex in triangle {
            let normal = &mut normals[vertex as usize];
            *normal = (Vec3::from_array(*normal) + face).to_array();
        }
    }
    Cow::Owned(normals)
}

pub(super) fn lit_gain(
    normal: Vec3,
    normal_map: Option<Vec3>,
    [dpdx, dpdy]: [Vec3; 2],
    [duv_dx, duv_dy]: [[f32; 2]; 2],
    light: Vec3,
    half_vector: Vec3,
    pages: &[f32; 32],
) -> f32 {
    let mut n = normal / normal.length().max(1e-6);
    if let Some(sample) = normal_map {
        let perp_y = dpdy.cross(n);
        let perp_x = n.cross(dpdx);
        let tangent = perp_y * duv_dx[0] + perp_x * duv_dy[0];
        let bitangent = perp_y * duv_dx[1] + perp_x * duv_dy[1];
        let size = tangent.length_squared().max(bitangent.length_squared());
        if size > 0. && size.is_finite() {
            let bent = (tangent * sample.x - bitangent * sample.y) / size.sqrt() + n * sample.z;
            let length = bent.length();
            if length > 1e-6 && length.is_finite() {
                n = bent / length;
            }
        }
    }
    let diffuse = n.dot(light).max(0.);
    let h = n.dot(half_vector);
    let specular = (h / (3. - 2. * h)).max(0.);
    let page = ((diffuse + specular) * 16.).clamp(0., 31.);
    let low = page.floor() as usize;
    pages[low] + (pages[(low + 1).min(31)] - pages[low]) * (page - low as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texture_repeats_filters_in_linear_space_and_minifies_with_alpha_weight() {
        let texture = Texture::new([2, 1], Cow::Borrowed(&[255, 0, 0, 255, 0, 0, 255, 0]), true);
        let full = texture.bind([[0., 0.]; 2]);
        assert_eq!(full.at([1.25, -0.5]), [1., 0., 0., 1.]);
        assert_eq!(full.at([0., 0.5]), [0.5, 0., 0.5, 0.5]);
        assert_eq!(byte(encode_srgb(full.at([0., 0.5])[0])), 188);
        let reduced = texture.bind([[1., 0.], [0., 0.]]);
        assert_eq!(reduced.at([0.75, 0.5]), [1., 0., 0., 128. / 255.]);
    }

    #[test]
    fn material_coverage_and_emission_match_model_shader_order() {
        let mask = Texture::new([1, 1], Cow::Borrowed(&[255, 255, 0, 255]), false);
        let sample = |definition: &ModelMaterial| {
            Material {
                definition: Some(definition),
                base: None,
                mask: Some(mask.bind([[0., 0.]; 2])),
                emissive: None,
                normals: None,
            }
            .pixel([0.; 2], [1.; 4], |_| 1.)
        };
        let mut definition = ModelMaterial {
            base_color_factor: [0.25, 0., 0., 0.25],
            base_color_texture: None,
            normal_texture: None,
            emissive_factor: [0., 0., 0.49],
            emissive_texture: None,
            alpha_mode: AlphaMode::Opaque,
            alpha_cutoff: 0.25,
        };
        assert_eq!(sample(&definition), Some(([137, 0, 0, 255], 22, 1.)));
        definition.alpha_mode = AlphaMode::Blend;
        assert_eq!(sample(&definition), None);
        definition.alpha_mode = AlphaMode::Mask;
        definition.emissive_factor[2] = 0.5;
        assert_eq!(sample(&definition), Some(([0, 0, 188, 255], 240, 1.)));
    }
}
