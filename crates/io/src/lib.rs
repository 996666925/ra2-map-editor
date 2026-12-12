//! Background save, backup, recovery and isolated VERA20k playtest services.
pub mod editor_io;

pub mod campaign;
pub mod cli;
pub mod map_picture;
pub mod mission_project;
pub mod playtest;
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
