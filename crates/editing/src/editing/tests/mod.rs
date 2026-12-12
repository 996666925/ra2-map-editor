//! Editor transactions, previews, resources, and persistence.
use super::*;
use crate::test_support::{editor, terrain_scene};
use ra2_map_document::test_support::fixture;

fn poll_until(editor: &mut Editor, ctx: &egui::Context, condition: impl Fn(&Editor) -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        editor.poll(ctx);
        if condition(editor) {
            break;
        }
        assert!(Instant::now() < until, "worker timeout: {}", editor.status);
        std::thread::sleep(Duration::from_millis(2));
    }
}

mod brush_strokes;
mod document_session;
mod library;
mod object_moves;
mod persistence;
mod previews;
mod symmetry;

mod waypoints;
