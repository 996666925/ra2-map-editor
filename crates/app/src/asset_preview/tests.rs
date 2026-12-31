use super::*;
use egui_kittest::{
    Harness,
    kittest::{NodeT as _, Queryable as _},
};

fn source(directory: PathBuf) -> PreviewSource {
    PreviewSource {
        directory,
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: "revision-1".into(),
    }
}

fn browser(ctx: &egui::Context) -> Browser {
    let mut browser = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
    browser.preferences.map_source = false;
    browser
}

fn display(ctx: &egui::Context, browser: &mut Browser) {
    let info = ra2_map_assets::assets::AssetInfo {
        name: "test.shp".into(),
        source: "synthetic.mix".into(),
        palette: "unittem.pal".into(),
        palette_source: "synthetic.mix".into(),
        index: 0,
        count: 3,
        offset: [1, 2],
        width: 2,
        height: 1,
    };
    let image = Arc::new(DecodedImage {
        model_remap_gain: None,
        info,
        indices: vec![1, 0],
        rgba: vec![255, 0, 0, 255, 0, 0, 0, 0],
    });
    let texture = ctx.load_texture(
        "preview-test",
        egui::ColorImage::from_rgba_unmultiplied([2, 1], &image.rgba),
        egui::TextureOptions::NEAREST,
    );
    browser.displayed = Some(Displayed {
        image,
        texture,
        canvas: [4, 4],
        metadata: PreviewMetadata {
            resolved_name: "test.shp".into(),
            frame_duration_ms: None,
            view_note: "".into(),
            name: "test.shp".into(),
            kind: AssetKind::Shp,
            source: "synthetic.mix".into(),
            palette: "unittem.pal".into(),
            palette_source: "synthetic.mix".into(),
            index: 0,
            count: 3,
            available_indices: vec![0, 1, 2],
            actual_size: [2, 1],
            canvas_size: [4, 4],
            offset: [1, 2],
            empty: false,
        },
    });
    browser.selection = Some(PreviewSelection {
        name: "test.shp".into(),
        kind: AssetKind::Shp,
        index: 0,
        palette: PaletteSelection::Unit,
        options: Default::default(),
    });
}

#[test]
fn sparse_navigation_never_requests_holes_and_wraps_only_for_playback() {
    let available = [1, 3, 8];
    assert_eq!(neighbor(&available, 1, -1, false), None);
    assert_eq!(neighbor(&available, 1, 1, false), Some(3));
    assert_eq!(neighbor(&available, 8, 1, false), None);
    assert_eq!(neighbor(&available, 8, 1, true), Some(1));
    assert_eq!(neighbor(&available, 1, -1, true), Some(8));
    assert_eq!(nearest_index(&available, 7), 8);
    assert_eq!(nearest_index(&available, 2), 1);
    assert_eq!(neighbor(&[0], 0, 1, true), None);
}

#[test]
fn filenames_filters_and_exports_are_not_case_sensitive_or_path_sensitive() {
    assert_eq!(kind_for_name("CLEAR01.TEM"), Some(AssetKind::Tmp));
    assert_eq!(kind_for_name("BUILDING.SHP"), Some(AssetKind::Shp));
    assert_eq!(kind_for_name("snow.PAL"), Some(AssetKind::Palette));
    assert_eq!(kind_for_name("rules.ini"), None);
    let entry = preview::CatalogEntry {
        name: "clear01.tem".into(),
        kind: AssetKind::Tmp,
        source: CatalogSource::Loose,
    };
    let mut filters = library::Filters {
        search: " CLEAR 01 ".into(),
        kind: Some(AssetKind::Tmp),
        source: None,
    };
    let entries = [entry];
    assert_eq!(filters.matching_rows(&entries).next(), Some(0));
    filters.kind = Some(AssetKind::Shp);
    assert_eq!(filters.matching_rows(&entries).next(), None);
}

#[test]
fn switching_sources_clears_committed_image_and_frame_state_immediately() {
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    display(&ctx, &mut browser);
    browser.playing = true;
    browser.error = Some("old failure".into());
    browser.mount(source(PathBuf::from("does-not-exist-test-only")), false);
    assert!(browser.displayed.is_none());
    assert!(browser.selection.is_none());
    assert!(!browser.playing);
    assert!(browser.error.is_none());
    assert!(browser.request_id.is_some());
}

#[test]
fn switching_libraries_revokes_requests_and_resets_shared_preview_state() {
    let ctx = egui::Context::default();
    for suspend in [false, true] {
        let mut browser = browser(&ctx);
        browser.source = Some(source("fixture".into()));
        display(&ctx, &mut browser);
        browser.frame(1);
        let id = browser.request_id.unwrap();
        if suspend {
            browser.hide();
            assert!(browser.suspended_request.is_some());
        }
        browser.pending_image_metadata = Some(browser.displayed.as_ref().unwrap().metadata.clone());
        browser.native3d.enabled = true;
        browser.native_context.enabled = true;
        browser.playing = true;
        browser.error = Some("old error".into());
        browser.notice = Some("old notice".into());
        browser.export_status = Some("old export".into());
        browser.pending_export3d = Some("old.png".into());
        browser.canvas_rect = Some(egui::Rect::ZERO);
        browser.list_rect = Some(egui::Rect::ZERO);
        browser.camera.one_to_one(1.);
        browser.camera.pan(egui::vec2(20., 15.));

        browser.enter_object_mode();
        assert!(matches!(browser.mode, PreviewMode::Infantry(_)));
        assert!(browser.selection.is_none());
        assert!(browser.displayed.is_none());
        assert!(browser.pending_image_metadata.is_none());
        assert!(browser.request_id.is_none());
        assert!(browser.pending_request.is_none());
        assert!(browser.suspended_request.is_none());
        assert!(!browser.native3d.enabled && !browser.native_context.enabled);
        assert!(!browser.playing);
        assert!(browser.error.is_none() && browser.notice.is_none());
        assert!(browser.export_status.is_none() && browser.pending_export3d.is_none());
        assert!(browser.canvas_rect.is_none() && browser.list_rect.is_none());
        let viewport = egui::vec2(320., 200.);
        let image = egui::vec2(50., 50.);
        assert_eq!(
            browser.camera.view(viewport, image),
            camera::Camera::default().view(viewport, image)
        );
        let catalog = Arc::new(PreviewCatalog::default());
        assert!(!browser.accepts(&preview::PreviewResponse {
            id,
            source: browser.source.clone().unwrap(),
            catalog: Ok(catalog.clone()),
            result: Ok(PreviewOutput::Catalog(catalog)),
        }));
    }
}

#[test]
fn direct_mode_changes_and_catalog_reload_leave_one_active_library() {
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    browser.enter_placed_mode(&ctx).unwrap();
    assert!(matches!(browser.mode, PreviewMode::Placed(_)));
    browser.enter_vehicle_mode();
    assert!(matches!(browser.mode, PreviewMode::Vehicle(_)));
    browser.enter_aircraft_mode();
    assert!(matches!(browser.mode, PreviewMode::Aircraft(_)));
    browser.export_status = Some("aircraft export".into());
    browser.canvas_rect = Some(egui::Rect::ZERO);
    browser.mount(source("different-install".into()), false);
    assert!(matches!(browser.mode, PreviewMode::Files));
    assert!(browser.canvas_rect.is_none() && browser.export_status.is_none());
    assert!(matches!(
        browser.pending_request.as_ref().map(|r| &r.action),
        Some(PreviewAction::Catalog)
    ));
}

#[test]
fn mismatched_context_response_cannot_publish_pixels_or_catalog() {
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    let original = source(PathBuf::from("fixture"));
    browser.source = Some(original.clone());
    browser.request_id = Some(42);
    let response = preview::PreviewResponse {
        id: 42,
        source: original.clone(),
        catalog: Ok(Arc::new(PreviewCatalog::default())),
        result: Ok(PreviewOutput::Catalog(Arc::new(PreviewCatalog::default()))),
    };
    assert!(browser.accepts(&response));
    browser.source.as_mut().unwrap().revision = "revision-2".into();
    assert!(!browser.accepts(&response));
    browser.source = Some(original);
    browser.request_id = Some(43);
    assert!(!browser.accepts(&response));
    assert!(browser.catalog.is_none());
    assert!(browser.displayed.is_none());
}

struct UiState {
    browser: Browser,
    directory: String,
}
fn harness(size: [f32; 2], count: usize) -> Harness<'static, UiState> {
    Harness::builder()
        .with_size(size)
        .with_accessibility_check(false)
        .with_max_steps(24)
        .with_context_setup(|ctx| {
            theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(
            |ui, state| {
                egui::Panel::top("test-brand")
                    .exact_size(50.)
                    .show(ui, |ui| {
                        ui.label("Editor");
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::new())
                    .show(ui, |ui| state.browser.show(ui, &mut state.directory, None));
            },
            {
                let ctx = egui::Context::default();
                let mut browser = browser(&ctx);
                browser.source = Some(source(PathBuf::from("fixture")));
                browser.accept_catalog(Ok(Arc::new(PreviewCatalog {
                    entries: (0..count)
                        .map(|i| preview::CatalogEntry {
                            name: format!("unit{i:05}.shp"),
                            source: CatalogSource::Loose,
                            kind: AssetKind::Shp,
                        })
                        .collect(),
                    ..Default::default()
                })));
                // A texture created in a different context would not render in GPU
                // tests; these layout tests inspect only widget geometry.
                display(&ctx, &mut browser);
                UiState {
                    browser,
                    directory: "fixture".into(),
                }
            },
        )
}

#[test]
fn empty_browser_offers_sources_without_inactive_file_controls() {
    let mut h = harness([900., 600.], 0);
    h.state_mut().browser.unmount();
    h.state_mut().directory.clear();
    h.run();
    for label in [tr!(preview.choose_directory), tr!(preview.open_mix)] {
        let action = h.get_by_role_and_label(egui::accesskit::Role::Button, label);
        assert!(!action.accesskit_node().is_disabled());
        assert!(h.ctx.content_rect().contains_rect(action.rect()));
    }
    assert!(h.query_by_label(tr!(preview.search_filenames)).is_none());
    assert!(h.query_by_label(tr!(common.preview_settings)).is_none());
}

#[test]
fn file_search_and_filters_stay_aligned_when_the_result_count_changes() {
    use egui::accesskit::Role;
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let mut h = harness([900., 600.], 100);
        h.run();
        let search = tr!(preview.search_filenames);
        let input = h.get_by_role_and_label(Role::TextInput, search);
        let original = input.rect();
        let kind = h
            .get_by_role_and_label(Role::ComboBox, tr!(common.type_label))
            .rect();
        let source = h
            .get_by_role_and_label(Role::ComboBox, tr!(preview.mix_source))
            .rect();
        assert_eq!(kind.top(), source.top());
        assert!(kind.right() < source.left());
        assert!((original.left() - kind.left()).abs() < 1.);
        assert!((original.right() - source.right()).abs() < 1.);
        let modes = h.get_by_label(tr!(preview.file_preview)).rect();
        let settings = h.get_by_label(tr!(preview.display_settings)).rect();
        assert_eq!(modes.center().y, settings.center().y);
        input.click();
        h.run();
        h.get_by_role_and_label(Role::TextInput, search)
            .type_text("unit0001");
        h.run();
        assert_eq!(h.state().browser.filtered.len(), 10);
        assert_eq!(
            h.get_by_role_and_label(Role::TextInput, search).rect(),
            original
        );
        h.get_by_label(tr!(preview.reset_filters)).click();
        h.run();
        assert_eq!(h.state().browser.filtered.len(), 100);
        assert_eq!(
            h.get_by_role_and_label(Role::TextInput, search).rect(),
            original
        );
    }
}

#[test]
fn resource_browser_keeps_controls_and_canvas_usable_at_native_minimum_size() {
    for size in [[900., 600.], [1280., 800.]] {
        let mut harness = harness(size, 50_000);
        harness.run();
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
        for label in [
            tr!(preview.open_asset),
            tr!(common.previous_frame),
            tr!(common.next_frame),
            tr!(common.play),
            tr!(common.fit_view),
            tr!(common.export_png),
        ] {
            let rect = harness.get_by_label(label).rect();
            assert!(bounds.contains_rect(rect), "{label}: {rect:?}");
        }
        let canvas = harness.state().browser.canvas_rect.unwrap();
        assert!(
            canvas.width() >= 300. && canvas.height() >= 160.,
            "{size:?}: {canvas:?}"
        );
        assert!(bounds.contains_rect(canvas));
        let list = harness.state().browser.list_rect.unwrap();
        assert!(list.height() >= 100., "{size:?}: list {list:?}");
        // Virtualized directory produces only a viewport's worth of buttons,
        // not fifty thousand widgets every frame.
        assert_eq!(harness.state().browser.filtered.len(), 50_000);
        assert!(harness.query_by_label("unit49999.shp").is_none());
    }
}

#[test]
fn explicit_mix_opens_and_previews_a_member_without_a_game_directory() {
    use vera20k_core::assets::mix_archive::test_support::make_new_format_mix_bytes;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("art.mix");
    let child = make_new_format_mix_bytes(&[("unnamed.pal", &[1; 768])]);
    let bytes = make_new_format_mix_bytes(&[
        ("child.mix", &child),
        ("local mix database.dat", b"child.mix\0"),
    ]);
    std::fs::write(&path, bytes).unwrap();
    let mut h = harness([900., 600.], 0);
    h.state_mut().browser.source = None;
    h.state_mut().browser.open_mix_file(path.clone());
    let wait = |h: &mut Harness<'_, UiState>| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while h.state().browser.request_id.is_some() {
            h.step();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(3));
        }
        h.run();
        assert!(
            h.state().browser.error.is_none(),
            "{:?}",
            h.state().browser.error
        );
    };
    wait(&mut h);
    finish_thumbnails(&mut h);
    let browser = &h.state().browser;
    let key = path.to_string_lossy();
    let entries = &browser.catalog.as_ref().unwrap().mixes[key.as_ref()];
    assert_eq!(browser.filtered, [0]);
    assert!(entries[0].name.starts_with('#'));
    assert!(matches!(
        browser.thumbnails.get(browser.filters.archive(), 0),
        Some(Some(_))
    ));
    assert!(browser.displayed.is_none());
    h.get_by_label(&entries[0].name).click();
    wait(&mut h);
    let displayed = h.state().browser.displayed.as_ref().unwrap();
    assert_eq!(displayed.metadata.source, format!("{key} -> child.mix"));
    assert_eq!(displayed.metadata.kind, AssetKind::Palette);
    h.get_by_label(tr!(preview.reset_filters)).click();
    h.run();
    assert_eq!(h.state().browser.filtered, [0]);
    assert!(h.state().browser.displayed.is_some());
}

#[test]
fn mix_filter_combines_with_search_and_kind_and_keeps_the_preview() {
    let mut h = harness([900., 600.], 0);
    let mix = CatalogSource::Mix("ra2.mix -> local.mix".into());
    let other = CatalogSource::Mix("cachemd.mix".into());
    let browser = &mut h.state_mut().browser;
    browser.accept_catalog(Ok(Arc::new(PreviewCatalog {
        entries: [
            ("gi.pal", mix.clone()),
            ("gi.shp", mix.clone()),
            ("gi2.shp", other.clone()),
            ("gi3.shp", CatalogSource::Loose),
            ("unit.shp", mix.clone()),
        ]
        .into_iter()
        .map(|(name, source)| preview::CatalogEntry {
            name: name.into(),
            kind: kind_for_name(name).unwrap(),
            source,
        })
        .collect(),
        ..Default::default()
    })));
    assert_eq!(browser.source_counts[&mix], 3);
    let image = browser.displayed.as_ref().unwrap().image.clone();
    browser.filters.search = "GI".into();
    browser.filters.kind = Some(AssetKind::Shp);
    h.run();
    assert_eq!(h.state().browser.filtered, [1, 2, 3]);
    h.state_mut().browser.keyboard_row = Some(2);
    for (label, index) in [
        ("ra2.mix -> local.mix", 1),
        ("cachemd.mix", 2),
        (tr!(preview.loose_files), 3),
    ] {
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, tr!(preview.mix_source))
            .click();
        h.run();
        h.get_by_label(label).click();
        h.run();
        let browser = &h.state().browser;
        assert_eq!(browser.filtered, [index]);
        assert!(browser.keyboard_row.is_none());
        assert!(browser.request_id.is_none());
        assert!(Arc::ptr_eq(
            &image,
            &browser.displayed.as_ref().unwrap().image
        ));
    }
    h.state_mut().browser.filters.kind = Some(AssetKind::Palette);
    h.run();
    h.get_by_label(tr!(common.no_matching_resources));
    h.get_by_label(tr!(preview.reset_mix_filter)).click();
    h.run();
    assert_eq!(h.state().browser.filtered, [0]);
    h.get_by_label(tr!(preview.reset_filters)).click();
    h.run();
    assert_eq!(h.state().browser.filtered.len(), 5);
    h.state_mut().browser.filters.source = Some(other);
    h.run();
    h.state_mut()
        .browser
        .accept_catalog(Ok(Arc::new(PreviewCatalog::default())));
    h.run();
    assert!(h.state().browser.filters.source.is_none());
    assert!(h.state().browser.source_counts.is_empty());
}

#[test]
fn library_search_keyboard_moves_and_opens_the_filtered_selection() {
    let mut harness = harness([900., 600.], 100);
    harness.state_mut().browser.filters.search = "unit0001".into();
    harness.run();
    harness
        .get_by_role_and_label(
            egui::accesskit::Role::TextInput,
            tr!(preview.search_filenames),
        )
        .click();
    harness.run();
    assert_eq!(harness.state().browser.filtered.len(), 10);
    harness.key_press(egui::Key::ArrowDown);
    harness.run();
    harness.key_press(egui::Key::ArrowDown);
    harness.run();
    assert_eq!(harness.state().browser.keyboard_row, Some(1));
    assert_eq!(
        harness.state().browser.selection.as_ref().unwrap().name,
        "test.shp"
    );
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(
        harness.state().browser.selection.as_ref().unwrap().name,
        "unit00011.shp"
    );
}

#[test]
fn empty_search_is_recoverable_and_does_not_change_committed_preview() {
    let mut harness = harness([900., 600.], 100);
    harness.state_mut().browser.filters.search = "not-a-real-file".into();
    harness.run();
    harness.get_by_label(tr!(common.no_matching_resources));
    harness.get_by_label(tr!(common.clear_search)).click();
    harness.run();
    assert!(harness.state().browser.filters.search.is_empty());
    assert_eq!(harness.state().browser.filtered.len(), 100);
    assert_eq!(
        harness
            .state()
            .browser
            .displayed
            .as_ref()
            .unwrap()
            .metadata
            .name,
        "test.shp"
    );
}

#[test]
fn leaving_map_source_revokes_map_overrides_before_falling_back() {
    let mut harness = harness([900., 600.], 100);
    let browser = &mut harness.state_mut().browser;
    browser.preferences.map_source = true;
    let mut map_source = source(PathBuf::from("old-map-install"));
    map_source.resources = Some(Default::default());
    browser.followed_map = Some(map_source.clone());
    browser.source = Some(map_source);
    browser.playing = true;
    harness.run();
    let browser = &harness.state().browser;
    let source = browser.source.as_ref().unwrap();
    assert_eq!(source.directory, PathBuf::from("fixture"));
    assert!(source.resources.is_none());
    assert!(source.revision.is_empty());
    assert!(browser.displayed.is_none());
    assert!(!browser.playing);
}

#[test]
fn opening_a_manual_frame_works_even_without_a_decodable_first_frame() {
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    browser.source = Some(source(PathBuf::from("fixture")));
    browser.select_at("test.shp".into(), AssetKind::Shp, 17);
    assert_eq!(browser.selection.as_ref().unwrap().index, 17);
    assert!(browser.displayed.is_none());
    assert!(browser.request_id.is_some());
}

#[test]
fn english_minimum_size_and_expanded_errors_keep_canvas_inside_window() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let mut harness = harness([900., 600.], 100);
    harness.run();
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 600.));
    for label in [
        tr!(preview.open_asset),
        tr!(common.play),
        tr!(common.export_png),
    ] {
        assert!(bounds.contains_rect(harness.get_by_label(label).rect()));
    }
    let browser = &mut harness.state_mut().browser;
    browser.error = Some("Long decoder diagnostic\n".repeat(30));
    browser.displayed.as_mut().unwrap().metadata.source = "archive -> path/".repeat(50);
    harness.run();
    harness.get_by_label(tr!(common.source_palette)).click();
    harness.run();
    let canvas = harness.state().browser.canvas_rect.unwrap();
    assert!(canvas.height() >= 110., "{canvas:?}");
    assert!(bounds.contains_rect(canvas), "{canvas:?}");
    assert!(harness.state().browser.error.is_some());
}

#[test]
fn selecting_empty_independent_directory_revokes_previous_map_and_pending_work() {
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    display(&ctx, &mut browser);
    browser.source = Some(source(PathBuf::from("old-map-install")));
    browser.followed_map = browser.source.clone();
    browser.catalog = Some(Arc::new(PreviewCatalog::default()));
    browser.request_id = Some(42);
    browser.playing = true;
    browser.preferences.map_source = false;
    browser.apply_source_mode("  ", None);
    assert!(browser.source.is_none());
    assert!(browser.followed_map.is_none());
    assert!(browser.catalog.is_none());
    assert!(browser.displayed.is_none());
    assert!(browser.selection.is_none());
    assert!(browser.request_id.is_none());
    assert!(!browser.playing);
}

#[test]
fn sha_uses_mouse_palette_while_explicit_palette_always_wins() {
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    assert_eq!(kind_for_name("MOUSE.SHA"), Some(AssetKind::Shp));
    assert_eq!(
        browser.palette(AssetKind::Shp, "MOUSE.SHA"),
        PaletteSelection::Named("mousepal.pal".into())
    );
    assert_eq!(
        browser.palette(AssetKind::Shp, "gi.shp"),
        PaletteSelection::Unit
    );
    assert_eq!(
        browser.palette(AssetKind::Shp, "buildngz.sha"),
        PaletteSelection::Unit
    );
    assert_eq!(
        browser.palette(AssetKind::Shp, "nested\\MOUSE.SHA"),
        PaletteSelection::Named("mousepal.pal".into())
    );
    assert_eq!(
        browser.palette(AssetKind::Tmp, "clear01.tem"),
        PaletteSelection::Iso
    );
    browser.preferences.palette = " custom.pal ".into();
    assert_eq!(
        browser.palette(AssetKind::Shp, "mouse.sha"),
        PaletteSelection::Named("custom.pal".into())
    );
}

#[test]
fn unsupported_names_revoke_pixels_playback_and_inflight_identity() {
    let ctx = egui::Context::default();
    for name in ["file.vqa", "file.wma", "no-extension", "file.ogg"] {
        let mut browser = browser(&ctx);
        browser.source = Some(source(PathBuf::from("fixture")));
        display(&ctx, &mut browser);
        browser.request_id = Some(99);
        browser.playing = true;
        browser.error = Some("old decoding failure".into());
        browser.open_name(name.into(), 7);
        assert_eq!(browser.preferences.name, name);
        assert!(browser.request_id.is_none());
        assert!(browser.selection.is_none());
        assert!(browser.displayed.is_none());
        assert!(!browser.playing);
        assert!(browser.error.is_none());
        assert!(browser.notice.is_some());
        if let Some(format) = preview::format_for_name(name) {
            assert!(browser.notice.as_ref().unwrap().contains(format.label));
        }
    }
}

#[test]
fn supported_manual_selection_clears_old_format_notice() {
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    browser.source = Some(source(PathBuf::from("fixture")));
    browser.open_name("unsupported.ogg".into(), 0);
    assert!(browser.notice.is_some());
    browser.open_name("MOUSE.SHA".into(), 17);
    let selection = browser.selection.as_ref().unwrap();
    assert_eq!(selection.kind, AssetKind::Shp);
    assert_eq!(selection.index, 17);
    assert_eq!(
        selection.palette,
        PaletteSelection::Named("mousepal.pal".into())
    );
    assert!(browser.notice.is_none());
    assert!(browser.request_id.is_some());
}

#[test]
fn capability_menu_only_exposes_game_resource_previews() {
    let mut harness = harness([900., 600.], 100);
    harness.run();
    assert!(harness.query_by_label("地图文档").is_none());
    assert!(harness.query_by_label("归档索引").is_none());
    harness.get_by_label(tr!(preview.resource_tools)).click();
    harness.run();
    harness.get_by_label(tr!(preview.format_support)).click();
    harness.run();
    harness.get_by_label("GLB");
    harness.get_by_label("VXL");
    assert_eq!(
        preview::format_for_name("model.glb").unwrap().preview_kind,
        Some(AssetKind::Model)
    );
    for name in [
        "dialog.csf",
        "rules.ini",
        "subtitlemd.txt",
        "ra2md.mix",
        "map.yrm",
        "rules.wasm",
        "game.fnt",
        "tank.hva",
        "voxels.vpl",
    ] {
        assert!(
            preview::format_for_name(name).is_none(),
            "data preview exposed: {name}"
        );
    }
    for label in ["CSF", "INI", "TXT", "MIX", "FNT", "HVA", "VPL", "Wasm"] {
        assert!(
            harness.query_by_label(label).is_none(),
            "data format exposed: {label}"
        );
    }
    assert!(harness.state().browser.displayed.is_some());
}

#[test]
fn data_filenames_cannot_open_or_retain_a_previous_resource_preview() {
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    browser.source = Some(source(PathBuf::from("fixture")));
    for name in [
        "rules.ini",
        "dialog.csf",
        "subtitlemd.txt",
        "ra2md.mix",
        "scene.map",
        "scene.mpr",
        "scene.yrm",
        "scene.mmx",
        "scene.yro",
        "rules.wasm",
        "game.fnt",
        "tank.hva",
        "voxels.vpl",
    ] {
        display(&ctx, &mut browser);
        browser.playing = true;
        browser.open_name(name.into(), 0);
        assert!(
            browser.selection.is_none(),
            "data selection accepted: {name}"
        );
        assert!(browser.displayed.is_none(), "stale image retained: {name}");
        assert!(browser.pending_request.is_none());
        assert!(browser.request_id.is_none());
        assert!(!browser.playing);
        assert!(browser.notice.is_some());
    }
}

// P2 regressions use the real worker/decoders for format changes and failures;
// synthetic Displayed values below are only for deterministic timing/layout cases.
fn raster_fixture() -> ra2_map_assets::test_support::Fixture {
    use vera20k_core::assets::{
        pcx_file::encode_direct_rgb,
        picture_file::{encode_frames, encode_timed_frames},
    };

    let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
    let frames = vec![
        [200, 100, 50, 128].repeat(2),
        [7, 22, 99, 255].repeat(2),
        [11, 33, 77, 64].repeat(2),
    ];
    let picture = encode_timed_frames(2, 1, &frames, &[80, 160, 0]).unwrap();
    for name in ["picture.png", "without-mask.png"] {
        std::fs::write(fixture.0.join(name), &picture).unwrap();
    }
    let masks = vec![
        [220, 160, 70, 100].repeat(2),
        [11, 33, 77, 99].repeat(2),
        [12, 34, 56, 78].repeat(2),
    ];
    std::fs::write(
        fixture.0.join("picture.mask.png"),
        encode_frames(2, 1, &masks).unwrap(),
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("color.pcx"),
        encode_direct_rgb(2, 1, &[255, 0, 255, 7, 31, 219]).unwrap(),
    )
    .unwrap();
    fixture
}

fn use_fixture(browser: &mut Browser, fixture: &ra2_map_assets::test_support::Fixture) {
    let mut mounted = source(fixture.0.clone());
    // A synthetic revision would correctly reject the actual resource view.
    mounted.revision.clear();
    browser.source = Some(mounted);
}

fn finish_preview_request(browser: &mut Browser, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while browser.request_id.is_some() {
        browser.poll(ctx);
        assert!(Instant::now() < deadline, "preview worker did not finish");
        if browser.request_id.is_some() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

fn finish_ui_preview_request(harness: &mut Harness<'_, UiState>) {
    let ctx = harness.ctx.clone();
    finish_preview_request(&mut harness.state_mut().browser, &ctx);
    harness.run();
}

fn finish_thumbnails(h: &mut Harness<'_, UiState>) {
    let deadline = Instant::now() + Duration::from_secs(15);
    h.step();
    while h.state().browser.thumbnails.busy() {
        assert!(Instant::now() < deadline, "thumbnail worker did not finish");
        std::thread::sleep(Duration::from_millis(3));
        h.step();
    }
}

#[test]
fn thumbnail_grid_shares_cached_pixels_with_list_and_keeps_the_main_preview() {
    let fixture = raster_fixture();
    std::fs::write(fixture.0.join("picture-bad.png"), b"invalid").unwrap();
    let mut h = harness([900., 600.], 0);
    let browser = &mut h.state_mut().browser;
    use_fixture(browser, &fixture);
    browser.filters.search = "picture".into();
    browser.open_name("color.pcx".into(), 0);
    finish_ui_preview_request(&mut h);
    finish_thumbnails(&mut h);
    let texture = |h: &Harness<'_, UiState>, name: &str| {
        let browser = &h.state().browser;
        let index = browser
            .catalog
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .position(|entry| entry.name == name)
            .unwrap();
        browser
            .thumbnails
            .get(None, index)
            .unwrap()
            .as_ref()
            .map(|texture| texture.id())
    };
    assert!(texture(&h, "picture-bad.png").is_none());
    let id = texture(&h, "picture.png").expect("decoded PNG");
    assert_ne!(texture(&h, "picture.mask.png"), Some(id));
    assert!(h.state().browser.error.is_none());
    let current = h.state().browser.displayed.as_ref().unwrap().image.clone();
    let first = h.get_by_label("picture-bad.png").rect();
    let second = h.get_by_label("picture.png").rect();
    assert_eq!(first.top(), second.top());
    assert!(!first.intersects(second));
    h.get_by_label(tr!(preview.thumbnail_list)).click();
    h.run();
    assert!(
        h.get_by_label("picture-bad.png").rect().bottom()
            < h.get_by_label("picture.png").rect().top()
    );
    assert_eq!(texture(&h, "picture.png"), Some(id));
    assert!(!h.state().browser.thumbnails.busy());
    assert!(Arc::ptr_eq(
        &current,
        &h.state().browser.displayed.as_ref().unwrap().image
    ));
    h.get_by_label("picture.png").click();
    h.step();
    finish_ui_preview_request(&mut h);
    assert_eq!(
        h.state().browser.displayed.as_ref().unwrap().metadata.name,
        "picture.png"
    );
    let browser = &mut h.state_mut().browser;
    browser.mount(browser.source.clone().unwrap(), true);
    finish_ui_preview_request(&mut h);
    finish_thumbnails(&mut h);
    assert_ne!(texture(&h, "picture.png").unwrap(), id);
}

#[test]
fn thumbnails_distinguish_a_shadowed_mix_member_from_the_winning_file() {
    use vera20k_core::assets::mix_archive::test_support::make_new_format_mix_bytes;
    let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
    // Only the archive copy has two opaque pixels after transparent cropping.
    let mut shp = std::fs::read(fixture.0.join("gi.shp")).unwrap();
    shp[33] = 1;
    let mix = make_new_format_mix_bytes(&[("gi.shp", &shp)]);
    std::fs::write(fixture.0.join("extras.mix"), mix).unwrap();
    let mut h = harness([900., 600.], 0);
    let browser = &mut h.state_mut().browser;
    use_fixture(browser, &fixture);
    browser.filters.search = "gi.shp".into();
    browser.open_name("gi.shp".into(), 0);
    finish_ui_preview_request(&mut h);
    let check = |h: &mut Harness<'_, UiState>, width| {
        finish_thumbnails(h);
        let browser = &h.state().browser;
        let texture = browser
            .thumbnails
            .get(browser.filters.archive(), browser.filtered[0])
            .unwrap()
            .as_ref()
            .unwrap();
        assert_eq!(texture.resolution(), [width, 1]);
        assert_eq!(browser.displayed.as_ref().unwrap().image.indices, [1, 0]);
    };
    check(&mut h, 1);
    h.state_mut().browser.filters.source = Some(CatalogSource::Mix("extras.mix".into()));
    check(&mut h, 2);
    h.state_mut().browser.filters.source = None;
    check(&mut h, 1);
}

#[test]
fn changing_view_keeps_the_first_visible_file_after_scrolling() {
    let mut h = harness([900., 600.], 500);
    h.run();
    let list = h.state().browser.list_rect.unwrap();
    h.hover_at(list.center());
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(0., -1600.),
        modifiers: Default::default(),
    });
    h.run();
    assert!(h.query_by_label("unit00000.shp").is_none());
    let first = (0..500)
        .map(|i| format!("unit{i:05}.shp"))
        .find(|name| {
            h.query_by_label(name)
                .is_some_and(|item| list.intersects(item.rect()))
        })
        .unwrap();
    h.get_by_label(tr!(preview.thumbnail_list)).click();
    h.run();
    assert!(list.intersects(h.get_by_label(&first).rect()));
    h.get_by_label(tr!(preview.thumbnail_grid)).click();
    h.run();
    assert!(list.intersects(h.get_by_label(&first).rect()));
}

#[test]
fn thumbnail_and_opened_cameo_use_the_same_local_palette_and_honor_manual_choice() {
    let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
    std::fs::copy(fixture.0.join("gi.shp"), fixture.0.join("giicon.shp")).unwrap();
    std::fs::write(fixture.0.join("cameo.pal"), [42; 768]).unwrap();
    let mut h = harness([900., 600.], 0);
    let browser = &mut h.state_mut().browser;
    use_fixture(browser, &fixture);
    browser.filters.search = "giicon".into();
    browser.open_name("gi.shp".into(), 0);
    finish_ui_preview_request(&mut h);
    finish_thumbnails(&mut h);
    let index = h.state().browser.filtered[0];
    let thumbnail = |h: &Harness<'_, UiState>| {
        h.state()
            .browser
            .thumbnails
            .get(None, index)
            .unwrap()
            .as_ref()
            .unwrap()
            .id()
    };
    let auto = thumbnail(&h);
    h.get_by_label("giicon.shp").click();
    h.step();
    finish_ui_preview_request(&mut h);
    assert_eq!(
        h.state()
            .browser
            .displayed
            .as_ref()
            .unwrap()
            .metadata
            .palette,
        "cameo.pal"
    );
    let browser = &mut h.state_mut().browser;
    browser.preferences.palette = "unittem.pal".into();
    assert_eq!(
        browser.palette(AssetKind::Shp, "giicon.shp"),
        PaletteSelection::Named("unittem.pal".into())
    );
    finish_thumbnails(&mut h);
    assert_ne!(thumbnail(&h), auto);
}

#[test]
fn preview_options_reach_decoder_and_frame_requests_keep_committed_options() {
    let fixture = raster_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    use_fixture(&mut browser, &fixture);
    let committed = PreviewOptions {
        pcx_color_key: false,
        picture_view: PictureView::MaskGreen,
        tmp_template: true,
        tmp_depth: true,
    };
    browser.options = committed.clone();
    browser.select_at("picture.png".into(), AssetKind::Picture, 1);
    assert_eq!(browser.selection.as_ref().unwrap().options, committed);
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert_eq!(
        browser.displayed.as_ref().unwrap().image.rgba,
        [33, 33, 33, 255].repeat(2)
    );

    // Frame navigation must use the committed selection, not a later draft.
    browser.options = PreviewOptions::default();
    browser.frame(0);
    assert_eq!(browser.selection.as_ref().unwrap().options, committed);
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert_eq!(
        browser.displayed.as_ref().unwrap().image.rgba,
        [160, 160, 160, 255].repeat(2)
    );

    browser.open_name("picture.png".into(), 1);
    assert_eq!(
        browser.selection.as_ref().unwrap().options,
        PreviewOptions::default()
    );
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert_eq!(
        browser.displayed.as_ref().unwrap().image.rgba,
        [7, 22, 99, 255].repeat(2)
    );
}

#[test]
fn shared_image_settings_decode_actual_masks_preserve_latent_values_and_reject_atomically() {
    use super::image_settings::PaletteChoice;
    let fixture = raster_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    use_fixture(&mut browser, &fixture);
    browser.open_name("picture.png".into(), 1);
    finish_preview_request(&mut browser, &ctx);
    browser.camera.pan(egui::vec2(10., 20.));
    let initial = browser.image_settings();
    let mut config = initial.clone();
    config.checkerboard = !initial.checkerboard;
    config.tmp_depth = !initial.tmp_depth;
    browser.publish_image_settings(&config).unwrap();
    assert!(browser.displayed.is_some() && browser.request_id.is_none());
    assert_eq!(browser.image_settings(), config);
    config.picture_view = PictureView::MaskGreen;
    browser.publish_image_settings(&config).unwrap();
    assert!(browser.displayed.is_none() && browser.request_id.is_some());
    assert!(browser.pending_image_metadata.is_some());
    finish_preview_request(&mut browser, &ctx);
    assert_eq!(
        browser.displayed.as_ref().unwrap().image.rgba,
        [33, 33, 33, 255].repeat(2)
    );
    assert_eq!(browser.displayed.as_ref().unwrap().metadata.index, 1);
    assert_eq!(
        browser
            .camera
            .view(egui::vec2(200., 200.), egui::vec2(2., 1.))
            .1,
        egui::vec2(10., 20.)
    );
    for name in [
        "../unittem.pal",
        "C:/unittem.pal",
        "rules.ini",
        " unittem.pal",
        "a\n.pal",
    ] {
        let before = browser.image_settings();
        let mut bad = config.clone();
        bad.palette = PaletteChoice::Named { name: name.into() };
        bad.checkerboard = !config.checkerboard;
        assert!(browser.publish_image_settings(&bad).is_err());
        assert_eq!(browser.image_settings(), before);
    }
    // GUI local widget drafts publish through the same decoder path.
    let before = browser.image_settings();
    browser.options.picture_view = PictureView::MaskBlue;
    browser.palette_draft = "typing unfinished".into();
    browser.finish_image_settings(before);
    assert_eq!(browser.palette_draft, "typing unfinished");
    assert!(browser.displayed.is_none());
    finish_preview_request(&mut browser, &ctx);
    assert_eq!(
        browser.displayed.as_ref().unwrap().image.rgba,
        [77, 77, 77, 255].repeat(2)
    );
    browser.publish_image_settings(&initial).unwrap();
    finish_preview_request(&mut browser, &ctx);
    assert_eq!(
        browser.displayed.as_ref().unwrap().image.rgba,
        [7, 22, 99, 255].repeat(2)
    );
    browser.open_name("color.pcx".into(), 0);
    finish_preview_request(&mut browser, &ctx);
    let mut pcx = browser.image_settings();
    pcx.pcx_color_key = false;
    browser.publish_image_settings(&pcx).unwrap();
    assert!(browser.displayed.is_none());
    finish_preview_request(&mut browser, &ctx);
    assert_eq!(
        &browser.displayed.as_ref().unwrap().image.rgba[..4],
        &[255, 0, 255, 255]
    );
    browser.open_name("gi.shp".into(), 0);
    finish_preview_request(&mut browser, &ctx);
    let mut missing = browser.image_settings();
    missing.palette = PaletteChoice::Named {
        name: "missing-impossible.pal".into(),
    };
    browser.publish_image_settings(&missing).unwrap();
    assert!(browser.displayed.is_none());
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_some() && browser.displayed.is_none());
}

#[test]
fn picture_channel_buttons_decode_selected_frame_and_stop_playback() {
    let fixture = raster_fixture();
    let mut harness = harness([900., 600.], 0);
    use_fixture(&mut harness.state_mut().browser, &fixture);
    harness
        .state_mut()
        .browser
        .open_name("picture.png".into(), 1);
    finish_ui_preview_request(&mut harness);
    for (view, label, rgba) in [
        (PictureView::MaskRed, tr!(preview.mask_r), [11, 11, 11, 255]),
        (
            PictureView::MaskGreen,
            tr!(preview.mask_g),
            [33, 33, 33, 255],
        ),
        (
            PictureView::MaskBlue,
            tr!(preview.mask_b),
            [77, 77, 77, 255],
        ),
        (PictureView::MaskAlpha, tr!(preview.mask), [99, 99, 99, 255]),
        (
            PictureView::Color,
            tr!(preview.original_image),
            [7, 22, 99, 255],
        ),
    ] {
        harness.get_by_label(label).click();
        harness.state_mut().browser.playing = true;
        // Process the click; do not spin Harness::run while an async request
        // legitimately keeps repainting its spinner under parallel test load.
        harness.run_steps(2);
        assert!(!harness.state().browser.playing);
        finish_ui_preview_request(&mut harness);
        let browser = &harness.state().browser;
        assert!(browser.error.is_none(), "{:?}", browser.error);
        assert_eq!(browser.options.picture_view, view);
        assert_eq!(
            browser.selection.as_ref().unwrap().options.picture_view,
            view
        );
        let displayed = browser.displayed.as_ref().unwrap();
        assert_eq!(displayed.metadata.index, 1);
        assert_eq!(displayed.image.rgba, rgba.repeat(2));
        assert!(displayed.image.indices.is_empty());
    }
}

#[test]
fn missing_or_invalid_mask_can_switch_back_to_original_without_reopening_resource() {
    use egui_kittest::kittest::NodeT as _;
    use vera20k_core::assets::picture_file::encode_frames;

    for invalid_mask in [false, true] {
        let fixture = raster_fixture();
        if invalid_mask {
            std::fs::write(
                fixture.0.join("without-mask.mask.png"),
                encode_frames(1, 1, &[[11, 22, 33, 255].to_vec()]).unwrap(),
            )
            .unwrap();
        }
        let mut harness = harness([900., 600.], 0);
        use_fixture(&mut harness.state_mut().browser, &fixture);
        harness
            .state_mut()
            .browser
            .open_name("without-mask.png".into(), 1);
        finish_ui_preview_request(&mut harness);
        let original = harness
            .state()
            .browser
            .displayed
            .as_ref()
            .unwrap()
            .image
            .rgba
            .clone();
        harness.get_by_label(tr!(preview.mask_r)).click();
        harness.run_steps(1);
        finish_ui_preview_request(&mut harness);
        let browser = &harness.state().browser;
        assert!(browser.error.is_some(), "invalid_mask={invalid_mask}");
        assert!(
            browser.displayed.is_none(),
            "must not mislabel old pixels as a mask"
        );
        assert!(!browser.playing);
        assert_eq!(browser.selection.as_ref().unwrap().index, 1);
        harness.get_by_label(tr!(preview.cannot_preview_asset));
        harness.get_by_label(tr!(common.retry_selected_asset));

        // Format controls must survive inspector's no-Displayed early return.
        harness.get_by_label(tr!(preview.original_image)).click();
        harness.run_steps(1);
        finish_ui_preview_request(&mut harness);
        let browser = &harness.state().browser;
        assert!(browser.error.is_none(), "{:?}", browser.error);
        assert_eq!(browser.options.picture_view, PictureView::Color);
        let displayed = browser.displayed.as_ref().unwrap();
        assert_eq!(displayed.metadata.name, "without-mask.png");
        assert_eq!(displayed.metadata.index, 1);
        assert_eq!(displayed.image.rgba, original);
        assert!(browser.canvas_rect.is_some());
        assert!(
            harness
                .query_by_label(tr!(preview.cannot_preview_asset))
                .is_none()
        );
        assert!(
            !harness
                .get_by_label(tr!(common.export_png))
                .accesskit_node()
                .is_disabled()
        );
    }
}

#[test]
fn pcx_color_key_toggle_redecodes_pixels_without_picture_or_playback_controls() {
    let fixture = raster_fixture();
    let mut harness = harness([900., 600.], 0);
    use_fixture(&mut harness.state_mut().browser, &fixture);
    // PCX embeds its colors; an unrelated Picture view and missing palette
    // must not turn this into a Picture mask or indexed-SHP request.
    harness.state_mut().browser.options.picture_view = PictureView::MaskBlue;
    harness.state_mut().browser.preferences.palette = "missing.pal".into();
    harness.state_mut().browser.open_name("color.pcx".into(), 0);
    finish_ui_preview_request(&mut harness);
    for (step, keyed) in [true, false, true].into_iter().enumerate() {
        let browser = &harness.state().browser;
        assert!(browser.error.is_none(), "{:?}", browser.error);
        assert_eq!(browser.options.pcx_color_key, keyed);
        assert_eq!(
            browser.selection.as_ref().unwrap().options.pcx_color_key,
            keyed
        );
        let displayed = browser.displayed.as_ref().unwrap();
        assert_eq!(displayed.metadata.kind, AssetKind::Pcx);
        assert_eq!(
            displayed.image.rgba,
            [255, 0, 255, if keyed { 0 } else { 255 }, 7, 31, 219, 255]
        );
        assert!(
            harness
                .query_by_label(tr!(preview.original_image))
                .is_none()
        );
        assert!(harness.query_by_label(tr!(common.play)).is_none());
        assert!(
            harness
                .query_by_label(tr!(preview.file_timing_10_ms_minimum))
                .is_none()
        );
        assert_eq!(browser.selection.as_ref().unwrap().index, 0);
        if step < 2 {
            harness
                .get_by_label(tr!(preview.preview_color_key_exact_rgb_magenta))
                .click();
            // The production click starts asynchronous decoding and a spinner.
            // Wait for its actual request completion below, not repaint idleness.
            harness.step();
            finish_ui_preview_request(&mut harness);
        }
    }
}

#[test]
fn picture_playback_uses_native_timing_and_gui_stop_control() {
    let fixture = raster_fixture();
    let mut h = harness([900., 600.], 0);
    use_fixture(&mut h.state_mut().browser, &fixture);
    h.state_mut().browser.open_name("picture.png".into(), 0);
    finish_ui_preview_request(&mut h);
    h.state_mut()
        .browser
        .publish_image_timing(4., true)
        .unwrap();
    for (index, delay) in [(0, 80.), (1, 160.), (2, 10.)] {
        h.state_mut().browser.frame(index);
        finish_ui_preview_request(&mut h);
        assert_eq!(h.state().browser.frame_delay().as_secs_f64() * 1000., delay);
    }
    h.state_mut().browser.publish_image_playing(true);
    h.step();
    h.get_by_label(tr!(common.pause)).click();
    h.run();
    assert!(!h.state().browser.playing);
    h.state_mut()
        .browser
        .publish_image_timing(4., false)
        .unwrap();
    assert_eq!(h.state().browser.frame_delay().as_secs_f64() * 1000., 250.);
}
#[test]
fn native_frame_delays_have_a_ten_millisecond_floor() {
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    display(&ctx, &mut browser);
    browser.displayed.as_mut().unwrap().metadata.kind = AssetKind::Picture;
    browser.preferences.fps = 4.;
    browser.preferences.native_timing = true;
    for (file_ms, delay_ms) in [(0, 10), (1, 10), (9, 10), (10, 10), (80, 80), (160, 160)] {
        browser
            .displayed
            .as_mut()
            .unwrap()
            .metadata
            .frame_duration_ms = Some(file_ms);
        assert_eq!(browser.frame_delay(), Duration::from_millis(delay_ms));
    }
}

#[test]
fn loading_and_missing_file_timing_fall_back_to_custom_fps() {
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    browser.preferences.fps = 4.;
    browser.preferences.native_timing = true;
    assert_eq!(browser.frame_delay(), Duration::from_millis(250));
    browser.request_id = Some(42);
    assert_eq!(browser.frame_delay(), Duration::from_millis(250));
    display(&ctx, &mut browser);
    for kind in [AssetKind::Shp, AssetKind::Picture] {
        browser.displayed.as_mut().unwrap().metadata.kind = kind;
        browser
            .displayed
            .as_mut()
            .unwrap()
            .metadata
            .frame_duration_ms = None;
        assert_eq!(
            browser.frame_delay(),
            Duration::from_millis(250),
            "{kind:?}"
        );
    }
}

#[test]
fn non_picture_metadata_cannot_override_custom_fps_with_native_timing() {
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    display(&ctx, &mut browser);
    browser.preferences.fps = 4.;
    browser.preferences.native_timing = true;
    for kind in [
        AssetKind::Shp,
        AssetKind::Tmp,
        AssetKind::Palette,
        AssetKind::Pcx,
    ] {
        let metadata = &mut browser.displayed.as_mut().unwrap().metadata;
        metadata.kind = kind;
        // Deliberately stale metadata: only Picture defines file-frame timing.
        metadata.frame_duration_ms = Some(17);
        assert_eq!(
            browser.frame_delay(),
            Duration::from_millis(250),
            "{kind:?}"
        );
    }
}

#[test]
fn disabling_native_timing_uses_custom_fps_and_clamps_its_limits() {
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    display(&ctx, &mut browser);
    browser.displayed.as_mut().unwrap().metadata.kind = AssetKind::Picture;
    browser
        .displayed
        .as_mut()
        .unwrap()
        .metadata
        .frame_duration_ms = Some(160);
    browser.preferences.native_timing = false;
    for (fps, clamped) in [
        (0., 1.),
        (1., 1.),
        (4., 4.),
        (12.5, 12.5),
        (30., 30.),
        (120., 30.),
    ] {
        browser.preferences.fps = fps;
        assert_eq!(browser.frame_delay(), Duration::from_secs_f32(1. / clamped));
    }
}

#[test]
fn decoded_animation_updates_native_delay_on_every_seek_including_zero_ms() {
    let fixture = raster_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    use_fixture(&mut browser, &fixture);
    browser.preferences.fps = 4.;
    browser.open_name("picture.png".into(), 0);
    finish_preview_request(&mut browser, &ctx);
    for (index, file_ms, actual_ms, rgba) in [
        (0, 80, 80, [200, 100, 50, 128]),
        (1, 160, 160, [7, 22, 99, 255]),
        (2, 0, 10, [11, 33, 77, 64]),
        (0, 80, 80, [200, 100, 50, 128]),
    ] {
        browser.frame(index);
        finish_preview_request(&mut browser, &ctx);
        assert!(browser.error.is_none(), "{:?}", browser.error);
        let displayed = browser.displayed.as_ref().unwrap();
        assert_eq!(displayed.metadata.index, index);
        assert_eq!(displayed.metadata.available_indices, [0, 1, 2]);
        assert_eq!(displayed.metadata.frame_duration_ms, Some(file_ms));
        assert_eq!(displayed.image.rgba, rgba.repeat(2));
        assert_eq!(browser.frame_delay(), Duration::from_millis(actual_ms));
    }
}

#[test]
fn picture_file_timing_checkbox_changes_delay_without_requesting_new_pixels() {
    use egui_kittest::kittest::NodeT as _;
    let fixture = raster_fixture();
    let mut harness = harness([900., 600.], 0);
    use_fixture(&mut harness.state_mut().browser, &fixture);
    harness.state_mut().browser.preferences.fps = 4.;
    harness
        .state_mut()
        .browser
        .open_name("picture.png".into(), 1);
    finish_ui_preview_request(&mut harness);
    let image = harness
        .state()
        .browser
        .displayed
        .as_ref()
        .unwrap()
        .image
        .clone();
    for (step, (native, delay_ms)) in [(true, 160), (false, 250), (true, 160)]
        .into_iter()
        .enumerate()
    {
        let browser = &harness.state().browser;
        assert_eq!(browser.preferences.native_timing, native);
        assert_eq!(browser.frame_delay(), Duration::from_millis(delay_ms));
        assert!(browser.request_id.is_none());
        assert!(Arc::ptr_eq(
            &image,
            &browser.displayed.as_ref().unwrap().image
        ));
        let fps = harness.get_by_value("4 fps");
        assert_eq!(fps.accesskit_node().is_disabled(), native);
        if step < 2 {
            harness
                .get_by_label(tr!(preview.file_timing_10_ms_minimum))
                .click();
            harness.run();
        }
    }
}

#[test]
fn raster_and_whole_template_controls_fit_compact_windows_in_both_languages() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        for size in [[900., 600.], [1024., 640.]] {
            for kind in [AssetKind::Picture, AssetKind::Pcx, AssetKind::Tmp] {
                let mut harness = harness(size, 100);
                let browser = &mut harness.state_mut().browser;
                browser.selection.as_mut().unwrap().kind = kind;
                browser.displayed.as_mut().unwrap().metadata.kind = kind;
                browser.options.tmp_template = kind == AssetKind::Tmp;
                browser.selection.as_mut().unwrap().options = browser.options.clone();
                harness.run();
                let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
                let labels = match kind {
                    AssetKind::Picture => vec![
                        tr!(preview.original_image),
                        tr!(preview.mask_r),
                        tr!(preview.mask_g),
                        tr!(preview.mask_b),
                        tr!(preview.mask),
                        tr!(preview.file_timing_10_ms_minimum),
                    ],
                    AssetKind::Pcx => vec![tr!(preview.preview_color_key_exact_rgb_magenta)],
                    AssetKind::Tmp => vec![tr!(preview.whole_template), tr!(preview.depth_data)],
                    _ => unreachable!(),
                };
                for label in labels
                    .into_iter()
                    .chain([tr!(common.fit_view), tr!(common.export_png)])
                {
                    harness.get_by_label(label).scroll_to_me();
                    harness.run();
                    let rect = harness.get_by_label(label).rect();
                    assert!(
                        bounds.contains_rect(rect),
                        "{language:?} {kind:?} {size:?}: {label} {rect:?}"
                    );
                }
                let canvas = harness.state().browser.canvas_rect.unwrap();
                assert!(
                    bounds.contains_rect(canvas),
                    "{language:?} {kind:?} {size:?}: {canvas:?}"
                );
                assert!(
                    canvas.width() >= 300. && canvas.height() >= 110.,
                    "{language:?} {kind:?} {size:?}: {canvas:?}"
                );
                harness.get_by_label(tr!(common.source_palette)).click();
                harness.run();
                let browser = &mut harness.state_mut().browser;
                browser.error = Some("Long decoder diagnostic\n".repeat(30));
                let metadata = &mut browser.displayed.as_mut().unwrap().metadata;
                metadata.source = "archive -> path/".repeat(50);
                metadata.view_note = "format-specific data note ".repeat(50).into();
                harness.run();
                let canvas = harness.state().browser.canvas_rect.unwrap();
                assert!(
                    bounds.contains_rect(canvas),
                    "{language:?} {kind:?} {size:?}: {canvas:?}"
                );
                assert!(
                    canvas.height() >= 110.,
                    "{language:?} {kind:?} {size:?}: {canvas:?}"
                );
            }
        }
    }
}

#[test]
fn whole_template_disables_slot_navigation_without_hiding_canvas_or_export() {
    use egui_kittest::kittest::NodeT as _;
    let mut harness = harness([900., 600.], 0);
    let browser = &mut harness.state_mut().browser;
    browser.options.tmp_template = true;
    let selection = browser.selection.as_mut().unwrap();
    selection.kind = AssetKind::Tmp;
    selection.index = 1;
    selection.options = browser.options.clone();
    let metadata = &mut browser.displayed.as_mut().unwrap().metadata;
    metadata.kind = AssetKind::Tmp;
    metadata.index = 1;
    harness.run();
    let original_canvas = harness.state().browser.canvas_rect.unwrap();
    let original_image = harness
        .state()
        .browser
        .displayed
        .as_ref()
        .unwrap()
        .image
        .clone();
    assert!(
        harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, tr!(common.subtile))
            .accesskit_node()
            .is_disabled(),
        "whole-template mode must also disable the editable slot index"
    );
    for label in [tr!(common.previous_frame), tr!(common.next_frame)] {
        let button = harness.get_by_label(label);
        assert!(button.accesskit_node().is_disabled(), "{label}");
        button.click();
        harness.run();
        assert!(harness.state().browser.request_id.is_none());
        assert_eq!(harness.state().browser.selection.as_ref().unwrap().index, 1);
        assert_eq!(harness.state().browser.canvas_rect, Some(original_canvas));
        assert!(Arc::ptr_eq(
            &original_image,
            &harness.state().browser.displayed.as_ref().unwrap().image,
        ));
    }
    assert!(harness.query_by_label(tr!(common.play)).is_none());
    assert!(harness.state().browser.canvas_rect.unwrap().height() >= 110.);
    assert!(
        !harness
            .get_by_label(tr!(common.export_png))
            .accesskit_node()
            .is_disabled()
    );
}

#[path = "view3d_tests.rs"]
mod view3d_tests;

#[test]
fn resource_tasks_stay_discoverable_without_a_published_map() {
    use egui_kittest::kittest::NodeT as _;
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let mut h = harness([900., 600.], 100);
        h.run();
        let bounds = h.ctx.content_rect();
        for label in [
            tr!(preview.file_preview),
            tr!(object_preview.infantry_actions),
            tr!(object_preview.aircraft_models),
            tr!(object_preview.map_objects),
        ] {
            let node = h.get_by_role_and_label(egui::accesskit::Role::Button, label);
            assert!(
                bounds.contains_rect(node.rect()),
                "{label}: {:?}",
                node.rect()
            );
            assert_eq!(
                node.accesskit_node().is_disabled(),
                label != tr!(preview.file_preview)
            );
        }
        h.get_by_label(tr!(preview.resource_source)).click();
        h.run();
        let input = h.get_by_role_and_label(
            egui::accesskit::Role::TextInput,
            tr!(preview.game_directory),
        );
        assert!(bounds.contains_rect(input.rect()), "{:?}", input.rect());
        for label in [tr!(common.browse), tr!(preview.load_directory)] {
            let node = h.get_by_label(label);
            assert!(
                bounds.contains_rect(node.rect()),
                "{label}: {:?}",
                node.rect()
            );
        }
        let canvas = h.state().browser.canvas_rect.unwrap();
        assert!(canvas.height() >= 160., "{language:?}: {canvas:?}");
    }
}

#[test]
fn empty_type_filter_recovers_without_reloading_the_committed_preview() {
    let mut h = harness([900., 600.], 100);
    h.state_mut().browser.filters.kind = Some(AssetKind::Audio);
    h.run();
    assert!(h.state().browser.filtered.is_empty());
    let image = h.state().browser.displayed.as_ref().unwrap().image.clone();
    h.get_by_label(tr!(preview.reset_type_filter)).click();
    h.run();
    assert!(h.state().browser.filters.kind.is_none());
    assert_eq!(h.state().browser.filtered.len(), 100);
    assert!(h.state().browser.request_id.is_none());
    assert!(Arc::ptr_eq(
        &image,
        &h.state().browser.displayed.as_ref().unwrap().image
    ));
}

#[test]
fn display_settings_are_reachable_without_changing_the_displayed_resource() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let mut h = harness([900., 600.], 100);
        h.run();
        let image = h.state().browser.displayed.as_ref().unwrap().image.clone();
        h.get_by_label(tr!(preview.display_settings)).click();
        h.run();
        for label in [tr!(preview.transparency_grid), tr!(preview.custom_palette)] {
            assert!(
                h.ctx
                    .content_rect()
                    .contains_rect(h.get_by_label(label).rect()),
                "{label}"
            );
        }
        h.get_by_label(tr!(preview.transparency_grid)).click();
        h.run();
        assert!(!h.state().browser.preferences.checkerboard);
        assert!(Arc::ptr_eq(
            &image,
            &h.state().browser.displayed.as_ref().unwrap().image
        ));
        assert!(h.state().browser.request_id.is_none());
    }
}

#[test]
fn failed_video_has_a_bounded_error_and_reachable_retry_instead_of_loading_state() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let mut h = harness([900., 600.], 0);
        let browser = &mut h.state_mut().browser;
        browser.selection.as_mut().unwrap().kind = AssetKind::Video;
        browser.error = Some("decoder failure with a long resource path\n".repeat(100));
        browser.displayed = None;
        h.run();
        let retry = h.get_by_label(tr!(common.retry_selected_asset)).rect();
        assert!(h.ctx.content_rect().contains_rect(retry), "{retry:?}");
        h.get_by_label(tr!(media.no_video_loaded));
        assert!(h.query_by_label(tr!(common.reading_assets)).is_none());
        assert!(h.state().browser.request_id.is_none());
    }
}

#[test]
fn repeated_image_request_transitions_do_not_move_settings_controls() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let mut h = harness([1024., 768.], 0);
        h.run();
        let canvas = h.state().browser.canvas_rect;
        let before = h.get_by_label(tr!(common.fit_view)).rect();
        for i in 0..24 {
            h.state_mut().browser.request_id = (i % 2 == 0).then_some(9999);
            h.step();
            assert_eq!(
                h.get_by_label(tr!(common.fit_view)).rect(),
                before,
                "busy transition {i} must not move the controls being edited"
            );
            assert_eq!(h.state().browser.canvas_rect, canvas);
        }
    }
}

#[test]
fn native_pending_raster_keeps_diagnostics_and_actions_stationary() {
    let mut h = harness([1024., 768.], 0);
    {
        let b = &mut h.state_mut().browser;
        b.native3d.enabled = true;
        b.selection.as_mut().unwrap().kind = AssetKind::Vxl;
        b.selection3d = Some(preview::scene3d::Selection3d {
            name: "test.vxl".into(),
            palette: PaletteSelection::Unit,
            attach_companions: false,
            bound_voxels: None,
            hva: None,
            vpl: None,
        });
        b.native3d.accept(&b.displayed.as_ref().unwrap().metadata);
    }
    h.run();
    let before = h.get_by_label(tr!(common.fit_view)).rect();
    let committed = h.state_mut().browser.displayed.take().unwrap();
    for i in 0..24 {
        let b = &mut h.state_mut().browser;
        b.request_id = (i % 2 == 0).then_some(9999);
        b.displayed = if i % 2 == 0 {
            None
        } else {
            Some(Displayed {
                image: committed.image.clone(),
                texture: committed.texture.clone(),
                metadata: committed.metadata.clone(),
                canvas: committed.canvas,
            })
        };
        h.step();
        assert_eq!(
            h.get_by_label(tr!(common.fit_view)).rect(),
            before,
            "native request transition {i} must keep the action row fixed"
        );
        assert!(
            h.query_by_label(tr!(model.model_sources_diagnostics))
                .is_some()
        );
    }
}

#[test]
fn repeated_format_clicks_keep_metadata_controls_without_retaining_stale_pixels() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let ctx = egui::Context::default();
        let mut b = browser(&ctx);
        display(&ctx, &mut b);
        b.source = Some(source(PathBuf::from("synthetic-pending-format")));
        b.selection.as_mut().unwrap().kind = AssetKind::Picture;
        b.displayed.as_mut().unwrap().metadata.kind = AssetKind::Picture;
        b.camera.one_to_one(1.);
        b.camera.pan(egui::vec2(18., -12.));
        // Drive the production preview directly: worker results are deliberately
        // not polled, so every click deterministically stays in the pending state.
        let mut h = Harness::builder()
            .with_size([900., 600.])
            .with_accessibility_check(false)
            .with_max_steps(32)
            .with_context_setup(|ctx| {
                theme::install(ctx);
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .build_ui_state(|ui, b: &mut Browser| b.preview(ui), b);
        h.run();
        let before = h.get_by_label(tr!(common.fit_view)).rect();
        let camera = h
            .state_mut()
            .camera
            .view(egui::vec2(600., 500.), egui::vec2(4., 4.));
        for label in [
            tr!(preview.mask_r),
            tr!(preview.mask_g),
            tr!(preview.mask_b),
            tr!(preview.mask),
            tr!(preview.original_image),
        ]
        .into_iter()
        .cycle()
        .take(20)
        {
            h.get_by_label(label).click();
            h.run();
            assert!(h.state().request_id.is_some());
            assert_eq!(
                h.state_mut()
                    .camera
                    .view(egui::vec2(600., 500.), egui::vec2(4., 4.)),
                camera,
                "format edits must preserve zoom and pan"
            );
            assert!(
                h.state().displayed.is_none(),
                "pending options must revoke old pixels"
            );
            assert!(h.state().pending_image_metadata.is_some());
            assert_eq!(
                h.get_by_label(tr!(common.fit_view)).rect(),
                before,
                "{label}"
            );
            assert!(
                h.get_by_label(tr!(common.export_png))
                    .accesskit_node()
                    .is_disabled()
            );
        }
    }
}

fn assert_repeated_settings_toggle_stays_stationary(native: bool) {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        for (size, ppp) in [([560., 1000.], 1.), ([900., 1000.], 1.25)] {
            let ctx = egui::Context::default();
            let mut b = browser(&ctx);
            display(&ctx, &mut b);
            b.source = Some(source(PathBuf::from("synthetic-settings-toggle")));
            let kind = if native {
                AssetKind::Vxl
            } else {
                AssetKind::Tmp
            };
            b.selection.as_mut().unwrap().kind = kind;
            b.displayed.as_mut().unwrap().metadata.kind = kind;
            if native {
                b.native3d.enabled = true;
                b.selection3d = Some(preview::scene3d::Selection3d {
                    name: "test.vxl".into(),
                    palette: PaletteSelection::Unit,
                    attach_companions: false,
                    bound_voxels: None,
                    hva: None,
                    vpl: None,
                });
                b.native3d.accept(&b.displayed.as_ref().unwrap().metadata);
            }
            // Use real controls but do not poll worker results: each click
            // stays pending and cannot race disk I/O into a layout assertion.
            let mut h = Harness::builder()
                .with_size(size)
                .with_pixels_per_point(ppp)
                .with_accessibility_check(false)
                .with_max_steps(32)
                .with_context_setup(|ctx| {
                    theme::install(ctx);
                    ctx.add_font_provider(Arc::new(
                        egui_system_font_provider::SystemFontProvider::new(),
                    ));
                })
                .build_ui_state(|ui, b: &mut Browser| b.preview(ui), b);
            h.run();
            if h.query_by_label(tr!(common.fit_view)).is_none() {
                h.get_by_label(tr!(common.preview_settings)).click();
                h.run();
            }
            let toggle = if native {
                tr!(model.house_remap)
            } else {
                tr!(preview.whole_template)
            };
            let labels = [tr!(common.fit_view), "1:1", tr!(common.export_png)];
            let before = labels.map(|label| h.get_by_label(label).rect());
            for (label, rect) in labels.iter().zip(before) {
                assert!(
                    h.ctx.content_rect().contains_rect(rect),
                    "{label}: {rect:?}"
                );
            }
            for i in 0..24 {
                h.get_by_label(toggle).click();
                h.run();
                assert!(h.state().request_id.is_some());
                assert!(h.state().displayed.is_none(), "old pixels must be revoked");
                for (label, expected) in labels.iter().zip(before) {
                    let actual = h.get_by_label(label).rect();
                    assert!(
                        (expected.min - actual.min).length() < 0.75
                            && (expected.size() - actual.size()).length() < 0.75,
                        "{toggle} transition {i}, {size:?} @ {ppp}: {label} moved {expected:?} -> {actual:?}"
                    );
                }
                assert!(
                    h.get_by_label(tr!(common.export_png))
                        .accesskit_node()
                        .is_disabled()
                );
            }
        }
    }
}

#[test]
fn repeated_tmp_template_clicks_keep_settings_actions_stationary() {
    assert_repeated_settings_toggle_stays_stationary(false);
}

#[test]
fn repeated_native_remap_clicks_keep_settings_actions_stationary() {
    assert_repeated_settings_toggle_stays_stationary(true);
}

#[path = "picture_lifecycle_tests.rs"]
mod picture_lifecycle_tests;

#[test]
fn scene_dependency_reload_uses_real_bindings_and_recovers_after_decode_failure() {
    use super::scene_controls::SceneDependencies;
    use vera20k_core::assets::{hva_file::minimal_test_hva, vxl_file::minimal_test_vxl};
    let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
    for stem in ["parts", "partstur", "partsbarl"] {
        std::fs::write(fixture.0.join(format!("{stem}.vxl")), minimal_test_vxl()).unwrap();
        std::fs::write(fixture.0.join(format!("{stem}.hva")), minimal_test_hva()).unwrap();
    }
    std::fs::write(fixture.0.join("chosen.hva"), minimal_test_hva()).unwrap();
    std::fs::write(fixture.0.join("broken.vpl"), b"invalid").unwrap();
    let ctx = egui::Context::default();
    let mut browser = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
    use_fixture(&mut browser, &fixture);
    browser.open_name("parts.vxl".into(), 0);
    finish_preview_request(&mut browser, &ctx);
    let original = browser.scene_dependency_configuration();
    assert_eq!(browser.view3d.as_ref().unwrap().scene.parts.len(), 3);
    for invalid in [
        "../chosen.hva",
        "/chosen.hva",
        "C:/chosen.hva",
        "chosen.vpl",
        " chosen.hva",
        "bad
.hva",
    ] {
        let mut bad = original.clone();
        bad.hva = invalid.into();
        assert!(browser.reload_scene_dependencies(&bad).is_err());
        assert_eq!(browser.scene_dependency_configuration(), original);
    }
    let chosen = SceneDependencies {
        companions: false,
        hva: "chosen.hva".into(),
        vpl: String::new(),
        model_sidecars: false,
    };
    browser.reload_scene_dependencies(&chosen).unwrap();
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert_eq!(browser.view3d.as_ref().unwrap().scene.parts.len(), 1);
    assert!(
        browser
            .view3d
            .as_ref()
            .unwrap()
            .scene
            .dependencies
            .iter()
            .any(|d| d.name == "chosen.hva")
    );
    // The explicit GUI reload uses the same committed dependency configuration.
    browser.reload_scene_dependencies(&chosen).unwrap();
    finish_preview_request(&mut browser, &ctx);
    let mut broken = chosen.clone();
    broken.vpl = "broken.vpl".into();
    browser.reload_scene_dependencies(&broken).unwrap();
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_some());
    assert!(browser.view3d.is_none());
    assert_eq!(browser.scene_dependency_configuration(), broken);
    browser.reload_scene_dependencies(&original).unwrap();
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert_eq!(browser.view3d.as_ref().unwrap().scene.parts.len(), 3);
    assert_eq!(browser.scene_dependency_configuration(), original);
}
