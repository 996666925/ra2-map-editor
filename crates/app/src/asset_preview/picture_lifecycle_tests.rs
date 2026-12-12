use super::*;
use ra2_map_assets::preview::{
    picture_session::{PictureSample, PictureSession, PictureSessionFactory},
    picture_worker::{Header, Limits},
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Default)]
struct Factory {
    opens: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
    blocked: Arc<AtomicBool>,
    started: Arc<AtomicBool>,
}
struct Session {
    drops: Arc<AtomicUsize>,
    blocked: Arc<AtomicBool>,
    started: Arc<AtomicBool>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}
impl PictureSession for Session {
    fn header(&self) -> Header {
        Header {
            size: [2, 1],
            frames: 3,
        }
    }
    fn sample(
        &mut self,
        index: usize,
        _view: PictureView,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PictureSample> {
        self.started.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.blocked.load(Ordering::SeqCst) && !cancelled() {
            ensure!(Instant::now() < deadline, "test decoder timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
        ensure!(!cancelled(), "test decoder cancelled");
        Ok(PictureSample {
            header: self.header(),
            index,
            delay_ms: None,
            embedded_palette: false,
            rgba: [index as u8, 9, 8, 255].repeat(2),
        })
    }
}
impl PictureSessionFactory for Factory {
    fn open(
        &self,
        _main: &[u8],
        _mask: Option<&[u8]>,
        _limits: Limits,
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<Box<dyn PictureSession>> {
        self.opens.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Session {
            drops: self.drops.clone(),
            blocked: self.blocked.clone(),
            started: self.started.clone(),
        }))
    }
    fn memory_limit_bytes(&self) -> usize {
        256 << 20
    }
}
fn wait(mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < end, "lifecycle did not settle");
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn setup(ctx: &egui::Context) -> (ra2_map_assets::test_support::Fixture, Browser, Arc<Factory>) {
    let fixture = raster_fixture();
    std::fs::write(fixture.0.join("isolated.webp"), b"RIFF\0\0\0\0WEBP").unwrap();
    let factory = Arc::new(Factory::default());
    let mut b = browser(ctx);
    b.service = PreviewService::with_picture_factory(
        ctx.clone(),
        preview::PreviewLimits::default(),
        factory.clone(),
    )
    .unwrap();
    use_fixture(&mut b, &fixture);
    (fixture, b, factory)
}
fn show_once(ctx: &egui::Context, b: &mut Browser) {
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        b.show(ui, &mut String::new(), None);
    });
    output.textures_delta.clear();
}
#[test]
fn hiding_preview_releases_idle_picture_child_once_and_keeps_last_pixels() {
    let ctx = egui::Context::default();
    let (_fixture, mut b, factory) = setup(&ctx);
    b.select_at("isolated.webp".into(), AssetKind::Picture, 0);
    finish_preview_request(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    let previous = b.displayed.as_ref().unwrap().image.rgba.clone();
    b.hide();
    wait(|| factory.drops.load(Ordering::SeqCst) == 1);
    for _ in 0..30 {
        b.hide();
    }
    assert!(b.suspended_request.is_none());
    assert_eq!(b.displayed.as_ref().unwrap().image.rgba, previous);
    show_once(&ctx, &mut b);
    assert!(b.request_id.is_none());
    b.frame(1);
    finish_preview_request(&mut b, &ctx);
    assert_eq!(factory.opens.load(Ordering::SeqCst), 2);
    assert_eq!(b.displayed.as_ref().unwrap().metadata.index, 1);
}
#[test]
fn hiding_during_decode_cancels_then_reopening_resumes_exact_pending_selection() {
    let ctx = egui::Context::default();
    let (_fixture, mut b, factory) = setup(&ctx);
    factory.blocked.store(true, Ordering::SeqCst);
    b.select_at("isolated.webp".into(), AssetKind::Picture, 2);
    wait(|| factory.started.load(Ordering::SeqCst));
    b.hide();
    wait(|| factory.drops.load(Ordering::SeqCst) == 1);
    assert!(b.request_id.is_none());
    assert!(b.suspended_request.is_some());
    for _ in 0..10 {
        b.hide();
    }
    assert!(
        b.suspended_request.is_some(),
        "repeated hidden frames must not erase the pending selection"
    );
    factory.blocked.store(false, Ordering::SeqCst);
    show_once(&ctx, &mut b);
    finish_preview_request(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    assert_eq!(b.displayed.as_ref().unwrap().metadata.index, 2);
    assert_eq!(
        b.displayed.as_ref().unwrap().image.rgba,
        [2, 9, 8, 255].repeat(2)
    );
    assert_eq!(factory.opens.load(Ordering::SeqCst), 2);
}
#[test]
fn explicit_new_selection_discards_suspended_request_instead_of_reviving_old_pixels() {
    let ctx = egui::Context::default();
    let (_fixture, mut b, factory) = setup(&ctx);
    factory.blocked.store(true, Ordering::SeqCst);
    b.select_at("isolated.webp".into(), AssetKind::Picture, 2);
    wait(|| factory.started.load(Ordering::SeqCst));
    b.hide();
    wait(|| factory.drops.load(Ordering::SeqCst) == 1);
    b.open_name("unsupported.invalid-format".into(), 0);
    assert!(b.suspended_request.is_none());
    factory.blocked.store(false, Ordering::SeqCst);
    show_once(&ctx, &mut b);
    assert!(b.request_id.is_none());
    assert!(b.displayed.is_none());
    assert_eq!(factory.opens.load(Ordering::SeqCst), 1);
}

#[test]
fn playback_pause_does_not_consume_the_visibility_transition_or_destroy_the_pair() {
    let ctx = egui::Context::default();
    let (_fixture, mut b, factory) = setup(&ctx);
    b.select_at("isolated.webp".into(), AssetKind::Picture, 0);
    finish_preview_request(&mut b, &ctx);
    b.pause();
    assert!(b.preview_visible);
    b.frame(1);
    finish_preview_request(&mut b, &ctx);
    assert_eq!(factory.opens.load(Ordering::SeqCst), 1);
    assert_eq!(factory.drops.load(Ordering::SeqCst), 0);
    b.hide();
    wait(|| factory.drops.load(Ordering::SeqCst) == 1);
}
