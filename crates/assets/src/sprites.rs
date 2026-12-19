//! Worker-side SHP frames and static voxel previews for the material library.
use crate::{
    assets::{AssetInfo, DecodedImage, Install},
    catalog::Catalog,
};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::{LocalizedString, Message, deferred, tr};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use vera20k_core::{
    assets::{
        pal_file::Palette,
        picture_file::{PictureFrames, PictureHeader},
        shp_file::ShpFile,
    },
    rules::art_data::{self, EffectImageKind},
};

#[derive(Clone, Default)]
pub struct SpritePalette {
    pub entries: HashMap<(String, String), SpritePreview>,
    pub overlay_frames: HashMap<(String, u8), Arc<DecodedImage>>,
    pub objects: HashMap<(String, String), crate::map_sprites::ObjectSprite>,
    pub water_objects: HashMap<String, crate::map_sprites::ObjectSprite>,
    pub building_variants_limited: bool,
    /// A map-scoped palette stays explicitly incomplete until the library build
    /// finishes. Only the Install cache stores complete palettes.
    pub complete: bool,
    pub(crate) budget: crate::map_sprites::PreparationBudget,
    /// Base Install catalog and scenario catalog bind continuation to the same
    /// resource view and theater. Direct, uncached loads have no continuation.
    /// Opaque Arc allocation identities avoid extending Catalog ownership or
    /// affecting callers that need unique mutable access to their Catalog.
    pub(crate) context: Option<(usize, usize)>,
}

#[derive(Clone, Default)]
pub struct SpritePlan {
    pub objects: HashSet<(String, String)>,
    pub overlay_frames: HashSet<(String, u8)>,
}

impl SpritePlan {
    pub fn is_empty(&self) -> bool {
        self.objects.is_empty() && self.overlay_frames.is_empty()
    }
}
#[derive(Clone)]
pub struct SpritePreview {
    pub image: Option<Arc<DecodedImage>>,
    pub detail: Message,
    pub voxel: bool,
    pub(crate) empty_building_body: bool,
    pub(crate) building_shp: Option<String>,
}
impl SpritePalette {
    pub fn get(&self, section: &str, id: &str) -> Option<&SpritePreview> {
        self.entries.get(&(section.to_owned(), id.to_owned()))
    }

    /// Whether the editor can place an object without relying on an unprepared
    /// sprite. Animations need a resolved preview entry; ordinary objects also
    /// need prepared facings (or their scenario-specific WaterImage facings).
    pub fn object_is_ready(&self, section: &str, id: &str) -> bool {
        self.complete
            || self
                .entries
                .contains_key(&(section.to_owned(), id.to_owned()))
                && (section == "Animations"
                    || self
                        .objects
                        .contains_key(&(section.to_owned(), id.to_owned()))
                    || self.water_objects.contains_key(id))
    }
    pub fn load(install: &Install, catalog: &Catalog) -> Self {
        Self::load_controlled(install, catalog, &|| false).expect("uncancelled sprite preparation")
    }

    pub(crate) fn load_controlled(
        install: &Install,
        catalog: &Catalog,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        Self::prepare(install, catalog, None, None, cancelled)
    }

    pub(crate) fn complete_controlled(
        install: &Install,
        catalog: &Catalog,
        previous: &Self,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        Self::prepare(install, catalog, None, Some(previous), cancelled)
    }

    pub(crate) fn load_for_map_controlled(
        install: &Install,
        catalog: &Catalog,
        plan: &SpritePlan,
        previous: Option<&Self>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        Self::prepare(install, catalog, Some(plan), previous, cancelled)
    }

    fn prepare(
        install: &Install,
        catalog: &Catalog,
        plan: Option<&SpritePlan>,
        previous: Option<&Self>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let selected = plan.map(|plan| {
            let mut selected = plan.objects.clone();
            // SHP WaterImage needs its own preview as well as object facings.
            // Expand dependencies before either preparation pass.
            for (unit, appearance) in &catalog.water_images {
                if plan
                    .objects
                    .iter()
                    .any(|(section, id)| section == "Units" && id.eq_ignore_ascii_case(unit))
                    && let Some(water) = appearance.shp.as_ref()
                    && let Some(id) = catalog
                        .object_types
                        .get("Units")
                        .into_iter()
                        .flatten()
                        .find(|id| id.eq_ignore_ascii_case(&water.id))
                {
                    selected.insert(("Units".into(), id.clone()));
                }
            }
            selected
        });
        let mut palette = previous.cloned().unwrap_or_default();
        for (section, ids) in &catalog.object_types {
            for id in ids {
                if selected
                    .as_ref()
                    .is_some_and(|selected| !selected.contains(&(section.clone(), id.clone())))
                    || palette.get(section, id).is_some()
                {
                    continue;
                }
                ensure!(!cancelled(), "operation cancelled");
                palette.entries.insert(
                    (section.clone(), id.clone()),
                    preview(install, catalog, section, id),
                );
            }
        }
        for id in &catalog.overlays {
            let selected_frames: Vec<usize> = if let Some(plan) = plan {
                plan.overlay_frames
                    .iter()
                    .filter(|(name, _)| name.eq_ignore_ascii_case(id))
                    .map(|(_, frame)| usize::from(*frame))
                    .collect()
            } else {
                Vec::new()
            };
            if plan.is_some() && selected_frames.is_empty() {
                continue;
            }
            ensure!(!cancelled(), "operation cancelled");
            let entry = palette
                .entries
                .get(&("Overlay".to_owned(), id.clone()))
                .cloned()
                .unwrap_or_else(|| preview(install, catalog, "Overlay", id));
            if let Some(image) = &entry.image {
                let picture = picture_declaration(catalog, "Overlay", id)
                    .filter(|_| image.info.count > 1)
                    .map(|_| PictureDecoder::read(install, catalog, "Overlay", id));
                let frames: Vec<_> = if plan.is_some() {
                    selected_frames
                } else {
                    (0..image.info.count.min(256)).collect()
                };
                for frame in frames
                    .into_iter()
                    .filter(|frame| *frame < image.info.count.min(256))
                {
                    ensure!(!cancelled(), "operation cancelled");
                    if palette
                        .overlay_frames
                        .contains_key(&(id.clone(), frame as u8))
                    {
                        continue;
                    }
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
                .entry(("Overlay".into(), id.clone()))
                .or_insert(entry);
        }
        let (objects, budget, limited) = crate::map_sprites::load(
            install,
            catalog,
            &palette,
            selected.as_ref(),
            previous,
            cancelled,
        )?;
        palette.objects.extend(objects);
        palette.budget = budget;
        palette.building_variants_limited = limited;
        for (key, object) in &palette.objects {
            if let Some(preview) = palette.entries.get_mut(key)
                && preview.empty_building_body
            {
                let image = object.image(0);
                preview.detail = deferred!(
                    assets.name_building_attachment_layer,
                    name = image.info.name
                );
                preview.image = Some(image.clone());
            }
        }
        palette.water_objects.extend(crate::map_sprites::load_water(
            install,
            catalog,
            &palette,
            selected.as_ref(),
            previous,
            cancelled,
        )?);
        ensure!(!cancelled(), "operation cancelled");
        palette.complete = plan.is_none();
        Ok(palette)
    }
}

/// Resolve the art section that owns an object's `Picture=` declaration.
///
/// The editor used to treat every non-voxel preview as an SHP and therefore
/// silently ignored VERA's picture art.  Keep this resolution in one place so
/// objects and overlays follow the engine's Image= rules, while animations
/// keep their own ART section's declaration regardless of the SHP Image=.
pub(crate) fn picture_declaration<'a>(
    catalog: &'a Catalog,
    section: &str,
    id: &str,
) -> Option<(&'a str, &'a vera20k_core::rules::art_data::PictureDecl)> {
    if section == "Animations" {
        // AnimType Picture belongs to its own ART body. Image= only selects
        // its SHP filename; following it here disagrees with the native binder.
        return catalog.art.resolve_declared_picture(id, "");
    }
    let rules_image = if section == "Infantry" {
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

/// Cumulative admission budget for independent Picture declarations.
///
/// Successful loads charge both sources (including the mask) and a conservative
/// whole-pair decode peak. Scratch is deliberately not refunded: reusing this
/// budget bounds a batch, even when individual decoders have already been dropped.
/// Failed/cancelled loads do not charge it. AssetManager may still retain a source
/// snapshot from an unsuccessful read; this is not an allocator/cache quota.
pub(crate) struct PictureBudget {
    source_remaining: usize,
    decoded_remaining: usize,
}

impl PictureBudget {
    pub(crate) fn new(max_source_bytes: usize, max_decoded_bytes: usize) -> Self {
        Self {
            source_remaining: max_source_bytes,
            decoded_remaining: max_decoded_bytes,
        }
    }

    pub(crate) fn source_remaining(&self) -> usize {
        self.source_remaining
    }

    pub(crate) fn decoded_remaining(&self) -> usize {
        self.decoded_remaining
    }
}

const PICTURE_SOURCE_FILE_MAX: usize = 8 << 20;

fn check_picture_cancelled(cancelled: &dyn Fn() -> bool) -> Result<()> {
    ensure!(!cancelled(), "operation cancelled");
    Ok(())
}

fn picture_budget_add(a: usize, b: usize) -> Result<usize> {
    a.checked_add(b)
        .context("Picture budget arithmetic overflow")
}

fn picture_budget_mul(a: usize, b: usize) -> Result<usize> {
    a.checked_mul(b)
        .context("Picture budget arithmetic overflow")
}

/// Full retained frames plus four working canvases, frame/ANMF descriptors,
/// and a codec/metadata allowance. Include source snapshots separately in the
/// pair total. This is conservative admission accounting, not an allocator hook.
fn picture_decode_cost(header: PictureHeader, source_len: usize) -> Result<usize> {
    ensure!(
        header.width > 0 && header.height > 0 && header.frames > 0,
        "Picture has an empty canvas or no frames"
    );
    let width = usize::try_from(header.width)?;
    let height = usize::try_from(header.height)?;
    let frames = usize::try_from(header.frames)?;
    let canvas = picture_budget_mul(picture_budget_mul(width, height)?, 4)?;
    let canvases = picture_budget_mul(canvas, picture_budget_add(frames, 4)?)?;
    let descriptors = picture_budget_mul(frames, 64)?;
    let codec = picture_budget_add(picture_budget_mul(source_len, 8)?, 1 << 20)?;
    // Core checks retained storage after FrameStream::new. Do the same check
    // here, BEFORE constructing its working canvases as well.
    let retained = picture_budget_mul(
        picture_budget_add(canvas, std::mem::size_of::<Vec<u8>>())?,
        frames,
    )?;
    vera20k_core::assets::picture_file::check_picture_storage(u64::try_from(retained)?)?;
    vera20k_core::assets::picture_file::check_picture_storage(u64::try_from(picture_budget_mul(
        canvas, 3,
    )?)?)?;
    picture_budget_add(picture_budget_add(canvases, descriptors)?, codec)
}

use crate::picture_input as picture_png;

struct PicturePairPreflight<'a> {
    picture_bytes: std::borrow::Cow<'a, [u8]>,
    mask_bytes: Option<std::borrow::Cow<'a, [u8]>>,
    picture: PictureHeader,
    mask: Option<PictureHeader>,
    canvas: [u32; 2],
    scale: u32,
    source_bytes: usize,
    decoded_bytes: usize,
}

impl<'a> PicturePairPreflight<'a> {
    fn read(
        bytes: &'a [u8],
        mask_bytes: Option<&'a [u8]>,
        size: Option<[i32; 2]>,
        budget: &PictureBudget,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        check_picture_cancelled(cancelled)?;
        ensure!(
            bytes.len() <= PICTURE_SOURCE_FILE_MAX,
            "Picture source exceeds 8 MiB"
        );
        let mask_len = mask_bytes.map_or(0, <[u8]>::len);
        ensure!(
            mask_len <= PICTURE_SOURCE_FILE_MAX,
            "Picture mask source exceeds 8 MiB"
        );
        let source_bytes = picture_budget_add(bytes.len(), mask_len)?;
        ensure!(
            source_bytes <= budget.source_remaining,
            "Picture source budget exceeded"
        );
        ensure!(
            source_bytes <= budget.decoded_remaining,
            "Picture decoded budget exceeded by sources"
        );

        // Neither header inspection nor pixel decoding may see compressed PNG
        // metadata. Keep both sanitized streams alive for the complete decode,
        // and admit their copies before allocating them. Original VFS sources
        // are still charged, including every removed metadata byte.
        let scratch_limit = budget.decoded_remaining - source_bytes;
        let picture_bytes = picture_png::sanitize(bytes, scratch_limit, cancelled)
            .context("Picture header preflight failed")?;
        let picture_copy = picture_png::owned_bytes(&picture_bytes);
        let mask_bytes = mask_bytes
            .map(|bytes| {
                picture_png::sanitize(bytes, scratch_limit - picture_copy, cancelled)
                    .context("Picture mask header preflight failed")
            })
            .transpose()?;
        let scratch_bytes = picture_budget_add(
            picture_copy,
            mask_bytes.as_ref().map_or(0, picture_png::owned_bytes),
        )?;
        // read_info itself may allocate from IHDR. Admit fixed PNG dimensions
        // and acTL counts before invoking any engine/codec header reader.
        let fixed_picture = picture_png::header(picture_bytes.as_ref(), cancelled)?;
        let fixed_mask = mask_bytes
            .as_deref()
            .map(|bytes| picture_png::header(bytes, cancelled))
            .transpose()?
            .flatten();
        let mut minimum = picture_budget_add(source_bytes, scratch_bytes)?;
        if let Some(header) = fixed_picture {
            minimum = picture_budget_add(minimum, picture_decode_cost(header, bytes.len())?)?;
        }
        if let Some(header) = fixed_mask {
            minimum = picture_budget_add(minimum, picture_decode_cost(header, mask_len)?)?;
        }
        ensure!(
            minimum <= budget.decoded_remaining,
            "Picture decoded budget exceeded before PNG header decode"
        );
        check_picture_cancelled(cancelled)?;
        let picture = PictureHeader::read(picture_bytes.as_ref())
            .context("Picture header preflight failed")?;
        ensure!(
            fixed_picture.is_none_or(|header| header == picture),
            "Picture PNG fixed header disagrees with decoder"
        );
        check_picture_cancelled(cancelled)?;
        let mask = mask_bytes
            .as_deref()
            .map(|bytes| {
                check_picture_cancelled(cancelled)?;
                let header =
                    PictureHeader::read(bytes).context("Picture mask header preflight failed")?;
                check_picture_cancelled(cancelled)?;
                Ok::<_, anyhow::Error>(header)
            })
            .transpose()?;
        if let Some(mask) = mask {
            ensure!(
                fixed_mask.is_none_or(|header| header == mask),
                "Picture mask PNG fixed header disagrees with decoder"
            );
            ensure!(
                mask == picture,
                "Picture mask dimensions or frame count do not match picture"
            );
        }
        let canvas = size
            .map(|size| {
                [
                    u32::try_from(size[0]).unwrap_or_default(),
                    u32::try_from(size[1]).unwrap_or_default(),
                ]
            })
            .unwrap_or([picture.width, picture.height]);
        ensure!(
            canvas[0] > 0 && canvas[1] > 0,
            tr!(assets.picture_size_cannot_empty)
        );
        let scale = picture.width / canvas[0];
        ensure!(
            scale > 0
                && scale <= 8
                && scale == picture.height / canvas[1]
                && canvas[0].checked_mul(scale) == Some(picture.width)
                && canvas[1].checked_mul(scale) == Some(picture.height),
            tr!(
                assets.picture_dimensions_width_x_height_multiple,
                width = picture.width,
                height = picture.height,
                w = canvas[0],
                h = canvas[1]
            )
        );
        let mut decoded_bytes = picture_budget_add(
            picture_budget_add(source_bytes, scratch_bytes)?,
            picture_decode_cost(picture, bytes.len())?,
        )?;
        if let Some(mask) = mask {
            decoded_bytes =
                picture_budget_add(decoded_bytes, picture_decode_cost(mask, mask_len)?)?;
        }
        ensure!(
            decoded_bytes <= budget.decoded_remaining,
            "Picture decoded budget exceeded"
        );
        check_picture_cancelled(cancelled)?;
        Ok(Self {
            picture_bytes,
            mask_bytes,
            picture,
            mask,
            canvas,
            scale,
            source_bytes,
            decoded_bytes,
        })
    }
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
        let (art_section, declaration) =
            picture_declaration(catalog, section, id).with_context(|| {
                deferred!(
                    assets.section_id_no_picture_art_declaration,
                    section = section,
                    id = id
                )
            })?;
        Self::read_declared(install, catalog, art_section, id, declaration)?.with_context(|| {
            deferred!(
                assets.file_not_found_id_picture_file,
                id = id,
                file = declaration.file
            )
        })
    }

    /// A missing named main image is optional; invalid parents, selected
    /// unreadable images and invalid masks remain errors.
    pub(crate) fn read_named(
        install: &Install,
        catalog: &Catalog,
        section: &str,
        id: &str,
        named: &str,
    ) -> Result<Option<Self>> {
        let (art_section, parent) = picture_declaration(catalog, section, id)
            .with_context(|| format!("[{section}] {id} has no parent Picture declaration"))?;
        let declaration = vera20k_core::rules::art_data::PictureDecl {
            file: format!("{named}.png"),
            size: parent.size,
        };
        Self::read_declared(install, catalog, art_section, named, &declaration)
    }

    fn read_declared(
        install: &Install,
        catalog: &Catalog,
        art_section: &str,
        id: &str,
        declaration: &vera20k_core::rules::art_data::PictureDecl,
    ) -> Result<Option<Self>> {
        // Resolve existence separately: an unreadable selected file is an
        // error, not a missing optional bib or a reason to try a smaller twin.
        let Some((name, ())) =
            catalog
                .art
                .find_picture(art_section, declaration, &install.theater_name, |file| {
                    install.manager.contains(file).then_some(())
                })
        else {
            return Ok(None);
        };
        let bytes = install
            .manager
            .get_ref(&name)
            .with_context(|| deferred!(assets.cannot_read_picture_name_id, id = id, name = name))?;
        let picture = PictureFrames::decode(bytes)
            .with_context(|| deferred!(assets.failed_parse_picture_file_name, name = name))?;
        let canvas = declaration
            .size
            .map(|size| {
                [
                    u32::try_from(size[0]).unwrap_or_default(),
                    u32::try_from(size[1]).unwrap_or_default(),
                ]
            })
            .unwrap_or([picture.width, picture.height]);
        ensure!(
            canvas[0] > 0 && canvas[1] > 0,
            deferred!(assets.picture_size_cannot_empty)
        );
        let scale_x = picture.width / canvas[0];
        let scale_y = picture.height / canvas[1];
        ensure!(
            scale_x > 0
                && scale_x <= 8
                && scale_x == scale_y
                && [picture.width, picture.height] == [canvas[0] * scale_x, canvas[1] * scale_x],
            deferred!(
                assets.picture_name_dimensions_width_x_height,
                name = name,
                width = picture.width,
                height = picture.height,
                w = canvas[0],
                h = canvas[1]
            )
        );
        let mask_name = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem);
        let mask_name = format!("{mask_name}.mask.png");
        let mask = vera20k_core::assets::picture_file::find_picture(&mask_name, |name| {
            install.manager.contains(name).then_some(())
        })
        .map(|(name, ())| {
            let bytes = install
                .manager
                .get_ref(&name)
                .with_context(|| deferred!(assets.cannot_read_picture_mask_name, name = name))?;
            let mask = PictureFrames::decode(bytes)
                .with_context(|| deferred!(assets.picture_mask_parse_failed, name = name))?;
            ensure!(
                mask.width == picture.width
                    && mask.height == picture.height
                    && mask.frames.len() == picture.frames.len(),
                deferred!(
                    assets.picture_mask_mask_image_file_differ,
                    mask = name,
                    file = declaration.file
                )
            );
            Ok::<_, anyhow::Error>(mask)
        })
        .transpose()?;
        let source = install
            .manager
            .resolve_ref(&name)
            .map_or_else(String::new, |source| source.source_archive.into());
        Ok(Some(Self {
            name,
            picture,
            mask,
            canvas,
            scale: scale_x,
            source,
        }))
    }
    /// Bounded opt-in reader; the legacy `read` path remains unchanged.
    /// Resolve names without opening payloads, read each selected VFS winner
    /// once, then admit the COMPLETE pair before either pixel decoder runs.
    pub(crate) fn read_bounded(
        install: &Install,
        catalog: &Catalog,
        section: &str,
        id: &str,
        budget: &mut PictureBudget,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        check_picture_cancelled(cancelled)?;
        let (art_section, declaration) =
            picture_declaration(catalog, section, id).with_context(|| {
                tr!(
                    assets.section_id_no_picture_art_declaration,
                    section = section,
                    id = id
                )
            })?;
        Self::read_declared_bounded(
            install,
            catalog,
            art_section,
            id,
            declaration,
            budget,
            cancelled,
        )?
        .with_context(|| {
            tr!(
                assets.file_not_found_id_picture_file,
                id = id,
                file = declaration.file
            )
        })
    }

    /// A Picture building's BibShape/Buildup names NAME.png beside its own
    /// declaration, inheriting its PictureSize and theater section, not an
    /// independently declared animation of the same name. Only a missing main
    /// image returns None; cancellation, budget and decoding failures propagate.
    pub(crate) fn read_named_bounded(
        install: &Install,
        catalog: &Catalog,
        section: &str,
        id: &str,
        named: &str,
        budget: &mut PictureBudget,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Self>> {
        check_picture_cancelled(cancelled)?;
        let (art_section, parent) = picture_declaration(catalog, section, id)
            .with_context(|| format!("[{section}] {id} has no parent Picture declaration"))?;
        let declaration = vera20k_core::rules::art_data::PictureDecl {
            file: format!("{named}.png"),
            size: parent.size,
        };
        Self::read_declared_bounded(
            install,
            catalog,
            art_section,
            named,
            &declaration,
            budget,
            cancelled,
        )
    }

    fn read_declared_bounded(
        install: &Install,
        catalog: &Catalog,
        art_section: &str,
        id: &str,
        declaration: &vera20k_core::rules::art_data::PictureDecl,
        budget: &mut PictureBudget,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Self>> {
        check_picture_cancelled(cancelled)?;
        let Some((name, ())) =
            catalog
                .art
                .find_picture(art_section, declaration, &install.theater_name, |file| {
                    install.manager.contains(file).then_some(())
                })
        else {
            check_picture_cancelled(cancelled)?;
            return Ok(None);
        };
        let mask_stem = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem);
        let mask_requested = format!("{mask_stem}.mask.png");
        let mask_name = vera20k_core::assets::picture_file::find_picture(&mask_requested, |file| {
            install.manager.contains(file).then_some(())
        })
        .map(|(name, ())| name.into_owned());
        check_picture_cancelled(cancelled)?;

        let read_limit = budget.source_remaining.min(budget.decoded_remaining);
        let picture = install
            .manager
            .resolve_ref_bounded(&name, read_limit.min(PICTURE_SOURCE_FILE_MAX))
            .with_context(|| {
                tr!(
                    assets.reading_picture_name_id_failed_exceeded,
                    id = id,
                    name = name
                )
            })?
            .with_context(|| tr!(assets.picture_name_unavailable_preflight, name = name))?;
        check_picture_cancelled(cancelled)?;
        let remaining = read_limit
            .checked_sub(picture.bytes.len())
            .context("Picture source budget exceeded")?;
        let mask = mask_name
            .as_ref()
            .map(|name| {
                check_picture_cancelled(cancelled)?;
                let asset = install
                    .manager
                    .resolve_ref_bounded(name, remaining.min(PICTURE_SOURCE_FILE_MAX))
                    .with_context(|| {
                        tr!(
                            assets.reading_picture_mask_name_failed_exceeded,
                            name = name
                        )
                    })?
                    .with_context(|| {
                        tr!(assets.picture_mask_name_unavailable_preflight, name = name)
                    })?;
                check_picture_cancelled(cancelled)?;
                Ok::<_, anyhow::Error>(asset)
            })
            .transpose()?;
        let preflight = PicturePairPreflight::read(
            picture.bytes,
            mask.as_ref().map(|asset| asset.bytes),
            declaration.size,
            budget,
            cancelled,
        )
        .with_context(|| format!("Picture {name} / mask {mask_name:?} preflight"))?;

        let source_remaining = budget
            .source_remaining
            .checked_sub(preflight.source_bytes)
            .context("Picture source budget exceeded")?;
        let decoded_remaining = budget
            .decoded_remaining
            .checked_sub(preflight.decoded_bytes)
            .context("Picture decoded budget exceeded")?;
        check_picture_cancelled(cancelled)?;
        let decoded = PictureFrames::decode(preflight.picture_bytes.as_ref())
            .with_context(|| tr!(assets.failed_parse_picture_file_name, name = name))?;
        check_picture_cancelled(cancelled)?;
        let decoded_mask = preflight
            .mask_bytes
            .as_deref()
            .map(|bytes| {
                check_picture_cancelled(cancelled)?;
                let decoded = PictureFrames::decode(bytes).with_context(|| {
                    tr!(
                        assets.picture_mask_parse_failed,
                        name = format!("{mask_name:?}")
                    )
                })?;
                check_picture_cancelled(cancelled)?;
                Ok::<_, anyhow::Error>(decoded)
            })
            .transpose()?;
        let matches_header = |decoded: &PictureFrames, header: PictureHeader| {
            decoded.width == header.width
                && decoded.height == header.height
                && decoded.frames.len() == header.frames as usize
        };
        ensure!(
            matches_header(&decoded, preflight.picture),
            "Picture changed after header preflight"
        );
        if let (Some(decoded), Some(header)) = (&decoded_mask, preflight.mask) {
            ensure!(
                matches_header(decoded, header),
                "Picture mask changed after header preflight"
            );
        }
        let result = Self {
            name,
            picture: decoded,
            mask: decoded_mask,
            canvas: preflight.canvas,
            scale: preflight.scale,
            source: picture.source_archive.to_owned(),
        };
        check_picture_cancelled(cancelled)?;
        // One non-fallible commit after all reads, validation and both decodes.
        budget.source_remaining = source_remaining;
        budget.decoded_remaining = decoded_remaining;
        Ok(Some(result))
    }

    pub(crate) fn frame_count(&self) -> usize {
        self.picture.frames.len()
    }

    /// Uncropped output canvas in game pixels (PictureSize when declared),
    /// not the high-resolution encoded dimensions. `frame` never exceeds it.
    pub(crate) fn canvas_size(&self) -> [u32; 2] {
        self.canvas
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
            .with_context(|| {
                deferred!(
                    assets.picture_name_frame_frame_out_range,
                    name = name,
                    frame = frame
                )
            })?;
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
            model_remap_gain: None,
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
                detail: deferred!(
                    assets.name_picture_frame_index_count,
                    name = image.info.name,
                    index = image.info.index,
                    count = image.info.count
                ),
                image: Some(Arc::new(image)),
                voxel: false,
                empty_building_body: false,
                building_shp: None,
            },
            Err(error) => SpritePreview {
                image: None,
                // Cache the full chain while its deferred contexts are available.
                // Changing the UI language must never reopen or decode the asset.
                detail: Message::Localized(LocalizedString::new(|| {
                    tr!(
                        assets.picture_art_unavailable_error,
                        error = format!("{error:#}")
                    )
                })),
                voxel: false,
                empty_building_body: section == "Structures",
                building_shp: None,
            },
        };
    }
    if voxel && catalog.art.resolve_declared_model(id, &image).is_some() {
        return match crate::map_sprites::model_frames(install, catalog, id, &image).and_then(
            |frames| {
                frames
                    .into_iter()
                    .next()
                    .context(deferred!(assets.model_no_visible_frames))
            },
        ) {
            Ok(image) => SpritePreview {
                detail: deferred!(
                    assets.name_model_frame_index_count,
                    name = image.info.name,
                    index = image.info.index,
                    count = image.info.count
                ),
                image: Some(image),
                voxel: true,
                empty_building_body: false,
                building_shp: None,
            },
            Err(error) => SpritePreview {
                image: None,
                detail: Message::Localized(LocalizedString::new(|| {
                    tr!(
                        assets.model_art_unavailable_error,
                        error = format!("{error:#}")
                    )
                })),
                voxel: true,
                empty_building_body: section == "Structures",
                building_shp: None,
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
            crate::infantry_appearance::retained_shp_candidates(
                &appearance.loads,
                install.theater.extension,
                &install.theater_name,
            )
        }
    } else if section == "Infantry"
        && let Some(appearance) = catalog.infantry_appearance(id)
    {
        // Use the game's retained LoadSHP requests, including Arctic art.
        crate::infantry_appearance::retained_shp_candidates(
            &appearance.shp_loads,
            install.theater.extension,
            &install.theater_name,
        )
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
            catalog,
            &image,
            catalog
                .art
                .exact_entry(id)
                .is_some_and(|art| art.use_buffer),
        )
        .map(Some)
    } else {
        selected
            .with_context(|| {
                deferred!(assets.image_not_found_names, names = candidates.join(" / "))
            })
            .and_then(|name| {
                if section == "Structures" {
                    let source = install.manager.resolve_ref(name);
                    let palette = building_palette(
                        install,
                        catalog,
                        id,
                        source.map(|source| (name.as_str(), source.source_archive)),
                    );
                    return decode_shp(install, name, &palette);
                }
                let mut custom_palette =
                    object_custom_palette(install, catalog, section, metadata_image);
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
    let building_shp = if section == "Structures" && !voxel {
        selected.cloned()
    } else {
        None
    };
    match loaded {
        Ok(Some(image)) => SpritePreview {
            detail: if voxel {
                deferred!(
                    assets.name_frame_index_count_static_voxel,
                    name = image.info.name,
                    index = image.info.index,
                    count = image.info.count
                )
            } else {
                deferred!(
                    assets.name_frame_index_count,
                    name = image.info.name,
                    index = image.info.index,
                    count = image.info.count
                )
            },
            image: Some(Arc::new(image)),
            voxel,
            empty_building_body: false,
            building_shp,
        },
        Ok(None) => SpritePreview {
            image: None,
            detail: deferred!(
                assets.name_no_visible_frames,
                name = selected.map_or("SHP", String::as_str)
            ),
            voxel,
            empty_building_body: section == "Structures",
            building_shp,
        },
        Err(error) => SpritePreview {
            image: None,
            detail: Message::Localized(LocalizedString::new(|| format!("{error:#}"))),
            voxel,
            empty_building_body: false,
            building_shp,
        },
    }
}
pub(crate) fn object_custom_palette(
    install: &Install,
    catalog: &Catalog,
    section: &str,
    image: &str,
) -> Option<Palette> {
    if section == "Terrain" {
        // Match overlay_atlas::terrain_custom_palette, including its theater suffix.
        if !catalog.phobos {
            return None;
        }
        let name = catalog.art.techno_palette(image)?;
        return load_palette(install, &format!("{name}{}.pal", install.theater.extension));
    }
    techno_palette(install, catalog, image)
}

pub(crate) fn techno_palette(install: &Install, catalog: &Catalog, image: &str) -> Option<Palette> {
    let file = crate::infantry_appearance::techno_palette_filename(
        catalog,
        image,
        install.theater.extension,
    )?;
    load_palette(install, &file)
}

fn load_palette(install: &Install, name: &str) -> Option<Palette> {
    Palette::from_bytes(install.manager.get_ref(name)?).ok()
}

pub(crate) fn building_palette(
    install: &Install,
    catalog: &Catalog,
    id: &str,
    body: Option<(&str, &str)>,
) -> Palette {
    // TerrainPalette wins over Palette for the body and all shared SHP parts.
    // Preserve the legacy CITY exceptions below when no Palette is requested.
    let image = catalog.building_art_image(id);
    let terrain = catalog
        .art
        .resolve_metadata_entry(id, image)
        .is_some_and(|art| art.terrain_palette);
    if !terrain {
        let appearance = catalog.building_appearance(id);
        if let Some(palette) = appearance.and_then(|a| a.custom_palette.as_deref()) {
            return palette.clone();
        }
        // Preserve standalone previews and explicit overrides of the legacy
        // CITY art below, even when the mod supplies no matching Rules section.
        if (appearance.is_none()
            || (body.is_some_and(|(name, _)| name.starts_with("CITY"))
                && catalog.rules.section(id).is_none()))
            && let Some(palette) = techno_palette(install, catalog, image)
        {
            return palette;
        }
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
    if terrain {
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
        .context(deferred!(assets.cannot_read_image_asset))?;
    let bytes = source.bytes;
    let count = usize::from(ShpFile::frame_count_from_bytes(bytes)?);
    for index in 0..count {
        let [width, height] = shp_frame_dimensions(bytes, index)?;
        if width == 0 || height == 0 {
            continue;
        }
        let indices = ShpFile::decode_frame(bytes, index)?;
        if !indices.iter().any(|&i| i != 0) {
            continue;
        }
        return decode_shp_frame(install, name, palette, index).map(Some);
    }
    Ok(None)
}
pub(crate) fn shp_frame_dimensions(bytes: &[u8], index: usize) -> Result<[u32; 2]> {
    let count = usize::from(ShpFile::frame_count_from_bytes(bytes)?);
    ensure!(index < count, deferred!(assets.shp_frame_out_range));
    let offset = 8 + index * 24 + 4;
    let size = bytes
        .get(offset..offset + 4)
        .context(deferred!(assets.truncated_shp_frame_header))?;
    let width = u32::from(u16::from_le_bytes([size[0], size[1]]));
    let height = u32::from(u16::from_le_bytes([size[2], size[3]]));
    ensure!(
        width * height <= 4 * 1024 * 1024,
        deferred!(assets.invalid_shp_frame_dimensions)
    );
    Ok([width, height])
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
        .context(deferred!(assets.cannot_read_image_asset))?;
    let bytes = source.bytes;
    let [width, height] = shp_frame_dimensions(bytes, index)?;
    ensure!(width > 0 && height > 0, deferred!(assets.empty_shp_frame));
    let indices = ShpFile::decode_frame(bytes, index)?;
    let word = |offset| u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
    let count = usize::from(ShpFile::frame_count_from_bytes(bytes)?);
    let offset = 8 + index * 24;
    let rgba = indices
        .iter()
        .flat_map(|&i| {
            let c = palette.color(i);
            [c.r, c.g, c.b, if i == 0 { 0 } else { 255 }]
        })
        .collect();
    Ok(DecodedImage {
        model_remap_gain: None,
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
fn voxel_image(
    install: &Install,
    catalog: &Catalog,
    image: &str,
    use_buffer: bool,
) -> Result<DecodedImage> {
    crate::map_sprites::voxel_frames(
        install,
        catalog.voxel_light,
        image,
        false,
        false,
        [0; 3],
        use_buffer,
    )
    .map(|frames| (*frames[0]).clone())
}

#[cfg(test)]
#[path = "sprites_bounded_tests.rs"]
mod bounded_tests;

#[cfg(test)]
#[path = "sprites_picture_regression_tests.rs"]
mod picture_regression_tests;
