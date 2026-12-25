//! PartsHud draws artwork at native size. Only the playable copy points at
//! resized variants, so editing, undo and subsequent resizes retain the source.
use crate::ui_image_import::{MAX_ANIMATION_FRAMES, MAX_BYTES, MAX_EDGE};
use anyhow::{Context, Result, ensure};
use ra2_map_assets::ui_art::{DEFAULT_ART, DEFAULT_PCX, sidebar_shape};
use ra2_map_document::raw_ini::RawIni;
use ra2_map_i18n::tr;
use std::{collections::BTreeMap, io::Cursor};
use vera20k_core::{
    assets::{
        asset_manager::AssetManager,
        picture_file::{FrameStream, PictureHeader, find_picture},
        shp_file::ShpFile,
    },
    map::map_file::MapFile,
    rules::ini_parser::IniFile,
    util::sha256::sha256_hex,
};

type Files = BTreeMap<String, Vec<u8>>;
type Size = [u32; 2];

#[derive(Default)]
pub(crate) struct Plan {
    // Each axis is independent. Zero denotes the natural size.
    parts: BTreeMap<String, (String, Size)>,
}

impl Plan {
    pub fn read(ini: &IniFile) -> Self {
        let mut plan = Self::default();
        for section in ini.section_names() {
            if !section
                .get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case("VeraUI."))
            {
                continue;
            }
            let fields = ini.section_or_empty(section);
            let field = |key: &str| {
                fields
                    .raw_entries()
                    .find(|(k, _)| k.eq_ignore_ascii_case(key))
                    .map_or("", |(_, v)| v.trim())
            };
            if !["Image", "Button"]
                .iter()
                .any(|kind| field("Type").eq_ignore_ascii_case(kind))
            {
                continue;
            }
            let size = ["Width", "Height"].map(|key| field(key).parse::<u32>().unwrap_or(0));
            let name = field("Art");
            if size != [0, 0] && !name.is_empty() && !name.contains(['/', '\\', ':']) {
                plan.parts.insert(
                    section.to_ascii_lowercase(),
                    (name.to_ascii_lowercase(), size),
                );
            }
        }
        plan
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    pub fn apply(
        self,
        bytes: &mut Vec<u8>,
        map: &mut MapFile,
        manager: &AssetManager,
        files: &mut Files,
    ) -> Result<()> {
        if self.is_empty() {
            return Ok(());
        }
        let mut replacements = BTreeMap::new();
        let mut cache = BTreeMap::new();
        let mut remaining = 128 * 1024 * 1024u64; // VERA UI sheet budget, in decoded bytes.
        for (section, request) in self.parts {
            if !cache.contains_key(&request) {
                let (name, size) = &request;
                let generated = variant(name, *size, manager, files, &mut remaining)
                    .with_context(|| tr!(files.scaling_ui_image, name = name))?;
                cache.insert(request.clone(), generated);
            }
            if let Some(name) = &cache[&request] {
                replacements.insert(section, name.clone());
            }
        }
        if replacements.is_empty() {
            return Ok(());
        }
        let raw = RawIni::parse(bytes.as_slice().into())?;
        let mut result = Vec::with_capacity(bytes.len());
        let mut start = 0;
        for line in &raw.lines {
            if line
                .key
                .as_deref()
                .is_some_and(|k| k.eq_ignore_ascii_case("Art"))
                && let Some(name) = replacements.get(&line.section.to_ascii_lowercase())
            {
                result.extend_from_slice(&bytes[start..line.value.start]);
                result.extend_from_slice(name.as_bytes());
                start = line.value.end;
            }
        }
        result.extend_from_slice(&bytes[start..]);
        *bytes = ra2_map_document::digest::embed(&result)?;
        *map = crate::editor_io::validate(bytes)?;
        Ok(())
    }
}

fn lookup<'a>(name: &str, manager: &'a AssetManager, files: &'a Files) -> Result<Option<&'a [u8]>> {
    if name == DEFAULT_ART {
        return Ok(Some(DEFAULT_PCX));
    }
    if let Some(data) = files.get(name) {
        return Ok(Some(data));
    }
    if let Some(found) = manager.resolve_ref_bounded(name, MAX_BYTES as usize)? {
        return Ok(Some(found.bytes));
    }
    if name.ends_with(".shp") {
        return Ok(sidebar_shape(manager, name).map(|(_, data)| data));
    }
    Ok(None)
}

fn variant(
    name: &str,
    requested: Size,
    manager: &AssetManager,
    files: &mut Files,
    remaining: &mut u64,
) -> Result<Option<String>> {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return Ok(None);
    };
    if !matches!(extension, "png" | "webp" | "pcx" | "shp") {
        return Ok(None);
    }
    let lookup_picture = |key: &str| lookup(key, manager, files).transpose();
    let Some((_, source)) = find_picture(name, lookup_picture) else {
        // An unresolved reference may be provided by a mod at runtime.
        return Ok(None);
    };
    let source = source?;
    let mut pcx = None;
    let natural = match extension {
        "shp" => ShpFile::canvas_size_from_bytes(source)?.map(u32::from),
        "pcx" => {
            let image = crate::ui_image_import::decode(source)?;
            let size = [image.width(), image.height()];
            pcx = Some(image);
            size
        }
        _ => {
            let header = PictureHeader::read(source)?;
            [header.width, header.height]
        }
    };
    let target = [0, 1].map(|i| {
        if requested[i] == 0 {
            natural[i]
        } else {
            requested[i]
        }
    });
    if natural == target {
        return Ok(None);
    }
    ensure!(
        natural
            .into_iter()
            .chain(target)
            .all(|v| (1..=MAX_EDGE).contains(&v)),
        tr!(files.image_dimensions_between_1_4096_pixels)
    );

    let suffix = if extension == "shp" { "shp" } else { "png" };
    let key = format!("{name}:{}x{}", target[0], target[1]);
    let base = format!("mui_{}", &sha256_hex(key.as_bytes())[..24]);
    let output = format!("{base}.{suffix}");
    let mut generated = Vec::new();
    let data = if extension == "shp" {
        resize_shp(source, natural, target, remaining)?
    } else if let Some(image) = pcx {
        reserve(target, 1, remaining)?;
        let scaled = resize_rgba(image.as_raw(), natural, target);
        let mut png = Cursor::new(Vec::new());
        scaled.write_to(&mut png, image::ImageFormat::Png)?;
        png.into_inner()
    } else {
        // VERA discovers button states by the base picture's filename.
        for look in ["hover", "pressed", "disabled"] {
            let beside = format!("{stem}.{look}.{extension}");
            if let Some((_, data)) = find_picture(&beside, lookup_picture) {
                let data = data?;
                let header = PictureHeader::read(data)?;
                if [header.width, header.height] == natural {
                    generated.push((
                        format!("{base}.{look}.png"),
                        resize_picture(data, target, true, remaining)?,
                    ));
                }
            }
        }
        resize_picture(source, target, false, remaining)?
    };
    generated.push((output.clone(), data));
    for (key, data) in generated {
        ensure!(
            data.len() as u64 <= MAX_BYTES,
            tr!(files.converted_image_exceeds_64_mib)
        );
        ensure!(
            manager.get_ref(&key).is_none_or(|b| b == data)
                && files.get(&key).is_none_or(|b| *b == data),
            "UI image name conflict: {key}"
        );
        files.insert(key, data);
    }
    Ok(Some(output))
}

fn reserve([width, height]: Size, count: usize, remaining: &mut u64) -> Result<()> {
    let bytes = u64::from(width) * u64::from(height) * 4 * count as u64;
    ensure!(
        (1..=MAX_ANIMATION_FRAMES).contains(&count) && bytes <= MAX_BYTES && bytes <= *remaining,
        tr!(files.scaled_ui_image_too_large)
    );
    *remaining -= bytes;
    Ok(())
}

// Nearest-neighbour sampling matches the canvas and preserves transparent edges
// and palette indices. Sample only the requested pixels of each composited frame.
fn sample(at: u32, from: u32, to: u32) -> u32 {
    (2 * at + 1) * from / (2 * to)
}

fn resize_rgba(pixels: &[u8], [w, h]: Size, [width, height]: Size) -> image::RgbaImage {
    let rgba = pixels.as_chunks::<4>().0;
    image::RgbaImage::from_fn(width, height, |x, y| {
        let index = sample(y, h, height) * w + sample(x, w, width);
        image::Rgba(rgba[index as usize])
    })
}

// FrameStream supplies composited pixels and delays, but not the loop count.
fn plays(data: &[u8]) -> Result<u32> {
    use image::{AnimationDecoder, metadata::LoopCount};
    let source = Cursor::new(data);
    if data.starts_with(b"RIFF") {
        return Ok(
            match image::codecs::webp::WebPDecoder::new(source)?.loop_count() {
                LoopCount::Infinite => 0,
                LoopCount::Finite(plays) => plays.get(),
            },
        );
    }
    let reader = png::Decoder::new(source).read_info()?;
    Ok(reader
        .info()
        .animation_control
        .map_or(0, |control| control.num_plays))
}

fn resize_picture(
    data: &[u8],
    [width, height]: Size,
    still: bool,
    remaining: &mut u64,
) -> Result<Vec<u8>> {
    let mut stream = FrameStream::new(data)?;
    let [w, h] = stream.size();
    let count = if still { 1 } else { stream.frame_count() };
    reserve([width, height], count, remaining)?;
    // Bound the work even for highly compressed animations shrunk to a tiny target.
    vera20k_core::assets::picture_file::check_picture_storage(
        u64::from(w) * u64::from(h) * 4 * count as u64,
    )?;
    let mut output = Vec::new();
    let mut encoder = png::Encoder::new(&mut output, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    if count > 1 {
        encoder.set_animated(count as u32, plays(data)?)?;
    }
    let mut writer = encoder.write_header()?;
    for _ in 0..count {
        let pixels = stream.next_frame().context("Missing UI image frame")??;
        let scaled = resize_rgba(pixels, [w, h], [width, height]);
        if count > 1 {
            let ms = stream.delay_ms().unwrap_or(100);
            let unit = [1, 10, 100, 1000]
                .into_iter()
                .find(|unit| ms <= u32::from(u16::MAX) * unit)
                .context("UI image frame duration exceeds APNG range")?;
            writer.set_frame_delay(((ms + unit / 2) / unit) as u16, (1000 / unit) as u16)?;
        }
        writer.write_image_data(scaled.as_raw())?;
    }
    writer.finish()?;
    Ok(output)
}

// Write uncompressed SHP frames so the player's sidebar palette still applies.
// The engine only uses frame zero and the pressed-button frame.
fn resize_shp(
    data: &[u8],
    [w, h]: Size,
    [width, height]: Size,
    remaining: &mut u64,
) -> Result<Vec<u8>> {
    let count = usize::from(ShpFile::frame_count_from_bytes(data)?.min(2));
    reserve([width, height], count, remaining)?;
    let mut bytes = Vec::new();
    for value in [0, width as u16, height as u16, count as u16] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.resize(8 + 24 * count, 0);
    for i in 0..count {
        let [left, top, fw, fh] = ShpFile::frame_bounds_from_bytes(data, i)?;
        ensure!(
            (0..=MAX_EDGE as i32).contains(&fw) && (0..=MAX_EDGE as i32).contains(&fh),
            tr!(files.image_dimensions_between_1_4096_pixels)
        );
        let pixels = ShpFile::decode_frame(data, i)?;
        let header = 8 + 24 * i;
        let offset = bytes.len() as u32;
        bytes[header + 4..header + 6].copy_from_slice(&(width as u16).to_le_bytes());
        bytes[header + 6..header + 8].copy_from_slice(&(height as u16).to_le_bytes());
        bytes[header + 20..header + 24].copy_from_slice(&offset.to_le_bytes());
        for y in 0..height {
            let sy = sample(y, h, height) as i32 - top;
            for x in 0..width {
                let sx = sample(x, w, width) as i32 - left;
                bytes.push(if (0..fw).contains(&sx) && (0..fh).contains(&sy) {
                    pixels[(sy * fw + sx) as usize]
                } else {
                    0
                });
            }
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests;
