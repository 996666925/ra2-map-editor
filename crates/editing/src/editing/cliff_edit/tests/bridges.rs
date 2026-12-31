use super::*;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[test]
fn mirrored_high_bridges_use_directional_heads_and_decks_in_one_transaction() {
    use ra2_map_scene::{
        bridge_tools::{self, BridgeKind},
        cliff_tools,
    };
    let fixture = ra2_map_assets::test_support::Fixture::with_joining();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = crate::map::load_scene_bytes(
        &mut install,
        "mirrored-bridge.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 80,
            height: 80,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut editor, _, root) = editor();
    editor.attach(&scene);
    let swap = |[x, y]: Cell| [y, x];
    let doc = editor.session.document.as_mut().unwrap();
    // The source and reflected banks are deliberately disjoint.
    for (a, b) in [([66, 48], [80, 63]), ([94, 48], [110, 63])] {
        for (a, b) in [(a, b), (swap(a), swap(b))] {
            cliff_tools::plan(doc, &scene, cliff_tools::rectangle(a, b), 4)
                .unwrap()
                .apply(doc)
                .unwrap();
        }
    }
    doc.commit("both banks");
    let before = doc.snapshot().bytes().unwrap();
    let mut reference = doc.fork();
    let (a, b) = ([78, 55], [97, 55]);
    for (a, b) in [(a, b), (swap(a), swap(b))] {
        bridge_tools::plan(&reference, &scene, a, b, BridgeKind::HighConcrete)
            .unwrap()
            .apply(&mut reference)
            .unwrap();
    }
    editor.symmetry = SymmetryMode::Vertical;
    editor.activate_terrain_mode(TerrainMode::Bridge);
    editor.pointer(&scene, Some(a), true, true, false, None);
    editor.pointer(&scene, Some(b), false, true, false, None);
    let preview = editor.plateau_preview_plan(&scene, b).unwrap();
    assert!(preview.overlays.values().any(|&v| v == (24, 0)));
    assert!(preview.overlays.values().any(|&v| v == (25, 9)));
    editor.pointer(&scene, Some(b), false, false, true, None);
    let after = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    assert!(
        after == reference.snapshot().bytes().unwrap(),
        "{}",
        editor.status
    );
    editor.history(false, &scene);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn rejected_mirrored_bridge_does_not_leave_the_source_bridge_behind() {
    let scene = scene();
    let (mut editor, _, root) = editor();
    editor.attach(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    doc.set(Target::Overlay([27, 36]), Some(Value::Overlay(1, 0)))
        .unwrap();
    doc.commit("block only the reflected deck");
    let before = doc.snapshot().bytes().unwrap();
    editor.symmetry = SymmetryMode::Vertical;
    editor.bridge_kind = bridge_tools::BridgeKind::LowWood;
    editor.activate_terrain_mode(TerrainMode::Bridge);
    editor.pointer(&scene, Some([30, 27]), true, true, false, None);
    editor.pointer(&scene, Some([43, 27]), false, true, false, None);
    assert!(editor.plateau_preview_plan(&scene, [43, 27]).is_err());
    editor.pointer(&scene, Some([43, 27]), false, false, true, None);
    assert!(editor.status.contains("27,36"), "{}", editor.status);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn bridge_gesture_freezes_type_previews_and_commits_all_rows_once() {
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    e.tool = Tool::Terrain;
    e.terrain_mode = TerrainMode::Bridge;
    e.bridge_kind = ra2_map_scene::bridge_tools::BridgeKind::LowWood;
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.pointer(&scene, Some([30, 30]), true, true, false, None);
    let p = e
        .gesture
        .plateau
        .generate(
            e.session.document.as_ref().unwrap(),
            &scene,
            [42, 30],
            CutOptions::default(),
        )
        .unwrap();
    assert_eq!(p.overlays.len(), 39);
    let same = e
        .gesture
        .plateau
        .generate(
            e.session.document.as_ref().unwrap(),
            &scene,
            [42, 30],
            CutOptions::default(),
        )
        .unwrap();
    assert!(Arc::ptr_eq(&p, &same));
    let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        e.terrain_preview(
            ui.painter(),
            &scene,
            ui.max_rect(),
            &crate::camera::MapCamera {
                center: scene.bounds.center(),
                zoom: 0.3,
            },
            Some([42, 30]),
        )
    });
    assert!(!output.shapes.is_empty());
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    e.bridge_kind = ra2_map_scene::bridge_tools::BridgeKind::HighConcrete;
    e.pointer(&scene, Some([42, 30]), false, false, true, None);
    for (&at, &v) in &p.overlays {
        assert_eq!(e.session.document.as_ref().unwrap().overlay(at), v);
    }
    e.history(false, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn repair_hut_captions_keep_their_size_and_separate_when_zoomed_out() {
    let (mut editor, ctx, root) = editor();
    let scene = scene();
    editor.attach(&scene);
    editor.activate_terrain_mode(TerrainMode::Bridge);
    editor.bridge_kind = ra2_map_scene::bridge_tools::BridgeKind::LowWood;
    editor.bridge_repair_huts = true;
    editor.pointer(&scene, Some([30, 30]), true, true, false, None);
    let end = [42, 30];
    editor.pointer(&scene, Some(end), false, true, false, None);
    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1080., 720.));
    let mut render = |zoom| {
        let camera = crate::camera::MapCamera {
            center: object_markers::cell_center([36, 30], 4),
            zoom,
        };
        let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            editor.plateau_preview(
                ui.painter(),
                &scene,
                &mut MarkerLabels::new(viewport),
                &camera,
                end,
                false,
            );
        });
        let captions: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == tr!(terrain.r) => {
                    Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(captions.len(), 2);
        assert!(!captions[0].expand(6.).intersects(captions[1].expand(6.)));
        captions[0].size()
    };
    assert!((render(0.04) - render(1.25)).length() < 0.01);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn bridge_option_adds_two_neutral_repair_huts_in_the_same_undo_step() {
    let (mut editor, _, root) = editor();
    let scene = scene();
    editor.attach(&scene);
    editor.activate_terrain_mode(TerrainMode::Bridge);
    let mut configuration = editor.terrain_configuration();
    configuration.bridge_kind = ra2_map_mcp::contracts::BridgeKind::LowWood;
    configuration.bridge_repair_huts = true;
    editor.publish_terrain_configuration(&configuration);
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();

    editor.pointer(&scene, Some([30, 30]), true, true, false, None);
    // The setting belongs to the active gesture and stays frozen after press.
    editor.bridge_repair_huts = false;
    editor.pointer(&scene, Some([42, 30]), false, true, false, None);
    let plan = editor.plateau_preview_plan(&scene, [42, 30]).unwrap();
    assert_eq!(
        editor
            .gesture
            .plateau
            .cache
            .preview
            .as_ref()
            .unwrap()
            .bridge_repair_huts
            .len(),
        2
    );
    editor.pointer(&scene, Some([42, 30]), false, false, true, None);

    let doc = editor.session.document.as_ref().unwrap();
    let huts: Vec<_> = doc
        .record_iter()
        .filter(|(_, record)| record.section == "Structures" && record.type_id() == "CABHUT")
        .collect();
    assert_eq!(huts.len(), 2);
    assert!(huts.iter().all(|(_, record)| {
        let fields = record.fields();
        fields.len() == 17
            && fields[0] == "Neutral"
            && fields[1] == "CABHUT"
            && fields[11] == "None"
            && fields[16] == "0"
    }));
    assert!(
        plan.overlays
            .keys()
            .all(|at| { huts.iter().all(|(_, hut)| hut.cell() != Some(*at)) })
    );

    editor.history(false, &scene);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn eraser_removes_whole_bridgeheads_and_undoes_the_complete_drag() {
    use ra2_map_scene::{
        bridge_tools::{self, BridgeKind},
        cliff_tools,
    };
    for axis in 0..2 {
        for kind in [BridgeKind::HighConcrete, BridgeKind::HighWood] {
            let f = ra2_map_assets::test_support::Fixture::with_joining();
            let scene = scene_from_fixture(&f, 4);
            let (mut e, _, root) = editor();
            e.attach(&scene);
            let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
            let doc = e.session.document.as_mut().unwrap();
            for (a, b) in [([28, 28], [39, 42]), ([52, 28], [65, 42])] {
                cliff_tools::plan(doc, &scene, cliff_tools::rectangle(rotate(a), rotate(b)), 4)
                    .unwrap()
                    .apply(doc)
                    .unwrap();
            }
            let bridge =
                bridge_tools::plan(doc, &scene, rotate([37, 35]), rotate([56, 35]), kind).unwrap();
            bridge.apply(doc).unwrap();
            e.commit(&scene, "bridge");
            let before = e
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap();
            let ids = scene.palette.tile_ids.unwrap();
            let heads: Vec<_> = bridge
                .cliffs
                .iter()
                .filter(|s| {
                    [ids.cliffs.bridge_set, ids.cliffs.wood_bridge_set]
                        .into_iter()
                        .flatten()
                        .any(|b| (b..b + 16).contains(&s.tile))
                })
                .collect();
            assert_eq!(heads.len(), 2);
            e.tool = Tool::Erase;
            e.erase_brush_size = 1;
            e.pointer(&scene, Some(rotate([37, 35])), true, true, false, None);
            e.history(false, &scene);
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                before,
                "cancelling an unfinished erase must restore both terrain and overlay"
            );
            // Retracting a Shift-constrained wide brush must restore a
            // bridgehead's terrain and anchor overlays, not only its deck.
            e.erase_brush_size = 2;
            e.brush_modifiers(egui::Modifiers::SHIFT);
            e.pointer(&scene, Some(rotate([45, 35])), true, true, false, None);
            e.pointer(&scene, Some(rotate([56, 35])), false, true, false, None);
            e.pointer(&scene, Some(rotate([46, 35])), false, false, true, None);
            let end = heads[1];
            let t = &scene.palette.templates[&(end.tile, 0)];
            for (sub, metadata) in t.cells.iter().enumerate() {
                if metadata.is_some() {
                    let at = [
                        end.origin[0] + sub as u16 % t.width,
                        end.origin[1] + sub as u16 / t.width,
                    ];
                    assert_eq!(
                        e.session.document.as_ref().unwrap().terrain(at),
                        bridge.edits.get(&at).copied()
                    );
                    if let Some(&overlay) = bridge.overlays.get(&at) {
                        assert_eq!(e.overlays.get(&at), Some(&overlay));
                    }
                }
            }
            e.history(false, &scene);
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                before
            );
            e.erase_brush_size = 1;
            e.brush_modifiers(egui::Modifiers::NONE);
            e.pointer(&scene, Some(rotate([37, 35])), true, true, false, None);
            e.pointer(&scene, Some(rotate([56, 35])), false, false, true, None);
            assert!(!e.status.starts_with("本笔未修改"), "{}", e.status);
            let doc = e.session.document.as_ref().unwrap();
            for head in heads {
                let t = &scene.palette.templates[&(head.tile, 0)];
                for (sub, c) in t.cells.iter().enumerate() {
                    if c.is_some() {
                        let at = [
                            head.origin[0] + sub as u16 % t.width,
                            head.origin[1] + sub as u16 / t.width,
                        ];
                        assert_ne!(
                            doc.terrain(at).unwrap().tile,
                            scene.catalog.raw_tiles[&head.tile]
                        );
                    }
                }
            }
            for at in bridge.overlays.keys() {
                assert_eq!(doc.overlay(*at), (NO_OVERLAY_ID, 0));
                assert!(!e.overlays.contains_key(at));
            }
            let after = doc.snapshot().bytes().unwrap();
            e.history(false, &scene);
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                before
            );
            e.history(true, &scene);
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                after
            );
            if axis == 0 && kind == BridgeKind::HighConcrete {
                e.history(false, &scene);
                e.erase_layers.terrain = true;
                e.erase_layers.height = true;
                e.pointer(&scene, Some([37, 35]), true, true, false, None);
                e.pointer(&scene, Some([56, 35]), false, false, true, None);
                let doc = e.session.document.as_ref().unwrap();
                let clear = TerrainValue {
                    level: 0,
                    ..terrain_tools::clear_terrain(&scene)
                };
                for at in cell_line([37, 35], [56, 35]) {
                    assert_eq!(doc.terrain(at), Some(clear));
                }
                assert!(
                    bridge
                        .overlays
                        .keys()
                        .all(|&at| doc.overlay(at) == (NO_OVERLAY_ID, 0))
                );
                e.history(false, &scene);
                assert_eq!(
                    e.session
                        .document
                        .as_ref()
                        .unwrap()
                        .snapshot()
                        .bytes()
                        .unwrap(),
                    before
                );
            }
            drop(e);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}

#[test]
fn multilayer_bridge_gesture_commits_preview_and_both_huts_as_one_edit() {
    use ra2_map_document::bridge_layers::Layers;
    use ra2_map_scene::cliff_tools;
    let fixture = ra2_map_assets::test_support::Fixture::with_joining();
    let scene = scene_from_fixture(&fixture, 4);
    let (mut e, _, root) = editor();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    for (a, b) in [([28, 28], [39, 42]), ([52, 28], [65, 42])] {
        cliff_tools::plan(doc, &scene, cliff_tools::rectangle(a, b), 4)
            .unwrap()
            .apply(doc)
            .unwrap();
    }
    doc.commit("banks");
    let before = doc.snapshot().bytes().unwrap();
    e.activate_terrain_mode(TerrainMode::Bridge);
    e.bridge_kind = bridge_tools::BridgeKind::HighWood;
    e.bridge_repair_huts = true;
    e.bridge_layers = true;
    let (a, b) = ([37, 35], [56, 35]);
    e.pointer(&scene, Some(a), true, true, false, None);
    e.pointer(&scene, Some(b), false, true, false, None);
    let preview = e.plateau_preview_plan(&scene, b).unwrap();
    assert!(!preview.overlays.is_empty());
    e.bridge_layers = false;
    e.pointer(&scene, Some(b), false, false, true, None);
    let doc = e.session.document.as_ref().unwrap();
    let layers = Layers::read(doc).unwrap();
    assert_eq!(layers.huts.len(), 2, "{}", e.status);
    assert_eq!(layers.art().count(), preview.overlays.len());
    assert!(
        preview
            .overlays
            .keys()
            .all(|&at| doc.overlay(at).0 == NO_OVERLAY_ID)
    );
    e.history(false, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn multilayer_bridge_panel_edits_only_selected_span_and_keeps_the_hut() {
    use egui_kittest::kittest::Queryable as _;
    use ra2_map_document::bridge_layers::{Condition, Layers, Span};
    let fixture = ra2_map_assets::test_support::Fixture::with_joining();
    let scene = scene_from_fixture(&fixture, 4);
    let (mut e, _, root) = editor();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::Bridge);
    e.bridge_kind = bridge_tools::BridgeKind::HighConcrete;
    let doc = e.session.document.as_mut().unwrap();
    let low = Layers::add(
        doc,
        Span {
            wood: false,
            start: [32, 35],
            end: [45, 35],
            level: 8,
        },
    )
    .unwrap();
    let high = Layers::add(
        doc,
        Span {
            wood: true,
            start: [32, 35],
            end: [32, 46],
            level: 12,
        },
    )
    .unwrap();
    let hut = doc
        .insert_record(Record {
            section: "Structures".into(),
            key: String::new(),
            value: b"Neutral,CABHUT,256,31,32,0,None,0,0,1,0,None,None,None,0,0,0".to_vec(),
            coordinate_radix: 1000,
            derelict: false,
        })
        .unwrap();
    Layers::read(doc)
        .unwrap()
        .bind(doc, [31, 32], low, false)
        .unwrap();
    doc.commit("crossing");
    let mut harness = egui_kittest::Harness::<Editor>::builder()
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_accessibility_check(false)
        .with_size([320., 620.])
        .build_ui_state(|ui, e| e.bridge_layer_options(ui, &scene), e);
    harness.run();
    assert!(harness.query_by_label("删除桥身").is_none());
    harness.get_by_label("多层高桥（VERA）").click();
    harness.run();
    for (label, state) in [
        ("受损", Condition::Damaged),
        ("完好", Condition::Intact),
        ("断开", Condition::Missing),
    ] {
        harness.get_by_label(label).click();
        harness.run();
        let doc = harness.state().session.document.as_ref().unwrap();
        let data = Layers::read(doc).unwrap();
        assert_eq!(data.condition(low, 0), state);
        assert_eq!(data.condition(high, 0), Condition::Intact);
        assert_eq!(data.huts.len(), 1);
        assert_eq!(
            harness.state().ui_state.layer_selection.row(doc),
            Some((data.spans[&low], 0))
        );
    }
    harness.get_by_label("解除绑定").click();
    harness.run();
    assert!(
        Layers::read(harness.state().session.document.as_ref().unwrap())
            .unwrap()
            .huts
            .is_empty()
    );
    harness.state_mut().history(false, &scene);
    harness.run();
    let before = harness
        .state()
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    harness.get_by_label("删除桥身").click();
    harness.run();
    let doc = harness.state().session.document.as_ref().unwrap();
    let data = Layers::read(doc).unwrap();
    assert!(data.huts.is_empty() && doc.record(hut).is_some());
    assert_eq!(data.spans.keys().copied().collect::<Vec<_>>(), vec![high]);
    harness.state_mut().history(false, &scene);
    assert_eq!(
        harness
            .state()
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}
