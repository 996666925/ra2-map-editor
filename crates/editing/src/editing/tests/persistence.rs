use super::*;

#[test]
fn late_save_receipt_does_not_clear_new_edits_and_undo_reaches_saved_state() {
    let (mut editor, ctx, root) = editor();
    let path = root.join("edited.map");
    let doc = editor.doc.as_mut().unwrap();
    doc.waypoint(1, [3, 2]).unwrap();
    doc.commit("saved start");
    let snapshot = doc.snapshot();
    let saved_bytes = snapshot.bytes().unwrap();
    editor
        .io
        .send(Job::Save {
            directory: None,
            source: None,
            snapshot,
            path: path.clone(),
            expected: Expected::Exact(None),
        })
        .unwrap();
    editor.saving = true;
    let doc = editor.doc.as_mut().unwrap();
    doc.waypoint(2, [2, 3]).unwrap();
    doc.commit("newer start");
    poll_until(&mut editor, &ctx, |e| !e.saving);
    assert!(editor.dirty());
    assert_eq!(std::fs::read(path).unwrap(), saved_bytes);
    editor.doc.as_mut().unwrap().undo();
    assert!(!editor.dirty());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn late_recovery_is_removed_after_undo_to_clean_document() {
    let (mut editor, ctx, root) = editor();
    let doc = editor.doc.as_mut().unwrap();
    doc.waypoint(1, [3, 2]).unwrap();
    doc.commit("start");
    let snapshot = doc.snapshot();
    let path = editor.recovery.clone().unwrap();
    let meta = RecoveryMeta {
        version: 1,
        name: "test.map".into(),
        directory: root.clone(),
        target: None,
        expected: None,
        resource_profile: None,
        reads_ares: Some(doc.base.reads_ares),
    };
    editor
        .io
        .send(Job::Recover {
            snapshot,
            path: path.clone(),
            meta,
        })
        .unwrap();
    editor.recovering = true;
    editor.doc.as_mut().unwrap().undo();
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        fixture()
    );
    poll_until(&mut editor, &ctx, |e| !e.recovering);
    // Fence the discard behind a real read on the same worker queue.
    editor.io.send(Job::Restore(path.clone())).unwrap();
    poll_until(&mut editor, &ctx, |e| e.status.starts_with("恢复失败"));
    assert!(!path.exists());
    assert!(!editor.dirty());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn untouched_new_map_recovers_without_a_target_and_first_save_clears_dirty() {
    let (mut editor, ctx, root) = editor();
    let bytes = crate::new_map::NewMapOptions {
        title: "新建测试".into(),
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) =
        crate::map::SourceMap::parse("Untitled.map".into(), "新建地图".into(), bytes.clone())
            .unwrap();
    assert_eq!(source.title, "新建测试");
    editor.doc = Some(MapDocument::new(source.edit_base.unwrap()));
    editor.mark_new();
    assert!(editor.dirty());
    assert!(editor.target.is_none());
    assert!(editor.expected.is_none());
    // Cancelling or undoing back to the initial blank state still needs a save.
    let doc = editor.doc.as_mut().unwrap();
    doc.waypoint(2, [80, 80]).unwrap();
    doc.commit("add start");
    doc.undo();
    assert!(editor.dirty());
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        bytes
    );
    editor.last_edit = Instant::now() - Duration::from_secs(4);
    poll_until(&mut editor, &ctx, |e| e.last_recovery.is_some());
    let (meta, recovered) =
        crate::editor_io::read_recovery(editor.recovery.as_ref().unwrap()).unwrap();
    assert_eq!(meta.target, None);
    assert_eq!(recovered, bytes);
    let path = root.join("新地图.map");
    editor
        .io
        .send(Job::Save {
            directory: None,
            source: None,
            snapshot: editor.doc.as_ref().unwrap().snapshot(),
            path: path.clone(),
            expected: Expected::Exact(None),
        })
        .unwrap();
    editor.saving = true;
    poll_until(&mut editor, &ctx, |e| !e.saving);
    assert!(!editor.dirty());
    assert_eq!(editor.target, Some(path.clone()));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
