//! Initial movie handoff must work without a UI/presentation pass.
use super::*;
use preview::video::{VideoFormat, VideoLimits, VideoSession};
use serde_json::{Value, json};

fn source(directory: PathBuf) -> PreviewSource {
    PreviewSource {
        directory,
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: String::new(),
    }
}

fn browser(ctx: &egui::Context, source: PreviewSource) -> Browser {
    let mut browser = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
    browser.source = Some(source);
    browser
}

// Two silent constant-plane BIKk frames; no installed assets or audio device.
fn movie() -> Vec<u8> {
    fn put(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    let mut bytes = vec![0; 56];
    bytes[..4].copy_from_slice(b"BIKk");
    for (offset, value) in [(8, 2), (20, 16), (24, 16), (28, 30), (32, 1)] {
        put(&mut bytes, offset, value);
    }
    for frame in 0..2 {
        let offset = bytes.len() as u32;
        put(&mut bytes, 48 + frame * 4, offset | 1);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        for color in [32 + frame as u32, 128, 128] {
            bytes.extend_from_slice(&(1u32 | (color << 1)).to_le_bytes());
        }
    }
    let length = bytes.len() as u32;
    put(&mut bytes, 4, length - 8);
    put(&mut bytes, 12, 16);
    bytes
}

fn resource() -> preview::VideoResource {
    let session = VideoSession::open(
        movie().into(),
        VideoFormat::Bink,
        VideoLimits::default(),
        &|| false,
    )
    .unwrap();
    preview::VideoResource {
        name: "tiny.bik".into(),
        resolved_name: "tiny.bik".into(),
        source: "synthetic".into(),
        info: session.info().clone(),
        session,
        fallback_note: None,
    }
}

fn response(
    id: u64,
    source: PreviewSource,
    result: Result<PreviewOutput>,
) -> preview::PreviewResponse {
    preview::PreviewResponse {
        id,
        source,
        result,
        catalog: Ok(Arc::new(PreviewCatalog::default())),
    }
}

fn logic(ctx: &egui::Context, browser: &mut Browser) {
    let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| {
        browser.poll_video_logic(ctx)
    });
}

fn wait(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(
            Instant::now() < deadline,
            "video initialization did not settle"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn video_initialization_without_ui_consumes_success_and_waits_for_upload() {
    let ctx = egui::Context::default();
    let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
    std::fs::write(fixture.0.join("tiny.bik"), movie()).unwrap();
    let mut browser = browser(&ctx, source(fixture.0.clone()));
    browser.smoke_open("tiny.bik", 0);
    wait(|| {
        logic(&ctx, &mut browser);
        let snapshot = browser.smoke_video_snapshot();
        assert!(snapshot["error"].is_null(), "{snapshot}");
        snapshot["initialization"]["stage"] == "uploading"
    });
    let snapshot = browser.smoke_video_snapshot();
    assert_eq!(snapshot["view"], true);
    assert_eq!(snapshot["request_pending"], false);
    assert_eq!(snapshot["initialization"]["pending_video_request"], false);
    assert!(snapshot["initialization"]["logic_polls"].as_u64().unwrap() > 0);
    assert_eq!(snapshot["initialization"]["ui_polls"], 0);
    assert_eq!(snapshot["initialization"]["responses"], 1);
    assert_eq!(snapshot["texture"], false);
    assert_eq!(snapshot["transport"]["texture_uploads"], 0);
    assert_eq!(snapshot["transport"]["upload_pending"], 0);
    assert!(!browser.smoke_video_ready().unwrap());
}

#[test]
fn video_initialization_without_ui_consumes_open_failure() {
    let ctx = egui::Context::default();
    let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
    std::fs::write(fixture.0.join("broken.bik"), b"not a movie").unwrap();
    let mut browser = browser(&ctx, source(fixture.0.clone()));
    browser.smoke_open("broken.bik", 0);
    wait(|| {
        logic(&ctx, &mut browser);
        browser.request_id.is_none()
    });
    let snapshot = browser.smoke_video_snapshot();
    assert_eq!(snapshot["view"], false);
    assert_eq!(snapshot["request_pending"], false);
    assert_eq!(snapshot["initialization"]["stage"], "failed");
    assert_eq!(snapshot["initialization"]["ui_polls"], 0);
    assert!(snapshot["error"].as_str().is_some());
    assert!(browser.smoke_video_ready().is_err());
}

#[test]
fn video_initialization_logic_does_not_consume_catalog_or_image_responses() {
    for name in [None, Some("gi.shp")] {
        let ctx = egui::Context::default();
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let mut browser = browser(&ctx, source(fixture.0.clone()));
        if let Some(name) = name {
            browser.smoke_open(name, 0);
        } else {
            browser.submit(PreviewAction::Catalog, false, false);
        }
        let id = browser.request_id;
        let mut received = None;
        wait(|| {
            logic(&ctx, &mut browser);
            received = browser.service.try_recv().unwrap();
            received.is_some()
        });
        assert_eq!(browser.request_id, id);
        assert!(browser.catalog.is_none());
        assert!(browser.displayed.is_none());
        assert!(browser.media.video().is_none());
        assert_eq!(browser.video_initialization.logic_polls, 0);
        let received = received.unwrap();
        assert!(
            received.result.is_ok(),
            "{:?}",
            received.result.as_ref().err()
        );
        if name.is_some() {
            // Even a malformed same-identity movie response must not dispatch
            // an image through the generic uploader in a logic-only pass.
            browser.pending_request.as_mut().unwrap().action =
                PreviewAction::Video("tiny.bik".into());
            browser.receive_video_initialization(&ctx, Ok(Some(received)));
            assert!(
                browser
                    .error
                    .as_ref()
                    .unwrap()
                    .contains(tr!(preview.video_request_returned_non_video_response))
            );
            assert!(browser.displayed.is_none());
            assert!(browser.catalog.is_none());
            assert!(browser.request_id.is_none());
        }
    }
}

#[test]
fn video_initialization_rejects_stale_id_and_source_before_publishing() {
    let ctx = egui::Context::default();
    let source = source(PathBuf::from("video-initialization-test-only"));
    let mut browser = browser(&ctx, source.clone());
    browser.submit(PreviewAction::Video("tiny.bik".into()), false, false);
    let id = browser.request_id.unwrap();
    browser.receive_video_initialization(
        &ctx,
        Ok(Some(response(
            id + 1,
            source.clone(),
            Err(anyhow::anyhow!("stale id")),
        ))),
    );
    let mut stale = source.clone();
    stale.revision = "superseded-source".into();
    browser.receive_video_initialization(
        &ctx,
        Ok(Some(response(
            id,
            stale,
            Err(anyhow::anyhow!("stale source")),
        ))),
    );
    assert_eq!(browser.request_id, Some(id));
    assert!(browser.error.is_none());
    assert!(browser.catalog.is_none());
    assert!(browser.media.video().is_none());
    assert_eq!(browser.video_initialization.rejected_id, 1);
    assert_eq!(browser.video_initialization.rejected_source, 1);
    browser.receive_video_initialization(
        &ctx,
        Ok(Some(response(
            id,
            source,
            Ok(PreviewOutput::Video(Box::new(resource()))),
        ))),
    );
    assert!(browser.request_id.is_none());
    assert!(browser.pending_request.is_none());
    assert!(browser.catalog.is_some());
    assert!(browser.media.video().is_some());
    assert_eq!(
        browser.smoke_video_snapshot()["transport"]["texture_uploads"],
        0
    );
}

#[test]
fn video_initialization_cancelled_request_and_worker_exit_are_safe() {
    let ctx = egui::Context::default();
    let source = source(PathBuf::from("video-initialization-test-only"));
    let mut browser = browser(&ctx, source.clone());
    browser.submit(PreviewAction::Video("tiny.bik".into()), false, false);
    let id = browser.request_id.unwrap();
    browser.cancel_primary();
    browser.receive_video_initialization(
        &ctx,
        Ok(Some(response(
            id,
            source,
            Ok(PreviewOutput::Video(Box::new(resource()))),
        ))),
    );
    assert!(browser.media.video().is_none());
    assert!(browser.catalog.is_none());
    browser.submit(PreviewAction::Video("tiny.bik".into()), false, false);
    browser.receive_video_initialization(&ctx, Err(anyhow::anyhow!("worker exited")));
    assert!(browser.request_id.is_none());
    assert!(browser.pending_request.is_none());
    assert_eq!(browser.error.as_deref(), Some("worker exited"));
}

#[test]
fn video_initialization_handoff_and_ui_poll_do_not_double_tick_transport() {
    let ctx = egui::Context::default();
    let source = source(PathBuf::from("video-initialization-test-only"));
    let mut browser = browser(&ctx, source.clone());
    browser.submit(PreviewAction::Video("tiny.bik".into()), false, false);
    let id = browser.request_id.unwrap();
    browser.receive_video_initialization(
        &ctx,
        Ok(Some(response(
            id,
            source,
            Ok(PreviewOutput::Video(Box::new(resource()))),
        ))),
    );
    assert_eq!(browser.smoke_video_snapshot()["transport"]["ticks"], 0);
    // Allow the real autonomous owner to settle without UI or logic calls.
    wait(|| {
        let snapshot = browser.smoke_video_snapshot();
        snapshot["initialization"]["stage"] == "uploading" && snapshot["decode_pending"].is_null()
    });
    let ticks = browser.smoke_video_snapshot()["transport"]["ticks"].clone();
    logic(&ctx, &mut browser);
    assert_eq!(browser.smoke_video_snapshot()["transport"]["ticks"], ticks);
    assert_eq!(
        browser.smoke_video_snapshot()["transport"]["texture_uploads"],
        0
    );
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        browser.poll(ui.ctx());
        browser.preview_video(ui);
    });
    output.textures_delta.clear();
    // A settled paused owner is idle. Consumers cannot create transport ticks.
    assert_eq!(browser.smoke_video_snapshot()["transport"]["ticks"], ticks);
    logic(&ctx, &mut browser);
    assert_eq!(browser.smoke_video_snapshot()["transport"]["ticks"], ticks);
}

fn ready_snapshot() -> Value {
    json!({"view":true,"request_pending":false,"failed":false,"error":null,
        "audio_error":null,"playing":false,"decode_pending":null,"warmup":null,
        "future_picture":null,"reached":true,"texture":true,"frame":0,"generation":1,
        "transport":{"upload_pending":null,"uploaded_frame":0,"uploaded_generation":1}})
}

#[test]
fn video_initialization_diagnostics_separate_loading_decoding_and_uploading() {
    let mut snapshot = json!({"view":false,"request_pending":true,"canvas":true,"error":null});
    assert_eq!(
        Browser::smoke_video_initialization_stage(&snapshot),
        "loading"
    );
    snapshot["canvas"] = false.into();
    assert_eq!(
        Browser::smoke_video_initialization_stage(&snapshot),
        "loading"
    );
    snapshot["request_pending"] = false.into();
    assert_eq!(
        Browser::smoke_video_initialization_stage(&snapshot),
        "awaiting-view"
    );
    snapshot = ready_snapshot();
    for field in ["decode_pending", "warmup", "future_picture"] {
        let mut pending = snapshot.clone();
        pending[field] = 0.into();
        assert_eq!(
            Browser::smoke_video_initialization_stage(&pending),
            "decoding"
        );
    }
    snapshot["reached"] = false.into();
    assert_eq!(
        Browser::smoke_video_initialization_stage(&snapshot),
        "decoding"
    );
    snapshot = ready_snapshot();
    snapshot["texture"] = false.into();
    assert_eq!(
        Browser::smoke_video_initialization_stage(&snapshot),
        "uploading"
    );
    snapshot = ready_snapshot();
    snapshot["transport"]["upload_pending"] = 0.into();
    assert_eq!(
        Browser::smoke_video_initialization_stage(&snapshot),
        "uploading"
    );
    snapshot = ready_snapshot();
    snapshot["transport"]["uploaded_generation"] = 2.into();
    assert_eq!(
        Browser::smoke_video_initialization_stage(&snapshot),
        "uploading"
    );
    snapshot = ready_snapshot();
    snapshot["transport"]["uploaded_frame"] = 1.into();
    assert_eq!(
        Browser::smoke_video_initialization_stage(&snapshot),
        "uploading"
    );
    snapshot = ready_snapshot();
    snapshot["canvas"] = false.into();
    assert_eq!(
        Browser::smoke_video_initialization_stage(&snapshot),
        "ready"
    );
    snapshot["playing"] = true.into();
    assert_eq!(
        Browser::smoke_video_initialization_stage(&snapshot),
        "awaiting-pause"
    );
    snapshot["error"] = "initialization failed".into();
    assert_eq!(
        Browser::smoke_video_initialization_stage(&snapshot),
        "failed"
    );
}
