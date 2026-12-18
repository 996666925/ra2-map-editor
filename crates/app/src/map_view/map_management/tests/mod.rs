//! Whole-map authoring workflows and shared canvas fixtures.
//! Exercise the normal MapView canvas, including its actual scene/GPU loader.
use super::*;
use ra2_map_document::{
    document::{Cell, Target, Value},
    new_map::NewMapOptions,
    source::SourceMap,
};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

static COMPOSITION_WORKER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn composition_worker_test_lock() -> std::sync::MutexGuard<'static, ()> {
    COMPOSITION_WORKER_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn doc(width: u16, height: u16, level: u8, theater: &str) -> MapDocument {
    let (source, _) = SourceMap::parse(
        "test.yrm".into(),
        "test".into(),
        NewMapOptions {
            width,
            height,
            level,
            theater: theater.into(),
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();
    MapDocument::new(source.edit_base.unwrap())
}

fn setup(
    state: Option<&egui_wgpu::RenderState>,
) -> (
    MapView,
    egui::Context,
    ra2_map_assets::test_support::Fixture,
    PathBuf,
) {
    let (mut view, root) = crate::test_support::map_view();
    let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
    let mut palette = std::fs::read(fixture.0.join("isotem.pal")).unwrap();
    palette[3..6].copy_from_slice(&[30, 45, 20]);
    std::fs::write(fixture.0.join("isotem.pal"), palette).unwrap();
    for archive in [
        "ra2md.mix",
        "ra2.mix",
        "cachemd.mix",
        "cache.mix",
        "localmd.mix",
        "local.mix",
        "conqmd.mix",
        "conquer.mix",
        "cameomd.mix",
        "cameo.mix",
        "mapsmd03.mix",
        "multimd.mix",
        "movmd03.mix",
    ] {
        std::fs::write(fixture.0.join(archive), [0u8; 10]).unwrap();
    }
    // Native-sized, opaque TMP diamonds make terrain picking and raster checks
    // meaningful at the same camera scale as a real map.
    let mut tmp: Vec<u8> = [1u32, 1, 60, 30, 20]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    tmp.resize(72 + 900, 1);
    tmp[20..72].fill(0);
    std::fs::write(fixture.0.join("clear01.tem"), tmp).unwrap();
    let ctx = egui::Context::default();
    theme::install(&ctx);
    ctx.add_font_provider(Arc::new(
        egui_system_font_provider::SystemFontProvider::new(),
    ));
    view.loader = match state {
        Some(state) => MapLoader::with_gpu(ctx.clone(), state.clone()).unwrap(),
        None => MapLoader::new(ctx.clone()).unwrap(),
    };
    let mut original = doc(40, 40, 0, "TEMPERATE");
    original
        .add_record("Units", [40, 40], "Neutral", "TANK")
        .unwrap();
    original
        .set(
            Target::Overlay([40, 40]),
            Some(Value::Overlay(NO_OVERLAY_ID, 7)),
        )
        .unwrap();
    original.commit("original");
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "base.yrm",
        "test".into(),
        original.snapshot().bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    view.name = "base.yrm".into();
    view.directory = fixture.0.clone();
    view.editor.set_directory(fixture.0.clone());
    view.center = egui::pos2(0., 1200.);
    view.zoom = 0.75;
    view.fit = false;
    view.open_map_management(&ctx, false);
    let mut imported = doc(20, 20, 4, "SNOW");
    imported
        .add_record("Structures", [20, 20], "Neutral", "BLOCK")
        .unwrap();
    imported.commit("imported");
    view.workbench
        .management
        .import_document("imported.yrm".into(), &imported)
        .unwrap();
    (view, ctx, fixture, root)
}

fn frame(
    view: &mut MapView,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    state: Option<&egui_wgpu::RenderState>,
) -> egui::FullOutput {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280., 800.),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            view.poll(ui.ctx());
            view.canvas_inner(ui, state);
        },
    );
    if let Some(state) = state {
        let mut renderer = state.renderer.write();
        for (id, deltas) in &output.textures_delta.set {
            for delta in deltas {
                renderer.update_texture(&state.device, &state.queue, *id, delta);
            }
        }
        for id in &output.textures_delta.free {
            renderer.free_texture(id);
        }
    }
    output.textures_delta.clear();
    output
}

fn settle(view: &mut MapView, ctx: &egui::Context, state: Option<&egui_wgpu::RenderState>) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let _ = frame(view, ctx, vec![], state);
        let m = &view.workbench.management;
        if !view.loading
            && !view.editor.refresh
            && m.worker.is_none()
            && !m.layer_pending
            && (!m.open || m.layers.len() == m.workspace.as_ref().unwrap().pieces.len())
            && (state.is_none() || m.layers.iter().all(|layer| layer.gpu.is_some()))
            && (!m.dirty || !m.apply_requested)
            && m.ready.is_none()
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "preview stalled: loading={}, dirty={}, message={}, error={:?}",
            view.loading,
            m.dirty,
            m.message,
            view.error
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(view.error.is_none(), "{:?}", view.error);
}

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Default::default(),
    }
}

fn point(view: &MapView, at: Cell) -> egui::Pos2 {
    let m = &view.workbench.management;
    let piece = &m.workspace.as_ref().unwrap().pieces[m.selected];
    if let Some(layer) = m
        .layers
        .iter()
        .find(|l| Arc::ptr_eq(&l.source, &piece.clip))
    {
        let source = [
            (i32::from(at[0]) - piece.offset[0]) as u16,
            (i32::from(at[1]) - piece.offset[1]) as u16,
        ];
        let c = layer
            .scene
            .cells
            .iter()
            .find(|c| [c.rx, c.ry] == source)
            .unwrap();
        let world = egui::pos2(c.screen_x + 30., c.screen_y + 15.) + translation(piece.offset);
        return view.workbench.canvas_rect.unwrap().center() + (world - view.center) * view.zoom;
    }
    let scene = view.scene.as_ref().unwrap();
    let c = scene.cells.iter().find(|c| [c.rx, c.ry] == at).unwrap();
    let world = egui::pos2(c.screen_x + 30., c.screen_y + 15.)
        - translation(view.workbench.management.published_shift);
    view.workbench.canvas_rect.unwrap().center() + (world - view.center) * view.zoom
}

fn preview_doc(view: &MapView) -> MapDocument {
    let composition = view
        .workbench
        .management
        .workspace
        .as_ref()
        .unwrap()
        .compose(&Default::default())
        .unwrap();
    let (source, _) =
        SourceMap::parse("expected.yrm".into(), "test".into(), composition.bytes).unwrap();
    MapDocument::new(source.edit_base.unwrap())
}

mod agent;
mod commands;
mod gestures;
mod layout;
mod lifecycle;
mod preview;
