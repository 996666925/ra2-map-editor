use super::*;

#[test]
fn invalid_reference_ids_report_the_localized_field_name() {
    let doc = crate::test_support::document();
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let message = existing_id(&doc, Kind::Trigger, "invalid,id").unwrap_err();
    assert_eq!(
        message.to_string(),
        "Trigger cannot be empty or contain commas, semicolons, or control characters."
    );
}

fn seed_reinforcement_team(doc: &mut MapDocument) {
    super::super::create(doc, Kind::TaskForce, "TESTTF", "Neutral", None).unwrap();
    super::super::create(doc, Kind::Script, "TESTSC", "Neutral", None).unwrap();
    super::super::create(doc, Kind::Team, "TESTTM", "Neutral", None).unwrap();
    doc.commit("seed");
}

#[test]
fn template_names_in_triggers_and_tags_are_independent_of_ui_language() {
    use ra2_map_i18n::{Language, enter, text};

    let generate = |language| {
        let _language = enter(language);
        let mut doc = crate::test_support::document();
        seed_reinforcement_team(&mut doc);
        for (template, name) in [
            (Template::Empty, "空白触发器"),
            (Template::TimedVictory, "定时胜利"),
            (Template::Reinforcement, "定时增援"),
            (Template::EnterCell, "进入区域"),
            (Template::Destroyed, "目标被摧毁"),
            (Template::LocalVariable, "局部变量条件"),
        ] {
            let id = create(&mut doc, template).unwrap();
            let tags = tags(&doc, &id);
            assert_eq!(tags.len(), 1);
            assert_eq!(csv(&doc.ini_text("Triggers", &id))[2], name);
            assert_eq!(doc.ini_text("Tags", &tags[0]), format!("0,{name},{id}"));
        }
        (
            text(Template::Empty.label()),
            doc.snapshot().bytes().unwrap(),
        )
    };
    let (zh_label, zh_map) = generate(Language::Chinese);
    let (en_label, en_map) = generate(Language::English);
    assert_ne!(zh_label, en_label);
    assert_eq!(zh_map, en_map);
}

#[test]
fn templates_create_complete_graphs_and_roundtrip_with_history() {
    for template in Template::ALL {
        let mut doc = crate::test_support::document();
        if template == Template::Reinforcement {
            seed_reinforcement_team(&mut doc);
        }
        let before = doc.snapshot().bytes().unwrap();
        let id = create(&mut doc, template).unwrap();
        let tags = tags(&doc, &id);
        assert_eq!(tags.len(), 1);
        assert_eq!(csv(&doc.ini_text("Tags", &tags[0]))[2], id);
        let events = decode_list(&doc.ini_text("Events", &id), true).unwrap();
        let actions = decode_list(&doc.ini_text("Actions", &id), false).unwrap();
        if template == Template::TimedVictory {
            assert_eq!(events[0], ["13", "0", "30"]);
            assert_eq!(actions[0][0], "67");
        }
        if template == Template::EnterCell {
            assert_eq!(events[0], ["1", "0", "-1"]);
        }
        assert!(
            !diagnostics(&doc, None)
                .iter()
                .any(|d| d.issue.id == id && d.severity == Severity::Error)
        );
        doc.commit("create template");
        let after = doc.snapshot().bytes().unwrap();
        let map = vera20k_core::map::map_file::load_from_bytes(after.clone()).unwrap();
        let reloaded =
            MapDocument::new(crate::document::Baseline::parse(after.clone().into(), &map).unwrap());
        assert_eq!(
            doc.ini_text("Events", &id),
            reloaded.ini_text("Events", &id)
        );
        assert_eq!(
            doc.ini_text("Actions", &id),
            reloaded.ini_text("Actions", &id)
        );
        assert_eq!(tags, self::tags(&reloaded, &id));
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        doc.redo();
        assert_eq!(doc.snapshot().bytes().unwrap(), after);
    }
}

#[test]
fn failed_reinforcement_template_leaves_no_partial_definitions_or_history() {
    let mut doc = crate::test_support::document();
    let before = doc.snapshot().bytes().unwrap();
    assert!(create(&mut doc, Template::Reinforcement).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert!(ids(&doc, Kind::Trigger).is_empty());
    assert!(ids(&doc, Kind::Tag).is_empty());
}

#[test]
fn copy_has_its_own_tag_and_preserves_legacy_bytes_and_repeat_mode() {
    let mut doc = crate::test_support::document();
    let original = create(&mut doc, Template::TimedVictory).unwrap();
    let tag = tags(&doc, &original)[0].clone();
    doc.set_ini("Tags", &tag, Some(format!("2,old,{original}").into_bytes()))
        .unwrap();
    let mut header = doc.ini_value("Triggers", &original).unwrap();
    let mut columns: Vec<Vec<u8>> = header.split(|b| *b == b',').map(<[u8]>::to_vec).collect();
    columns[2] = b"[Legacy]\xD6\xD0".to_vec();
    header = columns.join(&b',');
    header.extend_from_slice(b",\xD6\xD0");
    doc.set_ini("Triggers", &original, Some(header.clone()))
        .unwrap();
    bind(&mut doc, &tag, [2, 2], None, false).unwrap();
    doc.commit("original");
    let before = doc.snapshot().bytes().unwrap();
    let copy = duplicate(&mut doc, &original).unwrap();
    let new_tag = tags(&doc, &copy)[0].clone();
    assert_ne!(new_tag, tag);
    columns[2].extend_from_slice(b" (Copy)");
    let mut expected = columns.join(&b',');
    expected.extend_from_slice(b",\xD6\xD0");
    assert_eq!(doc.ini_value("Triggers", &copy).unwrap(), expected);
    assert_eq!(doc.ini_value("Triggers", &original).unwrap(), header);
    assert_eq!(csv(&doc.ini_text("Tags", &new_tag)), ["2", "old", &copy]);
    assert_eq!(
        doc.ini_text("CellTags", &cell_key(&doc, [2, 2]).unwrap()),
        tag
    );
    doc.commit("copy");
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn deleting_a_bound_trigger_rolls_back_all_tag_removals() {
    let mut doc = crate::test_support::document();
    let id = create(&mut doc, Template::Empty).unwrap();
    let unbound = tags(&doc, &id)[0].clone();
    put(&mut doc, "Tags", "BOUND", format!("0,bound,{id}")).unwrap();
    bind(&mut doc, "BOUND", [2, 2], None, false).unwrap();
    doc.commit("bind");
    let before = doc.snapshot().bytes().unwrap();
    assert!(delete(&mut doc, &id).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert!(doc.ini_value("Tags", &unbound).is_some());
    let key = cell_key(&doc, [2, 2]).unwrap();
    doc.set_ini("CellTags", &key, None).unwrap();
    doc.commit("unbind");
    let unbound_bytes = doc.snapshot().bytes().unwrap();
    delete(&mut doc, &id).unwrap();
    doc.commit("delete trigger");
    assert!(ids(&doc, Kind::Trigger).is_empty());
    assert!(ids(&doc, Kind::Tag).is_empty());
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), unbound_bytes);
}

#[test]
fn binding_requires_explicit_replacement_and_preserves_object_bytes() {
    let mut doc = crate::test_support::document();
    let first = create(&mut doc, Template::Empty).unwrap();
    let second = create(&mut doc, Template::Empty).unwrap();
    let tag = tags(&doc, &first)[0].clone();
    let other = tags(&doc, &second)[0].clone();
    let object = doc
        .record_iter()
        .find(|(_, r)| r.section == "Infantry" && r.value.ends_with(b"\xD6\xD0"))
        .map(|(id, _)| id)
        .unwrap();
    let old = doc.record(object).unwrap().clone();
    bind(&mut doc, &tag, [2, 2], Some(object), false).unwrap();
    assert!(doc.record(object).unwrap().value.ends_with(b"\xD6\xD0"));
    assert!(bind(&mut doc, &other, [2, 2], Some(object), false).is_err());
    assert_eq!(doc.record(object).unwrap().fields()[8], tag);
    bind(&mut doc, &other, [2, 2], Some(object), true).unwrap();
    assert_eq!(doc.record(object).unwrap().fields()[8], other);
    assert_ne!(doc.record(object).unwrap().value, old.value);
    bind(&mut doc, &tag, [2, 2], None, false).unwrap();
    assert!(bind(&mut doc, &other, [2, 2], None, false).is_err());
    assert_eq!(
        doc.ini_text("CellTags", &cell_key(&doc, [2, 2]).unwrap()),
        tag
    );
    assert!(delete(&mut doc, &second).is_err());
}

#[test]
fn linked_trigger_deletion_fails_atomically() {
    let mut doc = crate::test_support::document();
    let target = create(&mut doc, Template::Empty).unwrap();
    let source = create(&mut doc, Template::Empty).unwrap();
    put(
        &mut doc,
        "Triggers",
        &source,
        format!("Neutral,{target},linked,0,1,1,1,0"),
    )
    .unwrap();
    let before = doc.snapshot().bytes().unwrap();
    assert!(delete(&mut doc, &target).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn batch_updates_only_selected_columns_and_preserves_legacy_name_bytes() {
    let mut doc = crate::test_support::document();
    let id = create(&mut doc, Template::TimedVictory).unwrap();
    let untouched = create(&mut doc, Template::Empty).unwrap();
    let untouched_header = doc.ini_value("Triggers", &untouched).unwrap();
    let raw = b"Neutral,<none>,[Old.Path]\xD6\xD0, 0 ,1,0,1,7,\xFFopaque";
    doc.set_ini("Triggers", &id, Some(raw.to_vec())).unwrap();
    let events = doc.ini_value("Events", &id).unwrap();
    let actions = doc.ini_value("Actions", &id).unwrap();
    let tag = tags(&doc, &id)[0].clone();
    let tag_bytes = doc.ini_value("Tags", &tag).unwrap();
    doc.commit("seed");
    let before = doc.snapshot().bytes().unwrap();
    batch_edit(
        &mut doc,
        std::slice::from_ref(&id),
        &BatchEdit {
            enabled: Some(false),
            difficulties: Some([false, true, false]),
            group: Some("A.B".into()),
            ..BatchEdit::default()
        },
    )
    .unwrap();
    assert_eq!(
        doc.ini_value("Triggers", &id).unwrap(),
        b"Neutral,<none>,[A.B]\xD6\xD0,1,0,1,0,7,\xFFopaque"
    );
    batch_edit(
        &mut doc,
        std::slice::from_ref(&id),
        &BatchEdit {
            owner: Some("Special".into()),
            enabled: Some(true),
            group: Some(String::new()),
            ..BatchEdit::default()
        },
    )
    .unwrap();
    assert_eq!(
        doc.ini_value("Triggers", &id).unwrap(),
        b"Special,<none>,\xD6\xD0,0,0,1,0,7,\xFFopaque"
    );
    assert_eq!(
        doc.ini_value("Triggers", &untouched).unwrap(),
        untouched_header
    );
    assert_eq!(doc.ini_value("Events", &id).unwrap(), events);
    assert_eq!(doc.ini_value("Actions", &id).unwrap(), actions);
    assert_eq!(doc.ini_value("Tags", &tag).unwrap(), tag_bytes);
    doc.commit("batch");
    let after = doc.snapshot().bytes().unwrap();
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    doc.redo();
    assert_eq!(doc.snapshot().bytes().unwrap(), after);
}

#[test]
fn batch_failure_restores_all_targets_and_preexisting_pending_edits() {
    let mut doc = crate::test_support::document();
    let first = create(&mut doc, Template::Empty).unwrap();
    let broken = create(&mut doc, Template::Empty).unwrap();
    doc.set_ini("Triggers", &broken, Some(b"Neutral,<none>,short".to_vec()))
        .unwrap();
    doc.commit("seed");
    put(&mut doc, "Basic", "Name", "pending user edit").unwrap();
    let before = doc.snapshot().bytes().unwrap();
    let pending = doc.pending_targets().cloned().collect::<Vec<_>>();
    let patch = BatchEdit {
        enabled: Some(false),
        ..BatchEdit::default()
    };
    for targets in [vec![first.clone(), "MISSING".into()], vec![first, broken]] {
        assert!(batch_edit(&mut doc, &targets, &patch).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        assert_eq!(doc.pending_targets().cloned().collect::<Vec<_>>(), pending);
    }
    doc.commit("pending only");
    doc.undo();
    assert!(doc.ini_value("Basic", "Name").is_none());
}

#[test]
fn batch_rejects_unknown_owners_and_invalid_group_paths_without_changes() {
    let mut doc = crate::test_support::document();
    let id = create(&mut doc, Template::Empty).unwrap();
    let before = doc.snapshot().bytes().unwrap();
    for patch in [
        BatchEdit {
            owner: Some("MissingHouse".into()),
            ..BatchEdit::default()
        },
        BatchEdit {
            owner: Some("Neutral,Special".into()),
            ..BatchEdit::default()
        },
        BatchEdit {
            group: Some("A..B".into()),
            ..BatchEdit::default()
        },
        BatchEdit {
            group: Some("[A.B]".into()),
            ..BatchEdit::default()
        },
        BatchEdit {
            group: Some("A;comment".into()),
            ..BatchEdit::default()
        },
        BatchEdit {
            group: Some("A. B".into()),
            ..BatchEdit::default()
        },
        BatchEdit {
            group: Some("A\nB".into()),
            ..BatchEdit::default()
        },
    ] {
        assert!(batch_edit(&mut doc, std::slice::from_ref(&id), &patch).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
    super::super::create(&mut doc, Kind::House, "CustomHouse", "Neutral", None).unwrap();
    batch_edit(
        &mut doc,
        &[id.clone(), id.clone()],
        &BatchEdit {
            owner: Some("CustomHouse".into()),
            ..BatchEdit::default()
        },
    )
    .unwrap();
    assert_eq!(csv(&doc.ini_text("Triggers", &id))[0], "CustomHouse");
}

fn reinforcement_spec() -> ReinforcementSpec {
    ReinforcementSpec {
        name: "Arrival".into(),
        owner: "Neutral".into(),
        seconds: 45,
        team: None,
        waypoint: 0,
        members: vec![(3, "E1".into()), (1, "MTNK".into())],
        script: None,
    }
}

fn reinforcement_team(doc: &MapDocument, trigger: &str) -> String {
    let actions = decode_list(&doc.ini_text("Actions", trigger), false).unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0][0], "7");
    actions[0][2].clone()
}

#[test]
fn reinforcement_creates_all_dependencies_from_empty_and_undoes_together() {
    let mut doc = crate::test_support::document();
    let before = doc.snapshot().bytes().unwrap();
    let spec = reinforcement_spec();
    let id = create_reinforcement(&mut doc, &spec).unwrap();
    let team = reinforcement_team(&doc, &id);
    assert_eq!(ids(&doc, Kind::Team), std::slice::from_ref(&team));
    assert_eq!(doc.ini_text(&team, "House"), spec.owner);
    assert_eq!(doc.ini_text(&team, "Waypoint"), "A");
    let script = doc.ini_text(&team, "Script");
    assert_eq!(ids(&doc, Kind::Script), std::slice::from_ref(&script));
    assert_eq!(doc.ini_text(&script, "0"), "3,0");
    let task = doc.ini_text(&team, "TaskForce");
    assert_eq!(ids(&doc, Kind::TaskForce), std::slice::from_ref(&task));
    assert_eq!(doc.ini_text(&task, "0"), "3,E1");
    assert_eq!(doc.ini_text(&task, "1"), "1,MTNK");
    assert_eq!(
        decode_list(&doc.ini_text("Events", &id), true).unwrap(),
        vec![vec!["13", "0", "45"]]
    );
    assert_eq!(csv(&doc.ini_text("Triggers", &id))[2], spec.name);
    assert_eq!(tags(&doc, &id).len(), 1);
    assert!(
        !diagnostics(&doc, None)
            .iter()
            .any(|d| d.severity == Severity::Error)
    );
    doc.commit("reinforcement");
    let after = doc.snapshot().bytes().unwrap();
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    doc.redo();
    assert_eq!(doc.snapshot().bytes().unwrap(), after);
}

#[test]
fn reinforcement_reuses_only_the_selected_existing_team_without_mutating_it() {
    let mut doc = crate::test_support::document();
    let first = create_reinforcement(&mut doc, &reinforcement_spec()).unwrap();
    let second = create_reinforcement(&mut doc, &reinforcement_spec()).unwrap();
    let selected = reinforcement_team(&doc, &second);
    assert_ne!(selected, reinforcement_team(&doc, &first));
    let definitions: Vec<_> = [Kind::Team, Kind::Script, Kind::TaskForce]
        .into_iter()
        .flat_map(|kind| ids(&doc, kind).into_iter().map(move |id| (kind, id)))
        .map(|(kind, id)| (kind, id.clone(), fields(&doc, kind, &id)))
        .collect();
    let mut spec = reinforcement_spec();
    spec.team = Some(selected.to_ascii_lowercase());
    // These are unused when referencing an existing team.
    spec.members.clear();
    spec.script = Some("not an existing script".into());
    let id = create_reinforcement(&mut doc, &spec).unwrap();
    assert_eq!(reinforcement_team(&doc, &id), selected);
    assert_eq!(ids(&doc, Kind::Team).len(), 2);
    assert_eq!(ids(&doc, Kind::TaskForce).len(), 2);
    assert_eq!(ids(&doc, Kind::Script).len(), 2);
    for (kind, id, original) in definitions {
        assert_eq!(fields(&doc, kind, &id), original);
    }
}

#[test]
fn reinforcement_new_team_overwrites_factory_first_edges_and_uses_selected_script() {
    let mut doc = crate::test_support::document();
    create_reinforcement(&mut doc, &reinforcement_spec()).unwrap();
    super::super::create(&mut doc, Kind::Script, "SELECTED", "Neutral", None).unwrap();
    let script_before = fields(&doc, Kind::Script, "SELECTED");
    doc.waypoint(26, [2, 2]).unwrap();
    let first_task = ids(&doc, Kind::TaskForce)[0].clone();
    let first_script = ids(&doc, Kind::Script)[0].clone();
    let mut spec = reinforcement_spec();
    spec.script = Some("selected".into());
    spec.waypoint = 26;
    spec.members = vec![(9, "APOC".into())];
    let id = create_reinforcement(&mut doc, &spec).unwrap();
    let team = reinforcement_team(&doc, &id);
    assert_eq!(doc.ini_text(&team, "Script"), "SELECTED");
    assert_eq!(doc.ini_text(&team, "Waypoint"), "AA");
    assert_eq!(fields(&doc, Kind::Script, "SELECTED"), script_before);
    let task = doc.ini_text(&team, "TaskForce");
    assert_ne!(task, first_task);
    assert_eq!(doc.ini_text(&task, "0"), "9,APOC");
    assert_eq!(doc.ini_text(&first_task, "0"), "3,E1");
    // Without an explicit script, create a fresh default instead of using either existing one.
    spec.script = None;
    let id = create_reinforcement(&mut doc, &spec).unwrap();
    let team = reinforcement_team(&doc, &id);
    let script = doc.ini_text(&team, "Script");
    assert_ne!(script, first_script);
    assert_ne!(script, "SELECTED");
    assert_eq!(doc.ini_text(&script, "0"), "3,0");
}

#[test]
fn reinforcement_rejects_invalid_waypoints_inputs_and_references_atomically() {
    let mut doc = crate::test_support::document();
    put(&mut doc, "Basic", "Name", "pending").unwrap();
    let before = doc.snapshot().bytes().unwrap();
    let pending = doc.pending_targets().cloned().collect::<Vec<_>>();
    let mut cases = Vec::new();
    for waypoint in [1, schema::MAX_WAYPOINT_INDEX + 1, u32::MAX] {
        let mut spec = reinforcement_spec();
        spec.waypoint = waypoint;
        cases.push(spec);
    }
    let mut spec = reinforcement_spec();
    spec.seconds = u32::MAX;
    cases.push(spec);
    for name in ["", " ", "bad,name", "bad;comment", "bad\nname"] {
        let mut spec = reinforcement_spec();
        spec.name = name.into();
        cases.push(spec);
    }
    let mut spec = reinforcement_spec();
    spec.owner = "MISSING".into();
    cases.push(spec);
    for members in [
        vec![],
        vec![(0, "E1".into())],
        vec![(u32::MAX, "E1".into())],
        vec![(1, "E1,extra".into())],
        vec![(1, "".into())],
        vec![(1, "E1".into()); 7],
    ] {
        let mut spec = reinforcement_spec();
        spec.members = members;
        cases.push(spec);
    }
    let mut spec = reinforcement_spec();
    spec.team = Some("MISSING".into());
    cases.push(spec);
    let mut spec = reinforcement_spec();
    spec.script = Some("MISSING".into());
    cases.push(spec);
    // A registry entry with no section does not constitute a usable definition.
    let checkpoint = doc.edit_checkpoint();
    put(&mut doc, "TeamTypes", "0", "GHOSTTEAM").unwrap();
    put(&mut doc, "ScriptTypes", "0", "GHOSTSCRIPT").unwrap();
    let mut spec = reinforcement_spec();
    spec.team = Some("GHOSTTEAM".into());
    assert!(create_reinforcement(&mut doc, &spec).is_err());
    spec.team = None;
    spec.script = Some("GHOSTSCRIPT".into());
    assert!(create_reinforcement(&mut doc, &spec).is_err());
    doc.restore_edit(&checkpoint).unwrap();
    for spec in cases {
        assert!(create_reinforcement(&mut doc, &spec).is_err(), "{spec:?}");
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
    assert_eq!(doc.pending_targets().cloned().collect::<Vec<_>>(), pending);
}

#[test]
fn duplication_shares_or_clones_the_team_graph_and_preserves_all_tag_modes() {
    for dependencies in [false, true] {
        let mut doc = crate::test_support::document();
        let id = create_reinforcement(&mut doc, &reinforcement_spec()).unwrap();
        let original_team = reinforcement_team(&doc, &id);
        let original_tag = tags(&doc, &id)[0].clone();
        put(&mut doc, "Tags", &original_tag, format!("2,repeat,{id}")).unwrap();
        put(&mut doc, "Tags", "OTHER", format!("1,other,{id}")).unwrap();
        doc.commit("seed");
        let before = doc.snapshot().bytes().unwrap();
        let copy = duplicate_with_dependencies(&mut doc, &id, dependencies).unwrap();
        let team = reinforcement_team(&doc, &copy);
        assert_eq!(team == original_team, !dependencies);
        for field in ["Script", "TaskForce"] {
            assert_eq!(
                doc.ini_text(&team, field) == doc.ini_text(&original_team, field),
                !dependencies
            );
        }
        for kind in [Kind::Team, Kind::Script, Kind::TaskForce] {
            assert_eq!(ids(&doc, kind).len(), if dependencies { 2 } else { 1 });
        }
        let copy_tags = tags(&doc, &copy);
        assert_eq!(copy_tags.len(), 2);
        let mut modes: Vec<_> = copy_tags
            .iter()
            .map(|tag| {
                assert_ne!(tag, &original_tag);
                assert_ne!(tag, "OTHER");
                let fields = csv(&doc.ini_text("Tags", tag));
                assert_eq!(fields[2], copy);
                fields[0].clone()
            })
            .collect();
        modes.sort();
        assert_eq!(modes, ["1", "2"]);
        assert!(csv(&doc.ini_text("Triggers", &copy))[2].ends_with(" (Copy)"));
        doc.commit("duplicate");
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
}

#[test]
fn variants_set_only_difficulty_flags_and_name_and_support_undo_redo() {
    for difficulty in 0..3 {
        let mut doc = crate::test_support::document();
        let id = create(&mut doc, Template::Empty).unwrap();
        put(
            &mut doc,
            "Triggers",
            &id,
            "Neutral,<none>,[Group]Source,1,1,1,1,9,opaque",
        )
        .unwrap();
        // Global variable operands are mission-authored data, including for Hard variants.
        let mut event = schema::row(true, 27).unwrap();
        event[2] = "7".into();
        put(&mut doc, "Events", &id, encode_list(&[event])).unwrap();
        doc.commit("source");
        let before = doc.snapshot().bytes().unwrap();
        let copy = duplicate_variant(&mut doc, &id, difficulty, false).unwrap();
        let header = csv(&doc.ini_text("Triggers", &copy));
        assert_eq!(header[3], "1");
        for index in 0..3 {
            assert_eq!(
                header[4 + index],
                if index == difficulty { "1" } else { "0" }
            );
        }
        assert!(header[2].ends_with([" (Easy)", " (Normal)", " (Hard)"][difficulty]));
        assert!(header[2].starts_with("[Group]Source"));
        assert_eq!(&header[7..], ["9", "opaque"]);
        assert_eq!(doc.ini_value("Events", &copy), doc.ini_value("Events", &id));
        assert_eq!(
            doc.ini_value("Actions", &copy),
            doc.ini_value("Actions", &id)
        );
        doc.commit("variant");
        let after = doc.snapshot().bytes().unwrap();
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        doc.redo();
        assert_eq!(doc.snapshot().bytes().unwrap(), after);
        assert!(duplicate_variant(&mut doc, &id, 3, true).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), after);
    }
}

#[test]
fn reinforcement_late_write_failure_rolls_back_created_dependencies_and_keeps_pending_edits() {
    let mut bytes = crate::test_support::fixture();
    bytes.extend_from_slice(b"\r\n[Actions]\r\nFIRST=0\r\n[Actions]\r\nSECOND=0\r\n");
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut doc = MapDocument::new(crate::document::Baseline::parse(bytes.into(), &map).unwrap());
    put(&mut doc, "Basic", "Name", "pending user edit").unwrap();
    let before = doc.snapshot().bytes().unwrap();
    let pending = doc.pending_targets().cloned().collect::<Vec<_>>();
    let error = create_reinforcement(&mut doc, &reinforcement_spec()).unwrap_err();
    assert!(error.to_string().contains("重复 section/key"));
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert_eq!(doc.pending_targets().cloned().collect::<Vec<_>>(), pending);
    for kind in [
        Kind::TaskForce,
        Kind::Script,
        Kind::Team,
        Kind::Trigger,
        Kind::Tag,
    ] {
        assert!(ids(&doc, kind).is_empty());
    }
}

fn copy_safety_seed() -> (MapDocument, String, String) {
    let mut doc = crate::test_support::document();
    let trigger = create_reinforcement(&mut doc, &reinforcement_spec()).unwrap();
    let team = reinforcement_team(&doc, &trigger);
    (doc, trigger, team)
}

fn ordinary_safety_copy(
    doc: &mut MapDocument,
    trigger: &str,
    dependencies: bool,
    difficulty: Option<usize>,
) -> Result<String> {
    match difficulty {
        Some(difficulty) => duplicate_variant(doc, trigger, difficulty, dependencies),
        None => duplicate_with_dependencies(doc, trigger, dependencies),
    }
}

fn assert_copy_failure_preserves_pending(
    doc: &mut MapDocument,
    trigger: &str,
    dependencies: bool,
    difficulty: Option<usize>,
    expected_error: &str,
) {
    doc.commit("copy safety source");
    let committed = doc.snapshot().bytes().unwrap();
    // Leave a redo entry as well as a pending user edit: neither belongs to the copy.
    put(doc, "Basic", "Name", "copy safety redo").unwrap();
    doc.commit("copy safety redo");
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), committed);
    put(doc, "Basic", "Name", "preexisting pending edit").unwrap();
    let before = doc.snapshot().bytes().unwrap();
    let pending = doc.pending_targets().cloned().collect::<Vec<_>>();
    let undo_name = doc.undo_name().map(str::to_owned);
    let redo_name = doc.redo_name().map(str::to_owned);

    let error = ordinary_safety_copy(doc, trigger, dependencies, difficulty).unwrap_err();
    let message = format!("{error:#}");
    assert!(message.contains(expected_error), "{message}");
    // Full-document equality also catches leaked allocations or changes to source dependencies.
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert_eq!(doc.pending_targets().cloned().collect::<Vec<_>>(), pending);
    assert_eq!(doc.undo_name(), undo_name.as_deref());
    assert_eq!(doc.redo_name(), redo_name.as_deref());
    doc.cancel();
    assert_eq!(doc.snapshot().bytes().unwrap(), committed);
    assert!(doc.redo());
    assert_eq!(doc.ini_text("Basic", "Name"), "copy safety redo");
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), committed);
}

#[test]
fn ordinary_copies_reject_noncanonical_parameter_types_and_preserve_pending() {
    for difficulty in [None, Some(0), Some(1), Some(2)] {
        for dependencies in [false, true] {
            for parameter_type in ["01", "+1"] {
                let (mut doc, trigger, team) = copy_safety_seed();
                put(
                    &mut doc,
                    "Actions",
                    &trigger,
                    format!("1,7,{parameter_type},{team},0,0,0,0,A"),
                )
                .unwrap();
                assert_copy_failure_preserves_pending(
                    &mut doc,
                    &trigger,
                    dependencies,
                    difficulty,
                    "参数类型须使用规范整数表示",
                );
            }
        }
    }
}

#[test]
fn ordinary_independent_copies_reject_rewriting_unknown_team_operands() {
    for difficulty in [None, Some(0), Some(1), Some(2)] {
        let (mut doc, trigger, team) = copy_safety_seed();
        put(
            &mut doc,
            "Actions",
            &trigger,
            format!("1,9999,1,{team},0,0,0,0,A"),
        )
        .unwrap();
        assert_copy_failure_preserves_pending(
            &mut doc,
            &trigger,
            true,
            difficulty,
            "未知指令或非引用字节",
        );
    }
}

#[test]
fn ordinary_copies_preserve_unmodified_unknown_opcode_bytes() {
    for difficulty in [None, Some(0), Some(1), Some(2)] {
        for dependencies in [false, true] {
            // Unknown scalar payload; unresolved reference; existing reference in shared mode.
            for case in 0..3 {
                if dependencies && case == 2 {
                    continue; // Independent mode would rewrite this operand and must reject it.
                }
                let (mut doc, trigger, team) = copy_safety_seed();
                let raw = match case {
                    0 => b"1,9999,0,7,0,\xD6\xD0,0,0,A".to_vec(),
                    1 => b"1,9999,1,MISSING_TEAM,0,\xD6\xD0,0,0,A".to_vec(),
                    _ => format!("1,9999,1,{team},0,0,0,0,A").into_bytes(),
                };
                doc.set_ini("Actions", &trigger, Some(raw.clone())).unwrap();
                doc.commit("opaque source");
                let before = doc.snapshot().bytes().unwrap();
                let original = fields(&doc, Kind::Trigger, &trigger);
                let copy =
                    ordinary_safety_copy(&mut doc, &trigger, dependencies, difficulty).unwrap();
                assert_eq!(doc.ini_value("Actions", &copy).unwrap(), raw);
                assert_eq!(fields(&doc, Kind::Trigger, &trigger), original);
                for kind in [Kind::Team, Kind::Script, Kind::TaskForce] {
                    assert_eq!(ids(&doc, kind).len(), 1);
                }
                doc.commit("opaque copy");
                assert!(doc.undo());
                assert_eq!(doc.snapshot().bytes().unwrap(), before);
            }
        }
    }
}

#[test]
fn ordinary_independent_copies_accept_spaced_parameter_types_and_undo_all_dependencies() {
    for difficulty in [None, Some(0), Some(1), Some(2)] {
        let (mut doc, trigger, team) = copy_safety_seed();
        let raw = format!("1,7, 1 ,{team},0,0,0,0,A").into_bytes();
        doc.set_ini("Actions", &trigger, Some(raw.clone())).unwrap();
        doc.commit("spaced source");
        let before = doc.snapshot().bytes().unwrap();
        let original = fields(&doc, Kind::Trigger, &trigger);
        let original_team = fields(&doc, Kind::Team, &team);
        let script = doc.ini_text(&team, "Script");
        let task = doc.ini_text(&team, "TaskForce");
        let original_script = fields(&doc, Kind::Script, &script);
        let original_task = fields(&doc, Kind::TaskForce, &task);

        let copy = ordinary_safety_copy(&mut doc, &trigger, true, difficulty).unwrap();
        let copied_team = reinforcement_team(&doc, &copy);
        assert_ne!(copied_team, team);
        assert_eq!(
            doc.ini_value("Actions", &copy).unwrap(),
            format!("1,7, 1 ,{copied_team},0,0,0,0,A").into_bytes()
        );
        for field in ["Script", "TaskForce"] {
            assert_ne!(
                doc.ini_text(&copied_team, field),
                doc.ini_text(&team, field)
            );
        }
        for kind in [Kind::Team, Kind::Script, Kind::TaskForce] {
            assert_eq!(ids(&doc, kind).len(), 2);
        }
        assert_eq!(fields(&doc, Kind::Trigger, &trigger), original);
        assert_eq!(fields(&doc, Kind::Team, &team), original_team);
        assert_eq!(fields(&doc, Kind::Script, &script), original_script);
        assert_eq!(fields(&doc, Kind::TaskForce, &task), original_task);
        assert_eq!(doc.ini_value("Actions", &trigger).unwrap(), raw);
        assert_eq!(doc.undo_name(), Some("spaced source"));
        assert!(doc.pending_targets().next().is_some());
        assert!(doc.commit("spaced copy"));
        let after = doc.snapshot().bytes().unwrap();
        assert!(doc.undo());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        assert!(doc.redo());
        assert_eq!(doc.snapshot().bytes().unwrap(), after);
    }
}
