//! Background save, backup, recovery and isolated VERA20k playtest services.
pub mod editor_io;

pub mod batch_validation;
pub mod campaign;
pub mod cli;
mod file_output;
pub mod map_asset_import;
pub(crate) mod map_input;
pub mod map_picture;
mod map_ui_art;
mod map_ui_text;
pub mod mission_project;
pub mod playtest;
pub mod playtest_output;
pub mod playtest_recovery;
pub mod playtest_runtime;
pub mod provenance;
pub mod publication;
pub mod ui_image_import;
pub mod wasm_mission;

/// Cancellable, memory-limited host for trusted resource-preview workers.
pub mod preview_process;

/// Typed worker-owned client for isolated native building animation snapshots.
pub mod building_activity_process;

/// Typed bounded process client for raw WebP Picture pairs.
pub mod picture_process;
pub mod prepared_export;
pub mod prepared_hd_preview;
pub mod prepared_playtest;
pub mod prepared_resources;
pub mod prepared_save;

pub mod mission_library;
