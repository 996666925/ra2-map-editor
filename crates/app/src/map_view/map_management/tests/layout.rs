use super::*;

#[test]
fn selected_layer_caption_stays_visible_at_canvas_edges_and_clear_of_the_drag_hint() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let ctx = egui::Context::default();
    let mut layers = MapManagement::default();
    let name = format!("{}.yrm", "island-".repeat(16));
    layers
        .prepare(&doc(20, 20, 0, "TEMPERATE"), name.clone())
        .unwrap();
    let rect = egui::Rect::from_min_size(egui::pos2(81., 52.), egui::vec2(390., 152.));
    let world = layers.world_bounds();
    for corner in [
        rect.min - egui::vec2(100., 50.),
        rect.max - egui::vec2(2., 2.),
        rect.right_top() + egui::vec2(5., 0.),
    ] {
        let camera = crate::camera::MapCamera {
            center: world.min + (rect.center() - corner),
            zoom: 1.,
        };
        let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            layers.outline(ui.painter(), rect, &camera);
        });
        let mut title = None;
        let mut hint = None;
        for shape in &output.shapes {
            let egui::Shape::Text(t) = &shape.shape else {
                continue;
            };
            let bounds = egui::Rect::from_min_size(t.pos, t.galley.size());
            assert!(rect.contains_rect(bounds));
            if t.galley.text() == tr!(map.drag_whole_map_esc_right_click) {
                assert!(!t.galley.elided);
                hint = Some(bounds);
            } else if t.galley.text().ends_with(&name) {
                assert!(t.galley.text().starts_with("#1 "));
                assert!(t.galley.elided);
                title = Some(bounds);
            }
        }
        let hint = hint.expect("drag instructions");
        assert_eq!(title.is_some(), corner.x < rect.right());
        if let Some(title) = title {
            assert!(title.bottom() < hint.top());
        }
    }
}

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
