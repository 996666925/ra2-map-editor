//! Project one vertical material over an entire stamp. TMP supplies geometry,
//! coverage and Z only. All colors (including the radar) come from the draft.
use super::*;
mod foot;
use foot::Foot;
pub(super) use foot::group;
use image::RgbImage;
use std::collections::HashMap;
use vera20k_core::assets::{picture_file::encode_frames, tmp_file::TmpFile};

fn sample(img: &RgbImage, x: i32, y: i32) -> [u8; 3] {
    img.get_pixel(
        x.rem_euclid(img.width() as i32) as u32,
        y.rem_euclid(img.height() as i32) as u32,
    )
    .0
}

struct Wall<'a> {
    top: &'a RgbImage,
    face: &'a RgbImage,
    wet: bool,
    foot: &'a Foot,
    textures: &'a [blend::Texture],
    orientation: u16,
    straight: Option<i32>,
    // Screen-space top and bottom, shared even where the extra planes of
    // neighbouring subtiles overlap or extend past the 60x30 diamond.
    columns: HashMap<i32, (i32, i32)>,
}
impl Wall<'_> {
    fn color(&self, x: i32, y: i32, height: u8) -> [u8; 3] {
        let (top, bottom) = self.columns[&x];
        let span = bottom - top + 1;
        // One four-level face projects to 60 pixels. A back-facing cliff
        // exposes only a sliver of the rim, with the ground facing us.
        let cap = if span > 60 {
            (span - 60) / 2
        } else if height > 0 {
            span * 2 / 3
        } else {
            0
        };
        // Along a straight bank, use the shared projected edge of the
        // upper diamonds. Measuring each stamp's painted bounds instead
        // would reset the rim and the strata at every template boundary.
        let rim = self
            .straight
            .map_or(top + cap, |direction| (direction * x).div_euclid(2) - 30);
        let z = y - rim;
        let [px, py] = self.foot.phase.map(|n| i32::from(n) * 48);
        let u = (x * 48).div_euclid(30) + px - py;
        let rock = sample(self.face, u, z.max(0) * 48 / 30);
        let ground = sample(
            self.top,
            ((2 * (y + 60) + x) * 48).div_euclid(60) + px,
            ((2 * (y + 60) - x) * 48).div_euclid(60) + py,
        );
        let blend = if self.straight.is_none() && cap == 0 {
            1.
        } else {
            ((z + 4) as f32 / 8.).clamp(0., 1.)
        };
        let foot = ((z - 42) as f32 / 18.).clamp(0., 1.);
        let light = match self.orientation + 1 {
            1..=8 => 1.0,
            15..=22 => 0.82,
            _ => 0.91,
        };
        let shade = light - 0.21 * foot + 0.12 * (1. - (z.abs() as f32 / 6.).min(1.));
        let color = std::array::from_fn(|i| {
            let damp = if self.wet {
                1. - foot * [0.34, 0.22, 0.08][i]
            } else {
                1.
            };
            (ground[i] as f32 * (1. - blend) + rock[i] as f32 * blend * shade * damp).round() as u8
        });
        // A raised subtile can have an overhanging face, but never project
        // the lower bank onto the plateau or the back of a raised rim.
        if height > 0 && z < 35 || bottom - y > 36 {
            return color;
        }
        self.foot.apply(self.textures, x, y, color)
    }
}

/// The source has already passed TmpFile validation. Read offsets only to
/// reconstruct its sparse layout and extra mask, never reuse its color planes.
pub(super) fn encode(
    geometry: &[u8],
    palette: &[u8],
    ground: &RgbImage,
    face: &RgbImage,
    (orientation, wet): (u16, bool),
    foot: &Foot,
    textures: &[blend::Texture],
) -> Result<(Vec<u8>, Vec<u8>)> {
    let tmp = TmpFile::from_bytes(geometry)?;
    ensure!(
        tmp.tiles.len() <= 256 && tmp.tile_width <= 2048 && tmp.tile_height <= 2048,
        "Unsupported cliff template size"
    );
    let (w, h) = tmp.tiles.iter().flatten().fold((1, 1), |(w, h), t| {
        (w.max(t.pixel_width), h.max(t.pixel_height))
    });
    ensure!(
        u64::from(w) * u64::from(h) * tmp.tiles.len() as u64 <= 16 << 20,
        "Cliff picture exceeds 64 MiB"
    );
    let mut wall = Wall {
        top: ground,
        face,
        wet,
        orientation,
        straight: match (
            orientation + 1,
            tmp.tile_width,
            tmp.tile_height,
            tmp.template_width,
            tmp.template_height,
        ) {
            (5..=8, 60, 30, 1..=2, 2) => Some(1),
            (15..=18, 60, 30, 2, 1..=2) => Some(-1),
            _ => None,
        },
        foot,
        textures,
        columns: HashMap::new(),
    };
    let origin = |sub: usize, height: u8| {
        let col = sub as i32 % tmp.template_width as i32;
        let row = sub as i32 / tmp.template_width as i32;
        ((col - row) * 30 - 30, (col + row - i32::from(height)) * 15)
    };
    let diamond = |y: u32| {
        let width = 4 * (y + 1).min((tmp.tile_height / 2 * 2).saturating_sub(y + 1));
        let left = (tmp.tile_width - width) / 2;
        left..left + width
    };
    for (sub, cell) in tmp.tiles.iter().enumerate() {
        let Some(t) = cell else { continue };
        let (ox, oy) = origin(sub, t.height);
        for (i, &index) in t.pixels.iter().enumerate() {
            let x = (i as u32 % t.pixel_width) as i32 + t.offset_x;
            let y = (i as u32 / t.pixel_width) as i32 + t.offset_y;
            // Zero inside a TMP diamond is opaque. Only extra planes use a color key.
            if index == 0
                && !(y >= 0
                    && y < tmp.tile_height as i32
                    && diamond(y as u32).contains(&(x as u32)))
            {
                continue;
            }
            let bounds = wall.columns.entry(ox + x).or_insert((oy + y, oy + y));
            bounds.0 = bounds.0.min(oy + y);
            bounds.1 = bounds.1.max(oy + y);
        }
    }
    let word =
        |data: &[u8], at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
    let mut out = geometry[..16].to_vec();
    out.resize(16 + tmp.tiles.len() * 4, 0);
    let mut frames = Vec::new();
    let mut colors = HashMap::new();
    for (sub, cell) in tmp.tiles.iter().enumerate() {
        let mut rgba = vec![0; (w * h * 4) as usize];
        let Some(t) = cell else {
            frames.push(rgba);
            continue;
        };
        let offset = 16 + sub * 4;
        let start = out.len();
        out[offset..offset + 4].copy_from_slice(&u32::try_from(start)?.to_le_bytes());
        let src = &geometry[word(geometry, offset)..];
        let mut header = [0; 52];
        header[..8].copy_from_slice(&src[..8]);
        header[20..43].copy_from_slice(&src[20..43]);
        out.extend(header);
        let (ox, oy) = origin(sub, t.height);
        let mut radar = [0u64; 3];
        let mut count = 0;
        let mut paint = |x: i32, y: i32| {
            let rgb = wall.color(ox + x, oy + y, t.height);
            let pos = ((y - t.offset_y) as usize * w as usize + (x - t.offset_x) as usize) * 4;
            rgba[pos..pos + 3].copy_from_slice(&rgb);
            rgba[pos + 3] = 255;
            for i in 0..3 {
                radar[i] += u64::from(rgb[i]);
            }
            count += 1;
            *colors
                .entry(rgb)
                .or_insert_with(|| tile::nearest(palette, rgb))
        };
        for y in 0..tmp.tile_height {
            for x in diamond(y) {
                out.push(paint(x as i32, y as i32));
            }
        }
        let mark = |out: &mut Vec<u8>, field: usize| {
            let relative = (out.len() - start) as u32;
            out[start + field..start + field + 4].copy_from_slice(&relative.to_le_bytes());
        };
        let z = src[36] & 2 != 0;
        if z {
            let n = out.len() - start - 52;
            mark(&mut out, 12);
            let data = word(src, 12);
            out.extend_from_slice(&src[data..data + n]);
        }
        if src[36] & 1 != 0 {
            let width = word(src, 28);
            let n = width * word(src, 32);
            let data = word(src, 8);
            let left = (word(src, 20) as i32).wrapping_sub(word(src, 0) as i32);
            mark(&mut out, 8);
            for (i, &mask) in src[data..data + n].iter().enumerate() {
                out.push(if mask == 0 {
                    0
                } else {
                    paint(
                        left + (i % width) as i32,
                        t.relative_extra_y + (i / width) as i32,
                    )
                });
            }
            if z {
                mark(&mut out, 16);
                let data = word(src, 16);
                out.extend_from_slice(&src[data..data + n]);
            }
        }
        let mean = radar.map(|v| (v / count) as u8);
        out[start + 43..start + 46].copy_from_slice(&mean);
        out[start + 46..start + 49].copy_from_slice(&mean);
        frames.push(rgba);
    }
    Ok((out, encode_frames(w, h, &frames)?))
}

#[test]
fn sketch_cliff_projects_separate_art_over_sparse_z_buffered_faces() {
    use vera20k_core::assets::picture_file::PictureFrames;
    // Three slots with a hole. The last cell has a face rising 60 pixels
    // above the diamond, extending left, with a diagonal lip and transparent corners.
    let mut bytes = Vec::new();
    for n in [3u32, 1, 60, 30, 28, 0, 980] {
        bytes.extend(n.to_le_bytes());
    }
    bytes.resize(980, 0);
    bytes[28 + 40] = 4;
    let mut header = [0u8; 52];
    for (i, v) in [30i32, 15, 1852, 952, 1852 + 64 * 78, 26, -45, 64, 78, 3]
        .into_iter()
        .enumerate()
    {
        header[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    header[41] = 7;
    bytes.extend(header);
    bytes.extend([0; 900]);
    bytes.extend([9; 900]);
    for y in 0..78 {
        for x in 0..64 {
            bytes.push(if (x / 4..x / 4 + 62).contains(&y) {
                42
            } else {
                0
            });
        }
    }
    bytes.extend([33; 64 * 78]);
    let original = TmpFile::from_bytes(&bytes).unwrap();
    let ground = RgbImage::from_pixel(96, 96, image::Rgb([82, 161, 54]));
    let face = RgbImage::from_fn(96, 96, |x, y| {
        let layer = ((y + (x / 12) % 3) % 14) as u8;
        image::Rgb([132 + layer * 6, 62 + layer * 4, 40 + layer])
    });
    let palette = (0..=255u8).flat_map(|c| [c, c, c, 255]).collect::<Vec<_>>();
    let (indexed, rgba) = encode(
        &bytes,
        &palette,
        &ground,
        &face,
        (7, false),
        &Foot::default(),
        &[],
    )
    .unwrap();
    let rebuilt = TmpFile::from_bytes(&indexed).unwrap();
    let pictures = PictureFrames::decode(&rgba).unwrap();
    assert_eq!(
        (pictures.width, pictures.height, pictures.frames.len()),
        (64, 90, 3)
    );
    assert!(pictures.frames[1].iter().all(|&v| v == 0));
    assert!(rebuilt.tiles[1].is_none());
    let old = original.tiles[2].as_ref().unwrap();
    let new = rebuilt.tiles[2].as_ref().unwrap();
    assert_eq!(new.depth, old.depth);
    assert_eq!((new.offset_x, new.offset_y, new.terrain_type), (-4, -60, 7));
    assert_ne!(new.radar_left, old.radar_left);
    for (i, p) in pictures.frames[2].as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(p[3] != 0, new.pixels[i] != 0);
        assert_eq!(p[3] != 0, old.pixels[i] != 0 || old.depth[i] != 0);
    }
    let pixel = |img: &PictureFrames, x: usize, y: usize| {
        let i = 4 * (y * 64 + x);
        <[u8; 4]>::try_from(&img.frames[2][i..i + 4]).unwrap()
    };
    let wet = PictureFrames::decode(
        &encode(
            &bytes,
            &palette,
            &ground,
            &face,
            (7, true),
            &Foot::default(),
            &[],
        )
        .unwrap()
        .1,
    )
    .unwrap();
    assert_eq!(pixel(&wet, 16, 28), pixel(&pictures, 16, 28));
    assert_eq!(pixel(&wet, 16, 63)[3], 255);
    assert!(pixel(&wet, 16, 63)[0] < pixel(&pictures, 16, 63)[0]);
    let blue = RgbImage::from_pixel(96, 96, image::Rgb([36, 80, 220]));
    let (other, art) = encode(
        &bytes,
        &palette,
        &ground,
        &blue,
        (7, false),
        &Foot::default(),
        &[],
    )
    .unwrap();
    assert_ne!(indexed, other);
    let alternate = PictureFrames::decode(&art).unwrap();
    assert!(pixel(&alternate, 16, 28)[2] > 180 && pixel(&pictures, 16, 28)[0] > 120);
    // Original image indices cannot leak into either output.
    for p in &mut bytes[980 + 1852..980 + 1852 + 64 * 78] {
        if *p != 0 {
            *p = 188;
        }
    }
    assert_eq!(
        encode(
            &bytes,
            &palette,
            &ground,
            &face,
            (7, false),
            &Foot::default(),
            &[]
        )
        .unwrap(),
        (indexed, rgba)
    );
}
