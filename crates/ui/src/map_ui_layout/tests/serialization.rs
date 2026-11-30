use super::*;

#[test]
fn map_parts_roundtrip_through_one_undoable_ini_edit() {
    let mut doc = document();
    let empty = Draft::read(&doc);
    let draft = Draft {
        source_sections: Vec::new(),
        roots: vec!["Shop".into()],
        parts: vec![
            Part {
                name: "Shop".into(),
                source_name: None,
                parent: None,
                fields: vec![
                    ("Type".into(), "Row".into()),
                    ("Hold".into(), "Bottom".into()),
                ],
                children: vec!["Buy".into(), "Sell".into()],
                raw_fields: Vec::new(),
            },
            Part {
                name: "Buy".into(),
                source_name: None,
                parent: Some("Shop".into()),
                fields: vec![
                    ("Type".into(), "Button".into()),
                    ("Label".into(), "Buy".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
            Part {
                name: "Sell".into(),
                source_name: None,
                parent: Some("Shop".into()),
                fields: vec![
                    ("Type".into(), "Button".into()),
                    ("Label".into(), "Sell".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
        ],
    };
    draft.apply(&empty, &mut doc).unwrap();
    doc.commit("地图界面布局");
    assert_eq!(doc.ini_text("VeraUI", "Parts"), "Shop");
    assert_eq!(doc.ini_text("VeraUI.Shop", "Parts"), "Buy,Sell");
    let restored = Draft::read(&doc);
    assert_eq!(restored.roots, draft.roots);
    assert_eq!(restored.parts.len(), 3);
    assert_eq!(restored.parts[0].children, ["Buy", "Sell"]);
    for (restored, expected) in restored.parts.iter().zip(&draft.parts) {
        assert_eq!(restored.name, expected.name);
        assert_eq!(restored.parent, expected.parent);
        assert_eq!(
            restored
                .fields
                .iter()
                .cloned()
                .collect::<std::collections::BTreeMap<_, _>>(),
            expected
                .fields
                .iter()
                .cloned()
                .collect::<std::collections::BTreeMap<_, _>>()
        );
    }

    assert!(doc.undo());
    assert!(doc.ini_text("VeraUI", "Parts").is_empty());
}

#[test]
fn renaming_nested_parts_keeps_ini_references_stable_until_apply() {
    let mut doc = document();
    let empty = Draft::read(&doc);
    let initial = Draft {
        source_sections: Vec::new(),
        roots: vec!["Shop".into()],
        parts: vec![
            Part {
                name: "Shop".into(),
                source_name: None,
                parent: None,
                fields: vec![("Type".into(), "Row".into())],
                children: vec!["Buy".into(), "Sell".into()],
                raw_fields: Vec::new(),
            },
            Part {
                name: "Buy".into(),
                source_name: None,
                parent: Some("Shop".into()),
                fields: vec![
                    ("Type".into(), "Button".into()),
                    ("Label".into(), "Buy".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
            Part {
                name: "Sell".into(),
                source_name: None,
                parent: Some("Shop".into()),
                fields: vec![
                    ("Type".into(), "Button".into()),
                    ("Label".into(), "Sell".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
        ],
    };
    initial.apply(&empty, &mut doc).unwrap();
    doc.commit("initial layout");
    let original = Draft::read(&doc);
    let mut edited = original.clone();
    edited.parts[0].name = "Store".into();
    edited.parts[1].name.clear(); // An intermediate text-edit state must not lose references.
    assert!(edited.validate().is_err());
    edited.parts[1].name = "Purchase".into();
    edited.parts[0].children.push("Bonus".into());
    edited.parts.insert(
        3,
        Part {
            name: "Bonus".into(),
            source_name: None,
            parent: Some("Shop".into()),
            fields: vec![
                ("Type".into(), "Text".into()),
                ("Label".into(), "Bonus".into()),
            ],
            children: Vec::new(),
            raw_fields: Vec::new(),
        },
    );
    edited.apply(&original, &mut doc).unwrap();
    doc.commit("rename and add child");

    assert_eq!(doc.ini_text("VeraUI", "Parts"), "Store");
    assert_eq!(doc.ini_text("VeraUI.Store", "Parts"), "Purchase,Sell,Bonus");
    assert_eq!(doc.ini_text("VeraUI.Purchase", "Label"), "Buy");
    assert!(doc.ini_entries("VeraUI.Shop").is_empty());
    assert!(doc.ini_entries("VeraUI.Buy").is_empty());
    let reopened = Draft::read(&doc);
    assert_eq!(reopened.roots, ["Store"]);
    assert_eq!(reopened.parts[0].children, ["Purchase", "Sell", "Bonus"]);
    assert!(reopened.validate().is_ok());
}

#[test]
fn changing_a_group_to_text_removes_the_child_list_and_orphaned_parts() {
    let mut doc = document();
    let initial = Draft {
        source_sections: Vec::new(),
        roots: vec!["Group".into()],
        parts: vec![
            Part {
                name: "Group".into(),
                source_name: None,
                parent: None,
                fields: vec![("Type".into(), "Row".into())],
                children: vec!["Child".into()],
                raw_fields: Vec::new(),
            },
            Part {
                name: "Child".into(),
                source_name: None,
                parent: Some("Group".into()),
                fields: vec![
                    ("Type".into(), "Button".into()),
                    ("Label".into(), "Child".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
        ],
    };
    initial.apply(&Draft::read(&doc), &mut doc).unwrap();
    doc.commit("group layout");
    let original = Draft::read(&doc);
    let mut edited = original.clone();
    edited.parts[0]
        .fields
        .retain(|(key, _)| !key.eq_ignore_ascii_case("Type"));
    edited.parts[0].fields.push(("Type".into(), "Text".into()));
    edited.parts[0]
        .fields
        .push(("Label".into(), "Score".into()));
    edited.parts[0].children.clear();
    edited.parts.remove(1);
    edited.apply(&original, &mut doc).unwrap();

    assert_eq!(doc.ini_text("VeraUI.Group", "Type"), "Text");
    assert!(doc.ini_text("VeraUI.Group", "Parts").is_empty());
    assert!(doc.ini_entries("VeraUI.Child").is_empty());
    assert!(Draft::read(&doc).validate().is_ok());
}

#[test]
fn ui_edits_renames_and_duplicates_preserve_untouched_legacy_value_bytes() {
    let mut doc = document();
    for (section, key, value) in [
        ("VeraUI", "Parts", b"Caption".as_slice()),
        ("VeraUI.Caption", "Type", b"Text".as_slice()),
        ("VeraUI.Caption", "Label", b"ASCII label".as_slice()),
        (
            "VeraUI.Caption",
            "FutureField",
            b"\xD6\xD0\xCE\xC4".as_slice(),
        ),
    ] {
        doc.set_ini(section, key, Some(value.to_vec())).unwrap();
    }
    doc.commit("fixture");
    let before = doc.snapshot().bytes().unwrap();
    let original = Draft::read(&doc);
    let mut edited = original.clone();
    *field_mut_or_insert(&mut edited.parts[0], "X", "0") = "24".into();
    edited.apply(&original, &mut doc).unwrap();
    assert_eq!(
        doc.ini_value("VeraUI.Caption", "FutureField").unwrap(),
        b"\xD6\xD0\xCE\xC4"
    );
    doc.commit("move");
    let original = Draft::read(&doc);
    let mut edited = original.clone();
    edited.parts[0].name = "Renamed".into();
    edited.apply(&original, &mut doc).unwrap();
    doc.commit("rename");
    assert_eq!(
        doc.ini_value("VeraUI.Renamed", "FutureField").unwrap(),
        b"\xD6\xD0\xCE\xC4"
    );
    let original = Draft::read(&doc);
    let mut edited = original.clone();
    let copy = duplicate_part(&mut edited, 0).unwrap();
    let name = edited.parts[copy].name.clone();
    edited.apply(&original, &mut doc).unwrap();
    doc.commit("duplicate");
    assert_eq!(
        doc.ini_value(&format!("VeraUI.{name}"), "FutureField")
            .unwrap(),
        b"\xD6\xD0\xCE\xC4"
    );
    assert!(doc.undo() && doc.undo() && doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn mixed_case_layout_names_edit_rename_and_delete_without_shadow_sections() {
    let mut doc = document();
    for (section, key, value) in [
        ("veraui", "parts", "Group"),
        ("vErAuI.gRoUp", "type", "Row"),
        ("vErAuI.gRoUp", "pArTs", "Caption"),
        ("VERAUI.CAPTION", "tYpE", "Text"),
        ("VERAUI.CAPTION", "lAbEl", "Original"),
        ("VERAUI.CAPTION", "x", "12"),
    ] {
        doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    doc.commit("fixture");
    let before = doc.snapshot().bytes().unwrap();
    let source = SourceMap::parse("mixed.map".into(), "test".into(), before.clone())
        .unwrap()
        .0;
    doc = MapDocument::new(source.edit_base.unwrap());
    let original = Draft::read(&doc);
    assert_eq!(original.roots, ["Group"]);
    assert_eq!(original.parts.len(), 2);
    original.validate().unwrap();
    let mut edited = original.clone();
    *field_mut_or_insert(&mut edited.parts[1], "X", "0") = "24".into();
    edited.apply(&original, &mut doc).unwrap();
    doc.commit("move");
    assert_eq!(doc.ini_text("VERAUI.CAPTION", "x"), "24");
    assert!(doc.ini_entries("VeraUI").is_empty());
    assert!(doc.ini_entries("VeraUI.Caption").is_empty());
    let original = Draft::read(&doc);
    let mut edited = original.clone();
    edited.parts[1].name = "Renamed".into();
    edited.apply(&original, &mut doc).unwrap();
    doc.commit("rename");
    assert!(doc.ini_entries("VERAUI.CAPTION").is_empty());
    assert_eq!(doc.ini_text("vErAuI.gRoUp", "pArTs"), "Renamed");
    assert_eq!(Draft::read(&doc).parts[1].name, "Renamed");
    let original = Draft::read(&doc);
    let mut edited = original.clone();
    remove_part(&mut edited, 0);
    edited.apply(&original, &mut doc).unwrap();
    doc.commit("delete");
    assert!(doc.ini_entries("veraui").is_empty());
    assert!(doc.ini_entries("vErAuI.gRoUp").is_empty());
    assert!(doc.ini_entries("VeraUI.Renamed").is_empty());
    assert!(doc.undo() && doc.undo() && doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn renaming_back_reuses_empty_source_headers_without_touching_other_definitions() {
    let mut doc = document();
    for (section, key, value) in [
        ("VeraUI", "Parts", "Caption"),
        ("VeraUI.Caption", "Type", "Text"),
        ("VeraUI.Caption", "Label", "text"),
    ] {
        doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    let source = SourceMap::parse(
        "rename.map".into(),
        "test".into(),
        doc.snapshot().bytes().unwrap(),
    )
    .unwrap()
    .0;
    let mut doc = MapDocument::new(source.edit_base.unwrap());
    let before = doc.snapshot().bytes().unwrap();
    for name in ["Renamed", "Caption"] {
        let original = Draft::read(&doc);
        let mut draft = original.clone();
        draft.parts[0].name = name.into();
        draft.apply(&original, &mut doc).unwrap();
        doc.commit("rename");
        assert_eq!(Draft::read(&doc).parts[0].name, name);
    }
    assert_eq!(doc.ini_text("VeraUI.Caption", "Label"), "text");
    assert!(doc.ini_entries("VeraUI.Renamed").is_empty());
    assert!(doc.undo() && doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}
