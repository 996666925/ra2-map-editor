//! YR installation resources, decoded assets and authoring catalogs.
pub mod assets;
pub mod catalog;
mod chinese;
pub mod desert_bridge;
pub mod framework;
pub mod map_resources;
pub mod map_sprites;
pub mod radar;
mod resource_config;
pub mod resource_view;
pub mod sprites;
pub mod terrain_library;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub mod mission_resources;

pub mod profile;

pub mod ui_art;
