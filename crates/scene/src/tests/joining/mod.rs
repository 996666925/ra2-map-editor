//! Regressions for joined roads, shores, water, and coastal cliffs.
use crate::{
    cliff_authoring,
    cliff_tools::{self, PlateauPlan},
    coastal_cliffs,
    map::{MapScene, load_scene_bytes},
    road_tools, shore_tools,
    terrain_tools::value,
};
use ra2_map_assets::test_support::Fixture;
use ra2_map_document::{
    document::{MapDocument, Target, TerrainValue, Value},
    new_map::NewMapOptions,
};
use std::{collections::BTreeSet, sync::Arc, time::Instant};

fn setup() -> (MapDocument, MapScene) {
    setup_fixture(&Fixture::with_joining())
}

fn setup_fixture(fixture: &Fixture) -> (MapDocument, MapScene) {
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let s = load_scene_bytes(
        &mut install,
        "joining.map",
        "test".into(),
        NewMapOptions {
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    (
        MapDocument::new(s.source.edit_base.as_ref().unwrap().clone()),
        s,
    )
}
fn complete(doc: &MapDocument, scene: &MapScene, p: &PlateauPlan) {
    for s in &p.cliffs {
        for (at, v) in cliff_authoring::stamp(doc, scene, s.tile, s.origin, s.base).unwrap() {
            assert_eq!(value(doc, scene, at), v, "partial template at {at:?}");
        }
    }
}
fn undoable(doc: &mut MapDocument, p: &PlateauPlan) {
    let before = doc.snapshot().bytes().unwrap();
    p.apply(doc).unwrap();
    doc.commit("joining");
    let after = doc.snapshot().bytes().unwrap();
    if before != after {
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        doc.redo();
        assert_eq!(doc.snapshot().bytes().unwrap(), after);
    }
}

fn shore_ground(scene: &mut MapScene) {
    use ra2_map_assets::catalog::{TerrainSubtile, TerrainTemplate};
    use vera20k_core::map::theater::TileKey;
    let image = scene.palette.images.values().next().unwrap().clone();
    let palette = Arc::get_mut(&mut scene.palette).unwrap();
    let ids = palette.tile_ids.as_mut().unwrap();
    ids.green = 1000;
    ids.green_lat = 1001;
    for tile in 1000..1017 {
        palette.templates.insert(
            (tile, 0),
            TerrainTemplate {
                width: 1,
                height: 1,
                cells: vec![Some(TerrainSubtile {
                    height: 0,
                    slope: 0,
                    terrain: 14,
                })],
            },
        );
        palette.images.insert(
            TileKey {
                tile_id: tile,
                sub_tile: 0,
                variant: 0,
            },
            image.clone(),
        );
        // Stock LAT art is flat ground even when Morphable is not enabled.
        // Exercise legacy disk ids separately from the resolved art ids.
        palette.raw_ids.insert(2000 + i32::from(tile), tile);
        Arc::make_mut(&mut scene.catalog)
            .raw_tiles
            .insert(tile, 2000 + i32::from(tile));
    }
}

fn check_paved_road_slopes(
    mut doc: MapDocument,
    scene: &MapScene,
    axis: usize,
    positive: bool,
    slope: Option<u8>,
) -> Option<(Vec<u8>, PlateauPlan)> {
    use crate::flatten_tools::{Options, plan_with_options};
    let cell = |i, j| if axis == 0 { [i, j] } else { [j, i] };
    let road = road_tools::plan(&doc, scene, cell(40, 50), cell(56, 50), false).unwrap();
    road.apply(&mut doc).unwrap();
    doc.commit("paved road");
    let before = doc.snapshot().bytes().unwrap();
    let edit = |a, b| cliff_tools::rectangle(cell(a, 47), cell(b, 53));
    let selection = if positive { edit(49, 53) } else { edit(43, 47) };
    let options = Options {
        paved_roads: true,
        ..Default::default()
    };
    let result = plan_with_options(&doc, scene, &selection, 5, true, options);
    let Some(slope) = slope else {
        assert!(
            result
                .err()
                .expect("unsupported direction must be rejected")
                .to_string()
                .contains("没有匹配的公路坡面")
        );
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        return None;
    };
    let plan = result.unwrap();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert_eq!(
        plan.cliffs.len(),
        2,
        "both ends of the raised stretch have a ramp"
    );
    let stamp = plan
        .cliffs
        .iter()
        .find(|s| s.origin == cell(48, 49))
        .unwrap();
    assert_eq!(stamp.base, 4);
    let t = &scene.palette.templates[&(stamp.tile, 0)];
    assert!(t.cells.iter().all(|sub| sub.unwrap().slope == slope));
    assert_eq!(t.cells.len(), 3);
    undoable(&mut doc, &plan);
    complete(&doc, scene, &plan);
    for j in 49..=51 {
        assert_eq!(
            value(&doc, scene, cell(if positive { 49 } else { 47 }, j)).level,
            5
        );
        assert_eq!(
            value(&doc, scene, cell(if positive { 47 } else { 49 }, j)).level,
            4
        );
    }
    let changed =
        crate::terrain_tools::recalculate(&mut doc, scene, &plan.edits.keys().copied().collect())
            .unwrap();
    assert!(
        changed.iter().all(|at| !road.edits.contains_key(at)),
        "LAT must preserve the planned road"
    );
    let center = |x| cell(x, 50);
    let (high_from, high_to, cut_from, cut_to) = if positive {
        (49, 51, 42, 43)
    } else {
        (44, 46, 54, 55)
    };
    let mut protected = BTreeSet::new();
    for stamp in &plan.cliffs {
        let x = stamp.origin[axis];
        protected.extend(edit(x - 1, x + 1));
    }
    for (from, to, cut) in [
        (40, 36, false),
        (56, 60, false),
        (high_from, high_to, false),
        (cut_from, cut_to, true),
    ] {
        let edit = road_tools::plan(&doc, scene, center(from), center(to), cut).unwrap();
        assert!(
            edit.edits.keys().all(|p| !protected.contains(p)),
            "editing the flat network changed a slope or one of its approach tiles"
        );
        if from != high_from {
            assert!(!edit.edits.is_empty(), "flat editing should still succeed");
        }
    }
    for cut in [false, true] {
        assert!(road_tools::plan(&doc, scene, center(48), center(46), cut).is_err());
    }
    Some((doc.snapshot().bytes().unwrap(), plan))
}

mod coastal;
mod road_grading;
mod roads;
mod shores;
mod water;
