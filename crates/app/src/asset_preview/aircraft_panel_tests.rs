// Aircraft-only workbench regressions. Shares fixtures from `object_preview::tests`.
// CPU/UI/worker coverage only; deliberately uses no GPU or global language setter.
use super::*;
use egui_kittest::kittest::NodeT as _;
use ra2_map_render::asset_preview3d::Style3d;

fn panel_fixture() -> (Fixture, Arc<Catalog>, PreviewSource) {
    let (fixture, _, source) = ui_fixture();
    let path = fixture.0.join("rulesmd.ini");
    let mut rules = std::fs::read_to_string(&path).unwrap().replace(
        "1=MISSINGAIR\n",
        "1=MISSINGAIR\n2=ROCKETAIR\n3=NOSHADOWAIR\n",
    );
    // Distinct Rules identities deliberately share the same valid ART/GLB asset.
    rules.push_str(
        "\n[ROCKETAIR]\nName=Rocket Aircraft\nImage=TESTAIR\nVoxel=yes\nLocomotor=Rocket\n\
         [NOSHADOWAIR]\nName=No Shadow Aircraft\nImage=TESTAIR\nVoxel=yes\nLocomotor=Fly\nNoShadow=yes\n",
    );
    std::fs::write(path, rules).unwrap();
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    for id in ["TESTAIR", "ROCKETAIR", "NOSHADOWAIR"] {
        assert_eq!(
            catalog.aircraft_appearance(id).unwrap().model_source,
            AircraftModelSource::Glb
        );
    }
    (fixture, catalog, source)
}

fn choose_aircraft(h: &mut Harness<'_, ObjectUi>, catalog: &Catalog, id: &str) {
    // Reuse the parent's localized display-name logic; Aircraft adds a source suffix.
    let label = format!("{} · {}", infantry_label(catalog, id), tr!(object_preview.glb));
    click(h, &label);
    assert_eq!(h.state().browser.mode.aircraft().unwrap().id, id);
    assert!(
        h.state().browser.error.is_none(),
        "{:?}",
        h.state().browser.error
    );
    assert!(h.state().browser.view3d.as_ref().unwrap().game.is_some());
}

fn open_aircraft(h: &mut Harness<'_, ObjectUi>, catalog: &Catalog, id: &str) {
    click(h, tr!(object_preview.aircraft_models));
    choose_aircraft(h, catalog, id);
    click(h, tr!(model.game_lighting));
    assert!(view3d::aircraft_game_active(
        h.state().browser.view3d.as_ref()
    ));
}

fn pose_values(h: &Harness<'_, ObjectUi>) -> (u16, u16, f32, f32, u8) {
    let p = &h.state().browser.mode.aircraft().unwrap().pose;
    (
        p.primary_facing,
        p.secondary_facing,
        p.pitch_degrees,
        p.roll_degrees,
        p.ground_slope,
    )
}

fn assert_default_pose(h: &Harness<'_, ObjectUi>) {
    let p = AircraftPoseSettings::default();
    assert_eq!(
        pose_values(h),
        (
            p.primary_facing,
            p.secondary_facing,
            p.pitch_degrees,
            p.roll_degrees,
            p.ground_slope
        )
    );
}

fn assert_labelled_number(h: &Harness<'_, ObjectUi>, label: &str, disabled: bool) {
    let node = h.get_by_role_and_label(egui::accesskit::Role::SpinButton, label);
    assert_eq!(node.accesskit_node().is_disabled(), disabled, "{label}");
    let label_rect = h
        .get(
            egui_kittest::kittest::By::new()
                .role(egui::accesskit::Role::Label)
                .value(label),
        )
        .rect();
    let max_label_height = h.ctx.global_style().text_styles[&egui::TextStyle::Body].size * 1.8;
    assert!(
        label_rect.height() <= max_label_height,
        "numeric label must stay on one line, not wrap vertically: {label}: {label_rect:?}"
    );

    assert!(
        node.accesskit_node().labelled_by().any(|label_node| {
            label_node.label().as_deref() == Some(label)
                || label_node.value().as_deref() == Some(label)
        }),
        "{label}: a name alone is not the required labelled_by relationship"
    );
}

fn edit_number(h: &mut Harness<'_, ObjectUi>, label: &str, text: &str) {
    assert_labelled_number(h, label, false);
    h.get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
        .scroll_to_me();
    h.run();
    let rect = h
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
        .rect();
    let canvas = h.state().browser.canvas_rect.unwrap();
    assert!(
        h.ctx.content_rect().contains_rect(rect),
        "{label}: {rect:?}"
    );
    assert!(
        rect.left() >= canvas.right() && rect.right() <= h.ctx.content_rect().right(),
        "{label} escaped the right inspector"
    );
    assert!(rect.left() >= canvas.right(), "{label} overlaps the canvas");
    h.get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
        .focus();
    h.run();
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
            .is_focused()
    );
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.key_press(egui::Key::Enter);
    h.run();
}

fn assert_canvas_budget(h: &Harness<'_, ObjectUi>) {
    let canvas = h.state().browser.canvas_rect.unwrap();
    assert!(h.ctx.content_rect().contains_rect(canvas), "{canvas:?}");
    assert!(canvas.height() >= h.ctx.content_rect().height() * 0.6, "{canvas:?}");
}

#[test]
fn aircraft_panel_is_first_open_right_inspector_and_scrollable_at_both_sizes_and_dpis() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let (_fixture, catalog, source) = panel_fixture();
        for size in [[800., 600.], [1100., 800.]] {
            for ppp in [1., 2.] {
                let mut h = object_harness(&source, &catalog, size, ppp);
                open_aircraft(&mut h, &catalog, "TESTAIR");
                assert!((h.ctx.pixels_per_point() - ppp).abs() < 0.001);
                assert_eq!(
                    h.get_all_by_label(tr!(object_preview.manual_aircraft_pose_inspection)).count(),
                    1,
                    "no duplicate sidebar controls"
                );
                h.get_by_label(tr!(object_preview.manual_aircraft_pose_inspection)).scroll_to_me();
                h.run();
                let header = h.get_by_label(tr!(object_preview.manual_aircraft_pose_inspection)).rect();
                let dependencies = h.get_by_label(tr!(model.model_dependencies)).rect();
                let canvas = h.state().browser.canvas_rect.unwrap();
                let back = h.get_by_label(tr!(common.resource_files)).rect();
                assert!(h.ctx.content_rect().contains_rect(header));
                assert!(header.left() >= canvas.right() && header.right() <= h.ctx.content_rect().right());
                assert!(
                    back.right() < header.left(),
                    "pose header must not be in the left list"
                );
                assert!(
                    header.bottom() <= dependencies.top(),
                    "Aircraft must be the first collapsing section"
                );
                assert!(header.left() >= canvas.right());
                assert_canvas_budget(&h);
                assert!(h.query_by_label(tr!(model.ground_unit_pose)).is_none());
                assert!(h.query_by_label(tr!(common.primary_facing)).is_none());
                // Existence before opening anything proves default expansion.
                for label in [
                    tr!(common.secondary_facing),
                    tr!(common.body_pitch_degrees),
                    tr!(common.body_roll_degrees),
                    tr!(object_preview.shadow_inspection_slope_id),
                ] {
                    assert_labelled_number(&h, label, false);
                }
                edit_number(&mut h, tr!(common.secondary_facing), "12345");
                edit_number(&mut h, tr!(common.body_pitch_degrees), "12.5");
                edit_number(&mut h, tr!(common.body_roll_degrees), "-8.5");
                edit_number(&mut h, tr!(object_preview.shadow_inspection_slope_id), "3");
                assert_eq!(pose_values(&h), (0, 12345, 12.5, -8.5, 3));
                assert_canvas_budget(&h);
                h.get_by_label(tr!(object_preview.reset_aircraft_pose)).scroll_to_me();
                h.run();
                let reset = h.get_by_label(tr!(object_preview.reset_aircraft_pose)).rect();
                let canvas = h.state().browser.canvas_rect.unwrap();
                assert!(h.ctx.content_rect().contains_rect(reset));
                assert!(reset.left() >= canvas.right() && reset.right() <= h.ctx.content_rect().right());
                assert!(reset.left() >= canvas.right() && reset.bottom() <= canvas.bottom());
                click(&mut h, tr!(object_preview.reset_aircraft_pose));
                assert_default_pose(&h);
                assert_canvas_budget(&h);
                // It is a real collapsing section, not a strong label imitating one.
                click(&mut h, tr!(object_preview.manual_aircraft_pose_inspection));
                assert!(h.query_by_label(tr!(common.secondary_facing)).is_none());
                click(&mut h, tr!(object_preview.manual_aircraft_pose_inspection));
                assert_labelled_number(&h, tr!(common.secondary_facing), false);
            }
        }
    }
}

#[test]
fn aircraft_panel_filters_fly_rocket_and_no_shadow_controls() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (_fixture, catalog, source) = panel_fixture();
    for (id, facing, absent, no_shadow) in [
        (
            "TESTAIR",
            tr!(common.secondary_facing),
            tr!(common.primary_facing),
            false,
        ),
        (
            "ROCKETAIR",
            tr!(common.primary_facing),
            tr!(common.secondary_facing),
            false,
        ),
        (
            "NOSHADOWAIR",
            tr!(common.secondary_facing),
            tr!(common.primary_facing),
            true,
        ),
    ] {
        let mut h = object_harness(&source, &catalog, [800., 600.], 2.);
        open_aircraft(&mut h, &catalog, id);
        assert!(
            h.query_by_label(absent).is_none(),
            "{id}: irrelevant facing leaked"
        );
        assert!(h.query_by_label(tr!(model.ground_unit_pose)).is_none());
        assert_labelled_number(&h, facing, false);
        assert_labelled_number(&h, tr!(common.body_pitch_degrees), false);
        if id == "ROCKETAIR" {
            assert!(h.query_by_label(tr!(common.body_roll_degrees)).is_none());
        } else {
            assert_labelled_number(&h, tr!(common.body_roll_degrees), false);
        }
        if no_shadow {
            assert!(h.query_by_label(tr!(object_preview.shadow_inspection_slope_id)).is_none());
            h.get_by_label(tr!(object_preview.rules_no_shadow_yes_aircraft_shadows))
                .scroll_to_me();
            h.run();
            assert!(
                h.ctx.content_rect().contains_rect(
                    h.get_by_label(tr!(object_preview.rules_no_shadow_yes_aircraft_shadows))
                        .rect()
                )
            );
            assert!(!h.state().browser.aircraft_frame_state().1);
        } else {
            assert_labelled_number(&h, tr!(object_preview.shadow_inspection_slope_id), false);
            edit_number(&mut h, tr!(object_preview.shadow_inspection_slope_id), "4");
            assert!(h.state().browser.aircraft_frame_state().1);
        }
        edit_number(&mut h, facing, "23456");
        edit_number(&mut h, tr!(common.body_pitch_degrees), "15");
        let pose = pose_values(&h);
        assert_eq!(if id == "ROCKETAIR" { pose.0 } else { pose.1 }, 23456);
        assert_eq!(pose.2, 15.);
        assert_canvas_budget(&h);
    }
}

#[test]
fn aircraft_panel_retries_keep_pose_but_different_rules_identity_resets_it() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (_fixture, catalog, source) = panel_fixture();
    let mut h = object_harness(&source, &catalog, [1100., 800.], 1.);
    open_aircraft(&mut h, &catalog, "TESTAIR");
    edit_number(&mut h, tr!(common.secondary_facing), "30000");
    edit_number(&mut h, tr!(common.body_pitch_degrees), "21");
    edit_number(&mut h, tr!(common.body_roll_degrees), "-13");
    edit_number(&mut h, tr!(object_preview.shadow_inspection_slope_id), "7");
    let saved = pose_values(&h);
    choose_aircraft(&mut h, &catalog, "TESTAIR");
    assert_eq!(pose_values(&h), saved, "same-ID retry must not reset pose");
    // Same model bytes/ART section, different Rules id: identity, not filename, resets.
    choose_aircraft(&mut h, &catalog, "ROCKETAIR");
    assert_default_pose(&h);
    click(&mut h, tr!(model.game_lighting));
    edit_number(&mut h, tr!(common.primary_facing), "4321");
    edit_number(&mut h, tr!(common.body_pitch_degrees), "-17");
    choose_aircraft(&mut h, &catalog, "TESTAIR");
    assert_default_pose(&h);
}

#[test]
fn aircraft_panel_restores_game_and_art_revokes_on_source_change_and_clears_hidden_ground() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (_fixture, catalog, source) = panel_fixture();
    let mut h = object_harness(&source, &catalog, [800., 600.], 2.);
    open_aircraft(&mut h, &catalog, "TESTAIR");
    edit_number(&mut h, tr!(common.secondary_facing), "24680");
    edit_number(&mut h, tr!(common.body_pitch_degrees), "11");
    edit_number(&mut h, tr!(common.body_roll_degrees), "-6");
    edit_number(&mut h, tr!(object_preview.shadow_inspection_slope_id), "5");
    let saved = pose_values(&h);
    click(&mut h, tr!(model.studio));
    assert!(
        h.state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .active_game()
            .is_some(),
        "Studio preserves loaded ART state"
    );
    // Regression: hidden ground controls must not keep affecting Aircraft Studio bounds/draws.
    h.state_mut()
        .browser
        .view3d
        .as_mut()
        .unwrap()
        .game
        .as_mut()
        .unwrap()
        .ground_enabled = true;
    h.run();
    assert!(
        !h.state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .ground_enabled
    );
    assert!(h.state().browser.aircraft_frame_state().0.is_none());
    for label in [
        tr!(common.secondary_facing),
        tr!(common.body_pitch_degrees),
        tr!(common.body_roll_degrees),
        tr!(object_preview.shadow_inspection_slope_id),
    ] {
        assert_labelled_number(&h, label, true);
    }
    assert!(h.query_by_label(tr!(model.ground_unit_pose)).is_none());
    click(&mut h, tr!(object_preview.apply_aircraft_pose));
    assert_eq!(
        h.state().browser.view3d.as_ref().unwrap().style,
        Style3d::Game
    );
    assert!(view3d::aircraft_game_active(
        h.state().browser.view3d.as_ref()
    ));
    assert_eq!(pose_values(&h), saved);
    // Raw GLB turns ART off; Apply must restore BOTH ART activation and Game style.
    click(&mut h, tr!(model.model_dependencies));
    click(&mut h, tr!(model.raw_glb));
    assert!(
        h.state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .active_game()
            .is_none()
    );
    assert_labelled_number(&h, tr!(common.secondary_facing), true);
    click(&mut h, tr!(object_preview.apply_aircraft_pose));
    assert!(view3d::aircraft_game_active(
        h.state().browser.view3d.as_ref()
    ));
    assert_eq!(
        h.state().browser.view3d.as_ref().unwrap().style,
        Style3d::Game
    );
    assert_eq!(pose_values(&h), saved);
    assert_canvas_budget(&h);
    click(&mut h, tr!(object_preview.reset_aircraft_pose));
    assert_default_pose(&h);
    // Revoke a pending same-ID decode too, not only an already displayed model.
    h.state_mut().browser.select_aircraft("TESTAIR");
    assert!(h.state().browser.request_id.is_some());
    let mut next_source = source.clone();
    next_source.revision = "aircraft-panel-new-source".into();
    h.state_mut().source = next_source.clone();
    h.state_mut()
        .browser
        .set_applied_objects(Some((next_source, catalog.clone())));
    let ctx = h.ctx.clone();
    finish(&mut h.state_mut().browser, &ctx);
    // Following the changed map starts a fresh mount from the UI frame.
    // Let that request begin, then drain the worker before waiting for repaint.
    h.run_steps(2);
    finish(&mut h.state_mut().browser, &ctx);
    h.run();
    let browser = &h.state().browser;
    assert!(browser.mode.aircraft().is_none());
    assert!(browser.view3d.is_none());
    assert!(browser.selection.is_none());
    assert!(browser.selection3d.is_none());
    assert!(browser.request_id.is_none());
    assert!(!browser.game_model_pending());
    assert!(h.query_by_label(tr!(object_preview.manual_aircraft_pose_inspection)).is_none());
    assert!(h.query_by_label(tr!(object_preview.apply_aircraft_pose)).is_none());
}

#[test]
fn aircraft_panel_cannot_mix_another_art_section_with_the_same_glb() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (fixture, catalog, source) = panel_fixture();
    let path = fixture.0.join("artmd.ini");
    let mut art = std::fs::read_to_string(&path).unwrap();
    art.push_str("\n[OtherAircraft]\nModel=aircraft.glb\nModelSize=1024\nVoxel=yes\n");
    std::fs::write(path, art).unwrap();
    let mut h = object_harness(&source, &catalog, [1100., 800.], 1.);
    open_aircraft(&mut h, &catalog, "TESTAIR");
    click(&mut h, tr!(model.model_dependencies));
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, tr!(model.art_section))
            .accesskit_node()
            .is_disabled()
    );
    let original = h.state().browser.view3d.as_ref().unwrap().scene.clone();
    let original_bounds = h.state().browser.view3d.as_ref().unwrap().bounds();
    h.state_mut().browser.options3d.art_section = "OtherAircraft".into();
    h.state_mut().browser.request_game_model();
    let ctx = h.ctx.clone();
    finish(&mut h.state_mut().browser, &ctx);
    assert!(
        Arc::ptr_eq(&original, &h.state().browser.view3d.as_ref().unwrap().scene),
        "a different ART section pointing to the same GLB must not replace Aircraft geometry"
    );
    assert_eq!(
        h.state().browser.view3d.as_ref().unwrap().bounds(),
        original_bounds
    );
    assert!(
        h.state().browser.error.is_some(),
        "binding mismatch must be explained"
    );
    // Returning to raw resources intentionally restores free ART inspection.
    click(&mut h, tr!(common.resource_files));
    h.state_mut().browser.open_name("aircraft.glb".into(), 0);
    finish(&mut h.state_mut().browser, &ctx);
    assert!(h.state().browser.mode.aircraft().is_none());
    h.state_mut().browser.options3d.art_section = "OtherAircraft".into();
    h.state_mut().browser.request_game_model();
    drain(&mut h.state_mut().browser, &ctx);
    assert_eq!(
        h.state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .scene
            .model
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .art_section,
        "OtherAircraft"
    );
    let other_scene = h.state().browser.view3d.as_ref().unwrap().scene.clone();
    click(&mut h, tr!(object_preview.aircraft_models));
    choose_aircraft(&mut h, &catalog, "TESTAIR");
    let bound_scene = h.state().browser.view3d.as_ref().unwrap().scene.clone();
    h.state_mut().browser.publish_game_model(other_scene);
    assert!(
        Arc::ptr_eq(
            &bound_scene,
            &h.state().browser.view3d.as_ref().unwrap().scene
        ),
        "publication must independently reject a mismatched ART response"
    );
    assert!(h.state().browser.error.is_some());
}

#[test]
fn aircraft_explicit_camera_actions_restore_native_view_without_forcing_style_switches() {
    use ra2_map_scene::preview_camera::Projection;
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (_fixture, catalog, source) = panel_fixture();
    let mut h = object_harness(&source, &catalog, [1100., 800.], 1.);
    open_aircraft(&mut h, &catalog, "TESTAIR");
    let basis = ra2_map_voxel::vxl_raster::body_draw_matrix(&Default::default());
    let expected = glam::Vec3::new(basis.x_axis.z, basis.y_axis.z, basis.z_axis.z).normalize();
    let assert_native = |h: &Harness<'_, ObjectUi>| {
        let camera = &h.state().browser.view3d.as_ref().unwrap().camera;
        let actual = glam::Vec3::new(
            camera.yaw.cos() * camera.pitch.cos(),
            camera.yaw.sin() * camera.pitch.cos(),
            camera.pitch.sin(),
        );
        assert!(
            actual.dot(expected) > 0.9999,
            "explicit restore must face the native plane"
        );
    };
    click(&mut h, tr!(model.studio));
    let view = h.state_mut().browser.view3d.as_mut().unwrap();
    view.camera.yaw = 0.12;
    view.camera.pitch = -0.34;
    view.camera.set_projection(Projection::Orthographic);
    click(&mut h, tr!(model.game_lighting));
    let camera = &h.state().browser.view3d.as_ref().unwrap().camera;
    assert_eq!(
        (camera.yaw, camera.pitch),
        (0.12, -0.34),
        "changing shading must not force an orbit reset"
    );
    click(&mut h, tr!(model.studio));
    click(&mut h, tr!(object_preview.apply_aircraft_pose));
    assert_native(&h);
    assert_eq!(
        h.state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .camera
            .projection(),
        Projection::Orthographic
    );
    // Explicit camera buttons work in Aircraft Studio without enabling pose.
    click(&mut h, tr!(model.studio));
    for label in [tr!(model.game_view), tr!(model.reset_camera)] {
        h.state_mut().browser.view3d.as_mut().unwrap().camera.yaw = 0.12;
        click(&mut h, label);
        assert_native(&h);
        assert_eq!(
            h.state().browser.view3d.as_ref().unwrap().style,
            Style3d::Studio
        );
        assert!(h.state().browser.aircraft_frame_state().0.is_none());
    }
    click(&mut h, tr!(model.model_dependencies));
    click(&mut h, tr!(model.raw_glb));
    h.state_mut().browser.view3d.as_mut().unwrap().camera.yaw = 0.12;
    click(&mut h, tr!(object_preview.apply_aircraft_pose));
    assert_native(&h);
    assert!(view3d::aircraft_game_active(
        h.state().browser.view3d.as_ref()
    ));
}


#[test]
fn task_tabs_keep_the_active_aircraft_and_return_to_files_in_one_click() {
    let (_fixture, catalog, source) = panel_fixture();
    let mut h = object_harness(&source, &catalog, [900., 600.], 1.);
    open_aircraft(&mut h, &catalog, "TESTAIR");
    let scene = h.state().browser.view3d.as_ref().unwrap().scene.clone();
    h.get_by_role_and_label(egui::accesskit::Role::Button, tr!(object_preview.aircraft_models)).click();
    h.run();
    assert_eq!(h.state().browser.mode.aircraft().unwrap().id, "TESTAIR");
    assert!(Arc::ptr_eq(&scene, &h.state().browser.view3d.as_ref().unwrap().scene));
    h.get_by_role_and_label(egui::accesskit::Role::Button, tr!(preview.file_preview)).click();
    h.run_steps(2);
    let ctx = h.ctx.clone();
    finish(&mut h.state_mut().browser, &ctx);
    h.run();
    assert!(h.state().browser.mode.aircraft().is_none());
    assert!(h.state().browser.mode.infantry().is_none());
    assert!(h.state().browser.mode.placed().is_none());
    assert!(h.state().browser.selection.is_some());
    h.get_by_role_and_label(egui::accesskit::Role::Button, tr!(object_preview.infantry_actions)).click();
    h.run();
    assert!(h.state().browser.mode.infantry().is_some());
    h.get_by_role_and_label(egui::accesskit::Role::Button, tr!(preview.file_preview)).click();
    h.run_steps(2);
    let ctx = h.ctx.clone();
    finish(&mut h.state_mut().browser, &ctx);
    h.run();
    assert!(h.state().browser.mode.infantry().is_none());
}
