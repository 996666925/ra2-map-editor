//! Responsive visual and interaction coverage for every trigger workspace surface.
use super::*;

fn fixture(size: [f32; 2]) -> Harness {
    let mut h = workspace(size);
    let state = h.state_mut();
    state.form.trigger.reuse.store.root = state.root.join("audit-templates");
    let doc = state.editor.document_mut_for_test().unwrap();
    for index in 0..24 {
        let id = format!("AUDIT{index:04}");
        let name = format!(
            "[基地防御.增援阶段]长名称触发器 {index:04} — Reinforcement and defensive operation"
        );
        doc.set_ini(
            "Triggers",
            &id,
            Some(format!("Neutral,<none>,{name},0,1,1,1,0").into_bytes()),
        )
        .unwrap();
        doc.set_ini("Events", &id, Some(b"0".to_vec())).unwrap();
        doc.set_ini("Actions", &id, Some(b"0".to_vec())).unwrap();
    }
    let mut rows: Vec<_> = (0..10)
        .map(|_| mission::schema::row(false, 67).unwrap())
        .collect();
    rows[0] = mission::schema::row(false, 53).unwrap();
    rows[0][2] = "AUDIT0000".into();
    for index in 0..4 {
        let mut row = mission::schema::row(false, 53).unwrap();
        row[2] = format!("AUDIT{:04}", index + 1);
        doc.set_ini(
            "Actions",
            &format!("AUDIT{index:04}"),
            Some(mission::encode_list(&[row]).into_bytes()),
        )
        .unwrap();
    }
    doc.set_ini(
        "Actions",
        &state.form.selected,
        Some(mission::encode_list(&rows).into_bytes()),
    )
    .unwrap();
    state.editor.commit(&state.scene, "UI audit fixture");
    state.form.load(&state.editor);
    state.form.trigger.organizer.selected =
        mission::ids(state.editor.document().unwrap(), Kind::Trigger)
            .into_iter()
            .collect();
    h
}

fn snapshot(h: &mut Harness, name: &str, size: [f32; 2]) {
    let mut controls = Vec::new();
    for role in [
        egui::accesskit::Role::Button,
        egui::accesskit::Role::TextInput,
        egui::accesskit::Role::ComboBox,
    ] {
        for node in h.query_all_by_role(role) {
            let rect = node.rect();
            let label = node.accesskit_node().label().unwrap_or_default().to_owned();
            let horizontal_overflow = rect.center().y >= 0.
                && rect.center().y <= size[1]
                && (rect.left() < -0.5 || rect.right() > size[0] + 0.5);
            assert!(
                !horizontal_overflow,
                "{name}: horizontal overflow for {label}: {rect:?}"
            );
            if role == egui::accesskit::Role::Button && label != "Close window" {
                assert!(
                    rect.height() >= CONTROL_HEIGHT - 0.5,
                    "{name}: flat button {label}: {rect:?}"
                );
            }
            controls.push(serde_json::json!({"role":format!("{role:?}"),"label":label,
                "rect":[rect.left(),rect.top(),rect.right(),rect.bottom()],
                "horizontal_overflow":horizontal_overflow,
                "short_button":role==egui::accesskit::Role::Button && rect.height()<CONTROL_HEIGHT - 0.5}));
        }
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/trigger-workspace/interface-audit");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join(format!("{name}.json")),
        serde_json::to_vec_pretty(&controls).unwrap(),
    )
    .unwrap();
    #[cfg(feature = "ui-test-video")]
    h.render()
        .unwrap()
        .save(root.join(format!("{name}.png")))
        .unwrap();
}

#[test]
fn trigger_page_layout_audit_at_three_sizes_in_both_languages() {
    for (lang, language) in [
        ("zh", crate::i18n::Language::Chinese),
        ("en", crate::i18n::Language::English),
    ] {
        let _language = crate::i18n::enter(language);
        for size in [[1280., 900.], [900., 700.], [580., 700.]] {
            let mut h = fixture(size);
            h.run();
            let before = bytes(&h);
            for page in [
                "Events", "Actions", "Bindings", "Settings", "Copy", "Graph", "Reuse", "Batch",
            ] {
                h.state_mut().form.trigger.section = Some(page);
                h.run();
                snapshot(&mut h, &format!("{lang}-{}-{page}", size[0]), size);
                if page == "Batch" {
                    let name = mission::csv(
                        &h.state()
                            .editor
                            .document()
                            .unwrap()
                            .ini_text("Triggers", "AUDIT0000"),
                    )[2]
                    .clone();
                    let target = h.get_by_label(&format!("{name} · AUDIT0000")).rect();
                    assert!(
                        target.top() > 0. && target.bottom() < size[1] - 30.,
                        "{lang} {size:?}: batch preview hidden: {target:?}"
                    );
                }
                if page == "Graph" {
                    let viewport = h.state().form.trigger.graph.viewport;
                    assert!(
                        viewport.height() >= 150.0 && viewport.bottom() < size[1],
                        "{lang} {size:?}: graph squeezed to {viewport:?}"
                    );
                }
                if page == "Graph" && size[0] < 1000.0 {
                    reveal_click(&mut h, crate::i18n::tr!(triggers.graph_options));
                    snapshot(&mut h, &format!("{lang}-{}-graph-options", size[0]), size);
                    h.key_press(egui::Key::Escape);
                    h.run();
                }
                assert_eq!(bytes(&h), before, "opening {page} must not modify the map");
            }
            cleanup(h);
        }
    }
}

#[test]
fn linked_definition_dialog_layout_audit_for_every_kind() {
    for (lang, language) in [
        ("zh", crate::i18n::Language::Chinese),
        ("en", crate::i18n::Language::English),
    ] {
        let _language = crate::i18n::enter(language);
        for size in [[1280., 900.], [580., 700.]] {
            let mut h = fixture(size);
            h.run();
            let before = bytes(&h);
            for kind in [
                Kind::Team,
                Kind::Script,
                Kind::TaskForce,
                Kind::Variable,
                Kind::Trigger,
                Kind::Tag,
            ] {
                let state = h.state_mut();
                let slot = mission::inline::Slot {
                    source_kind: Kind::Trigger,
                    source_id: state.form.selected.clone(),
                    field: "Actions".into(),
                    row: Some(0),
                    index: 1,
                };
                state.form.trigger.inline = Some(inline::Dialog::new(
                    state.editor.document().unwrap(),
                    slot,
                    kind,
                ));
                h.run();
                snapshot(&mut h, &format!("{lang}-{}-inline-{kind:?}", size[0]), size);
                let rect = h
                    .get_by_label(crate::i18n::tr!(triggers.create_and_assign))
                    .rect();
                assert!(
                    rect.bottom() < size[1] - 10.,
                    "inline {kind:?} footer: {rect:?}"
                );
                if kind == Kind::Tag {
                    h.get_by_role_and_label(
                        egui::accesskit::Role::ComboBox,
                        crate::i18n::tr!(triggers.trigger),
                    )
                    .click();
                    h.run();
                    snapshot(
                        &mut h,
                        &format!("{lang}-{}-inline-trigger-choices", size[0]),
                        size,
                    );
                    // Closing the popup with Escape also cancels this dialog; it remains a read-only operation.
                    h.key_press(egui::Key::Escape);
                    h.run();
                }
                h.state_mut().form.trigger.inline = None;
                h.run();
                assert_eq!(
                    bytes(&h),
                    before,
                    "previewing inline {kind:?} must not modify the map"
                );
            }
            h.state_mut().form.trigger.wizard.open = true;
            h.run();
            snapshot(
                &mut h,
                &format!("{lang}-{}-reinforcement-new", size[0]),
                size,
            );
            let rect = h
                .get_by_label(crate::i18n::tr!(triggers.create_reinforcement))
                .rect();
            assert!(
                rect.bottom() < size[1] - 10.,
                "reinforcement footer: {rect:?}"
            );
            for _ in 0..5 {
                reveal_click(&mut h, crate::i18n::tr!(triggers.add_member));
            }
            snapshot(
                &mut h,
                &format!("{lang}-{}-reinforcement-six-members", size[0]),
                size,
            );
            let footer = h
                .get_by_label(crate::i18n::tr!(triggers.create_reinforcement))
                .rect();
            assert!(
                footer.bottom() < size[1] - 10.,
                "six-member reinforcement footer: {footer:?}"
            );
            h.get_by_label(crate::i18n::tr!(triggers.reuse_existing_team))
                .click();
            h.run();
            snapshot(
                &mut h,
                &format!("{lang}-{}-reinforcement-reuse", size[0]),
                size,
            );
            assert_eq!(bytes(&h), before);
            cleanup(h);
        }
    }
}

fn reveal_click(h: &mut Harness, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run();
    h.get_by_label(label).click();
    h.run();
}

#[test]
fn expanded_panels_and_popups_layout_audit() {
    for (lang, language) in [
        ("zh", crate::i18n::Language::Chinese),
        ("en", crate::i18n::Language::English),
    ] {
        let _language = crate::i18n::enter(language);
        for size in [[1280., 900.], [580., 700.]] {
            let mut h = fixture(size);
            h.run();
            let before = bytes(&h);
            h.state_mut().form.trigger.section = Some("Settings");
            h.run();
            reveal_click(&mut h, crate::i18n::tr!(triggers.color_markers));
            snapshot(&mut h, &format!("{lang}-{}-colors", size[0]), size);
            reveal_click(&mut h, crate::i18n::tr!(triggers.color_markers));
            reveal_click(
                &mut h,
                crate::i18n::tr!(triggers.advanced_settings_raw_data),
            );
            snapshot(&mut h, &format!("{lang}-{}-advanced", size[0]), size);
            reveal_click(&mut h, crate::i18n::tr!(triggers.delete_trigger_menu));
            h.get_by_label(crate::i18n::tr!(triggers.confirm_trigger_deletion))
                .scroll_to_me();
            h.run();
            snapshot(&mut h, &format!("{lang}-{}-delete-confirm", size[0]), size);
            reveal_click(&mut h, crate::i18n::tr!(triggers.keep_trigger));
            h.state_mut().form.trigger.section = Some("Copy");
            h.run();
            reveal_click(
                &mut h,
                crate::i18n::tr!(triggers.explicit_difficulty_global_migration),
            );
            for _ in 0..3 {
                reveal_click(&mut h, crate::i18n::tr!(triggers.add_variable_mapping));
            }
            snapshot(
                &mut h,
                &format!("{lang}-{}-difficulty-mapping", size[0]),
                size,
            );
            h.state_mut().form.trigger.section = Some("Batch");
            h.run();
            reveal_click(&mut h, crate::i18n::tr!(triggers.batch_color_markers));
            snapshot(&mut h, &format!("{lang}-{}-batch-colors", size[0]), size);
            reveal_click(&mut h, crate::i18n::tr!(triggers.batch_color_markers));
            for label in [
                crate::i18n::tr!(triggers.change_owner),
                crate::i18n::tr!(triggers.change_enabled_state),
                crate::i18n::tr!(triggers.change_difficulties),
                crate::i18n::tr!(triggers.change_group),
            ] {
                reveal_click(&mut h, label);
            }
            h.get_by_label(crate::i18n::tr!(triggers.apply_batch_changes))
                .scroll_to_me();
            h.run();
            snapshot(&mut h, &format!("{lang}-{}-batch-fields", size[0]), size);
            {
                let state = h.state_mut();
                let package = mission::portable::Package::export(
                    state.editor.document().unwrap(),
                    &state.form.selected,
                )
                .unwrap();
                state
                    .form
                    .trigger
                    .reuse
                    .load(&package.to_bytes().unwrap())
                    .unwrap();
                state
                    .form
                    .trigger
                    .reuse
                    .save("长名称个人模板 - Reinforcement and defense", &package)
                    .unwrap();
                state.form.trigger.section = Some("Reuse");
            }
            h.run();
            snapshot(&mut h, &format!("{lang}-{}-import-preview", size[0]), size);
            h.get_by_label(crate::i18n::tr!(triggers.import_new_trigger))
                .scroll_to_me();
            h.run();
            snapshot(&mut h, &format!("{lang}-{}-import-mapping", size[0]), size);
            for (page, add) in [
                ("Events", crate::i18n::tr!(common.add_event)),
                ("Actions", crate::i18n::tr!(common.add_action)),
            ] {
                h.state_mut().form.trigger.section = Some(page);
                h.run();
                reveal_click(&mut h, add);
                snapshot(&mut h, &format!("{lang}-{}-{page}-picker", size[0]), size);
                h.key_press(egui::Key::Escape);
                h.run();
                reveal_click(&mut h, crate::i18n::tr!(common.all_raw_fields));
                snapshot(
                    &mut h,
                    &format!("{lang}-{}-{page}-raw-fields", size[0]),
                    size,
                );
                reveal_click(&mut h, crate::i18n::tr!(common.all_raw_fields));
                if page == "Actions" {
                    h.get_by_role_and_label(
                        egui::accesskit::Role::ComboBox,
                        crate::i18n::tr!(triggers.trigger),
                    )
                    .scroll_to_me();
                    h.run();
                    h.get_by_role_and_label(
                        egui::accesskit::Role::ComboBox,
                        crate::i18n::tr!(triggers.trigger),
                    )
                    .click();
                    h.run();
                    snapshot(
                        &mut h,
                        &format!("{lang}-{}-parameter-choices", size[0]),
                        size,
                    );
                    h.key_press(egui::Key::Escape);
                    h.run();
                }
            }
            assert_eq!(
                bytes(&h),
                before,
                "expanding panels and menus must not modify map data"
            );
            cleanup(h);
        }
    }
}

#[test]
fn compact_category_menu_keeps_all_editors_reachable_without_writing_map() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let mut h = fixture([580., 700.]);
        h.run();
        let before = bytes(&h);
        for kind in Kind::ALL {
            h.get_by_label(crate::i18n::tr!(mission.mission_category))
                .click();
            h.run();
            h.get_by_role_and_label(
                egui::accesskit::Role::Button,
                crate::i18n::text(kind.label()),
            )
            .click();
            h.run();
            assert_eq!(h.state().form.kind, kind);
            assert_eq!(bytes(&h), before);
        }
        cleanup(h);
    }
}

#[test]
fn browser_menus_empty_states_and_map_pick_overlays_are_accessible() {
    for (lang, language) in [
        ("zh", crate::i18n::Language::Chinese),
        ("en", crate::i18n::Language::English),
    ] {
        let _language = crate::i18n::enter(language);
        for size in [[1280., 900.], [580., 700.]] {
            let mut h = fixture(size);
            h.run();
            let before = bytes(&h);
            if size[0] < 760. {
                h.state_mut().form.trigger.browser_open = true;
                h.run();
            }
            for (label, name) in [
                (crate::i18n::tr!(common.filter), "filter"),
                (crate::i18n::tr!(common.group), "group"),
            ] {
                reveal_click(&mut h, label);
                snapshot(&mut h, &format!("{lang}-{}-browser-{name}", size[0]), size);
                h.key_press(egui::Key::Escape);
                h.run();
            }
            h.state_mut().form.trigger.search = "no matching trigger 92834583".into();
            h.run();
            snapshot(&mut h, &format!("{lang}-{}-empty-search", size[0]), size);
            h.state_mut().form.trigger.search.clear();
            h.state_mut().form.trigger.browser_open = false;
            h.run();
            for object in [false, true] {
                let state = h.state_mut();
                let tag = authoring::tags(state.editor.document().unwrap(), &state.form.selected)
                    [0]
                .clone();
                state.form.trigger.binding = Some(BindingPick {
                    tag,
                    object,
                    replace: false,
                });
                h.run();
                snapshot(
                    &mut h,
                    &format!("{lang}-{}-map-binding-{object}", size[0]),
                    size,
                );
                reveal_click(&mut h, crate::i18n::tr!(triggers.cancel_binding));
                assert!(h.state().form.trigger.binding.is_none());
            }
            h.state_mut().form.pick = Some(forms::Pick {
                key: "Actions".into(),
                row: Some(0),
                index: 2,
                kind: mission::schema::ParameterKind::Waypoint { letters: false },
            });
            h.run();
            snapshot(&mut h, &format!("{lang}-{}-parameter-pick", size[0]), size);
            reveal_click(&mut h, crate::i18n::tr!(mission.cancel_picking));
            assert!(h.state().form.pick.is_none());
            assert_eq!(bytes(&h), before);
            {
                let state = h.state_mut();
                state
                    .editor
                    .document_mut_for_test()
                    .unwrap()
                    .set_ini(
                        "Actions",
                        &state.form.selected,
                        Some(b"legacy,unsupported,raw".to_vec()),
                    )
                    .unwrap();
                state.editor.commit(&state.scene, "unsupported raw fixture");
                state.form.load(&state.editor);
                state.form.trigger.section = Some("Actions");
            }
            h.run();
            let raw_before = bytes(&h);
            snapshot(&mut h, &format!("{lang}-{}-raw-fallback", size[0]), size);
            assert_eq!(bytes(&h), raw_before);
            cleanup(h);
        }
    }
}

#[test]
fn empty_map_allows_template_import_and_graph_on_narrow_windows() {
    for (lang, language) in [
        ("zh", crate::i18n::Language::Chinese),
        ("en", crate::i18n::Language::English),
    ] {
        let _language = crate::i18n::enter(language);
        let size = [580., 700.];
        let mut h = workspace(size);
        {
            let state = h.state_mut();
            state.form.trigger.reuse.store.root = state.root.join("empty-audit-templates");
            authoring::delete(
                state.editor.document_mut_for_test().unwrap(),
                &state.form.selected,
            )
            .unwrap();
            state.editor.commit(&state.scene, "empty audit map");
            state.form.selected.clear();
            state.form.load(&state.editor);
        }
        h.run();
        let before = bytes(&h);
        h.get_by_label(crate::i18n::tr!(triggers.add_trigger_button));
        for (tab, page, field) in [
            (
                crate::i18n::tr!(triggers.reuse_templates),
                "empty-reuse",
                crate::i18n::tr!(triggers.template_name),
            ),
            (
                crate::i18n::tr!(triggers.reference_graph),
                "empty-graph",
                crate::i18n::tr!(triggers.search_reference_nodes),
            ),
        ] {
            reveal_click(&mut h, tab);
            let rect = h
                .get_by_role_and_label(egui::accesskit::Role::TextInput, field)
                .rect();
            assert!(rect.bottom() < size[1] - 20., "empty {page}: {rect:?}");
            snapshot(&mut h, &format!("{lang}-580-{page}"), size);
        }
        reveal_click(&mut h, crate::i18n::tr!(triggers.events));
        let rect = h
            .get_by_label(crate::i18n::tr!(triggers.add_trigger_button))
            .rect();
        h.state_mut().form.message =
            "Long status message that must not move controls while a pointer button is pressed"
                .into();
        h.run();
        assert_eq!(
            h.get_by_label(crate::i18n::tr!(triggers.add_trigger_button))
                .rect(),
            rect
        );
        assert_eq!(bytes(&h), before);
        cleanup(h);
    }
}

#[test]
fn classic_empty_map_keeps_new_available() {
    let mut h = workspace([580., 700.]);
    let state = h.state_mut();
    authoring::delete(
        state.editor.document_mut_for_test().unwrap(),
        &state.form.selected,
    )
    .unwrap();
    state.editor.commit(&state.scene, "empty trigger list");
    state.form.selected.clear();
    state.form.load(&state.editor);
    state.form.classic_layout = true;
    h.run();
    assert!(
        h.get_by_label(tr!(triggers.classic_split))
            .accesskit_node()
            .is_disabled()
    );
    click(&mut h, tr!(common.new));
    assert!(!h.state().form.selected.is_empty());
    assert!(
        !h.get_by_role_and_label(egui::accesskit::Role::TextInput, tr!(triggers.trigger_name))
            .accesskit_node()
            .is_disabled()
    );
    cleanup(h);
}

// The widget can be correctly positioned while the visible glyph is off-center.
#[cfg(feature = "ui-test-video")]
fn check_classic_icons(h: &mut Harness) {
    use egui::accesskit::Role;
    let image = h.render().unwrap();
    let check = |center: egui::Pos2| {
        let mut bounds = egui::Rect::NOTHING;
        // Exclude the border and any preceding text in a full-width combo.
        for y in center.y as u32 - 9..=center.y as u32 + 9 {
            for x in center.x as u32 - 8..=center.x as u32 + 10 {
                if image.get_pixel(x, y)[0] > 95 {
                    bounds.extend_with(egui::pos2(x as f32 + 0.5, y as f32 + 0.5));
                }
            }
        }
        assert!(bounds.is_positive(), "missing icon at {center:?}");
        let offset = (bounds.center() - center).abs();
        assert!(
            offset.x <= 1. && offset.y <= 1.,
            "icon at {center:?} shifted by {offset:?}"
        );
    };
    for node in h.query_all_by_role(Role::ComboBox) {
        check(node.rect().right_center() - egui::vec2(CONTROL_HEIGHT / 2., 0.));
    }
    for label in ["▲", "▼", "→"] {
        for node in h.query_all_by_role_and_label(Role::Button, label) {
            check(node.rect().center());
        }
    }
}

#[cfg(feature = "ui-test-video")]
fn check_classic_text(h: &mut Harness, search: Option<&str>) {
    use egui::accesskit::Role;
    let image = h.render().unwrap();
    // When a popup is open the other inputs are partially obscured.
    for node in h.query_all_by_role(Role::TextInput) {
        let label = node.accesskit_node().label().unwrap_or_default();
        if search.is_some_and(|name| name != label) {
            continue;
        }
        let r = node.rect().shrink(2.);
        let mut ink = egui::Rect::NOTHING;
        for y in r.top().round() as u32..r.bottom().round() as u32 {
            for x in r.left().round() as u32..r.right().round() as u32 {
                let [red, _, blue, _] = image.get_pixel(x, y).0;
                if red > 95 && red.abs_diff(blue) < 22 {
                    ink.extend_with(egui::pos2(x as f32 + 0.5, y as f32 + 0.5));
                }
            }
        }
        assert!(
            (ink.center().y - r.center().y).abs() <= 1.5,
            "{label}: text {ink:?} not centered in {r:?}"
        );
    }
}

#[test]
fn classic_layout_audit() {
    use egui::accesskit::Role;
    for (lang, language) in [
        ("zh", crate::i18n::Language::Chinese),
        ("en", crate::i18n::Language::English),
    ] {
        let _language = crate::i18n::enter(language);
        for size in [[580., 700.], [1280., 900.]] {
            let mut h = fixture(size);
            let state = h.state_mut();
            let doc = state.editor.document_mut_for_test().unwrap();
            let id = &state.form.selected;
            let header = doc.ini_text("Triggers", "AUDIT0000");
            doc.set_ini("Triggers", id, Some(header.into_bytes()))
                .unwrap();
            let events = [81, 13, 19].map(|code| mission::schema::row(true, code).unwrap());
            doc.set_ini(
                "Events",
                id,
                Some(mission::encode_list(&events).into_bytes()),
            )
            .unwrap();
            let mut rows = mission::decode_list(&doc.ini_text("Actions", id), false).unwrap();
            for (row, code) in rows.iter_mut().skip(1).zip([132, 129, 131, 54, 34, 33]) {
                *row = mission::schema::row(false, code).unwrap();
            }
            doc.set_ini(
                "Actions",
                id,
                Some(mission::encode_list(&rows).into_bytes()),
            )
            .unwrap();
            state.editor.commit(&state.scene, "classic fixture");
            state.form.load(&state.editor);
            state.form.classic_layout = true;
            let before = bytes(&h);
            h.run();
            let name = format!("{lang}-{}-classic", size[0]);
            snapshot(&mut h, &name, size);
            #[cfg(feature = "ui-test-video")]
            check_classic_icons(&mut h);
            #[cfg(feature = "ui-test-video")]
            check_classic_text(&mut h, None);
            for icon in ["▲", "▼"] {
                let arrow = h.get_by_role_and_label(Role::Button, icon).rect();
                assert!(arrow.width() >= CONTROL_HEIGHT - 0.5);
            }
            let field = h
                .get_by_role_and_label(Role::TextInput, tr!(triggers.trigger))
                .rect();
            let jump = h
                .query_all_by_role_and_label(Role::Button, "→")
                .map(|node| node.rect())
                .max_by(|a, b| a.top().total_cmp(&b.top()))
                .unwrap();
            assert!(jump.width() >= CONTROL_HEIGHT - 0.5);
            assert!(jump.bottom() + 2. < field.top());
            let current = tr!(triggers.classic_current);
            let search = tr!(common.search_field, arg0 = current);
            h.get_by_role_and_label(Role::ComboBox, current).click();
            h.run();
            snapshot(&mut h, &format!("{name}-popup"), size);
            #[cfg(feature = "ui-test-video")]
            check_classic_text(&mut h, Some(&search));
            let input = h.get_by_role_and_label(Role::TextInput, &search);
            assert!(input.is_focused());
            input.click();
            h.run();
            // Keep the mouse pointer out of the text pixels while typing.
            h.get_by_role_and_label(Role::ComboBox, current).hover();
            replace(&mut h, &search, "AUDIT0017");
            snapshot(&mut h, &format!("{name}-filtered"), size);
            #[cfg(feature = "ui-test-video")]
            check_classic_text(&mut h, Some(&search));
            h.key_press(egui::Key::Escape);
            h.run();
            h.get_by_role_and_label(Role::ComboBox, current).click();
            h.run();
            assert_eq!(
                h.get_by_role_and_label(Role::TextInput, &search)
                    .value()
                    .unwrap_or_default(),
                ""
            );
            h.key_press(egui::Key::Escape);
            h.run();
            h.state_mut().form.trigger.logic.selected[1] = 1;
            h.run();
            snapshot(&mut h, &format!("{name}-params"), size);
            #[cfg(feature = "ui-test-video")]
            check_classic_text(&mut h, None);
            assert_eq!(bytes(&h), before);
            if size[0] == 580. {
                let first = format!(
                    "[0] 53 {}",
                    crate::i18n::text(mission::schema::opcode(false, 53).unwrap().name)
                );
                h.get_by_role_and_label(Role::Button, &first)
                    .click_modifiers(egui::Modifiers::SHIFT);
                h.run();
                click(&mut h, "▼");
                let form = &h.state().form;
                assert_eq!(form.trigger.logic.checked[1], [1, 2].into_iter().collect());
                let moved = mission::decode_list(&form.draft["Actions"], false).unwrap();
                assert_eq!(&moved[1..=2], &rows[..=1]);
                click(&mut h, "▲");
                assert_eq!(bytes(&h), before);
            }
            cleanup(h);
        }
    }
}
