//! Actual widget navigation through the production Browser and preview workers.
//! These are CPU egui/accessibility tests, not native-window or GPU evidence.
use super::*;
use egui_kittest::{Harness, kittest::Queryable as _};
use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
use ra2_map_document::{document::MapDocument, new_map::NewMapOptions, source::SourceMap};
use vera20k_core::assets::model_file::test_glb::box_model;

const TYPE_PREFIX: &str = "VEH_LONG_RULES_NAME_";

fn type_id(index: usize) -> String {
    format!("{TYPE_PREFIX}{index:04}")
}

fn fixture(types: usize) -> Fixture {
    let fixture = Fixture::with_startup_archives();
    let mut rules = String::from("[VehicleTypes]\n");
    for index in 0..types {
        rules.push_str(&format!("{index}={}\n", type_id(index)));
    }
    for index in 0..types {
        rules.push_str(&format!("[{}]\nImage=VEHART\nVoxel=yes\n", type_id(index)));
    }
    std::fs::write(fixture.0.join("rulesmd.ini"), rules).unwrap();
    for name in ["art.ini", "artmd.ini"] {
        std::fs::write(
            fixture.0.join(name),
            b"[VEHART]\nVoxel=yes\nModel=vehicle-ui.glb\nModelSize=256\n",
        )
        .unwrap();
    }
    std::fs::write(
        fixture.0.join("vehicle-ui.glb"),
        box_model(2., 2., 4., &["turret", "barrel", "shadow"]),
    )
    .unwrap();
    fixture
}

struct VehicleUi {
    browser: Browser,
    source: PreviewSource,
}

fn finish(harness: &mut Harness<'_, VehicleUi>) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let ctx = harness.ctx.clone();
    while harness.state().browser.request_id.is_some() {
        harness.state_mut().browser.poll(&ctx);
        assert!(Instant::now() < deadline, "Vehicle model worker timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        harness.state().browser.error.is_none(),
        "{:?}",
        harness.state().browser.error
    );
    harness.run();
}

fn harness(
    source: PreviewSource,
    catalog: Arc<Catalog>,
    size: [f32; 2],
    ppp: f32,
) -> Harness<'static, VehicleUi> {
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(ppp)
        .with_accessibility_check(false)
        .with_max_steps(48)
        .with_context_setup(|ctx| {
            theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(
            |ui, state| {
                egui::Panel::top("vehicle-ui-editor-header")
                    .exact_size(50.)
                    .show(ui, |ui| {
                        ui.label("Editor");
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::new())
                    .show(ui, |ui| {
                        state
                            .browser
                            .show(ui, &mut String::new(), Some(state.source.clone()));
                    });
            },
            VehicleUi {
                browser: Browser::new(egui::Context::default(), None, &AssetSelection::default())
                    .unwrap(),
                source: source.clone(),
            },
        );
    let browser = &mut harness.state_mut().browser;
    browser.preferences.map_source = true;
    browser.followed_map = Some(source.clone());
    browser.mount(source.clone(), false);
    finish(&mut harness);
    harness
        .state_mut()
        .browser
        .set_applied_objects(Some((source, catalog)));
    harness.state_mut().browser.open_name("gi.shp".into(), 0);
    finish(&mut harness);
    harness
}

fn fixture_harness(fixture: &Fixture, types: usize, ppp: f32) -> Harness<'static, VehicleUi> {
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    assert_eq!(catalog.vehicle_appearances.len(), types);
    let source = PreviewSource {
        directory: fixture.0.clone(),
        resources: install.map_resources().cloned(),
        theater: install.theater_name.clone(),
        bundled_ice: false,
        revision: install.revision.id(),
    };
    harness(source, catalog, [800., 600.], ppp)
}

fn click(harness: &mut Harness<'_, VehicleUi>, label: &str) {
    let rect = harness
        .get_by_role_and_label(egui::accesskit::Role::Button, label)
        .rect();
    assert!(
        harness.ctx.content_rect().contains_rect(rect),
        "button outside the compact window: {label}: {rect:?}"
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, label)
        .click();
    // Apply actual pointer input before waiting for the async model worker.
    harness.run_steps(2);
    finish(harness);
}

fn search(harness: &mut Harness<'_, VehicleUi>, text: &str) {
    harness
        .get_by_role_and_label(
            egui::accesskit::Role::TextInput,
            tr!(object_preview.search_rules_type_image),
        )
        .click();
    harness.run();
    harness.key_press_modifiers(
        egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        },
        egui::Key::A,
    );
    harness.event(egui::Event::Text(text.into()));
    harness.run();
    assert_eq!(
        harness.state().browser.vehicle_view.as_ref().unwrap().query,
        text
    );
}

fn scroll_to_end(harness: &mut Harness<'_, VehicleUi>, rect: egui::Rect) {
    assert!(harness.ctx.content_rect().contains_rect(rect), "{rect:?}");
    assert!(
        rect.height() >= 16.,
        "list has no usable interior: {rect:?}"
    );
    harness.event(egui::Event::PointerMoved(rect.center()));
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(0., -100_000.),
        modifiers: Default::default(),
    });
    harness.run();
}

fn assert_single_line(harness: &Harness<'_, VehicleUi>, label: &str, list: egui::Rect) {
    let row = harness
        .get_by_role_and_label(egui::accesskit::Role::Button, label)
        .rect();
    // Scroll offsets and row heights round independently at fractional DPI.
    assert!(
        list.expand(0.5 / harness.ctx.pixels_per_point())
            .contains_rect(row),
        "{label}: {row:?} outside {list:?}"
    );
    // Body text plus normal vertical button padding, not a wrapped multi-line ID.
    assert!(
        row.height() <= 32.,
        "long ID wrapped into multiple rows: {row:?}"
    );
}

fn assert_identity(harness: &Harness<'_, VehicleUi>, id: &str) {
    let browser = &harness.state().browser;
    assert_eq!(browser.vehicle_view.as_ref().unwrap().id, id);
    assert!(browser.aircraft_view.is_none());
    let game = browser
        .view3d
        .as_ref()
        .unwrap()
        .scene
        .model
        .as_ref()
        .unwrap()
        .game
        .as_ref()
        .unwrap();
    assert_eq!(game.art_section, "VEHART");
    assert_eq!(game.declaration.size, 256);
    assert!(browser.vehicle_model_binding_matches("VEHART", "vehicle-ui.glb"));
}

#[test]
fn vehicle_ui_compact_chinese_english_high_dpi_clicks_selection_search_and_raw_return() {
    let fixture = fixture(2);
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        for ppp in [1., 2.] {
            let mut harness = fixture_harness(&fixture, 2, ppp);
            assert!(
                harness.state().browser.displayed.is_some(),
                "start with real SHP pixels"
            );
            click(&mut harness, tr!(object_preview.vehicle_models));
            assert!(harness.state().browser.displayed.is_none());
            assert!(harness.state().browser.view3d.is_none());
            assert!(harness.state().browser.canvas_rect.is_none());
            harness.get_by_label(tr!(object_preview.select_vehicle_rules_type_list_left));
            let list = harness.state().browser.list_rect.unwrap();
            assert_single_line(&harness, &type_id(0), list);
            search(&mut harness, "definitely-not-a-vehicle");
            harness.get_by_label(tr!(object_preview.no_matching_vehicle_types));
            assert!(harness.state().browser.list_rect.is_none());
            search(&mut harness, "VEHART");
            click(&mut harness, &type_id(1));
            assert_identity(&harness, &type_id(1));
            harness.get_by_label(tr!(object_preview.published_map_no_vehicle_records_rules));
            // No result must not silently replace the already selected Rules model.
            search(&mut harness, "definitely-not-a-vehicle");
            harness.get_by_label(tr!(object_preview.no_matching_vehicle_types));
            assert_identity(&harness, &type_id(1));
            click(&mut harness, tr!(preview.file_preview));
            assert!(harness.state().browser.vehicle_view.is_none());
            assert!(
                harness
                    .state()
                    .browser
                    .view3d
                    .as_ref()
                    .unwrap()
                    .game
                    .is_none()
            );
            // Re-enter through the actual toolbar, never by direct selection methods.
            click(&mut harness, tr!(object_preview.vehicle_models));
            harness.get_by_label(tr!(object_preview.select_vehicle_rules_type_list_left));
            click(&mut harness, &type_id(0));
            assert_identity(&harness, &type_id(0));
        }
    }
}

#[test]
fn vehicle_ui_no_glb_has_explicit_library_and_canvas_empty_states() {
    let fixture = fixture(0);
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let mut harness = fixture_harness(&fixture, 0, 2.);
        click(&mut harness, tr!(object_preview.vehicle_models));
        harness.get_by_label(tr!(object_preview.current_resources_contain_no_previewable));
        harness.get_by_label(tr!(object_preview.switch_resource_source_containing_vehicle));
        assert!(
            harness
                .state()
                .browser
                .vehicle_view
                .as_ref()
                .unwrap()
                .id
                .is_empty()
        );
        assert!(harness.state().browser.list_rect.is_none());
        assert!(harness.state().browser.canvas_rect.is_none());
        assert!(harness.state().browser.displayed.is_none());
        assert!(harness.state().browser.view3d.is_none());
    }
}

#[test]
fn vehicle_ui_virtualized_types_and_records_reach_tail_wait_for_map_image_then_return() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let fixture = fixture(512);
    let id = type_id(511);
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) = SourceMap::parse("vehicle-ui.map".into(), "test".into(), bytes).unwrap();
    let mut document = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
    for _ in 0..256 {
        // Overlapping records are legal serialized map data; preview isolates one owner.
        document
            .add_record("Units", [20, 20], "Neutral", &id)
            .unwrap();
    }
    document.commit("Vehicle UI virtualized records");
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "vehicle-ui.map",
        "test".into(),
        document.snapshot().bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    let source = PreviewSource {
        directory: fixture.0.clone(),
        resources: install.map_resources().cloned(),
        theater: install.theater_name.clone(),
        bundled_ice: false,
        revision: scene.revision.id(),
    };
    let mut harness = harness(source.clone(), scene.catalog.clone(), [900., 600.], 2.);
    harness.state_mut().browser.set_applied_scene(Some((
        source,
        &scene,
        scene.source.edit_base.as_ref().unwrap().clone(),
    )));
    click(&mut harness, tr!(object_preview.vehicle_models));
    assert_eq!(
        harness
            .state()
            .browser
            .vehicle_view
            .as_ref()
            .unwrap()
            .filtered
            .len(),
        512
    );
    let rendered = harness.query_all_by_label_contains(TYPE_PREFIX).count();
    assert!(
        rendered > 0 && rendered < 32,
        "materialized {rendered}/512 types"
    );
    let list = harness.state().browser.list_rect.unwrap();
    scroll_to_end(&mut harness, list);
    assert_single_line(&harness, &id, harness.state().browser.list_rect.unwrap());
    click(&mut harness, &id);
    assert_identity(&harness, &id);
    let records = harness.state().browser.vehicle_map_records(&id);
    assert_eq!(records.len(), 256);
    let (owner, label) = records.last().unwrap();
    let record = &scene.source.edit_base.as_ref().unwrap().records[owner];
    let expected = scene
        .visual
        .object_preview_controlled(*owner, &|| false)
        .unwrap();
    assert!(!expected.draws().is_empty());
    let count = expected.draws().len();
    let [width, height] = expected.size();
    let rendered = harness.query_all_by_label_contains(TYPE_PREFIX).count();
    assert!(
        rendered > 0 && rendered < 48,
        "materialized {rendered}/256 record rows"
    );
    let rect = harness
        .state()
        .browser
        .vehicle_view
        .as_ref()
        .unwrap()
        .records_rect
        .unwrap();
    scroll_to_end(&mut harness, rect);
    assert_single_line(
        &harness,
        label,
        harness
            .state()
            .browser
            .vehicle_view
            .as_ref()
            .unwrap()
            .records_rect
            .unwrap(),
    );
    click(&mut harness, label);
    assert!(harness.state().browser.placed_view.is_some());
    assert!(harness.state().browser.vehicle_view.is_none());
    assert!(harness.state().browser.view3d.is_none());
    // The pending page deliberately keeps its canvas rectangle for layout
    // stability. Geometry is not evidence that the async image has arrived.
    // Open the inspector first and await its actual committed image metadata.
    if harness
        .query_by_label(&format!("Units [{}]", record.key))
        .is_none()
    {
        click(&mut harness, tr!(common.preview_settings));
    }
    let expected_image = tr!(
        object_preview.image_width_height_count_draw_passes,
        width = width,
        height = height,
        count = count
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        harness.run_steps(1);
        assert!(
            harness.state().browser.error.is_none(),
            "{:?}",
            harness.state().browser.error
        );
        if harness.query_by_label(&expected_image).is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "map image was never published");
        std::thread::sleep(Duration::from_millis(2));
    }
    harness.run();
    let canvas = harness.state().browser.canvas_rect.unwrap();
    assert!(canvas.is_positive() && harness.ctx.content_rect().contains_rect(canvas));
    harness.get_by_label(&format!("Units [{}]", record.key));
    harness.get_by_label(&expected_image);
    click(&mut harness, tr!(object_preview.return_vehicle_rules_model));
    assert!(harness.state().browser.placed_view.is_none());
    assert_identity(&harness, &id);
    assert!(harness.state().browser.error.is_none());
}
