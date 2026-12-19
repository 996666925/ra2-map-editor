//! The production page shell never reserves space for removed legacy chrome.
use super::*;
use egui_kittest::{Harness, kittest::Queryable as _};

struct LayoutState {
    show_map: bool,
    content: egui::Rect,
    outer: egui::Rect,
}

#[test]
fn resource_workbench_keeps_full_width_when_switching_pages() {
    for size in [[900., 600.], [1280., 800.]] {
        for ppp in [1., 1.25, 2.] {
            let mut harness = Harness::builder()
                .with_size(size)
                .with_pixels_per_point(ppp)
                .build_ui_state(
                    |ui, state: &mut LayoutState| {
                        // build_ui_state supplies a padded host; compare against
                        // that available area, not absolute window coordinates.
                        state.outer = ui.available_rect_before_wrap();
                        show_main_panel(ui, state.show_map, |ui| {
                            state.content = ui.available_rect_before_wrap();
                            ui.label(if state.show_map {
                                "Map"
                            } else {
                                "Resource workbench"
                            });
                        });
                    },
                    LayoutState {
                        show_map: false,
                        content: egui::Rect::NOTHING,
                        outer: egui::Rect::NOTHING,
                    },
                );
            for show_map in [false, true, false, true, false] {
                harness.state_mut().show_map = show_map;
                harness.run();
                harness.step();
                let rect = harness.state().content;
                let outer = harness.state().outer;
                let margin = if show_map { 0. } else { 16. };
                assert!((rect.left() - outer.left() - margin).abs() < 1., "{rect:?}");
                assert!(
                    (rect.width() - (outer.width() - 2. * margin)).abs() < 1.,
                    "{rect:?}"
                );
                harness.get_by_label(if show_map {
                    "Map"
                } else {
                    "Resource workbench"
                });
            }
        }
    }
}

#[test]
fn compact_menu_with_recoveries_and_updates_keeps_each_action_accessible() {
    use crate::editor_io::{RecoveryEntry, RecoveryMeta};
    use crate::i18n::{self, Language};
    for language in [Language::Chinese, Language::English] {
        let _language = i18n::enter(language);
        let (mut view, root) = crate::test_support::map_view();
        let mut scene = crate::test_support::terrain_scene();
        scene.source.name = format!("{}.map", "very-long-map-name".repeat(10));
        view.editor.attach(&scene);
        view.scene = Some(scene);
        view.editor.recoveries = (0..12)
            .map(|i| RecoveryEntry {
                path: root.join(i.to_string()),
                meta: RecoveryMeta {
                    version: 1,
                    name: i.to_string(),
                    directory: root.clone(),
                    target: None,
                    expected: None,
                    resource_profile: None,
                    reads_ares: None,
                },
            })
            .collect();
        let mut updater = crate::update::Updater::offline();
        let mut workspace = crate::workspace::Workspace::default();
        let mut agent_open = false;
        let mut show_map = true;
        let mut harness = Harness::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_accessibility_check(false)
            .with_size([900., 600.])
            .build_ui(|ui| {
                show_workbench_menu(
                    ui,
                    &mut show_map,
                    &mut view,
                    "D:/YR",
                    &mut workspace,
                    Some(&mut updater),
                    &mut agent_open,
                )
            });
        for width in [900., 1280.] {
            harness.set_size(egui::vec2(width, 600.));
            harness.run();
            let recover = tr!(map.recover, arg0 = 12);
            let mut previous = harness.get_by_label(tr!(workspace.map_editor)).rect();
            for label in [
                tr!(workspace.asset_preview),
                tr!(common.file),
                tr!(common.settings),
                tr!(common.mission_editor),
                tr!(common.extension_system),
                &recover,
                tr!(common.help),
                tr!(settings.check_updates),
                tr!(workspace.workspace),
                tr!(workspace.agent),
            ] {
                let rect = harness.get_by_label(label).rect();
                assert!(
                    rect.left() >= previous.right()
                        && rect.right() <= width
                        && rect.height() <= 28.
                        && (rect.center().y - previous.center().y).abs() < 1.,
                    "{language:?} {width} {label} {rect:?} after {previous:?}"
                );
                previous = rect;
            }
            harness.get_by_label(tr!(workspace.asset_preview)).click();
            harness.run();
            assert!(harness.query_by_label(tr!(common.file)).is_none());
            harness.get_by_label(tr!(workspace.map_editor)).click();
            harness.run();
            harness.get_by_label(tr!(common.file));
        }
        drop(harness);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}
