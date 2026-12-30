//! Publication uses the same immutable static scene as the interactive renderer.
use crate::file_output::StagedFile;
use anyhow::{Context, Result, ensure};
use ra2_map_assets::assets::Install;
use ra2_map_assets::map_resources::MapResources;
use ra2_map_i18n::tr;
use ra2_map_scene::{
    map::{MapScene, load_scene_bytes},
    visual::ViewOptions,
};
use std::{
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    time::Instant,
};

mod map_zip;

#[derive(Default)]
pub struct Publisher {
    cached: Option<(PathBuf, Install)>,
}
impl Publisher {
    pub fn check_profile(
        &mut self,
        directory: &Path,
        expected: Option<&str>,
    ) -> Result<ra2_map_assets::profile::Revision> {
        self.check_profile_with_resources(directory, None, expected)
    }
    pub fn check_profile_with_resources(
        &mut self,
        directory: &Path,
        resources: Option<&MapResources>,
        expected: Option<&str>,
    ) -> Result<ra2_map_assets::profile::Revision> {
        let revision =
            ra2_map_assets::profile::Revision::scan_with_resources(directory, resources, &|| {
                false
            })?;
        revision.check(expected)?;
        if self
            .cached
            .as_ref()
            .is_some_and(|(_, install)| *install.revision != revision)
        {
            self.cached = None;
        }
        Ok(revision)
    }
    pub fn scene(&mut self, bytes: Vec<u8>, directory: &Path) -> Result<MapScene> {
        self.scene_with_resources(bytes, directory, None)
    }
    pub fn scene_with_resources(
        &mut self,
        bytes: Vec<u8>,
        directory: &Path,
        resources: Option<MapResources>,
    ) -> Result<MapScene> {
        if self.cached.as_ref().is_none_or(|(path, install)| {
            path != directory || install.map_resources() != resources.as_ref()
        }) {
            let install = Install::open_with_resources(directory, resources, &|| false)?;
            self.cached = Some((directory.to_owned(), install));
        }
        let scene = load_scene_bytes(
            &mut self.cached.as_mut().unwrap().1,
            "publication.map",
            tr!(files.publication_snapshot).into(),
            bytes,
            Instant::now(),
        )?;
        ensure!(
            !scene.images.is_empty(),
            tr!(files.cannot_generate_map_preview_without)
        );
        Ok(scene)
    }
    pub fn map_bytes(&mut self, bytes: Vec<u8>, directory: &Path) -> Result<Vec<u8>> {
        let scene = self.scene(bytes, directory)?;
        embed_scene_preview(&scene)
    }
    pub fn png(
        &mut self,
        bytes: Vec<u8>,
        directory: &Path,
        path: &Path,
        max_edge: u32,
        options: ViewOptions,
    ) -> Result<[u32; 2]> {
        let scene = self.scene(bytes, directory)?;
        scene_png(&scene, path, max_edge, options, true)
    }
}

pub(crate) fn scene_png(
    scene: &MapScene,
    path: &Path,
    max_edge: u32,
    options: ViewOptions,
    overwrite: bool,
) -> Result<[u32; 2]> {
    let (bytes, size) = scene_png_bytes(scene, max_edge, options)?;
    StagedFile::write(path, &bytes)?.publish(overwrite)?;
    Ok(size)
}
/// Shared static renderer and limits for CLI and prepared batch output.
pub fn scene_png_bytes(
    scene: &MapScene,
    max_edge: u32,
    options: ViewOptions,
) -> Result<(Vec<u8>, [u32; 2])> {
    ensure!(max_edge <= 16384, tr!(files.png_edge_limit_between_0_16384));
    let rect = scene.visual.bounds.unwrap_or(scene.bounds);
    let size = if max_edge == 0 {
        [rect.width().ceil() as u32, rect.height().ceil() as u32]
    } else {
        fit(rect, max_edge)
    };
    ensure!(
        size[0] > 0 && size[1] > 0 && u64::from(size[0]) * u64::from(size[1]) <= 64 * 1024 * 1024,
        tr!(files.png_exceeds_64_mi_pixels_lower)
    );
    let rgba = scene.visual.raster(rect, size, options)?;
    let img = image::RgbaImage::from_raw(size[0], size[1], rgba)
        .context(tr!(files.invalid_export_image_dimensions))?;
    let mut output = std::io::Cursor::new(Vec::new());
    img.write_to(&mut output, image::ImageFormat::Png)?;
    Ok((output.into_inner(), size))
}

/// Generate the complete engine terrain preview used by the navigator.
pub fn render_preview(scene: &MapScene) -> Result<image::RgbaImage> {
    radar_image(&ra2_map_scene::radar::terrain(scene)?)
}

fn radar_image(radar: &ra2_map_scene::radar::RadarImage) -> Result<image::RgbaImage> {
    let size = radar.image.resolution();
    let rgba = radar
        .image
        .pixels()
        .iter()
        .flat_map(|pixel| pixel.to_array())
        .collect();
    image::RgbaImage::from_raw(size[0] as u32, size[1] as u32, rgba)
        .context(tr!(files.invalid_map_preview_dimensions))
}

pub fn embed_scene_preview(scene: &MapScene) -> Result<Vec<u8>> {
    let radar = ra2_map_scene::radar::terrain(scene)?;
    let preview = radar_image(&radar)?;
    ra2_map_document::preview::embed_rendered(
        scene.source.bytes(),
        preview.width(),
        preview.height(),
        preview.as_raw(),
        radar.start_header.as_ref(),
    )
}

/// Export the authored thumbnail verbatim, including custom PreviewPack artwork.
/// This does not render the map or require game resources.
pub fn preview_png(bytes: &[u8], path: &Path) -> Result<[u32; 2]> {
    let (png, size) = preview_png_bytes(bytes)?;
    StagedFile::write(path, &png)
        .context(tr!(files.failed_write_exported_png))?
        .publish(true)?;
    Ok(size)
}

/// Encode only the authored thumbnail, for both GUI and prepared file exports.
pub fn preview_png_bytes(bytes: &[u8]) -> Result<(Vec<u8>, [u32; 2])> {
    let ini = vera20k_core::rules::ini_parser::IniFile::from_bytes(bytes)
        .context(tr!(files.failed_parse_map_preview_ini))?;
    let preview = vera20k_core::map::preview::decode_preview_image_from_ini(&ini)
        .context(tr!(files.failed_decode_embedded_map_preview))?
        .context(tr!(files.map_no_embedded_preview_preview_pack))?;
    let size = [preview.width, preview.height];
    let img = image::RgbaImage::from_raw(size[0], size[1], preview.rgba)
        .context(tr!(files.invalid_map_preview_dimensions))?;
    let mut output = std::io::Cursor::new(Vec::new());
    img.write_to(&mut output, image::ImageFormat::Png)?;
    Ok((output.into_inner(), size))
}

pub(crate) fn write_png(img: &image::RgbaImage, path: &Path) -> Result<()> {
    StagedFile::write_with(path, |file| {
        let mut writer = BufWriter::new(file);
        img.write_to(&mut writer, image::ImageFormat::Png)?;
        writer.flush()?;
        Ok(())
    })
    .context(tr!(files.failed_write_exported_png))?
    .publish(true)?;
    Ok(())
}

pub fn fit(rect: egui::Rect, max_edge: u32) -> [u32; 2] {
    let scale = (max_edge as f32 / rect.width().max(rect.height())).min(1.);
    [
        (rect.width() * scale).round().max(1.) as u32,
        (rect.height() * scale).round().max(1.) as u32,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hd_png_is_encoded_before_replacement_and_never_uses_a_fixed_sibling() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preview.png");
        let old_temp = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&old_temp, b"unrelated file").unwrap();
        std::fs::write(&path, b"previous").unwrap();
        let img = image::RgbaImage::from_pixel(2, 1, image::Rgba([10, 20, 30, 255]));
        write_png(&img, &path).unwrap();
        assert_eq!(image::open(&path).unwrap().to_rgba8(), img);
        assert_eq!(std::fs::read(&old_temp).unwrap(), b"unrelated file");
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 2);
    }
}
