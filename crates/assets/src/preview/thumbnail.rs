//! Small, alpha-tight images for the resource library. Use the normal bounded
//! decoders, including the isolated picture session and native voxel raster.
use super::{
    AssetKind, Loaded, PreviewSelection,
    backend::{Backend, check},
    scene3d::{RasterSelection3d, Selection3d},
};
use anyhow::{Context, Result, bail};
use egui::{Color32, ColorImage};
use image::{RgbaImage, imageops};

const MAX_EDGE: u32 = 160;

pub(super) fn decode(
    backend: &mut Backend,
    selection: &PreviewSelection,
    cancelled: &dyn Fn() -> bool,
) -> Result<ColorImage> {
    let loaded = match selection.kind {
        AssetKind::Vxl => backend.decode_vxl_raster(
            &RasterSelection3d {
                selection: Selection3d {
                    name: selection.name.clone(),
                    palette: selection.palette.clone(),
                    attach_companions: false,
                    bound_voxels: None,
                    hva: None,
                    vpl: None,
                },
                aircraft: None,
                frame: 0,
                facing: 64,
                use_buffer: false,
                remap: None,
            },
            cancelled,
        )?,
        AssetKind::Tmp
        | AssetKind::Shp
        | AssetKind::Palette
        | AssetKind::Pcx
        | AssetKind::Picture => backend.decode(selection, cancelled)?,
        _ => bail!("unsupported thumbnail format"),
    };
    let count = loaded.metadata.count;
    if let Some(icon) = thumbnail(loaded, cancelled)? {
        return Ok(icon);
    }
    // Some SHP effects start on a transparent frame. Bound the search even
    // when the file contains thousands of empty frames.
    if selection.kind == AssetKind::Shp {
        let mut probe = selection.clone();
        for index in [1, 2, count / 4, count / 2] {
            if index <= probe.index || index >= count {
                continue;
            }
            probe.index = index;
            check(cancelled)?;
            if let Ok(frame) = backend.decode(&probe, cancelled)
                && let Some(icon) = thumbnail(frame, cancelled)?
            {
                return Ok(icon);
            }
        }
    }
    bail!("transparent thumbnail")
}

fn thumbnail(frame: Loaded, cancelled: &dyn Fn() -> bool) -> Result<Option<ColorImage>> {
    let image = frame.image;
    fit(image.width, image.height, image.rgba, cancelled)
}

fn fit(
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<ColorImage>> {
    check(cancelled)?;
    let mut image = RgbaImage::from_raw(width, height, rgba).context("invalid thumbnail buffer")?;
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for (y, row) in image.rows_mut().enumerate() {
        if y.is_multiple_of(64) {
            check(cancelled)?;
        }
        for (x, pixel) in row.enumerate() {
            let [r, g, b, a] = pixel.0;
            // Average premultiplied channels so transparent RGB cannot tint edges.
            if a != 255 {
                pixel.0 = Color32::from_rgba_unmultiplied(r, g, b, a).to_array();
            }
            if a != 0 {
                left = left.min(x as u32);
                top = top.min(y as u32);
                right = right.max(x as u32 + 1);
                bottom = bottom.max(y as u32 + 1);
            }
        }
    }
    if right == 0 {
        return Ok(None);
    }
    let (w, h) = (right - left, bottom - top);
    let crop = imageops::crop_imm(&image, left, top, w, h);
    let edge = w.max(h);
    let small = if edge > MAX_EDGE {
        let scale = |n: u32| ((n * MAX_EDGE + edge / 2) / edge).max(1);
        imageops::thumbnail(&*crop, scale(w), scale(h))
    } else {
        crop.to_image()
    };
    check(cancelled)?;
    Ok(Some(ColorImage::from_rgba_premultiplied(
        [small.width() as usize, small.height() as usize],
        small.as_raw(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        preview::{PaletteSelection, PreviewLimits, PreviewSource},
        test_support::{Fixture, write_shp},
    };

    #[test]
    fn small_sprites_skip_blank_frames_and_transparent_margins() {
        let fixture = Fixture::with_startup_archives();
        let path = fixture.0.join("fade.shp");
        write_shp(&path, 2);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[56..60].copy_from_slice(&[0, 0, 1, 0]);
        std::fs::write(&path, bytes).unwrap();
        let source = PreviewSource {
            directory: fixture.0.clone(),
            resources: None,
            theater: "TEMPERATE".into(),
            bundled_ice: false,
            revision: String::new(),
        };
        let mut backend = Backend::open(&source, PreviewLimits::default(), &|| false).unwrap();
        let selection = PreviewSelection {
            kind: AssetKind::Shp,
            name: "fade.shp".into(),
            index: 0,
            palette: PaletteSelection::Unit,
            options: Default::default(),
        };
        let icon = decode(&mut backend, &selection, &|| false).unwrap();
        assert_eq!(icon.resolution(), [1, 1]);
        assert_eq!(icon.pixels(), &[Color32::from_rgb(60, 80, 100)]);
        assert!(decode(&mut backend, &selection, &|| true).is_err());
    }

    #[test]
    fn transparent_rgb_does_not_bleed_into_downsampled_edges() {
        let mut rgba = [255, 0, 0, 255, 0, 255, 0, 0].repeat(160 * 80);
        *rgba.last_mut().unwrap() = 255;
        let icon = fit(320, 80, rgba, &|| false).unwrap().unwrap();
        assert_eq!(icon.resolution(), [160, 40]);
        assert_eq!(icon.pixels()[0].to_array(), [128, 0, 0, 128]);
    }
}
