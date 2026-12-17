//! Editor UI and application orchestration. Lower layers never depend on this crate.
use ra2_map_assets::assets;
use ra2_map_document::{document, new_map};
use ra2_map_editing::{editing, flat_view};
use ra2_map_io::editor_io;
#[cfg(feature = "smoke-test")]
use ra2_map_render::gpu;
use ra2_map_render::{camera, terrain_gpu};
use ra2_map_scene::map;
use ra2_map_ui::{completion, form_edit, i18n, labels, map_ui_layout, ui_theme};

pub mod app;
#[cfg(feature = "smoke-test")]
#[path = "app/smoke_support/objects.rs"]
mod app_preview_objects_smoke;
mod asset_preview;
mod base_nodes_ui;
mod campaign_ui;
mod help;
mod map_boundary;
mod map_information_ui;
mod map_loader;
mod map_settings_ui;
mod map_view;
mod mission_overlay;
mod mission_ui;
mod resource_settings;
#[cfg(feature = "smoke-test")]
mod screen_capture;
mod update;
mod wasm_mission_ui;
mod workspace;

mod room_options_ui;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
