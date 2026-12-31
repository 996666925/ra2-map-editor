use super::*;
use crate::test_support::{editor, terrain_scene};

#[test]
fn waypoint_badge_on_empty_canvas_can_start_a_drag() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let origin = [20, 20];
    let target = [23, 20];
    e.session
        .document
        .as_mut()
        .unwrap()
        .waypoint(42, origin)
        .unwrap();
    e.commit(&scene, "fixture");
    let (&id, _) = e
        .records
        .iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == "42")
        .unwrap();

    // A press with no terrain beneath the number still picks up the waypoint.
    e.pointer(&scene, None, true, true, false, Some(id));
    assert_eq!(e.tool, Tool::Move);
    e.pointer(&scene, Some(target), false, false, true, None);
    assert_eq!(e.tool, Tool::Select);
    assert_eq!(e.records[&id].cell(), Some(target));
    e.history(false, &scene);
    assert_eq!(e.records[&id].cell(), Some(origin));

    // A number can sit over a neighboring cell. Picking it up should not
    // preview a move to that cell while the pointer is still on the number.
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
    let camera = crate::camera::MapCamera {
        center: e
            .marker_geometry()
            .iter()
            .find(|m| m.id == id)
            .unwrap()
            .origin,
        zoom: 1.,
    };
    let numbers = |e: &mut Editor, at| {
        let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            let mut labels = MarkerLabels::new(rect);
            e.draw_markers(ui.painter(), &scene, &mut labels, &camera, None);
            e.draw_region_preview(ui.painter(), &scene, &mut labels, &camera, Some(at));
        });
        output
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "42"))
            .count()
    };
    let under_number = [19, 19];
    e.pointer(&scene, Some(under_number), true, true, false, Some(id));
    assert_eq!(numbers(&mut e, under_number), 1);
    e.pointer(&scene, Some(under_number), false, false, true, Some(id));
    assert_eq!(e.tool, Tool::Move);
    assert_eq!(e.records[&id].cell(), Some(origin));
    assert_eq!(numbers(&mut e, under_number), 1);
    e.pointer(&scene, Some(target), false, false, false, None);
    assert_eq!(numbers(&mut e, target), 2);
    e.pointer(&scene, Some(under_number), false, false, false, Some(id));
    assert_eq!(numbers(&mut e, under_number), 2);
    e.cancel_operation(&scene);

    // A drag that returns to the press cell still counts as a click.
    e.pointer(&scene, Some(under_number), true, true, false, Some(id));
    e.pointer(&scene, Some(target), false, true, false, None);
    assert_eq!(numbers(&mut e, target), 2);
    e.pointer(&scene, Some(under_number), false, false, true, Some(id));
    assert_eq!(numbers(&mut e, under_number), 1);
    assert_eq!(e.records[&id].cell(), Some(origin));
    e.cancel_operation(&scene);
    e.activate_tool(Tool::Move);
    assert_eq!(numbers(&mut e, under_number), 2);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn direct_drag_and_click_moves_share_history_and_preserve_all_record_fields() {
    let scene = terrain_scene();
    for section in [
        "Structures",
        "Units",
        "Infantry",
        "Aircraft",
        "Terrain",
        "Smudge",
        "Waypoints",
    ] {
        let (mut e, _, root) = editor();
        e.attach(&scene);
        let doc = e.session.document.as_mut().unwrap();
        let id = if section == "Waypoints" {
            doc.waypoint(42, [20, 20]).unwrap();
            doc.record_iter()
                .find(|(_, r)| r.section == "Waypoints" && r.key == "42")
                .unwrap()
                .0
        } else {
            doc.add_record(section, [20, 20], "Neutral", "TEST")
                .unwrap()
        };
        e.commit(&scene, "fixture");
        let original_record = e.records[&id].clone();
        let before = e
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap();
        // Drag previews leave the document untouched until mouse-up.
        e.pointer(&scene, Some([20, 20]), true, true, false, Some(id));
        assert_eq!(e.tool, Tool::Move, "{section}");
        assert!(e.interaction_state()["brush"].is_null());
        e.pointer(&scene, Some([23, 20]), false, true, false, None);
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
        e.pointer(&scene, Some([24, 20]), false, false, true, None);
        assert_eq!(e.tool, Tool::Select, "{section}");
        assert!(e.interaction_state()["brush"].is_null());
        assert_eq!(e.records[&id], original_record.moved([24, 20]).unwrap());
        let after = e
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap();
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
        // A fresh click selects the same record, and another click places it.
        e.pointer(&scene, Some([24, 20]), true, true, false, Some(id));
        e.pointer(&scene, Some([24, 20]), false, false, true, Some(id));
        e.pointer(&scene, Some([25, 20]), false, false, false, None);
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
        e.pointer(&scene, Some([25, 20]), true, false, true, None);
        assert_eq!(e.tool, Tool::Select, "{section}");
        assert_eq!(e.records[&id], original_record.moved([25, 20]).unwrap());
        drop(e);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn occupied_move_and_cancelled_drag_never_modify_the_source_or_history() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    let id = doc
        .add_record("Units", [20, 20], "Neutral", "HTNK")
        .unwrap();
    doc.add_record("Units", [24, 20], "Neutral", "HTNK")
        .unwrap();
    e.commit(&scene, "fixture");
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.pointer(&scene, Some([20, 20]), true, true, false, Some(id));
    e.pointer(&scene, Some([24, 20]), false, false, true, None);
    assert_eq!(e.tool, Tool::Move);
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
    assert_eq!(
        e.session.document.as_ref().unwrap().undo_name(),
        Some("fixture")
    );
    e.cancel_operation(&scene);
    e.pointer(&scene, Some([20, 20]), true, true, false, Some(id));
    e.pointer(&scene, Some([23, 20]), false, true, false, None);
    assert!(e.cancel_active(&scene)); // Window focus loss cancels through this path.
    e.pointer(&scene, Some([23, 20]), false, false, true, None);
    assert_eq!(e.tool, Tool::Select);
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
    // Moving onto the original cell must not add an undo step.
    e.pointer(&scene, Some([20, 20]), true, false, true, Some(id));
    e.pointer(&scene, Some([20, 20]), true, false, true, None);
    assert_eq!(e.tool, Tool::Select);
    assert_eq!(
        e.session.document.as_ref().unwrap().undo_name(),
        Some("fixture")
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn waypoint_move_rejects_invalid_cells_and_preserves_other_selection_tools() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    doc.waypoint(42, [20, 20]).unwrap();
    let unit = doc
        .add_record("Units", [21, 20], "Neutral", "HTNK")
        .unwrap();
    e.commit(&scene, "fixture");
    let id = e
        .records
        .iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == "42")
        .map(|(&id, _)| id)
        .unwrap();
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.pointer(&scene, Some([21, 20]), true, false, true, Some(unit));
    assert_eq!(e.tool, Tool::Move);
    e.cancel_operation(&scene);
    e.pointer(&scene, Some([20, 20]), true, false, true, Some(id));
    assert_eq!(e.tool, Tool::Move);
    e.pointer(&scene, Some([0, 0]), true, false, true, None);
    assert_eq!(e.tool, Tool::Move);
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
    e.pointer(&scene, None, true, false, true, None);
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
    // Waypoints may share a cell with objects even when overlap is disabled.
    e.pointer(&scene, Some([21, 20]), true, false, true, Some(unit));
    assert_eq!(e.records[&id].cell(), Some([21, 20]));
    assert_eq!(e.records[&unit].cell(), Some([21, 20]));
    assert_eq!(e.tool, Tool::Select);
    // The waypoint placement tool keeps placing the palette's chosen number.
    e.activate_tool(Tool::Waypoint);
    e.waypoint = 60;
    e.pointer(&scene, Some([21, 20]), true, false, true, Some(id));
    assert_eq!(e.tool, Tool::Waypoint);
    assert!(
        e.records
            .values()
            .any(|r| r.section == "Waypoints" && r.key == "60")
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}
