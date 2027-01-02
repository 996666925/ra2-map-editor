//! Canvas and workbench regressions, grouped by interaction.
//! Exercise the production forms without a native window or game installation.
use super::*;
use crate::{test_support::terrain_scene, ui_theme as theme};
use egui_kittest::kittest::Queryable as _;

fn setup(ctx: &egui::Context) {
    theme::install(ctx);
    ctx.add_font_provider(Arc::new(
        egui_system_font_provider::SystemFontProvider::new(),
    ));
}

use crate::test_support::map_view as view;

fn flat_authoring_view() -> (MapView, MapScene, PathBuf) {
    flat_authoring_view_with(ra2_map_assets::test_support::Fixture::with_authoring())
}

fn authoring_fixture_with_pickable_ground() -> ra2_map_assets::test_support::Fixture {
    let fixture = ra2_map_assets::test_support::Fixture::with_authoring();
    // The default fixture uses a tiny TMP. Use a full diamond so the 3D
    // terrain picker can hit the original cell centers.
    let mut tmp: Vec<u8> = [1u32, 1, 60, 30, 20]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    tmp.resize(72, 0);
    tmp.resize(72 + 900, 1);
    std::fs::write(fixture.0.join("clear01.tem"), tmp).unwrap();
    fixture
}

fn flat_authoring_view_with(
    fixture: ra2_map_assets::test_support::Fixture,
) -> (MapView, MapScene, PathBuf) {
    let (mut view, root) = view();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "flat.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 40,
            height: 40,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    view.editor.attach(&scene);
    view.editor
        .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Plateau);
    view.editor.flat_view = true;
    view.center = crate::flat_view::position([35, 35]);
    view.zoom = 1.;
    view.fit = false;
    view.scene = Some(scene.clone());
    (view, scene, root)
}

fn flat_frame(
    view: &mut MapView,
    ctx: &egui::Context,
    at: Option<[u16; 2]>,
    button: Option<bool>,
    key: Option<egui::Key>,
) {
    flat_frame_button(
        view,
        ctx,
        at,
        button.map(|pressed| (egui::PointerButton::Primary, pressed)),
        key,
    );
}

fn flat_frame_button(
    view: &mut MapView,
    ctx: &egui::Context,
    at: Option<[u16; 2]>,
    button: Option<(egui::PointerButton, bool)>,
    key: Option<egui::Key>,
) {
    canvas_frame_button(view, ctx, at.map(|at| (at, 0)), button, key);
}

fn canvas_frame_button(
    view: &mut MapView,
    ctx: &egui::Context,
    at: Option<([u16; 2], u8)>,
    button: Option<(egui::PointerButton, bool)>,
    key: Option<egui::Key>,
) {
    let mut events = Vec::new();
    if let Some((at, level)) = at {
        let rect = view.workbench.canvas_rect.unwrap();
        let camera = crate::camera::MapCamera {
            center: view.center,
            zoom: view.zoom,
        };
        let world = crate::flat_view::position(at)
            - egui::vec2(
                0.,
                f32::from(level) * vera20k_core::map::terrain::HEIGHT_STEP,
            );
        let pos = rect.min + (world - camera.world_rect(rect).min) * camera.zoom;
        events.push(egui::Event::PointerMoved(pos));
        if let Some((button, pressed)) = button {
            events.push(egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Default::default(),
            });
        }
    }
    if let Some(key) = key {
        events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        });
        events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Default::default(),
        });
    }
    crate::test_support::run_ui(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200., 800.),
            )),
            events,
            ..Default::default()
        },
        |ui| view.canvas_inner(ui, None),
    );
}

mod analysis;
mod bridges;
mod canvas_modes;
mod cliffs;
mod interface;
mod navigation;
mod panels;
mod polylines;
mod repair;
mod resource_refresh;
mod sketch;
mod terrain;

mod asset_library;
