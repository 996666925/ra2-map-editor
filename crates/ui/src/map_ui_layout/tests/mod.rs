//! Layout previews, hierarchy, validation, and lossless document edits.
use super::*;
use ra2_map_document::{document::MapDocument, source::SourceMap};

fn document() -> MapDocument {
    let bytes = ra2_map_document::new_map::NewMapOptions {
        width: 40,
        height: 25,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let source = SourceMap::parse("ui.map".into(), "test".into(), bytes)
        .unwrap()
        .0;
    MapDocument::new(source.edit_base.unwrap())
}

mod hierarchy;
mod preview;
mod serialization;
mod validation;
