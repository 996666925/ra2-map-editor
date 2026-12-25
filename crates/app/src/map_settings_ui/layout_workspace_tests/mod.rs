//! Map interface workspace regressions and shared workspace harness.
use super::*;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
#[cfg(feature = "ui-test-video")]
use std::path::Path;
use std::path::PathBuf;

type WorkspaceHarness = egui_kittest::Harness<'static, Workspace>;

struct Workspace {
    form: MapSettingsUi,
    editor: Editor,
    scene: MapScene,
    root: PathBuf,
}

fn workspace(template: bool) -> WorkspaceHarness {
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    if template {
        // A real layout, including all five supported flow children. Unknown
        // fields and obsolete Value entries must survive unrelated UI edits.
        let sections: &[(&str, &[(&str, &str)])] = &[
            ("VeraUI", &[("Parts", "Card,Summary,Metrics")]),
            (
                "VeraUI.Card",
                &[
                    ("Type", "Button"),
                    ("Label", "部署增援"),
                    ("Hold", "TopLeft"),
                    ("X", "80"),
                    ("Y", "64"),
                    ("Width", "160"),
                    ("Height", "64"),
                    ("FutureField", "keep"),
                    ("Color", "9,8,7"),
                ],
            ),
            (
                "VeraUI.Summary",
                &[
                    ("Type", "Text"),
                    ("Label", "任务目标：守住基地"),
                    ("X", "80"),
                    ("Y", "160"),
                    ("Width", "250"),
                    ("Height", "24"),
                ],
            ),
            (
                "VeraUI.Metrics",
                &[
                    ("Type", "Row"),
                    ("X", "80"),
                    ("Y", "220"),
                    ("Width", "520"),
                    ("Gap", "12"),
                    ("Parts", "Badge,Progress,Entries,QuickAction,Counter"),
                ],
            ),
            (
                "VeraUI.Badge",
                &[
                    ("Type", "Image"),
                    ("Art", "UI_BADGE.SHP"),
                    ("Width", "48"),
                    ("Height", "48"),
                ],
            ),
            (
                "VeraUI.Progress",
                &[
                    ("Type", "Bar"),
                    ("Width", "120"),
                    ("Height", "16"),
                    ("Value", "LegacyFill"),
                ],
            ),
            (
                "VeraUI.Entries",
                &[
                    ("Type", "List"),
                    ("Width", "160"),
                    ("Height", "72"),
                    ("Value", "LegacyItems"),
                ],
            ),
            (
                "VeraUI.QuickAction",
                &[
                    ("Type", "Button"),
                    ("Label", "增援"),
                    ("Width", "110"),
                    ("Height", "24"),
                ],
            ),
            (
                "VeraUI.Counter",
                &[
                    ("Type", "Text"),
                    ("Value", "Power"),
                    ("Width", "100"),
                    ("Height", "24"),
                ],
            ),
        ];
        let doc = editor.document_mut_for_test().unwrap();
        for &(section, fields) in sections {
            for &(key, value) in fields {
                doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
                    .unwrap();
            }
        }
    }
    // Start from a saved baseline, rather than hiding fixture edits in the
    // history whose transaction boundaries these tests are checking.
    let bytes = editor.document().unwrap().snapshot().bytes().unwrap();
    let map = ra2_map_io::editor_io::validate(&bytes).unwrap();
    let base = ra2_map_document::document::Baseline::parse(bytes.into(), &map).unwrap();
    editor.install_document_for_test(MapDocument::new(base));
    let mut form = MapSettingsUi::default();
    form.enter_layout_workspace(editor.document().unwrap());
    form.ui_layout.as_ref().unwrap().validate().unwrap();

    egui_kittest::Harness::<Workspace>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
            ctx.data_mut(|data| {
                data.insert_temp(egui::Id::unique("map-interface-preview-snap"), false);
            });
        })
        .with_accessibility_check(false)
        // Filtering changes panel/scrollbar layout over several animation frames.
        .with_max_steps(16)
        .with_size([1280., 800.])
        .build_ui_state(
            |ui, state| {
                let Workspace {
                    form,
                    editor,
                    scene,
                    ..
                } = state;
                // Match the application: inspector before canvas, actual panel
                // frames, and no columns pretending to be docking panels.
                egui::Panel::top("workspace-test-actions")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 6)))
                    .show(ui, |ui| form.show_layout_toolbar(ui, editor));
                egui::Panel::left("workspace-test-hierarchy")
                    .default_size(260.)
                    .min_size(210.)
                    .max_size(320.)
                    .resizable(true)
                    .frame(crate::ui_theme::panel_frame())
                    .show(ui, |ui| {
                        form.show_layout_components(ui, Some(&scene.mission_resources))
                    });
                egui::Panel::right("workspace-test-inspector")
                    .default_size(300.)
                    .min_size(220.)
                    .max_size(350.)
                    .resizable(true)
                    .frame(crate::ui_theme::panel_frame())
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("map-interface-properties-scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                form.show_layout_properties(ui, Some(&scene.mission_resources))
                            });
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(crate::ui_theme::BACKGROUND))
                    .show(ui, |ui| {
                        let ctx = ui.ctx().clone();
                        form.show_layout_workspace(ui, &ctx, editor, scene);
                    });
            },
            Workspace {
                form,
                editor,
                scene,
                root,
            },
        )
}

fn doc(harness: &WorkspaceHarness) -> &MapDocument {
    harness.state().editor.document().unwrap()
}

fn bytes(harness: &WorkspaceHarness) -> Vec<u8> {
    doc(harness).snapshot().bytes().unwrap()
}

fn finish(harness: WorkspaceHarness) {
    let state = harness.into_state();
    let root = state.root.clone();
    drop(state);
    std::fs::remove_dir_all(root).unwrap();
}

fn select(harness: &mut WorkspaceHarness, name: &str) {
    harness.get_by_label(&format!("选择组件 {name}")).click();
    harness.run();
}

fn toolbar(harness: &mut WorkspaceHarness, name: &str) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, name)
        .click();
    harness.run();
}

fn replace_input(harness: &mut WorkspaceHarness, label: &str, value: &str) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, label)
        .focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, label)
        .type_text(value);
    harness.run();
    assert!(harness.ctx.text_edit_focused());
}

fn blur(harness: &mut WorkspaceHarness) {
    harness.get_by_label("地图界面编辑").click();
    harness.run();
    assert!(!harness.ctx.text_edit_focused());
}

fn draft_number(harness: &WorkspaceHarness, key: &str) -> i32 {
    harness.state().form.ui_layout.as_ref().unwrap().parts[0]
        .fields
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .unwrap()
        .1
        .parse()
        .unwrap()
}

fn pointer(harness: &mut WorkspaceHarness, pos: egui::Pos2, pressed: bool) {
    harness.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
}

fn response_rect(harness: &WorkspaceHarness, id: egui::Id) -> egui::Rect {
    let rect = harness
        .ctx
        .read_response(id)
        .expect("canvas response must exist")
        .rect;
    assert!(
        rect.is_positive(),
        "canvas target must not be clipped: {rect:?}"
    );
    rect
}

fn assert_unknown_fields(doc: &MapDocument) {
    assert_eq!(doc.ini_text("VeraUI.Card", "FutureField"), "keep");
    assert_eq!(doc.ini_text("VeraUI.Card", "Color"), "9,8,7");
    assert_eq!(doc.ini_text("VeraUI.Progress", "Value"), "LegacyFill");
    assert_eq!(doc.ini_text("VeraUI.Entries", "Value"), "LegacyItems");
}

fn tree_rect(harness: &WorkspaceHarness, name: &str) -> egui::Rect {
    harness.get_by_label(&format!("选择组件 {name}")).rect()
}

fn drag_tree(harness: &mut WorkspaceHarness, name: &str, target: egui::Pos2) {
    let before = bytes(harness);
    let start = tree_rect(harness, name).center();
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    pointer(harness, start, true);
    for pos in [start + egui::vec2(10., 0.), target, target] {
        harness.event(egui::Event::PointerMoved(pos));
        harness.step();
        assert_eq!(
            bytes(harness),
            before,
            "tree drags must commit only on release"
        );
    }
    pointer(harness, target, false);
    harness.run();
}

fn art_choices(harness: &mut WorkspaceHarness, choices: Vec<(String, String)>) {
    let mut resources = ra2_map_assets::mission_resources::MissionResources::default();
    resources.choices.insert("UiArt".into(), choices);
    harness.state_mut().scene.mission_resources = std::sync::Arc::new(resources);
    harness.run();
}

fn open_art_picker(harness: &mut WorkspaceHarness) {
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "图像资源")
        .scroll_to_me();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "图像资源")
        .click();
    harness.run();
}

fn ui_art_fixture() -> ra2_map_assets::test_support::Fixture {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let mut palette = vec![0u8; 768];
    for (index, color) in [
        [0, 0, 0],
        [14, 30, 48],
        [42, 52, 60],
        [56, 42, 18],
        [60, 60, 60],
    ]
    .iter()
    .enumerate()
    {
        palette[index * 3..index * 3 + 3].copy_from_slice(color);
    }
    std::fs::write(fixture.0.join("sidebar.pal"), palette).unwrap();
    let mut shp = Vec::new();
    for value in [0u16, 96, 40, 2] {
        shp.extend(value.to_le_bytes());
    }
    shp.resize(56, 0);
    for frame in 0..2 {
        let start = 8 + frame * 24;
        shp[start + 4..start + 6].copy_from_slice(&96u16.to_le_bytes());
        shp[start + 6..start + 8].copy_from_slice(&40u16.to_le_bytes());
        let offset = shp.len() as u32;
        shp[start + 20..start + 24].copy_from_slice(&offset.to_le_bytes());
        for y in 0..40 {
            for x in 0..96 {
                shp.push(if x == 0 || x == 95 || y == 0 || y == 39 {
                    2
                } else if (x > 43 && x < 52) || (y > 16 && y < 24 && x > 34 && x < 62) {
                    4
                } else if frame == 0 {
                    1
                } else {
                    3
                });
            }
        }
    }
    std::fs::write(fixture.0.join("command_button.shp"), shp).unwrap();
    let mut cameo_palette = vec![0u8; 768];
    cameo_palette[3..6].copy_from_slice(&[48, 32, 12]);
    cameo_palette[12..15].copy_from_slice(&[60, 60, 60]);
    std::fs::write(fixture.0.join("cameo.pal"), cameo_palette).unwrap();
    let mut cameo = Vec::new();
    for value in [0u16, 60, 48, 1] {
        cameo.extend(value.to_le_bytes());
    }
    cameo.resize(32, 0);
    cameo[12..14].copy_from_slice(&60u16.to_le_bytes());
    cameo[14..16].copy_from_slice(&48u16.to_le_bytes());
    cameo[28..32].copy_from_slice(&32u32.to_le_bytes());
    for y in 0..48 {
        for x in 0..60 {
            cameo.push(if x == 0 || x == 59 || y == 0 || y == 47 {
                4
            } else {
                1
            });
        }
    }
    std::fs::write(fixture.0.join("adoguico.shp"), cameo).unwrap();
    for (name, color) in [
        ("faction_blue.pcx", [55u8, 130, 205]),
        ("faction_gold.pcx", [220, 165, 55]),
        ("faction_green.pcx", [65, 175, 125]),
        ("faction_red.pcx", [210, 85, 75]),
        ("faction_violet.pcx", [160, 100, 210]),
        ("faction_silver.pcx", [150, 170, 190]),
    ] {
        let mut rgb = Vec::new();
        for y in 0i32..96 {
            for x in 0i32..144 {
                let dx = x - 72;
                let dy = y - 48;
                rgb.extend(if dx.abs() + dy.abs() > 42 {
                    [255, 0, 255]
                } else if dx.abs() + dy.abs() > 36
                    || (dx.abs() < 5 && dy.abs() < 22)
                    || (dy.abs() < 5 && dx.abs() < 22)
                {
                    [235, 240, 245]
                } else {
                    color
                });
            }
        }
        let pcx = vera20k_core::assets::pcx_file::encode_direct_rgb(144, 96, &rgb).unwrap();
        std::fs::write(fixture.0.join(name), pcx).unwrap();
    }
    fixture
}

mod art_picker;
mod art_rendering;
mod canvas;
mod hierarchy;
mod history;
mod image_import;
mod properties;
mod saving;
mod workflow;
