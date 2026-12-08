//! Worker-side SHP frames and static voxel previews for the material library.
use crate::{
    assets::{AssetInfo, DecodedImage, Install},
    catalog::Catalog,
};
use anyhow::{Context, Result, ensure};
use std::{collections::HashMap, sync::Arc};
use vera20k_core::{
    assets::{pal_file::Palette, picture_file::PictureFrames, shp_file::ShpFile},
    rules::art_data::{self, EffectImageKind},
};

#[derive(Default)]
pub struct SpritePalette {
    pub entries: HashMap<(String, String), SpritePreview>,
    pub overlay_frames: HashMap<(String, u8), Arc<DecodedImage>>,
    pub objects: HashMap<(String, String), crate::map_sprites::ObjectSprite>,
    pub water_objects: HashMap<String, crate::map_sprites::ObjectSprite>,
}
pub struct SpritePreview {
    pub image: Option<Arc<DecodedImage>>,
    pub detail: String,
    pub voxel: bool,
    pub(crate) empty_building_body: bool,
}
impl SpritePalette {
    pub fn get(&self, section: &str, id: &str) -> Option<&SpritePreview> {
        self.entries.get(&(section.to_owned(), id.to_owned()))
    }
    pub fn load(install: &Install, catalog: &Catalog) -> Self {
        let mut palette = Self::default();
        for (section, ids) in &catalog.object_types {
            for id in ids {
                palette.entries.insert(
                    (section.clone(), id.clone()),
                    preview(install, catalog, section, id),
                );
            }
        }
        for id in &catalog.overlays {
            let entry = preview(install, catalog, "Overlay", id);
            if let Some(image) = &entry.image {
                let picture = picture_declaration(catalog, "Overlay", id)
                    .filter(|_| image.info.count > 1)
                    .map(|_| PictureDecoder::read(install, catalog, "Overlay", id));
                for frame in 0..image.info.count.min(256) {
                    if frame == image.info.index {
                        palette
                            .overlay_frames
                            .insert((id.clone(), frame as u8), image.clone());
                        continue;
                    }
                    let decoded = if let Some(picture) = &picture {
                        match picture {
                            Ok(picture) => picture.frame(frame),
                            Err(_) => continue,
                        }
                    } else {
                        decode_shp_frame(
                            install,
                            &image.info.name,
                            overlay_palette(install, catalog, id),
                            frame,
                        )
                    };
                    if let Ok(decoded) = decoded {
                        palette
                            .overlay_frames
                            .insert((id.clone(), frame as u8), Arc::new(decoded));
                    }
                }
            }
            palette
                .entries
                .insert(("Overlay".into(), id.clone()), entry);
        }
        palette.objects = crate::map_sprites::load(install, catalog, &palette);
        for (key, object) in &palette.objects {
            if let Some(preview) = palette.entries.get_mut(key)
                && preview.empty_building_body
            {
                let image = object.image(0);
                preview.detail = format!("{} · 建筑附属图层", image.info.name);
                preview.image = Some(image.clone());
            }
        }
        palette.water_objects = crate::map_sprites::load_water(install, catalog, &palette);
        palette
    }
}

/// Resolve the art section that owns an object's `Picture=` declaration.
///
/// The editor used to treat every non-voxel preview as an SHP and therefore
/// silently ignored VERA's picture art.  Keep this resolution in one place so
/// objects, animations and overlays all follow the same Image= rules as the
/// engine.
pub(crate) fn picture_declaration<'a>(
    catalog: &'a Catalog,
    section: &str,
    id: &str,
) -> Option<(&'a str, &'a vera20k_core::rules::art_data::PictureDecl)> {
    let rules_image = if section == "Animations" {
        catalog.art.resolve_anim_image_id(id)
    } else if section == "Infantry" {
        catalog
            .infantry_image(id)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                catalog
                    .rules
                    .section_or_empty(id)
                    .read_name("Image", 256)
                    .unwrap_or(id)
                    .to_owned()
            })
    } else {
        catalog
            .rules
            .section_or_empty(id)
            .read_name("Image", 256)
            .unwrap_or(id)
            .to_owned()
    };
    catalog.art.resolve_declared_picture(id, &rules_image)
}

/// Decode one VERA `Picture=` frame into the same cropped/canvas-relative
/// representation used by SHP frames.  The picture reader itself is upstream
/// code, so PNG, APNG and WebP (including a `.png` name resolving to a `.webp`
/// twin) share the engine's compositing and whole-multiple rules.
pub(crate) fn decode_picture_frame(
    install: &Install,
    catalog: &Catalog,
    section: &str,
    id: &str,
    frame: usize,
) -> Result<DecodedImage> {
    PictureDecoder::read(install, catalog, section, id)?.frame(frame)
}

/// One transient decode per art source while building all of its poses. Keeping
/// this local to the load avoids both quadratic APNG decoding and a stale or
/// unbounded installation-wide cache of full-resolution animations.
pub(crate) struct PictureDecoder {
    name: String,
    picture: PictureFrames,
    mask: Option<PictureFrames>,
    canvas: [u32; 2],
    scale: u32,
    source: String,
}
impl PictureDecoder {
    pub(crate) fn read(
        install: &Install,
        catalog: &Catalog,
        section: &str,
        id: &str,
    ) -> Result<Self> {
        let (art_section, declaration) = picture_declaration(catalog, section, id)
            .with_context(|| format!("[{section}] {id} 没有 Picture= 美术声明"))?;
        let (name, bytes) = catalog
            .art
            .find_picture(art_section, declaration, &install.theater_name, |file| {
                install.manager.get_ref(file)
            })
            .with_context(|| format!("找不到 {id} 的 Picture={} 文件", declaration.file))?;
        let picture = PictureFrames::decode(bytes)
            .with_context(|| format!("解析 Picture 文件 {name} 失败"))?;
        let canvas = declaration
            .size
            .map(|size| {
                [
                    u32::try_from(size[0]).unwrap_or_default(),
                    u32::try_from(size[1]).unwrap_or_default(),
                ]
            })
            .unwrap_or([picture.width, picture.height]);
        ensure!(canvas[0] > 0 && canvas[1] > 0, "PictureSize 不能为空");
        let scale_x = picture.width / canvas[0];
        let scale_y = picture.height / canvas[1];
        ensure!(
            scale_x > 0
                && scale_x <= 8
                && scale_x == scale_y
                && [picture.width, picture.height] == [canvas[0] * scale_x, canvas[1] * scale_x],
            "Picture {} 的尺寸 {}x{} 不是 PictureSize={}x{} 的整数倍",
            name,
            picture.width,
            picture.height,
            canvas[0],
            canvas[1]
        );
        let mask_name = declaration
            .file
            .rsplit_once('.')
            .map_or(declaration.file.as_str(), |(stem, _)| stem);
        let mask_name = format!("{mask_name}.mask.png");
        let mask = vera20k_core::assets::picture_file::find_picture(&mask_name, |name| {
            install.manager.get_ref(name)
        })
        .map(|(name, bytes)| {
            let mask = PictureFrames::decode(bytes)
                .with_context(|| format!("解析 Picture 遮罩 {name} 失败"))?;
            ensure!(
                mask.width == picture.width
                    && mask.height == picture.height
                    && mask.frames.len() == picture.frames.len(),
                "Picture 遮罩 {} 与图片 {} 的尺寸或帧数不匹配",
                name,
                declaration.file
            );
            Ok::<_, anyhow::Error>(mask)
        })
        .transpose()?;
        let source = install
            .manager
            .resolve_ref(&name)
            .map_or_else(String::new, |source| source.source_archive.into());
        Ok(Self {
            name,
            picture,
            mask,
            canvas,
            scale: scale_x,
            source,
        })
    }
    pub(crate) fn frame(&self, frame: usize) -> Result<DecodedImage> {
        let Self {
            name,
            picture,
            mask,
            canvas,
            scale,
            source,
        } = self;
        let scale_x = *scale;
        let frame_rgba = picture
            .shrunk_region(frame, scale_x, *canvas)
            .with_context(|| format!("Picture {name} 帧 {frame} 越界"))?;
        let mut left = canvas[0];
        let mut top = canvas[1];
        let mut right = 0;
        let mut bottom = 0;
        for y in 0..canvas[1] {
            for x in 0..canvas[0] {
                if frame_rgba[((y * canvas[0] + x) * 4 + 3) as usize] != 0 {
                    left = left.min(x);
                    top = top.min(y);
                    right = right.max(x + 1);
                    bottom = bottom.max(y + 1);
                }
            }
        }
        let half = [canvas[0] / 2, canvas[1] / 2];
        let (offset, width, height, rgba) = if left < right && top < bottom {
            let width = right - left;
            let height = bottom - top;
            let rgba = (top..bottom)
                .flat_map(|y| {
                    let start = ((y * canvas[0] + left) * 4) as usize;
                    frame_rgba[start..start + (width * 4) as usize]
                        .iter()
                        .copied()
                })
                .collect();
            (
                [left as i32 - half[0] as i32, top as i32 - half[1] as i32],
                width,
                height,
                rgba,
            )
        } else {
            ([0, 0], 1, 1, vec![0; 4])
        };
        let indices = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .map(|(index, pixel)| {
                if pixel[3] == 0 {
                    return 0;
                }
                let origin_x = (offset[0] + half[0] as i32) as u32;
                let origin_y = (offset[1] + half[1] as i32) as u32;
                let at = [
                    origin_x + index as u32 % width,
                    origin_y + index as u32 / width,
                ];
                picture_mask_index(picture, mask.as_ref(), frame, scale_x, at, pixel)
            })
            .collect();
        Ok(DecodedImage {
            indices,
            info: AssetInfo {
                name: name.clone(),
                source: source.clone(),
                palette: "picture".into(),
                palette_source: String::new(),
                index: frame,
                count: picture.frames.len(),
                offset,
                width,
                height,
            },
            rgba,
        })
    }
}

fn picture_mask_index(
    picture: &PictureFrames,
    mask: Option<&PictureFrames>,
    frame: usize,
    scale: u32,
    at: [u32; 2],
    color: &[u8],
) -> u8 {
    let Some(mask) = mask else {
        return 1;
    };
    let Some(picture_frame) = picture.frames.get(frame) else {
        return 1;
    };
    let Some(mask_frame) = mask.frames.get(frame) else {
        return 1;
    };
    let mut votes = [0u32; 3]; // plain, house, unlit; plain wins ties.
    for dy in 0..scale {
        for dx in 0..scale {
            let x = at[0] * scale + dx;
            let y = at[1] * scale + dy;
            let pixel_at = ((y * picture.width + x) * 4) as usize;
            let Some(source) = picture_frame.get(pixel_at..pixel_at + 4) else {
                continue;
            };
            if source[3] < 128 {
                continue;
            }
            let Some(mask_pixel) = mask_frame.get(pixel_at..pixel_at + 4) else {
                continue;
            };
            let class = if mask_pixel[0] >= 128 {
                1
            } else if mask_pixel[1] >= 128 {
                2
            } else {
                0
            };
            votes[class] += 1;
        }
    }
    let class = (0..3)
        .max_by_key(|&class| (votes[class], class == 0))
        .unwrap_or(0);
    match class {
        1 => {
            let brightness = color[0].max(color[1]).max(color[2]);
            16 + ((255 - brightness) / 17).min(15)
        }
        2 => 240,
        _ => 1,
    }
}

fn preview(install: &Install, catalog: &Catalog, section: &str, id: &str) -> SpritePreview {
    let rules_image = catalog
        .rules
        .section_or_empty(id)
        .read_name("Image", 256)
        .unwrap_or(id);
    let image = if section == "Animations" {
        catalog.art.resolve_anim_image_id(id)
    } else if section == "Infantry" {
        catalog
            .infantry_image(id)
            .map(str::to_owned)
            .unwrap_or_else(|| catalog.art.resolve_effective_image_id(id, rules_image))
    } else {
        catalog.art.resolve_effective_image_id(id, rules_image)
    };
    let entry = catalog.art.get(&image);
    let voxel = entry.is_some_and(|e| e.voxel);
    if picture_declaration(catalog, section, id).is_some() {
        return match decode_picture_frame(install, catalog, section, id, 0) {
            Ok(image) => SpritePreview {
                detail: format!(
                    "{} · Picture 帧 {} / {}",
                    image.info.name, image.info.index, image.info.count
                ),
                image: Some(Arc::new(image)),
                voxel: false,
                empty_building_body: false,
            },
            Err(error) => SpritePreview {
                image: None,
                detail: format!("Picture 美术不可用：{error:#}"),
                voxel: false,
                empty_building_body: section == "Structures",
            },
        };
    }
    if voxel && catalog.art.resolve_declared_model(id, &image).is_some() {
        return match crate::map_sprites::model_frames(install, catalog, id, &image)
            .and_then(|mut frames| frames.drain(..1).next().context("模型没有可见帧"))
        {
            Ok(image) => SpritePreview {
                detail: format!(
                    "{} · Model 帧 {} / {}",
                    image.info.name, image.info.index, image.info.count
                ),
                image: Some(image),
                voxel: true,
                empty_building_body: false,
            },
            Err(error) => SpritePreview {
                image: None,
                detail: format!("Model 美术不可用：{error:#}"),
                voxel: true,
                empty_building_body: section == "Structures",
            },
        };
    }
    let theater_shp = catalog.alternate_theater_shp(section, id);
    let metadata_image = theater_shp.map_or(image.as_str(), |appearance| &appearance.image);
    let candidates = if let Some(appearance) = theater_shp {
        if section == "Structures" {
            let body_image = catalog
                .art
                .resolve_effective_image_id(id, &appearance.image);
            art_data::building_body_shp_candidates(
                Some(&catalog.art),
                &appearance.image,
                &body_image,
                install.theater.extension,
                &install.theater_name,
            )
        } else {
            appearance
                .loads
                .iter()
                .flat_map(|load| load.shp_names(install.theater.extension, &install.theater_name))
                .collect()
        }
    } else if section == "Infantry"
        && let Some(appearance) = catalog.infantry_appearances.get(&id.to_ascii_uppercase())
    {
        // Use the game's retained LoadSHP requests, including Arctic art.
        appearance
            .shp_loads
            .iter()
            .flat_map(|load| load.shp_names(install.theater.extension, &install.theater_name))
            .collect()
    } else if matches!(section, "Terrain" | "Smudge") {
        // Terrain/Smudge InitTheater loads the environment shape first. A
        // same-named SHP may be legacy art with an entirely different palette.
        vec![
            format!("{id}.{}", install.theater.extension),
            format!("{image}.{}", install.theater.extension),
            format!("{image}.shp"),
        ]
    } else if section == "Structures" {
        art_data::building_body_shp_candidates(
            Some(&catalog.art),
            rules_image,
            &image,
            install.theater.extension,
            &install.theater_name,
        )
    } else if section == "Animations" {
        art_data::effect_shp_candidates(
            EffectImageKind::Animation,
            Some(&catalog.art),
            id,
            &image,
            install.theater.extension,
            &install.theater_name,
        )
    } else {
        art_data::object_shp_candidates(
            Some(&catalog.art),
            &image,
            install.theater.extension,
            &install.theater_name,
        )
    };
    let selected = candidates
        .iter()
        .find(|name| install.manager.contains(name));
    let loaded = if voxel {
        voxel_image(
            install,
            &image,
            catalog
                .art
                .exact_entry(id)
                .is_some_and(|art| art.use_buffer),
        )
        .map(Some)
    } else {
        selected
            .context(format!("未找到图像：{}", candidates.join(" / ")))
            .and_then(|name| {
                if section == "Structures" {
                    let source = install.manager.resolve_ref(name);
                    let palette = building_palette(
                        install,
                        catalog,
                        metadata_image,
                        source.map(|source| (name.as_str(), source.source_archive)),
                    );
                    return decode_shp(install, name, &palette);
                }
                let mut custom_palette = techno_palette(install, catalog, metadata_image);
                if section == "Animations" && custom_palette.is_none() {
                    custom_palette = install
                        .manager
                        .get_ref("anim.pal")
                        .and_then(|b| Palette::from_bytes(b).ok());
                }
                let pal = custom_palette.as_ref().unwrap_or(match section {
                    "Terrain"
                        if catalog
                            .rules
                            .section_or_empty(id)
                            .read_bool("SpawnsTiberium", false) =>
                    {
                        &install.theater.unit_palette
                    }
                    "Terrain" => &install.theater.iso_palette,
                    _ if theater_shp.is_some_and(|appearance| {
                        catalog
                            .art
                            .get(&appearance.image)
                            .is_some_and(|art| art.terrain_palette)
                    }) =>
                    {
                        &install.theater.iso_palette
                    }
                    "Smudge" => &install.theater.iso_palette,
                    "Overlay" => overlay_palette(install, catalog, id),
                    _ => &install.theater.unit_palette,
                });
                if section == "Infantry" {
                    catalog
                        .infantry_frame(id, 0)
                        .and_then(|frame| decode_shp_frame(install, name, pal, frame).ok())
                        .map(|frame| Ok(Some(frame)))
                        .unwrap_or_else(|| decode_shp(install, name, pal))
                } else {
                    decode_shp(install, name, pal)
                }
            })
    };
    match loaded {
        Ok(Some(image)) => SpritePreview {
            detail: format!(
                "{} · 帧 {} / {}{}",
                image.info.name,
                image.info.index,
                image.info.count,
                if voxel { " · 静态体素预览" } else { "" }
            ),
            image: Some(Arc::new(image)),
            voxel,
            empty_building_body: false,
        },
        Ok(None) => SpritePreview {
            image: None,
            detail: format!("{} 没有可见帧", selected.map_or("SHP", String::as_str)),
            voxel,
            empty_building_body: section == "Structures",
        },
        Err(error) => SpritePreview {
            image: None,
            detail: format!("{error:#}"),
            voxel,
            empty_building_body: false,
        },
    }
}
pub(crate) fn techno_palette(install: &Install, catalog: &Catalog, image: &str) -> Option<Palette> {
    let name = catalog.art.techno_palette(image)?;
    let file = if name.to_ascii_lowercase().ends_with(".pal") {
        name.to_owned()
    } else {
        format!("{name}{}.pal", install.theater.extension)
    };
    load_palette(install, &file)
}

fn load_palette(install: &Install, name: &str) -> Option<Palette> {
    Palette::from_bytes(install.manager.get_ref(name)?).ok()
}

pub(crate) fn building_palette(
    install: &Install,
    catalog: &Catalog,
    image: &str,
    body: Option<(&str, &str)>,
) -> Palette {
    if let Some(palette) = techno_palette(install, catalog, image) {
        return palette;
    }
    if let Some((name, source)) = body
        && catalog.art.techno_palette(image).is_none()
        && matches!(
            source,
            "ra2.mix -> isotemp.mix"
                | "ra2.mix -> isourb.mix"
                | "ra2md.mix -> isoubn.mix"
                | "ra2md.mix -> isodes.mix"
                | "ra2md.mix -> isolun.mix"
        )
    {
        // The stock legacy CITY01–05 shapes were indexed for CITY*.PAL.
        // CITY06 uses the unit palette even though stock ART says TerrainPalette.
        match name {
            "CITY01.SHP" | "CITY02.SHP" | "CITY03.SHP" | "CITY04.SHP" | "CITY05.SHP" => {
                if let Some(palette) =
                    load_palette(install, &format!("city{}.pal", install.theater.extension))
                        .or_else(|| load_palette(install, "citytem.pal"))
                {
                    return palette;
                }
            }
            "CITY06.SHP" => return install.theater.unit_palette.clone(),
            _ => {}
        }
    }
    if catalog
        .art
        .get(image)
        .is_some_and(|art| art.terrain_palette)
    {
        install.theater.iso_palette.clone()
    } else {
        install.theater.unit_palette.clone()
    }
}

fn overlay_palette<'a>(install: &'a Install, catalog: &Catalog, id: &str) -> &'a Palette {
    let rules = catalog.rules.section_or_empty(id);
    if rules.read_bool("Tiberium", false) {
        &install.theater.tiberium_palette
    } else if rules.read_bool("Wall", false)
        || rules.read_bool("IsVeins", false)
        || rules.read_bool("IsVeinholeMonster", false)
    {
        &install.theater.unit_palette
    } else {
        &install.theater.iso_palette
    }
}
fn decode_shp(install: &Install, name: &str, palette: &Palette) -> Result<Option<DecodedImage>> {
    let source = install
        .manager
        .resolve_ref(name)
        .context("图像资源不可读取")?;
    let bytes = source.bytes;
    let count = usize::from(ShpFile::frame_count_from_bytes(bytes)?);
    for index in 0..count {
        let indices = ShpFile::decode_frame(bytes, index)?;
        if !indices.iter().any(|&i| i != 0) {
            continue;
        }
        return decode_shp_frame(install, name, palette, index).map(Some);
    }
    Ok(None)
}
pub(crate) fn decode_shp_frame(
    install: &Install,
    name: &str,
    palette: &Palette,
    index: usize,
) -> Result<DecodedImage> {
    let source = install
        .manager
        .resolve_ref(name)
        .context("图像资源不可读取")?;
    let bytes = source.bytes;
    let indices = ShpFile::decode_frame(bytes, index)?;
    let word = |offset| u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
    let count = usize::from(ShpFile::frame_count_from_bytes(bytes)?);
    let offset = 8 + index * 24;
    let width = u32::from(word(offset + 4));
    let height = u32::from(word(offset + 6));
    ensure!(
        width > 0 && height > 0 && width * height <= 4 * 1024 * 1024,
        "SHP 帧尺寸无效"
    );
    let rgba = indices
        .iter()
        .flat_map(|&i| {
            let c = palette.color(i);
            [c.r, c.g, c.b, if i == 0 { 0 } else { 255 }]
        })
        .collect();
    Ok(DecodedImage {
        indices,
        info: AssetInfo {
            name: name.into(),
            source: source.source_archive.into(),
            palette: "theater/art".into(),
            palette_source: String::new(),
            index,
            count,
            offset: [
                i32::from(word(offset)) - i32::from(word(2)) / 2,
                i32::from(word(offset + 2)) - i32::from(word(4)) / 2,
            ],
            width,
            height,
        },
        rgba,
    })
}
fn voxel_image(install: &Install, image: &str, use_buffer: bool) -> Result<DecodedImage> {
    crate::map_sprites::voxel_frames(install, image, false, false, [0; 3], use_buffer)
        .map(|frames| (*frames[0]).clone())
}
