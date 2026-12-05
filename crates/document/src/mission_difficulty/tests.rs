use super::*;
use crate::{mission, test_support};

fn put(doc: &mut MapDocument, section: &str, key: &str, value: &[u8]) {
    doc.set_ini(section, key, Some(value.to_vec())).unwrap();
}
fn seed() -> MapDocument {
    let mut doc = test_support::document();
    put(
        &mut doc,
        "Triggers",
        "SRC001",
        b"Neutral,<none>,Difficulty Hard \xD6\xD0,0,1,1,1,0",
    );
    put(&mut doc, "Events", "SRC001", b"3,27,0, 007 ,28,0,9,13,0,7");
    let actions = vec![
        mission::action(28, "7"),
        mission::action(29, "9"),
        mission::action(7, "TEAM001"),
        mission::action(56, "7"),
    ];
    put(
        &mut doc,
        "Actions",
        "SRC001",
        mission::encode_list(&actions).as_bytes(),
    );
    put(&mut doc, "Tags", "TAG001", b"0,Original,SRC001");
    put(&mut doc, "TeamTypes", "0", b"TEAM001");
    put(&mut doc, "TEAM001", "Name", b"Difficulty Easy");
    put(&mut doc, "TEAM001", "Script", b"SCRIPT001");
    put(&mut doc, "TEAM001", "TaskForce", b"FORCE001");
    put(&mut doc, "ScriptTypes", "0", b"SCRIPT001");
    put(&mut doc, "SCRIPT001", "Name", b"Script \xD6\xD0");
    put(&mut doc, "SCRIPT001", "04", b" 12 , 007 ");
    put(&mut doc, "SCRIPT001", "19", b"38,9");
    put(&mut doc, "SCRIPT001", "30", b"0,7");
    put(&mut doc, "SCRIPT001", "31", b"39,7");
    put(&mut doc, "SCRIPT001", "32", b"9999,7,\xD6\xD0");
    put(&mut doc, "TaskForces", "0", b"FORCE001");
    put(&mut doc, "FORCE001", "Name", b"Force");
    put(&mut doc, "FORCE001", "0", b"1,E1");
    doc.commit("seed");
    doc
}
fn request(dependencies: Dependencies) -> Request {
    Request {
        trigger: "SRC001".into(),
        difficulty: 0,
        dependencies,
        mappings: vec![
            GlobalMapping {
                source: 7,
                target: 9,
            },
            GlobalMapping {
                source: 9,
                target: 10,
            },
        ],
        global_catalog: BTreeSet::from([9, 10]),
    }
}
fn copied(preview: &Preview, kind: Kind, source: &str) -> String {
    preview
        .allocations()
        .iter()
        .find(|a| a.source.as_ref() == Some(&definition(kind, source)))
        .unwrap()
        .target
        .id
        .clone()
}
fn bytes(doc: &MapDocument) -> Vec<u8> {
    doc.snapshot().bytes().unwrap()
}

#[test]
fn independent_preview_lists_real_positions_and_apply_only_changes_new_graph() {
    let mut doc = seed();
    let before = bytes(&doc);
    let revision = doc.edit_revision();
    let preview = preview(&doc, &request(Dependencies::Independent)).unwrap();
    assert!(preview.can_apply());
    assert_eq!(doc.edit_revision(), revision);
    assert_eq!(bytes(&doc), before);
    assert_eq!(preview.changes().len(), 6);
    assert!(preview.unused_mappings().is_empty());
    let script = copied(&preview, Kind::Script, "SCRIPT001");
    let original_definitions = preview
        .allocations()
        .iter()
        .filter_map(|a| a.source.as_ref())
        .map(|s| (s.clone(), mission::fields(&doc, s.kind, &s.id)))
        .collect::<Vec<_>>();
    let script_edit = preview
        .changes()
        .iter()
        .find(|c| c.location.instruction == Instruction::Script { key: "04".into() })
        .unwrap();
    assert_eq!(script_edit.location.section, script);
    assert_eq!(script_edit.location.key, "04");
    assert_eq!(script_edit.location.parameter, 1);
    assert_eq!(script_edit.location.bytes, 6..9);
    assert_eq!(script_edit.before, b"007");
    assert_eq!(script_edit.after, b"9");
    assert_eq!(preview.opaque_instructions().len(), 1);
    assert_eq!(preview.opaque_instructions()[0].key, "32");
    let id = apply(&mut doc, &preview).unwrap();
    assert_eq!(id, preview.trigger());
    assert_eq!(doc.undo_name(), Some("seed")); // apply does NOT commit
    for (original, fields) in original_definitions {
        assert_eq!(mission::fields(&doc, original.kind, &original.id), fields);
    }
    assert_eq!(doc.ini_value(&script, "04").unwrap(), b" 12 , 9 ");
    assert_eq!(doc.ini_value(&script, "19").unwrap(), b"38,10"); // simultaneous, not 7 -> 9 -> 10
    assert_eq!(doc.ini_value(&script, "30").unwrap(), b"0,7");
    assert_eq!(doc.ini_value(&script, "31").unwrap(), b"39,7");
    assert_eq!(doc.ini_value(&script, "32").unwrap(), b"9999,7,\xD6\xD0");
    assert_eq!(doc.ini_value(&script, "Name").unwrap(), b"Script \xD6\xD0");
    assert_eq!(
        doc.ini_value("Events", &id).unwrap(),
        b"3,27,0, 9 ,28,0,10,13,0,7"
    );
    let rows = mission::decode_list(&doc.ini_text("Actions", &id), false).unwrap();
    assert_eq!(rows[0][2], "9");
    assert_eq!(rows[1][2], "10");
    assert_ne!(rows[2][2], "TEAM001");
    assert_eq!(rows[3][2], "7"); // local variable untouched
    let header = doc.ini_value("Triggers", &id).unwrap();
    assert!(header.windows(b"\xD6\xD0".len()).any(|w| w == b"\xD6\xD0"));
    assert_eq!(
        mission::csv(&String::from_utf8_lossy(&header))[4..7],
        ["1", "0", "0"]
    );
    assert_eq!(doc.ini_text("Tags", "TAG001"), "0,Original,SRC001");
    let after = bytes(&doc);
    doc.commit("difficulty");
    assert!(doc.undo());
    assert_eq!(bytes(&doc), before);
    assert!(doc.redo());
    assert_eq!(bytes(&doc), after);
}

#[test]
fn shared_script_mapping_is_a_visible_blocker_not_a_partial_migration() {
    let mut doc = seed();
    let before = bytes(&doc);
    let preview = preview(&doc, &request(Dependencies::Shared)).unwrap();
    assert!(!preview.can_apply());
    assert_eq!(preview.changes().len(), 4);
    assert_eq!(preview.blockers().len(), 2);
    assert!(preview.blockers().iter().all(
        |b| matches!(b, Blocker::SharedReference(c) if c.location.definition.id == "SCRIPT001")
    ));
    assert!(apply(&mut doc, &preview).is_err());
    assert_eq!(bytes(&doc), before);
}

#[test]
fn shared_dependencies_without_matching_globals_are_safe_and_not_edited() {
    let mut doc = seed();
    put(&mut doc, "SCRIPT001", "04", b"12,3");
    put(&mut doc, "SCRIPT001", "19", b"38,4");
    doc.commit("different script globals");
    let before = mission::fields(&doc, Kind::Team, "TEAM001");
    let scripts = mission::fields(&doc, Kind::Script, "SCRIPT001");
    let p = preview(&doc, &request(Dependencies::Shared)).unwrap();
    assert!(p.can_apply());
    let id = apply(&mut doc, &p).unwrap();
    assert!(doc.ini_text("Actions", &id).contains("TEAM001"));
    assert_eq!(mission::fields(&doc, Kind::Team, "TEAM001"), before);
    assert_eq!(mission::fields(&doc, Kind::Script, "SCRIPT001"), scripts);
    assert!(
        !p.allocations()
            .iter()
            .any(|a| a.target.kind == Kind::Script)
    );
}

#[test]
fn empty_explicit_mapping_never_infers_difficulty_globals_or_names() {
    let mut doc = seed();
    let mut r = request(Dependencies::Shared);
    r.mappings.clear();
    r.global_catalog.clear();
    let p = preview(&doc, &r).unwrap();
    assert!(p.can_apply());
    assert!(p.changes().is_empty());
    let id = apply(&mut doc, &p).unwrap();
    assert_eq!(
        doc.ini_value("Events", &id),
        doc.ini_value("Events", "SRC001")
    );
    assert_eq!(
        doc.ini_value("Actions", &id),
        doc.ini_value("Actions", "SRC001")
    );
}

#[test]
fn validates_range_catalog_duplicate_sources_and_difficulty_without_editing() {
    let doc = seed();
    let before = bytes(&doc);
    let r = request(Dependencies::Independent);
    let mut cases = vec![];
    let mut bad = r.clone();
    bad.mappings[0].source = 50;
    cases.push(bad);
    let mut bad = r.clone();
    bad.mappings[0].target = 50;
    cases.push(bad);
    let mut bad = r.clone();
    bad.global_catalog.remove(&9);
    cases.push(bad);
    let mut bad = r.clone();
    bad.global_catalog.insert(50);
    cases.push(bad);
    let mut bad = r.clone();
    bad.mappings.push(bad.mappings[0].clone());
    cases.push(bad);
    let mut bad = r.clone();
    bad.mappings[1].source = 7;
    cases.push(bad);
    let mut bad = r.clone();
    bad.difficulty = 3;
    cases.push(bad);
    let mut bad = r;
    bad.trigger = "MISSING".into();
    cases.push(bad);
    for bad in cases {
        assert!(preview(&doc, &bad).is_err());
        assert_eq!(bytes(&doc), before);
    }
}

#[test]
fn identity_and_unused_mappings_are_not_changes() {
    let mut doc = seed();
    let mut r = request(Dependencies::Shared);
    r.mappings = vec![
        GlobalMapping {
            source: 7,
            target: 7,
        },
        GlobalMapping {
            source: 49,
            target: 0,
        },
    ];
    r.global_catalog = BTreeSet::from([0, 7]);
    let p = preview(&doc, &r).unwrap();
    assert!(p.can_apply());
    assert!(p.changes().is_empty());
    assert_eq!(
        p.unused_mappings(),
        &[GlobalMapping {
            source: 49,
            target: 0
        }]
    );
    apply(&mut doc, &p).unwrap();
}

#[test]
fn known_invalid_global_operands_are_rejected_even_when_not_selected() {
    for raw in [b"1,27,0,50".as_slice(), b"1,27,0,-1", b"1,27,0,custom"] {
        let mut doc = seed();
        put(&mut doc, "Events", "SRC001", raw);
        let before = bytes(&doc);
        assert!(preview(&doc, &request(Dependencies::Independent)).is_err());
        assert_eq!(bytes(&doc), before);
    }
}

#[test]
fn malformed_list_and_known_script_operands_fail_without_touching_source() {
    for (section, key, raw) in [
        ("Actions", "SRC001", b"1,28,0,7".as_slice()),
        ("Events", "SRC001", b"1,27,0,7,tail"),
        ("SCRIPT001", "04", b"12,50"),
    ] {
        let mut doc = seed();
        put(&mut doc, section, key, raw);
        let before = bytes(&doc);
        assert!(preview(&doc, &request(Dependencies::Independent)).is_err());
        assert_eq!(bytes(&doc), before);
    }
}

#[test]
fn noncanonical_team_parameter_rejects_migration_before_copying() {
    for parameter_type in ["01", "001", "+1"] {
        for mode in [Dependencies::Shared, Dependencies::Independent] {
            let mut doc = seed();
            let mut team = mission::action(7, "TEAM001");
            team[1] = parameter_type.into();
            put(
                &mut doc,
                "Actions",
                "SRC001",
                mission::encode_list(&[mission::action(28, "7"), team]).as_bytes(),
            );
            doc.commit("noncanonical team reference");
            let committed = bytes(&doc);
            put(&mut doc, "Basic", "Name", b"preexisting pending");
            let before = bytes(&doc);
            let revision = doc.edit_revision();
            let request = request(mode);

            let error = preview(&doc, &request).unwrap_err();
            assert!(format!("{error:#}").contains("参数类型须使用规范整数表示"));
            // Test the mutating builder too: rejection must precede allocation,
            // not rely on preview's fork or apply's outer rollback to be safe.
            let error = build(&mut doc, &request).unwrap_err();
            assert!(format!("{error:#}").contains("Actions/SRC001"));
            assert_eq!(doc.edit_revision(), revision);
            assert_eq!(bytes(&doc), before);
            assert_eq!(doc.ini_value("SCRIPT001", "04").unwrap(), b" 12 , 007 ");
            doc.cancel();
            assert_eq!(bytes(&doc), committed);
        }
    }
}

#[test]
fn noncanonical_event_parameter_in_linked_trigger_rejects_before_copying() {
    for (parameter_type, operand) in [("00", "7"), ("-0", "7"), ("02", "7,0")] {
        let mut doc = seed();
        put(
            &mut doc,
            "Triggers",
            "SRC001",
            b"Neutral,CHILD001,Root,0,1,1,1,0",
        );
        put(
            &mut doc,
            "Triggers",
            "CHILD001",
            b"Neutral,<none>,Child,0,1,1,1,0",
        );
        put(
            &mut doc,
            "Events",
            "CHILD001",
            format!("1,27,{parameter_type},{operand}").as_bytes(),
        );
        put(&mut doc, "Actions", "CHILD001", b"0");
        let before = bytes(&doc);
        let revision = doc.edit_revision();
        let error = build(&mut doc, &request(Dependencies::Independent)).unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("Events/CHILD001"), "{message}");
        assert!(message.contains("参数类型须使用规范整数表示"), "{message}");
        assert_eq!(doc.edit_revision(), revision);
        assert_eq!(bytes(&doc), before);
    }
}

#[test]
fn canonical_team_parameter_with_whitespace_copies_and_migrates_script() {
    for parameter_type in ["1", " 1 "] {
        let mut doc = seed();
        let mut team = mission::action(7, "TEAM001");
        team[1] = parameter_type.into();
        put(
            &mut doc,
            "Actions",
            "SRC001",
            mission::encode_list(&[mission::action(28, "7"), team]).as_bytes(),
        );
        let original = mission::fields(&doc, Kind::Trigger, "SRC001");
        let p = preview(&doc, &request(Dependencies::Independent)).unwrap();
        assert!(p.can_apply());
        let team = copied(&p, Kind::Team, "TEAM001");
        let script = copied(&p, Kind::Script, "SCRIPT001");
        let id = apply(&mut doc, &p).unwrap();
        let actions = mission::decode_list(&doc.ini_text("Actions", &id), false).unwrap();
        assert_eq!(actions[0][2], "9");
        assert_eq!(actions[1][2], team);
        assert_eq!(doc.ini_text(&team, "Script"), script);
        assert_eq!(doc.ini_value(&script, "04").unwrap(), b" 12 , 9 ");
        assert_eq!(doc.ini_value("SCRIPT001", "04").unwrap(), b" 12 , 007 ");
        assert_eq!(doc.ini_text("TEAM001", "Script"), "SCRIPT001");
        assert_eq!(mission::fields(&doc, Kind::Trigger, "SRC001"), original);
    }
}

#[test]
fn unknown_and_nonstandard_rows_are_reported_and_retained_byte_for_byte() {
    let mut doc = seed();
    let raw = b"3,9999,0,7,0,\xD6\xD0,0,0,A,28,4,7,0,0,0,0,A,28,0,7,0,0,0,0,A";
    put(&mut doc, "Actions", "SRC001", raw);
    let p = preview(&doc, &request(Dependencies::Independent)).unwrap();
    assert!(p.can_apply());
    assert_eq!(p.opaque_instructions().len(), 2); // no script reachable without team action
    let id = apply(&mut doc, &p).unwrap();
    let expected = b"3,9999,0,7,0,\xD6\xD0,0,0,A,28,4,7,0,0,0,0,A,28,0,9,0,0,0,0,A";
    assert_eq!(doc.ini_value("Actions", &id).unwrap(), expected);
}

#[test]
fn graph_must_not_rewrite_unknown_parameter_type_edges() {
    let mut doc = seed();
    put(&mut doc, "Actions", "SRC001", b"1,9999,1,TEAM001,0,0,0,0,A");
    let before = bytes(&doc);
    let error = preview(&doc, &request(Dependencies::Independent))
        .unwrap_err()
        .to_string();
    assert!(error.contains("未知指令或非引用字节"), "{error}");
    assert_eq!(bytes(&doc), before);
}

#[test]
fn unresolved_installation_dependency_blocks_nonidentity_mapping() {
    for mode in [Dependencies::Shared, Dependencies::Independent] {
        let mut doc = seed();
        put(&mut doc, "TEAM001", "Script", b"INSTALLSCRIPT");
        let p = preview(&doc, &request(mode)).unwrap();
        assert!(
            p.blockers()
                .iter()
                .any(|b| matches!(b, Blocker::UnresolvedDependency(d) if d.id == "INSTALLSCRIPT"))
        );
        let before = bytes(&doc);
        assert!(apply(&mut doc, &p).is_err());
        assert_eq!(bytes(&doc), before);
    }
}

#[test]
fn linked_cycle_is_copied_once_and_linked_globals_are_migrated() {
    let mut doc = seed();
    put(
        &mut doc,
        "Triggers",
        "SRC001",
        b"Neutral,CHILD001,Root,0,1,1,1,0",
    );
    put(
        &mut doc,
        "Triggers",
        "CHILD001",
        b"Neutral,SRC001,Child,0,1,1,1,0",
    );
    put(&mut doc, "Events", "CHILD001", b"1,27,0,7");
    put(&mut doc, "Actions", "CHILD001", b"0");
    let shared = preview(&doc, &request(Dependencies::Shared)).unwrap();
    assert!(shared.blockers().iter().any(
        |b| matches!(b, Blocker::SharedReference(c) if c.location.definition.id == "CHILD001")
    ));
    let p = preview(&doc, &request(Dependencies::Independent)).unwrap();
    assert_eq!(
        p.allocations()
            .iter()
            .filter(|a| a.target.kind == Kind::Trigger)
            .count(),
        2
    );
    let child = copied(&p, Kind::Trigger, "CHILD001");
    apply(&mut doc, &p).unwrap();
    assert_eq!(doc.ini_text("Events", &child), "1,27,0,9");
    assert_eq!(doc.ini_text("Events", "CHILD001"), "1,27,0,7");
    assert_eq!(
        mission::csv(&doc.ini_text("Triggers", &child))[1],
        p.trigger()
    );
}

#[test]
fn stale_cross_document_undo_and_pending_edits_invalidate_confirmation() {
    let mut doc = seed();
    let p = preview(&doc, &request(Dependencies::Independent)).unwrap();
    let mut other = seed();
    assert!(apply(&mut other, &p).is_err());
    put(&mut doc, "Basic", "Name", b"pending");
    let before = bytes(&doc);
    assert!(apply(&mut doc, &p).is_err());
    assert_eq!(bytes(&doc), before);
    doc.commit("name");
    doc.undo();
    assert!(apply(&mut doc, &p).is_err());
}

#[test]
fn failure_after_copy_rolls_back_and_preserves_existing_pending_transaction() {
    let mut doc = seed();
    put(&mut doc, "Basic", "Name", b"preexisting pending");
    let before = bytes(&doc);
    let mut p = preview(&doc, &request(Dependencies::Independent)).unwrap();
    // Fault injection forces failure AFTER allocation and header edits.
    p.plan.changes[0].after = b"42".to_vec();
    assert!(apply(&mut doc, &p).is_err());
    assert_eq!(bytes(&doc), before);
    assert_eq!(ids(&doc, Kind::Trigger), ["SRC001"]);
    assert!(doc.commit("only earlier pending edit"));
    assert!(doc.undo());
    assert_ne!(bytes(&doc), before);
    assert_eq!(doc.ini_text("Basic", "Name"), "");
}

#[test]
fn synthesized_tag_difficulty_flags_and_original_binding_survive() {
    for difficulty in 0..3 {
        let mut doc = seed();
        doc.set_ini("Tags", "TAG001", None).unwrap();
        let mut r = request(Dependencies::Independent);
        r.difficulty = difficulty;
        let p = preview(&doc, &r).unwrap();
        assert_eq!(
            p.allocations()
                .iter()
                .filter(|a| a.source.is_none())
                .count(),
            1
        );
        let id = apply(&mut doc, &p).unwrap();
        let header = mission::csv(&doc.ini_text("Triggers", &id));
        for i in 0..3 {
            assert_eq!(header[4 + i], if i == difficulty { "1" } else { "0" });
        }
        assert_eq!(authoring::tags(&doc, &id).len(), 1);
        assert_eq!(
            doc.ini_text("Triggers", "SRC001")
                .split(',')
                .skip(4)
                .take(3)
                .collect::<Vec<_>>(),
            ["1", "1", "1"]
        );
    }
}

#[test]
fn bytes_outside_global_operands_are_exact_even_with_multiple_length_changes() {
    let mut doc = seed();
    put(
        &mut doc,
        "Events",
        "SRC001",
        b" 3 ,27,0, 007 ,28,0, 9 ,13,0, 007 ",
    );
    let p = preview(&doc, &request(Dependencies::Independent)).unwrap();
    let id = apply(&mut doc, &p).unwrap();
    assert_eq!(
        doc.ini_value("Events", &id).unwrap(),
        b" 3 ,27,0, 9 ,28,0, 10 ,13,0, 007 "
    );
    assert_eq!(
        doc.ini_value("Events", "SRC001").unwrap(),
        b" 3 ,27,0, 007 ,28,0, 9 ,13,0, 007 "
    );
}

#[test]
fn empty_mapping_matches_existing_duplicate_variant_for_both_dependency_modes() {
    for dependencies in [Dependencies::Shared, Dependencies::Independent] {
        for difficulty in 0..3 {
            let mut actual = seed();
            let mut expected = actual.fork();
            let mut request = request(dependencies);
            request.difficulty = difficulty;
            request.mappings.clear();
            request.global_catalog.clear();
            let p = preview(&actual, &request).unwrap();
            let id = apply(&mut actual, &p).unwrap();
            let expected_id = authoring::duplicate_variant(
                &mut expected,
                "SRC001",
                difficulty,
                dependencies == Dependencies::Independent,
            )
            .unwrap();
            assert_eq!(id, expected_id);
            assert_eq!(bytes(&actual), bytes(&expected));
        }
    }
}
