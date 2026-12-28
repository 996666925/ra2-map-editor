use super::*;
use eframe::Storage as _;
use egui_kittest::kittest::Queryable as _;

#[derive(Default)]
struct Storage(std::collections::BTreeMap<String, String>);
impl eframe::Storage for Storage {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.to_owned(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }
    fn flush(&mut self) {}
}

#[test]
fn docking_default_layouts_and_minimum_partition() {
    for i in 0..4 {
        let kind = Kind::at(i);
        assert!(Layout::new(kind).valid(kind));
    }
    assert_eq!(
        fit_lengths(&[1., 1.], &[200., 100.], 400.),
        vec![200., 200.]
    );
    assert_eq!(
        fit_lengths(&[1., 9.], &[200., 100.], 400.),
        vec![200., 200.]
    );
    assert_eq!(fit_lengths(&[1., 1.], &[200., 100.], 150.), vec![100., 50.]);
}

#[test]
fn docking_v1_upgrade_preserves_split_sizes_and_hidden_panels() {
    let mut storage = Storage::default();
    let mut saved = Saved {
        version: 1,
        layouts: std::array::from_fn(|index| Layout::base(Kind::at(index))),
    };
    for layout in &mut saved.layouts[..2] {
        layout.set_visibility(Pane::Materials, false);
        let root = layout.tree.root.unwrap();
        let Some(Tile::Container(Container::Linear(split))) = layout.tree.tiles.get_mut(root)
        else {
            panic!("expected a horizontal split");
        };
        split.shares[split.children[0]] = 312.;
    }
    eframe::set_value(&mut storage, STORAGE_KEY, &saved);
    let restored = Workspace::restore(Some(&storage));
    for (index, layout) in restored.layouts.iter().enumerate() {
        let kind = Kind::at(index);
        assert!(layout.valid(kind));
        if !kind.interface {
            let root = layout.tree.root.unwrap();
            let Some(Tile::Container(Container::Linear(split))) = layout.tree.tiles.get(root)
            else {
                panic!("expected a horizontal split");
            };
            assert_eq!(split.shares[split.children[0]], 312.);
            assert!(layout.hidden.contains(&Pane::Materials));
            assert_eq!(
                tab_parent(layout, Pane::Tools) == tab_parent(layout, Pane::Hierarchy),
                kind.compact
            );
        }
    }
    restored.save(&mut storage);
    let reopened = Workspace::restore(Some(&storage));
    assert_eq!(
        serde_json::to_value(&restored.layouts).unwrap(),
        serde_json::to_value(&reopened.layouts).unwrap()
    );
}

#[test]
fn docking_storage_roundtrip_and_corrupt_layout_fallback() {
    let mut workspace = Workspace::default();
    workspace.layouts[0].hidden.insert(Pane::Inspector);
    let mut storage = Storage::default();
    workspace.save(&mut storage);
    let restored = Workspace::restore(Some(&storage));
    assert_eq!(restored.layouts[0].hidden, workspace.layouts[0].hidden);
    for (i, layout) in restored.layouts.iter().enumerate() {
        assert!(layout.valid(Kind::at(i)));
        assert_eq!(layout.tree.id(), Kind::at(i).id());
    }
    for damage in 0..10 {
        let mut saved = Saved {
            version: VERSION,
            layouts: workspace.layouts.clone(),
        };
        let layout = &mut saved.layouts[0];
        match damage {
            0 => layout.tree.root = None,
            1 => {
                let root = layout.tree.root.unwrap();
                if let Some(Tile::Container(container)) = layout.tree.tiles.get_mut(root) {
                    container.add_child(root);
                }
            }
            2 => {
                let id = layout.pane_id(Pane::Map).unwrap();
                layout.tree.tiles.remove(id);
            }
            3 => {
                layout.hidden.insert(Pane::Map);
            }
            4 => {
                let root = layout.tree.root.unwrap();
                if let Some(Tile::Container(Container::Linear(linear))) =
                    layout.tree.tiles.get_mut(root)
                {
                    linear.shares[linear.children[0]] = -1.;
                }
            }
            5 => {
                let _ = layout.tree.tiles.insert_pane(Pane::Tools);
            }
            6 => {
                let root = layout.tree.root.unwrap();
                if let Some(Tile::Container(container)) = layout.tree.tiles.get_mut(root) {
                    container.add_child(TileId(u64::MAX));
                }
            }
            7 => {
                let root = layout.tree.root.unwrap();
                let tile = layout.tree.tiles.remove(root).unwrap();
                layout.tree.root = Some(TileId(u64::MAX));
                layout.tree.tiles.insert(TileId(u64::MAX), tile);
            }
            8 => {
                let id = layout.pane_id(Pane::Inspector).unwrap();
                layout.tree.tiles.insert(id, Tile::Pane(Pane::Map));
            }
            9 => {
                let parent = tab_parent(layout, Pane::Map);
                if let Some(Tile::Container(Container::Tabs(tabs))) =
                    layout.tree.tiles.get_mut(parent)
                {
                    tabs.active = Some(TileId(u64::MAX));
                }
            }
            _ => unreachable!(),
        }
        eframe::set_value(&mut storage, STORAGE_KEY, &saved);
        let repaired = Workspace::restore(Some(&storage));
        assert!(repaired.layouts[0].valid(Kind::at(0)), "damage {damage}");
        assert!(
            repaired.layouts[0].hidden.is_empty(),
            "invalid layouts reset independently"
        );
    }
    eframe::set_value(
        &mut storage,
        STORAGE_KEY,
        &Saved {
            version: VERSION + 1,
            layouts: workspace.layouts,
        },
    );
    assert!(
        Workspace::restore(Some(&storage)).layouts[0]
            .hidden
            .is_empty()
    );
    storage.set_string(STORAGE_KEY, "not a layout".into());
    assert!(Workspace::restore(Some(&storage)).layouts[0].valid(Kind::at(0)));
}

#[test]
fn docking_temporary_visibility_preserves_tree_and_shares() {
    let mut layout = Layout::new(Kind::at(0));
    layout.constrain(egui::vec2(1280., 650.));
    let original = serde_json::to_value(&layout.tree).unwrap();
    layout.sync_visibility(false);
    for _ in 0..20 {
        layout.constrain(egui::vec2(1280., 650.));
    }
    assert!(
        !layout
            .tree
            .is_visible(layout.pane_id(Pane::Materials).unwrap())
    );
    layout.sync_visibility(true);
    assert_eq!(serde_json::to_value(&layout.tree).unwrap(), original);
    layout.hidden.insert(Pane::Materials);
    layout.sync_visibility(true);
    assert!(
        !layout
            .tree
            .is_visible(layout.pane_id(Pane::Materials).unwrap())
    );
    layout.reveal(Pane::Materials);
    assert!(
        layout
            .tree
            .is_visible(layout.pane_id(Pane::Materials).unwrap())
    );
}

struct State {
    workspace: Workspace,
    view: MapView,
}

fn harness() -> (egui_kittest::Harness<'static, State>, std::path::PathBuf) {
    harness_with_margin(0)
}

fn harness_with_margin(margin: i8) -> (egui_kittest::Harness<'static, State>, std::path::PathBuf) {
    let (mut view, root) = crate::test_support::map_view();
    let scene = crate::test_support::terrain_scene();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    let harness = egui_kittest::Harness::<State>::builder()
        .with_context_setup(|ctx| {
            theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_accessibility_check(false)
        .with_max_steps(24)
        .with_size([1280., 800.])
        .build_ui_state(
            move |ui, state| {
                egui::Panel::top("workspace-test-menu")
                    .show(ui, |ui| state.workspace.menu(ui, &state.view));
                if state.view.layout_workspace_active() {
                    egui::Panel::top("workspace-test-interface-toolbar")
                        .show(ui, |ui| state.view.layout_toolbar(ui));
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().inner_margin(margin))
                    .show(ui, |ui| {
                        state.workspace.show(ui, &mut state.view, None);
                    });
            },
            State {
                workspace: Workspace::default(),
                view,
            },
        );
    (harness, root)
}

fn document(state: &State) -> Vec<u8> {
    state
        .view
        .editor
        .document()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap()
}

fn tab_parent(layout: &Layout, pane: Pane) -> TileId {
    let id = layout.pane_id(pane).unwrap();
    layout
        .tree
        .tiles
        .iter()
        .find_map(|(id, tile)| match tile {
            Tile::Container(Container::Tabs(tabs))
                if tabs.children.contains(&layout.pane_id(pane).unwrap()) =>
            {
                Some(*id)
            }
            _ => None,
        })
        .unwrap_or(id)
}

#[test]
fn docking_real_drag_resize_menu_reset_and_compact_preserve_document() {
    let (mut harness, root) = harness();
    harness.run();
    let before = document(harness.state());
    let initial_desktop = serde_json::to_value(&harness.state().workspace.layouts[0]).unwrap();
    // A pointer drag across the map must dock the inspector without painting.
    let start = harness
        .get_by_role_and_label(egui::accesskit::Role::Button, tr!(common.inspector))
        .rect()
        .center();
    let tools = harness
        .state()
        .workspace
        .panel_rects(&harness.state().view, 1280.)[0];
    harness.hover_at(start);
    harness.run();
    harness.drag_at(start);
    harness.run();
    harness.hover_at(egui::pos2(630., 330.));
    harness.run();
    assert_eq!(document(harness.state()), before);
    harness.hover_at(tools.center());
    harness.run();
    harness.drop_at(tools.center());
    harness.run();
    let layout = &harness.state().workspace.layouts[0];
    assert_eq!(
        tab_parent(layout, Pane::Tools),
        tab_parent(layout, Pane::Inspector)
    );
    assert!(layout.valid(Kind::at(0)));
    assert_eq!(document(harness.state()), before);

    // Hidden panels are reactivated by the menu without creating duplicate panes.
    harness.get_by_label(tr!(workspace.workspace)).click();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::CheckBox, tr!(common.inspector))
        .click();
    harness.run();
    assert!(
        harness.state().workspace.layouts[0]
            .hidden
            .contains(&Pane::Inspector)
    );
    harness.get_by_label(tr!(workspace.workspace)).click();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::CheckBox, tr!(common.inspector))
        .click();
    harness.run();
    assert!(
        !harness.state().workspace.layouts[0]
            .hidden
            .contains(&Pane::Inspector)
    );
    harness.get_by_label(tr!(workspace.workspace)).click();
    harness.run();
    harness
        .get_by_label(tr!(workspace.reset_workspace_layout))
        .click();
    harness.run();
    assert_eq!(
        serde_json::to_value(&harness.state().workspace.layouts[0]).unwrap(),
        initial_desktop
    );

    for size in [[900., 600.], [1280., 800.], [800., 600.], [1280., 800.]] {
        harness.set_size(size.into());
        harness.run();
        let state = harness.state();
        let rect = state.workspace.panel_rects(&state.view, size[0])[3];
        assert!(
            rect.width() > 200. && rect.height() > 200.,
            "{size:?}: {rect:?}"
        );
        assert_eq!(
            serde_json::to_value(&state.workspace.layouts[0]).unwrap(),
            initial_desktop
        );
    }
    assert_eq!(document(harness.state()), before);
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn docking_inactive_canvas_clears_geometry_and_menu_can_reactivate_it() {
    let (mut harness, root) = harness();
    harness.run();
    let state = harness.state_mut();
    let layout = &mut state.workspace.layouts[0];
    let canvas_parent = tab_parent(layout, Pane::Map);
    let inspector = layout.pane_id(Pane::Inspector).unwrap();
    layout
        .tree
        .move_tile_to_container(inspector, canvas_parent, 1, true);
    layout.reveal(Pane::Inspector);
    harness.run();
    assert!(!harness.state().view.workspace_has_canvas());
    harness.get_by_label(tr!(workspace.workspace)).click();
    harness.run();
    harness
        .get_by_role_and_label(
            egui::accesskit::Role::Button,
            tr!(workspace.return_map_canvas),
        )
        .click();
    harness.run();
    assert!(harness.state().view.workspace_has_canvas());
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn docking_canvas_is_fixed_and_close_preserves_pane_for_reopen() {
    let (mut harness, root) = harness();
    harness.run();
    let before = document(harness.state());
    let initial = serde_json::to_value(&harness.state().workspace.layouts[0]).unwrap();
    let start = harness
        .get_by_role_and_label(egui::accesskit::Role::Button, tr!(workspace.map_canvas))
        .rect()
        .center();
    let end = harness
        .state()
        .workspace
        .panel_rects(&harness.state().view, 1280.)[0]
        .center();
    harness.hover_at(start);
    harness.run();
    harness.drag_at(start);
    harness.run();
    harness.hover_at(end);
    harness.run();
    harness.drop_at(end);
    harness.run();
    assert_eq!(
        serde_json::to_value(&harness.state().workspace.layouts[0]).unwrap(),
        initial
    );

    let inspector = harness
        .state()
        .workspace
        .panel_rects(&harness.state().view, 1280.)[1];
    harness
        .get_all_by_role_and_label(egui::accesskit::Role::Button, tr!(common.close))
        .find(|node| inspector.contains(node.rect().center()))
        .unwrap()
        .click();
    harness.run();
    let layout = &harness.state().workspace.layouts[0];
    assert!(layout.hidden.contains(&Pane::Inspector));
    assert!(layout.pane_id(Pane::Inspector).is_some());
    assert!(layout.valid(Kind::at(0)));
    harness.get_by_label(tr!(workspace.workspace)).click();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::CheckBox, tr!(common.inspector))
        .click();
    harness.run();
    assert!(
        !harness.state().workspace.layouts[0]
            .hidden
            .contains(&Pane::Inspector)
    );
    assert_eq!(document(harness.state()), before);
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn docking_relocated_layout_survives_storage_and_size_changes() {
    let (mut harness, root) = harness();
    harness.run();
    let before = document(harness.state());
    let layout = &mut harness.state_mut().workspace.layouts[0];
    let tools = tab_parent(layout, Pane::Tools);
    let inspector = layout.pane_id(Pane::Inspector).unwrap();
    layout
        .tree
        .move_tile_to_container(inspector, tools, 1, true);
    layout.reveal(Pane::Inspector);
    harness.run();
    let original = serde_json::to_value(&harness.state().workspace.layouts[0]).unwrap();
    let mut storage = Storage::default();
    harness.state().workspace.save(&mut storage);
    harness.state_mut().workspace = Workspace::restore(Some(&storage));
    harness.run();
    assert_eq!(
        serde_json::to_value(&harness.state().workspace.layouts[0]).unwrap(),
        original
    );
    let layout = &harness.state().workspace.layouts[0];
    assert_eq!(
        tab_parent(layout, Pane::Inspector),
        tab_parent(layout, Pane::Tools)
    );
    assert!(layout.valid(Kind::at(0)));
    harness.set_size([900., 600.].into());
    harness.run();
    assert_eq!(
        serde_json::to_value(&harness.state().workspace.layouts[0]).unwrap(),
        original
    );
    harness.set_size([1280., 800.].into());
    harness.run();
    assert_eq!(
        serde_json::to_value(&harness.state().workspace.layouts[0]).unwrap(),
        original
    );
    assert_eq!(document(harness.state()), before);
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn docking_breakpoint_menu_and_content_choose_the_same_layout() {
    for width in [1049., 1050., 1055.] {
        // Real panel padding used to select a different size class than the header.
        let (mut harness, root) = harness_with_margin(8);
        harness.set_size([width, 800.].into());
        harness.run();
        let index = usize::from(width < COMPACT_WIDTH);
        harness.get_by_label(tr!(workspace.workspace)).click();
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, tr!(common.inspector))
            .click();
        harness.run();
        let layout = &harness.state().workspace.layouts[index];
        assert!(layout.hidden.contains(&Pane::Inspector), "width {width}");
        assert!(
            !layout
                .tree
                .is_visible(layout.pane_id(Pane::Inspector).unwrap()),
            "menu must hide the rendered inspector at width {width}"
        );
        assert!(
            harness.state().workspace.layouts[1 - index]
                .hidden
                .is_empty()
        );
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn interface_preview_uses_the_workspace_and_escape_restores_the_docks() {
    use crate::map_ui_layout::view::PaintedCanvas;

    let (mut harness, root) = harness();
    harness.run();
    harness.get_by_label(tr!(workspace.map_interface)).click();
    harness.run();
    let before = document(harness.state());
    let layout = serde_json::to_value(&harness.state().workspace.layouts[2]).unwrap();
    let original = PaintedCanvas::read(&harness.ctx).unwrap();
    #[cfg(feature = "ui-test-video")]
    {
        let output = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/map-interface-editor");
        std::fs::create_dir_all(&output).unwrap();
        harness
            .render()
            .unwrap()
            .save(output.join("workspace-docked.png"))
            .unwrap();
    }
    harness.get_by_label(tr!(common.preview)).click();
    harness.run();
    let preview = PaintedCanvas::read(&harness.ctx).unwrap();
    assert!(preview.configuration.preview_only);
    assert!(preview.visible.width() > original.visible.width());
    assert!(
        harness
            .query_by_label(tr!(layout.search_components))
            .is_none()
    );
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.state().view.layout_workspace_active());
    assert!(
        harness
            .query_by_label(tr!(layout.search_components))
            .is_some()
    );
    assert_eq!(
        PaintedCanvas::read(&harness.ctx).unwrap().screen,
        original.screen
    );
    assert_eq!(
        serde_json::to_value(&harness.state().workspace.layouts[2]).unwrap(),
        layout
    );
    assert_eq!(document(harness.state()), before);
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn docking_map_and_interface_layouts_are_independent_without_document_edits() {
    let (mut harness, root) = harness();
    harness.run();
    let before = document(harness.state());
    harness.get_by_label(tr!(workspace.workspace)).click();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::CheckBox, tr!(common.inspector))
        .click();
    harness.run();
    let map_layout = serde_json::to_value(&harness.state().workspace.layouts[0]).unwrap();
    harness.get_by_label(tr!(workspace.map_interface)).click();
    harness.run();
    assert!(harness.state().view.layout_workspace_active());
    assert!(!harness.state().view.workspace_has_canvas());
    harness.get_by_label(tr!(workspace.workspace)).click();
    harness.run();
    harness
        .get_by_role_and_label(
            egui::accesskit::Role::CheckBox,
            tr!(workspace.interface_properties),
        )
        .click();
    harness.run();
    assert!(
        harness.state().workspace.layouts[2]
            .hidden
            .contains(&Pane::Properties)
    );
    let interface_layout = serde_json::to_value(&harness.state().workspace.layouts[2]).unwrap();
    harness.get_by_label(tr!(settings.return_map)).click();
    harness.run();
    assert!(!harness.state().view.layout_workspace_active());
    assert!(harness.state().view.workspace_has_canvas());
    assert_eq!(
        serde_json::to_value(&harness.state().workspace.layouts[0]).unwrap(),
        map_layout
    );
    harness.get_by_label(tr!(workspace.map_interface)).click();
    harness.run();
    assert_eq!(
        serde_json::to_value(&harness.state().workspace.layouts[2]).unwrap(),
        interface_layout
    );
    assert_eq!(document(harness.state()), before);
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn hierarchy_search_locates_objects_in_both_layouts_without_editing_the_map() {
    use crate::editing::Tool;
    let (mut harness, root) = harness();
    let view = &mut harness.state_mut().view;
    let id = view
        .editor
        .document_mut_for_test()
        .unwrap()
        .add_record("Units", [20, 20], "Neutral", "HTNK")
        .unwrap();
    view.editor
        .commit(view.scene.as_ref().unwrap(), "place unit");
    let marker = view
        .editor
        .marker_geometry()
        .iter()
        .find(|m| m.id == id)
        .unwrap();
    let label = format!("{} · 20,20", marker.label);
    let before = document(harness.state());
    for compact in [false, true] {
        let editor = &mut harness.state_mut().view.editor;
        editor.select(None);
        editor.activate_tool(Tool::Terrain);
        assert_eq!(editor.tool, Tool::Terrain);
        harness.run();
        if compact {
            harness.set_size([900., 600.].into());
            harness.run();
            harness.get_by_label(tr!(workspace.scene_hierarchy)).click();
            harness.run();
            harness.get_by_label(tr!(common.clear_search)).click();
            harness.run();
        }
        harness.get_by_label(tr!(workspace.search_scene)).click();
        harness.run();
        let query = if compact { "20,20" } else { "htnk" };
        harness
            .get_by_label(tr!(workspace.search_scene))
            .type_text(query);
        harness.run();
        assert_eq!(
            harness
                .get_by_label(tr!(workspace.search_scene))
                .value()
                .as_deref(),
            Some(query)
        );
        assert!(harness.query_by_label("WP 0 · 13,20").is_none());
        harness.get_by_label(&label).click();
        harness.run();
        let state = harness.state();
        assert_eq!(state.view.editor.selected, Some(id));
        assert_eq!(state.view.editor.tool, Tool::Select);
        assert!(harness.query_by_label(tr!(map.selection)).is_some());
        assert_eq!(document(state), before);
    }
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn docking_active_tab_uses_the_panel_fill_across_its_full_width() {
    let (mut harness, root) = harness();
    harness.run();
    let rect = harness
        .get_by_role_and_label(egui::accesskit::Role::Button, tr!(workspace.map_canvas))
        .rect();
    let shapes = &harness.output().shapes;
    assert_ne!(theme::PANEL, theme::TAB_BAR);
    assert!(
        shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(fill)
            if fill.fill == theme::PANEL && fill.rect == rect)
        }),
        "active tab must connect to the panel across its entire hit area"
    );
    assert!(
        !shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::LineSegment { points, stroke }
            if stroke.color == theme::ACCENT && points[0].y == points[1].y
                && points.iter().all(|p| rect.contains(*p) && p.y >= rect.bottom() - 3.))
        }),
        "reserve accent underlines for page navigation"
    );
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn docking_legacy_collapsed_materials_restores_without_a_reopen_strip() {
    #[derive(Serialize)]
    struct LegacySaved {
        version: u32,
        layouts: [Layout; 4],
        materials_collapsed: bool,
    }
    let mut legacy = LegacySaved {
        version: VERSION,
        layouts: Workspace::default().layouts,
        materials_collapsed: true,
    };
    legacy.layouts[0].hidden.insert(Pane::Inspector);
    let mut storage = Storage::default();
    eframe::set_value(&mut storage, STORAGE_KEY, &legacy);
    let restored = Workspace::restore(Some(&storage));
    assert!(restored.layouts[0].hidden.contains(&Pane::Inspector));
    let materials = restored.layouts[0].pane_id(Pane::Materials).unwrap();
    assert!(restored.layouts[0].tree.is_visible(materials));
    restored.save(&mut storage);
    assert!(
        !storage
            .get_string(STORAGE_KEY)
            .unwrap()
            .contains("materials_collapsed")
    );
}

#[test]
fn docking_materials_close_and_menu_restore_preserve_position() {
    let (mut harness, root) = harness();
    harness.run();
    let before = document(harness.state());
    let initial = serde_json::to_value(&harness.state().workspace.layouts[0]).unwrap();
    assert!(harness.query_by_label("收起地形素材").is_none());
    assert!(harness.query_by_label("展开地形素材").is_none());
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, tr!(workspace.terrain_tiles))
        .click();
    harness.run();
    let tab = harness
        .get_by_role_and_label(egui::accesskit::Role::Button, tr!(workspace.terrain_tiles))
        .rect();
    harness
        .get_all_by_label(tr!(common.close))
        .find(|node| tab.contains_rect(node.rect()))
        .expect("materials tab close button")
        .click();
    harness.run();
    assert!(
        harness.state().workspace.layouts[0]
            .hidden
            .contains(&Pane::Materials)
    );
    harness.get_by_label(tr!(workspace.workspace)).click();
    harness.run();
    harness
        .get_by_role_and_label(
            egui::accesskit::Role::CheckBox,
            tr!(workspace.terrain_tiles),
        )
        .click();
    harness.run();
    assert_eq!(
        serde_json::to_value(&harness.state().workspace.layouts[0]).unwrap(),
        initial
    );
    assert_eq!(document(harness.state()), before);
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}
