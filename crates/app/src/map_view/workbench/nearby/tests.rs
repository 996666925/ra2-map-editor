use super::*;
use crate::test_support::{map_loader_fixture, map_view};
use egui_kittest::kittest::Queryable as _;
use std::fs;

fn setup(ctx: &egui::Context) {
    theme::install(ctx);
    ctx.add_font_provider(Arc::new(
        egui_system_font_provider::SystemFontProvider::new(),
    ));
}

fn write_map(folder: &Path) -> PathBuf {
    let map = folder.join("测试.yrm");
    fs::write(
        &map,
        crate::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();
    map
}

fn settle(view: &mut MapView, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while view.loading
        || view.editor.refresh
        || view
            .workbench
            .nearby
            .as_ref()
            .is_some_and(|s| s.worker.is_some())
    {
        view.poll(ctx);
        assert!(Instant::now() < deadline, "Map or folder worker timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(view.error.is_none(), "{:?}", view.error);
    assert!(!view.resource_committing);
}

#[test]
fn prompt_is_optional_and_manual_review_does_not_apply_files_on_escape() {
    let fixture = map_loader_fixture();
    let folder = tempfile::tempdir().unwrap();
    let map = write_map(folder.path());
    fs::write(folder.path().join("unit.shp"), b"sprite").unwrap();
    fs::write(folder.path().join("preview.png"), b"preview").unwrap();
    fs::write(folder.path().join("extra.mix"), [0u8; 10]).unwrap();
    fs::write(folder.path().join("artmd.ini"), b"[Extra]\n").unwrap();
    let (mut view, root) = map_view();
    let ctx = egui::Context::default();
    view.open_now(fixture.0.clone(), map.display().to_string());
    settle(&mut view, &ctx);
    let state = view.workbench.nearby.as_ref().unwrap();
    assert!(!state.review);
    assert!(!view.editing_blocked());
    assert_eq!(state.choices.len(), 4);
    let selected = state.selected();
    assert_eq!(selected.len(), 1);
    assert!(selected[0].candidate.path.ends_with("unit.shp"));

    let mut game = fixture.0.display().to_string();
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_size([1024., 720.])
        .build_ui_state(
            move |ui, view| {
                view.settings_dialogs(ui.ctx(), &mut game);
                view.nearby_assets_prompt(ui);
            },
            view,
        );
    harness.run();
    harness.get_by_label(tr!(map.nearby_ignore)).click();
    harness.run();
    assert!(harness.state().workbench.nearby.is_none());
    harness.state_mut().show_project_settings();
    harness.run();
    harness.get_by_label(tr!(map.nearby_scan)).click();
    harness.step();
    settle(harness.state_mut(), &ctx);
    harness.run();
    assert!(harness.state().nearby_dialog_open());
    harness.get_by_label(tr!(map.nearby_none)).click();
    harness.run();
    assert!(
        harness
            .state()
            .workbench
            .nearby
            .as_ref()
            .unwrap()
            .selected()
            .is_empty()
    );
    harness.get_by_label("artmd.ini").click();
    harness.run();
    assert_eq!(
        harness
            .state()
            .workbench
            .nearby
            .as_ref()
            .unwrap()
            .selected()[0]
            .ini,
        Some(("art".to_owned(), false))
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(!harness.state().nearby_dialog_open());
    assert!(harness.state().workbench.settings);
    assert!(!MapResources::sidecar(&map).exists());
    assert!(!folder.path().join("测试.yrm.assets").exists());
    drop(harness);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn import_refreshes_the_open_document_and_reopens_without_prompting() {
    let fixture = map_loader_fixture();
    fs::write(fixture.0.join("ares.mix"), [0u8; 10]).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let map = write_map(folder.path());
    let disk = fs::read(&map).unwrap();
    fs::write(folder.path().join("unit.hva"), b"custom").unwrap();
    fs::write(folder.path().join("unused.png"), b"other map").unwrap();
    fs::write(folder.path().join("notes.txt"), b"private").unwrap();
    let (mut view, root) = map_view();
    let ctx = egui::Context::default();
    view.open_now(fixture.0.clone(), map.display().to_string());
    settle(&mut view, &ctx);
    assert!(
        view.workbench
            .nearby
            .as_ref()
            .unwrap()
            .discovery
            .enables_ares
    );
    let before = view.scene.as_ref().unwrap().revision.id();
    let doc = view.editor.document_mut_for_test().unwrap();
    assert!(!doc.snapshot().base.reads_ares);
    doc.set_ini("Events", "TRIGGER", Some(b"1,13,0,2".to_vec()))
        .unwrap();
    doc.commit("event");
    let edit = doc.snapshot().bytes().unwrap();
    let id = doc.id;
    let undo = doc.history_token(false).unwrap();
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_size([900., 600.])
        .build_ui_state(
            |ui, view| {
                view.settings_dialogs(ui.ctx(), &mut String::new());
                view.nearby_assets_prompt(ui);
            },
            view,
        );
    harness.run();
    harness.get_by_label(tr!(map.nearby_review)).click();
    harness.run();
    assert!(harness.state().editing_blocked());
    harness.state_mut().editor.request_save(false);
    harness.state_mut().finish_save(&ctx);
    assert!(!harness.state().editor.saving);
    harness.get_by_label(tr!(map.nearby_start)).click();
    harness.step();
    assert!(harness.state().resource_committing);
    let view = harness.state_mut();
    settle(view, &ctx);
    assert!(
        view.workbench.nearby.is_none(),
        "{:?}",
        view.workbench
            .nearby
            .as_ref()
            .and_then(|s| s.error.as_ref())
    );
    assert!(view.editor.dirty());
    let doc = view.editor.document().unwrap();
    assert_eq!(doc.id, id);
    assert_eq!(doc.snapshot().bytes().unwrap(), edit);
    assert_eq!(doc.history_token(false), Some(undo));
    assert_ne!(view.scene.as_ref().unwrap().revision.id(), before);
    assert!(!view.scene.as_ref().unwrap().source.reads_ares);
    let config = MapResources::read(&map).unwrap().unwrap();
    assert_eq!(config.ares, AresMode::Off);
    assert_eq!(view.preview_resources.as_ref(), Some(&config));
    assert_eq!(
        fs::read(folder.path().join("测试.yrm.assets/local/unit.hva")).unwrap(),
        b"custom"
    );
    assert_eq!(fs::read(&map).unwrap(), disk);
    let zip_path = folder.path().join("release.zip");
    ra2_map_io::publication::Publisher::default()
        .publish_zip(doc.snapshot(), &fixture.0, Some(&map), &zip_path)
        .unwrap();
    let mut zip = zip::ZipArchive::new(fs::File::open(zip_path).unwrap()).unwrap();
    assert_eq!(zip.len(), 2);
    assert!(zip.by_name("测试.yrm").is_ok());
    assert!(zip.by_name("unit.hva").is_ok());
    view.editor.history(false, view.scene.as_ref().unwrap());
    settle(view, &ctx);
    assert!(!view.editor.dirty());
    fs::write(folder.path().join("new.hva"), b"second").unwrap();
    view.open_now(fixture.0.clone(), map.display().to_string());
    settle(view, &ctx);
    assert_eq!(view.preview_resources, Some(config));
    assert!(view.workbench.nearby.is_none());
    view.discover_nearby(&ctx, true);
    settle(view, &ctx);
    let manual = view.workbench.nearby.as_ref().unwrap().selected();
    assert_eq!(manual.len(), 1);
    assert!(manual[0].candidate.path.ends_with("new.hva"));
    drop(harness);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn switching_maps_drops_suggestions_and_generic_media_is_manual_only() {
    let fixture = map_loader_fixture();
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let one = write_map(first.path());
    let two = write_map(second.path());
    fs::write(first.path().join("unit.hva"), b"unit").unwrap();
    fs::write(second.path().join("cover.png"), b"cover").unwrap();
    let (mut view, root) = map_view();
    let ctx = egui::Context::default();
    view.open_now(fixture.0.clone(), one.display().to_string());
    settle(&mut view, &ctx);
    let cancelled = view.workbench.nearby.as_ref().unwrap().cancelled.clone();
    view.open_now(fixture.0.clone(), two.display().to_string());
    settle(&mut view, &ctx);
    assert!(cancelled.load(Ordering::Relaxed));
    assert!(view.workbench.nearby.is_none());
    view.discover_nearby(&ctx, true);
    settle(&mut view, &ctx);
    let state = view.workbench.nearby.as_ref().unwrap();
    assert_eq!(state.map, two);
    assert_eq!(state.choices.len(), 1);
    assert!(state.selected().is_empty());
    assert!(state.discovery.candidates[0].path.ends_with("cover.png"));
    drop(view);
    fs::remove_dir_all(root).unwrap();
}
