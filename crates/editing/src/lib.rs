//! Map authoring state, interactive tools, and document edit coordination.
//!
//! This layer owns selection, gestures, edit transactions, and authoring controls.
//! It depends on shared presentation and scene services, never on application
//! windows, the workbench, or GPU viewport orchestration.
use ra2_map_document::{document, new_map};
use ra2_map_io::editor_io;
use ra2_map_scene::{camera, map};
use ra2_map_ui::{completion, form_edit, i18n, labels, ui_theme};

pub mod agent;
mod brush_direction;
pub mod editing;
pub mod flat_view;
pub mod framework_view;

pub use editing::{Editor, Tool};

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
