use super::*;

#[test]
fn unchanged_mode_exits_in_one_poll_without_composition_reload_or_document_edits() {
    let (mut view, ctx, _fixture, root) = setup(None);
    // Start with an ordinary map, without applying setup's draft import.
    view.workbench.management = Default::default();
    for saved_layers in [false, true] {
        if saved_layers {
            view.open_map_management(&ctx, false);
            view.workbench
                .management
                .import_document("snow".into(), &doc(20, 20, 4, "SNOW"))
                .unwrap();
            view.workbench.management.workspace.as_mut().unwrap().pieces[1].offset = [-12, 20];
            view.workbench.management.apply_requested = true;
            settle(&mut view, &ctx, None);
            // Exercise restoration from embedded data rather than the session cache.
            view.workbench.management = Default::default();
        }
        for cancelled_drag in [false, true] {
            let before = view
                .editor
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap();
            let document_state = {
                let doc = view.editor.doc.as_ref().unwrap();
                (
                    doc.state_id,
                    doc.edit_revision(),
                    doc.dirty(),
                    doc.undo_name().map(str::to_owned),
                )
            };
            let camera = view.center;
            view.open_map_management(&ctx, false);
            assert!(view.workbench.management.open);
            if cancelled_drag {
                let m = &mut view.workbench.management;
                let offset = m.workspace.as_ref().unwrap().pieces[0].offset;
                m.drag = Some((egui::Pos2::ZERO, offset));
                m.workspace.as_mut().unwrap().pieces[0].offset[0] += 2;
                m.changed();
                assert!(m.cancel_drag());
            }
            // Matching toolbar request; no settle/wait after clicking Finish.
            let generation = view.generation;
            let jobs = view.workbench.management.composition_jobs;
            view.workbench.management.apply_requested = true;
            view.workbench.management.dirty = true;
            view.poll_map_management(&ctx);
            let m = &view.workbench.management;
            assert!(!m.open);
            assert!(!m.apply_requested && !m.dirty && !m.restore_requested);
            assert!(m.worker.is_none() && m.ready.is_none());
            assert_eq!(m.composition_jobs, jobs);
            assert_eq!(m.published_shift, [0, 0]);
            assert_eq!(view.generation, generation, "must reuse the existing scene");
            assert!(
                !view.loading && !view.editor.refresh && !view.editor.structural_refresh_pending()
            );
            assert_eq!(view.center, camera);
            let doc = view.editor.doc.as_ref().unwrap();
            assert_eq!(
                (
                    doc.state_id,
                    doc.edit_revision(),
                    doc.dirty(),
                    doc.undo_name().map(str::to_owned)
                ),
                document_state
            );
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
        }
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn saved_map_reopens_with_independent_layers_and_canvas_alignment() {
    let (mut view, ctx, fixture, root) = setup(None);
    view.workbench.management.workspace.as_mut().unwrap().pieces[1].offset = [-12, 20];
    view.workbench.management.changed();
    view.workbench.management.apply_requested = true;
    settle(&mut view, &ctx, None);
    let bytes = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let bytes = ra2_map_io::publication::Publisher::default()
        .map_bytes(bytes, &fixture.0)
        .unwrap();
    let saved_path = fixture.0.join("saved.yrm");
    std::fs::write(&saved_path, bytes).unwrap();
    view.open_now(fixture.0.clone(), saved_path.to_string_lossy().into_owned());
    settle(&mut view, &ctx, None);
    assert!(view.editor.doc.is_some());
    let camera = view.center;
    view.open_map_management(&ctx, false);
    settle(&mut view, &ctx, None);
    let management = &view.workbench.management;
    let w = management.workspace.as_ref().unwrap();
    assert_eq!(w.pieces.len(), 2);
    assert_eq!(w.pieces[1].offset, [-12, 20]);
    assert_eq!(view.center, camera - translation(management.document_shift));
    view.workbench
        .management
        .workspace
        .as_mut()
        .unwrap()
        .pieces
        .remove(1);
    view.workbench.management.changed();
    let original = preview_doc(&view);
    assert_eq!(original.terrain([40, 40]).unwrap().level, 0);
    assert!(
        original
            .record_iter()
            .any(|(_, r)| r.section == "Units" && r.cell() == Some([40, 40]))
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn finishing_main_canvas_mode_commits_once_and_reentering_keeps_original_layers_and_camera() {
    let (mut view, ctx, _fixture, root) = setup(None);
    let original = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    view.workbench.management.workspace.as_mut().unwrap().pieces[1].offset = [-12, 20];
    view.workbench.management.changed();
    settle(&mut view, &ctx, None);
    let camera = view.center;
    let shift = view
        .workbench
        .management
        .workspace
        .as_ref()
        .unwrap()
        .compose(&Default::default())
        .unwrap()
        .shift;
    view.workbench.management.apply_requested = true;
    view.workbench.management.dirty = true;
    settle(&mut view, &ctx, None);
    assert!(!view.workbench.management.open);
    assert_eq!(view.center, camera + translation(shift));
    let applied = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    assert_ne!(applied, original);
    assert_eq!(
        view.editor.doc.as_ref().unwrap().undo_name(),
        Some("地图拼接")
    );
    view.open_map_management(&ctx, false);
    settle(&mut view, &ctx, None);
    assert_eq!(view.center, camera);
    assert_eq!(
        view.workbench
            .management
            .workspace
            .as_ref()
            .unwrap()
            .pieces
            .len(),
        2
    );
    view.workbench
        .management
        .workspace
        .as_mut()
        .unwrap()
        .pieces
        .remove(1);
    view.workbench.management.selected = 0;
    view.workbench.management.changed();
    settle(&mut view, &ctx, None);
    assert_eq!(preview_doc(&view).terrain([40, 40]).unwrap().level, 0);
    assert!(
        preview_doc(&view)
            .record_iter()
            .any(|(_, r)| r.section == "Units")
    );
    view.workbench.management.apply_requested = true;
    view.workbench.management.dirty = true;
    settle(&mut view, &ctx, None);
    assert!(view.editor.doc.as_mut().unwrap().undo());
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        applied
    );
    assert!(view.editor.doc.as_mut().unwrap().undo());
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
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
