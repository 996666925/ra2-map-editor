//! Project a seamless top-down texture onto a one-cell TMP footprint.
//! The TMP palette plane is usable independently of the full-color picture.
use super::*;
use image::{ImageFormat, ImageReader, RgbImage, imageops::FilterType};
use ra2_map_scene::flatten_tools::RAMPS;
use vera20k_core::assets::picture_file::encode_frames;

pub(super) fn texture(path: &Path, repeat: u16) -> Result<RgbImage> {
    ensure!(
        path.is_absolute() && path.is_file(),
        "Expected an absolute local PNG path"
    );
    ensure!(
        std::fs::metadata(path)?.len() <= 64 << 20,
        "PNG exceeds 64 MiB"
    );
    let open = || -> Result<_> {
        let mut reader = ImageReader::open(path)?;
        reader.set_format(ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        reader.limits(limits);
        Ok(reader)
    };
    let img = open()?.decode()?;
    ensure!(
        img.width() >= 16 && img.height() >= 16 && img.width() <= 4096 && img.height() <= 4096,
        "Texture must be 16..4096 pixels per side"
    );
    if img.color().has_alpha() {
        ensure!(
            img.to_rgba8().pixels().all(|p| p[3] == 255),
            "Texture must be opaque across its entire surface"
        );
    }
    let size = u32::from(repeat) * 48;
    let mut pixels = img
        .resize_exact(size, size, FilterType::Triangle)
        .into_rgb8();
    blend::close_seams(&mut pixels);
    Ok(pixels)
}

pub(super) fn nearest(palette: &[u8], [r, g, b]: [u8; 3]) -> u8 {
    (1..=255u8)
        .min_by_key(|&i| {
            let offset = usize::from(i) * 4;
            [r, g, b]
                .iter()
                .zip(&palette[offset..])
                .map(|(&v, &p)| i32::from(v.abs_diff(p)).pow(2))
                .sum::<i32>()
        })
        .unwrap()
}

pub(super) fn write(
    root: &Path,
    stem: &str,
    extension: &str,
    palette: &[u8],
    textures: &[blend::Texture],
    key: Variant,
) -> Result<()> {
    let [nw, ne, se, sw] = RAMPS[usize::from(key.slope)].map(f32::from);
    // Screen vertices are top, right, bottom, left. Project shared edges
    // identically on both tiles. One level rises by 15 screen pixels.
    let lift = (nw * 15.).max((ne.max(sw) - 1.) * 15.) as i32;
    let height = (30 + lift) as u32;
    let mut rgba = image::RgbaImage::new(60, height);
    let mut indexed = vec![0u8; (60 * height) as usize];
    let mut radar = [0u32; 3];
    let mut count = 0;
    let mut colors = std::collections::HashMap::new();
    for x in 0..60 {
        let dx = (x as f32 + 0.5 - 30.) / 30.;
        let side = if dx < 0. { sw } else { ne };
        let a = dx.abs();
        let start = 15. * (a - nw * (1. - a) - side * a);
        let end = 15. * (2. - a - se * (1. - a) - side * a);
        // A steep face viewed exactly edge-on has no interior pixels.
        // Horizontal ramp edges can be a few ulps below an integer.
        // Both adjacent footprints must round to the very same scanline.
        let y0 = ((start + 0.0001).floor() as i32).max(-lift);
        let y1 = ((end + 0.0001).floor() as i32).min(30);
        for y in y0..y1 {
            let t = ((y as f32 + 0.5 - start) / (end - start)).clamp(0., 1.);
            let sum = a + 2. * (1. - a) * t;
            let rgb = key.sample(textures, (sum + dx) * 0.5, (sum - dx) * 0.5);
            let index = ((y + lift) * 60 + x as i32) as usize;
            indexed[index] = *colors.entry(rgb).or_insert_with(|| nearest(palette, rgb));
            rgba.put_pixel(
                x,
                (y + lift) as u32,
                image::Rgba([rgb[0], rgb[1], rgb[2], 255]),
            );
            for i in 0..3 {
                radar[i] += u32::from(rgb[i]);
            }
            count += 1;
        }
    }
    let radar = if count == 0 {
        key.sample(textures, 0.5, 0.5)
    } else {
        radar.map(|c| (c / count) as u8)
    };
    let mut tmp = Vec::new();
    for field in [1u32, 1, 60, 30, 20] {
        tmp.extend(field.to_le_bytes());
    }
    let mut header = [0u8; 52];
    header[41] = key.terrain;
    header[42] = key.slope;
    header[43..46].copy_from_slice(&radar);
    header[46..49].copy_from_slice(&radar);
    if key.slope != 0 {
        header[8..12].copy_from_slice(&952u32.to_le_bytes());
        header[24..28].copy_from_slice(&(-lift).to_le_bytes());
        header[28..32].copy_from_slice(&60u32.to_le_bytes());
        header[32..36].copy_from_slice(&height.to_le_bytes());
        header[36] = 1;
    }
    tmp.extend(header);
    if key.slope == 0 {
        for y in 0..30usize {
            let half = 2 * (y + 1).min(29 - y);
            let mid = y * 60 + 30;
            tmp.extend(&indexed[mid - half..mid + half]);
        }
    } else {
        tmp.resize(20 + 952, 0);
        tmp.extend(indexed);
    }
    std::fs::write(root.join(format!("{stem}.{extension}")), tmp)?;
    std::fs::write(
        root.join(format!("{stem}.png")),
        encode_frames(60, height, &[rgba.into_raw()])?,
    )?;
    Ok(())
}

#[test]
fn sketch_all_ramp_variants_have_matching_native_and_full_color_footprints() {
    use vera20k_core::assets::tmp_file::TmpFile;
    let dir = tempfile::tempdir().unwrap();
    let texture = RgbImage::from_fn(96, 96, |x, y| image::Rgb([x as u8, 128, y as u8]));
    let textures = [blend::Texture {
        pixels: texture,
        terrain: 14,
    }];
    for slope in 0..RAMPS.len() as u8 {
        let key = Variant::new([1, 1], slope, [Cover::Paint(0); 9], &textures, 4);
        write(dir.path(), "tile", "tem", &[20; 1024], &textures, key).unwrap();
        let tmp =
            TmpFile::from_bytes(&std::fs::read(dir.path().join("tile.tem")).unwrap()).unwrap();
        let tile = tmp.tiles[0].as_ref().unwrap();
        let rgba = image::open(dir.path().join("tile.png"))
            .unwrap()
            .into_rgba8();
        assert_eq!(rgba.dimensions(), (tile.pixel_width, tile.pixel_height));
        assert_eq!(tile.ramp_type, slope);
        assert_eq!(tile.terrain_type, 14);
        assert!(
            tile.pixels
                .iter()
                .zip(rgba.pixels())
                .all(|(&index, pixel)| (index == 0) == (pixel[3] == 0)),
            "footprint of slope {slope}"
        );
        let covered = tile.pixels.iter().filter(|&&p| p != 0).count();
        if slope == 0 {
            assert_eq!(covered, 900);
        }
        // Ramp 13 projects the two opposite corners onto the same screen row.
        if slope != 13 {
            assert!(covered > 0, "empty slope {slope}");
        }
    }
}
