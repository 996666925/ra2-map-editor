use super::*;
use ra2_map_assets::preview::scene3d::Vertex3d;

fn part(role: PartRole3d, poses: Vec<[[f32; 4]; 4]>) -> Part3d {
    Part3d {
        role,
        name: "part".into(),
        vertices: Vec::new(),
        indices: Vec::new(),
        poses,
        bounds: None,
        animation_bounds: None,
        normals_mode: 4,
    }
}
fn scene() -> Scene3d {
    let mut triangle = part(PartRole3d::Body, Vec::new());
    triangle.vertices = vec![
        Vertex3d {
            position: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            game_normal: [0.0, 0.0, 1.0],
            color_index: 1,
            normal_index: 253
        };
        3
    ];
    triangle.indices = vec![0, 1, 2];
    Scene3d {
        model: None,
        name: "test".into(),
        source: "fixture".into(),
        palette_name: "test.pal".into(),
        palette_source: "fixture".into(),
        palette: [[255; 4]; 256],
        vpl: vec![[1; 256]; 32],
        parts: vec![triangle],
        frame_count: 1,
        voxel_count: 1,
        geometry_bytes: 0,
        dependencies: Vec::new(),
        warnings: Vec::new(),
    }
}
fn close(a: Mat4, b: Mat4) {
    for (x, y) in a.to_cols_array().into_iter().zip(b.to_cols_array()) {
        assert!((x - y).abs() < 1.0e-5, "{x} != {y}");
    }
}

#[test]
fn pose_combines_real_frame_and_raw_origin_role_rotation() {
    let a = Mat4::from_translation(Vec3::new(3.0, 4.0, 5.0));
    let b = Mat4::from_translation(Vec3::new(-2.0, 1.0, 7.0));
    for role in [PartRole3d::Body, PartRole3d::Turret, PartRole3d::Barrel] {
        let p = part(role, vec![a.to_cols_array_2d(), b.to_cols_array_2d()]);
        let yaw = 0.7;
        let pitch = 0.3;
        let rotation = match role {
            PartRole3d::Body => Mat4::IDENTITY,
            PartRole3d::Turret => Mat4::from_rotation_z(yaw),
            PartRole3d::Barrel => Mat4::from_rotation_z(yaw) * Mat4::from_rotation_y(pitch),
        };
        close(
            Mat4::from_cols_array_2d(&part_matrix(&p, 3, yaw, pitch)),
            rotation * b,
        );
        close(
            Mat4::from_cols_array_2d(&part_matrix(&p, 2, yaw, pitch)),
            rotation * a,
        );
    }
}
#[test]
fn missing_singular_non_affine_or_nonfinite_pose_has_safe_consistent_fallback() {
    let mut bad = Mat4::IDENTITY;
    bad.x_axis.w = 0.2;
    let mut nan = Mat4::IDENTITY;
    nan.w_axis.z = f32::NAN;
    let huge = Mat4::from_translation(Vec3::splat(2.0e7));
    for poses in [
        vec![],
        vec![Mat4::ZERO.to_cols_array_2d()],
        vec![bad.to_cols_array_2d()],
        vec![nan.to_cols_array_2d()],
        vec![huge.to_cols_array_2d()],
    ] {
        let p = part(PartRole3d::Barrel, poses);
        close(
            Mat4::from_cols_array_2d(&part_matrix(&p, usize::MAX, f32::NAN, f32::INFINITY)),
            Mat4::IDENTITY,
        );
    }
}
#[test]
fn native_lut_basis_matches_pinned_oracle_and_uses_vxl_owner_mode() {
    // VERA d95a671 tools/voxel_oracle/lighting.json, flat facing step zero.
    // These native rows include both the asymmetric camera and facing basis.
    let rows = [
        1060421071, 3207941114, 0, 0, 1052074118, 1052037707, 1063103350, 0, 3206347780,
        3206316265, 1056968322, 0,
    ]
    .map(f32::from_bits);
    let oracle = Mat3::from_cols(
        Vec3::new(rows[0], rows[4], rows[8]),
        Vec3::new(rows[1], rows[5], rows[9]),
        Vec3::new(rows[2], rows[6], rows[10]),
    );
    let basis = lighting_rotation(PartRole3d::Body, 0.0, 0.0);
    for (a, b) in basis
        .to_cols_array()
        .into_iter()
        .zip(oracle.to_cols_array())
    {
        assert!((a - b).abs() <= 1.0e-6);
    }
    let ra2 = ra2_map_voxel::vxl_normals::blinn_phong_pages(4, basis, Default::default());
    let ts = ra2_map_voxel::vxl_normals::blinn_phong_pages(2, basis, Default::default());
    assert_eq!((ra2[1], ra2[4], ra2[253]), (2, 2, 16));
    assert_eq!((ts[1], ts[4], ts[253]), (0, 8, 16));
    assert_ne!(
        ra2,
        ra2_map_voxel::vxl_normals::blinn_phong_pages(4, Mat3::IDENTITY, Default::default())
    );
}

#[test]
fn role_matrix_is_shared_by_geometry_fitting_and_hva_independent_lighting() {
    let native = lighting_rotation(PartRole3d::Body, 0.0, 0.0);
    let hva = Mat4::from_rotation_x(0.9) * Mat4::from_scale(Vec3::new(-2.0, 3.0, 4.0));
    for role in [PartRole3d::Body, PartRole3d::Turret, PartRole3d::Barrel] {
        let role_pose = Mat4::from_cols_array_2d(&role_matrix(role, 0.7, 0.3));
        let p = part(role, vec![hva.to_cols_array_2d()]);
        close(
            Mat4::from_cols_array_2d(&part_matrix(&p, 0, 0.7, 0.3)),
            role_pose * hva,
        );
        close(
            Mat4::from_mat3(lighting_rotation(role, 0.7, 0.3)),
            Mat4::from_mat3(native) * role_pose,
        );
        let rigid = part(role, vec![]);
        assert_ne!(
            part_matrix(&p, 0, 0.7, 0.3),
            part_matrix(&rigid, 0, 0.7, 0.3)
        );
        // LUT input has no HVA/frame argument: rotation, shear, reflection and
        // animation belong solely to the geometry/Studio normal path.
        close(
            Mat4::from_cols_array_2d(&role_matrix(role, f32::NAN, f32::INFINITY)),
            Mat4::IDENTITY,
        );
    }
}

#[test]
fn inverse_transpose_is_rescaled_without_losing_normal_direction() {
    let model = Mat4::from_scale(Vec3::new(1.0e7, 1.0e7, 1.0e-20));
    assert!(safe_pose(&model));
    let raw = Mat3::from_mat4(model).inverse().transpose();
    assert!(!(raw * Vec3::Z).length_squared().is_finite());
    let actual = Mat3::from_mat4(normal_matrix(model));
    assert!(actual.is_finite());
    assert!((actual * Vec3::Z - Vec3::Z).length() < 1.0e-6);
    assert!(actual.x_axis.x > 0.0 && actual.x_axis.x < 1.0e-26);
    let model = Mat4::from_rotation_z(0.4) * Mat4::from_scale(Vec3::new(-2.0, 3.0, 0.25));
    let expected = (Mat3::from_mat4(model).inverse().transpose() * Vec3::ONE).normalize();
    let actual = (Mat3::from_mat4(normal_matrix(model)) * Vec3::ONE).normalize();
    assert!((expected - actual).length() < 1.0e-6);
}

#[test]
fn studio_light_normalization_handles_large_small_and_invalid_vectors() {
    let mut frame = fixture_frame(Arc::new(scene()));
    let expected = Vec3::new(1.0, -2.0, 3.0).normalize();
    for scale in [1.0, 1.0e30, 1.0e-30] {
        frame.light_direction = (Vec3::new(1.0, -2.0, 3.0) * scale).to_array();
        let light = frame_uniform(&frame).light;
        assert!((Vec3::new(light[0], light[1], light[2]) - expected).length() < 1.0e-6);
    }
    assert!(stable_direction(Vec3::ZERO).is_none());
    assert!(stable_direction(Vec3::splat(f32::NAN)).is_none());
    assert!(stable_direction(Vec3::splat(f32::INFINITY)).is_none());
}

#[test]
fn support_preflight_rejects_webgl_limits_before_any_device_resources() {
    for format in [
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    ] {
        assert!(
            Renderer3d::check_support_limits(
                &wgpu::Limits::default(),
                wgpu::Features::empty(),
                format
            )
            .is_ok()
        );
    }
    let error = Renderer3d::check_support_limits(
        &wgpu::Limits::downlevel_webgl2_defaults(),
        wgpu::Features::empty(),
        wgpu::TextureFormat::Bgra8Unorm,
    )
    .unwrap_err();
    assert!(error.contains("max_storage_buffers_per_shader_stage"));
    let base = wgpu::Limits::default();
    for limits in [
        wgpu::Limits {
            max_uniform_buffer_binding_size: 1343,
            ..base.clone()
        },
        wgpu::Limits {
            max_storage_buffer_binding_size: 1023,
            ..base.clone()
        },
        wgpu::Limits {
            max_vertex_attributes: 4,
            ..base.clone()
        },
        wgpu::Limits {
            max_bindings_per_bind_group: 2,
            ..base.clone()
        },
        wgpu::Limits {
            max_color_attachment_bytes_per_sample: 7,
            ..base.clone()
        },
    ] {
        assert!(
            Renderer3d::check_support_limits(
                &limits,
                wgpu::Features::empty(),
                wgpu::TextureFormat::Bgra8Unorm
            )
            .is_err()
        );
    }
    for format in [
        wgpu::TextureFormat::Depth24PlusStencil8,
        wgpu::TextureFormat::Rgba8Uint,
    ] {
        assert!(Renderer3d::check_support_limits(&base, wgpu::Features::empty(), format).is_err());
    }
}

#[test]
fn physical_target_respects_device_fixed_edge_and_true_16m_pixel_caps() {
    assert_eq!(bounded_size([800, 600], 8192).unwrap(), [800, 600]);
    assert_eq!(bounded_size([4096, 4096], 8192).unwrap(), [4000, 4000]);
    assert_eq!(bounded_size([8192, 4096], 2048).unwrap(), [2048, 1024]);
    for size in [
        [u32::MAX, u32::MAX],
        [1, u32::MAX],
        [u32::MAX, 1],
        [8192, 100],
        [4001, 4001],
    ] {
        let actual = bounded_size(size, 8192).unwrap();
        assert!(actual.into_iter().all(|n| (1..=MAX_EDGE).contains(&n)));
        assert!(u64::from(actual[0]) * u64::from(actual[1]) <= MAX_PIXELS);
    }
    assert!(bounded_size([0, 1], 8192).is_err());
    assert!(bounded_size([1, 1], 0).is_err());
}
#[test]
fn gpu_uniform_and_vertex_abi_matches_wgsl() {
    assert_eq!(std::mem::size_of::<Vertex>(), 44);
    assert_eq!(std::mem::size_of::<AuxiliaryVertex>(), 28);
    assert_eq!(std::mem::size_of::<Uniform>(), 1344);
    assert_eq!(std::mem::offset_of!(Uniform, options), 240);
    assert_eq!(std::mem::offset_of!(Uniform, pages), 256);
    assert_eq!(std::mem::offset_of!(Uniform, ramp), 1280);
    assert_eq!(pack_rgba([1, 2, 3, 4]), 0x04030201);
}
#[test]
fn geometry_budget_checks_actual_arrays_not_untrusted_dto_byte_claim() {
    let mut scene = scene();
    let limits = wgpu::Limits::default();
    assert!(geometry_bytes(&scene, &limits).unwrap() > 0);
    scene.geometry_bytes = usize::MAX;
    assert!(geometry_bytes(&scene, &limits).is_ok());
    let mut low = limits.clone();
    low.max_buffer_size = 4;
    assert!(geometry_bytes(&scene, &low).is_err());
    let mut low = limits.clone();
    low.max_uniform_buffer_binding_size = 256;
    assert!(geometry_bytes(&scene, &low).is_err());
    let mut low = limits.clone();
    low.max_storage_buffer_binding_size = 1024;
    assert!(geometry_bytes(&scene, &low).is_err());
    scene.parts.clear();
    assert!(geometry_bytes(&scene, &limits).is_err());
}
#[test]
fn real_world_guides_have_nonzero_depth_geometry_and_disjoint_grid_axes_ranges() {
    let (v, grid, axes) = auxiliary_vertices(16.0);
    assert!(grid > 0 && grid % 2 == 0);
    assert_eq!(axes, 6);
    assert_eq!(v.len(), (grid + axes) as usize);
    assert!(v[..grid as usize].iter().all(|v| v.position[2] == 0.0));
    assert!(v[grid as usize..].iter().any(|v| v.position[2] > 0.0));
}
#[test]
fn png_conversion_unpremultiplies_alpha_and_preserves_opaque_rgb() {
    let mut bytes = [64, 32, 16, 128, 7, 8, 9, 255, 99, 99, 99, 0];
    unpremultiply_rgba(&mut bytes);
    assert_eq!(bytes, [128, 64, 32, 128, 7, 8, 9, 255, 0, 0, 0, 0]);
}
// Synthetic cache ownership and scheduling tests; no GPU resources or sleeps.
// Hooks coordinate exact worker phases without relying on scheduler timing.
const CLEANUP_TEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

#[test]
fn cleanup_request_is_bounded_and_capacity_one_coalesces_while_cache_is_locked() {
    let cache = Mutex::new(Cache::default());
    let pending = AtomicBool::new(false);
    let (wake, receiver) = mpsc::sync_channel(1);
    let mut owner = cache.lock().unwrap();
    let probe = Arc::new(());
    let weak = Arc::downgrade(&probe);
    owner.cleanup_probe = Some(probe);
    std::thread::scope(|scope| {
        let (returned, completed) = mpsc::channel();
        let cache = &cache;
        let pending = &pending;
        let wake = &wake;
        scope.spawn(move || {
            for _ in 0..1024 {
                request_cache_clear(cache, pending, wake).unwrap();
            }
            returned.send(()).unwrap();
        });
        let result = completed.recv_timeout(CLEANUP_TEST_TIMEOUT);
        // Unlock even on failure so a blocking regression cannot hang scope exit.
        drop(owner);
        result.expect("clear must not wait for the cache owner");
    });
    assert!(pending.load(Ordering::Acquire));
    assert!(
        weak.upgrade().is_some(),
        "notification alone does not destroy held cache"
    );
    assert_eq!(receiver.try_recv(), Ok(()));
    assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
    request_cache_clear(&cache, &pending, &wake).unwrap();
    assert!(!pending.load(Ordering::Acquire));
    assert!(
        weak.upgrade().is_none(),
        "fast path releases the cache reference"
    );
}

#[test]
fn cleanup_worker_handles_request_after_swap_before_unlock_without_another_frame() {
    let cache = Arc::new(Mutex::new(Cache::default()));
    let pending = Arc::new(AtomicBool::new(true));
    let (wake, receiver) = mpsc::sync_channel(1);
    let (entered, entry) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    let (done, completed) = mpsc::channel();
    let cache_worker = cache.clone();
    let pending_worker = pending.clone();
    let worker = std::thread::spawn(move || {
        cleanup_worker(
            cache_worker,
            pending_worker,
            receiver,
            || {
                entered.send(()).unwrap();
                resume.recv_timeout(CLEANUP_TEST_TIMEOUT).unwrap();
            },
            || {
                done.send(()).unwrap();
            },
        );
    });
    wake.try_send(()).unwrap();
    entry.recv_timeout(CLEANUP_TEST_TIMEOUT).unwrap();
    // Worker has swapped pending=false but still owns the mutex. Old code
    // stranded this request in its final check-to-unlock window.
    request_cache_clear(&cache, &pending, &wake).unwrap();
    assert!(pending.load(Ordering::Acquire));
    release.send(()).unwrap();
    completed.recv_timeout(CLEANUP_TEST_TIMEOUT).unwrap();
    entry.recv_timeout(CLEANUP_TEST_TIMEOUT).unwrap();
    assert!(!pending.load(Ordering::Acquire));
    release.send(()).unwrap();
    completed.recv_timeout(CLEANUP_TEST_TIMEOUT).unwrap();
    drop(wake);
    worker.join().unwrap();
}

#[test]
fn cleanup_worker_stale_wake_does_not_clear_new_prepare_cache() {
    let cache = Arc::new(Mutex::new(Cache::default()));
    let pending = Arc::new(AtomicBool::new(false));
    let (wake, receiver) = mpsc::sync_channel(1);
    let old = Arc::new(());
    let old_weak = Arc::downgrade(&old);
    cache.lock().unwrap().cleanup_probe = Some(old);
    // Fast path consumes pending, but its wake intentionally remains queued.
    request_cache_clear(&cache, &pending, &wake).unwrap();
    assert!(old_weak.upgrade().is_none());
    let new = Arc::new(());
    let new_weak = Arc::downgrade(&new);
    cache.lock().unwrap().cleanup_probe = Some(new);
    let (done, completed) = mpsc::channel();
    let cache_worker = cache.clone();
    let pending_worker = pending.clone();
    let worker = std::thread::spawn(move || {
        cleanup_worker(
            cache_worker,
            pending_worker,
            receiver,
            || {},
            || {
                done.send(()).unwrap();
            },
        );
    });
    completed.recv_timeout(CLEANUP_TEST_TIMEOUT).unwrap();
    assert!(
        new_weak.upgrade().is_some(),
        "stale wake must not evict new prepare"
    );
    assert!(!pending.load(Ordering::Acquire));
    drop(wake);
    worker.join().unwrap();
}

#[test]
fn cleanup_worker_releases_cache_reference_but_keeps_external_lease_valid() {
    let cache = Arc::new(Mutex::new(Cache::default()));
    let pending = Arc::new(AtomicBool::new(true));
    let lease = Arc::new(());
    let weak = Arc::downgrade(&lease);
    cache.lock().unwrap().cleanup_probe = Some(lease.clone());
    let (wake, receiver) = mpsc::sync_channel(1);
    let (done, completed) = mpsc::channel();
    let cache_worker = cache.clone();
    let pending_worker = pending.clone();
    let worker = std::thread::spawn(move || {
        cleanup_worker(
            cache_worker,
            pending_worker,
            receiver,
            || {},
            || {
                done.send(()).unwrap();
            },
        );
    });
    wake.try_send(()).unwrap();
    completed.recv_timeout(CLEANUP_TEST_TIMEOUT).unwrap();
    assert_eq!(Arc::strong_count(&lease), 1);
    assert!(weak.upgrade().is_some());
    drop(lease);
    assert!(weak.upgrade().is_none());
    drop(wake);
    worker.join().unwrap();
}

#[test]
fn cleanup_worker_disconnect_drains_queued_request_then_releases_shared_state() {
    let cache = Arc::new(Mutex::new(Cache::default()));
    let pending = Arc::new(AtomicBool::new(false));
    let weak_cache = Arc::downgrade(&cache);
    let weak_pending = Arc::downgrade(&pending);
    let probe = Arc::new(());
    let weak_probe = Arc::downgrade(&probe);
    let mut owner = cache.lock().unwrap();
    owner.cleanup_probe = Some(probe);
    let (exited, exit) = mpsc::channel();
    // Exercise the same factory and worker closure as production; the injected
    // spawner adds only a deterministic exit acknowledgement.
    let wake = spawn_cleanup_worker_with(cache.clone(), pending.clone(), |task| {
        std::thread::Builder::new()
            .spawn(move || {
                task();
                exited.send(()).unwrap();
            })
            .map(|_| ())
    })
    .unwrap();
    request_cache_clear(&cache, &pending, &wake).unwrap();
    drop(wake); // Exactly like renderer drop: no sender retained by the worker.
    drop(owner);
    drop(cache);
    drop(pending);
    exit.recv_timeout(CLEANUP_TEST_TIMEOUT).unwrap();
    assert!(weak_cache.upgrade().is_none());
    assert!(weak_pending.upgrade().is_none());
    assert!(weak_probe.upgrade().is_none());
}

#[test]
fn cleanup_worker_idle_disconnect_exits_and_startup_failure_is_returned() {
    let cache = Arc::new(Mutex::new(Cache::default()));
    let pending = Arc::new(AtomicBool::new(false));
    let (wake, receiver) = mpsc::sync_channel(1);
    let cache_worker = cache.clone();
    let pending_worker = pending.clone();
    let (exited, exit) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        cleanup_worker(cache_worker, pending_worker, receiver, || {}, || {});
        exited.send(()).unwrap();
    });
    drop(wake);
    exit.recv_timeout(CLEANUP_TEST_TIMEOUT).unwrap();
    worker.join().unwrap();
    assert_eq!(Arc::strong_count(&cache), 1);
    assert_eq!(Arc::strong_count(&pending), 1);
    let result = spawn_cleanup_worker_with(cache.clone(), pending.clone(), |_task| {
        Err(std::io::Error::other("synthetic thread creation failure"))
    });
    assert!(
        result
            .unwrap_err()
            .contains("synthetic thread creation failure")
    );
    assert_eq!(Arc::strong_count(&cache), 1);
    assert_eq!(Arc::strong_count(&pending), 1);
}

#[test]
fn cleanup_disconnect_is_reported_and_fast_path_still_releases_cache() {
    let cache = Mutex::new(Cache::default());
    let pending = AtomicBool::new(false);
    let probe = Arc::new(());
    let weak = Arc::downgrade(&probe);
    cache.lock().unwrap().cleanup_probe = Some(probe);
    let (wake, receiver) = mpsc::sync_channel(1);
    drop(receiver);
    assert!(
        request_cache_clear(&cache, &pending, &wake)
            .unwrap_err()
            .contains("disconnected")
    );
    assert!(weak.upgrade().is_none());
    assert!(!pending.load(Ordering::Acquire));
}

#[test]
fn cleanup_worker_recovers_poisoned_cache_and_services_request() {
    let cache = Arc::new(Mutex::new(Cache::default()));
    let pending = Arc::new(AtomicBool::new(true));
    let cache_panic = cache.clone();
    assert!(
        std::panic::catch_unwind(move || {
            let _owner = cache_panic.lock().unwrap();
            panic!("synthetic cache owner panic");
        })
        .is_err()
    );
    let (wake, receiver) = mpsc::sync_channel(1);
    let cache_worker = cache.clone();
    let pending_worker = pending.clone();
    let (done, completed) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        cleanup_worker(
            cache_worker,
            pending_worker,
            receiver,
            || {},
            || {
                done.send(()).unwrap();
            },
        );
    });
    wake.try_send(()).unwrap();
    completed.recv_timeout(CLEANUP_TEST_TIMEOUT).unwrap();
    assert!(!pending.load(Ordering::Acquire));
    drop(wake);
    worker.join().unwrap();
}

#[test]
fn pending_readback_slot_is_released_only_after_all_leases_drop() {
    let slots = Arc::new(AtomicUsize::new(1));
    let shared = Arc::new(ReadbackShared {
        state: Mutex::new(ReadbackState::Pending),
        slots: slots.clone(),
    });
    let callback_lease = shared.clone();
    let ticket = Readback3d { shared };
    drop(ticket);
    assert_eq!(slots.load(Ordering::Acquire), 1);
    drop(callback_lease);
    assert_eq!(slots.load(Ordering::Acquire), 0);
}

#[test]
fn discarded_callback_fails_pending_capture_without_overwriting_terminal_state() {
    use ra2_map_i18n::{Language, enter};
    let _chinese = enter(Language::Chinese);
    let slots = Arc::new(AtomicUsize::new(1));
    let shared = ReadbackShared {
        state: Mutex::new(ReadbackState::Pending),
        slots: slots.clone(),
    };
    shared.callback_discarded();
    {
        let state = shared.state.lock().unwrap();
        let ReadbackState::Failed(error) = &*state else {
            panic!("discarded callback did not fail its readback");
        };
        let chinese = error.to_string();
        assert_eq!(
            chinese,
            tr!(render.capture_callback_discarded_before_gpu_submission)
        );
        let _english = enter(Language::English);
        assert_eq!(
            error.to_string(),
            tr!(render.capture_callback_discarded_before_gpu_submission)
        );
        assert_ne!(error.to_string(), chinese);
    }
    shared.callback_discarded();
    *shared.state.lock().unwrap() = ReadbackState::Failed("original error".into());
    shared.callback_discarded();
    assert!(
        matches!(&*shared.state.lock().unwrap(), ReadbackState::Failed(e) if e.to_string() == "original error")
    );
    *shared.state.lock().unwrap() = ReadbackState::Consumed;
    shared.callback_discarded();
    assert!(matches!(
        *shared.state.lock().unwrap(),
        ReadbackState::Consumed
    ));
    drop(shared);
    assert_eq!(slots.load(Ordering::Acquire), 0);
}

fn gpu_wait<T>(future: impl std::future::Future<Output = T>) -> T {
    struct Wake(std::thread::Thread);
    impl std::task::Wake for Wake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::task::Waker::from(Arc::new(Wake(std::thread::current())));
    let mut context = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        match std::future::Future::poll(future.as_mut(), &mut context) {
            std::task::Poll::Ready(result) => break result,
            std::task::Poll::Pending => {
                assert!(std::time::Instant::now() < deadline, "GPU request timeout");
                std::thread::park_timeout(std::time::Duration::from_millis(10));
            }
        }
    }
}
fn gpu_device_with_limits(required_limits: wgpu::Limits) -> (wgpu::Device, wgpu::Queue) {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    gpu_wait(async {
        let adapter = instance.request_adapter(&Default::default()).await.unwrap();
        adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits,
                ..Default::default()
            })
            .await
            .unwrap()
    })
}
fn gpu_device() -> (wgpu::Device, wgpu::Queue) {
    gpu_device_with_limits(wgpu::Limits::default())
}
fn fixture_frame(scene: Arc<Scene3d>) -> Frame3d {
    Frame3d {
        scene,
        view_projection: Mat4::IDENTITY.to_cols_array_2d(),
        eye: [0.0, 0.0, 2.0],
        frame_index: 0,
        model_clip: None,
        model_seconds: 0.,
        model_game_frames: None,
        model_ground_pose: None,
        model_aircraft_pose: None,
        model_shadows: true,
        visible: Vec::new(),
        turret_yaw: 0.0,
        barrel_pitch: 0.0,
        style: Style3d::Game,
        remap: None,
        grid: false,
        axes: false,
        background: [0.0; 4],
        size: [64, 64],
        light_direction: [0.4, -0.6, 0.75],
        light_intensity: 1.0,
        ambient: 0.25,
    }
}
fn ticket(renderer: &Renderer3d) -> Readback3d {
    renderer.readbacks.fetch_add(1, Ordering::AcqRel);
    Readback3d {
        shared: Arc::new(ReadbackShared {
            state: Mutex::new(ReadbackState::Pending),
            slots: renderer.readbacks.clone(),
        }),
    }
}
fn await_capture(ticket: &Readback3d, device: &wgpu::Device) -> ReadbackImage3d {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if let Some(image) = ticket.try_take(device).unwrap() {
            return image;
        }
        assert!(std::time::Instant::now() < deadline, "GPU readback timeout");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}
#[test]
#[ignore = "requires a GPU adapter; validates actual WGSL/pipelines/depth/async mapping"]
fn gpu_geometry_depth_zero_vpl_and_callback_isolation() {
    let (device, queue) = gpu_device();
    let renderer = Renderer3d::new(&device, wgpu::TextureFormat::Bgra8Unorm);
    // Also validate the sRGB-host quad pipeline; captures always remain RGBA8.
    let _srgb_renderer = Renderer3d::new(&device, wgpu::TextureFormat::Bgra8UnormSrgb);
    let mut source = scene();
    source.palette[1] = [255, 0, 0, 255];
    source.palette[2] = [0, 0, 255, 255];
    source.vpl = vec![std::array::from_fn(|i| i as u8); 32];
    let mut front = part(PartRole3d::Body, vec![]);
    front.vertices = [[-0.8, -0.8, 0.2], [0.8, -0.8, 0.2], [0.0, 0.8, 0.2]]
        .into_iter()
        .map(|position| Vertex3d {
            position,
            normal: [0.0, 0.0, 1.0],
            game_normal: [0.0, 0.0, 1.0],
            color_index: 1,
            normal_index: 253,
        })
        .collect();
    front.indices = vec![0, 1, 2];
    let mut back = part(PartRole3d::Body, vec![]);
    back.vertices = front
        .vertices
        .iter()
        .copied()
        .map(|mut v| {
            v.position[2] = 0.8;
            v.color_index = 2;
            v
        })
        .collect();
    back.indices = vec![2, 1, 0]; // opposite winding must still render
    source.parts = vec![front, back];
    let source = Arc::new(source);
    let mut first = fixture_frame(source.clone());
    let first_ticket = ticket(&renderer);
    let mut encoder = device.create_command_encoder(&Default::default());
    let (a, warning) = renderer
        .prepare(
            &device,
            &queue,
            &mut encoder,
            &first,
            Some(&first_ticket.shared),
        )
        .unwrap();
    assert!(warning.is_none());
    first.visible = vec![false, true];
    let second_ticket = ticket(&renderer);
    let (b, _) = renderer
        .prepare(
            &device,
            &queue,
            &mut encoder,
            &first,
            Some(&second_ticket.shared),
        )
        .unwrap();
    assert!(Arc::ptr_eq(&a._scene, &b._scene));
    assert!(!Arc::ptr_eq(&a.target, &b.target));
    assert_eq!(Arc::strong_count(&source), 2); // cache only has Weak source
    queue.submit([encoder.finish()]);
    let red = await_capture(&first_ticket, &device);
    let blue = await_capture(&second_ticket, &device);
    let center = (32 * 64 + 32) * 4;
    assert_eq!(&red.rgba[center..center + 4], &[255, 0, 0, 255]); // near wins although drawn first
    assert_eq!(&blue.rgba[center..center + 4], &[0, 0, 255, 255]); // reverse winding, isolated uniform/target
    let mut zero = scene();
    zero.parts = vec![part(PartRole3d::Body, vec![])];
    zero.parts[0].vertices = source.parts[0].vertices.clone();
    zero.parts[0].indices = vec![0, 1, 2];
    zero.vpl = vec![[0; 256]; 32];
    let zero_frame = fixture_frame(Arc::new(zero));
    let zero_ticket = ticket(&renderer);
    let mut encoder = device.create_command_encoder(&Default::default());
    let _prepared = renderer
        .prepare(
            &device,
            &queue,
            &mut encoder,
            &zero_frame,
            Some(&zero_ticket.shared),
        )
        .unwrap();
    queue.submit([encoder.finish()]);
    let clear = await_capture(&zero_ticket, &device);
    assert_eq!(&clear.rgba[center..center + 4], &[0, 0, 0, 0]);
    renderer.clear();
    assert!(renderer.cache.lock().unwrap().scenes.is_empty());
    assert!(renderer.cache.lock().unwrap().targets.is_empty());
}
#[test]
fn frame_uniform_uses_real_house_ramp_and_studio_controls() {
    let mut frame = fixture_frame(Arc::new(scene()));
    frame.remap = Some([0, 255, 230]);
    frame.light_intensity = 0.6;
    frame.ambient = 0.35;
    let uniform = frame_uniform(&frame);
    assert_eq!(uniform.light[3], 0.6);
    assert_eq!(uniform.ambient[0], 0.35);
    assert_eq!(uniform.options[2], 1);
    let ramp = vera20k_core::rules::house_colors::build_scheme_ramp([0, 255, 230]);
    for (i, c) in ramp.into_iter().enumerate() {
        assert_eq!(uniform.ramp[i / 4][i % 4], pack_rgba([c.r, c.g, c.b, c.a]));
    }
    frame.light_direction = [f32::NAN; 3];
    frame.ambient = f32::NAN;
    let uniform = frame_uniform(&frame);
    assert!(uniform.light.iter().all(|x| x.is_finite()));
    assert_eq!(uniform.ambient[0], 0.25);
}

fn capture_center(
    renderer: &Renderer3d,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    frame: &Frame3d,
) -> [u8; 4] {
    let ticket = ticket(renderer);
    let mut encoder = device.create_command_encoder(&Default::default());
    let _prepared = renderer
        .prepare(device, queue, &mut encoder, frame, Some(&ticket.shared))
        .unwrap();
    queue.submit([encoder.finish()]);
    let image = await_capture(&ticket, device);
    image.rgba[(32 * 64 + 32) * 4..(32 * 64 + 32) * 4 + 4]
        .try_into()
        .unwrap()
}

fn visible_scene() -> Scene3d {
    let mut scene = scene();
    for (v, p) in scene.parts[0].vertices.iter_mut().zip([
        [-0.8, -0.8, 0.2],
        [0.8, -0.8, 0.2],
        [0.0, 0.8, 0.2],
    ]) {
        v.position = p;
    }
    scene
}

#[test]
#[ignore = "requires a GPU adapter; VPL source zero and final zero cutout"]
fn gpu_vpl_maps_source_zero_before_applying_final_transparency() {
    let (device, queue) = gpu_device();
    let renderer = Renderer3d::try_new(&device, wgpu::TextureFormat::Bgra8Unorm).unwrap();
    let mut source = visible_scene();
    source.palette[7] = [51, 102, 153, 255];
    for v in &mut source.parts[0].vertices {
        v.color_index = 0;
    }
    source.vpl = vec![[0; 256]; 32];
    source.vpl[16][0] = 7;
    assert_eq!(
        capture_center(&renderer, &device, &queue, &fixture_frame(Arc::new(source))),
        [51, 102, 153, 255]
    );
    let mut source = visible_scene();
    source.vpl = vec![[0; 256]; 32];
    assert_eq!(
        capture_center(&renderer, &device, &queue, &fixture_frame(Arc::new(source))),
        [0; 4]
    );
    let mut source = visible_scene();
    for v in &mut source.parts[0].vertices {
        v.color_index = 0;
    }
    let mut frame = fixture_frame(Arc::new(source));
    frame.style = Style3d::Unlit;
    assert_eq!(capture_center(&renderer, &device, &queue, &frame), [0; 4]);
}

#[test]
#[ignore = "requires a GPU adapter; native camera/mode oracle, excludes rotated HVA"]
fn gpu_native_lut_basis_owner_mode_and_cache_key() {
    let (device, queue) = gpu_device();
    let renderer = Renderer3d::try_new(&device, wgpu::TextureFormat::Bgra8Unorm).unwrap();
    let mut source = visible_scene();
    source.parts[0].normals_mode = 4; // supplied by assets from VXL limb zero
    source.parts[0].poses = vec![
        Mat4::IDENTITY.to_cols_array_2d(),
        Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2).to_cols_array_2d(),
    ];
    for v in &mut source.parts[0].vertices {
        v.normal_index = 1;
    }
    source.vpl = (0..32).map(|page| [page + 1; 256]).collect();
    for (i, color) in source.palette.iter_mut().enumerate() {
        *color = [i as u8, 91, 173, 255];
    }
    let mut frame = fixture_frame(Arc::new(source));
    assert_eq!(
        capture_center(&renderer, &device, &queue, &frame),
        [3, 91, 173, 255]
    ); // native mode4 page2
    frame.frame_index = 1;
    assert_eq!(
        capture_center(&renderer, &device, &queue, &frame),
        [3, 91, 173, 255]
    ); // HVA cannot rotate LUT
    let cache = renderer.cache.lock().unwrap();
    let gpu = cache.scenes[0].parts[0].as_ref().unwrap();
    let basis = lighting_rotation(PartRole3d::Body, 0.0, 0.0);
    assert_eq!(native_pages(gpu, 2, basis)[1], 0);
    assert_eq!(native_pages(gpu, 4, basis)[1], 2); // mode participates in cache key
    drop(cache);
    let mut source = visible_scene();
    source.parts[0].normals_mode = 2;
    for v in &mut source.parts[0].vertices {
        v.normal_index = 1;
    }
    source.vpl = (0..32).map(|page| [page + 1; 256]).collect();
    source.palette[1] = [201, 72, 33, 255];
    assert_eq!(
        capture_center(&renderer, &device, &queue, &fixture_frame(Arc::new(source))),
        [201, 72, 33, 255]
    );
}

#[test]
#[ignore = "requires a GPU adapter; extreme finite inverse transpose and tiny normals"]
fn gpu_stable_normalization_preserves_extreme_normal_directions() {
    let (device, queue) = gpu_device();
    let renderer = Renderer3d::try_new(&device, wgpu::TextureFormat::Bgra8Unorm).unwrap();
    for (scale, normal, expected) in [
        (
            Vec3::new(1.0e7, 1.0e7, 1.0e-20),
            Vec3::Z,
            [128, 128, 255, 255],
        ),
        (
            Vec3::ONE,
            Vec3::new(1.0e-30, 0.0, 0.0),
            [255, 128, 128, 255],
        ),
    ] {
        let mut source = visible_scene();
        source.parts[0].poses = vec![Mat4::from_scale(scale).to_cols_array_2d()];
        for v in &mut source.parts[0].vertices {
            v.normal = normal.to_array();
            v.game_normal = Vec3::Z.to_array();
        }
        let mut frame = fixture_frame(Arc::new(source));
        frame.style = Style3d::Normals;
        frame.view_projection = (Mat4::from_translation(Vec3::new(0.0, 0.0, 0.5))
            * Mat4::from_scale(Vec3::new(1.0 / scale.x, 1.0 / scale.y, 1.0)))
        .to_cols_array_2d();
        let pixel = capture_center(&renderer, &device, &queue, &frame);
        for (actual, expected) in pixel.into_iter().zip(expected) {
            assert!(actual.abs_diff(expected) <= 1, "{pixel:?}");
        }
    }
}

#[test]
#[ignore = "requires a GPU adapter; actual callback Drop preserves Mapping and Consumed"]
fn gpu_callback_drop_only_cancels_unsubmitted_pending_readback() {
    let (device, queue) = gpu_device();
    let renderer = Arc::new(Renderer3d::try_new(&device, wgpu::TextureFormat::Bgra8Unorm).unwrap());
    let frame = Arc::new(fixture_frame(Arc::new(visible_scene())));
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64.0, 64.0));
    let (callback, ticket) = renderer
        .callback_with_readback(rect, frame.clone())
        .unwrap();
    let retained = callback.clone();
    drop(callback);
    assert!(matches!(
        *ticket.shared.state.lock().unwrap(),
        ReadbackState::Pending
    ));
    drop(retained);
    assert!(
        matches!(&*ticket.shared.state.lock().unwrap(), ReadbackState::Failed(e)
        if e.to_string() == tr!(render.capture_callback_discarded_before_gpu_submission))
    );
    drop(ticket);
    let (callback, ticket) = renderer
        .callback_with_readback(rect, frame.clone())
        .unwrap();
    let mut encoder = device.create_command_encoder(&Default::default());
    let _prepared = renderer
        .prepare(&device, &queue, &mut encoder, &frame, Some(&ticket.shared))
        .unwrap();
    assert!(matches!(
        *ticket.shared.state.lock().unwrap(),
        ReadbackState::Mapping { .. }
    ));
    drop(callback); // queued on-submit map must survive callback destruction
    assert!(matches!(
        *ticket.shared.state.lock().unwrap(),
        ReadbackState::Mapping { .. }
    ));
    queue.submit([encoder.finish()]);
    await_capture(&ticket, &device);
    ticket.shared.callback_discarded();
    assert!(matches!(
        *ticket.shared.state.lock().unwrap(),
        ReadbackState::Consumed
    ));
    drop(ticket);
    assert_eq!(renderer.readbacks.load(Ordering::Acquire), 0);
}

#[test]
#[ignore = "requires a GPU adapter; unsupported-device preflight creates no invalid GPU resources"]
fn gpu_unsupported_device_returns_error_before_layout_creation() {
    let (device, _queue) = gpu_device_with_limits(wgpu::Limits::downlevel_webgl2_defaults());
    let errors = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = Renderer3d::try_new(&device, wgpu::TextureFormat::Bgra8Unorm);
    assert!(matches!(result, Err(e) if e.contains("max_storage_buffers_per_shader_stage")));
    assert!(gpu_wait(errors.pop()).is_none());
    let (device, _queue) = gpu_device();
    let errors = device.push_error_scope(wgpu::ErrorFilter::Validation);
    assert!(Renderer3d::try_new(&device, wgpu::TextureFormat::Rgba8Uint).is_err());
    assert!(gpu_wait(errors.pop()).is_none());
}

#[path = "asset_preview3d_tests/native_raster.rs"]
mod native_raster;

#[path = "asset_preview3d_tests/lifecycle_stress.rs"]
mod lifecycle_stress;

#[path = "asset_preview3d_tests/model_integration.rs"]
mod model_integration;

// Even a synchronous clear wakes the cleanup worker. Its brief lock makes
// resource_stats unavailable, so check the first completed sample.
fn await_cache_clear(renderer: &Renderer3d) -> ResourceStats3d {
    let deadline = std::time::Instant::now() + CLEANUP_TEST_TIMEOUT;
    loop {
        if let Some(stats) = renderer.resource_stats()
            && !stats.clear_pending
        {
            return stats;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "cache clear timed out"
        );
        std::thread::yield_now();
    }
}

#[test]
#[ignore = "requires a GPU adapter; independent worker capture submission and readback leases"]
fn gpu_offscreen_submission_has_bounded_leases_and_recovers_after_error() {
    let (device, queue) = gpu_device();
    let renderer = Renderer3d::new(&device, wgpu::TextureFormat::Bgra8Unorm);
    let frame = fixture_frame(Arc::new(visible_scene()));
    let first = renderer.capture_offscreen(&device, &queue, &frame).unwrap();
    let second = renderer.capture_offscreen(&device, &queue, &frame).unwrap();
    assert!(renderer.capture_offscreen(&device, &queue, &frame).is_err());
    assert_eq!(renderer.resource_stats().unwrap().readbacks, 2);
    let a = await_capture(&first, &device);
    let b = await_capture(&second, &device);
    assert_eq!(a.rgba, b.rgba);
    assert!(a.rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
    drop(first);
    drop(second);
    assert_eq!(renderer.resource_stats().unwrap().readbacks, 0);
    let mut invalid = frame.clone();
    invalid.view_projection = Mat4::ZERO.to_cols_array_2d();
    assert!(
        renderer
            .capture_offscreen(&device, &queue, &invalid)
            .is_err()
    );
    assert_eq!(renderer.resource_stats().unwrap().readbacks, 0);
    let cancelled = renderer.capture_offscreen(&device, &queue, &frame).unwrap();
    drop(cancelled);
    assert_eq!(renderer.resource_stats().unwrap().readbacks, 0);
    let recovered = renderer.capture_offscreen(&device, &queue, &frame).unwrap();
    assert_eq!(await_capture(&recovered, &device).rgba, a.rgba);
    drop(recovered);
    renderer.clear();
    assert_eq!(await_cache_clear(&renderer), ResourceStats3d::default());
}
