use super::*;
use egui_kittest::kittest::NodeT as _;

#[derive(Default)]
struct SettingsStorage(BTreeMap<String, String>);

impl eframe::Storage for SettingsStorage {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.into(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }
    fn flush(&mut self) {}
}

#[test]
fn playtest_settings_survive_restart_and_map_loading() {
    let (mut editor, _ctx, _root) = crate::test_support::editor();
    editor.executable = r"D:\游戏\vera20k.exe".into();
    editor.play_options = PlayOptions {
        display: Some(r"\\.\DISPLAY2".into()),
        full_screen: true,
        zoom: 200,
        mission: true,
        observer: true,
        ai_bot: r"D:\机器人\rush.wasm".into(),
        mission_difficulty: 2,
        side: 9,
        color: 4,
        start: 3,
        ai: 5,
        ai_side: 2,
        difficulty: 0,
        credits: 25000,
        speed: vera20k_core::sim::game_options::GAME_SPEED_90_TPS,
        units: 10,
        tech: 8,
        superweapons: false,
        crates: true,
        short_game: false,
        seed: 42,
    };
    let mut storage = SettingsStorage::default();
    editor.save_playtest_settings(&mut storage);

    let (mut reopened, _ctx, _root) = crate::test_support::editor();
    reopened.restore_playtest_settings(&storage);
    reopened.attach(&crate::test_support::terrain_scene());
    assert_eq!(reopened.executable, editor.executable);
    assert_eq!(reopened.play_options, editor.play_options);
}

#[test]
fn playtest_settings_accept_missing_fields_and_ignore_broken_storage() {
    let (mut editor, _ctx, _root) = crate::test_support::editor();
    let mut storage = SettingsStorage::default();
    editor.restore_playtest_settings(&storage);
    assert_eq!(editor.play_options, PlayOptions::default());
    // Older settings can omit fields added in future versions.
    storage.0.insert(
        "playtest-settings".into(),
        r#"(executable:"D:/game/vera20k.exe",options:(speed:6))"#.into(),
    );
    editor.restore_playtest_settings(&storage);
    assert_eq!(editor.executable, "D:/game/vera20k.exe");
    assert_eq!(
        editor.play_options,
        PlayOptions {
            speed: 6,
            ..Default::default()
        }
    );
    storage
        .0
        .insert("playtest-settings".into(), "broken settings".into());
    editor.restore_playtest_settings(&storage);
    assert_eq!(editor.play_options.speed, 6);
}

fn setup(ctx: &egui::Context) {
    crate::ui_theme::install(ctx);
    ctx.add_font_provider(Arc::new(
        egui_system_font_provider::SystemFontProvider::new(),
    ));
}

fn monitor(index: usize, size: [u32; 2]) -> PlayDisplay {
    PlayDisplay {
        id: format!(r"\\.\DISPLAY{index}"),
        label: format!("显示器 {index} · {} × {}", size[0], size[1]),
        size,
        primary: index == 1,
    }
}

#[test]
fn display_selector_is_hidden_without_multiple_monitors() {
    use egui_kittest::kittest::Queryable as _;
    let (mut editor, _ctx, _root) = crate::test_support::editor();
    for count in 0..=1 {
        editor.play_displays = (0..count).map(|i| monitor(i + 1, [1920, 1080])).collect();
        let harness = crate::test_support::harness()
            .with_context_setup(setup)
            // Existing playtest controls do not all have accessible names.
            .with_accessibility_check(false)
            .with_size([640., 1000.])
            .build_ui(|ui| editor.playtest_controls(ui));
        assert!(harness.query_by_label("显示器").is_none());
        harness.get_by_label("全屏");
        harness.get_by_role_and_label(egui::accesskit::Role::ComboBox, "游戏内分辨率");
    }
}

#[test]
fn resolution_list_matches_the_game_in_both_window_modes() {
    use egui_kittest::kittest::Queryable as _;
    for full_screen in [false, true] {
        let (mut editor, _ctx, _root) = crate::test_support::editor();
        editor.play_options.full_screen = full_screen;
        editor.play_displays = vec![monitor(1, [2560, 1600])];
        let mut harness = egui_kittest::Harness::<Editor>::builder()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([640., 1000.])
            .build_ui_state(|ui, editor| editor.playtest_controls(ui), editor);
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "游戏内分辨率")
            .click();
        harness.run();
        for label in [
            "自动（1280 × 800）",
            "2560 × 1600",
            "1706 × 1066",
            "1280 × 800",
            "1024 × 640",
            "853 × 533",
        ] {
            harness.get_by_label(label);
        }
        harness.get_by_label("853 × 533").scroll_to_me();
        harness.run();
        harness.get_by_label("853 × 533").click();
        harness.run();
        assert_eq!(harness.state().play_options.zoom, 300);
        harness.get_by_label("全屏").click();
        harness.run();
        assert_eq!(harness.state().play_options.zoom, 300);
    }
}

#[test]
fn both_playtest_modes_can_select_a_monitor_and_return_to_auto() {
    use egui_kittest::kittest::Queryable as _;
    for mission in [false, true] {
        let (mut editor, _ctx, _root) = crate::test_support::editor();
        editor.play_options.mission = mission;
        editor.play_displays = vec![monitor(1, [1920, 1080]), monitor(2, [2560, 1440])];
        let mut harness = egui_kittest::Harness::<Editor>::builder()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([640., 1000.])
            .build_ui_state(|ui, editor| editor.playtest_controls(ui), editor);
        assert_eq!(harness.state().play_options.zoom, 100);
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "游戏内分辨率")
            .click();
        harness.run();
        harness.get_by_label("自动（1920 × 1080）").scroll_to_me();
        harness.run();
        harness.get_by_label("自动（1920 × 1080）").click();
        harness.run();
        assert_eq!(harness.state().play_options.zoom, 0);
        assert!(!harness.state().play_options.full_screen);
        harness.get_by_label("全屏").click();
        harness.run();
        assert!(harness.state().play_options.full_screen);
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "游戏内分辨率")
            .click();
        harness.run();
        harness.get_by_label("1280 × 720").scroll_to_me();
        harness.run();
        harness.get_by_label("1280 × 720").click();
        harness.run();
        assert_eq!(harness.state().play_options.zoom, 150);
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "显示器")
            .click();
        harness.run();
        harness.get_by_label("显示器 2 · 2560 × 1440").click();
        harness.run();
        assert_eq!(
            harness.state().play_options.display.as_deref(),
            Some(r"\\.\DISPLAY2")
        );
        assert_eq!(harness.state().play_options.zoom, 150);
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "游戏内分辨率")
            .click();
        harness.run();
        harness.get_by_label("1706 × 960");
        harness.get_by_label("2560 × 1440").click();
        harness.run();
        assert_eq!(harness.state().play_options.zoom, 100);
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "显示器")
            .click();
        harness.run();
        harness.get_by_label("自动（跟随系统）").click();
        harness.run();
        assert_eq!(harness.state().play_options.display, None);
        harness.get_by_label("全屏").click();
        harness.run();
        assert!(!harness.state().play_options.full_screen);
    }
}

#[test]
fn all_offline_map_starts_are_available_for_direct_launch() {
    let bytes = crate::new_map::NewMapOptions {
        players: crate::new_map::MAX_PLAYERS,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut doc = MapDocument::new(crate::document::Baseline::parse(bytes.into(), &map).unwrap());
    assert_eq!(
        map_starts(&doc),
        (0..crate::new_map::MAX_PLAYERS).collect::<Vec<_>>()
    );
    assert_eq!(
        ra2_map_io::playtest::map_player_starts(&map),
        map_starts(&doc)
    );
    // Without the declaration, higher waypoints are ordinary mission points.
    doc.set_ini("Basic", "MaxPlayers", None).unwrap();
    assert_eq!(map_starts(&doc).len(), 8);
    let id = *doc
        .records()
        .iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == "8")
        .unwrap()
        .0;
    doc.set(Target::Record(id), None).unwrap();
    assert_eq!(map_starts(&doc).len(), 8);
}

#[test]
fn selectable_starts_follow_pending_waypoint_edits_and_history() {
    let bytes = crate::new_map::NewMapOptions {
        players: 4,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut doc = MapDocument::new(crate::document::Baseline::parse(bytes.into(), &map).unwrap());
    assert_eq!(map_starts(&doc), vec![0, 1, 2, 3]);
    let (&id, _) = doc
        .records()
        .iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == "1")
        .unwrap();
    doc.set(Target::Record(id), None).unwrap();
    doc.waypoint(7, [80, 80]).unwrap();
    doc.waypoint(8, [81, 80]).unwrap();
    doc.commit("edit starts");
    assert_eq!(map_starts(&doc), vec![0]);
    doc.undo();
    assert_eq!(map_starts(&doc), vec![0, 1, 2, 3]);
    doc.redo();
    assert_eq!(map_starts(&doc), vec![0]);
}

fn playtest_harness(players: u8, options: PlayOptions) -> egui_kittest::Harness<'static, Editor> {
    let (mut editor, _ctx, _root) = crate::test_support::editor();
    let bytes = crate::new_map::NewMapOptions {
        players,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    editor.session.document = Some(MapDocument::new(
        crate::document::Baseline::parse(bytes.into(), &map).unwrap(),
    ));
    editor.executable = std::env::current_exe().unwrap().display().to_string();
    editor.play_options = options;
    egui_kittest::Harness::<Editor>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([720., 1300.])
        .build_ui_state(|ui, editor| editor.playtest_controls(ui), editor)
}

#[test]
fn observer_ui_uses_two_starts_and_retains_player_choices() {
    use egui_kittest::kittest::Queryable as _;
    let mut harness = playtest_harness(
        2,
        PlayOptions {
            ai: 1,
            start: 1,
            side: 8,
            color: 4,
            ..Default::default()
        },
    );
    harness.get_by_label("旁观 AI 对战").click();
    harness.run();
    assert!(harness.state().play_options.observer);
    assert!(
        harness
            .get_by_label("启动试玩")
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label("旁观 AI 对战至少需要 2 个电脑。");
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "电脑数量")
        .click();
    harness.run();
    harness.get_by_label("2 个电脑").click();
    harness.run();
    assert_eq!(harness.state().play_options.ai, 2);
    assert!(
        !harness
            .get_by_label("启动试玩")
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label("旁观 AI 对战").click();
    harness.run();
    let options = &harness.state().play_options;
    assert_eq!((options.start, options.side, options.color), (1, 8, 4));
    // Do not silently discard a saved choice when a map/mode has fewer starts.
    assert_eq!(options.ai, 2);
    harness.get_by_label("当前地图最多容纳 1 个电脑，请减少电脑数量。");
    assert!(
        harness
            .get_by_label("启动试玩")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn dormant_bot_path_is_ignored_until_computer_seats_are_enabled() {
    use egui_kittest::kittest::Queryable as _;
    let mut harness = playtest_harness(
        2,
        PlayOptions {
            ai_bot: "missing-bot.wasm".into(),
            ..Default::default()
        },
    );
    assert!(
        !harness
            .get_by_label("启动试玩")
            .accesskit_node()
            .is_disabled()
    );
    harness.state_mut().play_options.ai = 1;
    harness.run();
    harness.get_by_label("AI Wasm 模块文件不存在。");
    assert!(
        harness
            .get_by_label("启动试玩")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        harness
            .query_by_label("AI Wasm 模块（留空使用原生 AI）")
            .is_none()
    );
    harness.state_mut().play_options.ai = 0;
    harness.run();
    assert_eq!(harness.state().play_options.ai_bot, "missing-bot.wasm");
    assert!(
        !harness
            .get_by_label("启动试玩")
            .accesskit_node()
            .is_disabled()
    );
}
