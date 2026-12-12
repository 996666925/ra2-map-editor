//! Explicit-time building activity snapshots through the pinned engine clock.
//!
//! A session owns one verified installation, scenario Rules/ART and one selected
//! building type. Sampling never remounts resources, modifies the published map,
//! or starts a realtime world. Each seek starts fresh animation slots at tick 0;
//! health and PoweredSpecial blackout choose that starting snapshot only. This
//! does NOT reproduce live power/damage transitions, construction or owner AI.
//!
//! Native preparation also reads retained early-bounds images and retail
//! comparison sources through private engine paths. The final-image preflight
//! below is NOT a complete bound on those reads. Interactive preview therefore
//! runs this API in the resource-limited child-process service, owned by a
//! latest-only worker, rather than calling it on the UI thread. The in-process
//! entry is for trusted offline tooling; do not substitute final-image counts
//! for the engine's native early/final bindings to bypass that boundary.
use crate::{
    assets::Install,
    building_animation_clock::{self, BuildingAnimationSample},
    catalog::Catalog,
    map_sprites::{HouseBlackoutSprite, building},
    sprites::{PictureBudget, PictureDecoder, picture_declaration},
};
use anyhow::{Context, Result, ensure};
use std::{collections::HashMap, sync::Arc};
use vera20k_core::rules::{
    art_data, ini_parser::IniFile, object_type::ObjectCategory,
    process_owner::NativeScenarioRulesPrefix, ruleset::RuleSet,
};

// A present key with None is an optional named Bib confirmed absent.
// A missing key is a preparation error, never an implicit missing-resource fallback.
pub(crate) type ActivityPictures = HashMap<(String, String), Option<PictureDecoder>>;

pub struct BuildingActivitySlot {
    pub native_slot: u8,
    pub sample: BuildingAnimationSample,
}

pub struct BuildingActivitySample {
    pub pose: HouseBlackoutSprite,
    pub tick: u32,
    pub body_frame: i32,
    pub damaged: bool,
    pub slots: Vec<BuildingActivitySlot>,
}

/// A worker-owned prepared session. Outputs are independent owned images;
/// neither this object nor the installation retains all previously sought frames.
pub struct BuildingActivitySession {
    install: Arc<Install>,
    rules: RuleSet,
    catalog: Catalog,
    id: String,
    image: String,
    body_name: Option<String>,
    pictures: ActivityPictures,
}

impl BuildingActivitySession {
    /// Apply the same production Rules owner / scenario prefix used by the map.
    /// The caller must supply the published map's source and mode, not a synthetic
    /// approximation of its merged INI. Preparation belongs off the UI thread.
    /// This is a tooling foundation, not yet an admitted UI request: see the
    /// module's native binding I/O integration gate.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        install: Arc<Install>,
        map: &IniFile,
        multiplayer: bool,
        mode: Option<&IniFile>,
        extra_art: Option<&str>,
        id: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        ensure!(!cancelled(), "building activity preparation cancelled");
        let _dialect =
            vera20k_core::rules::ares_switch::read_ares_way(install.manager.ships_ares());
        let mut owner = crate::mission_resources::rules_process_owner(&install.manager, extra_art)
            .map_err(anyhow::Error::msg)?;
        let (mut rules, processed_ini, art, _) = owner
            .load_scenario(
                if multiplayer {
                    NativeScenarioRulesPrefix::NonCampaign(mode)
                } else {
                    NativeScenarioRulesPrefix::Campaign(mode)
                },
                map,
            )
            .map_err(|error| anyhow::anyhow!(error.to_string()))?
            .into_parts();
        ensure!(!cancelled(), "building activity preparation cancelled");
        let _dialect =
            vera20k_core::rules::ares_switch::read_ares_way(install.manager.ships_ares());
        rules.install_art_data(crate::assets::art_registry(
            &install.manager,
            &art,
            install.theater.extension,
            &install.theater_name,
        ));
        Self::from_rules(install, rules, processed_ini, id, cancelled)
    }

    fn from_rules(
        install: Arc<Install>,
        mut rules: RuleSet,
        processed_ini: IniFile,
        id: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        ensure!(!cancelled(), "building activity preparation cancelled");
        let _dialect =
            vera20k_core::rules::ares_switch::read_ares_way(install.manager.ships_ares());
        let id = id.to_ascii_uppercase();
        let object = rules.object(&id).context("Unknown building type")?;
        ensure!(
            object.category == ObjectCategory::Building,
            "Activity preview requires a building type"
        );
        let mut catalog = (*install.catalog).clone();
        catalog.rules = processed_ini;
        catalog.art = Arc::new(rules.art().clone());
        catalog.building_appearances = crate::building_appearance::project(&rules);
        let types = catalog.object_types.entry("Structures".into()).or_default();
        if !types.iter().any(|name| name.eq_ignore_ascii_case(&id)) {
            types.push(id.clone());
        }
        // Do not inherit a stale installation-only Ares image after a map
        // changes this type's Image/AlternateTheaterArt declaration.
        let theater_key = ("Structures", id.clone());
        catalog.alternate_theater_shps.remove(&theater_key);
        if rules.ares()
            && !object.shp_image_loads().is_empty()
            && catalog
                .rules
                .section_or_empty(&id)
                .read_ares_bool("AlternateTheaterArt", false)
        {
            catalog.alternate_theater_shps.insert(
                theater_key,
                crate::mission_resources::TheaterShpAppearance {
                    image: object.image.clone(),
                    loads: object.shp_image_loads().to_vec(),
                },
            );
        }
        let rules_image = catalog
            .rules
            .section_or_empty(&id)
            .read_name("Image", 256)
            .unwrap_or(&id);
        let metadata_image = catalog
            .alternate_theater_shp("Structures", &id)
            .map_or(rules_image, |appearance| appearance.image.as_str());
        let image = catalog.art.resolve_effective_image_id(&id, metadata_image);
        let art = catalog
            .art
            .get(&image)
            .context("Building has no ART declaration")?;
        ensure!(
            !art.voxel && catalog.art.resolve_declared_model(&id, &image).is_none(),
            "Model buildings require a model activity sampler"
        );
        let picture_body = picture_declaration(&catalog, "Structures", &id).is_some();
        let mut picture_keys = std::collections::BTreeSet::new();
        if picture_body {
            picture_keys.insert(("Structures".to_owned(), id.clone()));
        }
        if picture_body && let Some(bib) = &art.bib_shape {
            picture_keys.insert(("NamedBib".to_owned(), bib.clone()));
        }
        ensure!(
            !art.building_anims.is_empty(),
            "Building declares no activity slots"
        );
        let body_name = (!picture_body)
            .then(|| {
                art_data::building_body_shp_candidates(
                    Some(&catalog.art),
                    metadata_image,
                    &image,
                    install.theater.extension,
                    &install.theater_name,
                )
                .into_iter()
                .find(|name| install.manager.contains(name))
            })
            .flatten();
        // Bind only this building's potentially visible slot types, never all
        // effects/vehicles in the installation. Reject chains before following
        // them so the native binder cannot expand an unbounded dependency graph.
        let mut roots = std::collections::BTreeSet::new();
        for slot in &art.building_anims {
            if !building::visible_at_rest(slot) && slot.native_slot != 19 {
                continue;
            }
            for name in std::iter::once(slot.anim_type.as_str()).chain(
                slot.damaged_variant
                    .as_ref()
                    .map(|variant| variant.anim_type.as_str()),
            ) {
                if name.is_empty() {
                    continue;
                }
                if picture_declaration(&catalog, "Animations", name).is_some() {
                    picture_keys.insert(("Animations".to_owned(), name.to_owned()));
                }
                let config = rules
                    .art()
                    .anim_runtime_config(name)
                    .with_context(|| format!("Unknown building animation {name}"))?;
                ensure!(
                    config.next.is_none()
                        && config.trailer_anim.is_none()
                        && config.expire_anim.is_none()
                        && config.bounce_anim.is_none()
                        && config.spawns.is_none(),
                    "Building animation {name} has unsupported child chains"
                );
                roots.insert(name.to_owned());
            }
        }
        ensure!(
            roots.len() <= 64,
            "Building activity exceeds the 64-type dependency limit"
        );
        let roots: Vec<_> = roots.into_iter().collect();
        let mut remaining = 32usize << 20;
        let mut bounded_files = std::collections::BTreeSet::new();
        for name in &roots {
            ensure!(!cancelled(), "building activity preparation cancelled");
            let _dialect =
                vera20k_core::rules::ares_switch::read_ares_way(install.manager.ships_ares());
            // A declared Picture owns the image even if a same-name SHP exists.
            if picture_declaration(&catalog, "Animations", name).is_some() {
                continue;
            }
            let image = catalog.art.resolve_anim_image_id(name);
            if let Some(file) = art_data::effect_shp_candidates(
                art_data::EffectImageKind::Animation,
                Some(&catalog.art),
                name,
                &image,
                install.theater.extension,
                &install.theater_name,
            )
            .into_iter()
            .find(|file| install.manager.contains(file))
                && bounded_files.insert(file.clone())
            {
                let source = install
                    .manager
                    .resolve_ref_bounded(&file, remaining.min(8 << 20))?
                    .with_context(|| format!("Missing building animation asset {file}"))?;
                remaining = remaining
                    .checked_sub(source.bytes.len())
                    .context("Building activity source budget exhausted")?;
            }
        }
        let mut picture_budget = PictureBudget::new(remaining, 32 << 20);
        let mut pictures = ActivityPictures::new();
        for (section, name) in picture_keys {
            let decoder = if section == "NamedBib" {
                PictureDecoder::read_named_bounded(
                    &install,
                    &catalog,
                    "Structures",
                    &id,
                    &name,
                    &mut picture_budget,
                    cancelled,
                )?
            } else {
                Some(PictureDecoder::read_bounded(
                    &install,
                    &catalog,
                    &section,
                    &name,
                    &mut picture_budget,
                    cancelled,
                )?)
            };
            pictures.insert((section, name), decoder);
        }
        debug_assert!(picture_budget.source_remaining() <= remaining);
        debug_assert!(picture_budget.decoded_remaining() <= 32 << 20);
        rules.bind_anim_class_assets(
            &roots,
            &install.manager,
            install.theater.extension,
            &install.theater_name,
        );
        catalog.art = Arc::new(rules.art().clone());
        // Missing body files are legal for attachment-only structures. Such a
        // sample must still produce a nonempty composition to be drawable.
        ensure!(!cancelled(), "building activity preparation cancelled");
        let _dialect =
            vera20k_core::rules::ares_switch::read_ares_way(install.manager.ships_ares());
        Ok(Self {
            install,
            rules,
            catalog,
            id,
            image,
            body_name,
            pictures,
        })
    }

    pub fn building_type(&self) -> &str {
        &self.id
    }

    pub fn revision(&self) -> &crate::profile::Revision {
        &self.install.revision
    }

    /// Seek a completed/unoccupied static building pose. Per request: <=32 slots,
    /// <=4096 engine ticks and <=32 MiB decoded/composited pixel plus source
    /// budgets inherited from the map sampler. No output history is retained.
    pub fn sample(
        &self,
        authored_health: i32,
        house_blackout: bool,
        tick: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<BuildingActivitySample> {
        ensure!(!cancelled(), "building activity sampling cancelled");
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(self.rules.reads_ares_way());
        let appearance = self
            .catalog
            .building_appearance(&self.id)
            .context("Missing Rules building appearance")?;
        let selected = appearance.select(authored_health);
        let art = self
            .catalog
            .art
            .get(&self.image)
            .context("Missing building ART")?;
        let mut selected_slots = Vec::new();
        for anim in &art.building_anims {
            ensure!(!cancelled(), "building activity sampling cancelled");
            let low_power = house_blackout && anim.native_slot == 19;
            let power = art
                .building_anim_power
                .get(usize::from(anim.native_slot))
                .context("Invalid building animation slot")?;
            if !(building::visible_at_rest(anim) || low_power)
                || (house_blackout && power.powered_special)
            {
                continue;
            }
            let variant = selected
                .damaged
                .then_some(anim.damaged_variant.as_ref())
                .flatten();
            let name = variant.map_or(anim.anim_type.as_str(), |v| v.anim_type.as_str());
            if low_power && name.is_empty() {
                continue;
            }

            selected_slots.push((anim.native_slot, name));
        }
        let names: Vec<_> = selected_slots.iter().map(|(_, name)| *name).collect();
        let batch = building_animation_clock::sample_building_animations(
            &self.rules,
            &names,
            tick,
            building_animation_clock::MAX_BUILDING_ANIMATION_TICKS,
            cancelled,
        )?;
        let mut frames = HashMap::new();
        let mut slots = Vec::with_capacity(batch.samples.len());
        for ((native_slot, _), sample) in selected_slots.into_iter().zip(batch.samples) {
            ensure!(
                frames.insert(native_slot, sample.drawable_frame).is_none(),
                "Duplicate building animation slot {native_slot}"
            );
            slots.push(BuildingActivitySlot {
                native_slot,
                sample,
            });
        }
        let pose = building::sample_activity_layers(
            &self.install,
            &self.catalog,
            &self.id,
            self.body_name.as_deref(),
            selected.body_frame,
            selected.damaged,
            house_blackout,
            &frames,
            &self.pictures,
            cancelled,
        )?;
        ensure!(!cancelled(), "building activity sampling cancelled");
        Ok(BuildingActivitySample {
            pose,
            tick,
            body_frame: selected.body_frame,
            damaged: selected.damaged,
            slots,
        })
    }
}

#[cfg(test)]
#[path = "building_activity_tests.rs"]
mod tests;
