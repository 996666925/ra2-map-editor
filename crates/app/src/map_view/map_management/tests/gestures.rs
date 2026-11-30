use super::*;

#[test]
fn main_canvas_drags_full_import_and_reveals_original_before_release_without_writing_live_map() {
    let (mut view, ctx, _fixture, root) = setup(None);
    let original = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let center = view.center;
    settle(&mut view, &ctx, None);
    assert!(view.workbench.management.open);
    assert_eq!(preview_doc(&view).terrain([40, 40]).unwrap().level, 4);
    assert!(
        !preview_doc(&view)
            .record_iter()
            .any(|(_, r)| r.section == "Units")
    );
    assert!(view.scene.as_ref().unwrap().visual.draws.len() > 1000);
    assert!(
        ctx.memory(|m| m.area_rect(egui::Id::unique("map-management")))
            .is_none(),
        "dragging must not create a separate window"
    );
    let start = point(&view, [40, 40]);
    let _ = frame(
        &mut view,
        &ctx,
        vec![egui::Event::PointerMoved(start), button(start, true)],
        None,
    );
    assert!(view.workbench.management.drag.is_some());
    let end = start + egui::vec2(630., 315.) * view.zoom;
    let _ = frame(&mut view, &ctx, vec![egui::Event::PointerMoved(end)], None);
    assert_eq!(
        view.workbench.management.workspace.as_ref().unwrap().pieces[1].offset,
        [41, 20]
    );
    settle(&mut view, &ctx, None);
    assert!(
        view.workbench.management.drag.is_some(),
        "full scene must update while the pointer is still held"
    );
    let shift = view
        .workbench
        .management
        .workspace
        .as_ref()
        .unwrap()
        .compose(&Default::default())
        .unwrap()
        .shift;
    let original_at = [(40 + shift[0]) as u16, (40 + shift[1]) as u16];
    let moved_at = [(61 + shift[0]) as u16, (40 + shift[1]) as u16];
    let preview = preview_doc(&view);
    assert_eq!(preview.terrain(original_at).unwrap().level, 0);
    assert_eq!(preview.terrain(moved_at).unwrap().level, 4);
    assert!(
        preview
            .record_iter()
            .any(|(_, r)| r.section == "Units" && r.cell() == Some(original_at))
    );
    assert!(
        preview
            .record_iter()
            .any(|(_, r)| r.section == "Structures" && r.cell() == Some(moved_at))
    );
    assert_eq!(
        view.center, center,
        "expansion must not move the camera during a drag"
    );
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        original
    );
    let release = end + egui::vec2(30., 15.) * view.zoom;
    let _ = frame(
        &mut view,
        &ctx,
        vec![egui::Event::PointerMoved(release), button(release, false)],
        None,
    );
    settle(&mut view, &ctx, None);
    assert_eq!(
        view.workbench.management.workspace.as_ref().unwrap().pieces[1].offset,
        [42, 20],
        "release movement must be included"
    );
    assert!(view.workbench.management.drag.is_none());
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn main_canvas_cancel_focus_loss_and_zoom_preserve_the_layer_underlay() {
    let (mut view, ctx, _fixture, root) = setup(None);
    settle(&mut view, &ctx, None);
    for zoom in [0.35, 1.25] {
        view.zoom = zoom;
        let _ = frame(
            &mut view,
            &ctx,
            vec![egui::Event::WindowFocused(true)],
            None,
        );
        let start = point(&view, [40, 40]);
        let _ = frame(
            &mut view,
            &ctx,
            vec![egui::Event::PointerMoved(start), button(start, true)],
            None,
        );
        let end = start + egui::vec2(120., 0.) * zoom;
        let _ = frame(&mut view, &ctx, vec![egui::Event::PointerMoved(end)], None);
        assert_eq!(
            view.workbench.management.workspace.as_ref().unwrap().pieces[1].offset,
            [22, 18]
        );
        let event = if zoom < 1. {
            egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }
        } else {
            egui::Event::WindowFocused(false)
        };
        let _ = frame(&mut view, &ctx, vec![event], None);
        let _ = frame(&mut view, &ctx, vec![button(end, false)], None);
        settle(&mut view, &ctx, None);
        assert_eq!(
            view.workbench.management.workspace.as_ref().unwrap().pieces[1].offset,
            [20, 20]
        );
        assert!(view.workbench.management.open);
        assert_eq!(preview_doc(&view).terrain([40, 40]).unwrap().level, 4);
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
