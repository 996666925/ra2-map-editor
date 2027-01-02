//! CPU scene projection built from documents and decoded game assets.
pub mod bridge_tools;
pub mod camera;
pub mod cliff_authoring;
pub mod cliff_tools;
mod cliff_variants;
pub mod coastal_cliffs;
pub mod fill_tools;
pub mod flatten_tools;
pub mod height_tools;
pub mod ice_tools;
pub mod local_terrain;
pub mod map;
pub mod navigation;
pub mod placement;
pub mod radar;
pub mod random_map;
pub mod road_tools;
pub mod shore_tools;
pub mod terrain_catalog;
pub mod terrain_tools;

pub mod visual;

mod mission_catalog;
mod scene_changes;
#[cfg(test)]
mod tests;

pub mod work;

pub mod preview_camera;
