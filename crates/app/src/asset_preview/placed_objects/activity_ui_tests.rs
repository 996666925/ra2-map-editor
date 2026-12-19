//! UI request/poll integration with synthetic resources and a channel-gated
//! executor. The real composer/raster/texture path runs; no child is launched.
use super::*;
use crate::asset_preview::{building_activity_executor as activity, placed_object_worker};
use ra2_map_assets::{
    building_activity::{BuildingActivitySample, BuildingActivitySlot},
    building_animation_clock::{BuildingAnimationMetadata, BuildingAnimationSample},
    map_sprites::HouseBlackoutSprite,
};
use std::sync::{
    Weak,
    atomic::{AtomicUsize, Ordering},
    mpsc::{self, Receiver, Sender},
};

const WAIT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy)]
struct FrameSpec {
    size: [u32; 2],
    offset: [i32; 2],
    empty: bool,
}
const SMALL: FrameSpec = FrameSpec {
    size: [6, 4],
    offset: [0, 0],
    empty: false,
};
const LARGE: FrameSpec = FrameSpec {
    size: [160, 90],
    offset: [-83, -47],
    empty: false,
};
const EMPTY: FrameSpec = FrameSpec {
    size: [1, 1],
    offset: [0, 0],
    empty: true,
};

struct Observed {
    tick: u32,
    health: i32,
    blackout: bool,
    id: String,
    source: PreviewSource,
    input: Weak<activity::InputSnapshot>,
}
enum Reply {
    Frame(FrameSpec),
    Error,
}
struct FakeExecutor {
    body: Arc<DecodedImage>,
    started: Sender<Observed>,
    replies: Receiver<Reply>,
    returned: Sender<(u32, bool)>,
    resets: Arc<AtomicUsize>,
}
struct Control {
    started: Receiver<Observed>,
    replies: Sender<Reply>,
    returned: Receiver<(u32, bool)>,
    resets: Arc<AtomicUsize>,
}

impl activity::Executor for FakeExecutor {
    fn sample(
        &mut self,
        request: &activity::Request,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<BuildingActivitySample> {
        self.started
            .send(Observed {
                tick: request.tick,
                health: request.authored_health,
                blackout: request.house_blackout,
                id: request.id.clone(),
                source: request.input.source.clone(),
                input: Arc::downgrade(&request.input),
            })
            .map_err(|_| anyhow::anyhow!("activity test observer was dropped"))?;
        let reply = self.replies.recv_timeout(WAIT)?;
        self.returned
            .send((request.tick, cancelled()))
            .map_err(|_| anyhow::anyhow!("activity test observer was dropped"))?;
        // Deliberately return a success even after cancellation. Production
        // composition/publication, not this fake, must reject the old result.
        match reply {
            Reply::Frame(spec) => Ok(sample(
                &self.body,
                request.tick,
                request.authored_health,
                spec,
            )),
            Reply::Error => anyhow::bail!("injected activity failure"),
        }
    }
    fn reset(&mut self) {
        self.resets.fetch_add(1, Ordering::SeqCst);
    }
}

impl Control {
    fn started(&self, tick: u32) -> Observed {
        let observed = self
            .started
            .recv_timeout(WAIT)
            .expect("activity request did not reach executor");
        assert_eq!(observed.tick, tick);
        observed
    }
    fn reply(&self, spec: FrameSpec) {
        self.replies.send(Reply::Frame(spec)).unwrap();
    }
    fn returned(&self, tick: u32, cancelled: bool) {
        assert_eq!(self.returned.recv_timeout(WAIT).unwrap(), (tick, cancelled));
    }
}

fn sample(body: &DecodedImage, tick: u32, health: i32, spec: FrameSpec) -> BuildingActivitySample {
    // Keep the fixture's real image metadata/palette provenance, while making
    // changes in extent and origin large enough to exercise viewport anchoring.
    let mut body = body.clone();
    let visible = body
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .position(|pixel| pixel[3] != 0)
        .expect("fixture body must contain a visible pixel");
    let pixel = body.rgba[visible * 4..visible * 4 + 4].to_vec();
    let index = body.indices.get(visible).copied().unwrap_or(1);
    body.info.width = spec.size[0];
    body.info.height = spec.size[1];
    body.info.offset = spec.offset;
    let pixels = (spec.size[0] * spec.size[1]) as usize;
    body.rgba = if spec.empty {
        vec![0; pixels * 4]
    } else {
        pixel.repeat(pixels)
    };
    body.indices = vec![if spec.empty { 0 } else { index }; pixels];
    body.model_remap_gain = None;
    BuildingActivitySample {
        pose: HouseBlackoutSprite {
            body: Arc::new(body),
            shadow: None,
        },
        tick,
        body_frame: i32::from(health < 128),
        damaged: health < 128,
        slots: vec![BuildingActivitySlot {
            native_slot: 0,
            sample: BuildingAnimationSample {
                frame: (!spec.empty).then_some((tick % 4) as i32),
                drawable_frame: (!spec.empty).then_some((tick % 4) as usize),
                requested_tick: tick,
                ticks_advanced: tick,
                binary_frame: tick,
                // Synthetic clock metadata, not a claim about engine timing.
                metadata: BuildingAnimationMetadata {
                    animation_type: "GLOW".into(),
                    start: 0,
                    loop_start: 0,
                    effective_end: 4,
                    effective_loop_end: 4,
                    loop_count: -1,
                    raw_shp_frame_count: 4,
                    rate_logic_frames: 1,
                    rate_reload: 1,
                    normalized: false,
                    game_speed: 2,
                    shadow: false,
                    reverse: false,
                    ping_pong: false,
                },
            },
        }],
    }
}

fn gun(scene: &ra2_map_scene::map::MapScene) -> (u64, String) {
    let (owner, record) = scene
        .source
        .edit_base
        .as_ref()
        .unwrap()
        .records
        .iter()
        .find(|(_, record)| record.section == "Structures" && record.type_id() == "GUN")
        .unwrap();
    (*owner, format!("GUN · Structures [{}]", record.key))
}

fn authored_health(
    fixture: &Fixture,
    scene: &ra2_map_scene::map::MapScene,
    health: i32,
) -> ra2_map_scene::map::MapScene {
    use ra2_map_document::document::{Target, Value};
    let (owner, _) = gun(scene);
    let mut doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    let record = doc
        .record(owner)
        .unwrap()
        .patched(&[(2, health.to_string())])
        .unwrap();
    doc.set(Target::Record(owner), Some(Value::Record(record)))
        .unwrap();
    doc.commit("activity test health");
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "activity-ui.map",
        "synthetic fixture".into(),
        doc.snapshot().bytes().unwrap(),
        Instant::now(),
    )
    .unwrap()
}

fn injected_harness(
    scene: &ra2_map_scene::map::MapScene,
    source: PreviewSource,
) -> (Harness<'static, UiState>, Control, Arc<DecodedImage>) {
    let mut h = layout_harness(scene, source, 2.0);
    let (owner, label) = gun(scene);
    click(&mut h, &label);
    assert!(scene.visual.has_building_activity_pose(owner));
    assert!(
        !h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .timeline
            .enabled
    );
    let body = Arc::clone(scene.sprites.objects[&("Structures".into(), "GUN".into())].image(0));
    let (started_tx, started) = mpsc::channel();
    let (replies, replies_rx) = mpsc::channel();
    let (returned_tx, returned) = mpsc::channel();
    let resets = Arc::new(AtomicUsize::new(0));
    let ctx = h.ctx.clone();
    h.state_mut().browser.placed_service = Some(
        placed_object_worker::Service::with_executor(
            ctx,
            FakeExecutor {
                body: body.clone(),
                started: started_tx,
                replies: replies_rx,
                returned: returned_tx,
                resets: resets.clone(),
            },
        )
        .unwrap(),
    );
    (
        h,
        Control {
            started,
            replies,
            returned,
            resets,
        },
        body,
    )
}

fn request(h: &mut Harness<'_, UiState>, tick: u32, blackout: bool) -> u64 {
    let view = h.state_mut().browser.placed_view.as_mut().unwrap();
    view.timeline.stop();
    view.timeline.enabled = true;
    view.timeline.tick = tick;
    view.house_blackout = blackout;
    h.state_mut().browser.request_placed();
    let id = h
        .state()
        .browser
        .placed_view
        .as_ref()
        .unwrap()
        .request
        .unwrap();
    h.run(); // layout harness never polls: a blocked/buffered response stays pending.
    id
}

fn assert_input(
    h: &Harness<'_, UiState>,
    observed: &Observed,
    scene: &ra2_map_scene::map::MapScene,
    source: &PreviewSource,
    health: i32,
    blackout: bool,
) {
    assert_eq!(observed.id, "GUN");
    assert_eq!(observed.health, health);
    assert_eq!(observed.blackout, blackout);
    assert_eq!(&observed.source, source);
    let input = observed
        .input
        .upgrade()
        .expect("current request lost its snapshot");
    assert!(Arc::ptr_eq(
        &input,
        &h.state()
            .browser
            .applied_scene
            .as_ref()
            .unwrap()
            .activity_input
    ));
    assert!(Arc::ptr_eq(&input.map, &scene.source.shared_bytes()));
    assert_eq!(input.reads_ares, scene.source.reads_ares);
    assert!(input.mode.is_none() && input.extra_art.is_none());
}

fn assert_revoked(h: &Harness<'_, UiState>, old_texture: egui::TextureId) {
    assert!(
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .displayed
            .is_none()
    );
    assert!(
        !h.output()
            .shapes
            .iter()
            .any(|shape| shape_uses_texture(&shape.shape, old_texture))
    );
    placed_button_enabled(h, tr!(common.export_png), false);
    assert!(!h.state().browser.exporter.busy());
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "activity integration test timed out"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn manual_activity_requests_apply_published_inputs_and_keep_reference_camera() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let (fixture, original, source) = layout_blackout_fixture();
    let scene = authored_health(&fixture, &original, 73);
    let (owner, _) = gun(&scene);
    let (mut h, control, body) = injected_harness(&scene, source.clone());
    let reference = h
        .state()
        .browser
        .placed_view
        .as_ref()
        .unwrap()
        .reference_bounds
        .unwrap();
    h.state_mut().browser.camera.one_to_one(2.0);
    h.state_mut().browser.camera.pan(egui::vec2(19.0, -13.0));
    h.run();
    let camera = placed_camera(&mut h, reference.size());
    let mut bounds = Vec::new();
    for (tick, blackout, spec) in [(0, false, SMALL), (7, true, LARGE), (19, false, SMALL)] {
        let displayed = h
            .state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .displayed
            .as_ref()
            .unwrap();
        let old_texture = displayed.texture.id();
        let old_image = Arc::downgrade(&displayed.image);
        request(&mut h, tick, blackout);
        let observed = control.started(tick);
        assert_input(&h, &observed, &scene, &source, 73, blackout);
        assert_revoked(&h, old_texture);
        assert!(old_image.upgrade().is_none());
        control.reply(spec);
        finish(&mut h);
        control.returned(tick, false);
        let expected_sample = sample(&body, tick, 73, spec);
        let expected = scene
            .visual
            .object_preview_building_activity_controlled(owner, &expected_sample.pose, &|| false)
            .unwrap();
        let options = {
            let view = h.state().browser.placed_view.as_ref().unwrap();
            ViewOptions {
                lighting: view.lighting,
                remap: view.remap,
                ..Default::default()
            }
        };
        let image = expected.render_controlled(options, &|| false).unwrap();
        let view = h.state().browser.placed_view.as_ref().unwrap();
        let shown = view.displayed.as_ref().unwrap();
        let frame = shown.activity.as_ref().unwrap();
        assert_eq!(frame.tick, tick);
        assert_eq!(frame.body_frame, 1);
        assert!(frame.damaged);
        assert_eq!(frame.slots[0].sample.requested_tick, tick);
        assert!(!frame.finished());
        assert_eq!(shown.image.info.index, tick as usize);
        assert_eq!(shown.image.rgba, image.rgba);
        assert_eq!(
            [shown.image.info.width, shown.image.info.height],
            image.size
        );
        assert_eq!(shown.bounds, expected.bounds());
        assert_eq!(shown.reference, reference);
        assert_eq!(view.reference_bounds, Some(reference));
        bounds.push(shown.bounds);
        assert_eq!(placed_camera(&mut h, reference.size()), camera);
        placed_button_enabled(&h, tr!(common.export_png), true);
    }
    assert_ne!(
        bounds[0], bounds[1],
        "fixture must exercise changed image size/origin"
    );
    assert_eq!(bounds[0], bounds[2]);

    // Hidden while a request is in flight: pause invalidates once, even if the
    // host repeats it, and the real preview entry point resubmits a fresh ID.
    let old_id = request(&mut h, 21, false);
    control.started(21);
    let resets = control.resets.load(Ordering::SeqCst);
    h.state_mut().browser.pause();
    h.state_mut().browser.pause();
    let view = h.state().browser.placed_view.as_ref().unwrap();
    assert!(view.suspended && view.resume_request);
    assert!(view.request.is_none());
    assert!(!view.timeline.playing());
    control.reply(SMALL);
    control.returned(21, true);
    wait_until(|| control.resets.load(Ordering::SeqCst) > resets);
    h.run();
    let new_id = h
        .state()
        .browser
        .placed_view
        .as_ref()
        .unwrap()
        .request
        .unwrap();
    assert_ne!(old_id, new_id);
    let observed = control.started(21);
    assert_input(&h, &observed, &scene, &source, 73, false);
    control.reply(SMALL);
    finish(&mut h);
    control.returned(21, false);
    assert_eq!(
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .reference_bounds,
        Some(reference)
    );
    assert_eq!(placed_camera(&mut h, reference.size()), camera);
}

#[test]
fn delayed_failure_revokes_pixels_stops_playback_and_only_explicit_retry_recovers() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (_fixture, scene, source) = layout_blackout_fixture();
    let (mut h, control, _body) = injected_harness(&scene, source);
    request(&mut h, 0, false);
    control.started(0);
    control.reply(SMALL);
    finish(&mut h);
    control.returned(0, false);
    let view = h.state().browser.placed_view.as_ref().unwrap();
    let reference = view.reference_bounds;
    let old_texture = view.displayed.as_ref().unwrap().texture.id();
    let old_image = Arc::downgrade(&view.displayed.as_ref().unwrap().image);
    request(&mut h, 9, true);
    control.started(9);
    assert_revoked(&h, old_texture);
    assert!(old_image.upgrade().is_none());
    h.get_by_label(tr!(object_preview.building_animation_logic_frames))
        .scroll_to_me();
    h.run();
    h.get_by_label(tr!(object_preview.building_animation_logic_frames))
        .click();
    h.run();
    h.get_by_label(tr!(common.play)).scroll_to_me();
    h.run();
    h.get_by_label(tr!(common.play)).click();
    h.step();
    assert!(
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .timeline
            .playing()
    );
    assert_eq!(
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .timeline
            .tick,
        9
    );
    assert_revoked(&h, old_texture);
    let resets = control.resets.load(Ordering::SeqCst);
    control.replies.send(Reply::Error).unwrap();
    control.returned(9, false);
    wait_until(|| {
        let ctx = h.ctx.clone();
        h.state_mut().browser.poll_placed(&ctx);
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .request
            .is_none()
    });
    h.run();
    assert!(
        h.state()
            .browser
            .error
            .as_deref()
            .unwrap()
            .contains("injected activity failure")
    );
    assert!(
        !h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .timeline
            .playing()
    );
    assert!(control.resets.load(Ordering::SeqCst) > resets);
    assert_revoked(&h, old_texture);
    placed_button_enabled(&h, tr!(common.retry_selected_asset), true);
    // An error must not offer a transport action that can only change the
    // label to Pause without requesting or presenting a frame.
    h.get_by_label(tr!(common.play)).scroll_to_me();
    h.run();
    placed_button_enabled(&h, tr!(common.play), false);
    h.get_by_label(tr!(common.play)).click();
    h.run();
    assert!(
        !h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .timeline
            .playing()
    );
    assert!(
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .request
            .is_none()
    );
    assert!(matches!(
        control.started.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));

    h.state_mut().browser.pause();
    assert!(
        !h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .resume_request
    );
    h.run(); // Returning to the inspector must not auto-retry an existing error.
    assert!(
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .request
            .is_none()
    );
    assert!(h.state().browser.error.is_some());
    assert!(matches!(
        control.started.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    h.get_by_role_and_label(
        egui::accesskit::Role::Button,
        tr!(common.retry_selected_asset),
    )
    .scroll_to_me();
    h.run();
    h.get_by_role_and_label(
        egui::accesskit::Role::Button,
        tr!(common.retry_selected_asset),
    )
    .click();
    h.step();
    assert!(h.state().browser.error.is_none());
    assert!(
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .request
            .is_some()
    );
    assert_revoked(&h, old_texture);
    let retry = control.started(9);
    assert!(retry.blackout);
    control.reply(LARGE);
    finish(&mut h);
    control.returned(9, false);
    let view = h.state().browser.placed_view.as_ref().unwrap();
    assert_eq!(
        view.displayed
            .as_ref()
            .unwrap()
            .activity
            .as_ref()
            .unwrap()
            .tick,
        9
    );
    assert_eq!(view.reference_bounds, reference);
    assert!(!view.timeline.playing());
    placed_button_enabled(&h, tr!(common.export_png), true);
    placed_button_enabled(&h, tr!(common.retry_selected_asset), false);
    h.get_by_label(tr!(common.play)).scroll_to_me();
    h.run();
    placed_button_enabled(&h, tr!(common.play), true);
}

#[test]
fn republished_input_for_same_owner_cancels_old_source_and_discards_its_success() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let (_fixture, scene, source) = layout_blackout_fixture();
    let (owner, label) = gun(&scene);
    let (mut h, control, _body) = injected_harness(&scene, source.clone());
    let old_id = request(&mut h, 4, false);
    let old = control.started(4);
    assert_input(&h, &old, &scene, &source, old.health, false);

    let mut next = scene.clone();
    let mut bytes = next.source.shared_bytes().to_vec();
    bytes.extend_from_slice(b"\r\n; new published activity input\r\n");
    next.source = SourceMap::parse_with_ares(
        "republished-activity.map".into(),
        "new published input".into(),
        bytes,
        scene.source.reads_ares,
    )
    .unwrap()
    .0;
    assert_eq!(
        gun(&next).0,
        owner,
        "same owner is essential to this regression"
    );
    assert!(
        Arc::ptr_eq(&next.visual, &scene.visual),
        "keep the published draw template identical"
    );
    assert!(!Arc::ptr_eq(
        &next.source.shared_bytes(),
        &scene.source.shared_bytes()
    ));
    let mut next_source = source.clone();
    next_source.revision = "activity-ui-next-resource-view".into();
    let ctx = h.ctx.clone();
    {
        let state = h.state_mut();
        state.source = next_source.clone();
        state.browser.source = Some(next_source.clone());
        state.browser.followed_map = Some(next_source.clone());
        state.browser.set_applied_scene(Some((
            next_source.clone(),
            &next,
            next.source.edit_base.as_ref().unwrap().clone(),
        )));
        assert!(state.browser.placed_view.is_none());
        assert_eq!(state.browser.current_scene().unwrap().source, next_source);
        state.browser.enter_placed_mode(&ctx).unwrap();
    }
    h.run();
    h.get_by_label(&label).click();
    h.step(); // Queue a published pose, without waiting for the blocked old sample.
    let new_id = request(&mut h, 99, true); // Supersedes that pending static request.
    assert_ne!(old_id, new_id);
    assert!(
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .displayed
            .is_none()
    );
    control.reply(LARGE);
    control.returned(4, true);
    let current = control.started(99);
    assert_input(&h, &current, &next, &next_source, current.health, true);
    assert_ne!(old.source.revision, current.source.revision);
    wait_until(|| old.input.upgrade().is_none());
    let ctx = h.ctx.clone();
    h.state_mut().browser.poll_placed(&ctx);
    h.run();
    let view = h.state().browser.placed_view.as_ref().unwrap();
    assert_eq!(view.request, Some(new_id));
    assert!(view.displayed.is_none());
    assert!(h.state().browser.error.is_none());
    placed_button_enabled(&h, tr!(common.export_png), false);
    control.reply(SMALL);
    finish(&mut h);
    control.returned(99, false);
    let view = h.state().browser.placed_view.as_ref().unwrap();
    assert_eq!(view.requested_owner, Some(owner));
    assert_eq!(
        view.displayed
            .as_ref()
            .unwrap()
            .activity
            .as_ref()
            .unwrap()
            .tick,
        99
    );
    assert_eq!(
        h.state().browser.current_scene().unwrap().source,
        next_source
    );
    placed_button_enabled(&h, tr!(common.export_png), true);
}

#[test]
fn fit_on_completed_empty_activity_keeps_published_reference_and_seek_scale() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let (fixture, original, source) = layout_blackout_fixture();
    let rules = fixture.0.join("rulesmd.ini");
    std::fs::write(
        &rules,
        std::fs::read_to_string(&rules)
            .unwrap()
            .replace("Turret=yes", "Turret=no"),
    )
    .unwrap();
    let scene = authored_health(&fixture, &original, 256);
    let (mut h, control, _) = injected_harness(&scene, source);
    let published = h
        .state()
        .browser
        .placed_view
        .as_ref()
        .unwrap()
        .reference_bounds
        .unwrap();
    assert!(published.width() > 1. || published.height() > 1.);
    request(&mut h, 100, false);
    control.started(100);
    control.reply(EMPTY);
    finish(&mut h);
    control.returned(100, false);
    let empty = h
        .state()
        .browser
        .placed_view
        .as_ref()
        .unwrap()
        .displayed
        .as_ref()
        .unwrap();
    assert_eq!(empty.bounds.size(), egui::vec2(1., 1.));
    assert!(empty.activity.as_ref().unwrap().finished());
    let expected = published.union(empty.bounds);
    h.get_by_role_and_label(egui::accesskit::Role::Button, tr!(common.fit_view))
        .scroll_to_me();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Button, tr!(common.fit_view))
        .click();
    h.run();
    assert_eq!(
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .reference_bounds,
        Some(expected)
    );
    let camera = placed_camera(&mut h, expected.size());
    request(&mut h, 0, false);
    control.started(0);
    control.reply(LARGE);
    finish(&mut h);
    control.returned(0, false);
    assert_eq!(
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .reference_bounds,
        Some(expected)
    );
    assert_eq!(placed_camera(&mut h, expected.size()), camera);
    placed_button_enabled(&h, tr!(common.export_png), true);
}

#[test]
fn ui_texture_validation_failure_resets_activity_session_off_thread_and_can_retry() {
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    let (_fixture, scene, source) = layout_blackout_fixture();
    let (mut h, control, _) = injected_harness(&scene, source);
    let old_texture = h
        .state()
        .browser
        .placed_view
        .as_ref()
        .unwrap()
        .displayed
        .as_ref()
        .unwrap()
        .texture
        .id();
    request(&mut h, 7, false);
    control.started(7);
    let resets = control.resets.load(Ordering::SeqCst);
    control.reply(LARGE);
    control.returned(7, false);
    let ctx = h.ctx.clone();
    let max = ctx.input(|input| input.max_texture_side);
    ctx.input_mut(|input| input.max_texture_side = 1);
    wait_until(|| {
        h.state_mut().browser.poll_placed(&ctx);
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .request
            .is_none()
    });
    ctx.input_mut(|input| input.max_texture_side = max);
    h.run();
    assert!(h.state().browser.error.as_deref().unwrap().contains(&tr!(
        object_preview.object_preview_exceeds_max_pixel_texture,
        max = 1
    )));
    wait_until(|| control.resets.load(Ordering::SeqCst) > resets);
    assert_revoked(&h, old_texture);
    assert!(
        !h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .timeline
            .playing()
    );
    request(&mut h, 7, false);
    control.started(7);
    control.reply(SMALL);
    finish(&mut h);
    control.returned(7, false);
    placed_button_enabled(&h, tr!(common.export_png), true);
}

#[test]
fn malformed_published_record_cancels_previous_idle_activity_session() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (_fixture, scene, source) = layout_blackout_fixture();
    let (owner, _) = gun(&scene);
    let (mut h, control, _) = injected_harness(&scene, source);
    request(&mut h, 1, false);
    control.started(1);
    control.reply(SMALL);
    finish(&mut h);
    control.returned(1, false);
    let resets = control.resets.load(Ordering::SeqCst);
    let baseline = h
        .state()
        .browser
        .applied_scene
        .as_ref()
        .unwrap()
        .baseline
        .clone();
    // Baselines are intentionally immutable/non-Clone. Build an unshared
    // publication fixture before corrupting just its health field.
    let (malformed, _) = SourceMap::parse_with_ares(
        "malformed-activity.map".into(),
        "malformed published record fixture".into(),
        scene.source.bytes().to_vec(),
        scene.source.reads_ares,
    )
    .unwrap();
    let mut malformed = malformed.edit_base.unwrap();
    Arc::get_mut(&mut malformed)
        .unwrap()
        .records
        .get_mut(&owner)
        .unwrap()
        .value = b"Owner,GUN".to_vec();
    h.state_mut()
        .browser
        .applied_scene
        .as_mut()
        .unwrap()
        .baseline = malformed;
    h.state_mut().browser.request_placed();
    h.run();
    assert!(
        h.state()
            .browser
            .error
            .as_deref()
            .unwrap()
            .contains(tr!(object_preview.published_building_health_unavailable))
    );
    assert!(
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .displayed
            .is_none()
    );
    assert!(
        h.state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .request
            .is_none()
    );
    wait_until(|| control.resets.load(Ordering::SeqCst) > resets);
    assert!(matches!(
        control.started.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    h.state_mut()
        .browser
        .applied_scene
        .as_mut()
        .unwrap()
        .baseline = baseline;
    request(&mut h, 1, false);
    control.started(1);
    control.reply(SMALL);
    finish(&mut h);
    control.returned(1, false);
}
