use super::*;

#[test]
fn document_edit_rolls_back_failures_and_commits_success_once() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let before = editor.document().unwrap().snapshot().bytes().unwrap();

    let error: anyhow::Result<()> = editor.edit_document(&scene, "failed edit", |doc| {
        doc.waypoint(3, [10, 11])?;
        anyhow::bail!("reject edit")
    });
    assert!(error.is_err());
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    assert!(editor.document().unwrap().undo_name().is_none());

    editor.edit_document(&scene, "no-op", |_| Ok(())).unwrap();
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    assert!(editor.document().unwrap().undo_name().is_none());

    editor
        .edit_document(&scene, "add waypoint", |doc| doc.waypoint(3, [10, 11]))
        .unwrap();
    assert_eq!(editor.document().unwrap().undo_name(), Some("add waypoint"));
    let after = editor.document().unwrap().snapshot().bytes().unwrap();
    assert_ne!(after, before);

    editor.history(false, &scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    editor.history(true, &scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        after
    );

    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn document_edits_cannot_interleave_with_an_active_region_gesture() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor.tool = Tool::Region;
    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    assert!(editor.gesture_active());

    let mut edit_called = false;
    let result = editor.edit_document(&scene, "interleaved edit", |_| {
        edit_called = true;
        Ok(())
    });
    assert!(result.is_err());
    assert!(!edit_called);

    let mut replace_called = false;
    let result = editor.replace_document_state(|_| {
        replace_called = true;
        Ok((false, ()))
    });
    assert!(result.is_err());
    assert!(!replace_called);

    editor.cancel_active(&scene);
    assert!(!editor.gesture_active());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn selecting_without_a_brush_does_not_create_an_active_gesture() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor.pointer(&scene, Some([20, 20]), true, false, true, None);

    assert!(!editor.gesture_active());
    assert!(editor.interaction_state()["brush"].is_null());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn document_replacement_and_load_preparation_own_lifecycle_transitions() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor.selected = Some(u64::MAX);
    let replacement = crate::new_map::NewMapOptions {
        width: 21,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();

    let (changed, result) = editor
        .replace_document_state(|doc| {
            doc.replace_bytes(replacement, "resize")
                .map(|changed| (changed, "replacement"))
        })
        .unwrap();
    assert!(changed);
    assert_eq!(result, "replacement");
    assert!(editor.structural_refresh);
    assert!(editor.selected.is_none());
    assert_eq!(editor.document().unwrap().undo_name(), Some("resize"));

    let directory = root.join("next-project");
    editor.set_directory(directory.clone());
    editor.set_target_for_test(Some(root.join("old.map")));
    editor.set_recovery_path_for_test(Some(root.join("recovery/old.yrrec")));
    editor.prepare_document_load(directory.clone());

    assert!(editor.document().is_none());
    assert_eq!(editor.directory(), directory.as_path());
    assert!(editor.target().is_none());
    assert!(editor.session.recovery.is_none());
    assert!(editor.records().is_empty());
    assert!(editor.selected.is_none());

    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
