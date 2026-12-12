use super::*;

fn large_workspace(size: [f32; 2], grouped: bool) -> Harness {
    let mut h = workspace(size);
    let state = h.state_mut();
    let doc = state.editor.document_mut_for_test().unwrap();
    for index in 0..600 {
        let id = format!("MASS{index:04}");
        let name = if grouped {
            format!(
                "[阶段{:02}.进攻]增援任务{index:04}——长名称需要完整悬停显示",
                index / 50
            )
        } else {
            format!("增援任务{index:04}——长名称需要完整悬停显示")
        };
        doc.set_ini(
            "Triggers",
            &id,
            Some(format!("Neutral,<none>,{name},0,1,1,1,0").into_bytes()),
        )
        .unwrap();
        doc.set_ini("Events", &id, Some(b"0".to_vec())).unwrap();
        doc.set_ini("Actions", &id, Some(b"0".to_vec())).unwrap();
    }
    if !grouped {
        state.form.selected = "MASS0000".into();
    }
    state.editor.commit(&state.scene, "600 triggers");
    state.form.load(&state.editor);
    h
}

fn visible_triggers(h: &Harness) -> usize {
    h.query_all_by_role(egui::accesskit::Role::Button)
        .filter(|node| {
            node.accesskit_node()
                .label()
                .is_some_and(|label| label.starts_with("选择触发器 "))
        })
        .count()
}

fn save_browser(h: &mut Harness, name: &str) {
    #[cfg(feature = "ui-test-video")]
    {
        h.render()
            .unwrap()
            .save(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("../../target/trigger-workspace/{name}.png")),
            )
            .unwrap();
    }
    #[cfg(not(feature = "ui-test-video"))]
    let _ = (h, name);
}

#[test]
fn hundreds_of_grouped_triggers_start_with_an_overview_and_search_reveals_matches() {
    let mut h = large_workspace([1280., 900.], true);
    h.run();
    let before = bytes(&h);
    assert_eq!(
        visible_triggers(&h),
        1,
        "large maps start with folded groups"
    );
    assert!(h.get_by_label("切换触发器分组 阶段00").rect().height() >= CONTROL_HEIGHT);
    save_browser(&mut h, "large-list-grouped");
    replace(&mut h, "搜索触发器", "增援任务0599");
    let target = h.get_by_label("选择触发器 MASS0599").rect();
    assert!(
        target.height() >= CONTROL_HEIGHT && target.bottom() < 820.,
        "{target:?}"
    );
    h.get_by_label("选择触发器 MASS0599").click();
    h.run();
    assert_eq!(h.state().form.selected, "MASS0599");
    click(&mut h, "定位当前");
    h.run();
    assert!(h.state().form.trigger.search.is_empty());
    assert!(
        visible_triggers(&h) < 20,
        "only viewport rows should be instantiated"
    );
    let current = h.get_by_label("选择触发器 MASS0599").rect();
    assert!(
        current.top() > 300. && current.bottom() < 820.,
        "{current:?}"
    );
    save_browser(&mut h, "large-list-reveal-current");
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn hundreds_of_flat_triggers_virtualize_and_keep_bulk_selection_across_filters() {
    let mut h = large_workspace([1280., 900.], false);
    h.run();
    let before = bytes(&h);
    assert!(visible_triggers(&h) > 3 && visible_triggers(&h) < 20);
    let first = h.get_by_label("选择触发器 MASS0000").rect();
    assert!(
        first.top() < 450.,
        "toolbar must leave room for records: {first:?}"
    );
    let width = first.width();
    assert!(width > 290., "readable default list: {width}");
    save_browser(&mut h, "large-list-flat");
    h.get_by_label("多选").click();
    h.run();
    click(&mut h, "全选当前筛选");
    assert_eq!(h.state().form.trigger.organizer.selected.len(), 601);
    replace(&mut h, "搜索触发器", "增援任务0599");
    assert_eq!(visible_triggers(&h), 1);
    assert_eq!(h.state().form.trigger.organizer.selected.len(), 601);
    click(&mut h, "清除选择");
    h.get_by_label("批量选择触发器 MASS0599").click();
    h.run();
    click(&mut h, "定位当前");
    assert_eq!(h.state().form.trigger.organizer.selected.len(), 1);
    assert!(
        h.state()
            .form
            .trigger
            .organizer
            .selected
            .contains("MASS0599")
    );
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn hundreds_of_triggers_support_group_modes_without_changing_map_data() {
    let mut h = large_workspace([1280., 900.], true);
    h.run();
    let before = bytes(&h);
    click(&mut h, "分组");
    click(&mut h, "展开全部分组");
    assert!(visible_triggers(&h) > 3 && visible_triggers(&h) < 20);
    replace(&mut h, "搜索触发器", "增援任务0599");
    assert_eq!(visible_triggers(&h), 1);
    replace(&mut h, "搜索触发器", "");
    h.key_press(egui::Key::Backspace);
    h.run();
    assert!(h.state().form.trigger.search.is_empty());
    assert!(
        visible_triggers(&h) > 3,
        "clearing a filter preserves expanded groups"
    );
    click(&mut h, "分组");
    click(&mut h, "收起全部分组");
    assert_eq!(visible_triggers(&h), 1);
    click(&mut h, "分组");
    h.get_by_label("平铺所有触发器").click();
    h.run();
    assert_eq!(h.query_all_by_label_contains("切换触发器分组 ").count(), 0);
    assert!(visible_triggers(&h) > 3 && visible_triggers(&h) < 20);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn hundreds_of_triggers_narrow_browser_returns_to_detail_after_selection() {
    let mut h = large_workspace([580., 700.], true);
    h.run();
    let before = bytes(&h);
    h.get_by_label("触发器列表与新建").click();
    h.run();
    replace(&mut h, "搜索触发器", "增援任务0599");
    let target = h.get_by_label("选择触发器 MASS0599").rect();
    assert!(
        target.bottom() < 640. && target.height() >= CONTROL_HEIGHT,
        "{target:?}"
    );
    save_browser(&mut h, "large-list-narrow");
    h.get_by_label("选择触发器 MASS0599").click();
    h.run();
    assert_eq!(h.state().form.selected, "MASS0599");
    assert!(!h.state().form.trigger.browser_open);
    assert!(h.get_by_label("触发器名称").rect().bottom() < 640.);
    save_browser(&mut h, "large-list-narrow-detail");
    h.get_by_label("触发器列表与新建").click();
    h.run();
    h.get_by_label("选择触发器 MASS0599").click();
    h.run();
    assert!(
        !h.state().form.trigger.browser_open,
        "choosing the current trigger also returns to details"
    );
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn hundreds_of_triggers_resize_list_without_squeezing_detail_or_mutating_map() {
    let mut h = large_workspace([1280., 900.], false);
    h.run();
    let before = bytes(&h);
    let rect = h.get_by_label("调整触发器列表宽度").rect();
    let origin = rect.center();
    h.hover_at(origin);
    h.run();
    h.drag_at(origin);
    h.run();
    let target = origin + egui::vec2(100.0, 0.0);
    h.hover_at(target);
    h.run();
    h.drop_at(target);
    h.run();
    assert!(h.state().form.trigger.sidebar_width.unwrap() > 350.0);
    assert!(h.get_by_label("选择触发器 MASS0000").rect().width() > 350.0);
    assert!(h.get_by_label("触发器名称").rect().right() < 1240.);
    {
        let _language = crate::i18n::enter(crate::i18n::Language::English);
        h.state_mut().form.trigger.sidebar_width = Some(260.0);
        h.state_mut().form.trigger.owner = "Neutral".into();
        h.run();
        let divider = h.get_by_label("Resize trigger list").rect();
        for label in ["+ Create trigger", "Reveal current", "Filter •"] {
            let rect = h.get_by_label(label).rect();
            assert!(
                rect.right() <= divider.left(),
                "{label}: {rect:?} exceeds {divider:?}"
            );
            assert!(rect.height() >= CONTROL_HEIGHT, "{label}: {rect:?}");
        }
        assert!(h.get_by_label("Trigger name").rect().right() < 1240.);
        save_browser(&mut h, "large-list-english-min-width");
    }
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn browser_catalog_refreshes_after_pending_edits_cancel_undo_and_language_change() {
    let mut doc = ra2_map_document::test_support::document();
    let id = authoring::create(&mut doc, Template::TimedVictory).unwrap();
    doc.commit("seed");
    let report = Arc::new(AuditReport::default());
    let mut cache = browser::Catalog::default();
    let a = cache.get(&doc, &report);
    assert!(a[0].search.contains("宣告胜利"));
    assert!(Arc::ptr_eq(&a, &cache.get(&doc, &report)));
    doc.set_ini("Actions", &id, Some(b"0".to_vec())).unwrap();
    let pending = cache.get(&doc, &report);
    assert!(!Arc::ptr_eq(&a, &pending));
    assert!(!pending[0].search.contains("宣告胜利"));
    doc.cancel();
    assert!(cache.get(&doc, &report)[0].search.contains("宣告胜利"));
    doc.set_ini("Actions", &id, Some(b"0".to_vec())).unwrap();
    doc.commit("remove action");
    assert!(!cache.get(&doc, &report)[0].search.contains("宣告胜利"));
    doc.undo();
    assert!(cache.get(&doc, &report)[0].search.contains("宣告胜利"));
    {
        let _language = crate::i18n::enter(crate::i18n::Language::English);
        assert!(cache.get(&doc, &report)[0].label.contains("Enabled"));
    }
    assert!(cache.get(&doc, &report)[0].label.contains("已启用"));
    assert!(!Arc::ptr_eq(
        &cache.get(&doc, &report),
        &cache.get(&doc, &Arc::new(AuditReport::default()))
    ));
}
