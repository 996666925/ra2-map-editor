use super::*;
use crate::preview::{
    picture_session::{self, PictureSample, PictureSession, PictureSessionFactory},
    picture_worker::{self as wire, Header, Limits, Response},
};
use std::sync::atomic::{AtomicUsize, Ordering};
use vera20k_core::assets::picture_file::{encode_frames, test_webp};

#[derive(Default)]
pub(super) struct TestFactory {
    pub opens: Arc<AtomicUsize>,
    pub samples: Arc<AtomicUsize>,
    pub drops: Arc<AtomicUsize>,
}
struct TestSession {
    worker: wire::TestWorker,
    header: Header,
    limits: Limits,
    samples: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}
impl Drop for TestSession {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}
impl PictureSession for TestSession {
    fn header(&self) -> Header {
        self.header
    }
    fn sample(
        &mut self,
        index: usize,
        view: PictureView,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PictureSample> {
        anyhow::ensure!(!cancelled(), "test session cancelled");
        self.samples.fetch_add(1, Ordering::SeqCst);
        let packet = self.worker.exchange(wire::encode_sample(1, index, view)?)?;
        match wire::decode_response(&packet, self.limits)? {
            Response::Image {
                header,
                index,
                delay_ms,
                embedded_palette,
                rgba,
                ..
            } => Ok(PictureSample {
                header,
                index,
                delay_ms,
                embedded_palette,
                rgba,
            }),
            Response::Error { message, .. } => anyhow::bail!(message),
            _ => anyhow::bail!("unexpected test response"),
        }
    }
}
impl PictureSessionFactory for TestFactory {
    fn open(
        &self,
        main: &[u8],
        mask: Option<&[u8]>,
        limits: Limits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Box<dyn PictureSession>> {
        anyhow::ensure!(!cancelled(), "test factory cancelled");
        self.opens.fetch_add(1, Ordering::SeqCst);
        let mut worker = wire::TestWorker::default();
        let packet = worker.exchange(wire::encode_open(1, limits, main, mask)?)?;
        let header = match wire::decode_response(&packet, limits)? {
            Response::Opened { header, .. } => header,
            Response::Error { message, .. } => anyhow::bail!(message),
            _ => anyhow::bail!("unexpected test open response"),
        };
        Ok(Box::new(TestSession {
            worker,
            header,
            limits,
            samples: self.samples.clone(),
            drops: self.drops.clone(),
        }))
    }
    fn memory_limit_bytes(&self) -> usize {
        256 << 20
    }
}

#[test]
fn signature_routing_is_extension_independent_and_default_host_refuses_native_decode() {
    let fixture = Fixture::with_startup_archives();
    let bytes = test_webp([2, 1], &[([0, 0, 2, 1], 0, [7, 23, 91, 255].repeat(2))]);
    assert!(picture_session::is_webp(&bytes));
    fs::write(fixture.0.join("hidden.png"), &bytes).unwrap();
    let mut bare = Backend::open(&source(&fixture), PreviewLimits::default(), &|| false).unwrap();
    let error = bare
        .decode(&selection(AssetKind::Picture, "hidden.png", 0), &|| false)
        .err()
        .unwrap();
    assert!(error.to_string().contains("隔离解码器"), "{error:#}");
    assert!(bare.cached_picture_names().is_empty());
    let factory = Arc::new(TestFactory::default());
    bare.set_picture_factory(factory.clone());
    assert_eq!(
        bare.decode(&selection(AssetKind::Picture, "hidden.png", 0), &|| false)
            .unwrap()
            .image
            .rgba,
        [7, 23, 91, 255].repeat(2)
    );
    assert_eq!(factory.opens.load(Ordering::SeqCst), 1);
    assert!(bare.cached_picture_names().is_empty());
}

#[test]
fn webp_only_in_mask_isolates_complete_pair_and_reuses_one_session() {
    let fixture = Fixture::with_startup_archives();
    fs::write(
        fixture.0.join("pair.png"),
        encode_frames(2, 1, &[[1, 2, 3, 255].repeat(2)]).unwrap(),
    )
    .unwrap();
    fs::write(
        fixture.0.join("pair.mask.png"),
        test_webp([2, 1], &[([0, 0, 2, 1], 0, [19, 27, 88, 255].repeat(2))]),
    )
    .unwrap();
    let factory = Arc::new(TestFactory::default());
    let mut b = Backend::open(&source(&fixture), PreviewLimits::default(), &|| false).unwrap();
    b.set_picture_factory(factory.clone());
    let mut request = selection(AssetKind::Picture, "pair.png", 0);
    for (view, value) in [
        (PictureView::MaskRed, 19),
        (PictureView::MaskGreen, 27),
        (PictureView::MaskBlue, 88),
    ] {
        request.options.picture_view = view;
        assert_eq!(
            b.decode(&request, &|| false).unwrap().image.rgba,
            [value, value, value, 255].repeat(2)
        );
    }
    assert_eq!(factory.opens.load(Ordering::SeqCst), 1);
    assert!(b.cached_picture_names().is_empty());
    b.reopen_sources().unwrap();
    assert_eq!(factory.drops.load(Ordering::SeqCst), 1);
    b.decode(&request, &|| false).unwrap();
    assert_eq!(factory.opens.load(Ordering::SeqCst), 2);
    b.decode(&selection(AssetKind::Shp, "gi.shp", 0), &|| false)
        .unwrap();
    assert_eq!(factory.drops.load(Ordering::SeqCst), 2);
}

#[test]
fn changed_source_snapshot_and_error_never_reuse_old_child() {
    let fixture = Fixture::with_startup_archives();
    let write = |color| {
        fs::write(
            fixture.0.join("test.webp"),
            test_webp([2, 1], &[([0, 0, 2, 1], 0, [color, 8, 9, 255].repeat(2))]),
        )
        .unwrap()
    };
    write(1);
    let factory = Arc::new(TestFactory::default());
    let mut b = Backend::open(&source(&fixture), PreviewLimits::default(), &|| false).unwrap();
    b.set_picture_factory(factory.clone());
    let mut request = selection(AssetKind::Picture, "test.webp", 0);
    assert_eq!(b.decode(&request, &|| false).unwrap().image.rgba[0], 1);
    write(7);
    assert_eq!(b.decode(&request, &|| false).unwrap().image.rgba[0], 1);
    b.reopen_sources().unwrap();
    assert_eq!(b.decode(&request, &|| false).unwrap().image.rgba[0], 7);
    request.index = 9;
    assert!(b.decode(&request, &|| false).is_err());
    assert_eq!(factory.drops.load(Ordering::SeqCst), 2);
    request.index = 0;
    assert_eq!(b.decode(&request, &|| false).unwrap().image.rgba[0], 7);
    assert_eq!(factory.opens.load(Ordering::SeqCst), 3);
}

#[test]
fn host_admission_counts_sources_packet_and_output_copy_at_exact_boundary() {
    let mut limits = Limits::from(PreviewLimits::default());
    let sources = 123456;
    let header = Header {
        size: [512, 256],
        frames: 2,
    };
    limits.max_cached_bytes = picture_session::open_host_bytes(sources, limits).unwrap();
    assert!(picture_session::admit_open(sources, limits).is_ok());
    limits.max_cached_bytes -= 1;
    assert!(picture_session::admit_open(sources, limits).is_err());
    assert_eq!(
        picture_session::sample_host_bytes(sources, 512 * 256 * 4).unwrap(),
        sources + 3 * 512 * 256 * 4 + picture_session::HOST_PROTOCOL_BYTES
    );
    limits.max_cached_bytes = picture_session::sample_host_bytes(sources, 512 * 256 * 4).unwrap();
    assert!(picture_session::admit_sample(sources, header, limits).is_ok());
    limits.max_cached_bytes -= 1;
    assert!(picture_session::admit_sample(sources, header, limits).is_err());
    assert!(picture_session::open_host_bytes(usize::MAX, limits).is_err());
    assert!(picture_session::sample_host_bytes(1, usize::MAX).is_err());
}

#[test]
fn idle_cancel_and_source_refresh_release_session_on_worker_thread() {
    let fixture = Fixture::with_startup_archives();
    fs::write(
        fixture.0.join("test.webp"),
        test_webp([2, 1], &[([0, 0, 2, 1], 0, [1, 2, 3, 255].repeat(2))]),
    )
    .unwrap();
    let factory = Arc::new(TestFactory::default());
    let service = PreviewService::with_picture_factory(
        egui::Context::default(),
        PreviewLimits::default(),
        factory.clone(),
    )
    .unwrap();
    let make_request = || {
        request(
            source(&fixture),
            PreviewAction::Decode(selection(AssetKind::Picture, "test.webp", 0)),
        )
    };
    service.request(make_request()).unwrap();
    assert!(receive(&service).result.is_ok());
    service.cancel();
    let deadline = Instant::now() + Duration::from_secs(3);
    while factory.drops.load(Ordering::SeqCst) == 0 {
        assert!(
            Instant::now() < deadline,
            "idle cancellation did not drop child"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    service.request(make_request()).unwrap();
    assert!(receive(&service).result.is_ok());
    let mut refresh = make_request();
    refresh.refresh = true;
    service.request(refresh).unwrap();
    assert!(receive(&service).result.is_ok());
    assert_eq!(factory.opens.load(Ordering::SeqCst), 3);
    assert_eq!(factory.drops.load(Ordering::SeqCst), 2);
}

#[test]
fn reopening_after_failed_frame_reserves_the_still_displayed_rgba() {
    let fixture = Fixture::with_startup_archives();
    let bytes = test_webp([2, 1], &[([0, 0, 2, 1], 0, [1, 2, 3, 255].repeat(2))]);
    fs::write(fixture.0.join("retry.webp"), &bytes).unwrap();
    let factory = Arc::new(TestFactory::default());
    let mut limits = PreviewLimits {
        max_pixels: 2,
        max_dimension: 2,
        ..PreviewLimits::default()
    };
    let required = picture_session::open_host_bytes(bytes.len(), Limits::from(limits)).unwrap();
    assert_eq!(
        required,
        2 * bytes.len() + 8 + picture_session::HOST_PROTOCOL_BYTES
    );
    limits.max_cached_bytes = required;
    let mut b = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    b.set_picture_factory(factory.clone());
    let mut selected = selection(AssetKind::Picture, "retry.webp", 0);
    let old = b.decode(&selected, &|| false).unwrap();
    selected.index = 9;
    assert!(b.decode(&selected, &|| false).is_err());
    assert_eq!(old.image.rgba, [1, 2, 3, 255].repeat(2));
    selected.index = 0;
    assert_eq!(
        b.decode(&selected, &|| false).unwrap().image.rgba,
        old.image.rgba
    );
    assert_eq!(factory.opens.load(Ordering::SeqCst), 2);
    limits.max_cached_bytes -= 1;
    let mut insufficient = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    insufficient.set_picture_factory(factory.clone());
    assert!(insufficient.decode(&selected, &|| false).is_err());
    assert_eq!(
        factory.opens.load(Ordering::SeqCst),
        2,
        "insufficient reservation must reject before opening a child"
    );
}
