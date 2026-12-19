use super::*;
use crate::document::{Baseline, Cell};

fn put(doc: &mut MapDocument, section: &str, key: &str, value: &str) {
    doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
        .unwrap();
}
fn trigger(doc: &mut MapDocument, id: &str, owner: &str) {
    put(
        doc,
        "Triggers",
        id,
        &format!("{owner},<none>,Same name,0,1,1,1,0"),
    );
    put(doc, "Events", id, "0");
    put(doc, "Actions", id, "0");
}
fn actions(doc: &mut MapDocument, id: &str, specs: &[(i32, &str)]) {
    let rows = specs
        .iter()
        .map(|(op, value)| super::super::action(*op, value))
        .collect::<Vec<_>>();
    put(doc, "Actions", id, &super::super::encode_list(&rows));
}
fn section(doc: &mut MapDocument, kind: Kind, id: &str, fields: &[(&str, &str)]) {
    super::super::register(doc, kind, id).unwrap();
    for (key, value) in fields {
        put(doc, id, key, value);
    }
}
fn graph() -> MapDocument {
    let mut doc = crate::test_support::document();
    trigger(&mut doc, "ROOT", "OwnerOld");
    trigger(&mut doc, "OTHER", "OwnerOld");
    put(
        &mut doc,
        "Triggers",
        "ROOT",
        "OwnerOld,OTHER,Same name,0,1,1,1,0",
    );
    put(
        &mut doc,
        "Triggers",
        "OTHER",
        "OwnerOld,ROOT,Same name,0,1,1,1,0",
    );
    actions(&mut doc, "ROOT", &[(7, "TEAM1"), (56, "0"), (70, "TAG1")]);
    actions(&mut doc, "OTHER", &[(22, "ROOT"), (56, "1")]);
    put(&mut doc, "Events", "ROOT", "2,36,0,0,37,0,1");
    put(&mut doc, "Tags", "TAG1", "2,Same name,ROOT");
    put(&mut doc, "Tags", "TAG2", "0,Same name,OTHER");
    put(&mut doc, "VariableNames", "0", "Same name,0");
    put(&mut doc, "VariableNames", "1", "Same name,1");
    section(
        &mut doc,
        Kind::Team,
        "TEAM1",
        &[
            ("Name", "Same name"),
            ("House", "OwnerOld"),
            ("Script", "SCRIPT1"),
            ("TaskForce", "FORCE1"),
            ("Tag", "TAG1"),
            ("Waypoint", "A"),
        ],
    );
    section(
        &mut doc,
        Kind::Script,
        "SCRIPT1",
        &[
            ("Name", "Same name"),
            ("0", "39,0"),
            ("1", "40,1"),
            ("2", "3,0"),
        ],
    );
    section(
        &mut doc,
        Kind::TaskForce,
        "FORCE1",
        &[("Name", "Same name"), ("Group", "-1"), ("0", "2,E1")],
    );
    put(&mut doc, "CellTags", "2002", "TAG1");
    // Existing object binding belongs to the source, never to the package.
    let (rid, record) = doc
        .records()
        .into_iter()
        .find(|(_, r)| r.section == "Infantry")
        .unwrap();
    let r = record.patched(&[(8, "TAG1".into())]).unwrap();
    doc.set(
        crate::document::Target::Record(rid),
        Some(crate::document::Value::Record(r)),
    )
    .unwrap();
    doc.commit("source");
    doc
}
fn choose(package: &Package, dest: &MapDocument) -> Options {
    let p = package.preview(dest, &Options::default()).unwrap();
    let mut options = Options::default();
    for r in p.requirements {
        let value = match &r.kind {
            ExternalKind::Mission(PortableKind::House) => "Neutral".to_owned(),
            ExternalKind::Waypoint { letters: true } => "A".into(),
            ExternalKind::Waypoint { letters: false } => "0".into(),
            _ => r.id.clone(),
        };
        options.remaps.insert(r, value);
    }
    options
}
fn target<'a>(p: &'a Preview, kind: PortableKind, source: &str) -> &'a str {
    &p.allocations
        .iter()
        .find(|a| a.kind == kind && a.source == source)
        .unwrap()
        .target
}
fn bytes_doc(bytes: Vec<u8>) -> MapDocument {
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap())
}
#[test]
fn empty_map_roundtrip_name_and_single_snapshot_undo() {
    let mut source = crate::test_support::document();
    trigger(&mut source, "ROOT", "Neutral");
    actions(&mut source, "ROOT", &[(67, "0")]);
    let package = Package::export(&source, "root").unwrap();
    assert_eq!(package.name(), "Same name");
    assert_eq!(package.version(), VERSION);
    let package = Package::from_bytes(&package.to_bytes().unwrap()).unwrap();
    let mut dest = crate::test_support::document();
    let before = dest.snapshot().bytes().unwrap();
    let p = package.preview(&dest, &Options::default()).unwrap();
    assert_eq!(p.unresolved.len(), 1); // even built-in Neutral needs consent
    assert_eq!(p.issues.len(), 1);
    assert!(package.import(&mut dest, &Options::default()).is_err());
    let options = choose(&package, &dest);
    let root = package.import(&mut dest, &options).unwrap();
    assert_eq!(root, p.root);
    assert!(dest.undo_name().is_none());
    assert!(dest.commit("portable import"));
    let after = dest.snapshot().bytes().unwrap();
    let loaded = bytes_doc(after.clone());
    assert_eq!(
        loaded.ini_text("Actions", &root),
        source.ini_text("Actions", "ROOT")
    );
    assert!(dest.undo());
    assert_eq!(dest.snapshot().bytes().unwrap(), before);
    assert!(dest.redo());
    assert_eq!(dest.snapshot().bytes().unwrap(), after);
}
#[test]
fn cycles_tags_team_script_taskforce_variables_and_no_scene_bindings() {
    let source = graph();
    let package = Package::export(&source, "ROOT").unwrap();
    assert_eq!(package.nodes.len(), 9);
    let mut dest = crate::test_support::document();
    let records = dest.records();
    put(&mut dest, "VariableNames", "0", "Same name,0");
    // Undefined-but-referenced slots must not be filled by imported variables.
    trigger(&mut dest, "DEST", "Neutral");
    put(&mut dest, "Events", "DEST", "1,36,0,1");
    for (s, k) in [("OddRegistry", "PKG0000001"), ("Events", "PKG0000002")] {
        put(&mut dest, s, k, "occupied");
    }
    put(&mut dest, "OddRegistry", "key", "PKG0000003");
    put(&mut dest, "pkg0000004", "Name", "occupied section");
    dest.commit("destination");
    let before = dest.snapshot().bytes().unwrap();
    let options = choose(&package, &dest);
    let p = package.preview(&dest, &options).unwrap();
    assert!(p.unresolved.is_empty());
    for a in &p.allocations {
        if a.kind != PortableKind::Variable {
            assert!(a.target.as_str() >= "PKG0000005");
        }
    }
    let root = package.import(&mut dest, &options).unwrap();
    let other = target(&p, PortableKind::Trigger, "OTHER");
    assert_eq!(
        super::super::csv(&dest.ini_text("Triggers", &root))[1],
        other
    );
    assert_eq!(
        super::super::csv(&dest.ini_text("Triggers", other))[1],
        root
    );
    let v0 = target(&p, PortableKind::Variable, "0");
    let v1 = target(&p, PortableKind::Variable, "1");
    assert_ne!(v0, v1);
    assert!(v0 != "0" && v0 != "1" && v1 != "0" && v1 != "1");
    let rows = super::super::decode_list(&dest.ini_text("Events", &root), true).unwrap();
    assert_eq!(rows[0][2], v0);
    assert_eq!(rows[1][2], v1);
    let team = target(&p, PortableKind::Team, "TEAM1");
    let script = target(&p, PortableKind::Script, "SCRIPT1");
    assert_eq!(dest.ini_text(team, "Script"), script);
    assert_eq!(
        dest.ini_text(team, "TaskForce"),
        target(&p, PortableKind::TaskForce, "FORCE1")
    );
    assert_eq!(dest.ini_text(script, "0"), format!("39,{v0}"));
    assert_eq!(dest.ini_text(script, "1"), format!("40,{v1}"));
    assert_eq!(
        dest.ini_text("Tags", target(&p, PortableKind::Tag, "TAG1")),
        format!("2,Same name,{root}")
    );
    assert_eq!(
        dest.ini_text(team, "Tag"),
        target(&p, PortableKind::Tag, "TAG1")
    );
    assert_eq!(dest.records(), records);
    assert!(dest.ini_entries("CellTags").is_empty());
    dest.commit("import graph");
    assert!(dest.undo());
    assert_eq!(dest.snapshot().bytes().unwrap(), before);
}
#[test]
fn repeated_imports_allocate_independent_variables_not_by_display_name() {
    let source = graph();
    let package = Package::export(&source, "ROOT").unwrap();
    let mut dest = crate::test_support::document();
    let options = choose(&package, &dest);
    let p1 = package.preview(&dest, &options).unwrap();
    let root1 = package.import(&mut dest, &options).unwrap();
    let p2 = package.preview(&dest, &options).unwrap();
    let root2 = package.import(&mut dest, &options).unwrap();
    assert_ne!(root1, root2);
    for a in p1
        .allocations
        .iter()
        .filter(|a| a.kind == PortableKind::Variable)
    {
        assert!(
            !p2.allocations
                .iter()
                .any(|b| b.kind == a.kind && b.target == a.target)
        );
    }
    assert_eq!(ids(&dest, Kind::Variable).len(), 4);
}
#[test]
fn legacy_bytes_survive_json_and_rewriting_ignored_fields() {
    let mut source = graph();
    source
        .set_ini(
            "Triggers",
            "ROOT",
            Some(b"OwnerOld,OTHER,\xd6\xd0,0,1,1,1,0".to_vec()),
        )
        .unwrap();
    source
        .set_ini("Tags", "TAG1", Some(b"2,\xff\xfe,ROOT".to_vec()))
        .unwrap();
    source
        .set_ini("TEAM1", "Name", Some(b"\x81\x40".to_vec()))
        .unwrap();
    source
        .set_ini("VariableNames", "0", Some(b"\xd6\xd0,0".to_vec()))
        .unwrap();
    // Action 67 ignores its payload and has no references.
    source
        .set_ini("Actions", "OTHER", Some(b"1,67,0,0,\xff,0,0,0,A".to_vec()))
        .unwrap();
    let package = Package::export(&source, "ROOT").unwrap();
    let package = Package::from_bytes(&package.to_bytes().unwrap()).unwrap();
    let mut dest = crate::test_support::document();
    let options = choose(&package, &dest);
    let p = package.preview(&dest, &options).unwrap();
    package.import(&mut dest, &options).unwrap();
    let root = dest.ini_value("Triggers", &p.root).unwrap();
    assert_eq!(columns(&root)[2], b"\xd6\xd0");
    assert_eq!(
        dest.ini_value(target(&p, PortableKind::Team, "TEAM1"), "Name")
            .unwrap(),
        b"\x81\x40"
    );
    assert_eq!(
        dest.ini_value("VariableNames", target(&p, PortableKind::Variable, "0"))
            .unwrap(),
        b"\xd6\xd0,0"
    );
    assert_eq!(
        dest.ini_value("Actions", target(&p, PortableKind::Trigger, "OTHER"))
            .unwrap(),
        b"1,67,0,0,\xff,0,0,0,A"
    );
}
#[test]
fn external_owner_global_type_country_require_explicit_remaps() {
    let mut source = crate::test_support::document();
    trigger(&mut source, "ROOT", "OwnerOld");
    put(&mut source, "Events", "ROOT", "1,60,2,0,E1");
    actions(
        &mut source,
        "ROOT",
        &[(28, "3"), (1, "2"), (22, "EXTERNAL")],
    );
    let package = Package::export(&source, "ROOT").unwrap();
    let mut dest = crate::test_support::document();
    section(
        &mut dest,
        Kind::House,
        "OwnerOld",
        &[("Country", "Americans")],
    );
    section(
        &mut dest,
        Kind::House,
        "OwnerNew",
        &[("Country", "Russians")],
    );
    trigger(&mut dest, "EXTERNAL", "OwnerNew");
    trigger(&mut dest, "CHOSEN", "OwnerNew");
    dest.commit("dest");
    let p = package.preview(&dest, &Options::default()).unwrap();
    assert_eq!(p.requirements.len(), 5);
    assert_eq!(p.unresolved.len(), 5); // identical IDs exist, but never auto-bind
    let mut options = Options::default();
    for r in &p.requirements {
        let value = match &r.kind {
            ExternalKind::Mission(PortableKind::House) => "OwnerNew",
            ExternalKind::Mission(PortableKind::Global) => "7",
            ExternalKind::Mission(PortableKind::Trigger) => "CHOSEN",
            ExternalKind::Country => "4",
            ExternalKind::Type { .. } => "E2",
            _ => panic!("unexpected external"),
        };
        options.remaps.insert(r.clone(), value.into());
    }
    let owner = p
        .requirements
        .iter()
        .find(|r| r.kind == mission(PortableKind::House))
        .unwrap();
    options.remaps.insert(owner.clone(), "MISSING".into());
    let invalid = package.preview(&dest, &options).unwrap();
    assert_eq!(invalid.unresolved, vec![owner.clone()]);
    assert!(invalid.issues[0].message.contains("无效"));
    {
        let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
        let translated = package.preview(&dest, &options).unwrap();
        assert_eq!(translated.unresolved, invalid.unresolved);
        assert!(translated.issues[0].message.contains("invalid"));
    }
    let before = dest.snapshot().bytes().unwrap();
    assert!(package.import(&mut dest, &options).is_err());
    assert_eq!(dest.snapshot().bytes().unwrap(), before);
    options.remaps.insert(owner.clone(), "OwnerNew".into());
    let root = package.import(&mut dest, &options).unwrap();
    assert_eq!(
        super::super::csv(&dest.ini_text("Triggers", &root))[0],
        "OwnerNew"
    );
    let rows = super::super::decode_list(&dest.ini_text("Actions", &root), false).unwrap();
    assert_eq!(rows[0][2], "7");
    assert_eq!(rows[1][2], "4");
    assert_eq!(rows[2][2], "CHOSEN");
    assert_eq!(dest.ini_text("Events", &root), "1,60,2,0,E2");
}
#[test]
fn waypoints_are_requirements_never_copied_and_encoding_stays_explicit() {
    let package = Package::export(&graph(), "ROOT").unwrap();
    let mut dest = crate::test_support::document();
    dest.waypoint(1, Cell::from([2, 2])).unwrap();
    let mut options = choose(&package, &dest);
    let required = package.preview(&dest, &options).unwrap().requirements;
    for r in &required {
        if let ExternalKind::Waypoint { letters } = r.kind {
            options
                .remaps
                .insert(r.clone(), if letters { "C" } else { "2" }.into());
        }
    }
    assert_eq!(
        package.preview(&dest, &options).unwrap().unresolved.len(),
        2
    );
    for r in &required {
        if let ExternalKind::Waypoint { letters } = r.kind {
            options
                .remaps
                .insert(r.clone(), if letters { "B" } else { "1" }.into());
        }
    }
    let before = dest.records();
    let p = package.preview(&dest, &options).unwrap();
    package.import(&mut dest, &options).unwrap();
    assert_eq!(dest.records(), before);
    assert_eq!(
        dest.ini_text(target(&p, PortableKind::Team, "TEAM1"), "Waypoint"),
        "B"
    );
    assert_eq!(
        dest.ini_text(target(&p, PortableKind::Script, "SCRIPT1"), "2"),
        "3,1"
    );
}
#[test]
fn malformed_packages_and_injection_are_rejected_without_mutation() {
    let package = Package::export(&graph(), "ROOT").unwrap();
    let mut dest = crate::test_support::document();
    put(&mut dest, "Basic", "Name", "pending user edit");
    let before = dest.snapshot().bytes().unwrap();
    let pending = dest.pending_targets().count();
    let mut cases = Vec::new();
    let mut p = package.clone();
    p.version = 999;
    cases.push(p);
    let mut p = package.clone();
    p.nodes.push(p.nodes[0].clone());
    cases.push(p);
    let mut p = package.clone();
    p.nodes[0].fields.clear();
    cases.push(p);
    let mut p = package.clone();
    p.nodes[0].kind = PortableKind::CellTag;
    cases.push(p);
    let mut p = package.clone();
    p.nodes[0].id = "Triggers".into();
    cases.push(p);
    let mut p = package.clone();
    p.nodes[0].fields[0]
        .value
        .extend_from_slice(b"\r\n[Basic]\r\nName=hacked");
    cases.push(p);
    let mut p = package.clone();
    p.nodes[0].fields[0].name = "Basic".into();
    cases.push(p);
    let mut p = package.clone();
    let duplicate = p.nodes[0].fields[0].clone();
    p.nodes[0].fields.push(duplicate);
    cases.push(p);
    let mut p = package.clone();
    p.nodes[0].fields[0].value = vec![b'x'; MAX_VALUE + 1];
    cases.push(p);
    let mut p = package.clone();
    p.nodes.retain(|n| n.kind != PortableKind::Variable);
    cases.push(p);
    let mut p = package.clone();
    p.nodes.push(Node {
        kind: PortableKind::Trigger,
        id: "UNRELATED".into(),
        fields: vec![
            Field {
                name: "Triggers".into(),
                value: b"Neutral,<none>,unrelated,0,1,1,1,0".to_vec(),
            },
            Field {
                name: "Events".into(),
                value: b"0".to_vec(),
            },
            Field {
                name: "Actions".into(),
                value: b"0".to_vec(),
            },
        ],
    });
    cases.push(p);
    for p in cases {
        let bytes = serde_json::to_vec(&p).unwrap();
        assert!(Package::from_bytes(&bytes).is_err());
        assert!(p.import(&mut dest, &Options::default()).is_err());
        assert_eq!(dest.snapshot().bytes().unwrap(), before);
        assert_eq!(dest.pending_targets().count(), pending);
    }
    assert!(Package::from_bytes(&vec![b' '; MAX_BYTES + 1]).is_err());
    assert!(Package::from_bytes(b"{}").is_err());
    assert!(Package::from_bytes(b"{\"version\":1,\"version\":1}").is_err());
    let mut json = serde_json::to_value(&package).unwrap();
    json["arbitrary_section"] = "Basic".into();
    assert!(Package::from_bytes(&serde_json::to_vec(&json).unwrap()).is_err());
}
#[test]
fn mid_import_write_failure_rolls_back_and_preserves_pending_edits() {
    let package = Package::export(&graph(), "ROOT").unwrap();
    let mut bytes = crate::test_support::fixture();
    // A duplicated registry header makes register() fail, after root was inserted.
    bytes.extend_from_slice(b"\r\n[TeamTypes]\r\n0=OLDTEAM\r\n[TeamTypes]\r\n1=ANOTHER\r\n");
    let mut dest = bytes_doc(bytes);
    put(&mut dest, "Basic", "Name", "pending edit");
    let options = choose(&package, &dest);
    let before = dest.snapshot().bytes().unwrap();
    let pending = dest.pending_targets().count();
    assert!(package.import(&mut dest, &options).is_err());
    assert_eq!(dest.snapshot().bytes().unwrap(), before);
    assert_eq!(dest.pending_targets().count(), pending);
    assert_eq!(dest.ini_text("Basic", "Name"), "pending edit");
    assert!(dest.undo_name().is_none());
}
#[test]
fn integer_portability_depends_on_schema_flags_not_unit_wording() {
    for info in &ra2_map_i18n::LANGUAGES {
        let _language = ra2_map_i18n::enter(info.language);
        for unit in ["原生数组索引", "units"] {
            let check = |portable| {
                let kind = schema::ParameterKind::Integer {
                    min: 0,
                    max: 10,
                    unit,
                    portable,
                };
                parameter(&mut Vec::new(), 0, 0, b"1", kind)
            };
            assert!(check(true).is_ok());
            assert!(check(false).is_err());
        }
    }
}

#[test]
fn opaque_ordinals_unknown_fields_and_missing_definitions_fail_closed() {
    let mut source = graph();
    for (section, key, value) in [
        ("SCRIPT1", "0", "17,0"),
        ("SCRIPT1", "0", "18,0"),
        ("SCRIPT1", "0", "4,258"),
        ("ROOT", "Opaque", "TAG1"),
        ("TEAM1", "Opaque", "TAG1"),
        ("Actions", "ROOT", "1,99999,0,0,0,0,0,0,A"),
        ("Actions", "ROOT", "1,22,2,1,0,0,0,0,A"),
        ("Actions", "ROOT", "1,43,0,1,0,0,0,0,A"),
        ("Actions", "ROOT", "1,33,0,1,0,0,0,0,A"),
    ] {
        let previous = source.ini_value(section, key);
        put(&mut source, section, key, value);
        if section != "ROOT" {
            assert!(
                Package::export(&source, "ROOT").is_err(),
                "{section}/{key}={value}"
            );
        }
        source.set_ini(section, key, previous).unwrap();
    }
    source.set_ini("VariableNames", "0", None).unwrap();
    assert!(Package::export(&source, "ROOT").is_err());
}
#[test]
fn full_variable_table_fails_before_writing() {
    let package = Package::export(&graph(), "ROOT").unwrap();
    let mut dest = crate::test_support::document();
    for n in 0..100 {
        put(&mut dest, "VariableNames", &n.to_string(), "used,0");
    }
    let before = dest.snapshot().bytes().unwrap();
    assert!(package.preview(&dest, &Options::default()).is_err());
    assert!(package.import(&mut dest, &Options::default()).is_err());
    assert_eq!(dest.snapshot().bytes().unwrap(), before);
}

#[test]
fn explicit_fixed_catalog_remaps_and_reserves_ids_without_automatic_binding() {
    let mut source = crate::test_support::document();
    trigger(&mut source, "ROOT", "Neutral");
    actions(&mut source, "ROOT", &[(7, "FIXEDTEAM")]);
    let package = Package::export(&source, "ROOT").unwrap();
    let mut dest = crate::test_support::document();
    let mut options = Options::default();
    let reference = ExternalRef {
        kind: mission(PortableKind::Team),
        id: "FIXEDTEAM".into(),
    };
    options
        .remaps
        .insert(reference.clone(), "PKG0000001".into());
    let neutral = ExternalRef {
        kind: mission(PortableKind::House),
        id: "Neutral".into(),
    };
    options.remaps.insert(neutral, "Neutral".into());
    assert_eq!(
        package.preview(&dest, &options).unwrap().unresolved,
        vec![reference.clone()]
    );
    options
        .external_definitions
        .teams
        .insert("PKG0000001".into());
    let p = package.preview(&dest, &options).unwrap();
    assert!(p.unresolved.is_empty());
    assert_ne!(p.root, "PKG0000001");
    let root = package.import(&mut dest, &options).unwrap();
    assert_eq!(
        super::super::decode_list(&dest.ini_text("Actions", &root), false).unwrap()[0][2],
        "PKG0000001"
    );
    assert!(dest.ini_entries("TeamTypes").is_empty());
    options.remaps.remove(&reference);
    assert_eq!(
        package.preview(&dest, &options).unwrap().unresolved,
        vec![reference]
    );
}
#[test]
fn source_duplicate_sections_and_ids_are_rejected() {
    for suffix in [
        "[Triggers]\r\nROOT=Neutral,<none>,second,0,1,1,1,0\r\n",
        "[Triggers]\r\nroot=Neutral,<none>,second,0,1,1,1,0\r\n",
        "[Events]\r\nROOT=0\r\n",
    ] {
        let mut bytes = crate::test_support::fixture();
        bytes.extend_from_slice(b"\r\n[Triggers]\r\nROOT=Neutral,<none>,root,0,1,1,1,0\r\n[Events]\r\nROOT=0\r\n[Actions]\r\nROOT=0\r\n");
        bytes.extend_from_slice(suffix.as_bytes());
        assert!(Package::export(&bytes_doc(bytes), "ROOT").is_err());
    }
    let mut source = graph();
    put(&mut source, "TeamTypes", "99", "TEAM1");
    assert!(Package::export(&source, "ROOT").is_err());
}
#[test]
fn existing_script_variables_are_reserved_and_registry_ordinals_are_rejected() {
    let package = Package::export(&graph(), "ROOT").unwrap();
    let mut dest = crate::test_support::document();
    section(
        &mut dest,
        Kind::Script,
        "EXISTING",
        &[("Name", "old"), ("0", "39,0"), ("1", "40,1")],
    );
    let options = choose(&package, &dest);
    let p = package.preview(&dest, &options).unwrap();
    assert!(
        p.allocations
            .iter()
            .filter(|a| a.kind == PortableKind::Variable)
            .all(|a| a.target != "0" && a.target != "1")
    );
    put(&mut dest, "EXISTING", "0", "17,0");
    let before = dest.snapshot().bytes().unwrap();
    assert!(package.import(&mut dest, &options).is_err());
    assert_eq!(dest.snapshot().bytes().unwrap(), before);
}

#[test]
fn dangling_destination_id_references_are_not_accidentally_bound() {
    let mut source = crate::test_support::document();
    trigger(&mut source, "ROOT", "Neutral");
    let package = Package::export(&source, "ROOT").unwrap();
    let mut dest = crate::test_support::document();
    trigger(&mut dest, "OLD", "Neutral");
    actions(&mut dest, "OLD", &[(22, "PKG0000001")]);
    let options = choose(&package, &dest);
    let root = package.import(&mut dest, &options).unwrap();
    assert_ne!(root, "PKG0000001");
    assert!(dest.ini_value("Triggers", "PKG0000001").is_none());
    assert_eq!(
        super::super::decode_list(&dest.ini_text("Actions", "OLD"), false).unwrap()[0][2],
        "PKG0000001"
    );
}
#[test]
fn inconsistent_dialect_or_noncanonical_list_rows_are_rejected() {
    let source = graph();
    let mut package = Package::export(&source, "ROOT").unwrap();
    package.ares = !package.ares;
    assert!(package.preview(&source, &Options::default()).is_err());
    for key in ["01", "50", "99"] {
        let mut source = graph();
        put(&mut source, "SCRIPT1", key, "39,0");
        assert!(Package::export(&source, "ROOT").is_err());
    }
    let mut source = graph();
    source.set_ini("SCRIPT1", "1", None).unwrap();
    assert!(Package::export(&source, "ROOT").is_err());
}

#[test]
fn external_tokens_cannot_silently_truncate_or_parse_as_zero() {
    let doc = crate::test_support::document();
    let options = Options::default();
    for (kind, bad, good) in [
        (
            ExternalKind::Type {
                registry: "TechnoTypes".into(),
            },
            "A".repeat(25),
            "E1",
        ),
        (
            ExternalKind::Resource { name: "csf".into() },
            "A".repeat(32),
            "Mission:Name",
        ),
        (
            ExternalKind::Resource {
                name: "object_group".into(),
            },
            "not a number".into(),
            "7",
        ),
    ] {
        let r = ExternalRef {
            kind,
            id: "source".into(),
        };
        assert!(!valid_remap(&doc, &options, &r, &bad));
        assert!(valid_remap(&doc, &options, &r, good));
    }
}
