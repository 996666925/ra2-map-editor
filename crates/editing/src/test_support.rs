//! Synthetic authoring fixtures shared by tool and workbench regression tests.
use crate::{editing::Editor, map::MapScene};
use eframe::egui;
use ra2_map_document::test_support::document;
use ra2_map_io::editor_io::Done;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

pub fn terrain_scene() -> MapScene {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "stroke.map",
        "fixture".into(),
        crate::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap()
}

pub fn editor() -> (Editor, egui::Context, PathBuf) {
    static NEXT_ROOT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "yr-edit-worker-{}-{}-{}",
        std::process::id(),
        NEXT_ROOT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let ctx = egui::Context::default();
    let mut editor = Editor::new(ctx.clone(), root.clone()).unwrap();
    // The startup scan creates recovery/. Finish it before a short-lived
    // fixture can drop the editor and remove the root on another thread.
    match editor
        .io
        .results
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
    {
        Done::Scan(result) => assert!(result.unwrap().is_empty()),
        _ => panic!("expected initial recovery scan"),
    }
    match editor
        .io
        .results
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
    {
        Done::PlaytestScan(result) => assert!(result.unwrap().is_empty()),
        _ => panic!("expected initial playtest recovery scan"),
    }
    editor.set_playtest_recovery_status(false, None);
    editor.replace_document_for_test(Some(document()));
    editor.set_recovery_path_for_test(Some(root.join("recovery/current.yrrec")));
    (editor, ctx, root)
}

#[cfg(test)]
pub fn harness() -> egui_kittest::HarnessBuilder {
    let builder = egui_kittest::Harness::builder().with_context_setup(crate::ui_theme::install);
    #[cfg(feature = "ui-test-video")]
    let builder = builder.with_render_cursor(true);
    builder
}

/// Run a CPU-only UI frame, explicitly discarding texture uploads without a GPU.
#[cfg(test)]
pub fn run_ui(
    ctx: &egui::Context,
    input: egui::RawInput,
    add_contents: impl FnMut(&mut egui::Ui),
) -> egui::FullOutput {
    let mut output = ctx.run_ui(input, add_contents);
    output.textures_delta.clear();
    output
}
