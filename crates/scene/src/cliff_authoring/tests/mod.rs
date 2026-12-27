//! Cliff authoring geometry, transactions, and native template continuity.
use super::*;
use crate::cliff_tools;
use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
use ra2_map_document::{
    document::{Target, Value},
    new_map::NewMapOptions,
};

fn setup() -> (MapDocument, MapScene) {
    setup_size(60)
}

fn setup_size(size: u16) -> (MapDocument, MapScene) {
    setup_size_at(size, 4)
}

fn setup_size_at(size: u16, level: u8) -> (MapDocument, MapScene) {
    let f = Fixture::with_authoring();
    let mut i = f.install();
    i.catalog = Catalog::load(&i.manager, &i.theater);
    let s = crate::map::load_scene_bytes(
        &mut i,
        "edit.map",
        "test".into(),
        NewMapOptions {
            width: size,
            height: size,
            level,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    (
        MapDocument::new(s.source.edit_base.as_ref().unwrap().clone()),
        s,
    )
}
fn complete(doc: &MapDocument, scene: &MapScene, p: &PlateauPlan) {
    for s in &p.cliffs {
        let t = &scene.palette.templates[&(s.tile, 0)];
        for (i, c) in t.cells.iter().enumerate() {
            if let Some(c) = c {
                let at = offset(
                    s.origin,
                    i as i32 % i32::from(t.width),
                    i as i32 / i32::from(t.width),
                )
                .unwrap();
                let v = value(doc, scene, at);
                assert_eq!(
                    (v.tile, v.sub, v.level),
                    (scene.catalog.raw_tiles[&s.tile], i as u8, s.base + c.height)
                );
            }
        }
    }
}

mod closed_polylines;
mod cutting;
mod grade;
mod inner_corner;
mod open_polylines;
mod plateaus;
mod ramp_joins;
mod ramps;
