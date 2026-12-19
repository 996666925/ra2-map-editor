use super::*;
use crate::i18n::tr;
use egui_kittest::kittest::NodeT as _;
use std::{cell::Cell, collections::BTreeMap, rc::Rc};

/// Exercise the same workspace renderer as the native app.
fn workbench(
    ui: &mut egui::Ui,
    view: &mut MapView,
    workspace: &mut crate::workspace::Workspace,
) -> [egui::Rect; 4] {
    egui::Panel::top("actions").show(ui, |ui| {
        ui.horizontal(|ui| view.toolbar(ui, "D:/YR"));
        view.action_bar(ui, "D:/YR");
    });
    egui::Panel::bottom("status").show(ui, |ui| view.status_bar(ui));
    let width = ui.available_width();
    egui::CentralPanel::default()
        .frame(egui::Frame::new())
        .show(ui, |ui| workspace.show(ui, view, None));
    workspace.panel_rects(view, width)
}

fn sidebar_control<'a>(
    harness: &'a egui_kittest::Harness<MapView>,
    left: egui::Rect,
    label: &'a str,
) -> egui_kittest::Node<'a> {
    harness
        .get_all_by_role_and_label(egui::accesskit::Role::Button, label)
        .find(|node| left.x_range().contains(node.rect().center().x))
        .unwrap_or_else(|| panic!("sidebar control not visible: {label}"))
}

fn assert_search_text_centered(harness: &egui_kittest::Harness<MapView>, expected: &str) {
    let search = harness
        .get_by_label(tr!(terrain.search_terrain_tiles))
        .rect();
    let text = harness
        .output()
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text)
                if text.galley.text() == expected && search.contains(text.pos) =>
            {
                Some(text.galley.rect.translate(text.pos.to_vec2()))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("search text must be rendered: {expected}"));
    assert!(
        (text.center().y - search.center().y).abs() <= 1.,
        "search text must be vertically centered: text={text:?}, search={search:?}"
    );
}

fn click_sidebar_tab(harness: &mut egui_kittest::Harness<MapView>, left: egui::Rect, label: &str) {
    sidebar_control(harness, left, label).scroll_to_me();
    harness.run();
    sidebar_control(harness, left, label).click();
    harness.run();
}

fn reveal_sidebar_item(
    harness: &mut egui_kittest::Harness<MapView>,
    left: egui::Rect,
    label: &str,
) {
    harness.get_by_label(label).scroll_to_me();
    harness.run();
    // Catalogs have their own scroller inside the parameter sidebar. Scroll
    // the outer pane too when a short window puts the entire catalog below it.
    for _ in 0..4 {
        let rect = harness.get_by_label(label).rect();
        if left.shrink(12.).contains_rect(rect) {
            return;
        }
        harness.hover_at(left.min + egui::vec2(24., 48.));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(
                0.,
                if rect.top() < left.top() + 12. {
                    80.
                } else {
                    -80.
                },
            ),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        harness.run();
    }
    let rect = harness.get_by_label(label).rect();
    assert!(
        left.contains_rect(rect),
        "sidebar={left:?}, {label}={rect:?}"
    );
}

#[test]
fn asset_library_docking_resize_and_compact_layout_preserve_document() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let (mut view, _, root) = flat_authoring_view();
        view.editor
            .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Template);
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let rects = Rc::new(Cell::new([egui::Rect::NOTHING; 4]));
        let measured = rects.clone();
        let mut workspace = crate::workspace::Workspace::default();
        let mut harness = egui_kittest::Harness::<MapView>::builder()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_max_steps(24)
            .with_size([1280., 800.])
            .build_ui_state(
                move |ui, view| measured.set(workbench(ui, view, &mut workspace)),
                view,
            );
        harness.run();
        let original = rects.get()[2];
        let start = original.center_top() - egui::vec2(0., 2.);
        let end = start - egui::vec2(0., 35.);
        harness.hover_at(start);
        harness.run();
        harness.drag_at(start);
        harness.run();
        harness.hover_at(end);
        harness.run();
        harness.drop_at(end);
        harness.run();
        assert!(
            rects.get()[2].height() > original.height() + 20.,
            "divider failed: {:?} -> {:?}",
            original,
            rects.get()[2]
        );
        let desktop_height = rects.get()[2].height();
        for size in [
            [1280., 800.],
            [900., 600.],
            [1920., 1080.],
            [800., 600.],
            [1280., 800.],
        ] {
            harness.set_size(size.into());
            harness.run();
            let [left, right, library, canvas] = rects.get();
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
            for rect in [left, right, library, canvas] {
                assert!(bounds.expand(1.).contains_rect(rect), "{size:?}: {rect:?}");
            }
            assert!(
                canvas.width() > 200. && canvas.height() > 200.,
                "{size:?}: {canvas:?}"
            );
            if size[0] < 1050. {
                assert_eq!(left, right, "compact inspector shares left tabs");
                assert!(left.bottom() <= library.top());
                assert!(library.right() <= canvas.left());
            } else {
                assert!(canvas.bottom() <= library.top());
                assert!(left.right() <= canvas.left() && canvas.right() <= right.left());
            }
            assert_search_text_centered(&harness, tr!(common.filter_name_id));
            #[cfg(feature = "ui-test-video")]
            {
                let output =
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/workspace-layout");
                std::fs::create_dir_all(&output).unwrap();
                harness
                    .render()
                    .unwrap()
                    .save(output.join(format!("terrain-{language:?}-{}.png", size[0])))
                    .unwrap();
            }
        }
        assert!((rects.get()[2].height() - desktop_height).abs() < 1.);
        assert_eq!(
            harness
                .state()
                .editor
                .document()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn asset_library_other_categories_stay_left_and_return_canvas_space() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let (mut view, mut scene, root) = flat_authoring_view();
        Arc::make_mut(&mut scene.catalog).object_types = BTreeMap::from([
            ("Structures".into(), vec!["TEST-BUILDING".into()]),
            ("Units".into(), vec!["TEST-TRUCK".into()]),
            ("Animations".into(), vec!["TEST-ANIMATION".into()]),
        ]);
        Arc::make_mut(&mut scene.catalog).overlays = vec!["TEST-ORE".into(), "TEST-WALL".into()];
        view.scene = Some(scene);
        view.editor
            .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Template);
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let rects = Rc::new(Cell::new([egui::Rect::NOTHING; 4]));
        let measured = rects.clone();
        let mut workspace = crate::workspace::Workspace::default();
        let mut harness = egui_kittest::Harness::<MapView>::builder()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([1280., 800.])
            .build_ui_state(
                move |ui, view| measured.set(workbench(ui, view, &mut workspace)),
                view,
            );
        harness.run();
        for size in [[1280., 800.], [900., 600.], [800., 600.]] {
            harness.set_size(size.into());
            harness
                .state_mut()
                .editor
                .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Template);
            harness.run();
            let [left, right, library, canvas] = rects.get();
            click_sidebar_tab(&mut harness, left, tr!(common.objects));
            let [object_left, object_right, absent, object_canvas] = rects.get();
            assert_eq!(absent, egui::Rect::NOTHING);
            if size[0] < 1050. {
                assert!(object_left.height() > left.height() + 60.);
                assert_eq!(object_right, object_left);
                assert_eq!(object_canvas, canvas);
            } else {
                assert_eq!(object_left, left);
                assert_eq!(object_right, right);
                assert!(object_canvas.height() > canvas.height() + 60.);
            }
            assert!((object_canvas.bottom() - object_left.bottom()).abs() < 1.);
            reveal_sidebar_item(&mut harness, object_left, "TEST-TRUCK");
            let building = harness.get_by_label("TEST-BUILDING").rect();
            let truck = harness.get_by_label("TEST-TRUCK").rect();
            assert!(object_left.contains_rect(building) && object_left.contains_rect(truck));
            assert!(building.bottom() <= truck.top());
            harness.get_by_label("TEST-TRUCK").click();
            harness.run();
            assert_eq!(harness.state().editor.tool, crate::editing::Tool::Place);
            assert_eq!(harness.state().editor.section, "Units");
            assert_eq!(harness.state().editor.type_id, "TEST-TRUCK");
            #[cfg(feature = "ui-test-video")]
            {
                let output =
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/asset-library-layout");
                std::fs::create_dir_all(&output).unwrap();
                harness
                    .render()
                    .unwrap()
                    .save(output.join(format!("objects-{language:?}-{}.png", size[0])))
                    .unwrap();
            }
            click_sidebar_tab(&mut harness, left, tr!(editing.overlay));
            reveal_sidebar_item(&mut harness, object_left, "1: TEST-WALL");
            let ore = harness.get_by_label("0: TEST-ORE").rect();
            let wall = harness.get_by_label("1: TEST-WALL").rect();
            #[cfg(feature = "ui-test-video")]
            {
                let output =
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/asset-library-layout");
                std::fs::create_dir_all(&output).unwrap();
                harness
                    .render()
                    .unwrap()
                    .save(output.join(format!("overlays-{language:?}-{}.png", size[0])))
                    .unwrap();
            }
            assert!(
                object_left.contains_rect(ore) && object_left.contains_rect(wall),
                "{language:?} {size:?}: sidebar={left:?}, ore={ore:?}, wall={wall:?}"
            );
            assert!(ore.bottom() <= wall.top());
            assert_eq!(rects.get()[2], egui::Rect::NOTHING);
            harness.get_by_label("1: TEST-WALL").click();
            harness.run();
            assert_eq!(harness.state().editor.tool, crate::editing::Tool::Overlay);
            assert_eq!(harness.state().editor.overlay_id, 1);
            click_sidebar_tab(&mut harness, left, tr!(common.animations));
            reveal_sidebar_item(&mut harness, object_left, "TEST-ANIMATION");
            harness.get_by_label("TEST-ANIMATION").click();
            harness.run();
            assert_eq!(harness.state().editor.type_id, "TEST-ANIMATION");
            assert_eq!(rects.get()[2], egui::Rect::NOTHING);
            click_sidebar_tab(&mut harness, left, tr!(common.waypoints));
            reveal_sidebar_item(&mut harness, object_left, "00");
            harness.get_by_label("00").click();
            harness.run();
            assert_eq!(harness.state().editor.tool, crate::editing::Tool::Waypoint);
            assert_eq!(rects.get()[2], egui::Rect::NOTHING);
            click_sidebar_tab(&mut harness, left, tr!(common.terrain));
            assert!(
                (rects.get()[2].height() - library.height()).abs() < 1.,
                "{language:?} {size:?}: previous={library:?}, returned={:?}",
                rects.get()[2]
            );
            assert_eq!(rects.get()[0], left);
            assert_eq!(rects.get()[1], right);
            // Blocking editor state locks category changes and content inputs.
            harness.state_mut().workbench.help = true;
            harness.run();
            assert!(
                sidebar_control(&harness, left, tr!(common.objects))
                    .accesskit_node()
                    .is_disabled()
            );
            assert!(
                harness
                    .get_by_label(tr!(terrain.categories_template_options))
                    .accesskit_node()
                    .is_disabled()
            );
            harness.state_mut().workbench.help = false;
            harness.run();
        }
        assert_eq!(
            harness
                .state()
                .editor
                .document()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn asset_library_does_not_reserve_space_without_a_map() {
    let (view, root) = view();
    let rects = Rc::new(Cell::new([egui::Rect::NOTHING; 4]));
    let measured = rects.clone();
    let mut workspace = crate::workspace::Workspace::default();
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1280., 800.])
        .build_ui_state(
            move |ui, view| measured.set(workbench(ui, view, &mut workspace)),
            view,
        );
    harness.run();
    assert_eq!(rects.get()[2], egui::Rect::NOTHING);
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn asset_library_search_reset_and_tile_labels_preserve_selection_and_document() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let (mut view, scene, root) = flat_authoring_view();
        view.editor
            .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Template);
        let first = &scene.brushes[0];
        let first_label = tr!(
            terrain.terrain_tile_id_name,
            id = format!(
                "{}:{}:v{}",
                first.key.tile_id, first.key.sub_tile, first.key.variant
            ),
            name = crate::labels::terrain_brush(&first.label)
        );
        let selected = view.editor.brush;
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let rects = Rc::new(Cell::new([egui::Rect::NOTHING; 4]));
        let measured = rects.clone();
        let mut workspace = crate::workspace::Workspace::default();
        let mut harness = egui_kittest::Harness::<MapView>::builder()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_max_steps(20)
            .with_size([1280., 800.])
            .build_ui_state(
                move |ui, view| measured.set(workbench(ui, view, &mut workspace)),
                view,
            );
        harness.run();
        let selected_card = harness.get_by_label(&first_label).rect();
        assert!(rects.get()[2].contains_rect(selected_card));
        let preview = egui::Rect::from_min_max(
            selected_card.min + egui::vec2(4., 4.),
            selected_card.max - egui::vec2(4., 22.),
        );
        let shapes = &harness.output().shapes;
        let image_index = shapes
            .iter()
            .position(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) => preview.contains_rect(mesh.calc_bounds()),
                _ => false,
            })
            .expect("selected terrain preview must draw its image");
        let border_index = shapes
            .iter()
            .position(|shape| match &shape.shape {
                egui::Shape::Rect(rect) => {
                    rect.rect == preview && rect.stroke.color == theme::ACCENT
                }
                _ => false,
            })
            .expect("selected terrain preview must draw an accent border");
        assert!(
            border_index > image_index,
            "the selection border must draw above the thumbnail, not behind it"
        );
        harness.hover_at(rects.get()[2].center_bottom() - egui::vec2(0., 24.));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0., -500.),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        harness.run();
        assert!(
            harness.query_by_label(&first_label).is_none(),
            "fixture must scroll beyond the first tile"
        );
        harness
            .get_by_label(tr!(terrain.search_terrain_tiles))
            .click();
        harness.run();
        harness
            .get_by_label(tr!(terrain.search_terrain_tiles))
            .type_text("v0");
        harness.run();
        let library = rects.get()[2];
        assert!(
            library.contains_rect(harness.get_by_label(&first_label).rect()),
            "changed query must reveal its first result"
        );
        assert_search_text_centered(&harness, "v0");
        let clear = harness.get_by_label(tr!(common.clear_search)).rect();
        assert!(
            harness
                .get_by_label(tr!(terrain.search_terrain_tiles))
                .rect()
                .contains_rect(clear),
            "search={:?}, clear={clear:?}",
            harness
                .get_by_label(tr!(terrain.search_terrain_tiles))
                .rect()
        );
        #[cfg(feature = "ui-test-video")]
        {
            let output =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/asset-library-layout");
            std::fs::create_dir_all(&output).unwrap();
            harness
                .render()
                .unwrap()
                .save(output.join(format!("filtered-{language:?}.png")))
                .unwrap();
        }
        harness.get_by_label(tr!(common.clear_search)).click();
        harness.run();
        assert_eq!(
            harness
                .get_by_label(tr!(terrain.search_terrain_tiles))
                .value()
                .as_deref(),
            Some("")
        );
        assert!(harness.query_by_label(tr!(common.clear_search)).is_none());
        assert!(library.contains_rect(harness.get_by_label(&first_label).rect()));
        // Empty-result recovery must be available without opening a popup,
        // including at the narrowest supported test viewport.
        for size in [[1280., 800.], [800., 600.]] {
            harness.set_size(size.into());
            harness.run();
            harness
                .get_by_label(tr!(terrain.search_terrain_tiles))
                .click();
            harness.run();
            harness
                .get_by_label(tr!(terrain.search_terrain_tiles))
                .type_text("NO_MATCHING_TERRAIN_12345");
            harness.run();
            let library = rects.get()[2];
            let search = harness
                .get_by_label(tr!(terrain.search_terrain_tiles))
                .rect();
            let filter = harness
                .get_by_label(tr!(terrain.categories_template_options))
                .rect();
            assert!(library.contains_rect(search) && library.contains_rect(filter));
            assert!((search.center().y - filter.center().y).abs() < 1.);
            harness.get_by_label(tr!(terrain.no_matching_terrain_clear_search_select));
            let reset = harness
                .get_by_label(tr!(terrain.reset_terrain_filters))
                .rect();
            assert!(library.contains_rect(reset));
            harness
                .get_by_label(tr!(terrain.reset_terrain_filters))
                .click();
            harness.run();
            assert_eq!(
                harness
                    .get_by_label(tr!(terrain.search_terrain_tiles))
                    .value()
                    .as_deref(),
                Some("")
            );
            assert!(
                harness
                    .query_by_label(tr!(terrain.no_matching_terrain_clear_search_select))
                    .is_none()
            );
            assert!(library.contains_rect(harness.get_by_label(&first_label).rect()));
        }
        assert_eq!(harness.state().editor.brush, selected);
        assert_eq!(
            harness
                .state()
                .editor
                .document()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn docking_native_minimum_height_keeps_canvas_and_material_cards_usable() {
    let (mut view, scene, root) = flat_authoring_view();
    let first = &scene.brushes[0];
    let first_label = tr!(
        terrain.terrain_tile_id_name,
        id = format!(
            "{}:{}:v{}",
            first.key.tile_id, first.key.sub_tile, first.key.variant
        ),
        name = crate::labels::terrain_brush(&first.label)
    );
    view.editor
        .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Template);
    let mut workspace = crate::workspace::Workspace::default();
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_max_steps(24)
        .with_size([900., 600.])
        .build_ui_state(
            move |ui, view| {
                egui::Panel::top("native-header").show(ui, |ui| {
                    ui.horizontal(|ui| view.toolbar(ui, "D:/YR"));
                    view.action_bar(ui, "D:/YR");
                });
                egui::Panel::bottom("native-status").show(ui, |ui| view.status_bar(ui));
                egui::CentralPanel::default()
                    .frame(egui::Frame::new())
                    .show(ui, |ui| workspace.show(ui, view, None));
            },
            view,
        );
    harness.run();
    let canvas = harness.state().workbench.canvas_rect.unwrap();
    assert!(
        canvas.width() > 200. && canvas.height() > 200.,
        "{canvas:?}"
    );
    let card = harness.get_by_role_and_label(egui::accesskit::Role::Button, &first_label);
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 600.));
    assert!(card.rect().height() >= 94.);
    assert!(bounds.contains_rect(card.rect()), "{:?}", card.rect());
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}
