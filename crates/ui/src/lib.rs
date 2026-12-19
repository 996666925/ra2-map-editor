//! Shared editor presentation and map-owned interface authoring.
//!
//! This crate owns localization, visual styling, shared form controls, and
//! map interface layout drafts/previews.
//! The application owns document history, saving, navigation, and playtesting.
//! It must not depend on `ra2-map-app`.

pub use ra2_map_i18n::tr;

pub mod background;
pub mod completion;
pub mod form_edit;
pub mod i18n;
pub mod labels;
pub mod map_ui_layout;
pub mod ui_theme;

#[cfg(test)]
mod test_support;
