//! GLB bindings retained from the production VehicleType Rules owner.
use std::collections::BTreeMap;
use vera20k_core::rules::{object_type::ObjectCategory, ruleset::RuleSet};

#[derive(Clone, Debug)]
pub struct VehicleAppearance {
    pub image: String,
    pub art_section: String,
    pub model_file: String,
    pub model_size: i32,
    pub no_shadow: bool,
}

pub(crate) fn project(rules: &RuleSet) -> BTreeMap<String, VehicleAppearance> {
    rules
        .all_objects()
        .filter(|object| object.category == ObjectCategory::Vehicle)
        .filter_map(|object| {
            let loaded = rules.loaded_voxel_model(&object.id)?;
            let model = loaded.declared_model()?;
            Some((
                object.id.to_ascii_uppercase(),
                VehicleAppearance {
                    image: vera20k_core::rules::voxel_frame_catalog::voxel_image_id(
                        &object.id,
                        Some(rules),
                    ),
                    art_section: model.section.clone(),
                    model_file: model.decl.file.clone(),
                    model_size: model.decl.size,
                    no_shadow: object.no_shadow,
                },
            ))
        })
        .collect()
}

#[cfg(test)]
#[path = "vehicle_appearance_tests.rs"]
mod tests;
