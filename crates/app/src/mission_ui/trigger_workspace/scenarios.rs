//! End-to-end authored graphs, disk round trips and engine runtime admission.
use super::*;
use ra2_map_document::{document::Baseline, source::SourceMap};
use vera20k_core::{
    map::map_file,
    rules::{rule_policy::RulePolicy, team_ai_ini::TeamAiIniRegistry},
    sim::{runtime::SimRuntime, scenario_session::ScenarioGameMode, world::Simulation},
};

fn click_visible(h: &mut Harness, label: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::Button, label)
        .scroll_to_me();
    h.run();
    click(h, label);
}
fn replace_visible(h: &mut Harness, label: &str, value: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, label)
        .scroll_to_me();
    h.run();
    replace(h, label, value);
}

fn spec(kind: Kind, name: &str) -> mission::inline::NewDefinition {
    mission::inline::NewDefinition {
        kind,
        name: name.into(),
        owner: "Neutral".into(),
        script: None,
        task_force: None,
        trigger: None,
        member_type: "E1".into(),
        member_count: 3,
        waypoint: 0,
    }
}
fn put_rows(doc: &mut MapDocument, id: &str, section: &str, rows: Vec<Vec<String>>) {
    doc.set_ini(section, id, Some(mission::encode_list(&rows).into_bytes()))
        .unwrap();
}
fn set_variable(doc: &mut MapDocument, id: &str, name: &str) -> String {
    put_rows(
        doc,
        id,
        "Actions",
        vec![mission::schema::row(false, 56).unwrap()],
    );
    mission::inline::create_and_bind(
        doc,
        &mission::inline::Slot {
            source_kind: Kind::Trigger,
            source_id: id.into(),
            field: "Actions".into(),
            row: Some(0),
            index: 2,
        },
        &spec(Kind::Variable, name),
    )
    .unwrap()
}
fn chain(doc: &mut MapDocument) -> (String, String, String) {
    let start = authoring::create(doc, Template::Empty).unwrap();
    let mut elapsed = mission::schema::row(true, 13).unwrap();
    elapsed[2] = "1".into();
    put_rows(doc, &start, "Events", vec![elapsed]);
    let first = set_variable(doc, &start, "链路第一步");
    let finish = authoring::create(doc, Template::Empty).unwrap();
    let mut condition = mission::schema::row(true, 36).unwrap();
    condition[2] = first.clone();
    put_rows(doc, &finish, "Events", vec![condition]);
    let second = set_variable(doc, &finish, "链路第二步");
    // Include the consumer in a portable outgoing graph, without changing its enable state.
    let mut rows = mission::decode_list(&doc.ini_text("Actions", &start), false).unwrap();
    let mut enable = mission::schema::row(false, 53).unwrap();
    enable[2] = finish;
    rows.push(enable);
    put_rows(doc, &start, "Actions", rows);
    (start, first, second)
}
fn run_chain(bytes: Vec<u8>, first: &str, second: &str) {
    let map = map_file::load_from_bytes(bytes).unwrap();
    let mut sim = Simulation::with_seed(71);
    // A real source map can fire its own team actions alongside the test chain.
    sim.attach_drivers(vera20k_core::sim_drivers());
    sim.install_session_mode(ScenarioGameMode::Skirmish);
    let teams = TeamAiIniRegistry::from_sources(
        &vera20k_core::rules::ini_parser::IniFile::empty(),
        &map.ini,
        RulePolicy::stock_multiplayer(),
    );
    sim.initialize_trigger_definitions(&map, &teams, None, None, None);
    sim.classify_map_triggers(vera20k_core::rules::ruleset::RuleSet::empty_for_test());
    assert!(
        !sim.trigger_runtime()
            .local_variable_is_set(first.parse().unwrap())
    );
    assert!(
        !sim.trigger_runtime()
            .local_variable_is_set(second.parse().unwrap())
    );
    let mut runtime = SimRuntime::from_simulation(sim);
    for _ in 0..96 {
        runtime.advance_frame_for_tooling(&[], 67).unwrap();
    }
    assert!(
        runtime
            .view()
            .simulation()
            .trigger_runtime()
            .local_variable_is_set(first.parse().unwrap()),
        "timer must set first local"
    );
    assert!(
        runtime
            .view()
            .simulation()
            .trigger_runtime()
            .local_variable_is_set(second.parse().unwrap()),
        "consumer must set second local"
    );
}
#[test]
fn authored_saved_and_imported_local_chain_executes_in_engine_runtime() {
    let mut source = ra2_map_document::test_support::document();
    let (root, first, second) = chain(&mut source);
    source.commit("author chain");
    let saved = source.snapshot().bytes().unwrap();
    run_chain(saved.clone(), &first, &second);
    let mut target = ra2_map_document::test_support::document();
    let before = target.snapshot().bytes().unwrap();
    let package = mission::portable::Package::export(&source, &root).unwrap();
    let mut options = mission::portable::Options::default();
    let initial = package.preview(&target, &options).unwrap();
    for reference in initial.requirements {
        options.remaps.insert(reference.clone(), reference.id);
    }
    let preview = package.preview(&target, &options).unwrap();
    let lookup = |id: &str| {
        preview
            .allocations
            .iter()
            .find(|a| a.kind == mission::portable::PortableKind::Variable && a.source == id)
            .unwrap()
            .target
            .clone()
    };
    let mapped_first = lookup(&first);
    let mapped_second = lookup(&second);
    package.import(&mut target, &options).unwrap();
    target.commit("import chain");
    let bytes = target.snapshot().bytes().unwrap();
    run_chain(bytes.clone(), &mapped_first, &mapped_second);
    let reopened = MapDocument::new(
        Baseline::parse(
            bytes.clone().into(),
            &map_file::load_from_bytes(bytes).unwrap(),
        )
        .unwrap(),
    );
    assert_eq!(mission::ids(&reopened, Kind::Trigger).len(), 2);
    target.undo();
    assert_eq!(target.snapshot().bytes().unwrap(), before);
}

#[test]
fn region_reinforcement_graph_survives_save_and_keeps_bindings_out_of_imports() {
    let bytes = ra2_map_document::new_map::NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut source = MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap());
    source.waypoint(0, [20, 20]).unwrap();
    let root = authoring::create(&mut source, Template::EnterCell).unwrap();
    put_rows(
        &mut source,
        &root,
        "Actions",
        vec![mission::schema::row(false, 7).unwrap()],
    );
    let team = mission::inline::create_and_bind(
        &mut source,
        &mission::inline::Slot {
            source_kind: Kind::Trigger,
            source_id: root.clone(),
            field: "Actions".into(),
            row: Some(0),
            index: 2,
        },
        &spec(Kind::Team, "区域增援"),
    )
    .unwrap();
    let tag = authoring::ensure_tag(&mut source, &root).unwrap();
    authoring::bind(&mut source, &tag, [20, 20], None, false).unwrap();
    authoring::bind(&mut source, &tag, [20, 21], None, false).unwrap();
    let bytes = source.snapshot().bytes().unwrap();
    let parsed = map_file::load_from_bytes(bytes.clone()).unwrap();
    let teams = TeamAiIniRegistry::from_sources(
        &vera20k_core::rules::ini_parser::IniFile::empty(),
        &parsed.ini,
        RulePolicy::stock_campaign(),
    );
    assert_eq!(teams.team_types.len(), 1);
    assert_eq!(teams.scripts.len(), 1);
    assert_eq!(teams.task_forces.len(), 1);
    let reopened = MapDocument::new(Baseline::parse(bytes.into(), &parsed).unwrap());
    assert_eq!(reopened.ini_text(&team, "Name"), "区域增援");
    assert_eq!(mission::ids(&reopened, Kind::CellTag).len(), 2);
    let package = mission::portable::Package::export(&reopened, &root).unwrap();
    let mut target = ra2_map_document::test_support::document();
    let mut options = mission::portable::Options::default();
    for reference in package.preview(&target, &options).unwrap().requirements {
        options.remaps.insert(reference.clone(), reference.id);
    }
    package.import(&mut target, &options).unwrap();
    assert!(mission::ids(&target, Kind::CellTag).is_empty());
    assert_eq!(mission::ids(&target, Kind::Team).len(), 1);
}

#[test]
#[ignore = "requires RA2_TRIGGER_SOURCE_MAP and RA2_TRIGGER_GAME_DIR; writes only to target/trigger-workspace"]
fn real_map_roundtrip_and_authored_chain_runtime() {
    let path =
        PathBuf::from(std::env::var_os("RA2_TRIGGER_SOURCE_MAP").expect("RA2_TRIGGER_SOURCE_MAP"));
    let original = std::fs::read(&path).unwrap();
    let (source, _) = SourceMap::parse(
        path.file_name().unwrap().to_string_lossy().into_owned(),
        path.display().to_string(),
        original,
    )
    .unwrap();
    let mut doc = MapDocument::new(source.edit_base.unwrap());
    let original_records = doc.records().clone();
    let (_, first, second) = chain(&mut doc);
    let bytes = doc.snapshot().bytes().unwrap();
    assert_eq!(doc.records(), original_records);
    let output = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/trigger-workspace/real-map-chain.map");
    std::fs::write(&output, &bytes).unwrap();
    run_chain(bytes, &first, &second);
    let retail =
        PathBuf::from(std::env::var_os("RA2_TRIGGER_GAME_DIR").expect("RA2_TRIGGER_GAME_DIR"));
    let mut loaded =
        vera20k_core::headless_scenario::load(&retail, output.to_str().unwrap(), 71).unwrap();
    for _ in 0..96 {
        loaded.runtime.advance_frame_for_tooling(&[], 67).unwrap();
    }
    assert!(
        loaded
            .sim()
            .trigger_runtime()
            .local_variable_is_set(first.parse().unwrap()),
        "retail-resource runtime must execute timer action"
    );
    assert!(
        loaded
            .sim()
            .trigger_runtime()
            .local_variable_is_set(second.parse().unwrap()),
        "retail-resource runtime must execute dependent trigger"
    );
    eprintln!("retail-resource scenario passed: {}", output.display());
}

#[test]
fn single_color_is_persistent_metadata_and_can_be_cleared_or_undone() {
    let mut h = workspace([1280., 900.]);
    h.run();
    let id = h.state().form.selected.clone();
    let before = bytes(&h);
    let trigger = h
        .state()
        .editor
        .document()
        .unwrap()
        .ini_text("Triggers", &id);
    click(&mut h, "设置与诊断");
    h.get_by_label("颜色标记").click();
    h.run();
    click(&mut h, "红色");
    let doc = h.state().editor.document().unwrap();
    assert_eq!(
        mission::markers::color(doc, &id),
        Some(mission::markers::MarkerColor::Red)
    );
    assert_eq!(doc.ini_text("Triggers", &id), trigger);
    let saved = bytes(&h);
    let map = map_file::load_from_bytes(saved.clone()).unwrap();
    let reopened = MapDocument::new(Baseline::parse(saved.into(), &map).unwrap());
    assert_eq!(
        mission::markers::color(&reopened, &id),
        Some(mission::markers::MarkerColor::Red)
    );
    #[cfg(feature = "ui-test-video")]
    h.render()
        .unwrap()
        .save(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/trigger-workspace/phase3-colors.png"),
        )
        .unwrap();
    click(&mut h, "清除颜色标记");
    assert_eq!(
        mission::markers::color(h.state().editor.document().unwrap(), &id),
        None
    );
    let state = h.state_mut();
    state.editor.history(false, &state.scene);
    state.editor.history(false, &state.scene);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn batch_colors_use_the_full_selection_and_one_undo() {
    let mut h = workspace([1280., 900.]);
    let first = h.state().form.selected.clone();
    let second;
    {
        let state = h.state_mut();
        second = authoring::create(
            state.editor.document_mut_for_test().unwrap(),
            Template::Empty,
        )
        .unwrap();
        state.editor.commit(&state.scene, "second");
        state.form.load(&state.editor);
    }
    h.run();
    let before = bytes(&h);
    h.get_by_label("多选").click();
    h.run();
    h.get_by_label(&format!("批量选择触发器 {first}")).click();
    h.run();
    h.get_by_label(&format!("批量选择触发器 {second}")).click();
    h.run();
    click(&mut h, "批量修改");
    h.get_by_label("批量颜色标记").click();
    h.run();
    click(&mut h, "绿色");
    let doc = h.state().editor.document().unwrap();
    for id in [first, second] {
        assert_eq!(
            mission::markers::color(doc, &id),
            Some(mission::markers::MarkerColor::Green)
        );
    }
    let state = h.state_mut();
    state.editor.history(false, &state.scene);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn difficulty_mapping_requires_review_and_edits_invalidate_confirmation() {
    difficulty_mapping_flow([1280., 900.]);
}

#[test]
fn narrow_difficulty_mapping_can_be_reviewed_and_applied() {
    difficulty_mapping_flow([580., 700.]);
}

fn difficulty_mapping_flow(size: [f32; 2]) {
    let mut h = workspace(size);
    select_action(&mut h, 28);
    let root = h.state().form.selected.clone();
    {
        let state = h.state_mut();
        let mut row = mission::schema::row(false, 28).unwrap();
        row[2] = "7".into();
        put_rows(
            state.editor.document_mut_for_test().unwrap(),
            &root,
            "Actions",
            vec![row],
        );
        state.editor.commit(&state.scene, "global");
        state.form.load(&state.editor);
    }
    Arc::make_mut(&mut h.state_mut().scene.catalog).installation_global_names =
        [(7, "Hard".into()), (8, "Normal".into()), (9, "Easy".into())]
            .into_iter()
            .collect();
    h.run();
    let before = bytes(&h);
    click(&mut h, "复制与难度");
    h.get_by_label("显式迁移难度全局变量").scroll_to_me();
    h.run();
    h.get_by_label("显式迁移难度全局变量").click();
    h.run();
    click_visible(&mut h, "添加变量映射");
    replace_visible(&mut h, "源全局变量 1", "7");
    replace_visible(&mut h, "目标全局变量 1", "8");
    click_visible(&mut h, "预览变量迁移");
    assert_eq!(bytes(&h), before);
    assert!(
        h.get_by_label("确认并创建迁移副本")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("已核对以上修改，仅应用到新难度副本")
        .scroll_to_me();
    h.run();
    h.get_by_label("已核对以上修改，仅应用到新难度副本").click();
    h.run();
    replace_visible(&mut h, "目标全局变量 1", "9");
    assert!(h.query_by_label("确认并创建迁移副本").is_none());
    click_visible(&mut h, "预览变量迁移");
    assert!(
        h.get_by_label("确认并创建迁移副本")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("已核对以上修改，仅应用到新难度副本")
        .scroll_to_me();
    h.run();
    h.get_by_label("已核对以上修改，仅应用到新难度副本").click();
    h.run();
    #[cfg(feature = "ui-test-video")]
    h.render()
        .unwrap()
        .save(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(if size[0] < 800. {
                "../../target/trigger-workspace/phase3-difficulty-narrow.png"
            } else {
                "../../target/trigger-workspace/phase3-difficulty.png"
            }),
        )
        .unwrap();
    click_visible(&mut h, "确认并创建迁移副本");
    let doc = h.state().editor.document().unwrap();
    let copied = h.state().form.selected.clone();
    assert_ne!(copied, root, "{}", h.state().form.message);
    assert_eq!(
        mission::decode_list(&doc.ini_text("Actions", &root), false).unwrap()[0][2],
        "7"
    );
    assert_eq!(
        mission::decode_list(&doc.ini_text("Actions", &copied), false).unwrap()[0][2],
        "9"
    );
    let state = h.state_mut();
    state.editor.history(false, &state.scene);
    assert_eq!(bytes(&h), before);
    cleanup(h);
}

#[test]
fn marker_metadata_follows_copy_and_id_migration_and_is_removed_on_delete() {
    let mut doc = ra2_map_document::test_support::document();
    let root = authoring::create(&mut doc, Template::Empty).unwrap();
    let raw = b"Red,\xD6\xD0,opaque".to_vec();
    doc.set_ini(mission::markers::SECTION, &root, Some(raw.clone()))
        .unwrap();
    let copy = authoring::duplicate(&mut doc, &root).unwrap();
    assert_eq!(
        doc.ini_value(mission::markers::SECTION, &copy),
        Some(raw.clone())
    );
    mission::graph::rename(&mut doc, Kind::Trigger, &copy, "RENAMED").unwrap();
    assert!(doc.ini_value(mission::markers::SECTION, &copy).is_none());
    assert_eq!(
        doc.ini_value(mission::markers::SECTION, "RENAMED"),
        Some(raw.clone())
    );
    authoring::delete(&mut doc, "RENAMED").unwrap();
    assert!(
        doc.ini_value(mission::markers::SECTION, "RENAMED")
            .is_none()
    );
    assert_eq!(doc.ini_value(mission::markers::SECTION, &root), Some(raw));
}

#[test]
fn map_local_names_do_not_certify_globals_and_whitespace_targets_require_declaration() {
    let mut h = workspace([1280., 900.]);
    select_action(&mut h, 28);
    {
        let state = h.state_mut();
        let mut row = mission::schema::row(false, 28).unwrap();
        row[2] = "0".into();
        put_rows(
            state.editor.document_mut_for_test().unwrap(),
            &state.form.selected,
            "Actions",
            vec![row],
        );
        state.editor.commit(&state.scene, "valid global operand");
        state.form.load(&state.editor);
    }
    Arc::make_mut(&mut h.state_mut().scene.catalog).rules =
        vera20k_core::rules::ini_parser::IniFile::from_str(
            "[E1]\nStrength=900\n[VariableNames]\n9=LocalFlag,0\n",
        );
    h.run();
    let before = bytes(&h);
    click(&mut h, "复制与难度");
    h.get_by_label("显式迁移难度全局变量").click();
    h.run();
    click_visible(&mut h, "添加变量映射");
    replace_visible(&mut h, "源全局变量 1", "0");
    replace_visible(&mut h, "目标全局变量 1", " 9 ");
    click_visible(&mut h, "预览变量迁移");
    h.get_by_label("请先核实未命名目标槽位的用途。");
    assert_eq!(bytes(&h), before);
    h.get_by_label("已核实此目标槽位在任务中的用途").click();
    h.run();
    click_visible(&mut h, "预览变量迁移");
    assert!(
        h.get_by_label("确认并创建迁移副本")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(bytes(&h), before);
    cleanup(h);
}
