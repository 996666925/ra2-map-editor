use super::*;

#[test]
fn stacked_node_badges_select_without_writing_and_drag_relative_to_the_pickup_cell() {
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let house = String::from("AIHOUSE");
    editor
        .edit_document(&scene, "stacked nodes", |doc| {
            mission::create(doc, Kind::House, &house, "Americans", None)?;
            base_nodes::write(
                doc,
                &house,
                &[
                    Node::new("GAPOWR", [20, 20])?,
                    // Even a no-op move would normalize the imported coordinates.
                    Node::parse(b"GAPILE,020,020,extension".to_vec())?,
                ],
            )
        })
        .unwrap();
    let bytes = |editor: &Editor| editor.document().unwrap().snapshot().bytes().unwrap();
    let before = bytes(&editor);
    let rect = egui::Rect::from_min_size(egui::pos2(30., 60.), egui::vec2(640., 480.));
    let (x, y) = vera20k_core::map::terrain::iso_to_screen(20, 20, 0);
    let camera = MapCamera {
        center: egui::pos2(x + 30., y + 15.),
        zoom: 1.,
    };
    let frame = |base: &mut BaseNodesUi,
                 editor: &mut Editor,
                 pointer,
                 cell,
                 [press, down, release]: [bool; 3]| {
        let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            let mut labels = MarkerLabels::new(rect);
            base.prepare(editor, &mut labels, &camera);
            base.canvas(
                ui.painter(),
                editor,
                &scene,
                &mut labels,
                &camera,
                pointer,
                cell,
                press,
                down,
                release,
                base.active,
            );
        });
    };
    let mut base = BaseNodesUi::default();
    base.start(house.clone());
    frame(&mut base, &mut editor, None, None, [false; 3]);
    let first = base.visible[0].badge.as_ref().unwrap().rect;
    let second = base.visible[1].badge.as_ref().unwrap().rect;
    assert!(!first.intersects(second));
    assert!(
        base.badge_description(second.center())
            .unwrap()
            .contains("GAPILE")
    );
    let pointer = Some(second.center());
    let press = [true, true, false];
    let release = [false, false, true];
    // A badge may extend beyond the terrain at the map edge.
    frame(&mut base, &mut editor, pointer, None, press);
    frame(&mut base, &mut editor, pointer, None, release);
    assert_eq!(base.selected, Some(1));
    assert!(base.message.is_empty());
    assert!(base.drag.is_none());
    assert_eq!(bytes(&editor), before);

    // A drag from the same badge has no pickup offset. Its destination is
    // the actual terrain cell under the pointer, even for a stacked node.
    frame(&mut base, &mut editor, pointer, None, press);
    let target = [23, 20];
    let moved = Some(project(editor.document().unwrap(), target, rect, &camera));
    frame(
        &mut base,
        &mut editor,
        moved,
        Some(target),
        [false, true, false],
    );
    assert_eq!(base.drag.as_ref().unwrap().at, Some(target));
    assert_eq!(bytes(&editor), before);
    frame(&mut base, &mut editor, moved, Some(target), release);
    let nodes = base_nodes::read(editor.document().unwrap(), &house).unwrap();
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0].cell, [20, 20]);
    assert_eq!(nodes[1].cell, target);
    editor.history(false, &scene);
    assert_eq!(bytes(&editor), before);

    let pointer = base.visible[1].badge.as_ref().unwrap().rect.center();
    let pickup = Some([21, 21]);
    frame(&mut base, &mut editor, Some(pointer), pickup, press);
    assert_eq!(base.drag.as_ref().unwrap().at, Some([20, 20]));
    frame(&mut base, &mut editor, Some(pointer), pickup, release);
    assert_eq!(base.selected, Some(1));
    assert_eq!(bytes(&editor), before);
    frame(&mut base, &mut editor, Some(pointer), pickup, press);
    let moved = Some(pointer + egui::vec2(60., 30.));
    let cell = Some([23, 21]);
    frame(&mut base, &mut editor, moved, cell, [false, true, false]);
    assert_eq!(base.drag.as_ref().unwrap().at, Some([22, 20]));
    assert_eq!(bytes(&editor), before);
    frame(&mut base, &mut editor, moved, cell, release);
    let nodes = base_nodes::read(editor.document().unwrap(), &house).unwrap();
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0].cell, [20, 20]);
    assert_eq!(nodes[1].cell, [22, 20]);
    editor.history(false, &scene);
    assert_eq!(bytes(&editor), before);

    base.stop();
    editor.base_nodes_visible = false;
    frame(&mut base, &mut editor, None, None, [false; 3]);
    assert!(base.visible.is_empty());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
