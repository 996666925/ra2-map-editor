use super::*;

#[test]
fn hierarchy_filter_keeps_matching_nested_components_visible() {
    let draft = Draft {
        source_sections: Vec::new(),
        roots: vec!["Status".into()],
        parts: vec![
            Part {
                name: "Status".into(),
                source_name: None,
                parent: None,
                fields: vec![("Type".into(), "Column".into())],
                children: vec!["Economy".into(), "Score".into()],
                raw_fields: Vec::new(),
            },
            Part {
                name: "Economy".into(),
                source_name: None,
                parent: Some("Status".into()),
                fields: vec![("Type".into(), "Row".into())],
                children: vec!["Credits".into()],
                raw_fields: Vec::new(),
            },
            Part {
                name: "Credits".into(),
                source_name: None,
                parent: Some("Economy".into()),
                fields: vec![("Type".into(), "Text".into())],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
            Part {
                name: "Score".into(),
                source_name: None,
                parent: Some("Status".into()),
                fields: vec![("Type".into(), "Text".into())],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
        ],
    };

    assert!(branch_matches(&draft, 0, "credits", 0));
    assert!(branch_matches(&draft, 1, "CREDITS", 0));
    assert!(!branch_matches(&draft, 3, "credits", 0));
    assert!(branch_matches(&draft, 0, "", 0));
}

#[test]
fn duplicating_a_component_clones_its_subtree_and_inserts_after_the_source() {
    let mut draft = Draft {
        source_sections: Vec::new(),
        roots: vec!["Panel".into(), "Other".into()],
        parts: vec![
            Part {
                name: "Panel".into(),
                source_name: None,
                parent: None,
                fields: vec![("Type".into(), "Column".into())],
                children: vec!["Play".into()],
                raw_fields: Vec::new(),
            },
            Part {
                name: "Play".into(),
                source_name: None,
                parent: Some("Panel".into()),
                fields: vec![
                    ("Type".into(), "Button".into()),
                    ("Label".into(), "Play".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
            Part {
                name: "Other".into(),
                source_name: None,
                parent: None,
                fields: vec![
                    ("Type".into(), "Text".into()),
                    ("Label".into(), "Other".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
        ],
    };

    let copy = duplicate_part(&mut draft, 0).expect("duplicate root");
    assert_eq!(draft.roots, ["Panel", "Part1", "Other"]);
    assert_eq!(draft.parts[copy].name, "Part1");
    assert_eq!(draft.parts[copy].children, ["Part2"]);
    let cloned_child = find_part_index(&draft, "Part2").unwrap();
    assert_eq!(draft.parts[cloned_child].parent.as_deref(), Some("Part1"));
    assert_eq!(field(&draft.parts[cloned_child], "Label"), Some("Play"));
    assert!(draft.validate().is_ok());
}

#[test]
fn moving_group_children_updates_the_serialized_order_and_removal_cleans_sections() {
    let mut draft = Draft {
        source_sections: Vec::new(),
        roots: vec!["Row".into()],
        parts: vec![
            Part {
                name: "Row".into(),
                source_name: None,
                parent: None,
                fields: vec![("Type".into(), "Row".into())],
                children: vec!["A".into(), "B".into()],
                raw_fields: Vec::new(),
            },
            Part {
                name: "A".into(),
                source_name: None,
                parent: Some("Row".into()),
                fields: vec![("Type".into(), "Text".into()), ("Label".into(), "A".into())],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
            Part {
                name: "B".into(),
                source_name: None,
                parent: Some("Row".into()),
                fields: vec![("Type".into(), "Text".into()), ("Label".into(), "B".into())],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
        ],
    };
    assert_eq!(move_sibling(&mut draft, 2, -1), Some(1));
    assert_eq!(draft.parts[0].children, ["B", "A"]);
    assert_eq!(draft.parts[1].name, "B");
    remove_part(&mut draft, 1);
    assert_eq!(draft.parts[0].children, ["A"]);
    assert!(draft.parts.iter().all(|part| part.name != "B"));
    assert!(draft.validate().is_ok());
}

#[test]
fn moving_roots_keeps_nested_components_in_tree_order() {
    let mut draft = Draft {
        source_sections: Vec::new(),
        roots: vec!["Group".into(), "Other".into()],
        parts: vec![
            Part {
                name: "Group".into(),
                source_name: None,
                parent: None,
                fields: vec![("Type".into(), "Row".into())],
                children: vec!["First".into(), "Second".into()],
                raw_fields: Vec::new(),
            },
            Part {
                name: "First".into(),
                source_name: None,
                parent: Some("Group".into()),
                fields: vec![
                    ("Type".into(), "Text".into()),
                    ("Label".into(), "First".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
            Part {
                name: "Second".into(),
                source_name: None,
                parent: Some("Group".into()),
                fields: vec![
                    ("Type".into(), "Text".into()),
                    ("Label".into(), "Second".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
            Part {
                name: "Other".into(),
                source_name: None,
                parent: None,
                fields: vec![
                    ("Type".into(), "Text".into()),
                    ("Label".into(), "Other".into()),
                ],
                children: Vec::new(),
                raw_fields: Vec::new(),
            },
        ],
    };
    assert_eq!(move_sibling(&mut draft, 3, -1), Some(0));
    assert_eq!(draft.roots, ["Other", "Group"]);
    assert_eq!(
        draft
            .parts
            .iter()
            .map(|part| part.name.as_str())
            .collect::<Vec<_>>(),
        ["Other", "Group", "First", "Second"]
    );
    assert_eq!(move_sibling(&mut draft, 3, -1), Some(2));
    assert_eq!(draft.parts[1].children, ["Second", "First"]);
    assert_eq!(
        draft
            .parts
            .iter()
            .map(|part| part.name.as_str())
            .collect::<Vec<_>>(),
        ["Other", "Group", "Second", "First"]
    );
    assert!(draft.validate().is_ok());
}

#[test]
fn deep_imported_groups_are_read_reordered_and_removed_without_recursive_traversal() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    const DEPTH: usize = 1024;
    let mut bytes = document().snapshot().bytes().unwrap();
    bytes
        .extend_from_slice(b"\n[VeraUI]\nParts=Node0,Keep\n[VeraUI.Keep]\nType=Text\nLabel=Keep\n");
    for index in 0..DEPTH {
        bytes.extend_from_slice(
            format!("[VeraUI.Node{index}]\nType=Row\nParts=Node{}\n", index + 1).as_bytes(),
        );
    }
    bytes.extend_from_slice(format!("[VeraUI.Node{DEPTH}]\nType=Text\nLabel=End\n").as_bytes());
    let doc = SourceMap::parse("deep.map".into(), "test".into(), bytes)
        .unwrap()
        .0;
    let doc = MapDocument::new(doc.edit_base.unwrap());
    let mut draft = Draft::read(&doc);
    assert_eq!(draft.parts.len(), DEPTH + 2);
    assert!(draft.validate().is_err());
    let before = draft.clone();
    reorder_parts(&mut draft);
    assert_eq!(draft, before);
    assert!(duplicate_part(&mut draft, 0).is_none());
    assert_eq!(draft, before);
    // The tree must remain usable even for an imported hierarchy the runtime
    // does not support. Search traverses deep branches iteratively as well.
    let mut harness = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_max_steps(16)
        .with_size([320., 700.])
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, draft| {
                show_components(ui, draft);
            },
            draft,
        );
    harness.run();
    use egui_kittest::kittest::Queryable as _;
    harness
        .get_by_label("搜索组件")
        .type_text(&format!("Node{DEPTH}"));
    harness.run();
    assert_eq!(harness.state(), &before);
    let draft = harness.state_mut();
    remove_part(draft, 0);
    assert_eq!(draft.roots, ["Keep"]);
    assert_eq!(draft.parts.len(), 1);
    draft.validate().unwrap();
}
