use super::*;

#[test]
fn whole_map_mode_uses_existing_workbench_panels_in_both_languages_and_compact_windows() {
    use egui_kittest::kittest::Queryable as _;
    let (mut view, ctx, _fixture, root) = setup(None);
    settle(&mut view, &ctx, None);
    let busy = std::cell::Cell::new(false);
    let canvas = std::cell::Cell::new(egui::Rect::NOTHING);
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_accessibility_check(false)
            .with_size([1280., 800.])
            .build_ui(|ui| {
                view.loading = busy.get();
                view.workbench.management.layer_pending = busy.get();
                egui::Panel::left("tool-library")
                    .default_size(240.)
                    .show(ui, |ui| view.toolbox(ui));
                egui::Panel::right("property-inspector")
                    .default_size(220.)
                    .show(ui, |ui| view.inspector(ui));
                egui::CentralPanel::default().show(ui, |ui| view.canvas_inner(ui, None));
                canvas.set(view.workbench.canvas_rect.unwrap());
            });
        for size in [[1280., 800.], [900., 600.]] {
            harness.set_size(size.into());
            harness.run();
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
            let finish = harness.get_by_label(tr!(map.finish_return_editing)).rect();
            assert!(
                bounds.contains_rect(finish),
                "{language:?}: action outside main viewport: {finish:?}"
            );
            assert!(
                harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("map-management")))
                    .is_none()
            );
            harness.get_by_label("imported.yrm");
            let idle_canvas = canvas.get();
            busy.set(true);
            harness.run_steps(4);
            assert_eq!(
                canvas.get(),
                idle_canvas,
                "background loading must not move the main canvas during a drag"
            );
            busy.set(false);
            harness.run();
        }
        drop(harness);
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
