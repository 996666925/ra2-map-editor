use super::*;

#[test]
#[ignore = "requires a GPU adapter; uses synthetic assets only"]
fn mission_refresh_preserves_gpu_and_viewport_bindings_through_history() {
    struct Wake(std::thread::Thread);
    impl std::task::Wake for Wake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let waker = std::task::Waker::from(Arc::new(Wake(std::thread::current())));
    let mut context = std::task::Context::from_waker(&waker);
    let config = egui_wgpu::WgpuConfiguration::default();
    let mut future = std::pin::pin!(egui_wgpu::RenderState::create(
        &config,
        &instance,
        None,
        Default::default()
    ));
    let state = loop {
        match std::future::Future::poll(future.as_mut(), &mut context) {
            std::task::Poll::Ready(result) => break result.expect("GPU adapter"),
            std::task::Poll::Pending => std::thread::park(),
        }
    };
    let fixture = crate::test_support::map_loader_fixture();
    let path = fixture.0.join("gpu.map");
    std::fs::write(
        &path,
        crate::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();
    let ctx = egui::Context::default();
    let (mut view, root) = view();
    view.loader = MapLoader::with_gpu(ctx.clone(), state.clone()).unwrap();
    view.open_now(fixture.0.clone(), path.to_string_lossy().into_owned());
    let wait = |view: &mut MapView| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while view.loading || view.editor.refresh {
            view.poll(&ctx);
            assert!(Instant::now() < deadline, "preview worker timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(view.error.is_none(), "{:?}", view.error);
    };
    wait(&mut view);
    let gpu = view.gpu.as_ref().unwrap().clone();
    let target = gpu.target(&state.device, [128, 128]);
    view.target = Some(target.clone());
    view.editor
        .doc
        .as_mut()
        .unwrap()
        .set_ini("Events", "TRIGGER", Some(b"1,13,0,2".to_vec()))
        .unwrap();
    view.editor.commit(view.scene.as_ref().unwrap(), "event");
    for action in 0..3 {
        if action > 0 {
            view.editor
                .history(action == 2, view.scene.as_ref().unwrap());
        }
        wait(&mut view);
        assert!(view.timings.visual_reused);
        assert_eq!(view.timings.uploaded_instance_bytes, 0);
        assert_eq!(view.timings.gpu_prepare_ms, 0.);
        assert!(Arc::ptr_eq(view.gpu.as_ref().unwrap(), &gpu));
        assert!(Arc::ptr_eq(view.target.as_ref().unwrap(), &target));
    }
    view.editor
        .doc
        .as_mut()
        .unwrap()
        .set_ini("Lighting", "Ambient", Some(b"0.5".to_vec()))
        .unwrap();
    view.editor.commit(view.scene.as_ref().unwrap(), "lighting");
    wait(&mut view);
    assert!(!view.timings.visual_reused);
    assert!(!Arc::ptr_eq(view.gpu.as_ref().unwrap(), &gpu));
    assert!(view.target.is_none());
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_loader_disconnect_ends_loading_and_preserves_unsaved_document() {
    let (mut view, root) = view();
    let ctx = egui::Context::default();
    let doc = view.editor.doc.as_mut().unwrap();
    doc.waypoint(1, [3, 2]).unwrap();
    doc.commit("unsaved edit");
    let before = doc.snapshot().bytes().unwrap();
    view.editor.queue_structural_refresh();
    let (sender, receiver) = std::sync::mpsc::channel();
    view.loader.results = receiver;
    drop(sender);
    view.loading = true;

    view.poll(&ctx);
    assert!(!view.loading);
    assert!(view.error.is_some());
    assert!(view.editor.dirty());
    assert!(view.editor.structural_refresh_pending());
    assert!(view.editing_blocked());
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    view.error = Some("later error".into());
    view.poll(&ctx);
    assert_eq!(view.error.as_deref(), Some("later error"));
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn stale_map_result_keeps_waiting_until_the_current_worker_disconnects() {
    let (mut view, root) = view();
    let ctx = egui::Context::default();
    let (sender, receiver) = std::sync::mpsc::channel();
    view.loader.results = receiver;
    view.generation = 2;
    view.loading = true;
    sender
        .send(crate::map_loader::MapResult {
            generation: 1,
            directory: Default::default(),
            resources: None,
            result: Err(anyhow::anyhow!("obsolete result")),
            gpu: None,
            timings: Default::default(),
            preview: None,
            created: false,
        })
        .unwrap();

    view.poll(&ctx);
    assert!(view.loading);
    assert!(view.error.is_none());
    drop(sender);
    view.poll(&ctx);
    assert!(!view.loading);
    assert!(view.error.is_some());
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn published_preview_context_changes_only_after_successful_map_load() {
    let fixture = crate::test_support::map_loader_fixture();
    let path = fixture.0.join("preview-context.map");
    std::fs::write(
        &path,
        crate::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();
    let (mut view, root) = view();
    let ctx = egui::Context::default();
    assert!(view.asset_preview_source().is_none());
    view.open_now(fixture.0.clone(), path.to_string_lossy().into_owned());
    assert!(view.asset_preview_source().is_none());
    let deadline = Instant::now() + Duration::from_secs(20);
    while view.loading {
        view.poll(&ctx);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(view.error.is_none(), "{:?}", view.error);
    let applied = view.asset_preview_source().unwrap();
    assert_eq!(applied.directory, fixture.0);
    assert_eq!(applied.resources, None);
    assert_eq!(applied.theater, "TEMPERATE");
    assert_eq!(applied.revision, view.scene.as_ref().unwrap().revision.id());
    // A draft directory (including an in-flight settings refresh) does not
    // relabel the successful scene's resource context.
    view.directory = PathBuf::from("unapplied-directory");
    view.loading = true;
    assert_eq!(view.asset_preview_source(), Some(applied.clone()));
    // A rejected response also cannot publish its resource configuration.
    let (sender, receiver) = std::sync::mpsc::channel();
    view.loader.results = receiver;
    let mut wrong_resources = ra2_map_assets::map_resources::MapResources::default();
    wrong_resources.ini.insert("art".into(), "wrong.ini".into());
    sender
        .send(crate::map_loader::MapResult {
            generation: view.generation,
            directory: PathBuf::from("wrong-directory"),
            resources: Some(wrong_resources),
            result: Err(anyhow::anyhow!("rejected refresh")),
            gpu: None,
            timings: Default::default(),
            preview: None,
            created: false,
        })
        .unwrap();
    view.poll(&ctx);
    assert_eq!(view.asset_preview_source(), Some(applied));
    assert!(view.error.is_some());
    // Closing/unpublishing the scene revokes the map source altogether.
    view.scene = None;
    assert!(view.asset_preview_source().is_none());
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
