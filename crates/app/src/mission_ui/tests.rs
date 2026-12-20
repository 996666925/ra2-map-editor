use super::*;

#[test]
fn mission_picks_use_the_visible_markers_cell_except_for_cell_parameters() {
    use mission::schema::ParameterKind as P;

    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let origin = [20, 20];
    let under_pointer = [19, 19];
    let unit = editor
        .edit_document(&scene, "offset marker", |doc| {
            doc.waypoint(42, origin)?;
            doc.waypoint(43, under_pointer)?;
            doc.add_record("Units", under_pointer, "Neutral", "HTNK")?;
            doc.add_record("Units", origin, "Neutral", "MTNK")
        })
        .unwrap();
    let waypoint = editor
        .marker_geometry()
        .iter()
        .find(|m| m.waypoint && m.cell == origin)
        .unwrap()
        .id;
    let pick = |editor: &Editor, kind, marker, expected: Option<&str>| {
        let mut form = MissionUi {
            open: true,
            ..Default::default()
        };
        form.load(editor);
        form.draft.insert("0".into(), "3,old".into());
        form.pick = Some(forms::Pick {
            key: "0".into(),
            row: None,
            index: 1,
            kind,
        });
        form.pick_canvas(editor, under_pointer, marker);
        assert_eq!(form.picking(), expected.is_none());
        assert_eq!(form.draft["0"], format!("3,{}", expected.unwrap_or("old")));
    };
    let waypoint_kind = P::Waypoint { letters: false };
    pick(&editor, P::Type("Foot"), Some(waypoint), Some("MTNK"));
    pick(&editor, waypoint_kind, Some(unit), Some("42"));
    pick(&editor, waypoint_kind, None, Some("43"));
    pick(&editor, P::Cell128, Some(waypoint), Some("2451"));
    editor.layers[1] = false;
    pick(&editor, P::Type("Foot"), Some(waypoint), None);
    editor.layers = [true, true, false];
    pick(&editor, waypoint_kind, Some(unit), None);
    editor.layers[2] = true;
    editor
        .edit_document(&scene, "stacked", |doc| doc.waypoint(44, origin))
        .unwrap();
    pick(&editor, waypoint_kind, Some(unit), None);
    pick(&editor, waypoint_kind, Some(waypoint), Some("42"));
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn saving_a_focused_task_field_commits_once_and_preserves_text_focus() {
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut form = MissionUi {
        open: true,
        kind: Kind::Basic,
        selected: "Basic".into(),
        ..Default::default()
    };
    form.load(&editor);
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    form.draft.insert("Author".into(), "New author".into());
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        ui.text_edit_singleline(form.draft.get_mut("Author").unwrap())
            .request_focus();
        form.completion.observe(ui.ctx());
        form.finish_edit(ui.ctx(), &mut editor, &scene);
        assert!(form.dirty());
        form.finish_for_save(ui.ctx(), &mut editor, &scene);
    });
    assert!(!form.dirty());
    assert!(ctx.text_edit_focused());
    let after = editor.document().unwrap().snapshot().bytes().unwrap();
    form.finish_for_save(&ctx, &mut editor, &scene);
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
fn new_empty_fields_survive_until_filled_without_committing_empty_values() {
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut form = MissionUi {
        open: true,
        kind: Kind::Basic,
        selected: "Basic".into(),
        ..Default::default()
    };
    form.load(&editor);
    form.draft.insert("Author".into(), String::new());
    assert!(!form.dirty());
    form.draft.insert("Name".into(), "新地图".into());
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        form.finish_edit(ui.ctx(), &mut editor, &scene)
    });
    assert!(!form.dirty());
    assert_eq!(form.draft.get("Author"), Some(&String::new()));
    form.draft.insert("Author".into(), "新作者".into());
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        form.finish_edit(ui.ctx(), &mut editor, &scene)
    });
    assert!(!form.dirty());
    assert_eq!(
        editor.document().unwrap().ini_text("Basic", "Author"),
        "新作者"
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn completed_task_fields_apply_automatically_and_stale_edits_never_overwrite_history() {
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut form = MissionUi {
        open: true,
        kind: Kind::Basic,
        selected: "Basic".into(),
        ..Default::default()
    };
    form.load(&editor);
    form.rename_id = "keep-ui-state".into();
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    form.draft.insert("Author".into(), "中文作者".into());
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        form.finish_edit(ui.ctx(), &mut editor, &scene)
    });
    assert!(!form.dirty());
    assert_eq!(
        editor.document().unwrap().ini_text("Basic", "Author"),
        "中文作者"
    );
    assert_eq!(form.rename_id, "keep-ui-state");
    let after = editor.document().unwrap().snapshot().bytes().unwrap();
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
    form.load(&editor);
    form.draft.insert("Author".into(), "stale".into());
    editor
        .document_mut_for_test()
        .unwrap()
        .set_ini("Basic", "Author", Some(b"newer".to_vec()))
        .unwrap();
    editor.commit(&scene, "external edit");
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        form.finish_edit(ui.ctx(), &mut editor, &scene)
    });
    assert!(form.dirty());
    assert!(!form.edit_error.is_empty());
    assert_eq!(
        editor.document().unwrap().ini_text("Basic", "Author"),
        "newer"
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn leaving_with_unapplied_mission_draft_preserves_and_reopens_it() {
    let mut ui = MissionUi::default();
    ui.draft.insert("Name".into(), "unfinished mission".into());
    assert!(!ui.allow_leave());
    assert!(ui.open);
    assert_eq!(ui.draft["Name"], "unfinished mission");
    ui.draft.clear();
    assert!(ui.allow_leave());
}
#[test]
fn applying_removed_and_moved_list_slots_deletes_tail_and_preserves_bytes() {
    let original = BTreeMap::from([
        ("0".into(), b"1,\xD6\xD0".to_vec()),
        ("1".into(), b"2,E1".to_vec()),
        ("2".into(), b"3,E2".to_vec()),
    ]);
    let draft = BTreeMap::from([
        ("0".into(), "2,E1".into()),
        (
            "1".into(),
            String::from_utf8_lossy(&original["0"]).into_owned(),
        ),
    ]);
    let changes: BTreeMap<_, _> = draft_changes(&original, &draft).into_iter().collect();
    assert_eq!(changes["2"], Vec::<u8>::new());
    assert_eq!(changes["1"], b"1,\xD6\xD0");
    let form = MissionUi {
        original,
        draft,
        ..Default::default()
    };
    assert!(form.dirty());
}
#[test]
fn reordered_and_duplicated_event_rows_keep_opaque_legacy_tokens() {
    let original = b"2,999,2,0,\xD6\xD0,13,0,30";
    let mut rows = mission::decode_list(&String::from_utf8_lossy(original), true).unwrap();
    rows.swap(0, 1);
    assert_eq!(
        preserve_csv(Some(original), &mission::encode_list(&rows)),
        b"2,13,0,30,999,2,0,\xD6\xD0"
    );
    rows.push(rows[1].clone());
    assert_eq!(
        preserve_csv(Some(original), &mission::encode_list(&rows)),
        b"3,13,0,30,999,2,0,\xD6\xD0,999,2,0,\xD6\xD0"
    );
}
#[test]
fn diagnostics_cache_tracks_documents_history_installation_and_language() {
    use ra2_map_document::{
        document::{Baseline, MapDocument},
        new_map::NewMapOptions,
    };
    let bytes = NewMapOptions::default().bytes().unwrap();
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    let base = Baseline::parse(bytes.into(), &map).unwrap();
    let mut doc = MapDocument::new(base.clone());
    let mut cache = AuditCache::default();
    let definitions = Arc::new(mission::ExternalDefinitions::default());
    let initial = cache.get(&doc, &definitions);
    assert!(Arc::ptr_eq(&initial, &cache.get(&doc, &definitions)));
    doc.set_ini("Basic", "Player", Some(b"MissingHouse".to_vec()))
        .unwrap();
    doc.commit("change mission");
    let changed = cache.get(&doc, &definitions);
    assert!(!Arc::ptr_eq(&initial, &changed));
    assert!(changed.diagnostics.iter().any(|d| d.field == "Player"));
    doc.undo();
    assert!(cache.get(&doc, &definitions).diagnostics.is_empty());
    doc.redo();
    assert!(
        cache
            .get(&doc, &definitions)
            .diagnostics
            .iter()
            .any(|d| d.field == "Player")
    );
    let replacement = Arc::new(mission::ExternalDefinitions {
        source: "aimd.ini".into(),
        error: Some("missing".into()),
        ..Default::default()
    });
    let report = cache.get(&doc, &replacement);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.issue.message.contains("读取失败"))
    );
    {
        let _language = crate::i18n::enter(crate::i18n::Language::English);
        let english = cache.get(&doc, &replacement);
        assert!(!Arc::ptr_eq(&report, &english));
        assert!(Arc::ptr_eq(&english, &cache.get(&doc, &replacement)));
        let warning = english
            .diagnostics
            .iter()
            .find(|d| d.issue.message.contains("aimd.ini"))
            .unwrap();
        assert!(warning.issue.message.contains("missing"));
        assert!(!warning.issue.message.contains("读取失败"));
    }
    assert!(
        cache
            .get(&doc, &replacement)
            .diagnostics
            .iter()
            .any(|d| d.issue.message.contains("读取失败"))
    );
    let other = MapDocument::new(base);
    assert!(cache.get(&other, &definitions).diagnostics.is_empty());
}
#[test]
fn edited_flag_does_not_transcode_legacy_name_or_extension_tail() {
    let original = b"Americans,<none>,\xD6\xD0,0,1,1,1,0,\xCE\xC4";
    let draft = String::from_utf8_lossy(original).replacen(",0,1,1,1,0,", ",1,1,1,1,0,", 1);
    assert_eq!(
        preserve_csv(Some(original), &draft),
        b"Americans,<none>,\xD6\xD0,1,1,1,1,0,\xCE\xC4"
    );
}
