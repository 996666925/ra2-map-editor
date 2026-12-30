//! Cached named choices; loaded on the installation worker, never in UI frames.
use std::collections::BTreeMap;
use vera20k_core::{
    assets::{asset_manager::AssetManager, csf_file::CsfFile},
    rules::{
        ini_parser::IniFile,
        sound_ini::{EvaRegistry, SoundRegistry},
    },
};
#[derive(Default)]
pub struct MissionResources {
    pub ui_art: crate::ui_art::UiArtPreviews,
    pub choices: BTreeMap<String, Vec<(String, String)>>,
    pub errors: Vec<String>,
}
pub(crate) fn load(manager: &AssetManager) -> MissionResources {
    let mut out = MissionResources::default();
    let art = crate::ui_art::choices(manager);
    out.ui_art = crate::ui_art::UiArtPreviews::load(manager, &art);
    out.choices.insert("UiArt".into(), art);
    if let Ok(art) = crate::assets::read_art_ini(manager) {
        out.choices.insert(
            "Movie".into(),
            movie_names(&art)
                .into_iter()
                .map(|id| (id.clone(), id))
                .collect(),
        );
    }
    for (name, file) in [
        ("Sound", manager.ini_roots().sound()),
        ("Eva", manager.ini_roots().eva()),
    ] {
        match crate::assets::read_ini(manager, file).map_err(|error| error.to_string()) {
            Ok(ini) => {
                let ids = audio_names(name, &ini);
                out.choices.insert(
                    name.into(),
                    ids.into_iter().map(|id| (id.clone(), id)).collect(),
                );
            }
            Err(e) => out.errors.push(e),
        }
    }
    let themes = vera20k_core::rules::theme_ini::ThemeCatalog::select(manager);
    out.choices.insert(
        "Theme".into(),
        themes
            .entries()
            .iter()
            .map(|t| (t.key.clone(), t.key.clone()))
            .collect(),
    );
    match CsfFile::load_active(manager.ships_ares(), |name| manager.get_ref(name)) {
        Ok((table, _)) => {
            if let Some(choices) = out.choices.get_mut("Theme") {
                for ((_, label), theme) in choices.iter_mut().zip(themes.entries()) {
                    if let Some(name) = table.get(&theme.name_key) {
                        *label = name.to_owned();
                    }
                }
            }
            let mut entries: Vec<_> = table
                .entries()
                .map(|(label, text)| (label.to_owned(), format!("{label} · {text}")))
                .collect();
            entries.sort();
            out.choices.insert("Csf".into(), entries);
            out.choices
                .insert("GameMode".into(), mode_choices(manager, Some(&table)));
        }
        Err(e) => {
            out.errors.push(e.to_string());
            out.choices
                .insert("GameMode".into(), mode_choices(manager, None));
        }
    }
    out
}

fn mode_choices(manager: &AssetManager, strings: Option<&CsfFile>) -> Vec<(String, String)> {
    let mut choices = BTreeMap::new();
    if let Ok(modes) = vera20k_core::skirmish_modes::skirmish_modes_from_assets(manager) {
        for mode in modes {
            if mode.map_filter.is_empty() {
                continue;
            }
            let label = strings
                .and_then(|table| table.get(&mode.ui_name_key))
                .unwrap_or(&mode.map_filter)
                .to_owned();
            choices.entry(mode.map_filter).or_insert(label);
        }
    }
    choices.into_iter().collect()
}

/// Immutable presentation projection of one concrete InfantryType.
#[derive(Clone)]
pub struct InfantryAppearance {
    pub image: String,
    pub shp_loads: Vec<vera20k_core::rules::object_image::ObjectImageLoad>,
    pub sequences: vera20k_core::rules::animation_sequence::SequenceSet,
}

/// Rules-derived identity and shadow inputs for one selectable AircraftType.
/// This is metadata only; a preview worker must still load the model through
/// the published resource source before displaying it.
#[derive(Clone)]
pub struct AircraftAppearance {
    pub image: String,
    pub locomotor: vera20k_core::rules::locomotor_type::LocomotorKind,
    pub considered_aircraft: bool,
    pub is_dropship: bool,
    pub shadow_index: i32,
    pub no_shadow: bool,
    pub use_buffer: bool,
    pub model_file: Option<String>,
    pub art_section: Option<String>,
    pub model_source: AircraftModelSource,
    /// Exact Rules-resolved VXL parts and independent HVA identities.
    /// None for GLB or a missing model; never infer companions from image.
    pub bound_voxels: Option<crate::preview::scene3d::BoundVoxels3d>,
}

fn bound_voxel_part(
    part: &vera20k_core::rules::voxel_asset_catalog::VoxelPart,
) -> crate::preview::scene3d::BoundVoxelPart3d {
    fn filename(identity: &str, suffix: &str) -> String {
        if identity.to_ascii_lowercase().ends_with(suffix) {
            identity.to_owned()
        } else {
            format!("{identity}{suffix}")
        }
    }
    // HVA identity is independent of VXL identity in the retained engine plan.
    let (vxl, hva) = part.identity();
    crate::preview::scene3d::BoundVoxelPart3d {
        vxl: filename(vxl, ".vxl"),
        hva: hva.map(|name| filename(name, ".hva")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AircraftModelSource {
    Voxel,
    Glb,
    Sprite,
    Missing,
}

/// Resolved water geometry and the actual UnitType's native drawer style.
#[derive(Clone)]
pub struct WaterAppearance {
    pub image: String,
    pub shp: Option<ShpWaterAppearance>,
    pub turret: bool,
    pub turret_offset: [i32; 3],
    pub use_buffer: bool,
}

/// Water body layout drawn with the original UnitType's facing selector.
#[derive(Clone)]
pub struct ShpWaterAppearance {
    pub id: String,
    pub body_frames: [Option<u16>; 256],
}

fn static_ares_shp_body_frames(
    layout: &vera20k_core::rules::animation_sequence::SequenceSet,
    actual_facings: i32,
) -> [Option<u16>; 256] {
    use vera20k_core::sim::animation::{resolve_shp_vehicle_body_frame, shp_vehicle_facing_slot};
    std::array::from_fn(|step| {
        let slot = shp_vehicle_facing_slot(actual_facings, (step as u16) << 8, false, true);
        resolve_shp_vehicle_body_frame(layout, slot, 0, -1, -1, false, true)
    })
}

/// The theater-aware SHP image selected by the Rules owner.
#[derive(Clone)]
pub struct TheaterShpAppearance {
    pub image: String,
    pub loads: Vec<vera20k_core::rules::object_image::ObjectImageLoad>,
}

/// Registries and appearance data from the same cold/reset Rules owner as game
/// loading, including LANG, map passes and implicit identities.
pub struct NativeRegistries {
    pub phobos: bool,
    pub voxel_light: ra2_map_voxel::vxl_normals::VxlLight,
    pub production_inventory: std::sync::Arc<ra2_map_document::production_settings::Inventory>,
    pub wall_buildings: vera20k_core::rules::ruleset::GeneralBuildingTypes,
    pub ew_gate_types: Vec<String>,
    pub ns_gate_types: Vec<String>,
    pub radar: std::sync::Arc<crate::radar::Palette>,
    pub infantry_appearances: BTreeMap<String, InfantryAppearance>,
    pub vehicle_appearances: BTreeMap<String, crate::vehicle_appearance::VehicleAppearance>,
    pub aircraft_appearances: BTreeMap<String, AircraftAppearance>,
    pub building_appearances: BTreeMap<String, crate::building_appearance::BuildingAppearance>,
    pub shp_vehicle_turrets:
        BTreeMap<String, vera20k_core::rules::animation_sequence::ShpVehicleTurret>,
    pub shp_vehicle_body_frames: BTreeMap<String, [Option<u16>; 256]>,
    pub alternate_theater_shps: BTreeMap<(&'static str, String), TheaterShpAppearance>,
    /// Ares WaterImage identities resolved by the production Rules owner.
    pub water_images: BTreeMap<String, WaterAppearance>,
    pub vehicle_templates: BTreeMap<String, BTreeMap<String, String>>,
    pub countries: BTreeMap<String, i32>,
    /// Exact production alias-before-ID lookup, folded only for matching.
    pub country_names: BTreeMap<String, String>,
    pub type_orders: BTreeMap<String, Vec<String>>,
}

#[cfg(test)]
pub(crate) fn native_registries(manager: &AssetManager) -> Result<NativeRegistries, String> {
    scenario_registries(manager, &IniFile::empty(), false, None)
}

/// Use the production cold Rules owner, including map/mode implicit allocations.
pub fn scenario_registries(
    manager: &AssetManager,
    map: &IniFile,
    multiplayer: bool,
    mode: Option<&IniFile>,
) -> Result<NativeRegistries, String> {
    scenario_registries_with_art(manager, map, multiplayer, mode, None)
}

/// Select the game's Rules, ART and audio inputs for native Rules processing.
pub fn rules_process_owner(
    manager: &AssetManager,
    extra_art: Option<&str>,
) -> Result<vera20k_core::rules::process_owner::NativeRulesProcessOwner, String> {
    use std::sync::Arc;
    use vera20k_core::rules::retail_sources::{RetailRulesSources, select_ini};
    let audio = |name: &str| -> Result<IniFile, String> {
        if manager.resolve_ref(name).is_none() {
            return Ok(IniFile::empty());
        }
        select_ini(manager, name).map(|selected| selected.ini)
    };
    let sounds = SoundRegistry::from_ini(&audio(manager.ini_roots().sound())?);
    let eva = EvaRegistry::from_ini(&audio(manager.ini_roots().eva())?);
    let mut sources = RetailRulesSources::select(manager)?;
    sources.artmd.ini = crate::assets::read_art_ini(manager).map_err(|error| error.to_string())?;
    if let Some(extra_art) = extra_art {
        sources
            .artmd
            .ini
            .merge(&select_ini(manager, extra_art)?.ini);
    }
    sources.into_owner(Arc::new(sounds), Arc::new(eva))
}

/// Keep the engine's synthetic carrier and teams in the processed scenario only.
/// The original document remains the source for authoring and serialization.
pub fn load_scenario_rules(
    owner: &mut vera20k_core::rules::process_owner::NativeRulesProcessOwner,
    prefix: vera20k_core::rules::process_owner::NativeScenarioRulesPrefix<'_>,
    map: &IniFile,
) -> Result<vera20k_core::rules::process_owner::NativeScenarioRulesLoad, String> {
    let augmented = vera20k_core::map::default_dropship::added_to(
        map,
        std::iter::once(owner.selected_rules_root()).chain(prefix.named_rules()),
    );
    owner
        .load_scenario(prefix, augmented.as_ref().unwrap_or(map))
        .map_err(|error| error.to_string())
}

/// A saved map carries one set of overrides. Include types that match in any
/// selectable multiplayer mode so those overrides also work in that mode.
pub fn include_multiplayer_production_types(
    manager: &AssetManager,
    map: &IniFile,
    inventory: &mut ra2_map_document::production_settings::Inventory,
) -> Result<(), String> {
    use std::collections::BTreeSet;
    use vera20k_core::{
        map::skirmish_scenarios::{
            SkirmishScenarioRecord, SkirmishScenarioSource, record_matches_mode,
        },
        rules::{process_owner::NativeScenarioRulesPrefix, retail_sources::select_mode_ini},
        skirmish_modes::{SkirmishModeLoadError, skirmish_modes_from_assets},
    };
    let modes = match skirmish_modes_from_assets(manager) {
        Ok(modes) => modes,
        Err(SkirmishModeLoadError::MissingRoster { .. }) => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    let record =
        SkirmishScenarioRecord::concrete_from_ini(0, SkirmishScenarioSource::Synthetic, "", map);
    let mut processed = BTreeSet::new();
    for mode in modes
        .iter()
        .filter(|mode| record_matches_mode(&record, mode))
    {
        if !processed.insert(mode.override_file.to_ascii_lowercase()) {
            continue;
        }
        let layer = select_mode_ini(manager, Some(&mode.override_file))?;
        let mut owner = rules_process_owner(manager, None)?;
        let loaded = load_scenario_rules(
            &mut owner,
            NativeScenarioRulesPrefix::NonCampaign(layer.as_ref()),
            map,
        )
        .map_err(|error| format!("{}: {error}", mode.override_file))?;
        for (id, groups) in ra2_map_document::production_settings::inventory(loaded.rules()) {
            inventory.entry(id).or_default().extend(groups);
        }
    }
    Ok(())
}

pub fn scenario_registries_with_art(
    manager: &AssetManager,
    map: &IniFile,
    multiplayer: bool,
    mode: Option<&IniFile>,
    extra_art: Option<&str>,
) -> Result<NativeRegistries, String> {
    use std::sync::Arc;
    use vera20k_core::rules::{
        object_type::ObjectCategory, process_owner::NativeScenarioRulesPrefix,
    };
    let mut owner = rules_process_owner(manager, extra_art)?;
    let (mut rules, processed_ini, art, _) = load_scenario_rules(
        &mut owner,
        if multiplayer {
            NativeScenarioRulesPrefix::NonCampaign(mode)
        } else {
            NativeScenarioRulesPrefix::Campaign(mode)
        },
        map,
    )?
    .into_parts();
    let theater = map
        .section_or_empty("Map")
        .read_name("Theater", 32)
        .unwrap_or("TEMPERATE");
    let extension = vera20k_core::map::theater::theater_extension(theater).unwrap_or("tem");
    rules.install_art_data(crate::assets::art_registry(
        manager, &art, extension, theater,
    ));
    let mut country_names = BTreeMap::new();
    for (id, alias) in rules.cooperative_country_candidates() {
        for token in alias.into_iter().chain(std::iter::once(id)) {
            country_names
                .entry(token.to_ascii_lowercase())
                .or_insert_with(|| id.to_string());
        }
    }
    let countries = rules
        .cooperative_country_candidates()
        .filter_map(|(id, _)| {
            rules
                .country_index(id)
                .map(|index| (id.to_owned(), i32::from(index.0)))
        })
        .collect();
    let animations = (0..)
        .map_while(|index| rules.anim_type_name_by_index(index).map(str::to_owned))
        .collect();
    // None also denotes an ambiguous slot, so do not stop at the first hole.
    // Empty placeholders retain native ordinals without offering unsafe IDs.
    let weapons = (0..rules.weapon_array_len())
        .map(|index| {
            i32::try_from(index)
                .ok()
                .and_then(|index| rules.weapon_by_array_index(index))
                .map_or_else(String::new, |weapon| weapon.id.clone())
        })
        .collect();
    let particles = (0..)
        .map_while(|index| rules.particle_system_type_id_by_index(index))
        .map(|id| rules.particle_system_type(id).name.clone())
        .collect();
    rules.bind_terrain_assets(
        manager,
        extension,
        vera20k_core::rules::terrain_asset_catalog::TerrainAssetLoadPhase::Fresh,
    );
    let radar = Arc::new(crate::radar::Palette::load(
        &rules, manager, theater, extension,
    ));
    // Scenario processing retains native model slots but does not bind their
    // libraries. The public API binds ALL effects/voxels, not only aircraft.
    // Bind once per registry projection on the resource worker, never per row.
    if !rules.aircraft_ids.is_empty() || !rules.vehicle_ids.is_empty() {
        let started = std::time::Instant::now();
        rules.bind_effect_assets(manager, extension, theater);
        log::debug!(
            "Model registry projection: full effects/voxel bind took {:?} for {} AircraftTypes and {} VehicleTypes ({theater})",
            started.elapsed(),
            rules.aircraft_ids.len(),
            rules.vehicle_ids.len(),
        );
    }
    Ok(NativeRegistries {
        vehicle_appearances: crate::vehicle_appearance::project(&rules),
        building_appearances: crate::building_appearance::project(&rules, manager, extension),
        phobos: rules.phobos(),
        voxel_light: ra2_map_voxel::vxl_normals::VxlLight::from_settings(
            rules.phobos_visuals.voxel_light_source,
            rules.phobos_visuals.use_fixed_voxel_lighting,
        ),
        wall_buildings: rules.general.building_types.clone(),
        ew_gate_types: rules.ew_gate_types.clone(),
        ns_gate_types: rules.ns_gate_types.clone(),
        production_inventory: Arc::new(ra2_map_document::production_settings::inventory(&rules)),
        radar,
        water_images: rules
            .all_objects()
            .filter(|object| {
                rules.ares()
                    && object.category == vera20k_core::rules::object_type::ObjectCategory::Vehicle
            })
            .filter_map(|object| {
                let selected = rules.object(object.water_image()?)?;
                let shp = rules.unit_shp_read_state_of(object).and_then(|actual| {
                    let layout = rules
                        .animation_sequence_in_category(ObjectCategory::Vehicle, &selected.id)
                        .or_else(|| {
                            rules
                                .animation_sequence_in_category(ObjectCategory::Vehicle, &object.id)
                        })?;
                    Some(ShpWaterAppearance {
                        id: selected.id.clone(),
                        body_frames: static_ares_shp_body_frames(layout, actual.facings()),
                    })
                });
                Some((
                    object.id.to_ascii_uppercase(),
                    WaterAppearance {
                        image: vera20k_core::rules::voxel_frame_catalog::voxel_image_id(
                            &selected.id,
                            Some(&rules),
                        ),
                        shp,
                        turret: selected.has_turret,
                        turret_offset: rules
                            .art()
                            .get(&selected.id)
                            .map_or([0; 3], |art| art.effective_turret_offset(rules.phobos())),
                        use_buffer: rules
                            .art()
                            .exact_entry(&object.id)
                            .is_some_and(|art| art.use_buffer),
                    },
                ))
            })
            .collect(),
        shp_vehicle_turrets: rules
            .all_objects()
            .filter_map(|object| {
                if object.category != ObjectCategory::Vehicle {
                    return None;
                }
                let set = rules.animation_sequence_in_category(object.category, &object.id)?;
                let mut turret = set.shp_vehicle_turret()?;
                if rules.ares() {
                    turret.start_frame = rules
                        .unit_shp_read_state_of(object)?
                        .ares_turret_start_frame()?;
                }
                Some((object.id.to_ascii_uppercase(), turret))
            })
            .collect(),
        shp_vehicle_body_frames: rules
            .all_objects()
            .filter(|object| rules.ares() && object.category == ObjectCategory::Vehicle)
            .filter_map(|object| {
                let set = rules.animation_sequence_in_category(object.category, &object.id)?;
                let facings = rules.unit_shp_read_state_of(object)?.facings();
                let frames = static_ares_shp_body_frames(set, facings);
                Some((object.id.to_ascii_uppercase(), frames))
            })
            .collect(),
        alternate_theater_shps: rules
            .all_objects()
            .filter(|object| rules.ares() && !object.shp_image_loads().is_empty())
            .filter_map(|object| {
                let section = match object.category {
                    ObjectCategory::Building => "Structures",
                    ObjectCategory::Vehicle => "Units",
                    ObjectCategory::Aircraft => "Aircraft",
                    _ => return None,
                };
                if !processed_ini
                    .section_or_empty(&object.id)
                    .read_ares_bool("AlternateTheaterArt", false)
                {
                    return None;
                }
                Some((
                    (section, object.id.to_ascii_uppercase()),
                    TheaterShpAppearance {
                        image: object.image.clone(),
                        loads: object.shp_image_loads().to_vec(),
                    },
                ))
            })
            .collect(),
        infantry_appearances: rules
            .all_objects()
            .filter(|object| {
                object.category == vera20k_core::rules::object_type::ObjectCategory::Infantry
            })
            .filter_map(|object| {
                rules
                    .animation_sequence_in_category(object.category, &object.id)
                    .cloned()
                    .map(|sequences| {
                        (
                            object.id.to_ascii_uppercase(),
                            InfantryAppearance {
                                image: object.image.clone(),
                                shp_loads: object.shp_image_loads().to_vec(),
                                sequences,
                            },
                        )
                    })
            })
            .collect(),
        aircraft_appearances: rules
            .all_objects()
            .filter(|object| {
                object.category == vera20k_core::rules::object_type::ObjectCategory::Aircraft
            })
            .map(|object| {
                let image = vera20k_core::rules::voxel_frame_catalog::voxel_image_id(
                    &object.id,
                    Some(&rules),
                );
                let requested_3d = object.voxel_image_load().is_some()
                    || rules
                        .art()
                        .resolve_declared_model(&object.id, &image)
                        .is_some();
                let loaded = rules.loaded_voxel_model(&object.id);
                let (model_source, model_file, art_section, bound_voxels) = match loaded {
                    Some(model) if let Some(declared) = model.declared_model() => (
                        AircraftModelSource::Glb,
                        Some(declared.decl.file.clone()),
                        Some(declared.section.clone()),
                        None,
                    ),
                    Some(model) if let Some(main) = model.main() => {
                        let main = bound_voxel_part(main);
                        let filename = main.vxl.clone();
                        let bound = crate::preview::scene3d::BoundVoxels3d {
                            main,
                            auxiliary: model.auxiliary().map(bound_voxel_part),
                            barrel: model.barrel().map(bound_voxel_part),
                        };
                        (
                            AircraftModelSource::Voxel,
                            Some(filename),
                            None,
                            Some(bound),
                        )
                    }
                    _ if !requested_3d => (AircraftModelSource::Sprite, None, None, None),
                    _ => (AircraftModelSource::Missing, None, None, None),
                };
                (
                    object.id.to_ascii_uppercase(),
                    AircraftAppearance {
                        image: vera20k_core::rules::voxel_frame_catalog::voxel_image_id(
                            &object.id,
                            Some(&rules),
                        ),
                        locomotor: object.locomotor,
                        considered_aircraft: object.considered_aircraft,
                        is_dropship: object.is_dropship,
                        shadow_index: object.voxel_shadow_index(),
                        no_shadow: object.no_shadow,
                        use_buffer: rules.art().use_buffer(&object.id),
                        model_file,
                        art_section,
                        model_source,
                        bound_voxels,
                    },
                )
            })
            .collect(),
        vehicle_templates: rules
            .vehicle_ids
            .iter()
            .filter_map(|id| {
                let section = processed_ini.section(id)?;
                let mut fields: BTreeMap<_, _> = section
                    .raw_entries()
                    .map(|(key, value)| (key.to_owned(), value.to_owned()))
                    .collect();
                if let Some(object) = rules.object(id) {
                    fields
                        .entry("Image".into())
                        .or_insert_with(|| object.image.clone());
                }
                Some((id.clone(), fields))
            })
            .collect(),
        countries,
        country_names,
        type_orders: BTreeMap::from([
            ("buildings".into(), rules.building_ids.clone()),
            ("infantry".into(), rules.infantry_ids.clone()),
            ("vehicles".into(), rules.vehicle_ids.clone()),
            ("aircraft".into(), rules.aircraft_ids.clone()),
            ("superWeapons".into(), rules.super_weapon_order.clone()),
            ("animations".into(), animations),
            (
                "voxelAnims".into(),
                rules
                    .voxel_anim_types_iter()
                    .map(|ty| ty.name.clone())
                    .collect(),
            ),
            ("weapons".into(), weapons),
            ("particleSystems".into(), particles),
        ]),
    })
}

pub fn audio_names(kind: &str, ini: &IniFile) -> Vec<String> {
    if kind == "Sound" {
        let registry = SoundRegistry::from_ini(ini);
        (0..registry.len())
            .filter_map(|index| registry.entry_by_index(index as i32))
            .map(|entry| entry.id.clone())
            .collect()
    } else {
        let registry = EvaRegistry::from_ini(ini);
        (0..registry.len())
            .filter_map(|index| registry.entry_by_index(index as i32))
            .map(|entry| entry.name.clone())
            .collect()
    }
}

/// Adapter for MovieRegistry's private ART reader: ReadString32, source order,
/// first case-insensitive name. Bare `none` is a name; `<none>` is a sentinel.
fn movie_names(art: &IniFile) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    if let Some(movies) = art.section("Movies") {
        for key in movies.keys() {
            let name = movies.read_string(key, "<none>", 32);
            if !name.is_empty()
                && (name.eq_ignore_ascii_case("<none>")
                    || !names.iter().any(|old| old.eq_ignore_ascii_case(&name)))
            {
                names.push(name);
            }
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_information_modes_use_installed_filter_ids_instead_of_numeric_mode_ids() {
        let fixture = crate::test_support::Fixture::new();
        std::fs::write(fixture.0.join("mpmodesmd.ini"), b"[Battle]\n7=GUI:Custom,STT:Custom,my-mode.ini,my-filter,true\n8=GUI:Other,STT:Other,other.ini,other-filter,true\n").unwrap();
        let install = fixture.install();
        let resources = load(&install.manager);
        let choices = &resources.choices["GameMode"];
        assert_eq!(
            choices,
            &[
                ("my-filter".into(), "my-filter".into()),
                ("other-filter".into(), "other-filter".into())
            ]
        );
    }

    #[test]
    fn multiplayer_production_types_include_only_matching_mode_overlays() {
        use ra2_map_document::production_settings::Restriction;
        let fixture = crate::test_support::Fixture::new();
        for (name, body) in [
            (
                "rulesmd.ini",
                "[VehicleTypes]\n0=AMPHIB\n[AMPHIB]\nTechLevel=1\n",
            ),
            ("artmd.ini", "[Movies]\n"),
            (
                "mpmodesmd.ini",
                "[Battle]\n1=GUI:Test,STT:Test,custom-mode.ini,custom,true\n2=GUI:Other,STT:Other,other.ini,other,true\n",
            ),
            (
                "custom-mode.ini",
                "[AircraftTypes]\n91=MODEJET\n[MODEJET]\nTechLevel=1\n[AMPHIB]\nNaval=yes\n",
            ),
            ("other.ini", "[AircraftTypes]\n91=OTHERJET\n"),
        ] {
            std::fs::write(fixture.0.join(name), body).unwrap();
        }
        let install = fixture.install();
        let map = IniFile::from_str("[Basic]\nMultiplayerOnly=yes\nGameMode=custom\n");
        let mut inventory = (*scenario_registries(&install.manager, &map, true, None)
            .unwrap()
            .production_inventory)
            .clone();
        assert!(!inventory.contains_key("MODEJET"));
        assert_eq!(
            inventory["AMPHIB"],
            [Restriction::Land].into_iter().collect()
        );
        include_multiplayer_production_types(&install.manager, &map, &mut inventory).unwrap();
        assert!(inventory["MODEJET"].contains(&Restriction::Air));
        assert_eq!(
            inventory["AMPHIB"],
            [Restriction::Land, Restriction::Naval]
                .into_iter()
                .collect()
        );
        assert!(!inventory.contains_key("OTHERJET"));
    }

    #[test]
    fn fixed_country_indices_follow_native_sources_and_do_not_use_display_order() {
        let fixture = crate::test_support::Fixture::new();
        std::fs::write(fixture.0.join("rulesmd.ini"), b"[Countries]\n42=ZCountry\n0=ACountry\n[ZCountry]\nName=First\n[ACountry]\nName=Second\n").unwrap();
        std::fs::write(fixture.0.join("artmd.ini"), b"[Movies]\n").unwrap();
        let install = fixture.install();
        let registries = native_registries(&install.manager).unwrap();
        assert_eq!(registries.country_names["first"], "ZCountry");
        assert_eq!(registries.country_names["zcountry"], "ZCountry");
        assert_eq!(registries.country_names["second"], "ACountry");
        let indices = registries.countries;
        assert_eq!(indices["ZCountry"], 0);
        assert_eq!(indices["ACountry"], 1);
        use std::sync::Arc;
        use vera20k_core::rules::{
            process_owner::NativeScenarioRulesPrefix, retail_sources::RetailRulesSources,
        };
        let mut owner = RetailRulesSources::select(&install.manager)
            .unwrap()
            .into_owner(
                Arc::new(SoundRegistry::default()),
                Arc::new(EvaRegistry::default()),
            )
            .unwrap();
        let mode = IniFile::from_str("[Countries]\n0=ModeCountry\n[ModeCountry]\nName=Mode\n");
        let map = IniFile::from_str("[Countries]\n0=MapCountry\n[MapCountry]\nName=Map\n");
        let (rules, _, _, _) = owner
            .load_scenario(NativeScenarioRulesPrefix::NonCampaign(Some(&mode)), &map)
            .unwrap()
            .into_parts();
        for (id, index) in indices {
            assert_eq!(i32::from(rules.country_index(&id).unwrap().0), index);
        }
        assert!(rules.country_index("ModeCountry").is_some());
        assert!(rules.country_index("MapCountry").is_some());
        // Native lookup visits each Country's alias before its ID, retaining
        // the first match even when a later Country has the matching ID.
        let collisions = IniFile::from_str("[Countries]\n0=First\n[First]\nName=ZCountry\n");
        let projected = scenario_registries(&install.manager, &collisions, false, None).unwrap();
        assert_eq!(projected.country_names["first"], "ZCountry");
        assert_eq!(projected.country_names["zcountry"], "ZCountry");
    }

    #[test]
    fn dropship_rules_follow_map_and_mode_without_mutating_the_authored_map() {
        let fixture = crate::test_support::Fixture::new();
        std::fs::write(fixture.0.join("rulesmd.ini"), b"[General]\n").unwrap();
        std::fs::write(fixture.0.join("artmd.ini"), b"[Movies]\n").unwrap();
        let install = fixture.install();
        let plain = IniFile::from_str("[Waypoints]\n0=1000\n");
        let mode = IniFile::from_str("[General]\nDropshipCount=1\n");
        let custom = IniFile::from_str("[Basic]\nStartingDropships=1\n[VERADROP]\nImage=MYSHIP\n");
        for (map, mode, expected) in [
            (&plain, None, false),
            (&plain, Some(&mode), true),
            (&custom, None, true),
        ] {
            let registries = scenario_registries(&install.manager, map, true, mode).unwrap();
            assert_eq!(
                registries
                    .aircraft_appearances
                    .get("VERADROP")
                    .is_some_and(|a| a.is_dropship),
                expected
            );
            assert!(map.section("AircraftTypes").is_none());
        }
    }

    #[test]
    fn scenario_weapons_keep_implicit_allocations_and_ambiguous_slot_positions() {
        let fixture = crate::test_support::Fixture::new();
        std::fs::write(fixture.0.join("rulesmd.ini"), b"[VehicleTypes]\n0=CarrierA\n1=CarrierB\n2=CarrierC\n[CarrierA]\nPrimary=ABCDEFGHIJKLMNOPQRSTUVWXA\n[CarrierB]\nPrimary=ABCDEFGHIJKLMNOPQRSTUVWXB\n[CarrierC]\nPrimary=BaseWeapon\n").unwrap();
        std::fs::write(fixture.0.join("artmd.ini"), b"[Movies]\n").unwrap();
        let install = fixture.install();
        let mode =
            IniFile::from_str("[VehicleTypes]\n3=ModeCarrier\n[ModeCarrier]\nPrimary=ModeWeapon\n");
        let map =
            IniFile::from_str("[VehicleTypes]\n4=MapCarrier\n[MapCarrier]\nPrimary=MapWeapon\n");
        let projected = scenario_registries(&install.manager, &map, true, Some(&mode)).unwrap();
        assert_eq!(
            projected.type_orders["weapons"],
            ["", "", "BaseWeapon", "ModeWeapon", "MapWeapon"]
        );
        let base = scenario_registries(&install.manager, &IniFile::empty(), true, None).unwrap();
        assert_eq!(base.type_orders["weapons"], ["", "", "BaseWeapon"]);
    }

    #[test]
    fn mission_media_choices_use_registered_slots_instead_of_raw_list_rows() {
        let sounds = IniFile::from_str("[SoundList]\n42=ZFirst\n0=ASecond\n99=zfirst\n3=Third\n");
        assert_eq!(
            audio_names("Sound", &sounds),
            ["ZFirst", "ASecond", "Third"]
        );
        let eva = IniFile::from_str("[DialogList]\n42=ZFirst\n0=ASecond\n99=zfirst\n3=Third\n");
        assert_eq!(audio_names("Eva", &eva), ["ZFirst", "ASecond", "Third"]);
        let art = IniFile::from_str("[Movies]\n42=ZFirst\n0=ASecond\n99=zfirst\n3=none\n");
        assert_eq!(movie_names(&art), ["ZFirst", "ASecond", "none"]);
        let long = "A".repeat(40);
        let art = IniFile::from_str(&format!(
            "[Movies]\n0={long}\n1={}\n2=Next\n",
            "A".repeat(31)
        ));
        assert_eq!(movie_names(&art), ["A".repeat(31), "Next".into()]);
    }
}

#[cfg(test)]
#[path = "aircraft_appearance_tests.rs"]
mod aircraft_appearance_tests;
