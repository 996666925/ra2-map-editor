use super::*;
use crate::i18n::{Language, enter};
use egui_kittest::kittest::Queryable as _;

fn fixture_scene() -> MapScene {
    let mut scene = crate::test_support::terrain_scene();
    let catalog = std::sync::Arc::make_mut(&mut scene.catalog);
    catalog
        .object_types
        .insert("Infantry".into(), vec!["GI_A".into(), "GI_B".into()]);
    catalog
        .object_types
        .insert("Units".into(), vec!["TANK_C".into()]);
    scene
}

fn form(scene: &MapScene) -> (MapSettingsUi, Editor, std::path::PathBuf) {
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(scene);
    let form = MapSettingsUi {
        open: true,
        tab: loadout::TAB,
        ..Default::default()
    };
    (form, editor, root)
}

fn panel_builder<State>() -> egui_kittest::HarnessBuilder<State> {
    egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_size([940., 800.])
}

fn harness(
    scene: &MapScene,
    form: MapSettingsUi,
    editor: Editor,
) -> egui_kittest::Harness<'_, (MapSettingsUi, Editor)> {
    panel_builder().build_ui_state(
        |ui, (form, editor): &mut (MapSettingsUi, Editor)| {
            form.show(ui.ctx(), editor, scene, false)
        },
        (form, editor),
    )
}

#[test]
fn loadout_cargo_changes_ship_and_role_in_one_history_step() {
    let scene = fixture_scene();
    let (form, editor, root) = form(&scene);
    let original = editor.document().unwrap().snapshot().bytes().unwrap();
    let mut h = harness(&scene, form, editor);
    h.run();
    assert_eq!(
        h.state().1.document().unwrap().snapshot().bytes().unwrap(),
        original
    );
    let value = |h: &egui_kittest::Harness<'_, (MapSettingsUi, Editor)>, key: &str| {
        h.state().1.document().unwrap().ini_text("General", key)
    };
    for label in ["2 架", "固定", "GI_A", "GI_A", "初始", "TANK_C"] {
        h.get_by_label(label).click();
        h.run();
    }
    assert_eq!(value(&h, "Dropship1FixedUnits"), "GI_A,GI_A");
    assert_eq!(value(&h, "Dropship1InitialUnits"), "TANK_C");
    h.get_by_label("1 号机 · 位置 3").click();
    h.run();
    h.get_by_label("移至 2 号机").click();
    h.run();
    assert_eq!(value(&h, "Dropship1InitialUnits"), "");
    assert_eq!(value(&h, "Dropship2InitialUnits"), "TANK_C");
    h.get_by_label("撤销").click();
    h.run();
    assert_eq!(value(&h, "Dropship1InitialUnits"), "TANK_C");
    assert_eq!(value(&h, "Dropship2InitialUnits"), "");
    for label in [
        "取消撤销",
        "1 架",
        "2 架",
        "2 号机 · 位置 1",
        "设为固定单位",
    ] {
        h.get_by_label(label).click();
        h.run();
    }
    assert_eq!(value(&h, "Dropship2FixedUnits"), "TANK_C");
    assert_eq!(value(&h, "Dropship2InitialUnits"), "");
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "投送方式")
        .click();
    h.run();
    h.get_by_label("触发动作 901").click();
    h.run();
    assert_eq!(value(&h, "DropshipDelivery"), "Trigger");
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn loadout_custom_units_respect_capacity_and_disabled_fleet() {
    let scene = fixture_scene();
    let (form, editor, root) = form(&scene);
    let mut h = harness(&scene, form, editor);
    let cargo = |h: &egui_kittest::Harness<'_, (MapSettingsUi, Editor)>| {
        h.state()
            .1
            .document()
            .unwrap()
            .ini_text("General", "Dropship1InitialUnits")
    };
    h.get_by_label("GI_A").click();
    h.run();
    assert_eq!(cargo(&h), "");
    h.get_by_label("1 架").click();
    h.run();
    h.get_by_label("名称或单位 ID").focus();
    h.run();
    h.get_by_label("名称或单位 ID").type_text("MOD_UNIT");
    h.run();
    for _ in 0..6 {
        h.get_by_label("添加 ID · MOD_UNIT").click();
        h.run();
    }
    let loaded = ["MOD_UNIT"; 5].join(",");
    assert_eq!(cargo(&h), loaded);
    for label in ["关闭", "1 号机 · 位置 1", "1 架"] {
        h.get_by_label(label).click();
        h.run();
        assert_eq!(cargo(&h), loaded);
    }
    h.get_by_label("1 号机 · 位置 1").click();
    h.run();
    h.get_by_label("移除").click();
    h.run();
    assert_eq!(cargo(&h), ["MOD_UNIT"; 4].join(","));
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn loadout_limits_move_with_units_and_do_not_change_vera_overrides() {
    let scene = fixture_scene();
    let (form, mut editor, root) = form(&scene);
    editor
        .edit_document(&scene, "test", |doc| {
            doc.set_ini(
                "Basic",
                "AllowableUnits",
                Some(b"GI_A,GI_B,TANK_C".to_vec()),
            )?;
            doc.set_ini("Basic", "AllowableUnitMaximums", Some(b"2,0".to_vec()))?;
            doc.set_ini("General", "DropshipAllowableUnits", Some(b"MOD".to_vec()))?;
            Ok(())
        })
        .unwrap();
    let mut h = harness(&scene, form, editor);
    for label in ["可购兵种", "下移 GI_B", "移除 GI_A"] {
        h.get_by_label(label).click();
        h.run();
    }
    let doc = h.state().1.document().unwrap();
    assert_eq!(doc.ini_text("Basic", "AllowableUnits"), "TANK_C,GI_B");
    assert_eq!(doc.ini_text("Basic", "AllowableUnitMaximums"), "-1,0");
    assert_eq!(doc.ini_text("General", "DropshipAllowableUnits"), "MOD");
    let name = "TANK_C 购买上限";
    h.get_by_label(name).click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_label(name).type_text("4");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(
        h.state()
            .1
            .document()
            .unwrap()
            .ini_text("Basic", "AllowableUnitMaximums"),
        "4,0"
    );
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn loadout_invalid_raw_input_can_be_discarded_without_losing_budget() {
    let scene = fixture_scene();
    let (form, editor, root) = form(&scene);
    let mut h = harness(&scene, form, editor);
    for label in ["资金与计时", "使用玩家资金", "原始值"] {
        h.get_by_label(label).click();
        h.run();
    }
    let field = "[Basic] StartingDropships";
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, field)
        .focus();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, field)
        .type_text("9");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.state().0.dirty());
    h.get_by_label("放弃未生效的修改").click();
    h.run();
    assert!(!h.state().0.dirty());
    assert!(h.state().0.message.is_empty());
    let doc = h.state().1.document().unwrap();
    assert_eq!(doc.ini_text("Basic", "StartingDropships"), "");
    assert_eq!(doc.ini_text("General", "DropshipMoney"), "-1");
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn loadout_page_fits_both_languages_and_keeps_all_five_slots_in_each_row() {
    let scene = fixture_scene();
    for language in [Language::Chinese, Language::English] {
        let _language = enter(language);
        let (form, editor, root) = form(&scene);
        let mut h = harness(&scene, form, editor);
        h.get_by_label(&tr!(settings.loadout_count, n = 3)).click();
        h.run();
        for width in [940., 600., 840.] {
            h.set_size(egui::vec2(width, 800.));
            h.run();
            let window = h
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                .unwrap();
            let rect = |slot: usize| {
                h.get_by_label(&tr!(settings.loadout_slot, ship = 1, slot = slot))
                    .rect()
            };
            assert!(
                rect(1).left() >= window.left()
                    && rect(5).right() <= window.right()
                    && rect(5).right() <= width,
                "{language:?} {width} {window:?} {:?}",
                rect(5)
            );
            assert!((rect(1).top() - rect(5).top()).abs() < 1.);
            let delivery = tr!(settings.dropship_delivery);
            let label = h
                .get_by_role_and_label(egui::accesskit::Role::Label, delivery)
                .rect();
            let picker = h
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, delivery)
                .rect();
            assert!(label.bottom() > picker.top() && label.top() < picker.bottom());
        }
        drop(h);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(feature = "ui-test-video")]
#[test]
#[ignore = "requires the local game and a map with editor resources"]
fn loadout_real_assets() {
    let directory = std::path::PathBuf::from(std::env::var_os("RA2_DIR").unwrap());
    let mut install = crate::assets::Install::open(&directory).unwrap();
    let path = std::env::var("RA2_MAP_UI_PROFILE_MAP").unwrap();
    let scene =
        crate::map::load_scene_interactive_controlled(&mut install, &path, &|| false).unwrap();
    let (form, mut editor, root) = form(&scene);
    editor
        .edit_document(&scene, "sample", |doc| {
            for (section, key, value) in [
                ("Basic", "StartingDropships", "3"),
                ("General", "Dropship1FixedUnits", "E1,e1"),
                ("General", "Dropship1InitialUnits", "MTNK,FV"),
                ("General", "Dropship2InitialUnits", "GGI,MTNK"),
                ("General", "Dropship3FixedUnits", "FV"),
                ("General", "DropshipDelivery", "Trigger"),
            ] {
                doc.set_ini(section, key, Some(value.as_bytes().to_vec()))?;
            }
            Ok(())
        })
        .unwrap();
    // Use the two stages of interactive loading. Compare the image area of
    // every occupied slot, independent of the catalog or translated labels.
    let staged = crate::map::load_scene_bytes_interactive_controlled(
        &mut install,
        &path,
        "loadout".into(),
        editor.document().unwrap().snapshot().bytes().unwrap(),
        std::time::Instant::now(),
        Profile::Normal,
        &|| false,
    )
    .unwrap();
    assert!(!staged.sprites.complete);
    let mut h = panel_builder().build_ui_state(
        |ui, (form, editor, scene): &mut (MapSettingsUi, Editor, MapScene)| {
            form.show(ui.ctx(), editor, scene, false)
        },
        (form, editor, staged),
    );
    h.run();
    let slots = [(1, 1), (1, 2), (1, 3), (1, 4), (2, 1), (2, 2), (3, 1)].map(|(ship, slot)| {
        h.get_by_label(&tr!(settings.loadout_slot, ship = ship, slot = slot))
            .rect()
            .center()
    });
    let first = h.render().unwrap();
    first.save("../../target/loadout-first-paint.png").unwrap();
    let scene = &mut h.state_mut().2;
    scene.sprites = install
        .complete_sprite_palette_controlled(&scene.catalog, &scene.sprites, &|| false)
        .unwrap();
    h.run();
    let complete = h.render().unwrap();
    for center in slots {
        let crop = |image: &image::RgbaImage| {
            image::imageops::crop_imm(image, center.x as u32 - 15, center.y as u32 - 21, 30, 28)
                .to_image()
        };
        let pixels = crop(&first);
        assert_eq!(pixels, crop(&complete), "sprite changed at {center:?}");
        assert!(
            pixels
                .pixels()
                .collect::<std::collections::HashSet<_>>()
                .len()
                > 10,
            "missing art at {center:?}"
        );
    }
    // A rules reload can publish an incomplete sprite library again.
    let full = h.state().2.sprites.clone();
    h.state_mut().2.sprites = Default::default();
    h.run();
    let pending = h.render().unwrap();
    for center in slots {
        let crop = |image: &image::RgbaImage| {
            image::imageops::crop_imm(image, center.x as u32 - 15, center.y as u32 - 21, 30, 28)
                .to_image()
        };
        assert_eq!(
            crop(&pending),
            crop(&complete),
            "lost cached cargo at {center:?}"
        );
    }
    h.state_mut().2.sprites = full;
    h.run();
    for (page, label) in [
        "预装部队",
        "可购兵种",
        "资金与计时",
        "界面与机型",
        "规则覆盖",
        "原始值",
    ]
    .iter()
    .enumerate()
    {
        h.get_by_label(label).click();
        h.run();
        h.render()
            .unwrap()
            .save(format!("../../target/loadout-real-{page}.png"))
            .unwrap();
    }
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}
