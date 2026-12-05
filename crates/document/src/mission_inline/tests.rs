use super::*;
use crate::document::Baseline;
use std::sync::Arc;
use vera20k_core::map::map_file;

fn spec(kind: Kind) -> NewDefinition {
    NewDefinition {
        kind,
        name: "新关联定义".into(),
        owner: "Neutral".into(),
        script: None,
        task_force: None,
        trigger: None,
        member_type: "E1".into(),
        member_count: 3,
        waypoint: 0,
    }
}

fn source(doc: &mut MapDocument, opcode: i32, event: bool) -> Slot {
    let id = authoring::create(doc, authoring::Template::Empty).unwrap();
    let field = if event { "Events" } else { "Actions" };
    let row = schema::row(event, opcode).unwrap();
    put(doc, field, &id, super::super::encode_list(&[row])).unwrap();
    Slot {
        source_kind: Kind::Trigger,
        source_id: id,
        field: field.into(),
        row: Some(0),
        index: 2,
    }
}

fn direct(team: &str, field: &str) -> Slot {
    Slot {
        source_kind: Kind::Team,
        source_id: team.into(),
        field: field.into(),
        row: None,
        index: 0,
    }
}

fn assert_unchanged(doc: &mut MapDocument, slot: &Slot, spec: &NewDefinition) {
    let before = doc.snapshot().bytes().unwrap();
    let pending: Vec<_> = doc.pending_targets().cloned().collect();
    assert!(create_and_bind(doc, slot, spec).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert_eq!(doc.pending_targets().cloned().collect::<Vec<_>>(), pending);
}

#[test]
fn team_creates_named_dependencies_and_binds_as_one_undo_step() {
    let mut doc = crate::test_support::document();
    doc.waypoint(26, [2, 2]).unwrap();
    let slot = source(&mut doc, 7, false);
    doc.commit("source");
    let before = doc.snapshot().bytes().unwrap();
    let mut spec = spec(Kind::Team);
    spec.waypoint = 26;
    let team = create_and_bind(&mut doc, &slot, &spec).unwrap();
    let script = doc.ini_text(&team, "Script");
    let task = doc.ini_text(&team, "TaskForce");
    assert_eq!(doc.ini_text(&team, "House"), "Neutral");
    assert_eq!(doc.ini_text(&team, "Waypoint"), "AA");
    assert_eq!(doc.ini_text(&script, "0"), "3,26");
    assert_eq!(doc.ini_text(&task, "0"), "3,E1");
    assert_eq!(ids(&doc, Kind::Script), std::slice::from_ref(&script));
    assert_eq!(ids(&doc, Kind::TaskForce), std::slice::from_ref(&task));
    for id in [&team, &script, &task] {
        assert_eq!(doc.ini_text(id, "Name"), spec.name);
    }
    let rows = super::super::decode_list(&doc.ini_text("Actions", &slot.source_id), false).unwrap();
    assert_eq!(rows[0][2], team);
    // The model did not commit; UI owns the single history entry.
    assert_eq!(doc.undo_name(), Some("source"));
    assert!(doc.commit("inline definition"));
    let after = doc.snapshot().bytes().unwrap();
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert!(doc.redo());
    assert_eq!(doc.snapshot().bytes().unwrap(), after);
}

#[test]
fn reuses_explicit_dependencies_without_editing_them_or_using_first_entries() {
    let mut doc = crate::test_support::document();
    for (kind, id) in [
        (Kind::Script, "FIRSTSCRIPT"),
        (Kind::Script, "SELECTEDSCRIPT"),
        (Kind::TaskForce, "FIRSTTASK"),
        (Kind::TaskForce, "SELECTEDTASK"),
    ] {
        super::super::create(&mut doc, kind, id, "Neutral", None).unwrap();
        put(&mut doc, id, "Unknown", "keep").unwrap();
    }
    let originals: Vec<_> = ["FIRSTSCRIPT", "SELECTEDSCRIPT", "FIRSTTASK", "SELECTEDTASK"]
        .into_iter()
        .map(|id| (id, doc.ini_fields(id)))
        .collect();
    let slot = source(&mut doc, 7, false);
    let mut spec = spec(Kind::Team);
    spec.script = Some("selectedscript".into());
    spec.task_force = Some("selectedtask".into());
    // Unused task-force defaults are not a reason to reject dependency reuse.
    spec.member_type.clear();
    spec.member_count = 0;
    let team = create_and_bind(&mut doc, &slot, &spec).unwrap();
    assert_eq!(doc.ini_text(&team, "Script"), "SELECTEDSCRIPT");
    assert_eq!(doc.ini_text(&team, "TaskForce"), "SELECTEDTASK");
    assert_eq!(ids(&doc, Kind::Script).len(), 2);
    assert_eq!(ids(&doc, Kind::TaskForce).len(), 2);
    for (id, fields) in originals {
        assert_eq!(doc.ini_fields(id), fields);
    }
}

#[test]
fn creates_only_the_missing_team_dependency() {
    for reuse_script in [false, true] {
        let mut doc = crate::test_support::document();
        let kind = if reuse_script {
            Kind::Script
        } else {
            Kind::TaskForce
        };
        super::super::create(&mut doc, kind, "EXISTING", "Neutral", None).unwrap();
        let before = doc.ini_fields("EXISTING");
        let slot = source(&mut doc, 7, false);
        let mut spec = spec(Kind::Team);
        if reuse_script {
            spec.script = Some("EXISTING".into());
        } else {
            spec.task_force = Some("EXISTING".into());
        }
        create_and_bind(&mut doc, &slot, &spec).unwrap();
        assert_eq!(doc.ini_fields("EXISTING"), before);
        assert_eq!(ids(&doc, Kind::Script).len(), 1);
        assert_eq!(ids(&doc, Kind::TaskForce).len(), 1);
    }
}

#[test]
fn variable_uses_hole_and_full_registry_never_overwrites_zero() {
    let mut doc = crate::test_support::document();
    let slot = source(&mut doc, 56, false);
    for n in 0..100 {
        if n != 47 {
            put(
                &mut doc,
                "VariableNames",
                &n.to_string(),
                format!("Keep{n},1"),
            )
            .unwrap();
        }
    }
    let id = create_and_bind(&mut doc, &slot, &spec(Kind::Variable)).unwrap();
    assert_eq!(id, "47");
    assert_eq!(doc.ini_text("VariableNames", &id), "新关联定义,0");
    assert_eq!(doc.ini_text("VariableNames", "0"), "Keep0,1");
    assert_unchanged(&mut doc, &slot, &spec(Kind::Variable));
}

#[test]
fn numeric_alias_and_empty_variable_entries_are_occupied() {
    let mut doc = crate::test_support::document();
    let slot = source(&mut doc, 36, true);
    doc.set_ini("VariableNames", "00", Some(Vec::new()))
        .unwrap();
    assert_eq!(
        create_and_bind(&mut doc, &slot, &spec(Kind::Variable)).unwrap(),
        "1"
    );
}

#[test]
fn trigger_is_empty_named_and_never_contains_default_victory() {
    let mut doc = crate::test_support::document();
    let slot = source(&mut doc, 22, false);
    let mut spec = spec(Kind::Trigger);
    spec.owner = "Special".into();
    let trigger = create_and_bind(&mut doc, &slot, &spec).unwrap();
    assert_eq!(doc.ini_text("Events", &trigger), "0");
    assert_eq!(doc.ini_text("Actions", &trigger), "0");
    assert_eq!(
        doc.ini_text("Triggers", &trigger),
        "Special,<none>,新关联定义,0,1,1,1,0"
    );
    let tags = authoring::tags(&doc, &trigger);
    assert_eq!(tags.len(), 1);
    assert_eq!(
        doc.ini_text("Tags", &tags[0]),
        format!("0,新关联定义,{trigger}")
    );
}

#[test]
fn tag_defaults_to_source_trigger_not_first_and_honors_explicit_target() {
    let mut doc = crate::test_support::document();
    let first = authoring::create(&mut doc, authoring::Template::Empty).unwrap();
    let slot = source(&mut doc, 70, false);
    let mut spec = spec(Kind::Tag);
    let tag = create_and_bind(&mut doc, &slot, &spec).unwrap();
    assert_eq!(
        doc.ini_text("Tags", &tag),
        format!("0,新关联定义,{}", slot.source_id)
    );
    spec.trigger = Some(first.clone());
    let tag = create_and_bind(&mut doc, &slot, &spec).unwrap();
    assert_eq!(doc.ini_text("Tags", &tag), format!("0,新关联定义,{first}"));
    spec.trigger = Some("MISSING".into());
    assert_unchanged(&mut doc, &slot, &spec);
}

#[test]
fn direct_team_fields_continue_creating_and_tag_requires_explicit_trigger() {
    let mut doc = crate::test_support::document();
    let origin = source(&mut doc, 7, false);
    let team = create_and_bind(&mut doc, &origin, &spec(Kind::Team)).unwrap();
    put(&mut doc, &team, "Unknown", "preserved").unwrap();
    let old_script = doc.ini_text(&team, "Script");
    let original = doc.ini_fields(&old_script);
    let script = create_and_bind(&mut doc, &direct(&team, "Script"), &spec(Kind::Script)).unwrap();
    assert_ne!(script, old_script);
    assert_eq!(doc.ini_text(&team, "Script"), script);
    assert_eq!(doc.ini_fields(&old_script), original);
    let task = create_and_bind(
        &mut doc,
        &direct(&team, "TaskForce"),
        &spec(Kind::TaskForce),
    )
    .unwrap();
    assert_eq!(doc.ini_text(&team, "TaskForce"), task);
    let mut tag_spec = spec(Kind::Tag);
    assert_unchanged(&mut doc, &direct(&team, "Tag"), &tag_spec);
    tag_spec.trigger = Some(origin.source_id.clone());
    let tag = create_and_bind(&mut doc, &direct(&team, "Tag"), &tag_spec).unwrap();
    assert_eq!(doc.ini_text(&team, "Tag"), tag);
    assert_eq!(doc.ini_text(&team, "Unknown"), "preserved");
    // Continue through Tag.Trigger, retaining its repeat count, name and tail.
    let raw = format!("2,Tag name, {},tail", origin.source_id);
    put(&mut doc, "Tags", &tag, &raw).unwrap();
    let slot = Slot {
        source_kind: Kind::Tag,
        source_id: tag.clone(),
        field: "Trigger".into(),
        row: None,
        index: 2,
    };
    let trigger = create_and_bind(&mut doc, &slot, &spec(Kind::Trigger)).unwrap();
    assert_eq!(
        doc.ini_text("Tags", &tag),
        format!("2,Tag name, {trigger},tail")
    );
}

#[test]
fn event_rows_respect_variable_lengths_and_only_replace_selected_reference() {
    let mut doc = crate::test_support::document();
    let mut slot = source(&mut doc, 23, true);
    put(
        &mut doc,
        "Events",
        &slot.source_id,
        "3,60,2,0,TYPE,23,1, OLD ,36,0,1,unknown-tail",
    )
    .unwrap();
    slot.row = Some(1);
    let team = create_and_bind(&mut doc, &slot, &spec(Kind::Team)).unwrap();
    assert_eq!(
        doc.ini_text("Events", &slot.source_id),
        format!("3,60,2,0,TYPE,23,1, {team} ,36,0,1,unknown-tail")
    );
    slot.row = Some(2);
    let id = create_and_bind(&mut doc, &slot, &spec(Kind::Variable)).unwrap();
    assert_eq!(
        doc.ini_text("Events", &slot.source_id),
        format!("3,60,2,0,TYPE,23,1, {team} ,36,0,{id},unknown-tail")
    );
}

#[test]
fn non_utf8_bytes_comments_spacing_unknown_rows_and_fields_survive_export() {
    let mut doc = crate::test_support::document();
    let slot = source(&mut doc, 7, false);
    doc.commit("source");
    let mut bytes = doc.snapshot().bytes().unwrap();
    let needle = format!("{}=1,7,1,<none>,0,0,0,0,A", slot.source_id).into_bytes();
    let offset = bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap();
    let mut line = format!("{} = 2,9999,0,OLD,\t", slot.source_id).into_bytes();
    line.extend_from_slice(b"\x81\xfe,0,0,0,Z,7,1, OLD ,\xd6\xd0,0,0,0,A,tail\xff  ; comment\x80");
    bytes.splice(offset..offset + needle.len(), line);
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut doc = MapDocument::new(Baseline::parse(Arc::from(bytes), &map).unwrap());
    let before_raw = doc.ini_value("Actions", &slot.source_id).unwrap();
    let mut selected = slot.clone();
    selected.row = Some(1);
    let team = create_and_bind(&mut doc, &selected, &spec(Kind::Team)).unwrap();
    let selected_at = before_raw.windows(7).position(|w| w == b", OLD ,").unwrap() + 2;
    let mut expected = before_raw;
    expected.splice(selected_at..selected_at + 3, team.bytes());
    assert_eq!(doc.ini_value("Actions", &slot.source_id).unwrap(), expected);
    let output = doc.snapshot().bytes().unwrap();
    let mut expected_line = format!("{} = ", slot.source_id).into_bytes();
    expected_line.extend_from_slice(&expected);
    expected_line.extend_from_slice(b"  ; comment\x80\r\n");
    assert!(
        output
            .windows(expected_line.len())
            .any(|w| w == expected_line)
    );
    assert!(
        output
            .windows(b"; old encoding \xd6\xd0\xce\xc4".len())
            .any(|w| w == b"; old encoding \xd6\xd0\xce\xc4")
    );
    assert!(
        output
            .windows(b"A=first\r\nA=second".len())
            .any(|w| w == b"A=first\r\nA=second")
    );
}

#[test]
fn rejects_unknown_mismatched_and_stale_slots_without_any_edits() {
    let mut doc = crate::test_support::document();
    let slot = source(&mut doc, 7, false);
    for (field, row, index) in [
        ("Actions", None, 2),
        ("Actions", Some(9), 2),
        ("Actions", Some(0), 0),
        ("Actions", Some(0), 7),
        ("Unknown", Some(0), 2),
    ] {
        let bad = Slot {
            field: field.into(),
            row,
            index,
            ..slot.clone()
        };
        assert_unchanged(&mut doc, &bad, &spec(Kind::Team));
    }
    assert_unchanged(&mut doc, &slot, &spec(Kind::Variable));
    for raw in [
        "1,9999,1,0,0,0,0,0,A",
        "1,7,0,0,0,0,0,0,A",
        "1,7,1",
        "41,7,1,0,0,0,0,0,A",
        "bogus",
    ] {
        put(&mut doc, "Actions", &slot.source_id, raw).unwrap();
        assert_unchanged(&mut doc, &slot, &spec(Kind::Team));
    }
    let stale = Slot {
        source_id: "MISSING".into(),
        ..slot.clone()
    };
    assert_unchanged(&mut doc, &stale, &spec(Kind::Team));
    doc.set_ini("Triggers", &slot.source_id, None).unwrap();
    assert_unchanged(&mut doc, &slot, &spec(Kind::Team));
}

#[test]
fn stale_dependencies_invalid_owner_name_waypoint_or_members_never_leak_definitions() {
    let mut doc = crate::test_support::document();
    let slot = source(&mut doc, 7, false);
    let baseline = spec(Kind::Team);
    for name in ["", "  ", "a,b", "a;b", "a\nb", "a\rb", "a\0b"] {
        let bad = NewDefinition {
            name: name.into(),
            ..baseline.clone()
        };
        assert_unchanged(&mut doc, &slot, &bad);
    }
    for owner in ["MISSING", "Neutral,Special"] {
        assert_unchanged(
            &mut doc,
            &slot,
            &NewDefinition {
                owner: owner.into(),
                ..baseline.clone()
            },
        );
    }
    for waypoint in [1, schema::MAX_WAYPOINT_INDEX + 1, u32::MAX] {
        assert_unchanged(
            &mut doc,
            &slot,
            &NewDefinition {
                waypoint,
                ..baseline.clone()
            },
        );
    }
    for member_type in [
        "",
        "E1,E2",
        "中",
        "E1;bad",
        "E1\n",
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
    ] {
        assert_unchanged(
            &mut doc,
            &slot,
            &NewDefinition {
                member_type: member_type.into(),
                ..baseline.clone()
            },
        );
    }
    assert_unchanged(
        &mut doc,
        &slot,
        &NewDefinition {
            member_count: 0,
            ..baseline.clone()
        },
    );
    assert_unchanged(
        &mut doc,
        &slot,
        &NewDefinition {
            script: Some("MISSING".into()),
            ..baseline.clone()
        },
    );
    assert_unchanged(
        &mut doc,
        &slot,
        &NewDefinition {
            task_force: Some("MISSING".into()),
            ..baseline.clone()
        },
    );
    // A registry entry alone is not a usable dependency definition.
    put(&mut doc, "ScriptTypes", "0", "GONE").unwrap();
    assert_unchanged(
        &mut doc,
        &slot,
        &NewDefinition {
            script: Some("GONE".into()),
            ..baseline
        },
    );
}

#[test]
fn local_house_and_catalog_independent_ascii_member_are_allowed() {
    let mut doc = crate::test_support::document();
    super::super::create(&mut doc, Kind::House, "LOCALHOUSE", "Neutral", None).unwrap();
    let slot = source(&mut doc, 7, false);
    let mut spec = spec(Kind::Team);
    spec.owner = "LOCALHOUSE".into();
    spec.member_type = "MOD_UNIT-1".into();
    let team = create_and_bind(&mut doc, &slot, &spec).unwrap();
    assert_eq!(doc.ini_text(&team, "House"), "LOCALHOUSE");
    assert_eq!(
        doc.ini_text(&doc.ini_text(&team, "TaskForce"), "0"),
        "3,MOD_UNIT-1"
    );
}

#[test]
fn late_binding_failure_rolls_back_all_created_dependencies_and_keeps_pending_edits() {
    let mut doc = crate::test_support::document();
    let slot = source(&mut doc, 7, false);
    let mut bytes = doc.snapshot().bytes().unwrap();
    // Duplicate physical source sections are readable but intentionally not writable.
    bytes.extend_from_slice(
        format!("\r\n[Actions]\r\n{}=1,7,1,0,0,0,0,0,A\r\n", slot.source_id).as_bytes(),
    );
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut doc = MapDocument::new(Baseline::parse(Arc::from(bytes), &map).unwrap());
    put(&mut doc, "Basic", "Name", "pending edit").unwrap();
    assert_unchanged(&mut doc, &slot, &spec(Kind::Team));
    assert!(ids(&doc, Kind::Team).is_empty());
    assert!(ids(&doc, Kind::Script).is_empty());
    assert!(ids(&doc, Kind::TaskForce).is_empty());
    assert_eq!(doc.ini_text("Basic", "Name"), "pending edit");
}
