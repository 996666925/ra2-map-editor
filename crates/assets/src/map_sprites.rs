//! Map-sized idle appearances, prepared on the resource worker, never in the UI.
use ra2_map_i18n::deferred;
pub(crate) mod building;
mod model_material;
#[cfg(test)]
mod model_uv_tests;

use crate::{
    assets::{AssetInfo, DecodedImage, Install},
    catalog::Catalog,
    sprites::{SpritePalette, building_palette, decode_shp_frame},
};
use anyhow::{Context, Result, ensure};
use glam::{Mat3, Mat4, Vec3, Vec4};
use ra2_map_voxel::{
    vxl_normals,
    vxl_raster::{self, VxlRenderParams, VxlSprite},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use vera20k_core::{
    assets::{hva_file::HvaFile, pal_file::Palette, vpl_file::VplFile, vxl_file::VxlFile},
    rules::{animation_sequence::ShpVehicleTurret, art_data, ruleset::RuleSet},
};

type BuildingSpriteState = ((i32, bool), Option<Box<ObjectSprite>>);
pub(crate) type ObjectSprites = HashMap<(String, String), ObjectSprite>;

/// Alternate body and ground shadow for the same completed pose and authored HP.
#[derive(Clone)]
pub struct HouseBlackoutSprite {
    pub body: Arc<DecodedImage>,
    pub shadow: Option<Arc<DecodedImage>>,
}

#[derive(Clone)]
pub struct ObjectSprite {
    /// One image per heading for Ares SHP vehicles, or per 32-step facing for VXL and stock SHP.
    /// Identical SHP frames share their image data.
    pub facings: Vec<Arc<DecodedImage>>,
    /// Draw anchor relative to the authored north-west cell's diamond centre.
    pub anchor: [f32; 2],
    /// Ground mask in the same canvas/anchor coordinates as the building body.
    /// Kept separate so shadows never participate in object picking.
    pub shadow: Option<Arc<DecodedImage>>,
    /// Retain the SHP turret separately for scene sorting and pixel depth.
    /// `facings` stays composited for thumbnails, bounds and placement ghosts.
    pub shp_turret: Option<ShpTurretSprite>,
    pub voxel_turret: Option<VoxelTurretSprite>,
    building_states: Vec<BuildingSpriteState>,
    pub house_blackout: Option<Box<HouseBlackoutSprite>>,
    /// An empty body can still have a separately drawn turret or ground mask.
    pub draw_body: bool,
}
#[derive(Clone)]
pub struct VoxelTurretSprite {
    pub body: Arc<DecodedImage>,
    pub facings: Vec<Arc<DecodedImage>>,
    pub z_adjust: i32,
    /// Turret and barrel keep their own native crop/Z-gradient seeds.
    pub parts: Vec<Vec<Arc<DecodedImage>>>,
}
struct GunFrames {
    facings: Vec<Arc<DecodedImage>>,
    parts: Vec<Vec<Arc<DecodedImage>>>,
}
#[derive(Clone)]
pub struct ShpTurretSprite {
    pub body: Arc<DecodedImage>,
    pub facings: Vec<Arc<DecodedImage>>,
    /// Floor phase of the native pixel projection, baked into preview frames.
    pub pixel_offset: [i32; 2],
    /// Native conversion of the RULES offsets for positioning and GetYSort.
    pub world_offset: [i32; 2],
    /// Native GetYSort adjustment, in leptons rather than screen pixels.
    pub y_sort: i32,
    pub z_adjust: i32,
    pub y_draw_offset: i32,
    pub flat: bool,
    pub remap: bool,
    pub normal_light: bool,
    pub blend: Vec<u8>,
    pub shadows: Vec<Option<Arc<DecodedImage>>>,
    /// Four native truncation phases, decoded once on the resource worker.
    pub previews: Vec<Vec<Arc<DecodedImage>>>,
}
impl ShpTurretSprite {
    pub fn image(&self, facing: u8) -> &Arc<DecodedImage> {
        &self.facings[usize::from(vxl_raster::voxel_facing_step(facing)) % self.facings.len()]
    }
}
impl ObjectSprite {
    pub fn for_building_state(
        &self,
        state: crate::building_appearance::BuildingAppearanceSelection,
    ) -> Option<&Self> {
        let key = (state.body_frame, state.damaged);
        self.building_states
            .iter()
            .find(|(candidate, _)| *candidate == key)
            .map_or(Some(self), |(_, sprite)| sprite.as_deref())
    }

    pub fn image(&self, facing: u8) -> &Arc<DecodedImage> {
        if self.facings.len() == 256 {
            return &self.facings[usize::from(facing)];
        }
        &self.facings[usize::from(vxl_raster::voxel_facing_step(facing)) % self.facings.len()]
    }
    pub fn image_at(&self, facing: u8, at: [u16; 2]) -> &Arc<DecodedImage> {
        let Some(turret) = self
            .shp_turret
            .as_ref()
            .filter(|turret| turret.previews.len() == 4)
        else {
            return self.image(facing);
        };
        let world_x = i32::from(at[0]) * 256;
        let world_y = i32::from(at[1]) * 256;
        let (x, y) = vera20k_core::util::lepton::project_absolute_lepton_xy(
            world_x + turret.world_offset[0],
            world_y + turret.world_offset[1],
        );
        let offset = [
            x - (i32::from(at[0]) - i32::from(at[1])) * 30,
            y - (i32::from(at[0]) + i32::from(at[1])) * 15,
        ];
        let phase = usize::from(offset[0] > turret.pixel_offset[0])
            + 2 * usize::from(offset[1] > turret.pixel_offset[1]);
        &turret.previews[phase][usize::from(vxl_raster::voxel_facing_step(facing))]
    }
}

#[derive(Clone)]
pub(crate) struct PreparationBudget {
    building: building::Budget,
    blackout: building::Budget,
}

impl Default for PreparationBudget {
    fn default() -> Self {
        Self {
            building: building::Budget::new(),
            blackout: building::Budget::blackout(),
        }
    }
}

pub(crate) fn load(
    install: &Install,
    catalog: &Catalog,
    library: &SpritePalette,
    selected: Option<&HashSet<(String, String)>>,
    previous: Option<&SpritePalette>,
    cancelled: &dyn Fn() -> bool,
) -> Result<(ObjectSprites, PreparationBudget, bool)> {
    let mut result = HashMap::new();
    let mut budget = previous.map(|p| p.budget.clone()).unwrap_or_default();
    let building_rules = catalog.object_types.get("Structures").and_then(|ids| {
        ids.iter()
            .filter(|id| {
                selected
                    .is_none_or(|selected| selected.contains(&("Structures".into(), (*id).clone())))
                    && previous.is_none_or(|p| {
                        !p.objects
                            .contains_key(&("Structures".into(), (*id).clone()))
                    })
            })
            .any(|id| {
                let section = catalog.rules.section_or_empty(id);
                section.read_bool("Turret", false)
                    || section.read_bool("TurretAnimIsVoxel", false)
                    || section.read_bool("BarrelAnimIsVoxel", false)
            })
            .then(|| RuleSet::from_ini(&catalog.rules).ok())
            .flatten()
            .map(|mut rules| {
                // Bind the retained physical model slots once for all buildings,
                // including VoxelBarrelFile and the engine's loading fallbacks.
                rules.bind_effect_assets(
                    &install.manager,
                    install.theater.extension,
                    &install.theater_name,
                );
                rules
            })
    });
    for (section, types) in &catalog.object_types {
        if section == "Animations" {
            continue;
        }
        for id in types {
            if selected.is_some_and(|selected| !selected.contains(&(section.clone(), id.clone()))) {
                continue;
            }
            if previous.is_some_and(|p| p.objects.contains_key(&(section.clone(), id.clone()))) {
                continue;
            }
            ensure!(!cancelled(), "operation cancelled");
            let Some(preview) = library.get(section, id) else {
                continue;
            };
            let rules_image = catalog
                .rules
                .section_or_empty(id)
                .read_name("Image", 256)
                .unwrap_or(id);
            let image_id = if section == "Infantry" {
                catalog
                    .infantry_image(id)
                    .map(str::to_owned)
                    .unwrap_or_else(|| catalog.art.resolve_effective_image_id(id, rules_image))
            } else {
                catalog.art.resolve_effective_image_id(id, rules_image)
            };
            let metadata_image = catalog
                .alternate_theater_shp(section, id)
                .map_or(image_id.as_str(), |appearance| &appearance.image);
            let art = catalog.art.get(metadata_image);
            let picture = crate::sprites::picture_declaration(catalog, section, id);
            let model = preview
                .voxel
                .then(|| catalog.art.resolve_declared_model(id, &image_id))
                .flatten();
            let mut facings = if model.is_some() {
                match model_frames(install, catalog, id, &image_id) {
                    Ok(frames) => frames,
                    Err(_) => continue,
                }
            } else if preview.voxel {
                match voxel_frames(
                    install,
                    catalog.voxel_light,
                    &image_id,
                    catalog
                        .rules
                        .section_or_empty(id)
                        .read_bool("Turret", false),
                    true,
                    catalog.turret_offset(id),
                    catalog
                        .art
                        .exact_entry(id)
                        .is_some_and(|art| art.use_buffer),
                ) {
                    Ok(frames) => frames,
                    Err(_) => continue,
                }
            } else if picture.is_some() {
                if section == "Structures" {
                    {
                        let Some(image) = &preview.image else {
                            // A mod may declare Picture= for a state whose file is
                            // intentionally absent. Do not let one incomplete external
                            // art entry panic the whole resource worker.
                            continue;
                        };
                        vec![image.clone()]
                    }
                } else if let Some(base) = &preview.image {
                    let native_frames = (section == "Units")
                        .then(|| {
                            catalog
                                .shp_vehicle_body_frames
                                .get(&id.to_ascii_uppercase())
                        })
                        .flatten();
                    let facing_count = if native_frames.is_some() { 256 } else { 32 };
                    let frame_numbers = (0..facing_count).map(|step| {
                        let facing = (step * (256 / facing_count)) as u8;
                        if section == "Infantry" {
                            catalog
                                .infantry_frame(id, facing)
                                .unwrap_or(base.info.index)
                        } else if let Some(frames) = native_frames {
                            frames[step].map_or(base.info.index, usize::from)
                        } else if matches!(section.as_str(), "Units" | "Aircraft") {
                            art.map_or(base.info.index, |a| {
                                let stand = a
                                    .standing_frames
                                    .unwrap_or(u16::from(a.firing_frames.unwrap_or(0) > 0));
                                let walk = a.walk_frames.unwrap_or(12);
                                let slot = if a.shp_facings == 8 {
                                    (((u16::from(facing) + 16) / 32 + 1) & 7) as usize
                                } else {
                                    0
                                };
                                if stand > 0 {
                                    usize::from(walk) * usize::from(a.shp_facings)
                                        + slot * usize::from(stand)
                                } else {
                                    slot * usize::from(walk)
                                }
                            })
                        } else {
                            base.info.index
                        }
                    });
                    let frame_numbers: Vec<_> = frame_numbers.collect();
                    let picture = frame_numbers
                        .iter()
                        .any(|&frame| frame != base.info.index)
                        .then(|| {
                            crate::sprites::PictureDecoder::read(install, catalog, section, id).ok()
                        })
                        .flatten();
                    let mut frames = HashMap::from([(base.info.index, base.clone())]);
                    frame_numbers
                        .into_iter()
                        .map(|frame| {
                            frames
                                .entry(frame)
                                .or_insert_with(|| {
                                    picture
                                        .as_ref()
                                        .and_then(|picture| picture.frame(frame).ok())
                                        .map(Arc::new)
                                        .unwrap_or_else(|| base.clone())
                                })
                                .clone()
                        })
                        .collect()
                } else {
                    continue;
                }
            } else if section == "Structures"
                && let Some(base) = &preview.image
            {
                vec![base.clone()]
            } else if let Some(base) = &preview.image {
                let palette = object_palette(install, catalog, metadata_image, section, id);
                let native_frames = (section == "Units")
                    .then(|| {
                        catalog
                            .shp_vehicle_body_frames
                            .get(&id.to_ascii_uppercase())
                    })
                    .flatten();
                let facing_count = if native_frames.is_some() { 256 } else { 32 };
                let frame_numbers = (0..facing_count).map(|step| {
                    let facing = (step * (256 / facing_count)) as u8;
                    if section == "Infantry" {
                        catalog
                            .infantry_frame(id, facing)
                            .unwrap_or(base.info.index)
                    } else if let Some(frames) = native_frames {
                        frames[step].map_or(base.info.index, usize::from)
                    } else if matches!(section.as_str(), "Units" | "Aircraft") {
                        art.map_or(base.info.index, |a| {
                            let stand = a
                                .standing_frames
                                .unwrap_or(u16::from(a.firing_frames.unwrap_or(0) > 0));
                            let walk = a.walk_frames.unwrap_or(12);
                            let slot = if a.shp_facings == 8 {
                                (((u16::from(facing) + 16) / 32 + 1) & 7) as usize
                            } else {
                                0
                            };
                            if stand > 0 {
                                usize::from(walk) * usize::from(a.shp_facings)
                                    + slot * usize::from(stand)
                            } else {
                                slot * usize::from(walk)
                            }
                        })
                    } else {
                        base.info.index
                    }
                });
                load_shp_facings(install, base, &palette, frame_numbers)
            } else if preview.empty_building_body {
                // Stock NAMISL can have a blank body and visible attached art.
                Vec::new()
            } else {
                continue;
            };
            if section == "Units"
                && !preview.voxel
                && let Some(turret) = catalog.shp_vehicle_turrets.get(&id.to_ascii_uppercase())
            {
                let palette = object_palette(install, catalog, metadata_image, section, id);
                composite_shp_turret(install, &palette, &mut facings, turret);
            }
            let mut anchor = [0., 0.];
            if section == "Smudge" {
                anchor[1] = -15.;
            }
            if section == "Terrain"
                && catalog
                    .rules
                    .section_or_empty(id)
                    .read_bool("SpawnsTiberium", false)
            {
                anchor[1] = -16.;
            }
            if section == "Structures" {
                let building = building::prepare(
                    install,
                    catalog,
                    id,
                    &image_id,
                    catalog
                        .art
                        .resolve_metadata_entry(id, catalog.building_art_image(id)),
                    preview,
                    facings,
                    building_rules.as_ref(),
                    picture.is_none() && model.is_none(),
                    &mut budget.building,
                    &mut budget.blackout,
                    cancelled,
                )?;
                if let Some(building) = building {
                    result.insert((section.clone(), id.clone()), building);
                }
                continue;
            }
            if let Some(art) = art {
                anchor[0] += art.x_draw_offset as f32;
                anchor[1] += art.y_draw_offset as f32;
            }
            result.insert(
                (section.clone(), id.clone()),
                ObjectSprite {
                    facings,
                    anchor,
                    shadow: None,
                    shp_turret: None,
                    voxel_turret: None,
                    building_states: Vec::new(),
                    house_blackout: None,
                    draw_body: true,
                },
            );
        }
    }
    let limited = budget.building.exhausted();
    Ok((result, budget, limited))
}

fn load_shp_facings(
    install: &Install,
    base: &Arc<DecodedImage>,
    palette: &Palette,
    frame_numbers: impl Iterator<Item = usize>,
) -> Vec<Arc<DecodedImage>> {
    let mut frames = HashMap::new();
    frame_numbers
        .map(|frame| {
            frames
                .entry(frame)
                .or_insert_with(|| {
                    decode_shp_frame(install, &base.info.name, palette, frame)
                        .ok()
                        .filter(|image| {
                            image
                                .rgba
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .any(|pixel| pixel[3] != 0)
                        })
                        .map(Arc::new)
                        .unwrap_or_else(|| base.clone())
                })
                .clone()
        })
        .collect()
}

fn composite_shp_turret(
    install: &Install,
    palette: &Palette,
    facings: &mut [Arc<DecodedImage>],
    turret: &ShpVehicleTurret,
) {
    // UnitClass SHP draw 0x0073CCB2..0x0073CD08 uses the engine's ring
    // start and facing count. Both layers share the body draw point.
    let per_heading = facings.len() == 256;
    let mut composites = HashMap::new();
    for (step, body) in facings.iter_mut().enumerate() {
        let turret_step = if per_heading {
            vxl_raster::voxel_facing_step(step as u8)
        } else {
            step as u8
        };
        let frame = turret
            .start_frame
            .saturating_add((u16::from(turret_step) + 4) % turret.facings.max(1));
        let combined = composites
            .entry((body.info.index, frame))
            .or_insert_with(|| {
                decode_shp_frame(install, &body.info.name, palette, usize::from(frame))
                    .ok()
                    .and_then(|gun| composite(&[(body.clone(), [0, 0]), (Arc::new(gun), [0, 0])]))
                    .map_or_else(|| body.clone(), Arc::new)
            });
        *body = combined.clone();
    }
}

pub(crate) fn load_water(
    install: &Install,
    catalog: &Catalog,
    library: &SpritePalette,
    selected: Option<&HashSet<(String, String)>>,
    previous: Option<&SpritePalette>,
    cancelled: &dyn Fn() -> bool,
) -> Result<HashMap<String, ObjectSprite>> {
    let result = catalog
        .water_images
        .iter()
        .filter_map(|(id, appearance)| {
            if cancelled() {
                return None;
            }
            // UnitClass dispatches SHP/VXL before Ares' water hook. A WaterImage
            // is a registered UnitType, resolved by scenario_registries above.
            let original_id = catalog
                .object_types
                .get("Units")?
                .iter()
                .find(|name| name.eq_ignore_ascii_case(id))?;
            if selected.is_some_and(|selected| {
                !selected.contains(&(String::from("Units"), original_id.clone()))
            }) {
                return None;
            }
            if previous.is_some_and(|p| p.water_objects.contains_key(id)) {
                return None;
            }
            let original = library.get("Units", original_id)?;
            if !original.voxel {
                let appearance = appearance.shp.as_ref()?;
                let water_id = catalog
                    .object_types
                    .get("Units")?
                    .iter()
                    .find(|name| name.eq_ignore_ascii_case(&appearance.id))?;
                let water = library.get("Units", water_id)?;
                if water.voxel {
                    return None;
                }
                let base = water.image.as_ref()?;
                let rules_image = catalog
                    .rules
                    .section_or_empty(water_id)
                    .read_name("Image", 256)
                    .unwrap_or(water_id);
                let metadata_image = catalog
                    .alternate_theater_shp("Units", water_id)
                    .map_or_else(
                        || {
                            catalog
                                .art
                                .resolve_effective_image_id(water_id, rules_image)
                        },
                        |appearance| appearance.image.clone(),
                    );
                let palette = object_palette(install, catalog, &metadata_image, "Units", water_id);
                let mut facings = load_shp_facings(
                    install,
                    base,
                    &palette,
                    appearance
                        .body_frames
                        .iter()
                        .map(|frame| frame.map_or(base.info.index, usize::from)),
                );
                if let Some(turret) = catalog.shp_vehicle_turrets.get(id) {
                    composite_shp_turret(install, &palette, &mut facings, turret);
                }
                return Some((
                    id.clone(),
                    ObjectSprite {
                        facings,
                        anchor: library
                            .objects
                            .get(&("Units".to_owned(), water_id.clone()))
                            .map_or([0.; 2], |sprite| sprite.anchor),
                        shadow: None,
                        shp_turret: None,
                        voxel_turret: None,
                        building_states: Vec::new(),
                        house_blackout: None,
                        draw_body: true,
                    },
                ));
            }
            // Techno706F02 reads UseBuffer from the actual type; the water model
            // supplies geometry and its ordinary base gun pair (Ares73B4A0).
            let facings = voxel_frames(
                install,
                catalog.voxel_light,
                &appearance.image,
                appearance.turret,
                true,
                appearance.turret_offset,
                appearance.use_buffer,
            )
            .ok()?;
            Some((
                id.clone(),
                ObjectSprite {
                    facings,
                    anchor: [0.; 2],
                    shadow: None,
                    shp_turret: None,
                    voxel_turret: None,
                    building_states: Vec::new(),
                    house_blackout: None,
                    draw_body: true,
                },
            ))
        })
        .collect();
    ensure!(!cancelled(), "operation cancelled");
    Ok(result)
}

/// A building slot can use a different drawer from its parent even for
/// the same SHP frame. Only the scheme drawer inherits the building remap.
fn building_anim_palette(
    install: &Install,
    runtime: Option<&art_data::AnimTypeRuntimeConfig>,
    phobos: bool,
    parent: &Palette,
) -> (Palette, bool) {
    let tiled = runtime.is_some_and(|r| r.tiled);
    if !tiled && ra2_map_voxel::building_anim_cell_drawer(runtime, phobos) {
        return (install.theater.iso_palette.clone(), false);
    }
    // An omitted or false Phobos TheaterPalette keeps the building's scheme.
    if !tiled && ra2_map_voxel::building_anim_scheme_drawer(runtime) {
        return (parent.clone(), true);
    }
    let custom = runtime.and_then(|r| {
        if tiled {
            phobos.then(|| r.phobos_custom_palette()).flatten()
        } else if !r.is_veins {
            r.custom_palette()
        } else {
            None
        }
    });
    let load = |name: &str| Palette::from_bytes(install.manager.get_ref(name)?).ok();
    let palette = custom
        .and_then(|name| load(&name.replacen("~~~", install.theater.extension, 1)))
        .or_else(|| {
            if !tiled && runtime.is_some_and(|r| r.alt_palette) {
                Some(install.theater.unit_palette.clone())
            } else {
                load("anim.pal")
            }
        })
        .unwrap_or_else(|| parent.clone());
    (palette, false)
}

fn disable_house_remap(image: &mut DecodedImage) {
    for index in &mut image.indices {
        if (16..32).contains(index) {
            *index = 0;
        }
    }
}

/// Slot 9 is read from RULES, separately from ART's idle/active animations.
/// Hold the first idle frame for each facing in the simulation's direction table.
fn building_shp_turret(
    install: &Install,
    catalog: &Catalog,
    rules: &RuleSet,
    id: &str,
    palette: &Palette,
    body: Arc<DecodedImage>,
) -> Option<ShpTurretSprite> {
    let object = rules.object(id)?;
    if !object.has_turret {
        return None;
    }
    let config = art_data::shp_turret_anim_config(object)?;
    if !rules.anim_type_names.contains(&config.anim_type) {
        return None;
    }
    let image = catalog.art.resolve_anim_image_id(&config.anim_type);
    let candidates = art_data::effect_shp_candidates(
        art_data::EffectImageKind::Animation,
        Some(&catalog.art),
        &config.anim_type,
        &image,
        install.theater.extension,
        &install.theater_name,
    );
    let name = candidates
        .iter()
        .find(|name| install.manager.contains(name))?;
    let offsets = catalog.art.draw_offsets(&config.anim_type);
    let runtime = catalog.art.anim_runtime_config(&config.anim_type)?;
    let (selected_palette, remap) =
        building_anim_palette(install, Some(runtime), catalog.phobos, palette);
    let (dx, dy) = vera20k_core::util::pixel_conversion::PixelConversionBounds::default()
        .offset_to_leptons(config.x, config.y);
    // Positive authored map coordinates use the native integer projection of
    // the retained offset, so ghosts and committed draws share its rounding.
    let project = |n: i32| n.div_euclid(256);
    let pixel_offset = [project((dx - dy) * 30), project((dx + dy) * 15)];
    let mut shadows = Vec::new();
    let mut blend = Vec::new();
    let facings = vera20k_core::util::direction_tables::DRAGON_FRAME_TABLE
        .iter()
        .map(|&frame| {
            // First powered idle frame of this facing's Phobos block.
            let frame = if catalog.phobos {
                let mut art = vera20k_core::sim::building_art::BuildingArt::default();
                art.draw_turret_anim(frame, false, object);
                art.turret_anim_draw_frame()?
            } else {
                frame
            };
            let physical = usize::try_from(frame.checked_add(runtime.start)?).ok()?;
            let mut image = decode_shp_frame(install, name, &selected_palette, physical).ok()?;
            if !remap {
                disable_house_remap(&mut image);
            }
            let shadow = (runtime.shadow && !runtime.flat)
                .then(|| embedded_shadow(install, &image, &selected_palette))
                .flatten()
                .map(|mut shadow| {
                    shadow.info.offset[0] += pixel_offset[0] + offsets.0;
                    shadow.info.offset[1] += pixel_offset[1];
                    Arc::new(shadow)
                });
            shadows.push(shadow);
            let flags = vera20k_core::sim::anim_class::anim_translucency_selection(
                vera20k_core::sim::anim_class::AnimTranslucencyInput {
                    base_flags: 0x1600,
                    forced_translucent: false,
                    double_thick: runtime.double_thick,
                    translucency_detail_level: runtime.translucency_detail_level,
                    game_detail_level: 2,
                    translucent_ramp: runtime.translucent,
                    current_frame: frame,
                    end_frame: runtime.loaded_end(image.info.count as i32),
                    explicit_translucency: runtime.translucency,
                    phobos_translucency: catalog.phobos.then(|| {
                        i32::from(art_data::phobos_anim_translucency_level(
                            runtime, frame, false,
                        ))
                    }),
                    instance_ramp: 0,
                },
            );
            blend.push((flags.flags & 6) as u8);
            image.info.offset[0] += pixel_offset[0] + offsets.0;
            image.info.offset[1] += pixel_offset[1] + offsets.1;
            Some(Arc::new(image))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(ShpTurretSprite {
        body,
        facings,
        pixel_offset,
        world_offset: [dx, dy],
        y_sort: config.y_sort,
        z_adjust: config.z_adjust,
        y_draw_offset: offsets.1,
        flat: runtime.flat,
        remap,
        normal_light: runtime.use_normal_light,
        blend,
        shadows,
        previews: Vec::new(),
    })
}

/// BuildingType45FA90 selects separate B8/C0 models; Building43DA80 draws
/// them at TurretAnimX/Y relative to the same anchor as the SHP body.
fn building_gun_frames(
    install: &Install,
    catalog: &Catalog,
    rules: &RuleSet,
    id: &str,
    image: &str,
) -> Option<GunFrames> {
    let model = rules.loaded_voxel_model(id)?;
    let object = rules.object(id)?;
    let vpl = install
        .manager
        .get_ref("voxels.vpl")
        .and_then(|b| VplFile::from_bytes(b).ok());
    let mut renderer = ra2_map_voxel::Renderer::new(vpl.as_ref());
    let params: Vec<_> = (0..32)
        .map(|step| VxlRenderParams {
            facing: step * 8,
            light: catalog.voxel_light,
            use_buffer: catalog.art.use_buffer(image),
            ..Default::default()
        })
        .collect();
    let turret_offset = catalog.turret_offset(image);
    let mut layers = vec![Vec::new(); 32];
    let has_turret = model.auxiliary().is_some();
    let mut info = None;
    let mut parts = Vec::new();
    for (part, model_part) in [model.auxiliary(), model.barrel()].into_iter().enumerate() {
        let Some(model_part) = model_part else {
            continue;
        };
        let (name, _) = model_part.identity();
        let filename = format!("{name}.vxl");
        let Some(source) = install.manager.resolve_ref(&filename) else {
            continue;
        };
        info.get_or_insert_with(|| AssetInfo {
            name: filename,
            source: source.source_archive.into(),
            palette: "unit/VPL".into(),
            palette_source: String::new(),
            index: 0,
            count: 32,
            offset: [0, 0],
            width: 0,
            height: 0,
        });
        let mut frames = Vec::new();
        for ((mut sprite, params), layers) in renderer
            .render_batch(model_part.vxl(), model_part.hva(), &params, true)
            .into_iter()
            .zip(&params)
            .zip(&mut layers)
        {
            let offsets = if has_turret {
                vxl_raster::building_gun_screen_offsets(turret_offset, params.facing, 0, [0.; 2])
                    [part]
            } else {
                [0.; 2]
            };
            sprite.offset_x += object.turret_anim_x as f32 + offsets[0].round();
            sprite.offset_y += object.turret_anim_y as f32 + offsets[1].round();
            let rgba = sprite
                .palette_indices
                .iter()
                .flat_map(|&i| {
                    let color = install.theater.unit_palette.color(i);
                    [color.r, color.g, color.b, if i == 0 { 0 } else { 255 }]
                })
                .collect();
            frames.push(Arc::new(DecodedImage {
                model_remap_gain: None,
                info: AssetInfo {
                    index: frames.len(),
                    offset: [sprite.offset_x as i32, sprite.offset_y as i32],
                    width: sprite.width,
                    height: sprite.height,
                    ..info.as_ref().unwrap().clone()
                },
                indices: sprite.palette_indices.clone(),
                rgba,
            }));
            layers.push(sprite);
        }
        parts.push(frames);
    }
    let info = info?;
    Some(GunFrames {
        facings: layers
            .into_iter()
            .enumerate()
            .map(|(step, layers)| {
                let sprite = merge_voxels(&layers);
                let rgba = sprite
                    .palette_indices
                    .iter()
                    .flat_map(|&i| {
                        let color = install.theater.unit_palette.color(i);
                        [color.r, color.g, color.b, if i == 0 { 0 } else { 255 }]
                    })
                    .collect();
                Arc::new(DecodedImage {
                    model_remap_gain: None,
                    info: AssetInfo {
                        index: step,
                        offset: [sprite.offset_x as i32, sprite.offset_y as i32],
                        width: sprite.width,
                        height: sprite.height,
                        ..info.clone()
                    },
                    indices: sprite.palette_indices,
                    rgba,
                })
            })
            .collect(),
        parts,
    })
}

/// Native SHP shadow companion: body frame n + physical frame count / 2.
/// Source index zero is transparent; every other index is a shadow mask,
/// regardless of its palette colour. egui blends in gamma space, so black
/// at half opacity approximates the original destination-halving blitter.
fn embedded_shadow(
    install: &Install,
    body: &DecodedImage,
    palette: &Palette,
) -> Option<DecodedImage> {
    let half = body.info.count / 2;
    if body.info.index >= half {
        return None;
    }
    let mut shadow =
        decode_shp_frame(install, &body.info.name, palette, body.info.index + half).ok()?;
    let mut visible = false;
    for pixel in shadow.rgba.as_chunks_mut::<4>().0 {
        let alpha = if pixel[3] == 0 {
            0
        } else {
            visible = true;
            128
        };
        pixel.copy_from_slice(&[0, 0, 0, alpha]);
    }
    visible.then_some(shadow)
}

fn object_palette(
    install: &Install,
    catalog: &Catalog,
    image: &str,
    section: &str,
    id: &str,
) -> Palette {
    crate::sprites::object_custom_palette(install, catalog, section, image).unwrap_or_else(|| {
        if section == "Terrain" {
            if catalog
                .rules
                .section_or_empty(id)
                .read_bool("SpawnsTiberium", false)
            {
                install.theater.unit_palette.clone()
            } else {
                install.theater.iso_palette.clone()
            }
        } else if section == "Smudge" || catalog.art.get(image).is_some_and(|a| a.terrain_palette) {
            install.theater.iso_palette.clone()
        } else {
            install.theater.unit_palette.clone()
        }
    })
}

/// Render a declared glTF body into the same small static image contract used
/// by VXL previews.  The game renders model art on the GPU, but the editor's
/// worker has no match renderer; this deliberately uses the engine's model
/// coordinate convention (glTF +Z forward, +Y up, +X left), its model-size
/// conversion and the battlefield's orthographic voxel camera.  It is a
/// real triangle/depth/texture pass, not an API-only "model supported"
/// marker, and is sufficient for placement, picking and map screenshots.
pub(crate) fn model_frames(
    install: &Install,
    catalog: &Catalog,
    id: &str,
    image: &str,
) -> Result<Vec<Arc<DecodedImage>>> {
    let (_, declaration) = catalog
        .art
        .resolve_declared_model(id, image)
        .with_context(|| deferred!(assets.id_no_usable_model_declaration, id = id))?;
    let source = install
        .manager
        .resolve_ref(&declaration.file)
        .with_context(|| deferred!(assets.model_not_found_name, name = declaration.file))?;
    let model = vera20k_core::assets::model_file::Model::from_glb(source.bytes)
        .with_context(|| deferred!(assets.failed_parse_model_name, name = declaration.file))?;
    let body = model
        .part(vera20k_core::assets::model_file::ModelPart::Body)
        .with_context(|| deferred!(assets.model_name_lacks_body_node, name = declaration.file))?;
    let length = model
        .body_bounds()
        .map(|bounds| bounds.max[2] - bounds.min[2])
        .unwrap_or(0.0);
    ensure!(
        length > 0.0,
        deferred!(
            assets.body_model_name_no_valid_length,
            name = declaration.file
        )
    );
    let units = f64::from_bits(vera20k_core::util::lepton::MODEL_UNITS_PER_LEPTON_BITS) as f32;
    let scale = declaration.size as f32 * units / length;
    let nodes = model_body_nodes(&model, body);
    ensure!(
        !nodes.is_empty(),
        deferred!(assets.body_model_name_no_mesh, name = declaration.file)
    );
    let materials = model_material::Materials::new(install, &model, &declaration.file);
    let vpl = install
        .manager
        .get_ref("VOXELS.VPL")
        .and_then(|bytes| VplFile::from_bytes(bytes).ok());
    let palette = install
        .manager
        .get_ref("unittem.pal")
        .and_then(|bytes| Palette::from_bytes(bytes).ok());
    let pages = crate::preview::model3d_game_light::page_brightness(vpl.as_ref(), palette.as_ref());
    let mut remaining_pixels = 16 * 1024 * 1024;
    let mut remaining_samples = 128 * 1024 * 1024;
    (0..32)
        .map(|step| {
            render_model_frame(
                &model,
                &nodes,
                scale,
                step,
                (&declaration.file, source.source_archive),
                (&materials, &pages),
                (&mut remaining_pixels, &mut remaining_samples),
            )
            .map(Arc::new)
        })
        .collect()
}

fn model_body_nodes(model: &vera20k_core::assets::model_file::Model, body: usize) -> Vec<usize> {
    fn walk(
        model: &vera20k_core::assets::model_file::Model,
        node: usize,
        root: bool,
        out: &mut Vec<usize>,
    ) {
        let Some(current) = model.nodes.get(node) else {
            return;
        };
        if !root
            && current
                .name
                .as_deref()
                .and_then(vera20k_core::assets::model_file::ModelPart::from_name)
                .is_some()
        {
            return;
        }
        out.push(node);
        for &child in &current.children {
            walk(model, child, false, out);
        }
    }
    let mut nodes = Vec::new();
    walk(model, body, true, &mut nodes);
    nodes
}

/// Native static Body projection rows for a 32-step model facing.
/// Camera Y points up, so screen row Y is negated. Greater Z is nearer.
pub fn model_facing_rows(facing: u8) -> [[f32; 3]; 3] {
    let basis = model_facing_basis(facing);
    std::array::from_fn(|row| {
        std::array::from_fn(|col| {
            let value = basis.col(col)[row];
            if row == 1 { -value } else { value }
        })
    })
}

fn model_facing_basis(facing: u8) -> Mat4 {
    vxl_raster::body_draw_matrix(&VxlRenderParams {
        facing,
        ..Default::default()
    })
}

#[derive(Clone, Copy)]
struct ModelVertex {
    screen: [f32; 2],
    camera: Vec3,
    normal: Vec3,
    uv: [f32; 2],
    color: [f32; 4],
}

#[derive(Clone, Copy)]
struct ModelTriangle {
    vertices: [ModelVertex; 3],
    material: Option<usize>,
}

fn render_model_frame(
    model: &vera20k_core::assets::model_file::Model,
    nodes: &[usize],
    scale: f32,
    step: usize,
    (name, source_archive): (&str, &str),
    (materials, pages): (&model_material::Materials<'_>, &[f32; 32]),
    (remaining_pixels, remaining_samples): (&mut usize, &mut usize),
) -> Result<DecodedImage> {
    let basis = model_facing_basis(step as u8 * 8);
    let axis_scale = Mat4::from_cols(Vec4::Y * scale, Vec4::Z * scale, Vec4::X * scale, Vec4::W);
    let light = vxl_normals::world_light();
    let viewer = basis.transform_vector3(Vec3::Z).normalize();
    let half_vector = (light + viewer).normalize();
    let mut triangles = Vec::new();
    for &node_index in nodes {
        let Some(node) = model.nodes.get(node_index) else {
            continue;
        };
        let Some(mesh_index) = node.mesh else {
            continue;
        };
        let Some(mesh) = model.meshes.get(mesh_index) else {
            continue;
        };
        let world = Mat4::from_cols_array(&model.world_matrix_at(node_index, None));
        let to_camera = basis * axis_scale * world;
        let linear = Mat3::from_mat4(to_camera);
        let normal_matrix = if linear.determinant().abs() > f32::EPSILON {
            linear.inverse().transpose()
        } else {
            Mat3::IDENTITY
        };
        for primitive in &mesh.primitives {
            let normals = model_material::normals(primitive);
            for indices in primitive.indices.as_chunks::<3>().0 {
                let vertices = indices.map(|index| {
                    let index = index as usize;
                    let camera =
                        to_camera.transform_point3(Vec3::from_array(primitive.positions[index]));
                    ModelVertex {
                        screen: [camera.x, -camera.y],
                        camera,
                        normal: normal_matrix * Vec3::from_array(normals[index]),
                        uv: primitive
                            .uvs
                            .as_ref()
                            .map_or([0.; 2], |values| values[index]),
                        color: primitive
                            .colors
                            .as_ref()
                            .map_or([1.; 4], |values| values[index]),
                    }
                });
                if vertices.iter().all(|vertex| vertex.camera.is_finite()) {
                    triangles.push(ModelTriangle {
                        vertices,
                        material: primitive.material,
                    });
                }
            }
        }
    }
    ensure!(
        !triangles.is_empty(),
        deferred!(assets.model_name_no_triangles_draw, name = name)
    );
    let min_x = triangles
        .iter()
        .flat_map(|triangle| triangle.vertices.map(|vertex| vertex.screen[0]))
        .fold(f32::INFINITY, f32::min)
        .floor();
    let min_y = triangles
        .iter()
        .flat_map(|triangle| triangle.vertices.map(|vertex| vertex.screen[1]))
        .fold(f32::INFINITY, f32::min)
        .floor();
    let max_x = triangles
        .iter()
        .flat_map(|triangle| triangle.vertices.map(|vertex| vertex.screen[0]))
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil();
    let max_y = triangles
        .iter()
        .flat_map(|triangle| triangle.vertices.map(|vertex| vertex.screen[1]))
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil();
    let width = (max_x - min_x).max(1.0) as u32;
    let height = (max_y - min_y).max(1.0) as u32;
    ensure!(
        width <= 4096 && height <= 4096,
        deferred!(assets.model_name_too_large_preview, name = name)
    );
    let pixels = (width * height) as usize;
    *remaining_pixels = remaining_pixels
        .checked_sub(pixels)
        .context("GLB map facings exceed pixel budget")?;
    let mut rgba = vec![0; pixels * 4];
    let mut indices = vec![0; pixels];
    let mut depth = vec![f32::NEG_INFINITY; pixels];
    let mut model_remap_gain = materials.has_mask().then(|| vec![1.; pixels]);
    for triangle in triangles {
        let [a, b, c] = triangle.vertices;
        let area = cross2(
            [b.screen[0] - a.screen[0], b.screen[1] - a.screen[1]],
            [c.screen[0] - a.screen[0], c.screen[1] - a.screen[1]],
        );
        if area.abs() < f32::EPSILON {
            continue;
        }
        let uv_gradients =
            model_material::uv_gradients([a.screen, b.screen, c.screen], [a.uv, b.uv, c.uv], area);
        let material = materials.get(triangle.material, uv_gradients);
        let dzdx = ((b.camera.z - a.camera.z) * (c.screen[1] - a.screen[1])
            - (c.camera.z - a.camera.z) * (b.screen[1] - a.screen[1]))
            / area;
        let dzdy = ((c.camera.z - a.camera.z) * (b.screen[0] - a.screen[0])
            - (b.camera.z - a.camera.z) * (c.screen[0] - a.screen[0]))
            / area;
        let position_gradients = [Vec3::new(1., 0., dzdx), Vec3::new(0., -1., dzdy)];
        let left = a.screen[0]
            .min(b.screen[0])
            .min(c.screen[0])
            .floor()
            .max(min_x) as i32;
        let right = a.screen[0]
            .max(b.screen[0])
            .max(c.screen[0])
            .ceil()
            .min(max_x) as i32;
        let top = a.screen[1]
            .min(b.screen[1])
            .min(c.screen[1])
            .floor()
            .max(min_y) as i32;
        let bottom = a.screen[1]
            .max(b.screen[1])
            .max(c.screen[1])
            .ceil()
            .min(max_y) as i32;
        *remaining_samples = remaining_samples
            .checked_sub((right - left).max(0) as usize * (bottom - top).max(0) as usize)
            .context("GLB map facings exceed sample budget")?;
        for y in top..bottom {
            for x in left..right {
                let point = [x as f32 + 0.5, y as f32 + 0.5];
                let w0 = cross2(
                    [b.screen[0] - point[0], b.screen[1] - point[1]],
                    [c.screen[0] - point[0], c.screen[1] - point[1]],
                ) / area;
                let w1 = cross2(
                    [c.screen[0] - point[0], c.screen[1] - point[1]],
                    [a.screen[0] - point[0], a.screen[1] - point[1]],
                ) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let local_x = (x as f32 - min_x) as u32;
                let local_y = (y as f32 - min_y) as u32;
                let pixel = (local_y * width + local_x) as usize;
                let z = a.camera.z * w0 + b.camera.z * w1 + c.camera.z * w2;
                if z <= depth[pixel] {
                    continue;
                }
                let uv = combine3(a.uv, b.uv, c.uv, [w0, w1, w2]);
                let vertex_color = combine4(a.color, b.color, c.color, [w0, w1, w2]);
                let Some((color, index, gain)) = material.pixel(uv, vertex_color, |normal_map| {
                    let normal = a.normal * w0 + b.normal * w1 + c.normal * w2;
                    model_material::lit_gain(
                        normal,
                        normal_map,
                        position_gradients,
                        uv_gradients,
                        light,
                        half_vector,
                        pages,
                    )
                }) else {
                    continue;
                };
                depth[pixel] = z;
                indices[pixel] = index;
                if let Some(gains) = &mut model_remap_gain {
                    gains[pixel] = gain;
                }
                let at = pixel * 4;
                rgba[at..at + 4].copy_from_slice(&color);
            }
        }
    }
    Ok(DecodedImage {
        indices,
        model_remap_gain,
        info: AssetInfo {
            name: name.into(),
            source: source_archive.into(),
            palette: "model".into(),
            palette_source: String::new(),
            index: step,
            count: 32,
            offset: [min_x as i32, min_y as i32],
            width,
            height,
        },
        rgba,
    })
}

fn cross2(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}

fn combine3(a: [f32; 2], b: [f32; 2], c: [f32; 2], weights: [f32; 3]) -> [f32; 2] {
    [
        a[0] * weights[0] + b[0] * weights[1] + c[0] * weights[2],
        a[1] * weights[0] + b[1] * weights[1] + c[1] * weights[2],
    ]
}

fn combine4(a: [f32; 4], b: [f32; 4], c: [f32; 4], weights: [f32; 3]) -> [f32; 4] {
    std::array::from_fn(|channel| {
        a[channel] * weights[0] + b[channel] * weights[1] + c[channel] * weights[2]
    })
}

pub(crate) fn voxel_frames(
    install: &Install,
    light: ra2_map_voxel::vxl_normals::VxlLight,
    image: &str,
    turret: bool,
    all_facings: bool,
    turret_offset: [i32; 3],
    use_buffer: bool,
) -> Result<Vec<Arc<DecodedImage>>> {
    let name = format!("{image}.vxl");
    let source = install
        .manager
        .resolve_ref(&name)
        .with_context(|| deferred!(assets.voxel_not_found_name, name = name))?;
    let model = VxlFile::from_bytes(source.bytes)?;
    let hva = install
        .manager
        .get_ref(&format!("{image}.hva"))
        .and_then(|b| HvaFile::from_bytes(b).ok());
    let vpl = install
        .manager
        .get_ref("voxels.vpl")
        .and_then(|b| VplFile::from_bytes(b).ok());
    let parts: Vec<_> = if turret {
        ["tur", "barl"]
            .into_iter()
            .filter_map(|suffix| {
                let vxl =
                    VxlFile::from_bytes(install.manager.get_ref(&format!("{image}{suffix}.vxl"))?)
                        .ok()?;
                let hva = install
                    .manager
                    .get_ref(&format!("{image}{suffix}.hva"))
                    .and_then(|b| HvaFile::from_bytes(b).ok());
                Some((vxl, hva))
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut frames = Vec::new();
    let mut renderer = ra2_map_voxel::Renderer::new(vpl.as_ref());
    let params: Vec<_> = (0..if all_facings { 32 } else { 1 })
        .map(|step| VxlRenderParams {
            facing: step * 8,
            light,
            use_buffer,
            ..Default::default()
        })
        .collect();
    let mut layers: Vec<_> = renderer
        .render_batch(&model, hva.as_ref(), &params, !parts.is_empty())
        .into_iter()
        .map(|body| vec![body])
        .collect();
    for (model, hva) in &parts {
        let sprites = renderer.render_batch(model, hva.as_ref(), &params, true);
        for ((mut part, params), layers) in sprites.into_iter().zip(&params).zip(&mut layers) {
            let (pivot_x, pivot_y) = vxl_raster::turret_pivot_screen_offset_for_slope_state(
                turret_offset,
                params.facing,
                0,
                None,
                1.,
            );
            part.offset_x += pivot_x.round();
            part.offset_y += pivot_y.round();
            layers.push(part);
        }
    }
    for (step, layers) in layers.into_iter().enumerate() {
        let sprite = merge_voxels(&layers);
        ensure!(
            sprite.palette_indices.iter().any(|i| *i != 0),
            deferred!(assets.name_no_visible_voxels, name = name)
        );
        let rgba = sprite
            .palette_indices
            .iter()
            .flat_map(|&i| {
                let c = install.theater.unit_palette.color(i);
                [c.r, c.g, c.b, if i == 0 { 0 } else { 255 }]
            })
            .collect();
        frames.push(Arc::new(DecodedImage {
            model_remap_gain: None,
            indices: sprite.palette_indices,
            info: AssetInfo {
                name: name.clone(),
                source: source.source_archive.into(),
                palette: "unit/VPL".into(),
                palette_source: String::new(),
                index: step,
                count: 32,
                offset: [sprite.offset_x as i32, sprite.offset_y as i32],
                width: sprite.width,
                height: sprite.height,
            },
            rgba,
        }));
    }
    Ok(frames)
}

fn composite_layout(layers: &[(Arc<DecodedImage>, [i32; 2])]) -> Option<([i32; 2], [usize; 2])> {
    let mut min = [i64::MAX; 2];
    let mut max = [i64::MIN; 2];
    for (image, shift) in layers {
        for axis in 0..2 {
            let start = i64::from(image.info.offset[axis]) + i64::from(shift[axis]);
            let extent = i64::from([image.info.width, image.info.height][axis]);
            min[axis] = min[axis].min(start);
            max[axis] = max[axis].max(start + extent);
        }
    }
    let origin = [i32::try_from(min[0]).ok()?, i32::try_from(min[1]).ok()?];
    let w = usize::try_from(max[0] - min[0]).ok()?;
    let h = usize::try_from(max[1] - min[1]).ok()?;
    (w > 0 && h > 0 && w.checked_mul(h)? <= 4 * 1024 * 1024).then_some((origin, [w, h]))
}

/// Compose cropped SHP layers in their common canvas coordinate system.
fn composite(layers: &[(Arc<DecodedImage>, [i32; 2])]) -> Option<DecodedImage> {
    let (min, [w, h]) = composite_layout(layers)?;
    let mut rgba = vec![0; w * h * 4];
    let mut indices = vec![0; w * h];
    for (image, at) in layers {
        for y in 0..image.info.height as usize {
            for x in 0..image.info.width as usize {
                let src = (y * image.info.width as usize + x) * 4;
                if image.rgba[src + 3] == 0 {
                    continue;
                }
                let dx = (i64::from(image.info.offset[0]) + i64::from(at[0]) - i64::from(min[0]))
                    as usize
                    + x;
                let dy = (i64::from(image.info.offset[1]) + i64::from(at[1]) - i64::from(min[1]))
                    as usize
                    + y;
                indices[dy * w + dx] = image.indices.get(src / 4).copied().unwrap_or(0);
                rgba[(dy * w + dx) * 4..(dy * w + dx) * 4 + 4]
                    .copy_from_slice(&image.rgba[src..src + 4]);
            }
        }
    }
    let mut info = layers.first()?.0.info.clone();
    info.offset = min;
    info.width = w as u32;
    info.height = h as u32;
    Some(DecodedImage {
        model_remap_gain: None,
        info,
        rgba,
        indices,
    })
}

/// Merge body and independently loaded gun parts in their model-centred pixel coordinates.
fn merge_voxels(layers: &[VxlSprite]) -> VxlSprite {
    let min_x = layers.iter().map(|s| s.offset_x as i32).min().unwrap_or(0);
    let min_y = layers.iter().map(|s| s.offset_y as i32).min().unwrap_or(0);
    let max_x = layers
        .iter()
        .map(|s| s.offset_x as i32 + s.width as i32)
        .max()
        .unwrap_or(1);
    let max_y = layers
        .iter()
        .map(|s| s.offset_y as i32 + s.height as i32)
        .max()
        .unwrap_or(1);
    let width = (max_x - min_x).max(1) as u32;
    let height = (max_y - min_y).max(1) as u32;
    let mut sprite = VxlSprite {
        width,
        height,
        offset_x: min_x as f32,
        offset_y: min_y as f32,
        palette_indices: vec![0; (width * height) as usize],
        depth: vec![f32::NEG_INFINITY; (width * height) as usize],
        hd: None,
    };
    for layer in layers {
        let dx = layer.offset_x as i32 - min_x;
        let dy = layer.offset_y as i32 - min_y;
        for y in 0..layer.height as usize {
            for x in 0..layer.width as usize {
                let src = y * layer.width as usize + x;
                let dst = (y + dy as usize) * width as usize + x + dx as usize;
                if layer.palette_indices[src] != 0 && layer.depth[src] >= sprite.depth[dst] {
                    sprite.palette_indices[dst] = layer.palette_indices[src];
                    sprite.depth[dst] = layer.depth[src];
                }
            }
        }
    }
    sprite
}
