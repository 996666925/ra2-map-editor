//! Included by model3d_tests: use the same raw GLB/VFS fixtures.
use super::super::sidecar_test_support::{Fault, TestFactory};
use super::*;
use crate::preview::{picture_session, picture_worker};
use std::sync::atomic::Ordering;

fn webp(pixel: [u8; 4]) -> Vec<u8> {
    test_webp([1, 1], &[([0, 0, 1, 1], 0, pixel.to_vec())])
}
fn raw_fixture() -> Fixture {
    let fixture = Fixture::with_startup_archives();
    let (doc, bin) = triangle();
    put(&fixture, "side.glb", doc, bin);
    fixture
}

#[test]
fn model_sidecar_signature_routes_all_slots_and_preserves_exact_vfs_bytes() {
    let fixture = raw_fixture();
    let bytes = webp([9, 23, 71, 128]);
    for suffix in ["texture", "normals", "mask"] {
        fs::write(fixture.0.join(format!("side.{suffix}.png")), &bytes).unwrap();
        // The extension winner must not cause a retry of this other asset.
        fs::write(
            fixture.0.join(format!("side.{suffix}.webp")),
            b"invalid fallback",
        )
        .unwrap();
    }
    let factory = Arc::new(TestFactory::default());
    let mut backend = backend(&fixture, PreviewLimits::default());
    backend.set_picture_factory(factory.clone());
    let scene = backend
        .decode_model_scene3d(&selection("side.glb"), &|| false)
        .unwrap();
    let model = scene.model.as_ref().unwrap();
    for texture in [
        &model.sidecars.base_color,
        &model.sidecars.normals,
        &model.sidecars.mask,
    ] {
        let texture = texture.as_ref().unwrap();
        assert_eq!(texture.image.rgba, [9, 23, 71, 128]);
        assert!(texture.name.ends_with(".png"));
        assert!(model.dependencies.iter().any(|d| d.name == texture.name
            && d.source == texture.source
            && d.bytes == bytes.len()));
    }
    assert_eq!(factory.counts(), [3, 3, 3]);
    assert_eq!(*factory.inputs.lock().unwrap(), vec![bytes; 3]);
    assert!(backend.isolated_picture.is_none());
    assert!(backend.pictures.is_empty());
}

#[test]
fn model_sidecar_signature_refuses_missing_factory_before_native_header_and_no_fallback() {
    let fixture = raw_fixture();
    // Deliberately invalid native WebP header, but a complete routing signature.
    fs::write(fixture.0.join("side.texture.png"), b"RIFFxxxxWEBPbroken").unwrap();
    fs::write(fixture.0.join("side.texture.webp"), webp([1, 2, 3, 255])).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let error = backend
        .decode_model(&selection("side.glb"), &|| false)
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("bounded Picture isolation factory"),
        "{error:#}"
    );
    let factory = Arc::new(TestFactory::default());
    factory.fault(Fault::Open);
    backend.set_picture_factory(factory.clone());
    let error = backend
        .decode_model(&selection("side.glb"), &|| false)
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("injected sidecar Open failure"),
        "{error:#}"
    );
    assert_eq!(factory.counts(), [1, 0, 0]);
    assert_eq!(factory.inputs.lock().unwrap()[0], b"RIFFxxxxWEBPbroken");
    let scene = backend
        .decode_model(
            &model3d::ModelSelection3d {
                load_sidecars: false,
                ..selection("side.glb")
            },
            &|| false,
        )
        .unwrap();
    assert_eq!(scene.dependencies.len(), 1);
    assert_eq!(factory.counts(), [1, 0, 0]);
}

#[test]
fn model_sidecar_png_signature_in_webp_filename_keeps_host_path() {
    let fixture = raw_fixture();
    fs::write(
        fixture.0.join("side.texture.webp"),
        test_picture(2, 1, None),
    )
    .unwrap();
    let factory = Arc::new(TestFactory::default());
    let mut backend = backend(&fixture, PreviewLimits::default());
    backend.set_picture_factory(factory.clone());
    let scene = backend
        .decode_model(&selection("side.glb"), &|| false)
        .unwrap();
    assert_eq!(scene.sidecars.base_color.as_ref().unwrap().image.width, 2);
    assert_eq!(factory.counts(), [0, 0, 0]);
}

#[test]
fn model_sidecar_failure_and_malformed_response_drop_child_and_allow_same_source_retry() {
    for (fault, expected) in [
        (Fault::Open, [1, 0, 0]),
        (Fault::Sample, [1, 1, 1]),
        (Fault::Dimensions, [1, 0, 1]),
        (Fault::Frames, [1, 0, 1]),
        (Fault::Index, [1, 1, 1]),
        (Fault::ResponseHeader, [1, 1, 1]),
        (Fault::Rgba, [1, 1, 1]),
    ] {
        let fixture = raw_fixture();
        fs::write(fixture.0.join("side.texture.webp"), webp([3, 5, 7, 255])).unwrap();
        let factory = Arc::new(TestFactory::default());
        factory.fault(fault);
        let mut backend = backend(&fixture, PreviewLimits::default());
        backend.set_picture_factory(factory.clone());
        assert!(
            backend
                .decode_model(&selection("side.glb"), &|| false)
                .is_err()
        );
        assert_eq!(factory.counts(), expected);
        factory.fault(Fault::None);
        fs::write(fixture.0.join("side.texture.webp"), webp([7, 5, 3, 255])).unwrap();
        let scene = backend
            .decode_model(&selection("side.glb"), &|| false)
            .unwrap();
        assert_eq!(
            scene.sidecars.base_color.as_ref().unwrap().image.rgba,
            [7, 5, 3, 255]
        );
        assert_eq!(factory.counts(), expected.map(|n| n + 1));
    }
}

#[test]
fn model_sidecar_cancel_before_during_open_and_after_sample_releases_and_recovers() {
    for (fault, expected) in [
        (Fault::CancelOpen, [1, 0, 1]),
        (Fault::CancelSample, [1, 1, 1]),
    ] {
        let fixture = raw_fixture();
        fs::write(fixture.0.join("side.texture.webp"), webp([1, 2, 3, 255])).unwrap();
        let factory = Arc::new(TestFactory::default());
        let mut backend = backend(&fixture, PreviewLimits::default());
        backend.set_picture_factory(factory.clone());
        assert!(
            backend
                .decode_model(&selection("side.glb"), &|| true)
                .is_err()
        );
        assert_eq!(factory.counts(), [0, 0, 0]);
        factory.fault(fault);
        assert!(
            backend
                .decode_model(&selection("side.glb"), &|| factory
                    .cancelled
                    .load(Ordering::SeqCst))
                .is_err()
        );
        assert_eq!(factory.counts(), expected);
        factory.cancelled.store(false, Ordering::SeqCst);
        factory.fault(Fault::None);
        assert!(
            backend
                .decode_model(&selection("side.glb"), &|| false)
                .is_ok()
        );
        assert_eq!(factory.counts(), expected.map(|n| n + 1));
    }
}

#[test]
fn model_sidecar_animation_limits_count_all_frames_but_retain_only_first() {
    let fixture = raw_fixture();
    let bytes = test_webp(
        [2, 1],
        &[
            ([0, 0, 2, 1], 17, [11, 22, 33, 255].repeat(2)),
            ([0, 0, 2, 1], 31, [44, 55, 66, 255].repeat(2)),
        ],
    );
    fs::write(fixture.0.join("side.texture.webp"), &bytes).unwrap();
    let factory = Arc::new(TestFactory::default());
    let mut backend = backend(
        &fixture,
        PreviewLimits {
            max_pixels: 4,
            max_frames: 2,
            ..PreviewLimits::default()
        },
    );
    backend.set_picture_factory(factory.clone());
    let scene = backend
        .decode_model(&selection("side.glb"), &|| false)
        .unwrap();
    assert_eq!(
        scene.sidecars.base_color.as_ref().unwrap().image.rgba,
        [11, 22, 33, 255].repeat(2)
    );
    assert_eq!(factory.counts(), [1, 1, 1]);
    backend.limits.max_pixels = 2;
    let error = backend
        .decode_model(&selection("side.glb"), &|| false)
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("cumulative decoded image pixel limit"),
        "{error:#}"
    );
    assert_eq!(factory.counts(), [2, 1, 2]);
}

#[test]
fn model_sidecar_shared_open_budget_rejects_before_factory_and_exact_boundary_succeeds() {
    let bytes = webp([2, 4, 6, 255]);
    let limits = PreviewLimits {
        max_pixels: 1,
        max_dimension: 1,
        ..PreviewLimits::default()
    };
    let worker_limits = picture_worker::Limits::from(limits);
    let extra = picture_session::open_host_bytes(bytes.len(), worker_limits).unwrap() - bytes.len();
    let retained = 12345 + bytes.len(); // prior geometry/textures plus this snapshot
    let factory = TestFactory::default();
    let mut budget = Budget {
        used: retained,
        limit: retained + extra - 1,
    };
    let error =
        sidecar::decode(&bytes, limits, &mut budget, Some(&factory), &|| false).unwrap_err();
    assert!(format!("{error:#}").contains(tr!(model.budget_glb_sidecar_open)));
    assert_eq!(factory.counts(), [0, 0, 0]);
    assert_eq!(budget.used, retained);
    budget.limit += 1;
    assert_eq!(
        sidecar::decode(&bytes, limits, &mut budget, Some(&factory), &|| false)
            .unwrap()
            .rgba,
        [2, 4, 6, 255]
    );
    assert_eq!(budget.used, retained + 4);
    assert_eq!(factory.counts(), [1, 1, 1]);
}

#[test]
fn model_sidecar_shared_sample_budget_rejects_before_sample_and_releases_phase_storage() {
    const CANVAS: usize = 128 * 128 * 4;
    let bytes = test_webp(
        [128, 128],
        &[([0, 0, 128, 128], 0, [13, 27, 49, 255].repeat(128 * 128))],
    );
    let limits = PreviewLimits {
        max_pixels: CANVAS / 4,
        max_dimension: 128,
        ..PreviewLimits::default()
    };
    let extra = picture_session::sample_host_bytes(bytes.len(), CANVAS).unwrap() - bytes.len();
    let retained = (3 << 20) + bytes.len();
    let factory = TestFactory::default();
    let mut budget = Budget {
        used: retained,
        limit: retained + extra - 1,
    };
    let error =
        sidecar::decode(&bytes, limits, &mut budget, Some(&factory), &|| false).unwrap_err();
    assert!(
        format!("{error:#}").contains(tr!(model.budget_glb_sidecar_sample)),
        "{error:#}"
    );
    assert_eq!(factory.counts(), [1, 0, 1]);
    assert_eq!(budget.used, retained);
    budget.limit += 1;
    assert_eq!(
        sidecar::decode(&bytes, limits, &mut budget, Some(&factory), &|| false)
            .unwrap()
            .rgba
            .len(),
        CANVAS
    );
    assert_eq!(budget.used, retained + CANVAS);
    assert_eq!(factory.counts(), [2, 1, 2]);
}

#[test]
fn model_sidecar_request_drops_previous_raster_child_before_model_resolution() {
    use crate::preview::picture_session::PictureSessionFactory;
    let fixture = raw_fixture();
    let factory = TestFactory::default();
    let bytes = webp([1, 2, 3, 255]);
    let mut backend = backend(&fixture, PreviewLimits::default());
    backend.isolated_picture = Some(
        factory
            .open(&bytes, None, backend.limits.into(), &|| false)
            .unwrap(),
    );
    assert_eq!(factory.counts(), [1, 0, 0]);
    assert!(
        backend
            .decode_model(&selection("side.glb"), &|| false)
            .is_ok()
    );
    assert_eq!(factory.counts(), [1, 0, 1]);
    assert!(backend.isolated_picture.is_none());
}

#[test]
fn model_sidecar_corrupt_webp_error_keeps_published_scene_and_reload_reads_replacement() {
    let fixture = raw_fixture();
    let path = fixture.0.join("side.texture.png");
    fs::write(&path, webp([7, 13, 23, 255])).unwrap();
    let factory = Arc::new(TestFactory::default());
    let mut backend = backend(&fixture, PreviewLimits::default());
    backend.set_picture_factory(factory.clone());
    let previous = backend
        .decode_model(&selection("side.glb"), &|| false)
        .unwrap();
    fs::write(&path, b"RIFFxxxxWEBPbroken").unwrap();
    let error = backend
        .decode_model(&selection("side.glb"), &|| false)
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("GLB sidecar isolated Open"),
        "{error:#}"
    );
    assert_eq!(factory.counts(), [2, 1, 1]);
    assert_eq!(
        previous.sidecars.base_color.as_ref().unwrap().image.rgba,
        [7, 13, 23, 255]
    );
    fs::write(&path, webp([23, 13, 7, 255])).unwrap();
    let recovered = backend
        .decode_model(&selection("side.glb"), &|| false)
        .unwrap();
    assert_eq!(
        recovered.sidecars.base_color.as_ref().unwrap().image.rgba,
        [23, 13, 7, 255]
    );
    assert_eq!(factory.counts(), [3, 2, 2]);
}

#[test]
fn model_sidecar_native_preflight_refuses_webp_and_large_service_pixel_limit_is_supported() {
    let bytes = webp([5, 11, 17, 255]);
    let limits = PreviewLimits {
        max_pixels: 32 << 20,
        ..PreviewLimits::default()
    };
    let mut budget = Budget {
        used: bytes.len(),
        limit: limits.max_cached_bytes,
    };
    assert!(preflight_picture(&bytes, limits, &mut 0, &budget, &|| false).is_err());
    let factory = TestFactory::default();
    assert_eq!(
        sidecar::decode(&bytes, limits, &mut budget, Some(&factory), &|| false)
            .unwrap()
            .rgba,
        [5, 11, 17, 255]
    );
    assert_eq!(factory.counts(), [1, 1, 1]);
}
