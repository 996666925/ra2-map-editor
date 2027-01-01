use super::*;

#[test]
fn inspector_pages_keep_the_selection_and_fit_the_narrow_dock() {
    use crate::i18n::{self, Language, tr};
    use egui::accesskit::Role;
    for language in [Language::Chinese, Language::English] {
        let _language = i18n::enter(language);
        let (mut view, root) = view();
        let scene = terrain_scene();
        view.editor.attach(&scene);
        let id = view
            .editor
            .document_mut_for_test()
            .unwrap()
            .add_record("Units", [20, 20], "Americans", "HTNK")
            .unwrap();
        view.editor.commit(&scene, "place");
        view.scene = Some(scene);
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let mut h = egui_kittest::Harness::<MapView>::builder()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([218., 630.])
            .build_ui_state(|ui, view| view.inspector(ui), view);
        h.run();
        h.get_by_role_and_label(Role::CheckBox, tr!(map.map_boundaries));
        h.state_mut().editor.select(Some(id));
        h.run();
        let tab = h.get_by_label(tr!(map.selection)).rect();
        for (role, label) in [
            (Role::TextInput, tr!(editing.object_type_id)),
            (Role::TextInput, tr!(editing.house_id)),
            (Role::ComboBox, tr!(common.house)),
            (Role::ComboBox, tr!(editing.starting_owner)),
            (Role::TextInput, tr!(document.initial_mission)),
            (Role::TextInput, tr!(document.follow_vehicle_record)),
        ] {
            let rect = h.get_by_role_and_label(role, label).rect();
            assert!(
                rect.left() >= 0. && rect.right() <= 218.,
                "{language:?} {label} {rect:?}"
            );
        }
        h.get_by_label(tr!(editing.delete_selection)).scroll_to_me();
        h.run();
        assert_eq!(h.get_by_label(tr!(map.selection)).rect(), tab);
        let delete = h.get_by_label(tr!(editing.delete_selection)).rect();
        assert!(
            delete.bottom() <= 630. && delete.right() <= 218.,
            "{delete:?}"
        );
        h.get_by_label(tr!(layout.layers)).click();
        h.run();
        h.get_by_role_and_label(Role::CheckBox, tr!(map.map_boundaries));
        h.get_by_label(tr!(common.map)).click();
        h.run();
        h.get_by_label(tr!(map.playable_size));
        h.get_by_label(tr!(map.selection)).click();
        h.run();
        assert_eq!(h.get_by_label(tr!(editing.delete_selection)).rect(), delete);
        assert_eq!(h.state().editor.selected, Some(id));
        h.get_by_label(tr!(common.navigator)).click();
        h.run();
        h.get_by_role_and_label(Role::ComboBox, tr!(common.house))
            .scroll_to_me();
        h.run();
        h.get_by_role_and_label(Role::ComboBox, tr!(common.house))
            .click();
        h.run();
        h.get_by_label("Neutral").click();
        h.run();
        assert_eq!(h.state().editor.records()[&id].fields()[0], "Neutral");
        let view = h.state_mut();
        view.editor.history(false, view.scene.as_ref().unwrap());
        h.run();
        assert_eq!(h.state().editor.records()[&id].fields()[0], "Americans");
        h.state_mut().editor.select(None);
        h.state_mut().editor.tool = crate::editing::Tool::Select;
        h.state_mut().selected = Some(0);
        h.run();
        h.get_by_label(tr!(map.cell_coordinates));
        assert_eq!(
            h.state()
                .editor
                .document()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        drop(h);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn map_loading_progress_follows_language_changes_without_restarting_the_job() {
    use crate::i18n::{self, Language};
    let (mut view, root) = view();
    view.loading = true;
    view.stage = "解析地图与地形图像…";
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1200., 600.])
        .build_ui_state(|ui, view| view.start_screen(ui, "D:/YR"), view);
    for (language, label) in [
        (Language::English, "Parsing map and terrain images…"),
        (Language::Chinese, "解析地图与地形图像…"),
    ] {
        let _language = i18n::enter(language);
        harness.run_steps(2);
        harness.get_by_label(label);
    }
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn layer_visibility_rows_toggle_the_view_without_editing_the_map() {
    use crate::i18n::{self, Language, tr};
    for language in [Language::Chinese, Language::English] {
        let _language = i18n::enter(language);
        let (mut view, root) = view();
        let scene = terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let mut harness = egui_kittest::Harness::<MapView>::builder()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([248., 920.])
            .build_ui_state(|ui, view| view.inspector(ui), view);
        harness.run();
        let role = egui::accesskit::Role::CheckBox;
        let label = tr!(map.map_boundaries);
        let initial = harness.state().editor.map_boundaries;
        let row = harness.get_by_role_and_label(role, label);
        assert!(
            row.rect().width() > 200. && row.rect().right() <= 248.,
            "{language:?} {:?}",
            row.rect()
        );
        row.click();
        harness.run();
        assert_ne!(harness.state().editor.map_boundaries, initial);
        harness.get_by_role_and_label(role, label).click_accesskit();
        harness.run();
        assert_eq!(harness.state().editor.map_boundaries, initial);
        assert!(!harness.state().editor.dirty());
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn cliff_palette_keeps_long_labels_aligned_in_a_compact_dock() {
    use crate::i18n::{self, Language, tr};
    use ra2_map_scene::terrain_tools::TerrainMode;
    for language in [Language::Chinese, Language::English] {
        let _language = i18n::enter(language);
        let (mut view, root) = view();
        let scene = terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        view.editor.activate_terrain_mode(TerrainMode::Plateau);
        let mut harness = egui_kittest::Harness::<MapView>::builder()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([248., 600.])
            .with_pixels_per_point(1.75)
            .build_ui_state(|ui, view| view.toolbox(ui), view);
        harness.run();
        let left = harness.get_by_label(tr!(terrain.fill_high_ground)).rect();
        let right = harness.get_by_label(tr!(workspace.repair_cliff_heights));
        let rect = right.rect();
        assert!(
            left.right() <= rect.left() && rect.right() <= 248. && rect.height() <= 27.,
            "{language:?} {left:?} {rect:?}"
        );
        right.click();
        harness.run();
        assert_eq!(
            harness.state().editor.terrain_mode,
            TerrainMode::CliffHeightRepair
        );
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn waypoint_canvas_click_move_cancel_history_and_reopen_preserve_identity() {
    use crate::editing::Tool;

    fn frame(view: &mut MapView, ctx: &egui::Context, events: Vec<egui::Event>) {
        crate::test_support::run_ui(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                events,
                ..Default::default()
            },
            |ui| view.canvas_inner(ui, None),
        );
    }
    fn button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Default::default(),
        }
    }
    let (mut view, scene, root) = flat_authoring_view();
    view.editor.flat_view = false;
    view.editor.activate_tool(Tool::Select);
    view.editor.waypoint = 7; // Moving the clicked waypoint must ignore this palette index.
    let origin = [35, 35];
    let destination = [40, 37];
    let doc = view.editor.document_mut_for_test().unwrap();
    doc.waypoint(42, origin).unwrap();
    doc.set_ini("ScriptTypes", "0", Some(b"route".to_vec()))
        .unwrap();
    doc.set_ini("route", "0", Some(b"3,42".to_vec())).unwrap();
    view.editor.commit(&scene, "fixture waypoint and route");
    let id = view
        .editor
        .records()
        .iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == "42")
        .map(|(&id, _)| id)
        .unwrap();
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let ctx = egui::Context::default();
    frame(&mut view, &ctx, vec![]);
    let rect = view.workbench.canvas_rect.unwrap();
    let camera = crate::camera::MapCamera {
        center: view.center,
        zoom: view.zoom,
    };
    let marker = view
        .editor
        .marker_geometry()
        .iter()
        .find(|m| m.id == id)
        .unwrap();
    let start = rect.min + (marker.origin - camera.world_rect(rect).min) * camera.zoom;
    let cell = scene
        .cells
        .iter()
        .find(|c| [c.rx, c.ry] == destination)
        .unwrap();
    // The fixture's TMP is only a few pixels wide; use one of its visible texels.
    let target_world = scene.cell_rect(cell).unwrap().min + egui::vec2(1., 0.);
    assert_eq!(
        scene
            .pick(target_world)
            .map(|i| [scene.cells[i].rx, scene.cells[i].ry]),
        Some(destination)
    );
    let target = rect.min + (target_world - camera.world_rect(rect).min) * camera.zoom;

    // Cancel through both production input paths; hovering and release never write.
    for cancel_with_escape in [true, false] {
        frame(
            &mut view,
            &ctx,
            vec![
                egui::Event::PointerMoved(start),
                button(start, egui::PointerButton::Primary, true),
            ],
        );
        assert_eq!(view.editor.selected, Some(id));
        assert_eq!(view.editor.tool, Tool::Move);
        frame(
            &mut view,
            &ctx,
            vec![button(start, egui::PointerButton::Primary, false)],
        );
        frame(&mut view, &ctx, vec![egui::Event::PointerMoved(target)]);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        let cancel = if cancel_with_escape {
            vec![
                egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                },
                egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: Default::default(),
                },
            ]
        } else {
            vec![
                button(target, egui::PointerButton::Secondary, true),
                button(target, egui::PointerButton::Secondary, false),
            ]
        };
        frame(&mut view, &ctx, cancel);
        assert_eq!(view.editor.tool, Tool::Select);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
    }
    frame(
        &mut view,
        &ctx,
        vec![
            egui::Event::PointerMoved(start),
            button(start, egui::PointerButton::Primary, true),
        ],
    );
    frame(
        &mut view,
        &ctx,
        vec![button(start, egui::PointerButton::Primary, false)],
    );
    frame(&mut view, &ctx, vec![egui::Event::PointerMoved(target)]);
    frame(
        &mut view,
        &ctx,
        vec![button(target, egui::PointerButton::Primary, true)],
    );
    frame(
        &mut view,
        &ctx,
        vec![button(target, egui::PointerButton::Primary, false)],
    );
    assert_eq!(view.editor.tool, Tool::Select);
    assert_eq!(view.editor.selected, Some(id));
    assert_eq!(view.editor.records()[&id].cell(), Some(destination));
    assert_eq!(view.editor.records()[&id].key, "42");
    assert_eq!(view.editor.waypoint, 7);
    let after = view.editor.document().unwrap().snapshot().bytes().unwrap();
    assert_ne!(after, before);
    view.editor.history(false, &scene);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    view.editor.history(true, &scene);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        after
    );
    let path = root.join("moved-waypoint.map");
    std::fs::write(&path, &after).unwrap();
    let (source, _) = crate::map::SourceMap::parse(
        "moved.map".into(),
        "test".into(),
        std::fs::read(path).unwrap(),
    )
    .unwrap();
    let reopened = crate::document::MapDocument::new(source.edit_base.unwrap());
    assert_eq!(reopened.ini_text("route", "0"), "3,42");
    assert_eq!(
        reopened
            .record_iter()
            .find(|(_, r)| r.section == "Waypoints" && r.key == "42")
            .unwrap()
            .1
            .cell(),
        Some(destination)
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn creation_dialog_layout_stays_compact_and_actions_visible_after_resizing() {
    for random in [false, true] {
        let (mut view, root) = view();
        view.workbench.new_map = !random;
        view.workbench.random_map = random;
        let mut directory = String::from("D:/YR");
        let mut harness = crate::test_support::harness()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([1280., 800.])
            .with_pixels_per_point(1.25)
            .build_ui(|ui| {
                view.settings_dialogs(ui.ctx(), &mut directory);
            });
        // Reuse the same egui memory, including a previously larger modal.
        for size in [[1280., 800.], [900., 600.], [2048., 1252.8], [900., 600.]] {
            harness.set_size(size.into());
            harness.run();
            let id = if random { "random-map" } else { "new-map" };
            let rect = harness
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique(id)))
                .unwrap();
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
            assert!(
                bounds.contains_rect(rect),
                "{id}: {rect:?} outside {bounds:?}"
            );
            let action = harness
                .get_by_label(if random {
                    "生成地图"
                } else {
                    "创建地图"
                })
                .rect();
            assert!(rect.contains_rect(action), "{id}: action outside dialog");
            assert!(
                rect.bottom() - action.bottom() < 20.,
                "{id}: blank footer: {rect:?} / {action:?}"
            );
            if size[1] >= 800. {
                let limit = if random { 850. } else { 550. };
                assert!(rect.height() < limit, "{id}: excessive height: {rect:?}");
            }
            #[cfg(feature = "ui-test-video")]
            {
                let output =
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-layout-audit");
                std::fs::create_dir_all(&output).unwrap();
                harness
                    .render()
                    .unwrap()
                    .save(output.join(format!("{id}-{}.png", size[0])))
                    .unwrap();
            }
        }
        harness.get_by_label("取消").click();
        harness.run();
        drop(harness);
        assert!(!view.workbench.new_map && !view.workbench.random_map);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn random_map_reopening_and_landscape_changes_preserve_edits_until_recommendations_are_applied() {
    let (mut view, root) = view();
    view.workbench.random_options.terrain.seed = 43210;
    view.workbench.random_options.terrain.water_amount = 37;
    view.workbench.random_options.terrain.ruggedness = 43;
    view.workbench.random_options.terrain.region_size = 62;
    let before = view.workbench.random_options.terrain.clone();
    view.show_random_map();
    let view = std::cell::RefCell::new(view);
    let mut directory = String::from("D:/YR");
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1280., 1000.])
        .build_ui(|ui| view.borrow_mut().settings_dialogs(ui.ctx(), &mut directory));
    harness.run();
    harness.get_by_label("取消").click();
    harness.run();
    view.borrow_mut().show_random_map();
    harness.run();
    assert_eq!(view.borrow().workbench.random_options.terrain, before);

    harness.get_by_value("内陆湖泊").click();
    harness.run();
    harness.get_by_label("山地").click();
    harness.run();
    let mut mountain = before.clone();
    mountain.map_type = 4;
    assert_eq!(view.borrow().workbench.random_options.terrain, mountain);

    harness.get_by_label("应用推荐参数").click();
    harness.run();
    mountain.water_amount = 10;
    mountain.ruggedness = 70;
    assert_eq!(view.borrow().workbench.random_options.terrain, mountain);
    drop(harness);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn random_map_controls_follow_landscape_and_resource_availability_in_both_languages() {
    use egui_kittest::kittest::NodeT as _;

    for info in &crate::i18n::LANGUAGES {
        let _language = crate::i18n::enter(info.language);
        let (mut view, root) = view();
        view.show_random_map();
        let view = std::cell::RefCell::new(view);
        let mut directory = String::from("D:/YR");
        let mut harness = crate::test_support::harness()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([1280., 1000.])
            .build_ui(|ui| view.borrow_mut().settings_dialogs(ui.ctx(), &mut directory));
        harness.run();
        harness
            .get_by_label(crate::i18n::tr!(map.rmg_tab_land))
            .click();
        for landscape in [0, 1, 3, 4] {
            view.borrow_mut().workbench.random_options.terrain.map_type = landscape;
            harness.run();
            for (label, enabled) in [
                (crate::i18n::tr!(map.water_amount), landscape != 0),
                (
                    crate::i18n::tr!(map.region_connectivity),
                    matches!(landscape, 3 | 4),
                ),
                (
                    crate::i18n::tr!(map.region_size),
                    matches!(landscape, 3 | 4),
                ),
                (crate::i18n::tr!(map.tree_amount), true),
                (crate::i18n::tr!(map.resource_field_spread), true),
            ] {
                assert_eq!(
                    harness
                        .get_by_role_and_label(egui::accesskit::Role::Slider, label)
                        .accesskit_node()
                        .is_disabled(),
                    !enabled,
                    "{label}, landscape {landscape}"
                );
            }
        }
        harness
            .get_by_label(crate::i18n::tr!(map.generate_ore_resources))
            .click_accesskit();
        harness.run();
        assert!(!view.borrow().workbench.random_options.ore);
        for (label, role) in [
            (
                crate::i18n::tr!(map.resource_field_spread),
                egui::accesskit::Role::Slider,
            ),
            (
                crate::i18n::tr!(map.resource_abundance),
                egui::accesskit::Role::Slider,
            ),
            (
                crate::i18n::tr!(map.keep_generated_gems),
                egui::accesskit::Role::CheckBox,
            ),
        ] {
            assert!(
                harness
                    .get_by_role_and_label(role, label)
                    .accesskit_node()
                    .is_disabled()
            );
        }
        harness
            .get_by_label(crate::i18n::tr!(map.rmg_tab_towns))
            .click();
        harness.run();
        harness
            .get_by_label(crate::i18n::tr!(map.generate_neutral_towns))
            .click_accesskit();
        harness.run();
        assert!(view.borrow().workbench.random_options.terrain.urban_enabled);
        assert!(
            !harness
                .get_by_role_and_label(
                    egui::accesskit::Role::Slider,
                    crate::i18n::tr!(map.town_size)
                )
                .accesskit_node()
                .is_disabled()
        );
        for (tab, label) in [
            (
                crate::i18n::tr!(map.rmg_tab_neutral),
                crate::i18n::tr!(map.rmg_ruins),
            ),
            (
                crate::i18n::tr!(map.rmg_tab_extras),
                crate::i18n::tr!(map.rmg_base_room),
            ),
            (
                crate::i18n::tr!(map.rmg_tab_share),
                crate::i18n::tr!(map.rmg_save_preset),
            ),
        ] {
            harness.get_by_label(tab).click();
            harness.run();
            harness.get_by_label(label);
        }
        harness
            .get_by_label(crate::i18n::tr!(map.rmg_save_preset))
            .click();
        harness.run();
        view.borrow_mut().workbench.random_options.ore = true;
        harness
            .get_by_label(crate::i18n::tr!(map.rmg_load_preset))
            .click();
        harness.run();
        assert!(!view.borrow().workbench.random_options.ore);
        drop(harness);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn information_rows_do_not_consume_the_panel_height() {
    let end = std::cell::Cell::new(egui::Rect::NOTHING);
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_size([900., 1200.])
        .build_ui(|ui| {
            theme::section(ui, "地图信息", "说明");
            theme::field(ui, "地图尺寸", "80 × 80");
            theme::right_to_left(ui, |ui| {
                let _ = ui.button("取消");
            });
            end.set(ui.label("下一节").rect);
        });
    harness.run();
    assert!(end.get().bottom() < 160., "rows stretched: {:?}", end.get());
}

#[test]
fn start_screen_keeps_map_actions_visible_and_opens_creation_forms() {
    use crate::i18n::{self, Language, tr};
    for language in [Language::Chinese, Language::English] {
        let _language = i18n::enter(language);
        let (view, root) = view();
        let mut harness = egui_kittest::Harness::<MapView>::builder()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([900., 600.])
            .build_ui_state(
                |ui, view| {
                    egui::Panel::bottom("status").show(ui, |ui| view.status_bar(ui));
                    view.start_screen(ui, "D:/YR");
                },
                view,
            );
        harness.run();
        harness.get_by_label("F1");
        #[cfg(feature = "ui-test-video")]
        {
            let output = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-layout-audit");
            std::fs::create_dir_all(&output).unwrap();
            harness
                .render()
                .unwrap()
                .save(output.join(format!("start-{language:?}.png")))
                .unwrap();
        }
        assert!(
            harness
                .query_by_label(harness.state().editor.tool.hint())
                .is_none()
        );
        let mut actions = Vec::new();
        for label in [
            tr!(workspace.new_map),
            tr!(workspace.open_map),
            tr!(common.new_random_map),
            tr!(workspace.choose_assets_map),
        ] {
            let rect = harness.get_by_label(label).rect();
            assert!(
                rect.left() >= 0.
                    && rect.right() <= 900.
                    && rect.top() >= 0.
                    && rect.bottom() <= 560.,
                "{label} {rect:?}"
            );
            assert!(
                actions.iter().all(|other| !rect.intersects(*other)),
                "{label} {rect:?}"
            );
            actions.push(rect);
        }
        harness.get_by_label(tr!(common.new_random_map)).click();
        harness.run();
        assert!(harness.state().workbench.random_map);
        harness.state_mut().workbench.random_map = false;
        harness.get_by_label(tr!(workspace.new_map)).click();
        harness.run();
        assert!(harness.state().workbench.new_map);
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn start_screen_filters_recent_maps_and_opens_an_explicit_source() {
    use crate::i18n::{self, Language, tr};
    let _language = i18n::enter(Language::Chinese);
    let (mut view, root) = view();
    for name in ["XMP03T4.MAP", "OTHER.MAP", "XMP03T4.MAP"] {
        view.workbench
            .home
            .remember(MapInput::Archive { name: name.into() });
    }
    view.workbench.home.remember(MapInput::Disk {
        path: root.join("OTHER.MAP"),
    });
    let mut h = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([980., 600.])
        .build_ui_state(|ui, view| view.start_screen(ui, "D:/YR"), view);
    h.run();
    let first = h.get_by_label("XMP03T4.MAP").rect();
    assert!(first.bottom() <= h.get_by_label("OTHER.MAP").rect().top());
    #[cfg(feature = "ui-test-video")]
    {
        let output = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-layout-audit");
        std::fs::create_dir_all(&output).unwrap();
        h.render()
            .unwrap()
            .save(output.join("recent-Chinese.png"))
            .unwrap();
    }
    h.get_by_label(tr!(workspace.search_maps)).click();
    h.run();
    h.get_by_label(tr!(workspace.search_maps)).type_text("xmp");
    h.run();
    assert!(h.query_by_label("OTHER.MAP").is_none());
    h.get_by_label("XMP03T4.MAP").click();
    // The loading spinner requests a continuous repaint until the worker completes.
    h.run_steps(3);
    assert!(h.state().loading);
    assert_eq!(h.state().name, "XMP03T4.MAP");
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(windows)]
#[test]
fn recent_map_path_label_keeps_original_open_target() {
    let (mut view, root) = view();
    let raw = r"\\?\C:\maps\example.yrm";
    let label = r"C:\maps\example.yrm";
    view.workbench
        .home
        .remember(MapInput::Disk { path: raw.into() });
    let mut h = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([980., 600.])
        .build_ui_state(|ui, view| view.start_screen(ui, "D:/YR"), view);
    h.run();
    assert!(h.query_by_label(raw).is_none());
    h.get_by_label(label).click();
    h.run_steps(3);
    assert_eq!(h.state().name, raw);
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn action_bar_keeps_tools_on_one_row_and_terrain_menu_activates_brush() {
    use crate::i18n::{self, Language, tr};
    for language in [Language::Chinese, Language::English] {
        let _language = i18n::enter(language);
        let (mut view, root) = view();
        let scene = terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let mut harness = egui_kittest::Harness::<MapView>::builder()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([1280., 600.])
            .build_ui_state(|ui, view| view.action_bar(ui, "D:/YR"), view);
        for width in [1600., 1280., 1230., 980., 900., 800.] {
            harness.set_size(egui::vec2(width, 600.));
            harness.run();
            let play = harness.get_by_label(tr!(common.playtest)).rect();
            let publish = harness.get_by_label(tr!(common.publish_map)).rect();
            let centered = (play.union(publish).center().x - width * 0.5).abs() < 1.5;
            if width >= 1600. {
                assert!(centered, "{language:?} {play:?} {publish:?}");
            }
            assert!(
                (0.0..=8.0).contains(&(publish.left() - play.right()))
                    && (centered || (0.0..=12.0).contains(&(width - publish.right())))
                    && (publish.center().y - play.center().y).abs() < 1.,
                "{language:?} {width} {play:?} {publish:?}"
            );
            // An icon-only button also has an accessible name. Check what is painted.
            let shapes = &harness.output().shapes;
            assert!(!shapes.iter().any(|s| matches!(
                &s.shape, egui::Shape::Rect(r)
                if r.fill != egui::Color32::TRANSPARENT && r.rect == publish
            )));
            assert!(shapes.iter().any(|s| matches!(
                &s.shape, egui::Shape::Text(t)
                if t.galley.text() == tr!(common.publish_map)
                    && publish.intersect(s.clip_rect)
                        .contains_rect(t.galley.rect.translate(t.pos.to_vec2()))
            )));
            let mut previous = harness.get_by_label(tr!(common.redo)).rect();
            for label in [
                tr!(common.select),
                tr!(common.region),
                tr!(common.move_label),
                tr!(common.terrain),
                tr!(common.picker),
                tr!(common.objects),
                tr!(common.ore),
                tr!(common.gems),
                tr!(common.waypoints),
                tr!(common.tunnel),
                tr!(common.erase),
                tr!(terrain.terrain_tools),
            ] {
                let rect = harness.get_by_label(label).rect();
                assert!(
                    rect.left() >= previous.right()
                        && rect.right() <= play.left()
                        && (rect.center().y - play.center().y).abs() < 1.,
                    "{language:?} {width} {label} {rect:?} {play:?}"
                );
                previous = rect;
            }
        }
        harness.get_by_label(tr!(terrain.terrain_tools)).click();
        harness.run();
        harness.get_by_label(tr!(terrain.cliff_outline_c)).click();
        harness.run();
        assert_eq!(harness.state().editor.tool, crate::editing::Tool::Terrain);
        assert_eq!(
            harness.state().editor.terrain_mode,
            ra2_map_scene::terrain_tools::TerrainMode::CliffOutline
        );
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn document_history_icons_match_toolbar_buttons_in_each_history_state() {
    use crate::i18n::{self, Language, tr};
    use egui_kittest::kittest::NodeT as _;

    for language in [Language::Chinese, Language::English] {
        let _language = i18n::enter(language);
        let (mut view, root) = view();
        let scene = terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let mut harness = egui_kittest::Harness::<MapView>::builder()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([1280., 160.])
            .build_ui_state(
                |ui, view| {
                    ui.horizontal(|ui| view.toolbar(ui, "D:/YR"));
                    view.action_bar(ui, "D:/YR");
                },
                view,
            );
        harness.run();
        for history_state in 0..3 {
            let menu = harness.get_by_label(tr!(common.file)).rect();
            let help = harness.get_by_label(tr!(common.help)).rect();
            assert!((menu.center().y - help.center().y).abs() < 1.);
            let reference = harness.get_by_label(tr!(common.open)).rect();
            assert!(reference.top() >= menu.bottom());
            for label in [
                tr!(common.open),
                tr!(common.save),
                tr!(common.undo),
                tr!(common.redo),
                tr!(common.publish_map),
                tr!(common.playtest),
            ] {
                let rect = harness.get_by_label(label).rect();
                assert!(
                    (rect.height() - reference.height()).abs() < 1.
                        && (rect.center().y - reference.center().y).abs() < 1.,
                    "toolbar height/alignment differs for {language:?} {label}: {rect:?}, {reference:?}"
                );
            }
            match history_state {
                0 => {
                    assert!(
                        harness
                            .get_by_label(tr!(common.undo))
                            .accesskit_node()
                            .is_disabled()
                    );
                    assert!(
                        harness
                            .get_by_label(tr!(common.redo))
                            .accesskit_node()
                            .is_disabled()
                    );
                    let view = harness.state_mut();
                    view.editor
                        .document_mut_for_test()
                        .unwrap()
                        .waypoint(7, [20, 20])
                        .unwrap();
                    view.editor
                        .commit(view.scene.as_ref().unwrap(), "test waypoint");
                }
                1 => {
                    assert!(
                        !harness
                            .get_by_label(tr!(common.undo))
                            .accesskit_node()
                            .is_disabled()
                    );
                    harness.get_by_label(tr!(common.undo)).click();
                }
                _ => {
                    assert!(
                        !harness
                            .get_by_label(tr!(common.redo))
                            .accesskit_node()
                            .is_disabled()
                    );
                    harness.get_by_label(tr!(common.redo)).click();
                }
            }
            harness.run();
        }
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn language_settings_switch_both_ways_without_changing_map_or_draft() {
    use crate::i18n::{self, Language};
    let (mut view, root) = view();
    let scene = terrain_scene();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let state = view.editor.document().unwrap().state_id;
    let mut draft = "Name 地图 {language}".to_owned();
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_size([1280., 800.])
        .build_ui(|ui| {
            let _language = i18n::enter(i18n::selected(ui.ctx()));
            ui.horizontal(|ui| view.toolbar(ui, "D:/YR"));
            ui.add(egui::TextEdit::singleline(&mut draft).id_salt("language-draft"))
                .accessible_name(i18n::tr!(common.map_name));
        });
    harness.get_by_label("文件");
    harness.get_by_label("设置").click();
    harness.run();
    harness.get_by_label("语言 / Language").hover();
    harness.run();
    harness.get_by_label("English").click();
    harness.run();
    assert_eq!(i18n::selected(&harness.ctx), Language::English);
    harness.get_by_label("File");
    assert_eq!(
        harness.get_by_label("Map name").value().as_deref(),
        Some("Name 地图 {language}")
    );
    harness.get_by_label("Settings").click();
    harness.run();
    harness.get_by_label("Language / 语言").hover();
    harness.run();
    harness.get_by_label("简体中文").click();
    harness.run();
    assert_eq!(i18n::selected(&harness.ctx), Language::Chinese);
    harness.get_by_label("文件");
    drop(harness);
    assert_eq!(draft, "Name 地图 {language}");
    assert_eq!(view.editor.document().unwrap().state_id, state);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_settings_tabs_stay_inside_the_viewport_without_document_writes() {
    let (mut editor, _ctx, root) = crate::test_support::editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    let mut settings = crate::map_settings_ui::MapSettingsUi::default();
    settings.open = true;
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        for tab in [0, 1, 2, 3, 4, 5, 6, crate::map_information_ui::loadout::TAB] {
            settings.tab = tab;
            let mut harness = crate::test_support::harness()
                .with_context_setup(setup)
                .with_accessibility_check(false)
                .with_size([1280., 800.])
                .build_ui(|ui| settings.show(ui.ctx(), &mut editor, &scene, false));
            for size in [[1280., 800.], [900., 600.]] {
                harness.set_size(size.into());
                harness.run();
                let initial_width = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                    .unwrap()
                    .width();
                if tab == 3 {
                    harness.run_steps(120);
                }
                let rect = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                    .unwrap();
                assert!(
                    egui::Rect::from_min_size(egui::Pos2::ZERO, size.into()).contains_rect(rect),
                    "tab {tab}: {rect:?}"
                );
                if tab == 3 {
                    assert!(
                        (rect.width() - initial_width).abs() <= 1.,
                        "map information kept expanding over idle frames: {rect:?}"
                    );
                }
                #[cfg(feature = "ui-test-video")]
                {
                    let output = Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../target/map-settings-width");
                    std::fs::create_dir_all(&output).unwrap();
                    harness
                        .render()
                        .unwrap()
                        .save(output.join(format!("{language:?}-tab{tab}-{}.png", size[0])))
                        .unwrap();
                }
            }
            if tab == 3 {
                harness.set_size([1280., 800.].into());
                harness.run();
                let initial = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                    .unwrap();
                let corner = harness
                    .get_by_label("Resize window bottom-right corner")
                    .rect()
                    .center();
                let target = corner + egui::vec2(160., 0.);
                harness.hover_at(corner);
                harness.run();
                harness.drag_at(corner);
                harness.run();
                harness.hover_at(target);
                harness.run();
                harness.drop_at(target);
                harness.run();
                let resized = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                    .unwrap();
                assert!(
                    resized.width() > initial.width() + 100.,
                    "the user must be able to widen settings: {initial:?} -> {resized:?}"
                );
                harness.run_steps(120);
                let settled = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                    .unwrap();
                assert!(
                    (settled.width() - resized.width()).abs() <= 1.,
                    "resized settings keep growing: {resized:?} -> {settled:?}"
                );
                harness
                    .get_by_label(crate::i18n::tr!(settings.basic_information))
                    .click();
                harness.run();
                use ra2_map_document::map_information::Group;
                for group in Group::ALL.into_iter().filter(|group| {
                    !matches!(
                        group,
                        Group::Listing | Group::Loadout | Group::LoadoutOverrides
                    )
                }) {
                    let name = crate::i18n::text(group.label());
                    harness.get_by_label(name).scroll_to_me();
                    harness.run();
                    harness.get_by_label(name).click();
                    harness.run();
                    let initial_width = harness
                        .ctx
                        .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                        .unwrap()
                        .width();
                    harness.run_steps(120);
                    let rect = harness
                        .ctx
                        .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                        .unwrap();
                    assert!(
                        (rect.width() - initial_width).abs() <= 1.,
                        "expanded {name} keeps growing: {rect:?}"
                    );
                    #[cfg(feature = "ui-test-video")]
                    {
                        let output = Path::new(env!("CARGO_MANIFEST_DIR"))
                            .join("../../target/map-settings-width");
                        harness
                            .render()
                            .unwrap()
                            .save(output.join(format!("{language:?}-{group:?}.png")))
                            .unwrap();
                    }
                    harness.get_by_label(name).scroll_to_me();
                    harness.run();
                    harness.get_by_label(name).click();
                    harness.run();
                }
            }
        }
    }
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn unsaved_map_actions_stay_visible_after_resizing() {
    for info in &crate::i18n::LANGUAGES {
        let _language = crate::i18n::enter(info.language);
        let (mut view, root) = view();
        view.pending = Some(Leave::Close);
        view.editor.status = "C:/Maps/".to_owned() + &"VeryLongMapName".repeat(24) + ".yrm";
        let mut harness = crate::test_support::harness()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([900., 600.])
            .build_ui(|ui| view.dialogs(ui.ctx()));
        for size in [[900., 600.], [320., 480.], [900., 600.]] {
            harness.set_size(size.into());
            harness.run();
            let modal = harness
                .ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("unsaved-map")))
                .unwrap();
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
            assert!(bounds.contains_rect(modal), "{modal:?} outside {bounds:?}");
            let [discard, cancel, save] = [
                tr!(workspace.discard_changes),
                tr!(common.cancel),
                tr!(workspace.save_continue),
            ]
            .map(|label| harness.get_by_label(label).rect());
            for action in [discard, cancel, save] {
                assert!(modal.contains_rect(action), "{action:?} outside {modal:?}");
                assert!(action.height() >= 34.);
            }
            assert!(!discard.intersects(cancel) && !discard.intersects(save));
            assert!(cancel.right() < save.left());
            if size[0] == 900. {
                assert_eq!(discard.center().y, save.center().y);
                assert!(discard.right() < cancel.left());
            }
        }
        harness.get_by_label(tr!(common.cancel)).click();
        harness.run();
        drop(harness);
        assert!(view.pending.is_none());
        assert!(!view.allow_close);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
#[cfg(feature = "smoke-test")]
fn all_workbench_panel_layouts_fit_desktop_and_compact_viewports() {
    use super::super::ui_smoke::{Panel, panels};
    use crate::editing::Tool;
    use ra2_map_document::mission::{self, Kind};
    use ra2_map_scene::terrain_tools::TerrainMode;

    for (language, name, panel) in crate::i18n::LANGUAGES.iter().flat_map(|info| {
        panels(true)
            .into_iter()
            .map(move |(name, panel)| (info.language, name, panel))
    }) {
        let _language = crate::i18n::enter(language);
        let (mut view, root) = view();
        let mut scene = terrain_scene();
        if matches!(panel, Panel::Terrain(TerrainMode::IceFill)) {
            Arc::get_mut(&mut scene.palette).unwrap().bundled_ice_sets = Some([4096, 4160, 4224]);
        }
        view.editor.attach(&scene);
        mission::seed(view.editor.document_mut_for_test().unwrap()).unwrap();
        match panel {
            Panel::Library(tab) => view.editor.show_library(tab, "", ""),
            Panel::Terrain(mode) => view.editor.activate_terrain_mode(mode),
            Panel::Tool(tool) => view.editor.tool = tool,
            Panel::Object => {
                let id = view
                    .editor
                    .document_mut_for_test()
                    .unwrap()
                    .add_record("Structures", [18, 20], "Neutral", "GAPOWR")
                    .unwrap();
                view.editor.commit(&scene, "fixture building");
                view.editor.select(Some(id));
            }
            Panel::Region => view.editor.tool = Tool::Region,
            Panel::Settings => view.workbench.settings = true,
            Panel::New => view.workbench.new_map = true,
            Panel::Random => view.workbench.random_map = true,
            Panel::Unsaved => view.pending = Some(Leave::Close),
            Panel::Help => view.workbench.help = true,
            Panel::Playtest => view.workbench.playtest = true,
            Panel::Campaign => view
                .workbench
                .mission
                .campaign
                .smoke_open(&root.join("test.map")),
            Panel::MapProperties(tab) => {
                view.workbench.map_settings.open = true;
                view.workbench.map_settings.tab = tab;
            }
            Panel::Mission(kind) => {
                let id = mission::ids(view.editor.document().unwrap(), kind)
                    .first()
                    .cloned()
                    .unwrap_or_default();
                view.workbench.mission.navigate(&view.editor, kind, id);
            }
            Panel::BaseNodes => {
                let house = mission::ids(view.editor.document().unwrap(), Kind::House)[0].clone();
                view.workbench
                    .mission
                    .navigate(&view.editor, Kind::House, house.clone());
                view.workbench.mission.base.start(house);
            }
        }
        view.scene = Some(scene);
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let canvas = std::cell::Cell::new(egui::Rect::NOTHING);
        let mut directory = String::from("D:/YR");
        let mut workspace = crate::workspace::Workspace::default();
        let mut harness = crate::test_support::harness()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_max_steps(12)
            .with_size([1280., 800.])
            .build_ui(|ui| {
                egui::Panel::top("actions").show(ui, |ui| {
                    ui.horizontal(|ui| view.toolbar(ui, &directory));
                    view.action_bar(ui, &directory);
                });
                egui::Panel::bottom("status").show(ui, |ui| view.status_bar(ui));
                egui::CentralPanel::default()
                    .frame(egui::Frame::new())
                    .show(ui, |ui| {
                        workspace.show(ui, &mut view, None);
                        canvas.set(workspace.panel_rects(&view, ui.available_width())[3]);
                    });
                view.settings_dialogs(ui.ctx(), &mut directory);
                view.dialogs(ui.ctx());
            });
        for size in [[1280., 800.], [900., 600.]] {
            harness.set_size(size.into());
            harness.run();
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
            assert!(
                bounds.contains_rect(canvas.get())
                    && canvas.get().width() > 200.
                    && canvas.get().height() > 200.,
                "{name}: canvas squeezed: {:?}",
                canvas.get()
            );
            let id = match panel {
                Panel::Settings => Some("project-settings"),
                Panel::New => Some("new-map"),
                Panel::Random => Some("random-map"),
                Panel::Unsaved => Some("unsaved-map"),
                Panel::Help => Some("interaction-help"),
                Panel::Playtest => Some("playtest-settings"),
                Panel::Mission(_) => Some("mission-authoring"),
                Panel::Campaign => Some("campaign-project"),
                Panel::BaseNodes => Some("base-nodes-canvas"),
                Panel::MapProperties(_) => Some("map-properties"),
                _ => None,
            };
            if let Some(id) = id {
                let rect = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique(id)))
                    .unwrap();
                assert!(
                    bounds.expand(1.).contains_rect(rect),
                    "{name}: {rect:?} outside {bounds:?}"
                );
            }
            #[cfg(feature = "ui-test-video")]
            {
                let output =
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-layout-audit");
                std::fs::create_dir_all(&output).unwrap();
                harness
                    .render()
                    .unwrap()
                    .save(output.join(format!("{language:?}-{name}-{}.png", size[0])))
                    .unwrap();
            }
        }
        drop(harness);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before,
            "{name}: document changed"
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn resource_settings_controls_stay_inside_viewport_after_resize() {
    use ra2_map_assets::map_resources::{MapResources, ResourcePath};
    let (mut view, root) = view();
    let map = root.join("resource-layout.map");
    std::fs::write(&map, b"[Map]\n").unwrap();
    MapResources {
        directories: vec![ResourcePath::map(root.canonicalize().unwrap())],
        ..Default::default()
    }
    .write(&map)
    .unwrap();
    view.name = map.display().to_string();
    view.show_project_settings();
    let mut directory = String::from("D:/YR");
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_size([1280., 800.])
        .build_ui(|ui| view.settings_dialogs(ui.ctx(), &mut directory));
    for size in [[1280., 800.], [900., 600.], [1280., 800.]] {
        harness.set_size(size.into());
        harness.run();
        let dialog = harness
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("project-settings")))
            .unwrap();
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
        assert!(
            bounds.contains_rect(dialog),
            "settings outside viewport: {dialog:?}"
        );
        assert!(
            dialog.width() >= 640.,
            "remembered settings width is too small: {dialog:?}"
        );
        let add = harness
            .get_by_label(crate::i18n::tr!(settings.add_asset_folder))
            .rect();
        assert!(
            dialog.contains_rect(add),
            "resource actions outside dialog: {add:?}"
        );
        #[cfg(feature = "ui-test-video")]
        {
            let output =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/resource-settings-layout");
            std::fs::create_dir_all(&output).unwrap();
            harness
                .render()
                .unwrap()
                .save(output.join(format!("settings-{}.png", size[0])))
                .unwrap();
        }
    }
    drop(harness);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn docking_keeps_navigator_extent_until_canvas_is_actually_hidden() {
    let (mut view, _, root) = flat_authoring_view();
    let mut workspace = crate::workspace::Workspace::default();
    let ctx = egui::Context::default();
    setup(&ctx);
    for _ in 0..3 {
        crate::test_support::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280., 800.),
                )),
                ..Default::default()
            },
            |ui| {
                workspace.show(ui, &mut view, None);
            },
        );
    }
    let extent = view.workbench.canvas_extent.unwrap();
    view.clear_workspace_rects();
    assert!(view.workbench.canvas_rect.is_none());
    assert_eq!(
        view.workbench.canvas_extent,
        Some(extent),
        "navigator needs previous measured canvas, not full window"
    );
    view.finish_workspace_frame();
    assert!(
        view.workbench.canvas_extent.is_none(),
        "inactive canvas must not expose stale geometry"
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn publish_map_button_and_file_menu_follow_export_state() {
    use egui_kittest::kittest::NodeT as _;
    let (mut view, root) = view();
    let scene = terrain_scene();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_accessibility_check(false)
        .with_context_setup(setup)
        .with_size([1280., 800.])
        .build_ui_state(
            |ui, view| {
                ui.horizontal(|ui| view.toolbar(ui, "D:/YR"));
                view.action_bar(ui, "D:/YR");
            },
            view,
        );
    harness.run();
    assert!(
        !harness
            .get_by_label("发布地图")
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label("文件").click();
    harness.run();
    assert!(
        !harness
            .get_by_label("发布地图…")
            .accesskit_node()
            .is_disabled()
    );
    harness.state_mut().editor.exporting = true;
    harness.run();
    assert!(
        harness
            .get_by_label("发布地图…")
            .accesskit_node()
            .is_disabled()
    );
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}
