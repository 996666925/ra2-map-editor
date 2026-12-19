use super::*;

#[test]
fn layout_validation_translates_the_message_without_interpreting_component_names() {
    let mut draft = Draft::default();
    let name = "Panel{key}";
    draft.roots.push(name.into());
    draft.parts.push(Part::new(
        name.into(),
        vec![("Type".into(), "Bar".into()), ("Width".into(), "0".into())],
    ));
    let error = || draft.validate().unwrap_err().to_string();
    assert_eq!(error(), "部件 Panel{key} 的 Width 必须大于 0");
    let _english = crate::i18n::enter(crate::i18n::Language::English);
    assert_eq!(
        error(),
        "Width must be greater than 0 for component Panel{key}"
    );
}

#[test]
fn removing_part_removes_its_properties_and_invalid_or_duplicate_parts_are_rejected() {
    let mut doc = document();
    let original = Draft {
        source_sections: Vec::new(),
        roots: vec!["Score".into()],
        parts: vec![Part {
            name: "Score".into(),
            source_name: None,
            parent: None,
            fields: vec![
                ("Type".into(), "Text".into()),
                ("Label".into(), "Kills".into()),
            ],
            children: Vec::new(),
            raw_fields: Vec::new(),
        }],
    };
    original.apply(&Draft::default(), &mut doc).unwrap();
    doc.commit("setup");
    Draft::default().apply(&original, &mut doc).unwrap();
    doc.commit("remove");
    assert!(doc.ini_text("VeraUI", "Parts").is_empty());
    assert!(doc.ini_entries("VeraUI.Score").is_empty());

    let invalid = Draft {
        source_sections: Vec::new(),
        roots: vec!["same".into(), "SAME".into()],
        parts: vec![
            Part {
                name: "same".into(),
                source_name: None,
                parent: None,
                fields: vec![],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
            Part {
                name: "SAME".into(),
                source_name: None,
                parent: None,
                fields: vec![],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
        ],
    };
    assert!(invalid.validate().is_err());
}

#[test]
fn malformed_imported_branches_cannot_be_partially_duplicated_and_remain_removable() {
    let mut doc = document();
    for (section, key, value) in [
        ("VeraUI", "Parts", "Group,Keep"),
        ("VeraUI.Group", "Type", "Row"),
        ("VeraUI.Group", "Parts", "Child,Child"),
        ("VeraUI.Child", "Type", "Text"),
        ("VeraUI.Child", "Label", "child"),
        ("VeraUI.Keep", "Type", "Text"),
        ("VeraUI.Keep", "Label", "keep"),
    ] {
        doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    let mut draft = Draft::read(&doc);
    let before = draft.clone();
    assert!(draft.validate().is_err());
    assert_eq!(duplicate_part(&mut draft, 0), None);
    assert_eq!(
        draft, before,
        "a rejected duplicate must not leave orphan clones"
    );
    remove_part(&mut draft, 0);
    assert_eq!(draft.roots, ["Keep"]);
    assert_eq!(draft.parts.len(), 1);
    assert!(draft.validate().is_ok());
}

#[test]
fn new_and_renamed_components_never_overwrite_unlisted_definitions() {
    let mut doc = document();
    for (key, value) in [("Type", "Text"), ("Label", "Reserved"), ("Future", "keep")] {
        doc.set_ini("VERAUI.PART1", key, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    doc.commit("unlisted definition");
    let before = doc.snapshot().bytes().unwrap();
    let original = Draft::read(&doc);
    let mut edited = original.clone();
    let index = add_part(&mut edited, None, ComponentKind::Text);
    assert_eq!(edited.parts[index].name, "Part2");
    edited.apply(&original, &mut doc).unwrap();
    doc.commit("add");
    assert_eq!(doc.ini_text("VERAUI.PART1", "Label"), "Reserved");
    assert_eq!(doc.ini_text("VERAUI.PART1", "Future"), "keep");
    let original = Draft::read(&doc);
    let mut renamed = original.clone();
    renamed.parts[0].name = "Part1".into();
    assert!(renamed.apply(&original, &mut doc).is_err());
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn ambiguous_ui_case_variants_fail_without_mutating_the_document() {
    for root_variant in [false, true] {
        let mut doc = document();
        for (section, key, value) in [
            ("VeraUI", "Parts", "Caption"),
            ("VeraUI.Caption", "Type", "Text"),
            ("VeraUI.Caption", "Label", "text"),
        ] {
            doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
                .unwrap();
        }
        let (section, key) = if root_variant {
            ("veraui", "Parts")
        } else {
            ("VeraUI", "parts")
        };
        doc.set_ini(section, key, Some(b"Caption".to_vec()))
            .unwrap();
        doc.commit("ambiguous fixture");
        let before = doc.snapshot().bytes().unwrap();
        let original = Draft::read(&doc);
        let mut edited = original.clone();
        *field_mut_or_insert(&mut edited.parts[0], "X", "0") = "24".into();
        assert!(edited.apply(&original, &mut doc).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        assert_eq!(doc.pending_targets().count(), 0);
    }
}

#[test]
fn root_parts_skips_empty_duplicate_values_and_refuses_ambiguous_writes() {
    let mut bytes = document().snapshot().bytes().unwrap();
    bytes.extend_from_slice(
        b"\n[VeraUI]\nParts=\nParts=Caption\n[VeraUI.Caption]\nType=Text\nLabel=keep\n",
    );
    let source = SourceMap::parse("duplicate.map".into(), "test".into(), bytes.clone())
        .unwrap()
        .0;
    let mut doc = MapDocument::new(source.edit_base.unwrap());
    let original = Draft::read(&doc);
    assert_eq!(original.roots, ["Caption"]);
    let mut draft = original.clone();
    *field_mut_or_insert(&mut draft.parts[0], "X", "0") = "24".into();
    assert!(draft.apply(&original, &mut doc).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
    assert_eq!(doc.pending_targets().count(), 0);
}
