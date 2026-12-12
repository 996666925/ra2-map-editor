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
