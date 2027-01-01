//! YR installation resources, decoded assets and authoring catalogs.
pub mod assets;
pub mod building_activity;
pub mod building_activity_worker;
pub mod building_animation_clock;
pub mod building_appearance;
pub mod catalog;
mod chinese;
pub mod desert_bridge;
pub mod framework;
pub mod infantry_appearance;
pub mod map_asset_discovery;
pub mod map_resources;
pub mod map_sprites;
#[path = "sprites_picture_png.rs"]
mod picture_input;
pub mod radar;
mod resource_config;
pub mod resource_view;
pub mod scenario_cache;
pub mod sprites;
pub mod terrain_library;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub mod mission_resources;

pub mod profile;

pub mod ui_art;

pub mod preview;

pub mod vehicle_appearance;
