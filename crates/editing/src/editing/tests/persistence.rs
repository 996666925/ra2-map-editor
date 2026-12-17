use super::*;

#[test]
fn archive_identity_never_adopts_a_same_name_disk_target_and_save_as_changes_reload_only() {
    use ra2_map_document::source::MapInput;
    let (mut editor, _, root) = editor();
    let path = root.join("same-name.map");
    std::fs::write(&path, b"unrelated disk file").unwrap();
    let mut scene = terrain_scene();
    let input = MapInput::Archive {
        name: "same-name.map".into(),
    };
    scene.source.name = path.display().to_string();
    scene.source.input = Some(input.clone());
    editor.attach(&scene);
    assert!(editor.target().is_none());
    assert_eq!(editor.reload_input(), Some(input.clone()));
    let (loaded_name, loaded_bytes) = editor.loaded_source().unwrap();
    let loaded_name = loaded_name.to_owned();
    let doc = editor.document().unwrap();
    let (document, state) = (doc.id, doc.state_id);
    let saved = root.join("saved-copy.map");
    let stamp = Stamp::bytes(b"saved bytes");
    editor.complete_save(
        document,
        state,
        saved.clone(),
        Ok(crate::editor_io::Saved {
            stamp,
            warning: None,
        }),
    );
    assert_eq!(editor.target(), Some(&saved));
    assert_eq!(editor.reload_input(), Some(MapInput::Disk { path: saved }));
    assert_eq!(editor.source_input(), Some(&input));
    assert_eq!(
        editor.loaded_source().unwrap(),
        (loaded_name.as_str(), loaded_bytes)
    );
    editor.prepare_document_load(root.clone());
    assert!(editor.reload_input().is_none());
    assert!(editor.source_input().is_none());
}

#[test]
fn late_save_receipt_does_not_clear_new_edits_and_undo_reaches_saved_state() {
    let (mut editor, ctx, root) = editor();
    let path = root.join("edited.map");
    let doc = editor.session.document.as_mut().unwrap();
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
    let doc = editor.session.document.as_mut().unwrap();
    doc.waypoint(2, [2, 3]).unwrap();
    doc.commit("newer start");
    poll_until(&mut editor, &ctx, |e| !e.saving);
    assert!(editor.dirty());
    assert_eq!(
        std::fs::read(path).unwrap(),
        ra2_map_document::digest::embed(&saved_bytes).unwrap()
    );
    editor.session.document.as_mut().unwrap().undo();
    assert!(!editor.dirty());
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        saved_bytes
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn late_recovery_is_removed_after_undo_to_clean_document() {
    let (mut editor, ctx, root) = editor();
    let doc = editor.session.document.as_mut().unwrap();
    doc.waypoint(1, [3, 2]).unwrap();
    doc.commit("start");
    let snapshot = doc.snapshot();
    let path = editor.session.recovery.clone().unwrap();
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
    editor.session.lifecycle.begin_recovery();
    editor.session.document.as_mut().unwrap().undo();
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        fixture()
    );
    poll_until(&mut editor, &ctx, |e| !e.session.lifecycle.recovering());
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
    editor.session.document = Some(MapDocument::new(source.edit_base.unwrap()));
    editor.mark_new();
    assert!(editor.dirty());
    assert!(editor.session.target.is_none());
    assert!(editor.session.expected.is_none());
    // Cancelling or undoing back to the initial blank state still needs a save.
    let doc = editor.session.document.as_mut().unwrap();
    doc.waypoint(2, [80, 80]).unwrap();
    doc.commit("add start");
    doc.undo();
    assert!(editor.dirty());
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        bytes
    );
    editor
        .session
        .lifecycle
        .set_last_edit(Instant::now() - Duration::from_secs(4));
    poll_until(&mut editor, &ctx, |e| e.session.lifecycle.has_recovery());
    let (meta, recovered) =
        crate::editor_io::read_recovery(editor.session.recovery.as_ref().unwrap()).unwrap();
    assert_eq!(meta.target, None);
    assert_eq!(recovered, bytes);
    let path = root.join("新地图.map");
    editor
        .io
        .send(Job::Save {
            directory: None,
            source: None,
            snapshot: editor.session.document.as_ref().unwrap().snapshot(),
            path: path.clone(),
            expected: Expected::Exact(None),
        })
        .unwrap();
    editor.saving = true;
    poll_until(&mut editor, &ctx, |e| !e.saving);
    assert!(!editor.dirty());
    assert_eq!(editor.session.target, Some(path.clone()));
    assert_eq!(
        std::fs::read(&path).unwrap(),
        ra2_map_document::digest::embed(&bytes).unwrap()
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
        bytes
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn file_worker_disconnect_releases_busy_states_without_losing_unsaved_data() {
    let (mut editor, ctx, root) = editor();
    let target = root.join("original.map");
    std::fs::write(&target, b"original bytes").unwrap();
    let recovery = editor.session.recovery.clone().unwrap();
    std::fs::write(&recovery, b"existing recovery").unwrap();
    let doc = editor.session.document.as_mut().unwrap();
    doc.waypoint(1, [3, 2]).unwrap();
    doc.commit("unsaved edit");
    let before = doc.snapshot().bytes().unwrap();
    let saved_state = doc.saved_state;
    editor.session.target = Some(target.clone());
    editor.saving = true;
    editor.session.lifecycle.begin_recovery();
    editor.exporting = true;
    editor.launching = true;
    editor
        .session
        .lifecycle
        .set_last_edit(Instant::now() - Duration::from_secs(10));
    let (sender, receiver) = std::sync::mpsc::channel();
    editor.io.results = receiver;
    drop(sender);

    editor.poll(&ctx);
    assert!(editor.io.is_disconnected());
    assert!(
        !editor.saving
            && !editor.session.lifecycle.recovering()
            && !editor.exporting
            && !editor.launching
    );
    assert!(!editor.saved);
    assert!(!editor.status.is_empty());
    assert!(editor.dirty());
    assert_eq!(
        editor.session.document.as_ref().unwrap().saved_state,
        saved_state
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
    assert_eq!(std::fs::read(&target).unwrap(), b"original bytes");
    assert_eq!(std::fs::read(&recovery).unwrap(), b"existing recovery");

    // A later UI message must survive polling, with no new autosave submitted.
    editor.status = "later message".into();
    editor.poll(&ctx);
    assert_eq!(editor.status, "later message");
    assert!(!editor.session.lifecycle.recovering());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn queued_save_success_is_applied_before_reporting_file_worker_disconnect() {
    let (mut editor, ctx, root) = editor();
    let doc = editor.session.document.as_mut().unwrap();
    doc.waypoint(1, [3, 2]).unwrap();
    doc.commit("saved edit");
    let state = doc.state_id;
    let document = doc.id;
    let stamp = Stamp::bytes(&doc.snapshot().bytes().unwrap());
    doc.waypoint(2, [4, 2]).unwrap();
    doc.commit("newer edit");
    let before = doc.snapshot().bytes().unwrap();
    editor.saving = true;
    let target = root.join("saved.map");
    let (sender, receiver) = std::sync::mpsc::channel();
    sender
        .send(Done::Save {
            document,
            state,
            path: target.clone(),
            result: Ok(crate::editor_io::Saved {
                stamp,
                warning: None,
            }),
        })
        .unwrap();
    drop(sender);
    editor.io.results = receiver;

    editor.poll(&ctx);
    assert!(editor.io.is_disconnected());
    assert!(!editor.saving);
    assert!(editor.saved);
    assert_eq!(editor.session.target.as_ref(), Some(&target));
    assert_eq!(editor.session.expected, Some(stamp));
    assert_eq!(
        editor.session.document.as_ref().unwrap().saved_state,
        Some(state)
    );
    assert!(editor.dirty());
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
