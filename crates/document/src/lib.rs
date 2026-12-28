//! Authoritative map documents, raw INI, new-map generation and source parsing.
pub mod ai_triggers;
pub mod base_nodes;
pub mod bridge_layers;
pub mod campaign;
mod cell_text;
pub mod crate_settings;
pub(crate) mod derelicts;
pub mod digest;
pub mod document;
pub mod ini_edit;
pub mod lighting;
pub mod map_information;
pub mod map_settings;
pub mod mission;
pub mod new_map;
pub mod object_properties;
pub mod player_starts;
pub mod production_settings;
pub mod random_map;
pub mod raw_ini;
pub mod region;
pub mod room_options;
pub mod source;
pub mod startup_garrison;
pub mod startup_owner;
pub mod stitch;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub mod preview;
