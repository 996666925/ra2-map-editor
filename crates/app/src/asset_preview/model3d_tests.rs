//! Real worker and browser coverage for GLB pose/time/source transitions.
use super::*;

pub(super) fn glb_fixture() -> Fixture {
    use serde_json::json;
    let fixture = model_fixture();
    let floats = [
        0.0f32, 0., 0., 1., 0., 0., 0., 1., 0., // triangle
        1., 2., 4., // nonuniform key times, starting at one second
        10., 0., 0., 20., 0., 0., 40., 0., 0.,
    ];
    let bin: Vec<u8> = floats.into_iter().flat_map(f32::to_le_bytes).collect();
    let doc = json!({
        "asset":{"version":"2.0"},"buffers":[{"byteLength":bin.len()}],
        "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},
            {"buffer":0,"byteOffset":36,"byteLength":12},
            {"buffer":0,"byteOffset":48,"byteLength":36}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},
            {"bufferView":1,"componentType":5126,"count":3,"type":"SCALAR"},
            {"bufferView":2,"componentType":5126,"count":3,"type":"VEC3"}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
        "nodes":[{"mesh":0,"translation":[2,3,4]}],
        "scenes":[{"nodes":[0]}],"scene":0,
        "animations":[{"name":"motion","samplers":[{"input":1,"output":2,"interpolation":"LINEAR"}],
            "channels":[{"sampler":0,"target":{"node":0,"path":"translation"}}]}]
    });
    let mut json = serde_json::to_vec(&doc).unwrap();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut glb = Vec::new();
    for word in [
        0x46546c67u32,
        2,
        (12 + 8 + json.len() + 8 + bin.len()) as u32,
        json.len() as u32,
        0x4e4f534a,
    ] {
        glb.extend(word.to_le_bytes());
    }
    glb.extend(json);
    glb.extend((bin.len() as u32).to_le_bytes());
    glb.extend(0x004e4942u32.to_le_bytes());
    glb.extend(bin);
    std::fs::write(fixture.0.join("animated.glb"), glb).unwrap();
    fixture
}

pub(super) fn load_glb(browser: &mut Browser, ctx: &egui::Context, fixture: &Fixture) {
    use_fixture(browser, fixture);
    browser.open_name("animated.glb".into(), 0);
    finish_preview_request(browser, ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert!(browser.view3d.as_ref().unwrap().scene.model.is_some());
}

#[test]
fn glb_worker_keeps_literal_rest_pose_and_applies_axis_once() {
    let fixture = glb_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_glb(&mut browser, &ctx, &fixture);
    let view = browser.view3d.as_mut().unwrap();
    assert!(view.model_clip.is_none());
    assert!(browser.displayed.is_none());
    let bounds = view.bounds().unwrap();
    assert_eq!(bounds.min, [4., 2., 3.]);
    assert_eq!(bounds.max, [4., 3., 4.]);
    view.visible[0] = false;
    assert!(view.bounds().is_none());
}

#[test]
fn glb_timeline_uses_nonuniform_key_seconds_and_holds_interpolated_pose() {
    let fixture = glb_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_glb(&mut browser, &ctx, &fixture);
    let view = browser.view3d.as_mut().unwrap();
    view.model_clip = Some(0);
    view.model_seek_frame(0);
    assert_eq!(view.model_seconds, 1.);
    view.model_advance(0.5);
    assert_eq!(view.model_seconds, 1.5);
    assert_eq!(view.frame, 0);
    assert_eq!(view.bounds().unwrap().min, [0., 15., 0.]);
    view.model_seek_frame(2);
    assert_eq!(view.model_seconds, 4.);
    view.model_speed = 2.;
    view.model_advance(0.25);
    assert_eq!(view.model_seconds, 1.5);
    view.model_advance(f32::NAN);
    assert_eq!(view.model_seconds, 1.5);
}

#[test]
fn glb_clip_controls_preserve_playback_and_source_switch_revokes_scene() {
    let fixture = glb_fixture();
    let mut h = harness([900., 650.], 0);
    let ctx = h.ctx.clone();
    load_glb(&mut h.state_mut().browser, &ctx, &fixture);
    h.run();
    h.get_by_label("动画").click();
    h.run();
    h.get_by_label("motion").click();
    h.run();
    assert_eq!(
        h.state().browser.view3d.as_ref().unwrap().model_clip,
        Some(0)
    );
    h.get_by_label("下一帧").click();
    h.run();
    assert_eq!(h.state().browser.view3d.as_ref().unwrap().model_seconds, 2.);
    h.get_by_label("播放").click();
    h.run();
    assert!(h.state().browser.playing);
    h.get_by_label("暂停").click();
    h.run();
    assert!(!h.state().browser.playing);
    h.state_mut().browser.open_name("p3rigid.vxl".into(), 0);
    assert!(h.state().browser.view3d.is_none());
    finish_preview_request(&mut h.state_mut().browser, &ctx);
    assert!(
        h.state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .scene
            .model
            .is_none()
    );
}

#[test]
fn playing_without_envelope_fit_is_once_and_does_not_chase_motion() {
    let fixture = glb_fixture();
    let mut h = harness([1200., 1000.], 0);
    let ctx = h.ctx.clone();
    load_glb(&mut h.state_mut().browser, &ctx, &fixture);
    {
        let b = &mut h.state_mut().browser;
        let view = b.view3d.as_mut().unwrap();
        let scene = Arc::get_mut(&mut view.scene).unwrap();
        let payload = Arc::get_mut(scene.model.as_mut().unwrap()).unwrap();
        payload.animation_bounds = None;
        for instance in &mut payload.instances {
            instance.animation_bounds.clear();
        }
        view.model_clip = Some(0);
        view.model_seek_frame(0);
        b.playing = true;
    }
    h.run();
    h.get_by_label(tr!(common.fit_view)).click();
    h.run();
    assert!(!h.state().browser.view3d.as_ref().unwrap().auto_fit);
    let camera = h.state().browser.view3d.as_ref().unwrap().camera.clone();
    h.state_mut().browser.view3d.as_mut().unwrap().model_seconds = 3.;
    h.run();
    assert_eq!(h.state().browser.view3d.as_ref().unwrap().camera, camera);
    assert!(h.state().browser.playing);
}

#[test]
fn paused_glb_time_is_not_rounded_by_display_or_unrelated_controls() {
    let fixture = glb_fixture();
    let mut h = harness([900., 650.], 0);
    let ctx = h.ctx.clone();
    load_glb(&mut h.state_mut().browser, &ctx, &fixture);
    {
        let view = h.state_mut().browser.view3d.as_mut().unwrap();
        view.model_clip = Some(0);
        view.model_seconds = f32::from_bits(0x3f9e0652); // not three-decimal representable
    }
    let seconds = h.state().browser.view3d.as_ref().unwrap().model_seconds;
    for _ in 0..4 {
        h.run();
        assert_eq!(
            h.state()
                .browser
                .view3d
                .as_ref()
                .unwrap()
                .model_seconds
                .to_bits(),
            seconds.to_bits()
        );
        assert!(!h.state().browser.playing);
    }
    h.get_by_label(tr!(model.orthographic)).click();
    h.run();
    assert_eq!(
        h.state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .model_seconds
            .to_bits(),
        seconds.to_bits()
    );
    h.get_by_label(tr!(common.next_frame)).click();
    h.run();
    assert_eq!(h.state().browser.view3d.as_ref().unwrap().model_seconds, 2.);
}

pub(super) fn isolated_clips_fixture() -> Fixture {
    use serde_json::json;
    let fixture = model_fixture();
    let floats = [
        0.0f32, 0., 0., 1., 0., 0., 0., 1., 0., 0., 1., 0., 0., 0., 2., 0., 0., 100., 0., 0.,
        10000., 0., 0.,
    ];
    let bin: Vec<_> = floats.into_iter().flat_map(f32::to_le_bytes).collect();
    let doc = json!({
        "asset":{"version":"2.0"},"buffers":[{"byteLength":bin.len()}],
        "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},
            {"buffer":0,"byteOffset":36,"byteLength":8},
            {"buffer":0,"byteOffset":44,"byteLength":24},
            {"buffer":0,"byteOffset":68,"byteLength":24}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},
            {"bufferView":1,"componentType":5126,"count":2,"type":"SCALAR"},
            {"bufferView":2,"componentType":5126,"count":2,"type":"VEC3"},
            {"bufferView":3,"componentType":5126,"count":2,"type":"VEC3"}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
        "nodes":[{"name":"near","mesh":0},{"name":"far","mesh":0,"translation":[100,0,0]}],
        "scenes":[{"nodes":[0,1]}],"scene":0,
        "animations":[
            {"name":"near-motion","samplers":[{"input":1,"output":2}],
             "channels":[{"sampler":0,"target":{"node":0,"path":"translation"}}]},
            {"name":"far-motion","samplers":[{"input":1,"output":3}],
             "channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]}
        ]
    });
    let mut json = serde_json::to_vec(&doc).unwrap();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut glb = Vec::new();
    for word in [
        0x46546c67u32,
        2,
        (28 + json.len() + bin.len()) as u32,
        json.len() as u32,
        0x4e4f534a,
    ] {
        glb.extend(word.to_le_bytes());
    }
    glb.extend(json);
    glb.extend((bin.len() as u32).to_le_bytes());
    glb.extend(0x004e4942u32.to_le_bytes());
    glb.extend(bin);
    std::fs::write(fixture.0.join("animated.glb"), glb).unwrap();
    fixture
}

fn select_clip(harness: &mut Harness<'_, UiState>, label: &str) {
    harness.get_by_label(tr!(common.animations)).click();
    harness.run();
    harness.get_by_label(label).click();
    harness.run();
}

fn expected_raw_fit_bounds(view: &view3d::View3d) -> Bounds3 {
    let model = view.scene.model.as_ref().unwrap();
    let clip = view.model_clip.unwrap();
    model
        .instances
        .iter()
        .enumerate()
        .filter(|(index, _)| view.visible[*index])
        .map(|(_, instance)| {
            let b = instance.animation_bounds[clip].unwrap();
            // Explicit axis permutation, not the production framing helper.
            Bounds3::new(
                [b.min[2], b.min[0], b.min[1]],
                [b.max[2], b.max[0], b.max[1]],
            )
            .unwrap()
        })
        .reduce(|a, b| a.union(b).unwrap())
        .unwrap()
}

#[test]
fn glb_fit_tracks_selected_clip_and_visible_instances_without_chasing_frames() {
    let fixture = isolated_clips_fixture();
    let mut h = harness([1200., 1000.], 0);
    let ctx = h.ctx.clone();
    load_glb(&mut h.state_mut().browser, &ctx, &fixture);
    h.run();
    select_clip(&mut h, "near-motion");
    let all_visible = h.state().browser.view3d.as_ref().unwrap().camera.clone();
    h.get_by_label(tr!(model.parts_inspection_lighting)).click();
    h.run();
    let (far, label) = {
        let view = h.state().browser.view3d.as_ref().unwrap();
        let model = view.scene.model.as_ref().unwrap();
        let far = model
            .instances
            .iter()
            .position(|instance| instance.node == 1)
            .unwrap();
        (far, view.scene.parts[far].name.clone())
    };
    h.get_by_label(&label).scroll_to_me();
    h.run();
    h.get_by_label(&label).click();
    h.run();
    assert!(!h.state().browser.view3d.as_ref().unwrap().visible[far]);
    assert!(
        h.state().browser.request_id.is_none(),
        "visibility must not reparse the source"
    );
    let near_camera = h.state().browser.view3d.as_ref().unwrap().camera.clone();
    assert!(near_camera.distance < all_visible.distance / 10.);
    for projection in [tr!(model.perspective), tr!(model.orthographic)] {
        h.get_by_label(projection).click();
        h.run();
        h.get_by_label(tr!(common.fit_view)).click();
        h.run();
        let view = h.state().browser.view3d.as_ref().unwrap();
        let envelope = expected_raw_fit_bounds(view);
        assert!(
            envelope.max.iter().all(|v| *v < 10.),
            "unselected far clip polluted visible near fit"
        );
        let canvas = h.state().browser.canvas_rect.unwrap();
        let aspect = canvas.width() / canvas.height();
        let camera = view.camera.clone();
        let mut expected = camera.clone();
        expected.fit(envelope, aspect);
        assert_eq!(camera, expected);
        for frame in [1, 0, 1] {
            h.state_mut().browser.frame(frame);
            h.run();
            let view = h.state().browser.view3d.as_ref().unwrap();
            assert_eq!(
                view.camera, camera,
                "clip playback must not chase individual poses"
            );
            let pose = view.bounds().unwrap();
            let matrix = view.camera.matrix(aspect, envelope);
            for corner in pose.corners() {
                let point = transform_point(matrix, corner);
                let ndc = [
                    point[0] / point[3],
                    point[1] / point[3],
                    point[2] / point[3],
                ];
                assert!(
                    point[3] > 0.
                        && ndc[0].abs() <= 1.0001
                        && ndc[1].abs() <= 1.0001
                        && (-0.0001..=1.0001).contains(&ndc[2])
                );
            }
        }
    }
    h.get_by_label(&label).scroll_to_me();
    h.run();
    h.get_by_label(&label).click();
    h.run();
    let rest_far = h.state().browser.view3d.as_ref().unwrap().camera.clone();
    select_clip(&mut h, "far-motion");
    assert!(h.state().browser.view3d.as_ref().unwrap().camera.distance > rest_far.distance * 10.);
    select_clip(&mut h, "near-motion");
    assert_eq!(h.state().browser.view3d.as_ref().unwrap().camera, rest_far);
}

#[test]
fn glb_missing_visible_clip_envelope_fails_closed_but_hidden_missing_entry_does_not() {
    let fixture = isolated_clips_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_glb(&mut browser, &ctx, &fixture);
    let view = browser.view3d.as_mut().unwrap();
    view.model_clip = Some(0);
    assert!(view.model_has_swept_bounds());
    let index = 0;
    let scene = Arc::get_mut(&mut view.scene).unwrap();
    let model = Arc::get_mut(scene.model.as_mut().unwrap()).unwrap();
    assert!(model.animation_bounds.is_some());
    model.instances[index].animation_bounds[0] = None;
    assert!(!view.model_has_swept_bounds());
    assert!(view.model_animation_bounds().is_none());
    view.visible[index] = false;
    assert!(view.model_has_swept_bounds());
    view.visible.fill(false);
    assert!(!view.model_has_swept_bounds());
    assert!(view.model_animation_bounds().is_none());
}

fn empty_primitive_fixture(all_empty: bool) -> Fixture {
    use serde_json::json;
    use vera20k_core::assets::model_file::test_glb::GlbBuilder;
    let fixture = model_fixture();
    let mut glb = GlbBuilder::default();
    let empty = glb.floats(&[], "VEC3", 3);
    let position = glb.floats(&[0., 0., 0., 1., 0., 2., 0., 1., 0.], "VEC3", 3);
    let times = glb.floats(&[0., 1.], "SCALAR", 1);
    let values = glb.floats(&[0., 0., 0., 1., 0., 0.], "VEC3", 3);
    let primitives = if all_empty {
        json!([{"attributes":{"POSITION":empty}}])
    } else {
        json!([{"attributes":{"POSITION":empty}},{"attributes":{"POSITION":position}},{"attributes":{"POSITION":empty}}])
    };
    let bytes = glb.build(json!({
        "scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{"name":"body","mesh":0}],
        "meshes":[{"primitives":primitives}],
        "animations":[{"name":"body","samplers":[{"input":times,"output":values}],
            "channels":[{"sampler":0,"target":{"node":0,"path":"translation"}}]}]
    }));
    std::fs::write(fixture.0.join("animated.glb"), bytes).unwrap();
    for name in ["art.ini", "artmd.ini"] {
        std::fs::write(
            fixture.0.join(name),
            "[Demo]\nModel=animated.glb\nModelSize=256\n",
        )
        .unwrap();
    }
    fixture
}

#[test]
fn glb_empty_primitive_keeps_raw_and_game_visibility_indices_without_blocking_fit() {
    let fixture = empty_primitive_fixture(false);
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_glb(&mut browser, &ctx, &fixture);
    let view = browser.view3d.as_mut().unwrap();
    assert_eq!(view.visible.len(), 3);
    assert!(view.bounds().is_some());
    view.model_clip = Some(0);
    assert!(view.model_animation_bounds().is_some());
    view.visible[1] = false;
    assert!(view.bounds().is_none());
    assert!(view.model_animation_bounds().is_none());
    view.visible[1] = true;
    browser.options3d.art_section = "Demo".into();
    browser.request_game_model();
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    let view = browser.view3d.as_mut().unwrap();
    let state = view.game.as_mut().unwrap();
    assert_eq!(state.visible.len(), 3);
    state.frames[0] = Some(0);
    assert!(view.game_bounds().is_some());
    assert!(view.game_fit_envelope().is_some());
    view.game.as_mut().unwrap().visible[1] = false;
    assert!(view.game_bounds().is_none());
    assert!(view.game_fit_envelope().is_none());
}

#[test]
fn glb_all_empty_has_explicit_ui_state_rejects_export_and_recovers() {
    let fixture = empty_primitive_fixture(true);
    let mut h = harness([1000., 800.], 0);
    let ctx = h.ctx.clone();
    let previous = glb_fixture();
    load_glb(&mut h.state_mut().browser, &ctx, &previous);
    h.run();
    assert!(
        h.state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .bounds()
            .is_some()
    );
    load_glb(&mut h.state_mut().browser, &ctx, &fixture);
    let destination = fixture.0.join("empty.png");
    h.state_mut().browser.pending_export3d = Some(destination.clone());
    h.run();
    assert!(
        h.state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .bounds()
            .is_none()
    );
    assert!(h.state().browser.pending_export3d.is_none());
    assert!(
        h.state()
            .browser
            .export_status
            .as_deref()
            .is_some_and(|s| s.contains(tr!(model.no_visible_geometry_cannot_export_3d)))
    );
    assert!(!destination.exists());
    h.get_by_label(tr!(model.no_visible_geometry_parts));
    let valid = glb_fixture();
    load_glb(&mut h.state_mut().browser, &ctx, &valid);
    h.run();
    assert!(
        h.state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .bounds()
            .is_some()
    );
    assert!(h.state().browser.error.is_none());
}
