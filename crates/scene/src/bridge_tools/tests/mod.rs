//! Bridge placement, snapping, crossing, and erasure regressions.
use super::*;
use crate::cliff_tools;
use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
use ra2_map_document::{
    document::{Target, Value},
    new_map::NewMapOptions,
};

fn setup() -> (MapDocument, MapScene) {
    setup_fixture(Fixture::with_joining())
}

fn setup_fixture(f: Fixture) -> (MapDocument, MapScene) {
    let mut i = f.install();
    i.catalog = Catalog::load(&i.manager, &i.theater);
    let scene = crate::map::load_scene_bytes(
        &mut i,
        "bridge.map",
        "test".into(),
        NewMapOptions {
            width: 80,
            height: 80,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    (
        MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone()),
        scene,
    )
}

fn crossing_setup(axis: usize) -> (MapDocument, MapScene) {
    let (mut doc, scene) = setup();
    let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
    crate::shore_tools::plan(
        &doc,
        &scene,
        cliff_tools::rectangle(rotate([85, 57]), rotate([89, 77])),
        Some(true),
    )
    .unwrap()
    .apply(&mut doc)
    .unwrap();
    doc.commit("water under crossing");
    for (a, b) in [([60, 60], [79, 74]), ([94, 60], [108, 74])] {
        cliff_tools::plan(
            &doc,
            &scene,
            cliff_tools::rectangle(rotate(a), rotate(b)),
            4,
        )
        .unwrap()
        .apply(&mut doc)
        .unwrap();
        doc.commit("bank");
    }
    (doc, scene)
}

mod crossings;
mod editing;
mod erasure;
mod placement;
mod snapping;
