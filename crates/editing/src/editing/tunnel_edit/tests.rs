use super::*;
use crate::test_support::{editor, terrain_scene};
use ra2_map_assets::{
    catalog::{TerrainBrush, TerrainSubtile, TerrainTemplate},
    terrain_library::TerrainGroup,
};

fn reopen(doc: &MapDocument) -> MapDocument {
    let (source, _) = ra2_map_document::source::SourceMap::parse(
        "reopened.map".into(),
        "test".into(),
        doc.snapshot().bytes().unwrap(),
    )
    .unwrap();
    MapDocument::new(source.edit_base.unwrap())
}

fn draw_test_tunnel(editor: &mut Editor, scene: &MapScene, points: Vec<Cell>) {
    let mut state = std::mem::take(&mut editor.gesture.tunnel_edit);
    state.draft = Some(TunnelDraft {
        interaction_id: ra2_map_mcp::identity("interaction"),
        replace: None,
        points,
        direction: 2,
    });
    state.save_draft(editor, scene).unwrap();
    editor.gesture.tunnel_edit = state;
}

#[test]
fn portal_badges_avoid_existing_labels_and_follow_layer_projection_and_draft() {
    use crate::editing::{MarkerLabels, object_markers::cell_center};
    use egui::{Pos2, Rect, vec2};

    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let at = [20, 20];
    draw_test_tunnel(&mut e, &scene, vec![at, [21, 20], [22, 20]]);
    let original = e.document().unwrap().snapshot().bytes().unwrap();
    let viewport = Rect::from_min_size(Pos2::ZERO, vec2(600., 400.));
    let occupied = Rect::from_center_size(viewport.center() - vec2(0., 21.), vec2(120., 20.));
    let render = |editor: &Editor, zoom| {
        let camera = MapCamera {
            center: if editor.flat_view {
                crate::flat_view::position(at)
            } else {
                cell_center(
                    at,
                    ra2_map_scene::terrain_tools::value(editor.document().unwrap(), &scene, at)
                        .level,
                )
            },
            zoom,
        };
        let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            let mut labels = MarkerLabels::new(viewport);
            let tunnels = editor.prepare_tunnels(ui.painter(), &scene, &mut labels, &camera);
            labels.reserve(occupied);
            tunnels.paint(ui.painter(), &mut labels);
        });
        let mut texts = Vec::new();
        for shape in &output.shapes {
            if let egui::Shape::Text(text) = &shape.shape {
                let bounds = Rect::from_min_size(text.pos, text.galley.size());
                assert!(viewport.contains_rect(bounds) && !bounds.intersects(occupied));
                texts.push((text.galley.text().to_owned(), bounds));
            }
        }
        texts
    };
    e.tunnels_visible = true;
    let saved = render(&e, 1.);
    assert_eq!(saved.len(), 2);
    assert!(!saved[0].1.intersects(saved[1].1));
    assert!(saved[1].0.contains(crate::i18n::text(DIRECTION_NAMES[2])));
    e.flat_view = true;
    let reduced = render(&e, 0.2);
    assert_eq!(
        reduced.len(),
        2,
        "selected portals stay legible at overview zoom"
    );
    assert_eq!(saved[0].1.size(), reduced[0].1.size());
    let selected = e.gesture.tunnel_edit.selected.take();
    assert!(render(&e, 0.2).is_empty());
    e.tunnels_visible = false;
    e.tool = Tool::Select;
    assert!(render(&e, 1.).is_empty());
    e.tool = Tool::Tunnel;
    e.gesture.tunnel_edit.draft = Some(TunnelDraft {
        interaction_id: ra2_map_mcp::identity("interaction"),
        replace: selected,
        points: vec![at],
        direction: 4,
    });
    let draft = render(&e, 1.);
    assert_eq!(draft.len(), 1, "a single point is only an entrance");
    assert_eq!(draft[0].0, tr!(terrain.key, key = "…"));
    e.gesture
        .tunnel_edit
        .draft
        .as_mut()
        .unwrap()
        .points
        .push([20, 21]);
    assert_eq!(render(&e, 1.).len(), 2);
    assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), original);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn draft_commands_use_actual_selection_redraw_and_gui_route_interpolation() {
    use ra2_map_mcp::contracts::{TunnelArt, TunnelConfiguration, TunnelDraftOperation as Op};
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    draw_test_tunnel(&mut e, &scene, vec![[20, 20], [21, 20], [22, 20]]);
    let bytes = e.document().unwrap().snapshot().bytes().unwrap();
    let history = e.document().unwrap().history_token(false);
    let key = query(e.document().unwrap())[0]["key"]
        .as_str()
        .unwrap()
        .to_string();
    let mut draft = e.tunnel_draft();
    draft
        .plan_operation(
            e.document().unwrap(),
            &scene,
            &Op::Select {
                key: Some(key.clone()),
            },
        )
        .unwrap();
    assert_eq!(
        draft.state(e.document().unwrap(), &scene)["selected_key"],
        key
    );
    assert!(
        draft
            .plan_operation(
                e.document().unwrap(),
                &scene,
                &Op::Redraw { key: key.clone() }
            )
            .unwrap()
    );
    assert_eq!(
        draft.state(e.document().unwrap(), &scene)["draft"]["replace_key"],
        key
    );
    draft
        .plan_operation(
            e.document().unwrap(),
            &scene,
            &Op::Path {
                points: vec![[20, 20], [23, 20], [23, 22]],
                exit_facing: 6,
            },
        )
        .unwrap();
    let state = draft.state(e.document().unwrap(), &scene);
    assert_eq!(state["draft"]["path"].as_array().unwrap().len(), 6);
    assert_eq!(state["draft"]["exit_facing"], 6);
    assert_eq!(state["draft"]["path_valid"], true);
    assert!(
        draft
            .plan_operation(e.document().unwrap(), &scene, &Op::New)
            .is_err()
    );
    draft
        .plan_operation(
            e.document().unwrap(),
            &scene,
            &Op::Configuration {
                configuration: TunnelConfiguration {
                    auto_art: false,
                    art: TunnelArt::Auto,
                },
            },
        )
        .unwrap();
    e.publish_tunnel_draft(draft);
    assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), bytes);
    assert_eq!(e.document().unwrap().history_token(false), history);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn reopened_portal_backups_survive_repeated_overlapping_redraws() {
    let (mut editor, _ctx, root) = editor();
    let mut scene = terrain_scene();
    add_tunnel_art(&mut scene);
    editor.attach(&scene);
    // Each subtile has a different original tile/height/ice, so merely
    // clearing the footprint cannot satisfy this regression.
    let doc = editor.session.document.as_mut().unwrap();
    for x in 17..32 {
        for y in 17..30 {
            let original = TerrainValue {
                tile: 10 + i32::from(x + y),
                sub: 0,
                level: 4,
                ice: (x % 8) as u8,
            };
            doc.set(Target::Terrain([x, y]), Some(Value::Terrain(original)))
                .unwrap();
        }
    }
    doc.commit("original terrain");
    let original = doc.fork();
    draw_test_tunnel(&mut editor, &scene, (20..=28).map(|x| [x, 20]).collect());
    for offset in [1, 0, 2] {
        editor.session.document = Some(reopen(editor.session.document.as_ref().unwrap()));
        let tunnel = rows(editor.session.document.as_ref().unwrap()).remove(0);
        assert!(matches!(tunnel.target, Target::IniLine(_)));
        let mut state = std::mem::take(&mut editor.gesture.tunnel_edit);
        state.begin_redraw(&tunnel);
        state.draft.as_mut().unwrap().points = (20..=28).map(|x| [x, 20 + offset]).collect();
        state.save_draft(&mut editor, &scene).unwrap();
        editor.gesture.tunnel_edit = state;
        let doc = editor.session.document.as_ref().unwrap();
        assert_eq!(rows(doc).len(), 1);
        let entries = doc.ini_entries(PORTAL_BACKUP_SECTION);
        assert_eq!(
            entries.len(),
            entries
                .iter()
                .map(|(_, key, _)| key)
                .collect::<BTreeSet<_>>()
                .len()
        );
    }
    let mut doc = reopen(editor.session.document.as_ref().unwrap());
    let tunnel = rows(&doc).remove(0);
    restore_portal_backups(&mut doc, &scene, &tunnel).unwrap();
    for x in 17..32 {
        for y in 17..30 {
            assert_eq!(doc.terrain([x, y]), original.terrain([x, y]), "{x},{y}");
        }
    }
    assert!(doc.ini_entries(PORTAL_BACKUP_SECTION).is_empty());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sparse_and_legacy_absent_backups_restore_visible_ground_without_losing_manual_edits() {
    let (mut editor, _ctx, root) = editor();
    let mut scene = terrain_scene();
    add_tunnel_art(&mut scene);
    editor.attach(&scene);
    // Expand the document fixture, which has only one terrain coordinate.
    let sparse = String::from_utf8_lossy(&ra2_map_document::test_support::fixture())
        .replace("0,0,3,3", "0,0,20,20")
        .into_bytes();
    let (source, _) =
        ra2_map_document::source::SourceMap::parse("sparse.map".into(), "test".into(), sparse)
            .unwrap();
    editor.session.document = Some(MapDocument::new(source.edit_base.unwrap()));
    assert!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .terrain([20, 20])
            .is_none()
    );
    draw_test_tunnel(&mut editor, &scene, (20..=28).map(|x| [x, 20]).collect());
    let mut doc = reopen(editor.session.document.as_ref().unwrap());
    let tunnel = rows(&doc).remove(0);
    let manually_edited = TerrainValue {
        tile: 97,
        sub: 0,
        level: 8,
        ice: 5,
    };
    doc.set(
        Target::Terrain([20, 20]),
        Some(Value::Terrain(manually_edited)),
    )
    .unwrap();
    // Also exercise the previous three-field format persisted by older builds.
    doc.set_ini(
        PORTAL_BACKUP_SECTION,
        &portal_backup_key(&tunnel.key, [28, 20]),
        Some(b"28,20,-1".to_vec()),
    )
    .unwrap();
    restore_portal_backups(&mut doc, &scene, &tunnel).unwrap();
    assert_eq!(doc.terrain([20, 20]), Some(manually_edited));
    assert_eq!(doc.terrain([28, 20]), Some(clear_terrain(&scene)));
    assert!(doc.snapshot().bytes().is_ok());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn deleting_or_moving_a_tunnel_cannot_strand_a_route_using_its_portal() {
    let (mut editor, _ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    draw_test_tunnel(&mut editor, &scene, vec![[20, 20], [21, 20], [22, 20]]);
    draw_test_tunnel(&mut editor, &scene, vec![[22, 21], [22, 20]]);
    editor.session.document = Some(reopen(editor.session.document.as_ref().unwrap()));
    let doc = editor.session.document.as_mut().unwrap();
    let original = doc.snapshot().bytes().unwrap();
    let tunnels = rows(doc);
    assert_eq!(tunnels.len(), 2);
    let owner = tunnels
        .iter()
        .find(|tunnel| tunnel.entry == [20, 20])
        .unwrap();
    let dependent = tunnels
        .iter()
        .find(|tunnel| tunnel.entry == [22, 21])
        .unwrap();
    assert!(delete_tunnel(doc, &scene, owner, None).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), original);

    let mut state = std::mem::take(&mut editor.gesture.tunnel_edit);
    state.draft = Some(TunnelDraft {
        interaction_id: ra2_map_mcp::identity("interaction"),
        replace: Some(owner.target.clone()),
        points: vec![[20, 20], [21, 20]],
        direction: 2,
    });
    assert!(state.save_draft(&mut editor, &scene).is_err());
    let doc = editor.session.document.as_mut().unwrap();
    assert_eq!(doc.snapshot().bytes().unwrap(), original);

    delete_tunnel(doc, &scene, dependent, None).unwrap();
    delete_tunnel(doc, &scene, owner, None).unwrap();
    assert!(physical_rows(doc).is_empty());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn new_tunnel_avoids_keys_referenced_by_stale_reverse_markers() {
    let (mut editor, _ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor
        .session
        .document
        .as_mut()
        .unwrap()
        .set_ini(REVERSE_SECTION, "1", Some(b"0".to_vec()))
        .unwrap();
    draw_test_tunnel(&mut editor, &scene, vec![[20, 20], [21, 20]]);
    let doc = reopen(editor.session.document.as_ref().unwrap());
    let tunnels = rows(&doc);
    assert_eq!(tunnels.len(), 1);
    assert_eq!(tunnels[0].key, "2");
    assert_eq!(tunnels[0].reverse.as_ref().unwrap().1, "3");
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn imported_reciprocal_routes_can_be_deleted_together_without_stranding_other_routes() {
    use egui_kittest::kittest::Queryable as _;
    let (mut editor, _ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    for (key, route) in [
        ("0", "20,20,2,22,20,2,2,-1"),
        ("1", "22,20,4,20,20,4,6,7,-1"),
        ("2", "20,21,0,20,20,0,-1"),
    ] {
        doc.set_ini("Tubes", key, Some(route.as_bytes().to_vec()))
            .unwrap();
    }
    editor.session.document = Some(reopen(doc));
    let doc = editor.session.document.as_mut().unwrap();
    let entries = rows(doc);
    let before = doc.snapshot().bytes().unwrap();
    let selected = &entries[0];
    let reverse = reciprocal_tunnel(&entries, selected).unwrap();
    assert_eq!(reverse.key, "1");
    assert!(delete_tunnel(doc, &scene, selected, None).is_err());
    assert!(delete_tunnel(doc, &scene, selected, Some(reverse)).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    delete_tunnel(doc, &scene, &entries[2], None).unwrap();
    editor.commit(&scene, "删除隧道");
    let before_pair_delete = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();

    editor.activate_tool(Tool::Tunnel);
    {
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size(egui::vec2(650., 1300.))
            .build_ui(|ui| editor.tunnel_options(ui, &scene));
        harness
            .get_by_label("隧道 0 · (20,20) → (22,20) · 2 步")
            .click();
        harness.run();
        harness.get_by_label("删除两条往返路径").click();
        harness.run();
    }
    assert!(physical_rows(editor.session.document.as_ref().unwrap()).is_empty());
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
        before_pair_delete
    );
    editor.history(true, &scene);
    assert!(physical_rows(editor.session.document.as_ref().unwrap()).is_empty());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ambiguous_reverse_metadata_cannot_hide_or_delete_a_foreign_record() {
    let (mut editor, _ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    for (key, value) in [
        ("0", "20,20,2,21,20,2,-1"),
        ("1", "21,20,6,20,20,6,-1"),
        ("2", "20,20,2,21,20,2,-1"),
    ] {
        doc.set_ini("Tubes", key, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    for key in ["0", "2"] {
        doc.set_ini(REVERSE_SECTION, key, Some(b"1".to_vec()))
            .unwrap();
    }
    let mut doc = reopen(doc);
    let tunnels = rows(&doc);
    assert_eq!(tunnels.len(), 3);
    assert!(tunnels.iter().all(|tunnel| tunnel.reverse.is_none()));
    delete_tunnel(&mut doc, &scene, &tunnels[0], None).unwrap();
    assert!(doc.ini_value("Tubes", "1").is_some());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn empty_or_malformed_tubes_do_not_prevent_deletion() {
    let scene = terrain_scene();
    for bytes in [&b"20,20,2,20,20,-1"[..], &b"broken"[..]] {
        let (mut editor, _ctx, root) = editor();
        editor.attach(&scene);
        let doc = editor.session.document.as_mut().unwrap();
        doc.set_ini("Tubes", "0", Some(bytes.to_vec())).unwrap();
        let tunnel = rows(doc).remove(0);
        doc.atomic(|doc| {
            restore_portal_backups(doc, &scene, &tunnel)?;
            doc.set(tunnel.target, None)
        })
        .unwrap();
        assert!(rows(doc).is_empty());
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn redraw_button_and_canvas_replace_the_selected_physical_record() {
    use egui_kittest::kittest::Queryable as _;
    let (mut editor, _ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    draw_test_tunnel(&mut editor, &scene, (20..=28).map(|x| [x, 20]).collect());
    editor.session.document = Some(reopen(editor.session.document.as_ref().unwrap()));
    editor.activate_tool(Tool::Tunnel);
    {
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size(egui::vec2(650., 1300.))
            .build_ui(|ui| editor.tunnel_options(ui, &scene));
        harness
            .get_by_label("隧道 0 · (20,20) → (28,20) · 8 步")
            .click();
        harness.run();
        harness.get_by_label("重绘所选").click();
        harness.run();
    }
    assert!(
        editor
            .gesture
            .tunnel_edit
            .draft
            .as_ref()
            .unwrap()
            .replace
            .is_some()
    );
    for at in [[20, 24], [28, 24]] {
        editor.pointer(&scene, Some(at), true, true, false, None);
        editor.pointer(&scene, Some(at), false, false, true, None);
    }
    {
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size(egui::vec2(650., 1300.))
            .build_ui(|ui| editor.tunnel_options(ui, &scene));
        harness.get_by_label("保存隧道路径").click();
        harness.run();
    }
    let doc = reopen(editor.session.document.as_ref().unwrap());
    let tunnels = rows(&doc);
    assert_eq!(tunnels.len(), 1);
    assert_eq!(tunnels[0].entry, [20, 24]);
    assert_eq!(tunnels[0].exit, [28, 24]);
    assert_eq!(tunnels[0].key, "0");
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn direction_change_updates_art_preserves_raw_tail_and_undoes_together() {
    let (mut editor, _ctx, root) = editor();
    let mut scene = terrain_scene();
    add_tunnel_art(&mut scene);
    editor.attach(&scene);
    let original_ground = editor.session.document.as_ref().unwrap().fork();
    draw_test_tunnel(&mut editor, &scene, (20..=28).map(|x| [x, 20]).collect());
    let doc = editor.session.document.as_mut().unwrap();
    let before_tunnel = rows(doc).remove(0);
    let mut bytes = doc.ini_value("Tubes", "0").unwrap();
    bytes.extend_from_slice(b",opaque");
    doc.set(
        before_tunnel.target.clone(),
        Some(Value::Ini(bytes.clone())),
    )
    .unwrap();
    doc.commit("tail");
    let before = doc.snapshot().bytes().unwrap();
    let mut state = std::mem::take(&mut editor.gesture.tunnel_edit);
    state
        .change_direction(&mut editor, &scene, before_tunnel.target, 6)
        .unwrap();
    editor.gesture.tunnel_edit = state;
    let doc = editor.session.document.as_ref().unwrap();
    assert_eq!(doc.ini_value("Tubes", "0").unwrap(), bytes);
    assert_eq!(doc.terrain([28, 20]).unwrap().tile, 2200);
    assert_eq!(doc.terrain([28, 18]), original_ground.terrain([28, 18]));
    let after = doc.snapshot().bytes().unwrap();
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
    editor.history(true, &scene);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn exit_art_facing_never_changes_entry_admission_and_survives_reopen() {
    let (mut editor, _ctx, root) = editor();
    let mut scene = terrain_scene();
    add_tunnel_art(&mut scene);
    editor.attach(&scene);
    draw_test_tunnel(&mut editor, &scene, (20..=28).map(|x| [x, 20]).collect());
    let original = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .ini_value("Tubes", "0")
        .unwrap();
    for direction in 0..8 {
        editor.session.document = Some(reopen(editor.session.document.as_ref().unwrap()));
        let tunnel = rows(editor.session.document.as_ref().unwrap()).remove(0);
        let mut state = TunnelEdit::default();
        state
            .change_direction(&mut editor, &scene, tunnel.target, direction)
            .unwrap();
        let doc = editor.session.document.as_ref().unwrap();
        assert_eq!(doc.ini_value("Tubes", "0").unwrap(), original);
        assert_eq!(rows(&reopen(doc))[0].exit_facing, Some(direction));
        for endpoint in [[20, 20], [28, 20]] {
            let terrain = doc.terrain(endpoint).unwrap();
            let tile_id = scene
                .brushes
                .iter()
                .find(|brush| brush.raw == terrain.tile)
                .unwrap()
                .key
                .tile_id;
            let cell =
                scene.palette.templates[&(tile_id, 0)].cells[usize::from(terrain.sub)].unwrap();
            assert_eq!(
                cell.terrain, 11,
                "endpoint must be on the road, not the wall"
            );
        }
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn overlapping_portals_do_not_steal_another_tunnels_ground_backups() {
    let (mut editor, _ctx, root) = editor();
    let mut scene = terrain_scene();
    add_tunnel_art(&mut scene);
    editor.attach(&scene);
    draw_test_tunnel(&mut editor, &scene, (20..=28).map(|x| [x, 20]).collect());
    let doc = editor.session.document.as_ref().unwrap();
    let old_backup = doc.ini_entries(PORTAL_BACKUP_SECTION);
    let portal = doc.terrain([20, 20]);
    draw_test_tunnel(&mut editor, &scene, (20..=28).map(|x| [x, 21]).collect());
    let doc = editor.session.document.as_ref().unwrap();
    assert_eq!(rows(doc).len(), 2);
    assert_eq!(doc.ini_entries(PORTAL_BACKUP_SECTION), old_backup);
    assert_eq!(doc.terrain([20, 20]), portal);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn portal_collision_checks_building_foundations_and_direction_failures_are_atomic() {
    let (mut editor, _ctx, root) = editor();
    let mut scene = terrain_scene();
    add_tunnel_art(&mut scene);
    editor.attach(&scene);
    draw_test_tunnel(&mut editor, &scene, (20..=28).map(|x| [x, 20]).collect());
    let doc = editor.session.document.as_mut().unwrap();
    // This cell is in the new 4x3 exit, outside its old 3x4 footprint.
    doc.set(Target::Overlay([26, 21]), Some(Value::Overlay(1, 0)))
        .unwrap();
    doc.commit("obstacle");
    let tunnel = rows(doc).remove(0);
    let before = doc.snapshot().bytes().unwrap();
    let mut state = std::mem::take(&mut editor.gesture.tunnel_edit);
    assert!(
        state
            .change_direction(&mut editor, &scene, tunnel.target.clone(), 6)
            .is_err()
    );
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
    state.auto_art = false;
    state
        .change_direction(&mut editor, &scene, tunnel.target, 6)
        .unwrap();
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .terrain([28, 20])
            .unwrap()
            .tile,
        2201
    );
    editor.gesture.tunnel_edit = state;

    std::sync::Arc::make_mut(&mut scene.catalog).art =
        std::sync::Arc::new(vera20k_core::rules::art_data::ArtRegistry::from_ini(
            &vera20k_core::rules::ini_parser::IniFile::from_str("[LARGE]\nFoundation=3x3\n"),
        ));
    editor
        .session
        .document
        .as_mut()
        .unwrap()
        .add_record("Structures", [16, 25], "Neutral", "LARGE")
        .unwrap();
    let family = tunnel_art_families(&scene).remove(0);
    let points: Vec<_> = (20..=28).map(|x| [x, 26]).collect();
    assert!(
        tunnel_portal_edits(
            editor.session.document.as_ref().unwrap(),
            &scene,
            &family,
            &points,
            2
        )
        .is_err()
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn release_includes_final_cell_and_history_cancels_stale_redraws() {
    let (mut editor, _ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor.activate_tool(Tool::Tunnel);
    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    editor.pointer(&scene, Some([28, 20]), false, false, true, None);
    assert_eq!(
        editor
            .gesture
            .tunnel_edit
            .draft
            .as_ref()
            .unwrap()
            .points
            .len(),
        9
    );
    let mut state = std::mem::take(&mut editor.gesture.tunnel_edit);
    state.save_draft(&mut editor, &scene).unwrap();
    let existing = rows(editor.session.document.as_ref().unwrap()).remove(0);
    state.begin_redraw(&existing);
    editor.gesture.tunnel_edit = state;
    editor.history(false, &scene);
    assert!(!editor.gesture.tunnel_edit.has_draft());
    assert!(rows(editor.session.document.as_ref().unwrap()).is_empty());
    // A retained stale command must not silently resurrect an undone row.
    let mut state = std::mem::take(&mut editor.gesture.tunnel_edit);
    state.begin_redraw(&existing);
    state.draft.as_mut().unwrap().points = (20..=28).map(|x| [x, 24]).collect();
    assert!(state.save_draft(&mut editor, &scene).is_err());
    assert!(rows(editor.session.document.as_ref().unwrap()).is_empty());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn legacy_cleanup_matches_subtiles_and_both_portal_orientations() {
    let (mut editor, _ctx, root) = editor();
    let mut scene = terrain_scene();
    add_tunnel_art(&mut scene);
    editor.attach(&scene);
    draw_test_tunnel(&mut editor, &scene, (20..=28).map(|x| [x, 20]).collect());
    let doc = editor.session.document.as_mut().unwrap();
    for (target, _, _) in doc.ini_entries(PORTAL_BACKUP_SECTION) {
        doc.set(target, None).unwrap();
    }
    // Old UI changed only the raw direction, leaving the other TMP behind.
    doc.set_ini(
        "Tubes",
        "0",
        Some(b"20,20,2,28,20,2,2,2,2,2,2,2,2,-1".to_vec()),
    )
    .unwrap();
    let tunnel = rows(doc).remove(0);
    restore_portal_backups(doc, &scene, &tunnel).unwrap();
    assert_eq!(
        doc.terrain([20, 20]).unwrap().tile,
        clear_terrain(&scene).tile
    );
    assert_eq!(
        doc.terrain([28, 20]).unwrap().tile,
        clear_terrain(&scene).tile
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

fn add_tunnel_art(scene: &mut MapScene) {
    let image = scene.palette.images.values().next().unwrap().clone();
    let palette = std::sync::Arc::get_mut(&mut scene.palette).unwrap();
    let catalog = std::sync::Arc::get_mut(&mut scene.catalog).unwrap();
    for (tile_id, width, height, horizontal) in [(600, 4, 3, true), (601, 3, 4, false)] {
        let cells = (0..width * height)
            .map(|sub| {
                let col = sub % width;
                let row = sub / width;
                let tunnel_mouth = if horizontal {
                    row == 0 && col > 0
                } else {
                    col == 0 && row > 0
                };
                Some(TerrainSubtile {
                    height: 0,
                    slope: 0,
                    terrain: if tunnel_mouth {
                        if horizontal { 7 } else { 6 }
                    } else {
                        11
                    },
                })
            })
            .collect();
        palette.templates.insert(
            (tile_id, 0),
            TerrainTemplate {
                width,
                height,
                cells,
            },
        );
        palette.groups.insert(
            tile_id,
            TerrainGroup {
                id: 42,
                name: "Tunnels".into(),
                category: TerrainCategory::Tunnel,
                classification_source: "unknown",
            },
        );
        let raw = 1600 + i32::from(tile_id);
        catalog.raw_tiles.insert(tile_id, raw);
        for sub_tile in 0..width * height {
            let key = vera20k_core::map::theater::TileKey {
                tile_id,
                sub_tile: sub_tile as u8,
                variant: 0,
            };
            palette.images.insert(key, image.clone());
            scene.brushes.push(TerrainBrush {
                key,
                raw,
                label: format!("Tunnels · {tile_id}:{sub_tile}"),
            });
        }
    }
}

#[test]
fn route_steps_use_native_eight_way_order_and_round_trip_ini_shape() {
    let points = [[20, 20], [21, 19], [22, 19], [22, 20]];
    let steps = draft_steps(&points).unwrap();
    assert_eq!(steps, [1, 2, 4]);
    let bytes = serialize(points[0], points[3], 3, &steps);
    let parsed = parse_record(
        Target::IniNew("Tubes".into(), "0".into()),
        "0".into(),
        &bytes,
    );
    assert_eq!(parsed.error, None);
    assert_eq!(parsed.entry, points[0]);
    assert_eq!(parsed.exit, points[3]);
    assert_eq!(route(parsed.entry, &parsed.steps), points);
    for direction in 0..8 {
        let raw_direction = direction;
        let parsed = parse_record(
            Target::IniNew("Tubes".into(), direction.to_string()),
            direction.to_string(),
            &serialize(points[0], points[3], raw_direction, &steps),
        );
        assert_eq!(parsed.error, None);
        assert_eq!(parsed.direction, i32::from(raw_direction));
    }
}

#[test]
fn portal_backup_keys_identify_their_tunnel_owner() {
    assert_eq!(portal_backup_owner("T0_20_20"), Some("0"));
    assert_eq!(portal_backup_owner("T0_other_20_20"), Some("0_other"));
}

#[test]
fn authored_tunnel_is_undoable_redrawable_and_deleted_as_an_ini_record() {
    let (mut editor, _ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor.activate_tool(Tool::Tunnel);
    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    editor.pointer(&scene, Some([22, 20]), false, true, false, None);
    editor.pointer(&scene, Some([22, 20]), false, false, true, None);
    editor.gesture.tunnel_edit.draft.as_mut().unwrap().direction = 2;
    let mut state = std::mem::take(&mut editor.gesture.tunnel_edit);
    state.save_draft(&mut editor, &scene).unwrap();
    editor.gesture.tunnel_edit = state;
    let entries = rows(editor.session.document.as_ref().unwrap());
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].entry, [20, 20]);
    assert_eq!(entries[0].exit, [22, 20]);
    assert_eq!(entries[0].steps, [2, 2]);
    let serialized = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let raw = ra2_map_document::raw_ini::RawIni::parse(serialized.into()).unwrap();
    let records: Vec<_> = raw
        .entries("Tubes")
        .map(|(line, _)| raw.value(line))
        .collect();
    assert_eq!(
        records,
        [&b"20,20,2,22,20,2,2,-1"[..], &b"22,20,6,20,20,6,6,-1"[..]]
    );
    assert_eq!(
        rows(&reopen(editor.session.document.as_ref().unwrap())).len(),
        1
    );

    editor.history(false, &scene);
    assert!(rows(editor.session.document.as_ref().unwrap()).is_empty());
    editor.history(true, &scene);
    assert_eq!(rows(editor.session.document.as_ref().unwrap()).len(), 1);
    let target = rows(editor.session.document.as_ref().unwrap())[0]
        .target
        .clone();
    let mut state = std::mem::take(&mut editor.gesture.tunnel_edit);
    let existing = rows(editor.session.document.as_ref().unwrap()).remove(0);
    state.begin_redraw(&existing);
    assert_eq!(state.draft.as_ref().unwrap().replace, Some(target.clone()));
    for at in [[22, 20], [22, 21]] {
        state
            .append_pointer(editor.session.document.as_ref().unwrap(), at)
            .unwrap();
    }
    state.save_draft(&mut editor, &scene).unwrap();
    editor.gesture.tunnel_edit = state;
    let redrawn = rows(editor.session.document.as_ref().unwrap());
    assert_eq!(redrawn.len(), 1);
    assert_eq!(redrawn[0].target, target);
    assert_eq!(redrawn[0].entry, [22, 20]);
    assert_eq!(redrawn[0].exit, [22, 21]);
    assert_eq!(redrawn[0].direction, 4);
    assert_eq!(redrawn[0].steps, [4]);
    editor.history(false, &scene);
    assert_eq!(
        rows(editor.session.document.as_ref().unwrap())[0].entry,
        [20, 20]
    );
    editor.history(true, &scene);
    assert_eq!(
        rows(editor.session.document.as_ref().unwrap())[0].entry,
        [22, 20]
    );
    let tunnel = rows(editor.session.document.as_ref().unwrap()).remove(0);
    delete_tunnel(
        editor.session.document.as_mut().unwrap(),
        &scene,
        &tunnel,
        None,
    )
    .unwrap();
    editor.commit(&scene, "删除隧道");
    assert!(physical_rows(editor.session.document.as_ref().unwrap()).is_empty());
    assert!(rows(editor.session.document.as_ref().unwrap()).is_empty());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn tunnel_assets_are_added_for_a_declared_tunnels_group_and_undo_with_the_route() {
    let (mut editor, _ctx, root) = editor();
    let mut scene = terrain_scene();
    add_tunnel_art(&mut scene);
    let families = tunnel_art_families(&scene);
    assert_eq!(families.len(), 1);
    assert_eq!(families[0].name, "Tunnels");
    assert_eq!(families[0].x_axis.anchor_subtile, 6);
    assert_eq!(families[0].y_axis.anchor_subtile, 7);
    assert_eq!(portal_piece_for_facing(&families[0], 0).tile_id, 601);
    assert_eq!(portal_piece_for_facing(&families[0], 2).tile_id, 601);
    assert_eq!(portal_piece_for_facing(&families[0], 4).tile_id, 600);
    assert_eq!(portal_piece_for_facing(&families[0], 6).tile_id, 600);
    editor.attach(&scene);
    let before_entry = editor.session.document.as_ref().unwrap().terrain([20, 20]);
    let before_exit = editor.session.document.as_ref().unwrap().terrain([28, 20]);
    let mut state = std::mem::take(&mut editor.gesture.tunnel_edit);
    state.art_family = Some(42);
    state.draft = Some(TunnelDraft {
        interaction_id: ra2_map_mcp::identity("interaction"),
        replace: None,
        points: (20..=28).map(|x| [x, 20]).collect(),
        direction: 2,
    });
    state.save_draft(&mut editor, &scene).unwrap();
    editor.gesture.tunnel_edit = state;

    let doc = editor.session.document.as_ref().unwrap();
    assert_eq!(rows(doc).len(), 1);
    assert_eq!(doc.terrain([20, 20]).unwrap().tile, 2200);
    assert_eq!(doc.terrain([28, 20]).unwrap().tile, 2201);
    assert!(doc.terrain([18, 20]).is_some());
    assert!(!doc.ini_entries(PORTAL_BACKUP_SECTION).is_empty());

    let old_tunnel = rows(doc).remove(0);
    let before_redraw_entry = doc.terrain([20, 26]);
    let before_redraw_exit = doc.terrain([28, 26]);
    let mut state = std::mem::take(&mut editor.gesture.tunnel_edit);
    state.begin_redraw(&old_tunnel);
    for at in [[20, 26], [28, 26]] {
        state
            .append_pointer(editor.session.document.as_ref().unwrap(), at)
            .unwrap();
    }
    state.draft.as_mut().unwrap().direction = 2;
    state.save_draft(&mut editor, &scene).unwrap();
    editor.gesture.tunnel_edit = state;

    let doc = editor.session.document.as_ref().unwrap();
    let redrawn = rows(doc);
    assert_eq!(redrawn.len(), 1);
    assert_eq!(redrawn[0].target, old_tunnel.target);
    assert_eq!(redrawn[0].entry, [20, 26]);
    assert_eq!(redrawn[0].exit, [28, 26]);
    assert_eq!(doc.terrain([20, 20]), before_entry);
    assert_eq!(doc.terrain([28, 20]), before_exit);
    assert_eq!(doc.terrain([20, 26]).unwrap().tile, 2200);
    assert_eq!(doc.terrain([28, 26]).unwrap().tile, 2201);

    editor.history(false, &scene);
    let doc = editor.session.document.as_ref().unwrap();
    assert_eq!(rows(doc)[0].entry, [20, 20]);
    assert_eq!(rows(doc)[0].exit, [28, 20]);
    assert_eq!(doc.terrain([20, 20]).unwrap().tile, 2200);
    assert_eq!(doc.terrain([28, 20]).unwrap().tile, 2201);
    assert_eq!(doc.terrain([20, 26]), before_redraw_entry);
    assert_eq!(doc.terrain([28, 26]), before_redraw_exit);
    let tunnel = rows(doc).remove(0);
    let doc = editor.session.document.as_mut().unwrap();
    delete_tunnel(doc, &scene, &tunnel, None).unwrap();
    editor.commit(&scene, "删除隧道");
    let doc = editor.session.document.as_ref().unwrap();
    assert!(rows(doc).is_empty());
    assert!(doc.ini_entries(PORTAL_BACKUP_SECTION).is_empty());
    assert_eq!(doc.terrain([20, 20]), before_entry);
    assert_eq!(doc.terrain([28, 20]), before_exit);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
