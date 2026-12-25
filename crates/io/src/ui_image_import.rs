//! Map-local image imports. Source images and game/Mod installations are never edited.
use anyhow::{Context, Result, ensure};
use image::{AnimationDecoder, ImageDecoder, ImageFormat, RgbaImage};
use ra2_map_assets::map_resources::{MapResources, ResourcePath};
use ra2_map_i18n::tr;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use vera20k_core::assets::pcx_file::PcxFile;

pub const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "apng", "jpg", "jpeg", "jfif", "bmp", "webp", "gif", "tif", "tiff", "ico", "pcx",
];

pub(crate) const MAX_BYTES: u64 = 64 * 1024 * 1024;
pub(crate) const MAX_EDGE: u32 = 4096;
// Match VERA's ui_pictures::FRAMES_MAX and ANIMATION_BYTES_MAX (MAX_BYTES).
pub(crate) const MAX_ANIMATION_FRAMES: usize = 1024;

pub struct ImportedImage {
    pub name: String,
    pub folder: PathBuf,
    pub partial_alpha: bool,
}

pub struct ConvertedImage {
    pub extension: &'static str,
    pub size: [u32; 2],
    pub bytes: Vec<u8>,
    pub partial_alpha: bool,
}

// The ICO decoder only accepts RGBA8 PNG entries. Give the highest-depth,
// largest embedded PNG to the normal bounded decoder, including RGB icons.
fn icon_png(bytes: &[u8]) -> Option<&[u8]> {
    let count = usize::from(u16::from_le_bytes(bytes.get(4..6)?.try_into().ok()?));
    let directory = bytes.get(6..6 + count * 16)?;
    let edge = |v: u8| if v == 0 { 256 } else { u32::from(v) };
    let entry = directory
        .as_chunks::<16>()
        .0
        .iter()
        .max_by_key(|e| (u16::from_le_bytes([e[6], e[7]]), edge(e[0]) * edge(e[1])))?;
    let length = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
    let start = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
    let png = bytes.get(start..start.checked_add(length)?)?;
    (start >= 6 + directory.len()
        && image::guess_format(png).ok()? == ImageFormat::Png
        && png.get(16..20)? == edge(entry[0]).to_be_bytes()
        && png.get(20..24)? == edge(entry[1]).to_be_bytes())
    .then_some(png)
}

pub(crate) fn decode(bytes: &[u8]) -> Result<RgbaImage> {
    if bytes.starts_with(&[0x0a]) {
        // Also allow reimporting a direct RGB PCX produced by older editors.
        let pcx = PcxFile::from_bytes_bounded(bytes, MAX_BYTES as usize)?;
        let (width, height) = (u32::from(pcx.width), u32::from(pcx.height));
        ensure!(
            width <= MAX_EDGE && height <= MAX_EDGE,
            tr!(files.image_dimensions_between_1_4096_pixels)
        );
        let mut rgba = pcx.to_rgba(None);
        for pixel in rgba.as_chunks_mut::<4>().0 {
            if pixel[..3] == [255, 0, 255] {
                pixel[3] = 0;
            }
        }
        return RgbaImage::from_raw(width, height, rgba)
            .context(tr!(files.image_dimensions_between_1_4096_pixels));
    }

    let format = image::guess_format(bytes)?;
    ensure!(
        matches!(
            format,
            ImageFormat::Png
                | ImageFormat::Jpeg
                | ImageFormat::Bmp
                | ImageFormat::WebP
                | ImageFormat::Tiff
                | ImageFormat::Ico
        ),
        tr!(files.unsupported_import_image)
    );
    let (bytes, format) = if format == ImageFormat::Ico
        && let Some(png) = icon_png(bytes)
    {
        (png, ImageFormat::Png)
    } else {
        (bytes, format)
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(MAX_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    ensure!(
        decoder.total_bytes() <= MAX_BYTES,
        tr!(files.image_exceeds_64_mib)
    );
    let orientation = if matches!(format, ImageFormat::Jpeg | ImageFormat::Tiff) {
        decoder
            .orientation()
            .unwrap_or(image::metadata::Orientation::NoTransforms)
    } else {
        image::metadata::Orientation::NoTransforms
    };
    let mut image = image::DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image.into_rgba8())
}

fn convert_gif(bytes: &[u8]) -> Result<ConvertedImage> {
    let read_error = || tr!(files.failed_read_image_maximum_4096_4096);
    // APNG needs its frame count up front. Inspect headers without decompressing
    // pixels so even small, highly compressed GIFs stay within the UI budget.
    let mut options = gif::DecodeOptions::new();
    options.skip_frame_decoding(true);
    options.check_frame_consistency(true);
    let mut reader = options.read_info(bytes).with_context(read_error)?;
    let (width, height) = (u32::from(reader.width()), u32::from(reader.height()));
    ensure!(
        (1..=MAX_EDGE).contains(&width) && (1..=MAX_EDGE).contains(&height),
        tr!(files.image_dimensions_between_1_4096_pixels)
    );
    let frame_bytes = u64::from(width) * u64::from(height) * 4;
    let mut delays = Vec::new();
    while let Some(frame) = reader.next_frame_info().with_context(read_error)? {
        delays.push(frame.delay);
        ensure!(
            delays.len() <= MAX_ANIMATION_FRAMES && frame_bytes * delays.len() as u64 <= MAX_BYTES,
            tr!(files.gif_animation_too_large)
        );
    }
    ensure!(!delays.is_empty(), read_error());
    let plays = match reader.repeat() {
        gif::Repeat::Infinite => 0,
        // GIF specifies repetitions after the initial play. APNG counts all plays.
        gif::Repeat::Finite(repeats) => u32::from(repeats) + 1,
    };
    drop(reader);

    let mut output = Vec::new();
    let mut encoder = png::Encoder::new(&mut output, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let animated = delays.len() > 1;
    if animated {
        encoder.set_animated(delays.len() as u32, plays)?;
    }
    let mut writer = encoder.write_header()?;
    // The GIF iterator composites offsets, transparency and disposal. Each
    // resulting canvas replaces the entire previous APNG frame (Source).
    let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes))
        .with_context(read_error)?;
    let mut frames = decoder.into_frames();
    for delay in delays {
        let frame = frames
            .next()
            .transpose()
            .with_context(read_error)?
            .with_context(read_error)?;
        if animated {
            // Keep GIF centiseconds, including durations beyond u16 milliseconds.
            writer.set_frame_delay(delay, 100)?;
        }
        writer.write_image_data(frame.buffer().as_raw())?;
    }
    writer.finish()?;
    ensure!(
        output.len() as u64 <= MAX_BYTES,
        tr!(files.converted_image_exceeds_64_mib)
    );
    Ok(ConvertedImage {
        extension: "png",
        size: [width, height],
        bytes: output,
        partial_alpha: false, // GIF transparency is binary.
    })
}

/// Preserve native streams byte for byte, convert animated GIFs to APNG,
/// and normalize other formats to static PNG.
pub fn convert_image(bytes: &[u8]) -> Result<ConvertedImage> {
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        tr!(files.image_exceeds_64_mib)
    );
    let format = image::guess_format(bytes);
    if matches!(format, Ok(ImageFormat::Gif)) {
        return convert_gif(bytes);
    }
    let rgba = decode(bytes).context(tr!(files.failed_read_image_maximum_4096_4096))?;
    let (width, height) = rgba.dimensions();
    ensure!(
        (1..=MAX_EDGE).contains(&width) && (1..=MAX_EDGE).contains(&height),
        tr!(files.image_dimensions_between_1_4096_pixels)
    );
    let partial_alpha = rgba.pixels().any(|pixel| !matches!(pixel[3], 0 | 255));
    let (extension, bytes) = match format {
        Ok(ImageFormat::Png) => ("png", bytes.to_vec()),
        Ok(ImageFormat::WebP) => ("webp", bytes.to_vec()),
        _ => {
            let mut output = std::io::Cursor::new(Vec::new());
            rgba.write_to(&mut output, ImageFormat::Png)?;
            ("png", output.into_inner())
        }
    };
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        tr!(files.converted_image_exceeds_64_mib)
    );
    Ok(ConvertedImage {
        extension,
        bytes,
        partial_alpha,
        size: [width, height],
    })
}

/// Keep imported images above map overlays, without altering their ordering.
/// Both the saved sidecar and an open resource-settings draft use this helper.
pub fn attach_folder(config: &mut MapResources, folder: &Path) {
    config.high_priority.retain(|entry| entry.path != folder);
    config.high_priority.insert(0, ResourcePath::map(folder));
}

/// Frozen image conversion and publication targets. Preparation never creates files.
pub struct PreparedImageImport {
    pub name: String,
    pub folder: PathBuf,
    pub path: PathBuf,
    pub map: PathBuf,
    pub source: PathBuf,
    pub bytes: Vec<u8>,
    pub size: [u32; 2],
    pub partial_alpha: bool,
    source_digest: String,
    map_digest: String,
    sidecar_digest: Option<String>,
    target_digest: Option<String>,
    sidecar_bytes: Vec<u8>,
}
fn digest(bytes: &[u8]) -> String {
    vera20k_core::util::sha256::sha256_hex(bytes)
}
fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        tr!(files.import_input_exceeds_byte_budget)
    );
    Ok(bytes)
}
fn optional_digest(path: &Path, limit: u64) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file() && !metadata.file_type().is_symlink(),
                tr!(files.import_path_regular_file)
            );
            Ok(Some(digest(&bounded(path, limit)?)))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}
// Existing directories must remain inside the selected map; absent ones stay absent in prepare.
fn local_folder(map: &Path) -> Result<PathBuf> {
    let parent = map.parent().context(tr!(files.map_no_parent))?;
    let mut name = map
        .file_name()
        .context(tr!(files.map_no_filename))?
        .to_os_string();
    name.push(".assets");
    let assets = parent.join(name);
    let assets = if assets.exists() {
        let actual = assets.canonicalize()?;
        ensure!(
            actual.starts_with(parent) && actual != parent && actual.is_dir(),
            tr!(files.map_assets_directory_escapes_map_directory)
        );
        actual
    } else {
        assets
    };
    let folder = assets.join("ui");
    if folder.exists() {
        let actual = folder.canonicalize()?;
        ensure!(
            actual.starts_with(&assets) && actual != assets && actual.is_dir(),
            tr!(files.ui_directory_escapes_map_assets)
        );
        Ok(actual)
    } else {
        Ok(folder)
    }
}
impl PreparedImageImport {
    pub fn prepare(source: &Path, map: &Path, reserved: &[String]) -> Result<Self> {
        ensure!(map.is_file(), tr!(files.save_map_before_importing_images));
        let map = map.canonicalize()?;
        let source = source.canonicalize()?;
        let input = bounded(&source, MAX_BYTES)?;
        let source_digest = digest(&input);
        let converted = convert_image(&input)?;
        let size = converted.size;
        let sidecar = MapResources::sidecar(&map);
        let sidecar_digest = optional_digest(&sidecar, 65536)?;
        let mut config = MapResources::read(&map)?.unwrap_or_default();
        ensure!(
            optional_digest(&sidecar, 65536)? == sidecar_digest,
            tr!(files.resource_sidecar_changed_preparing)
        );
        let folder = local_folder(&map)?;
        let stem: String = source
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("image")
            .chars()
            .take(24)
            .map(|ch| {
                if ch.is_ascii_alphanumeric() {
                    ch.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        let stem = stem.trim_matches('_');
        let stem = if stem.is_empty() { "image" } else { stem };
        let hash = ra2_map_assets::profile::hash(&converted.bytes);
        let prefix = format!("mui_{stem}_{hash:016x}");
        let extension = converted.extension;
        let reserved: BTreeSet<_> = reserved
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect();
        let mut selected = None;
        for suffix in 0..1000 {
            let name = if suffix == 0 {
                format!("{prefix}.{extension}")
            } else {
                format!("{prefix}_{suffix}.{extension}")
            };
            let path = folder.join(&name);
            let existing = optional_digest(&path, MAX_BYTES)?;
            if existing.as_deref() == Some(digest(&converted.bytes).as_str()) {
                selected = Some((name, path, existing));
                break;
            }
            if existing.is_some() || reserved.contains(&name) {
                continue;
            }
            selected = Some((name, path, None));
            break;
        }
        let (name, path, target_digest) =
            selected.context(tr!(files.could_not_find_unused_filename_imported))?;
        attach_folder(&mut config, &folder);
        let sidecar_bytes = config.stored_bytes_with_pending_directory(&map, &folder)?;
        let map_digest =
            optional_digest(&map, 256 * 1024 * 1024)?.context(tr!(files.map_disappeared))?;
        let prepared = Self {
            name,
            folder,
            path,
            map,
            source,
            bytes: converted.bytes,
            size,
            partial_alpha: converted.partial_alpha,
            source_digest,
            map_digest,
            sidecar_digest,
            target_digest,
            sidecar_bytes,
        };
        prepared.check()?;
        Ok(prepared)
    }
    pub fn sidecar(&self) -> PathBuf {
        MapResources::sidecar(&self.map)
    }
    pub fn output(&self) -> serde_json::Value {
        // Keep the original operation and PNG digest for existing MCP clients.
        let mut output = serde_json::json!({
            "operation":"import_ui_png", "name":self.name, "path":self.path,
            "folder":self.folder, "sidecar":self.sidecar(), "size":self.size,
            "partial_alpha":self.partial_alpha, "source_sha256":self.source_digest,
            "image_sha256":digest(&self.bytes), "sidecar_sha256":digest(&self.sidecar_bytes),
            "resource_refresh_required":true, "binding_tool":"map_ui_edit.art_reference",
            "undo_policy":"file_effects_not_map_history"
        });
        if self.name.ends_with(".png") {
            output["png_sha256"] = output["image_sha256"].clone();
        }
        output
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            optional_digest(&self.source, MAX_BYTES)?.as_ref() == Some(&self.source_digest),
            tr!(files.image_source_changed_after_preparation)
        );
        ensure!(
            optional_digest(&self.map, 256 * 1024 * 1024)?.as_ref() == Some(&self.map_digest),
            tr!(files.map_file_changed_after_preparation)
        );
        ensure!(
            optional_digest(&self.sidecar(), 65536)? == self.sidecar_digest,
            tr!(files.resource_sidecar_changed_after_preparation)
        );
        ensure!(
            local_folder(&self.map)? == self.folder,
            tr!(files.ui_import_folder_changed_after_preparation)
        );
        ensure!(
            optional_digest(&self.path, MAX_BYTES)? == self.target_digest,
            tr!(files.image_destination_changed_after_preparation)
        );
        Ok(())
    }
    pub fn apply(self) -> Result<ImportedImage> {
        self.check()?;
        fs::create_dir_all(&self.folder)?;
        ensure!(
            local_folder(&self.map)? == self.folder,
            tr!(files.ui_import_folder_changed_during_publication)
        );
        let created = self.target_digest.is_none();
        if created {
            let mut temp = tempfile::NamedTempFile::new_in(&self.folder)?;
            temp.write_all(&self.bytes)?;
            temp.as_file().sync_all()?;
            self.check()?;
            temp.persist_noclobber(&self.path).map_err(|e| e.error)?;
        }
        let result = (|| -> Result<()> {
            ensure!(
                optional_digest(&self.source, MAX_BYTES)?.as_ref() == Some(&self.source_digest),
                tr!(files.image_source_changed_during_publication)
            );
            ensure!(
                optional_digest(&self.map, 256 * 1024 * 1024)?.as_ref() == Some(&self.map_digest),
                tr!(files.map_file_changed_during_publication)
            );
            ensure!(
                optional_digest(&self.sidecar(), 65536)? == self.sidecar_digest,
                tr!(files.resource_sidecar_changed_during_publication)
            );
            ensure!(
                optional_digest(&self.path, MAX_BYTES)?.as_deref()
                    == Some(digest(&self.bytes).as_str()),
                tr!(files.published_image_changed_during_publication)
            );
            let parent = self.map.parent().unwrap();
            let mut temp = tempfile::NamedTempFile::new_in(parent)?;
            temp.write_all(&self.sidecar_bytes)?;
            temp.as_file().sync_all()?;
            ensure!(
                optional_digest(&self.sidecar(), 65536)? == self.sidecar_digest,
                tr!(files.resource_sidecar_changed_before_publication)
            );
            ensure!(
                local_folder(&self.map)? == self.folder,
                tr!(files.ui_folder_changed_before_sidecar_publication)
            );
            ensure!(
                optional_digest(&self.map, 256 * 1024 * 1024)?.as_ref() == Some(&self.map_digest),
                tr!(files.map_changed_before_sidecar_publication)
            );
            ensure!(
                optional_digest(&self.path, MAX_BYTES)?.as_deref()
                    == Some(digest(&self.bytes).as_str()),
                tr!(files.image_changed_before_sidecar_publication)
            );
            temp.persist(self.sidecar()).map_err(|e| e.error)?;
            Ok(())
        })();
        if let Err(error) = result {
            if created
                && optional_digest(&self.path, MAX_BYTES)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(digest(&self.bytes).as_str())
            {
                let _ = fs::remove_file(&self.path);
            }
            return Err(error);
        }
        Ok(ImportedImage {
            name: self.name,
            folder: self.folder,
            partial_alpha: self.partial_alpha,
        })
    }
}
pub fn import_image(source: &Path, map: &Path, reserved: &[String]) -> Result<ImportedImage> {
    PreparedImageImport::prepare(source, map, reserved)?.apply()
}

// Compatibility for callers using the original PNG-only API.
pub use convert_image as convert_png;
pub use import_image as import_png;

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::write_buffer_with_format(
            &mut out,
            rgba,
            width,
            height,
            image::ExtendedColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .unwrap();
        out.into_inner()
    }

    #[test]
    fn prepared_import_is_frozen_zero_write_and_checks_every_external_input() {
        for changed in ["source", "map", "sidecar", "target"] {
            let root = tempfile::tempdir().unwrap();
            let map = root.path().join("test.map");
            let source = root.path().join("test.png");
            fs::write(&map, b"[Basic]\r\nName=original\r\n").unwrap();
            fs::write(&source, png(2, 1, &[1, 2, 3, 255, 4, 5, 6, 127])).unwrap();
            let prepared = PreparedImageImport::prepare(&source, &map, &[]).unwrap();
            assert!(!prepared.folder.exists());
            assert!(!prepared.sidecar().exists());
            assert_eq!(prepared.size, [2, 1]);
            assert!(prepared.partial_alpha);
            let path = match changed {
                "source" => source,
                "map" => map,
                "sidecar" => prepared.sidecar(),
                _ => {
                    fs::create_dir_all(&prepared.folder).unwrap();
                    prepared.path.clone()
                }
            };
            fs::write(&path, b"external content").unwrap();
            let output = prepared.path.clone();
            let sidecar = prepared.sidecar();
            assert!(prepared.check().is_err(), "{changed}");
            assert!(prepared.apply().is_err(), "{changed}");
            assert_eq!(fs::read(&path).unwrap(), b"external content");
            if changed != "target" {
                assert!(!output.exists());
            }
            if changed != "sidecar" {
                assert!(!sidecar.exists());
            }
        }
    }

    #[test]
    fn prepared_import_publishes_exact_bytes_and_relative_config_then_reuses_content() {
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("test.map");
        let source = root.path().join("test.png");
        fs::write(&map, b"[Basic]\r\nName=original\r\n").unwrap();
        fs::write(&source, png(1, 1, &[7, 8, 9, 255])).unwrap();
        let prepared = PreparedImageImport::prepare(&source, &map, &[]).unwrap();
        let bytes = prepared.bytes.clone();
        let path = prepared.path.clone();
        let sidecar = prepared.sidecar();
        let config = prepared.sidecar_bytes.clone();
        let name = prepared.name.clone();
        prepared.apply().unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read(&sidecar).unwrap(), config);
        assert!(
            !String::from_utf8(config)
                .unwrap()
                .contains(&root.path().display().to_string().replace('\\', "\\\\"))
        );
        let prepared =
            PreparedImageImport::prepare(&source, &map, std::slice::from_ref(&name)).unwrap();
        assert_eq!(prepared.name, name);
        assert!(prepared.target_digest.is_some());
        prepared.apply().unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(bytes, fs::read(source).unwrap());
    }

    #[test]
    fn native_png_preserves_full_color_and_alpha() {
        let rgba = [
            10, 20, 30, 255, 1, 2, 3, 0, 255, 0, 255, 255, 40, 50, 60, 127, 70, 80, 90, 128,
        ];
        let input = png(5, 1, &rgba);
        let out = convert_image(&input).unwrap();
        assert_eq!(out.size, [5, 1]);
        assert!(out.partial_alpha);
        assert_eq!(out.bytes, input);
        assert_eq!(out.extension, "png");
    }

    #[test]
    fn supported_formats_are_identified_by_content_and_produce_native_art() {
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("test.map");
        fs::write(&map, b"map").unwrap();
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Bmp,
            ImageFormat::WebP,
            ImageFormat::Gif,
            ImageFormat::Tiff,
            ImageFormat::Ico,
        ] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            let image = RgbaImage::from_pixel(9, 7, image::Rgba([32, 96, 160, 255]));
            image::DynamicImage::ImageRgba8(image)
                .write_to(&mut bytes, format)
                .unwrap();
            let source = root.path().join("素材.data");
            fs::write(&source, bytes.get_ref()).unwrap();
            let prepared = PreparedImageImport::prepare(&source, &map, &[])
                .unwrap_or_else(|e| panic!("{format:?}: {e:#}"));
            let output = prepared.output();
            let native_webp = format == ImageFormat::WebP;
            assert!(
                prepared
                    .name
                    .ends_with(if native_webp { ".webp" } else { ".png" })
            );
            assert_eq!(output["image_sha256"], digest(&prepared.bytes));
            if native_webp || format == ImageFormat::Png {
                assert_eq!(&prepared.bytes, bytes.get_ref());
            }
            assert_eq!(output["source_sha256"], digest(bytes.get_ref()));
            let image = image::load_from_memory(&prepared.bytes)
                .unwrap()
                .into_rgba8();
            assert_eq!(image.dimensions(), (9, 7));
            for pixel in image.as_raw().as_chunks::<4>().0 {
                for (&value, target) in pixel.iter().zip([32, 96, 160, 255]) {
                    assert!(value.abs_diff(target) <= 2, "{format:?} {pixel:?}");
                }
            }
        }
    }

    #[test]
    fn rgb_icon_without_an_alpha_channel_is_opaque() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(16, 16)
            .write_to(&mut bytes, ImageFormat::Ico)
            .unwrap();
        let mut icon = bytes.into_inner();
        let converted = convert_image(&icon).unwrap();
        assert_eq!(
            decode(&converted.bytes).unwrap().into_raw(),
            [0, 0, 0, 255].repeat(256)
        );
        icon[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(convert_image(&icon).is_err());
    }

    #[test]
    fn jpeg_camera_orientation_is_applied_before_reporting_size() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(9, 5)
            .write_to(&mut bytes, ImageFormat::Jpeg)
            .unwrap();
        let mut jpeg = bytes.into_inner();
        // JPEG APP1 with a little-endian EXIF orientation tag of 6 (90°).
        let app1 = b"\xff\xe1\x00\x22Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        jpeg.splice(2..2, app1.iter().copied());
        let converted = convert_image(&jpeg).unwrap();
        assert_eq!(converted.size, [5, 9]);
        assert_eq!(decode(&converted.bytes).unwrap().dimensions(), (5, 9));
    }

    #[test]
    fn animated_png_and_webp_keep_every_frame_and_its_timing() {
        use vera20k_core::assets::picture_file::{FrameStream, encode_timed_frames, test_webp};
        let frames = [[255, 0, 255, 128].repeat(2), [16, 32, 64, 255].repeat(2)];
        let apng = encode_timed_frames(2, 1, &frames, &[80, 170]).unwrap();
        let webp = test_webp(
            [2, 1],
            &[
                ([0, 0, 2, 1], 2, frames[0].clone()),
                ([0, 0, 2, 1], 2, frames[1].clone()),
            ],
        );
        for (source, extension) in [(apng, "png"), (webp, "webp")] {
            let converted = convert_image(&source).unwrap();
            assert_eq!(converted.bytes, source);
            assert_eq!(converted.extension, extension);
            assert_eq!(FrameStream::new(&converted.bytes).unwrap().frame_count(), 2);
        }
    }

    fn animated_gif(repeat: gif::Repeat) -> Vec<u8> {
        use gif::DisposalMethod::{Background, Keep, Previous};
        let mut bytes = Vec::new();
        let palette = [0, 0, 0, 255, 0, 0, 0, 255, 0];
        let mut encoder = gif::Encoder::new(&mut bytes, 2, 1, &palette).unwrap();
        encoder.set_repeat(repeat).unwrap();
        for (left, index, dispose, delay) in [
            (0, 1, Keep, 8),
            (1, 2, Previous, 17),
            (0, 2, Background, 0),
            (1, 1, Keep, u16::MAX),
        ] {
            let mut frame = gif::Frame::from_indexed_pixels(1, 1, [index], Some(0));
            frame.left = left;
            frame.delay = delay;
            frame.dispose = dispose;
            encoder.write_frame(&frame).unwrap();
        }
        encoder.into_inner().unwrap();
        bytes
    }

    #[test]
    fn gif_import_preserves_composited_pixels_delays_and_play_count() {
        use vera20k_core::assets::picture_file::FrameStream;
        let red = [255, 0, 0, 255];
        let green = [0, 255, 0, 255];
        let clear = [0; 4];
        for (repeat, plays) in [
            (gif::Repeat::Infinite, 0),
            (gif::Repeat::Finite(0), 1),
            (gif::Repeat::Finite(2), 3),
        ] {
            let converted = convert_image(&animated_gif(repeat)).unwrap();
            assert_eq!(converted.extension, "png");
            assert_eq!(converted.size, [2, 1]);
            assert!(!converted.partial_alpha);
            let reader = png::Decoder::new(std::io::Cursor::new(&converted.bytes))
                .read_info()
                .unwrap();
            assert_eq!(reader.info().animation_control.unwrap().num_plays, plays);
            let mut stream = FrameStream::new(&converted.bytes).unwrap();
            assert_eq!(stream.frame_count(), 4);
            for (pixels, ms) in [
                ([red, clear], 80),
                ([red, green], 170),
                ([green, clear], 0),
                ([clear, red], 655_350),
            ] {
                assert_eq!(stream.next_frame().unwrap().unwrap(), pixels.as_flattened());
                assert_eq!(stream.delay_ms(), Some(ms));
            }
            assert!(stream.next_frame().is_none());
        }
    }

    #[test]
    fn gif_import_rejects_truncated_or_over_budget_animation_before_publication() {
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("test.map");
        let source = root.path().join("test.gif");
        fs::write(&map, b"map").unwrap();
        let mut broken = animated_gif(gif::Repeat::Infinite);
        broken.truncate(broken.len() - 5);
        fs::write(&source, broken).unwrap();
        assert!(import_image(&source, &map, &[]).is_err());
        for (edge, count) in [(4097, 1), (4096, 2), (1, MAX_ANIMATION_FRAMES + 1)] {
            let mut bytes = Vec::new();
            let mut encoder = gif::Encoder::new(&mut bytes, edge, edge, &[0; 6]).unwrap();
            let frame = gif::Frame::from_indexed_pixels(1, 1, [1], None);
            for _ in 0..count {
                encoder.write_frame(&frame).unwrap();
            }
            encoder.into_inner().unwrap();
            fs::write(&source, bytes).unwrap();
            assert!(import_image(&source, &map, &[]).is_err());
        }
        assert!(!root.path().join("test.map.assets").exists());
        assert!(!MapResources::sidecar(&map).exists());
    }

    #[test]
    fn reimports_legacy_pcx_preserving_its_key_and_fixing_opaque_aliases() {
        let old = vera20k_core::assets::pcx_file::encode_direct_rgb(
            3,
            1,
            &[255, 0, 255, 255, 0, 254, 248, 3, 248],
        )
        .unwrap();
        let converted = convert_image(&old).unwrap();
        assert_eq!(converted.extension, "png");
        assert_eq!(
            decode(&converted.bytes).unwrap().into_raw(),
            [255, 0, 255, 0, 255, 0, 254, 255, 248, 3, 248, 255]
        );
    }

    #[test]
    fn invalid_and_oversized_images_are_rejected_without_creating_assets() {
        assert!(convert_image(b"not a PNG").is_err());
        let wide_pcx =
            vera20k_core::assets::pcx_file::encode_direct_rgb(4097, 1, &[0; 4097 * 3]).unwrap();
        assert!(convert_image(&wide_pcx).is_err());
        let mut tall_bmp = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(1, 4097)
            .write_to(&mut tall_bmp, ImageFormat::Bmp)
            .unwrap();
        assert!(convert_image(tall_bmp.get_ref()).is_err());
        assert!(convert_image(&png(4097, 1, &[0, 0, 0, 255].repeat(4097))).is_err());
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("test.yrm");
        fs::write(&map, b"map").unwrap();
        let source = root.path().join("broken.png");
        fs::write(&source, b"broken").unwrap();
        assert!(import_image(&source, &map, &[]).is_err());
        assert!(!root.path().join("test.yrm.assets").exists());
        assert!(!MapResources::sidecar(&map).exists());
    }

    #[test]
    fn import_is_map_local_repeatable_and_preserves_existing_resources() {
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("mission.yrm");
        fs::write(&map, b"unchanged map").unwrap();
        let source = root.path().join("中文 图标.png");
        let bytes = png(3, 1, &[5, 6, 7, 255].repeat(3));
        fs::write(&source, &bytes).unwrap();
        let old = root.path().join("mod");
        fs::create_dir(&old).unwrap();
        let config = MapResources {
            directories: vec![ResourcePath::map(old.canonicalize().unwrap())],
            ini: [("rules".into(), "custom.ini".into())].into(),
            ..Default::default()
        };
        config.write(&map).unwrap();
        let first = import_image(&source, &map, &[]).unwrap();
        let again = import_image(&source, &map, std::slice::from_ref(&first.name)).unwrap();
        assert_eq!(first.name, again.name);
        assert!(first.name.is_ascii());
        assert_eq!(fs::read(&source).unwrap(), bytes);
        assert_eq!(fs::read(&map).unwrap(), b"unchanged map");
        let loaded = MapResources::read(&map).unwrap().unwrap();
        assert_eq!(loaded.directories, config.directories);
        assert_eq!(loaded.ini, config.ini);
        assert_eq!(loaded.high_priority.len(), 1);
        let stored: serde_json::Value =
            serde_json::from_slice(&fs::read(MapResources::sidecar(&map)).unwrap()).unwrap();
        assert!(!Path::new(stored["high_priority"][0]["path"].as_str().unwrap()).is_absolute());
        assert!(fs::read_dir(old).unwrap().next().is_none());
    }

    #[test]
    fn imports_do_not_overwrite_conflicting_files_or_reserved_resource_names() {
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("test.yrm");
        fs::write(&map, b"map").unwrap();
        let source = root.path().join("icon.png");
        fs::write(&source, png(1, 1, &[10, 20, 30, 255])).unwrap();
        let first = import_image(&source, &map, &[]).unwrap();
        fs::write(first.folder.join(&first.name), b"existing user asset").unwrap();
        let second = import_image(&source, &map, &[]).unwrap();
        assert_ne!(first.name, second.name);
        assert_eq!(
            fs::read(first.folder.join(&first.name)).unwrap(),
            b"existing user asset"
        );
        assert_eq!(
            fs::read(second.folder.join(&second.name)).unwrap(),
            fs::read(&source).unwrap()
        );

        let other = root.path().join("other.yrm");
        fs::write(&other, b"map").unwrap();
        let reserved = import_image(&source, &other, std::slice::from_ref(&first.name)).unwrap();
        assert_ne!(first.name, reserved.name);
        assert!(!reserved.folder.join(&first.name).exists());
    }

    #[test]
    fn broken_resource_configuration_is_not_replaced_by_an_import() {
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("test.yrm");
        fs::write(&map, b"map").unwrap();
        let sidecar = MapResources::sidecar(&map);
        fs::write(&sidecar, b"invalid JSON").unwrap();
        let source = root.path().join("icon.png");
        fs::write(&source, png(1, 1, &[10, 20, 30, 255])).unwrap();
        assert!(import_image(&source, &map, &[]).is_err());
        assert_eq!(fs::read(&sidecar).unwrap(), b"invalid JSON");
        assert!(!root.path().join("test.yrm.assets").exists());
    }

    #[test]
    fn playtest_keeps_original_images_and_scales_imported_animations_in_isolation() {
        let game = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("test.yrm");
        let bytes = ra2_map_document::test_support::fixture();
        fs::write(&map, &bytes).unwrap();
        let source = root.path().join("icon.png");
        fs::write(&source, png(2, 1, &[40, 80, 120, 255, 0, 0, 0, 0])).unwrap();
        let imported = import_image(&source, &map, &[]).unwrap();
        let gif = root.path().join("animated.gif");
        let original = animated_gif(gif::Repeat::Finite(2));
        fs::write(&gif, &original).unwrap();
        let animated = import_image(&gif, &map, &[]).unwrap();
        assert!(animated.name.ends_with(".png"));
        assert_eq!(fs::read(gif).unwrap(), original);
        let mut snapshot = bytes.clone();
        snapshot.extend_from_slice(format!(
            "\n[VeraUI]\nParts=Icon\n[VeraUI.Icon]\nType=Image\nWidth=4\nHeight=3\nArt={} ; keep\n",
            animated.name
        ).as_bytes());
        let folder = root.path().join("session");
        fs::create_dir(&folder).unwrap();
        let session = crate::editor_io::SessionResources::read(&game.0, Some(&map), None).unwrap();
        let prepared = session
            .prepare(&snapshot, &folder, &crate::playtest::PlayOptions::default())
            .unwrap();
        let manager = vera20k_core::assets::asset_manager::AssetManager::from_ini_probe_root(
            &prepared.directory,
        )
        .unwrap();
        assert!(imported.name.ends_with(".png"));
        assert_eq!(
            manager.get_ref(&imported.name).unwrap(),
            fs::read(source).unwrap()
        );
        assert!(!game.0.join(&imported.name).exists());
        let apng = manager.get_ref(&animated.name).unwrap();
        let stream = vera20k_core::assets::picture_file::FrameStream::new(apng).unwrap();
        assert_eq!(stream.size(), [2, 1]);
        assert_eq!(stream.frame_count(), 4);
        let name = prepared
            .map
            .ini
            .section_or_empty("VeraUI.Icon")
            .read_string("Art", "", 128);
        assert_ne!(name, animated.name);
        assert!(String::from_utf8_lossy(&prepared.bytes).contains(&format!("Art={name} ; keep")));
        assert_eq!(fs::read(&map).unwrap(), bytes);
        assert!(!animated.folder.join(&name).exists());
        let data = manager.get_ref(&name).unwrap();
        let reader = png::Decoder::new(std::io::Cursor::new(data))
            .read_info()
            .unwrap();
        assert_eq!(reader.info().animation_control.unwrap().num_plays, 3);
        let mut scaled = vera20k_core::assets::picture_file::FrameStream::new(data).unwrap();
        assert_eq!(scaled.size(), [4, 3]);
        assert_eq!(scaled.frame_count(), 4);
        let first = [255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0].repeat(3);
        assert_eq!(scaled.next_frame().unwrap().unwrap(), first);
        assert_eq!(scaled.delay_ms(), Some(80));
        for ms in [170, 0, 655_350] {
            scaled.next_frame().unwrap().unwrap();
            assert_eq!(scaled.delay_ms(), Some(ms));
        }
    }
}
