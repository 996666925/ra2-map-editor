use super::*;

#[test]
fn history_restores_multiple_identities_and_falls_back_after_undoing_creation() {
    let ctx = egui::Context::default();
    let before = fixture();
    let mut after = before.clone();
    let clone = duplicate_part(&mut after, 0).unwrap();
    let surviving = [0, 2].map(|i| find_part_index(&after, &before.parts[i].name).unwrap());
    select(&ctx, &after, &surviving);
    restore_selection(&ctx, &after, &before);
    assert_eq!(indices(&ctx, &before), [0, 2]);
    select(&ctx, &after, &[clone]);
    restore_selection(&ctx, &after, &before);
    assert_eq!(indices(&ctx, &before), [clone.min(before.parts.len() - 1)]);
    restore_selection(&ctx, &before, &Draft::default());
    assert!(indices(&ctx, &Draft::default()).is_empty());
}

fn fixture() -> Draft {
    let mut draft = Draft::default();
    let group = add_part(&mut draft, None, ComponentKind::Column);
    add_part(&mut draft, Some(group), ComponentKind::Text);
    add_part(&mut draft, None, ComponentKind::Text);
    draft.parts[0].source_name = Some("Original".into());
    draft.roots[0] = "Original".into();
    draft.parts[1].parent = Some("Original".into());
    draft.parts[1]
        .raw_fields
        .push(("Future".into(), vec![0x81, 0x40]));
    draft.parts[1].fields.push((
        "Future".into(),
        String::from_utf8_lossy(&[0x81, 0x40]).into_owned(),
    ));
    draft.validate().unwrap();
    draft
}

#[test]
fn copying_container_and_child_once_preserves_references_and_legacy_bytes() {
    let draft = fixture();
    let art = PreviewArt::default();
    let clip = copied(&draft, &[1, 0], &art, egui::vec2(800., 600.)).unwrap();
    assert_eq!(clip.parts.len(), 2);
    assert_eq!(clip.roots, ["Part1"]);
    let mut next = draft.clone();
    let selected = paste(&mut next, &clip, 16.).unwrap();
    assert_eq!(selected.len(), 1);
    assert_eq!(next.parts.len(), 5);
    next.validate().unwrap();
    let group = &next.parts[selected[0]];
    assert!(group.parent.is_none());
    let child = &next.parts[find_part_index(&next, &group.children[0]).unwrap()];
    assert_eq!(child.parent.as_deref(), Some(group.name.as_str()));
    assert_eq!(child.raw_fields, draft.parts[1].raw_fields);
    assert_eq!(child.fields, draft.parts[1].fields);
}

#[test]
fn copying_a_flow_child_detaches_at_its_measured_canvas_position() {
    let draft = fixture();
    let art = PreviewArt::default();
    let screen = egui::vec2(800., 600.);
    let original = art.component_rect(&draft, 1, screen).unwrap();
    let clip = copied(&draft, &[1], &art, screen).unwrap();
    let pasted = &clip.parts[0];
    assert!(pasted.parent.is_none());
    assert_eq!(field(pasted, "Hold"), Some("TopLeft"));
    let measured = art.component_rect(&clip, 0, screen).unwrap();
    assert_eq!(original, measured);
}

#[test]
fn failed_batch_moves_are_atomic_and_do_not_detach_flow_children() {
    let mut draft = fixture();
    *field_mut_or_insert(&mut draft.parts[2], "X", "") = GEOMETRY_LIMIT.to_string();
    let before = draft.clone();
    assert!(translate(&mut draft, &[0, 2], egui::vec2(1., 0.)).is_err());
    assert_eq!(draft, before);
    assert!(translate(&mut draft, &[1, 2], egui::vec2(1., 0.)).is_err());
    assert_eq!(draft, before);
    translate(&mut draft, &[0, 1], egui::vec2(5., 7.)).unwrap();
    assert_eq!(draft.parts[1], before.parts[1]);
}

#[test]
fn aligning_natural_size_and_right_anchored_components_preserves_sizing() {
    let mut draft = Draft::default();
    for kind in [
        ComponentKind::Text,
        ComponentKind::Text,
        ComponentKind::Text,
    ] {
        add_part(&mut draft, None, kind);
    }
    for (i, x) in [(0, "20"), (1, "200"), (2, "40")] {
        *field_mut_or_insert(&mut draft.parts[i], "X", "") = x.into();
        *field_mut_or_insert(&mut draft.parts[i], "Label", "") = format!("Item {}", i + 1);
    }
    *field_mut_or_insert(&mut draft.parts[2], "Hold", "") = "BottomRight".into();
    let art = PreviewArt::default();
    let screen = egui::vec2(800., 600.);
    arrange(&mut draft, &[0, 1, 2], &art, screen, 0, Some(-1)).unwrap();
    let boxes: Vec<_> = (0..3)
        .map(|i| art.component_rect(&draft, i, screen).unwrap())
        .collect();
    assert!(boxes.windows(2).all(|w| w[0].left() == w[1].left()));
    assert!(
        draft
            .parts
            .iter()
            .all(|p| field(p, "Width").is_none() && field(p, "Height").is_none())
    );
    assert_eq!(field(&draft.parts[2], "Hold"), Some("BottomRight"));
    assert_eq!(
        field(&draft.parts[2], "X"),
        Some((800. - boxes[2].width() - 20.).round().to_string().as_str())
    );
}

#[test]
fn duplicate_and_delete_selection_process_each_subtree_once() {
    let ctx = egui::Context::default();
    let mut draft = fixture();
    select(&ctx, &draft, &[0, 1]);
    assert!(run(
        &ctx,
        &mut draft,
        Command::Duplicate,
        &PreviewArt::default()
    ));
    assert_eq!(draft.parts.len(), 5);
    assert_eq!(indices(&ctx, &draft).len(), 1);
    let original = find_part_index(&draft, "Original").unwrap();
    let child = find_part_index(&draft, &draft.parts[original].children[0]).unwrap();
    select(&ctx, &draft, &[original, child]);
    let roots = top_level(&draft, &indices(&ctx, &draft));
    remove_selected(&ctx, &mut draft, &roots);
    assert_eq!(draft.parts.len(), 3);
    assert!(indices(&ctx, &draft).is_empty());
    draft.validate().unwrap();
}
