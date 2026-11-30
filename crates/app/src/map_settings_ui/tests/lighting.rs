use super::*;

#[test]
fn save_finishes_focused_lighting_but_preserves_invalid_input_and_resize_plans() {
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut form = MapSettingsUi {
        open: true,
        tab: 1,
        ..Default::default()
    };
    form.load(editor.doc.as_ref().unwrap());
    form.light_editing = true;
    form.light
        .as_mut()
        .unwrap()
        .values
        .insert("Ambient".into(), "0.65".into());
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        ui.text_edit_singleline(
            form.light
                .as_mut()
                .unwrap()
                .values
                .get_mut("Ambient")
                .unwrap(),
        )
        .request_focus();
        form.completion.observe(ui.ctx());
        form.finish_edits(ui.ctx(), &mut editor, &scene);
        assert!(form.dirty());
        form.finish_for_save(ui.ctx(), &mut editor, &scene);
    });
    assert!(!form.dirty());
    assert_eq!(
        editor.doc.as_ref().unwrap().ini_text("Lighting", "Ambient"),
        "0.65"
    );
    let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    form.light_editing = true;
    form.light
        .as_mut()
        .unwrap()
        .values
        .insert("Ambient".into(), "NaN".into());
    form.finish_for_save(&ctx, &mut editor, &scene);
    assert!(!form.allow_leave());
    assert_eq!(form.light.as_ref().unwrap().values["Ambient"], "NaN");
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        before
    );
    form.light
        .as_mut()
        .unwrap()
        .values
        .insert("Ambient".into(), "0.7".into());
    form.options.as_mut().unwrap().width += 1;
    form.finish_for_save(&ctx, &mut editor, &scene);
    assert!(!form.allow_leave());
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn completed_lighting_is_undoable_and_invalid_or_stale_input_cannot_write() {
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut form = MapSettingsUi {
        open: true,
        tab: 1,
        ..Default::default()
    };
    form.load(editor.doc.as_ref().unwrap());
    let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    form.light
        .as_mut()
        .unwrap()
        .values
        .insert("Ambient".into(), "0.65".into());
    form.light_editing = true;
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        form.finish_edits(ui.ctx(), &mut editor, &scene);
    });
    assert!(!form.dirty());
    assert_eq!(
        editor.doc.as_ref().unwrap().ini_text("Lighting", "Ambient"),
        "0.65"
    );
    let after = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    editor.history(false, &scene);
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        before
    );
    editor.history(true, &scene);
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        after
    );

    form.load(editor.doc.as_ref().unwrap());
    form.light
        .as_mut()
        .unwrap()
        .values
        .insert("Ambient".into(), "NaN".into());
    form.light_editing = true;
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        form.finish_edits(ui.ctx(), &mut editor, &scene);
    });
    assert!(form.dirty());
    assert!(form.message.starts_with("尚未生效"));
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        after
    );

    form.light
        .as_mut()
        .unwrap()
        .values
        .insert("Ambient".into(), "0.7".into());
    editor
        .doc
        .as_mut()
        .unwrap()
        .set_ini("Lighting", "Ambient", Some(b"0.8".to_vec()))
        .unwrap();
    editor.commit(&scene, "external edit");
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        form.finish_edits(ui.ctx(), &mut editor, &scene);
    });
    assert!(form.message.contains("文档已变化"));
    assert_eq!(
        editor.doc.as_ref().unwrap().ini_text("Lighting", "Ambient"),
        "0.8"
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn lighting_preview_and_pending_resize_do_not_auto_write() {
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut form = MapSettingsUi::default();
    form.smoke_preview(editor.doc.as_ref().unwrap(), Profile::Ion);
    let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        form.finish_edits(ui.ctx(), &mut editor, &scene);
    });
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        before
    );
    form.light_editing = true;
    form.options.as_mut().unwrap().width += 1;
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        form.finish_edits(ui.ctx(), &mut editor, &scene);
    });
    assert!(form.dirty());
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
