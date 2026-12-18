use super::*;
use crate::sprites::{SpritePreview, picture_declaration, shp_frame_dimensions};
use vera20k_core::rules::art_data::{ArtEntry, BuildingAnimConfig, BuildingAnimKind};

type Layer = (Arc<DecodedImage>, [i32; 2]);
type BodyAndShadow = (Option<Arc<DecodedImage>>, Option<Arc<DecodedImage>>);
type FrameCache = HashMap<(String, usize), Option<Arc<DecodedImage>>>;

/// Additional SHP samples and flattened images per sprite palette. Counts
/// work at allocation time, even when a temporary image is released later.
#[derive(Clone)]
pub(super) struct Budget {
    remaining: usize,
    exhausted: bool,
    source_remaining: Option<usize>,
}

impl Budget {
    pub(super) fn new() -> Self {
        Self {
            remaining: 128 * 1024 * 1024,
            exhausted: false,
            source_remaining: None,
        }
    }

    pub(super) fn blackout() -> Self {
        Self {
            remaining: 32 << 20,
            source_remaining: Some(32 << 20),
            ..Self::new()
        }
    }

    pub(super) fn exhausted(&self) -> bool {
        self.exhausted
    }

    fn charge(&mut self, pixels: usize) -> Result<()> {
        let Some(remaining) = self.remaining.checked_sub(pixels * 5) else {
            self.exhausted = true;
            anyhow::bail!("building appearance budget exhausted");
        };
        self.remaining = remaining;
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    install: &Install,
    catalog: &Catalog,
    id: &str,
    image_id: &str,
    metadata_image: &str,
    art: Option<&ArtEntry>,
    preview: &SpritePreview,
    facings: Vec<Arc<DecodedImage>>,
    turret_rules: Option<&RuleSet>,
    allow_turret: bool,
    budget: &mut Budget,
    blackout_budget: &mut Budget,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<ObjectSprite>> {
    let palette = building_palette(
        install,
        catalog,
        metadata_image,
        preview
            .image
            .as_ref()
            .map(|image| (image.info.name.as_str(), image.info.source.as_str())),
    );
    let mut sampler = Sampler {
        install,
        catalog,
        palette: &palette,
        art,
        casts_shadow: !catalog
            .rules
            .section_or_empty(id)
            .read_bool("NoShadow", false),
        shp: preview.building_shp.as_deref(),
        fallback_body: facings.first().cloned(),
        bib: art
            .and_then(|art| art.bib_shape.as_deref())
            .and_then(|bib| {
                let image = catalog.art.resolve_anim_image_id(bib);
                art_data::object_shp_candidates(
                    Some(&catalog.art),
                    &image,
                    install.theater.extension,
                    &install.theater_name,
                )
                .into_iter()
                .find(|name| install.manager.contains(name))
            }),
        animation_frames: None,
        activity_pictures: None,
        body_picture: picture_declaration(catalog, "Structures", id).map(|_| id),
        bib_picture: picture_declaration(catalog, "Structures", id)
            .and_then(|_| art.and_then(|art| art.bib_shape.as_deref())),
        picture_cache: None,
        frames: HashMap::new(),
        animation_images: HashMap::new(),
        shadows: HashMap::new(),
        cancelled,
    };
    if let Some(body) = &sampler.fallback_body
        && sampler.shp == Some(body.info.name.as_str())
    {
        sampler.frames.insert(
            (body.info.name.clone(), body.info.index),
            Some(body.clone()),
        );
    }
    // SHP bodies use signed scenario frame selection when available. Picture
    // bodies use the same frame selection through their own decoded source.
    let appearance = catalog.building_appearance(id);
    let exact_body = sampler.shp.is_some() && appearance.is_some_and(|rule| rule.strength() > 0);
    let can_be_occupied = appearance.is_some_and(|rule| rule.can_be_occupied());
    let normal = sampler.sample(0, false, exact_body, can_be_occupied, false, None)?;
    let anchor = art.map_or([0., -15.], |art| {
        [art.x_draw_offset as f32, art.y_draw_offset as f32 - 15.]
    });
    let mut base = make_sprite(normal, anchor, facings);
    if allow_turret && let Some(rules) = turret_rules {
        let body = base.facings.first().cloned().unwrap_or_else(empty_body);
        if let Some(guns) = building_gun_frames(install, catalog, rules, id, image_id) {
            base.voxel_turret = Some(VoxelTurretSprite {
                body,
                facings: guns.facings,
                z_adjust: rules.object(id).unwrap().turret_anim_z_adjust,
                parts: guns.parts,
            });
        } else {
            base.shp_turret = building_shp_turret(install, catalog, rules, id, &palette, body);
        }
        flatten_turret(&mut base, art, None)?;
    }
    let base_visible = !base.facings.is_empty();
    if let Some(appearance) = appearance.filter(|rule| rule.strength() > 0) {
        for key in appearance.sprite_keys().filter(|key| *key != (0, false)) {
            ensure!(!cancelled(), "operation cancelled");
            if budget.exhausted() {
                break;
            }
            let sampled = sampler.sample(
                key.0,
                key.1,
                exact_body,
                can_be_occupied,
                false,
                Some(budget),
            );
            let (body, shadow) = match sampled {
                Ok(sampled) => sampled,
                Err(_) if budget.exhausted() => break,
                Err(err) => return Err(err),
            };
            let mut variant = make_sprite((body, shadow), anchor, Vec::new());
            variant.shp_turret = base.shp_turret.clone();
            variant.voxel_turret = base.voxel_turret.clone();
            // Retain the complete scene representation if optional ghost
            // composites cannot fit. Those callers use the selected body.
            let _ = flatten_turret(&mut variant, art, Some(budget));
            let variant = (!variant.facings.is_empty()).then_some(Box::new(variant));
            base.building_states.push((key, variant));
        }
    }
    if exact_body
        && appearance.is_some_and(|rules| rules.powered_special())
        && art.is_some_and(|art| {
            art.building_anims.iter().any(|anim| {
                let powered_special =
                    art.building_anim_power[usize::from(anim.native_slot)].powered_special;
                (anim.native_slot == 19 && !powered_special)
                    || (visible_at_rest(anim) && powered_special)
            })
        })
    {
        // Complete the published poses first. A separate budget keeps optional
        // inspection work from affecting other buildings' map appearances.
        for (key, sprite) in std::iter::once(((0, false), &mut base.house_blackout))
            .take(usize::from(base.draw_body))
            .chain(base.building_states.iter_mut().filter_map(|(key, state)| {
                let state = state.as_mut().filter(|state| state.draw_body)?;
                Some((*key, &mut state.house_blackout))
            }))
        {
            ensure!(!cancelled(), "operation cancelled");
            if blackout_budget.exhausted() {
                break;
            }
            let sampled = sampler.sample(
                key.0,
                key.1,
                true,
                can_be_occupied,
                true,
                Some(blackout_budget),
            );
            ensure!(!cancelled(), "operation cancelled");
            if let Ok((Some(body), shadow)) = sampled {
                *sprite = Some(Box::new(HouseBlackoutSprite { body, shadow }));
            }
        }
    }
    if !base_visible {
        if let Some(image) = base.building_states.iter().find_map(|(_, sprite)| {
            sprite
                .as_ref()
                .and_then(|sprite| sprite.facings.first().cloned())
        }) {
            // The material picker requires a representative image. A record
            // selecting the invisible state still has no scene appearance.
            base.facings.push(image);
            base.building_states.push(((0, false), None));
        } else {
            return Ok(None);
        }
    }
    Ok(Some(base))
}

fn empty_body() -> Arc<DecodedImage> {
    Arc::new(DecodedImage {
        model_remap_gain: None,
        info: AssetInfo {
            name: String::new(),
            source: String::new(),
            palette: String::new(),
            palette_source: String::new(),
            index: 0,
            count: 0,
            offset: [0, 0],
            width: 0,
            height: 0,
        },
        indices: Vec::new(),
        rgba: Vec::new(),
    })
}

fn make_sprite(
    (body, shadow): BodyAndShadow,
    anchor: [f32; 2],
    mut facings: Vec<Arc<DecodedImage>>,
) -> ObjectSprite {
    let draw_body = body.is_some();
    if let Some(body) = body {
        // Non-SHP buildings may already have 32 facing images. Preserve the
        // existing route when the body was the only layer.
        if facings
            .first()
            .is_none_or(|first| !Arc::ptr_eq(first, &body))
        {
            facings = vec![body];
        }
    } else {
        facings.clear();
    }
    ObjectSprite {
        facings,
        anchor,
        shadow,
        shp_turret: None,
        voxel_turret: None,
        building_states: Vec::new(),
        house_blackout: None,
        draw_body,
    }
}

fn flatten_turret(
    sprite: &mut ObjectSprite,
    art: Option<&ArtEntry>,
    mut budget: Option<&mut Budget>,
) -> Result<()> {
    let body = sprite.facings.first().cloned().unwrap_or_else(empty_body);
    let offset = if sprite.shp_turret.is_some() {
        art.map_or([0, 0], |art| {
            [
                art.x_draw_offset.saturating_neg(),
                art.y_draw_offset.saturating_neg(),
            ]
        })
    } else {
        [0, 0]
    };
    let guns = if let Some(turret) = &mut sprite.shp_turret {
        turret.previews.clear();
        turret.body = body.clone();
        &turret.facings
    } else if let Some(turret) = &mut sprite.voxel_turret {
        turret.body = body.clone();
        &turret.facings
    } else {
        return Ok(());
    };
    let draw_body = sprite.draw_body;
    // If the ghost budget is exhausted after selecting a turret-only pose,
    // keep a displayable image so the scene can still draw its turret.
    if sprite.facings.is_empty() {
        sprite.facings.push(guns[0].clone());
    }
    sprite.facings = guns
        .iter()
        .map(|gun| merge_turret(&body, gun, offset, draw_body, budget.as_deref_mut()))
        .collect::<Result<_>>()?;
    if let Some(turret) = &mut sprite.shp_turret {
        turret.previews = (0..4)
            .map(|phase| {
                let shift = [
                    offset[0].saturating_add(phase & 1),
                    offset[1].saturating_add((phase >> 1) & 1),
                ];
                turret
                    .facings
                    .iter()
                    .map(|gun| merge_turret(&body, gun, shift, draw_body, budget.as_deref_mut()))
                    .collect::<Result<_>>()
            })
            .collect::<Result<_>>()?;
    }
    Ok(())
}

fn merge_turret(
    body: &Arc<DecodedImage>,
    gun: &Arc<DecodedImage>,
    shift: [i32; 2],
    draw_body: bool,
    budget: Option<&mut Budget>,
) -> Result<Arc<DecodedImage>> {
    if !draw_body && shift == [0, 0] {
        return Ok(gun.clone());
    }
    let layers = if draw_body {
        vec![(body.clone(), [0, 0]), (gun.clone(), shift)]
    } else {
        vec![(gun.clone(), shift)]
    };
    Ok(flatten(&layers, budget)?
        .unwrap_or_else(|| if draw_body { body.clone() } else { gun.clone() }))
}

fn flatten(layers: &[Layer], budget: Option<&mut Budget>) -> Result<Option<Arc<DecodedImage>>> {
    if let [(image, [0, 0])] = layers {
        return Ok(Some(image.clone()));
    }
    let Some((_, [w, h])) = composite_layout(layers) else {
        return Ok(None);
    };
    if let Some(budget) = budget {
        budget.charge(w * h)?;
    }
    Ok(composite(layers).map(Arc::new))
}

struct Sampler<'a> {
    install: &'a Install,
    catalog: &'a Catalog,
    palette: &'a Palette,
    art: Option<&'a ArtEntry>,
    casts_shadow: bool,
    shp: Option<&'a str>,
    fallback_body: Option<Arc<DecodedImage>>,
    bib: Option<String>,
    // An explicit None means the native animation completed or cannot draw.
    // It must not fall back to Start or display the previous frame.
    animation_frames: Option<&'a HashMap<u8, Option<usize>>>,
    activity_pictures: Option<&'a crate::building_activity::ActivityPictures>,
    body_picture: Option<&'a str>,
    bib_picture: Option<&'a str>,
    // Static preparation retains only one full source decoder at a time.
    picture_cache: Option<((String, String), Option<crate::sprites::PictureDecoder>)>,
    frames: FrameCache,
    // A slot and the body may resolve to the same SHP with different palettes.
    animation_images: FrameCache,
    shadows: FrameCache,
    cancelled: &'a dyn Fn() -> bool,
}

pub(crate) fn visible_at_rest(anim: &BuildingAnimConfig) -> bool {
    match anim.kind {
        BuildingAnimKind::Active | BuildingAnimKind::Idle => true,
        BuildingAnimKind::Super => anim.is_primary,
        _ => false,
    }
}

impl Sampler<'_> {
    fn sample(
        &mut self,
        frame: i32,
        damaged: bool,
        exact_body: bool,
        can_be_occupied: bool,
        house_blackout: bool,
        mut budget: Option<&mut Budget>,
    ) -> Result<BodyAndShadow> {
        // Match the core presentation adapter's conversion before array lookup.
        let frame = usize::from(u16::try_from(frame).unwrap_or(0));
        let body = if let Some(id) = self.body_picture {
            let body = self.picture_frame("Structures", id, frame, budget.as_deref_mut())?;
            if body.is_none() && frame != 0 && can_be_occupied {
                self.picture_frame("Structures", id, 0, budget.as_deref_mut())?
            } else {
                body
            }
        } else if let Some(name) = self.shp.filter(|_| exact_body) {
            let body = self.shp_frame(name, frame, budget.as_deref_mut())?;
            if body.is_none() && frame != 0 && can_be_occupied {
                self.shp_frame(name, 0, budget.as_deref_mut())?
            } else {
                body
            }
        } else {
            self.fallback_body.clone()
        };
        ensure!(
            !house_blackout || body.is_some() || self.animation_frames.is_some(),
            "Blackout pose has no retained building body"
        );
        let mut layers = Vec::new();
        let mut shadows = Vec::new();
        // Keep the map's established flattening order and layer positioning.
        let bib = if let Some(id) = self.bib_picture {
            self.picture_frame("NamedBib", id, frame, budget.as_deref_mut())?
        } else if let Some(name) = self.bib.clone() {
            self.shp_frame(&name, frame, budget.as_deref_mut())?
        } else {
            None
        };
        if let Some(bib) = bib {
            if self.casts_shadow {
                let mask = if let Some(id) = self.bib_picture {
                    self.picture_shadow("NamedBib", id, &bib, budget.as_deref_mut())?
                } else {
                    self.shadow(&bib, budget.as_deref_mut())?
                };
                if let Some(mask) = mask {
                    shadows.push((mask, [0, 0]));
                }
            }
            layers.push((bib, [0, 0]));
        }
        if let Some(body) = &body {
            if self.casts_shadow {
                let mask = if let Some(id) = self.body_picture {
                    self.picture_shadow("Structures", id, body, budget.as_deref_mut())?
                } else {
                    self.shadow(body, budget.as_deref_mut())?
                };
                if let Some(mask) = mask {
                    shadows.push((mask, [0, 0]));
                }
            }
            layers.push((body.clone(), [0, 0]));
        }
        if let Some(art) = self.art {
            for anim in &art.building_anims {
                ensure!(!(self.cancelled)(), "operation cancelled");
                let low_power = house_blackout && anim.native_slot == 19;
                if !(visible_at_rest(anim) || low_power)
                    || (house_blackout
                        && art.building_anim_power[usize::from(anim.native_slot)].powered_special)
                {
                    continue;
                }
                let variant = damaged.then_some(anim.damaged_variant.as_ref()).flatten();
                let name = variant.map_or(anim.anim_type.as_str(), |v| v.anim_type.as_str());
                if low_power && name.is_empty() {
                    continue;
                }
                let runtime = self.catalog.art.anim_runtime_config(name);
                let casts_shadow = runtime.is_some_and(|config| config.shadow && !config.flat);
                let start = if let Some(frames) = self.animation_frames {
                    let Some(frame) = *frames.get(&anim.native_slot).with_context(|| {
                        format!(
                            "Missing sampled building animation slot {}",
                            anim.native_slot
                        )
                    })?
                    else {
                        continue;
                    };
                    frame
                } else {
                    let start = runtime.map_or_else(
                        || i32::from(variant.map_or(anim.start_frame, |v| v.start_frame)),
                        |runtime| runtime.start,
                    );
                    let Ok(start) = usize::try_from(start) else {
                        ensure!(!low_power, "Invalid LowPower animation start frame");
                        continue;
                    };
                    start
                };
                let image = if picture_declaration(self.catalog, "Animations", name).is_some() {
                    if self.activity_pictures.is_some() {
                        self.picture_frame("Animations", name, start, budget.as_deref_mut())?
                    } else {
                        // Preserve the static map's tolerant missing-animation behavior.
                        self.picture_frame("Animations", name, start, budget.as_deref_mut())
                            .ok()
                            .flatten()
                    }
                } else {
                    let image = self.catalog.art.resolve_anim_image_id(name);
                    let selected = art_data::effect_shp_candidates(
                        art_data::EffectImageKind::Animation,
                        Some(&self.catalog.art),
                        name,
                        &image,
                        self.install.theater.extension,
                        &self.install.theater_name,
                    )
                    .into_iter()
                    .find(|name| self.install.manager.contains(name));
                    if let Some(selected) = selected {
                        let key = (name.to_owned(), start);
                        if let Some(image) = self.animation_images.get(&key) {
                            image.clone()
                        } else {
                            let (palette, _) = building_anim_palette(
                                self.install,
                                runtime,
                                self.catalog.phobos,
                                self.palette,
                            );
                            let image = decode_if_visible(
                                self.install,
                                &selected,
                                start,
                                &palette,
                                budget.as_deref_mut(),
                                self.animation_frames.is_some(),
                            )?;
                            self.animation_images.insert(key, image.clone());
                            image
                        }
                    } else {
                        ensure!(
                            self.animation_frames.is_none(),
                            "Missing sampled animation image for {name}"
                        );
                        None
                    }
                };
                ensure!(
                    !low_power || image.is_some() || self.animation_frames.is_some(),
                    "LowPower animation has no retained frame"
                );
                if let Some(image) = image {
                    let offsets = self.catalog.art.draw_offsets(name);
                    let x = anim.x.saturating_add(offsets.0);
                    if casts_shadow {
                        let mask = if picture_declaration(self.catalog, "Animations", name)
                            .is_some()
                        {
                            self.picture_shadow("Animations", name, &image, budget.as_deref_mut())?
                        } else {
                            self.shadow(&image, budget.as_deref_mut())?
                        };
                        if let Some(mask) = mask {
                            shadows.push((mask, [x, anim.y]));
                        }
                    }
                    layers.push((image, [x, anim.y.saturating_add(offsets.1)]));
                }
            }
        }
        if self.animation_frames.is_some() {
            ensure!(
                layers.is_empty() || composite_layout(&layers).is_some(),
                "Building activity composite exceeds its bounds"
            );
            ensure!(
                shadows.is_empty() || composite_layout(&shadows).is_some(),
                "Building activity shadow composite exceeds its bounds"
            );
        }
        let image = flatten(&layers, budget.as_deref_mut())?;
        let shadow = flatten(&shadows, budget)?;
        if house_blackout && self.animation_frames.is_none() {
            ensure!(
                image.is_some() && (shadows.is_empty() || shadow.is_some()),
                "Blackout composite exceeds bounds"
            );
        }
        Ok((image.or(body), shadow))
    }

    fn picture_frame(
        &mut self,
        section: &str,
        id: &str,
        frame: usize,
        budget: Option<&mut Budget>,
    ) -> Result<Option<Arc<DecodedImage>>> {
        ensure!(!(self.cancelled)(), "operation cancelled");
        let key = (section.to_owned(), id.to_owned());
        if self.activity_pictures.is_none()
            && self
                .picture_cache
                .as_ref()
                .is_none_or(|(cached, _)| cached != &key)
        {
            self.picture_cache = None;
            let decoder = if section == "NamedBib" {
                crate::sprites::PictureDecoder::read_named(
                    self.install,
                    self.catalog,
                    "Structures",
                    self.body_picture
                        .context("Picture Bib has no parent body")?,
                    id,
                )?
            } else {
                Some(crate::sprites::PictureDecoder::read(
                    self.install,
                    self.catalog,
                    section,
                    id,
                )?)
            };
            self.picture_cache = Some((key.clone(), decoder));
        }
        let decoder = if let Some(pictures) = self.activity_pictures {
            pictures.get(&key)
        } else {
            self.picture_cache.as_ref().map(|(_, decoder)| decoder)
        }
        .with_context(|| format!("Missing prepared Picture for [{section}] {id}"))?;
        let Some(decoder) = decoder else {
            ensure!(
                section == "NamedBib",
                "Required Picture was prepared as absent"
            );
            return Ok(None);
        };
        if frame >= decoder.frame_count() {
            return Ok(None);
        }
        if let Some(budget) = budget {
            let [width, height] = decoder.canvas_size();
            let pixels = (width as usize)
                .checked_mul(height as usize)
                .context("Picture activity canvas overflow")?;
            budget.charge(pixels)?;
        }
        let image = decoder.frame(frame)?;
        ensure!(!(self.cancelled)(), "operation cancelled");
        Ok(image
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[3] != 0)
            .then(|| Arc::new(image)))
    }

    fn picture_shadow(
        &mut self,
        section: &str,
        id: &str,
        image: &DecodedImage,
        budget: Option<&mut Budget>,
    ) -> Result<Option<Arc<DecodedImage>>> {
        let shadow_frame = image
            .info
            .index
            .checked_add(image.info.count / 2)
            .context("Picture shadow frame overflow")?;
        if shadow_frame >= image.info.count {
            return Ok(None);
        }
        let Some(mut shadow) = self.picture_frame(section, id, shadow_frame, budget)? else {
            return Ok(None);
        };
        for pixel in Arc::make_mut(&mut shadow).rgba.as_chunks_mut::<4>().0 {
            *pixel = [0, 0, 0, if pixel[3] == 0 { 0 } else { 128 }];
        }
        Ok(Some(shadow))
    }

    fn shp_frame(
        &mut self,
        name: &str,
        index: usize,
        budget: Option<&mut Budget>,
    ) -> Result<Option<Arc<DecodedImage>>> {
        ensure!(!(self.cancelled)(), "operation cancelled");
        let key = (name.to_owned(), index);
        if let Some(image) = self.frames.get(&key) {
            return Ok(image.clone());
        }
        let image = decode_if_visible(
            self.install,
            name,
            index,
            self.palette,
            budget,
            self.animation_frames.is_some(),
        )?;
        self.frames.insert(key, image.clone());
        Ok(image)
    }

    fn shadow(
        &mut self,
        image: &DecodedImage,
        budget: Option<&mut Budget>,
    ) -> Result<Option<Arc<DecodedImage>>> {
        ensure!(!(self.cancelled)(), "operation cancelled");
        let half = image.info.count / 2;
        if image.info.index >= half {
            return Ok(None);
        }
        let index = image.info.index + half;
        let key = (image.info.name.clone(), index);
        if let Some(mask) = self.shadows.get(&key) {
            return Ok(mask.clone());
        }
        let mask = decode_if_visible(
            self.install,
            &image.info.name,
            index,
            self.palette,
            budget,
            self.animation_frames.is_some(),
        )?
        .map(|mut decoded| {
            let mask = Arc::get_mut(&mut decoded).expect("freshly decoded shadow");
            for pixel in mask.rgba.as_chunks_mut::<4>().0 {
                *pixel = [0, 0, 0, if pixel[3] == 0 { 0 } else { 128 }];
            }
            decoded
        });
        self.shadows.insert(key, mask.clone());
        Ok(mask)
    }
}

fn decode_if_visible(
    install: &Install,
    name: &str,
    index: usize,
    palette: &Palette,
    budget: Option<&mut Budget>,
    strict: bool,
) -> Result<Option<Arc<DecodedImage>>> {
    let mut budget = budget;
    let bytes = match budget
        .as_mut()
        .and_then(|budget| budget.source_remaining.as_mut())
    {
        Some(remaining) => {
            let resolved = install
                .manager
                .resolve_ref_bounded(name, (*remaining).min(8 << 20))?;
            resolved.map(|asset| {
                *remaining -= asset.bytes.len();
                asset.bytes
            })
        }
        None => install.manager.get_ref(name),
    };
    let Some(bytes) = bytes else {
        ensure!(!strict, "Missing building activity SHP {name}");
        return Ok(None);
    };
    let dimensions = shp_frame_dimensions(bytes, index);
    let [w, h] = if strict {
        // Missing body-state frames keep the map's fallback semantics; malformed
        // headers/pixels do not silently become a successful partial picture.
        let count = vera20k_core::assets::shp_file::ShpFile::frame_count_from_bytes(bytes)?;
        if index >= usize::from(count) {
            return Ok(None);
        }
        dimensions.with_context(|| format!("Invalid activity SHP {name} frame {index}"))?
    } else if let Ok(dimensions) = dimensions {
        dimensions
    } else {
        return Ok(None);
    };
    if w == 0 || h == 0 {
        return Ok(None);
    }
    if let Some(budget) = budget {
        budget.charge(w as usize * h as usize)?;
    }
    let decoded = decode_shp_frame(install, name, palette, index);
    let decoded = if strict {
        Some(decoded.with_context(|| format!("Decode activity SHP {name} frame {index}"))?)
    } else {
        decoded.ok()
    };
    Ok(decoded
        .filter(|image| image.indices.iter().any(|&index| index != 0))
        .map(Arc::new))
}

/// Compose one explicit logic-time sample using the same body/bib/attachment
/// order, native offsets, palette and independent ground-mask path as the map.
/// No new resource mount or complete SpritePalette load occurs here.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sample_activity_layers(
    install: &Install,
    catalog: &Catalog,
    id: &str,
    body_name: Option<&str>,
    body_frame: i32,
    damaged: bool,
    house_blackout: bool,
    animation_frames: &HashMap<u8, Option<usize>>,
    pictures: &crate::building_activity::ActivityPictures,
    cancelled: &dyn Fn() -> bool,
) -> Result<crate::map_sprites::HouseBlackoutSprite> {
    let rules_image = catalog
        .rules
        .section_or_empty(id)
        .read_name("Image", 256)
        .unwrap_or(id);
    let metadata_image = catalog
        .alternate_theater_shp("Structures", id)
        .map_or(rules_image, |appearance| appearance.image.as_str());
    let image = catalog.art.resolve_effective_image_id(id, metadata_image);
    let art = catalog.art.get(&image);
    let body_source = body_name
        .map(|name| install.manager.resolve_ref_bounded(name, 8 << 20))
        .transpose()?
        .flatten();
    let palette = building_palette(
        install,
        catalog,
        &image,
        body_name
            .zip(body_source.as_ref())
            .map(|(name, source)| (name, source.source_archive)),
    );
    let mut budget = Budget::blackout();
    let mut sampler = Sampler {
        install,
        catalog,
        palette: &palette,
        art,
        casts_shadow: !catalog
            .rules
            .section_or_empty(id)
            .read_bool("NoShadow", false),
        shp: body_name,
        fallback_body: None,
        bib: art
            .and_then(|art| art.bib_shape.as_deref())
            .and_then(|bib| {
                let image = catalog.art.resolve_anim_image_id(bib);
                art_data::object_shp_candidates(
                    Some(&catalog.art),
                    &image,
                    install.theater.extension,
                    &install.theater_name,
                )
                .into_iter()
                .find(|name| install.manager.contains(name))
            }),
        animation_frames: Some(animation_frames),
        activity_pictures: Some(pictures),
        body_picture: picture_declaration(catalog, "Structures", id).map(|_| id),
        bib_picture: picture_declaration(catalog, "Structures", id)
            .and_then(|_| art.and_then(|art| art.bib_shape.as_deref())),
        picture_cache: None,
        frames: HashMap::new(),
        animation_images: HashMap::new(),
        shadows: HashMap::new(),
        cancelled,
    };
    let (body, shadow) = sampler.sample(
        body_frame,
        damaged,
        true,
        catalog
            .building_appearance(id)
            .is_some_and(|appearance| appearance.can_be_occupied()),
        house_blackout,
        Some(&mut budget),
    )?;
    ensure!(!cancelled(), "building activity sampling cancelled");
    // A completed attachment-only building legitimately has no visible art.
    // Transport a transparent pixel rather than an error or a stale static body.
    // Keep the general map-cache empty sentinel (0x0) out of the worker protocol.
    let body = body.unwrap_or_else(|| {
        let mut empty = empty_body();
        let image = Arc::make_mut(&mut empty);
        image.info.name = format!("{id}:empty-activity");
        image.info.width = 1;
        image.info.height = 1;
        image.info.count = 1;
        image.indices = vec![0];
        image.rgba = vec![0; 4];
        empty
    });
    Ok(crate::map_sprites::HouseBlackoutSprite { body, shadow })
}
