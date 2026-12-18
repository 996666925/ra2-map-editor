use super::*;

#[test]
fn roads_use_inward_facing_caps_for_both_axes_after_drawing_extending_and_cutting() {
    // Stock PavedRoadEnds order: +X end, -Y end, -X end, +Y end.
    for (axis, low_cap, high_cap) in [(0, 2, 0), (1, 1, 3)] {
        let at = |n| if axis == 0 { [n, 70] } else { [70, n] };
        for reverse in [false, true] {
            let (mut d, s) = setup();
            let base = s.palette.tile_ids.unwrap().paved_road_ends as u16;
            let assert_cap = |d: &MapDocument, n, cap| {
                let v = value(d, &s, at(n));
                assert_eq!(
                    s.palette.raw_ids[&v.tile],
                    base + cap,
                    "wrong cap at {:?}, reverse={reverse}",
                    at(n)
                );
                assert_eq!(v.sub, 1, "endpoint must remain on the centreline");
            };
            for (lo, hi) in [(60, 80), (50, 90)] {
                let (a, b) = if reverse { (hi, lo) } else { (lo, hi) };
                let p = road_tools::plan(&d, &s, at(a), at(b), false).unwrap();
                undoable(&mut d, &p);
                complete(&d, &s, &p);
                assert_cap(&d, lo, low_cap);
                assert_cap(&d, hi, high_cap);
                assert!(
                    road_tools::plan(&d, &s, at(a), at(b), false)
                        .unwrap()
                        .edits
                        .is_empty()
                );
            }
            let p = road_tools::plan(&d, &s, at(66), at(74), true).unwrap();
            undoable(&mut d, &p);
            complete(&d, &s, &p);
            for (n, cap) in [(50, low_cap), (65, high_cap), (75, low_cap), (90, high_cap)] {
                assert_cap(&d, n, cap);
            }
        }
    }
}

#[test]
fn continuing_a_road_keeps_the_open_end_left_by_the_terrain_eraser() {
    let (mut doc, scene) = setup();
    let style = road_tools::RoadStyle::Paved;
    let road = road_tools::plan_polyline(&doc, &scene, &[[78, 68], [78, 127]], style).unwrap();
    road.apply(&mut doc).unwrap();
    doc.commit("road");

    // Erasing whole rows of terrain leaves the last straight uncapped.
    for &at in road.edits.keys().filter(|at| at[1] > 97) {
        let clear = cliff_authoring::clear(&scene, value(&doc, &scene, at), 4).unwrap();
        doc.set(Target::Terrain(at), Some(Value::Terrain(clear)))
            .unwrap();
    }
    doc.commit("erase half");
    let ids = scene.palette.tile_ids.unwrap();
    let tile = |doc: &MapDocument, at| scene.palette.raw_ids[&value(doc, &scene, at).tile];
    for route in [&[[78, 68], [78, 58], [90, 58]][..], &[[78, 82], [92, 82]]] {
        let plan = road_tools::plan_polyline(&doc, &scene, route, style).unwrap();
        assert!(plan.edits.keys().all(|at| at[1] < 97));
        undoable(&mut doc, &plan);
        complete(&doc, &scene, &plan);
        assert_eq!(tile(&doc, [78, 97]), ids.paved_roads as u16 + 1);
        assert_eq!(
            tile(&doc, *route.last().unwrap()),
            ids.paved_road_ends as u16
        );
        doc.undo();
    }

    // Drawing from the open end must still fit the new corner.
    let turn = road_tools::plan_polyline(&doc, &scene, &[[78, 97], [96, 97]], style).unwrap();
    undoable(&mut doc, &turn);
    complete(&doc, &scene, &turn);
    assert_eq!(tile(&doc, [78, 97]), ids.paved_roads as u16 + 9);
}

#[test]
fn roads_recover_all_curves_and_t_junctions_and_repair_crossing_cuts() {
    for (a, b, c, corner) in [
        ([60, 60], [80, 60], [80, 80], 10),
        ([80, 60], [60, 60], [60, 80], 13),
        ([60, 80], [80, 80], [80, 60], 12),
        ([80, 80], [60, 80], [60, 60], 9),
    ] {
        let (mut d, s) = setup();
        let base = s.palette.tile_ids.unwrap().paved_roads as u16;
        let p = road_tools::plan(&d, &s, a, b, false).unwrap();
        undoable(&mut d, &p);
        let p = road_tools::plan(&d, &s, b, c, false).unwrap();
        assert!(p.cliffs.iter().any(|c| c.tile == base + corner));
        undoable(&mut d, &p);
        complete(&d, &s, &p);
        assert!(
            road_tools::plan(&d, &s, b, c, false)
                .unwrap()
                .edits
                .is_empty(),
            "repeated curve must be idempotent"
        );
    }
    for (end, piece) in [([70, 50], 7), ([70, 90], 5)] {
        let (mut d, s) = setup();
        road_tools::plan(&d, &s, [55, 70], [85, 70], false)
            .unwrap()
            .apply(&mut d)
            .unwrap();
        d.commit("road");
        let p = road_tools::plan(&d, &s, [70, 70], end, false).unwrap();
        assert!(
            p.cliffs
                .iter()
                .any(|c| i32::from(c.tile) == s.palette.tile_ids.unwrap().paved_roads + piece)
        );
        undoable(&mut d, &p);
    }
    let (mut d, s) = setup();
    for (a, b, cut) in [
        ([55, 70], [85, 70], false),
        ([70, 50], [70, 90], false),
        ([66, 70], [74, 70], true),
    ] {
        let p = road_tools::plan(&d, &s, a, b, cut).unwrap();
        undoable(&mut d, &p);
        complete(&d, &s, &p);
    }
    assert!(shore_tools::ground(&s, value(&d, &s, [70, 70])));
}

#[test]
fn road_polyline_plans_all_turns_and_rejects_a_blocker_on_the_last_leg_atomically() {
    let (mut doc, scene) = setup();
    let vertices = [[52, 56], [73, 56], [73, 74], [92, 74]];
    let style = road_tools::RoadStyle::Paved;
    let before = doc.snapshot().bytes().unwrap();
    let plan = road_tools::plan_polyline(&doc, &scene, &vertices, style).unwrap();
    let reverse: Vec<_> = vertices.iter().rev().copied().collect();
    assert_eq!(
        plan.edits,
        road_tools::plan_polyline(&doc, &scene, &reverse, style)
            .unwrap()
            .edits
    );
    let paved = scene.palette.tile_ids.unwrap().paved_roads as u16;
    assert!(plan.cliffs.iter().any(|stamp| stamp.tile == paved + 10));
    assert!(plan.cliffs.iter().any(|stamp| stamp.tile == paved + 9));
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    undoable(&mut doc, &plan);
    complete(&doc, &scene, &plan);
    doc.undo();
    doc.set(Target::Overlay([85, 74]), Some(Value::Overlay(0, 0)))
        .unwrap();
    doc.commit("block final leg");
    let before = doc.snapshot().bytes().unwrap();
    assert!(road_tools::plan_polyline(&doc, &scene, &vertices, style).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn road_draft_keeps_both_spans_when_the_route_leaves_and_reenters_size() {
    let (mut doc, scene) = setup();
    let style = road_tools::RoadStyle::Paved;
    let [start, outside, end] = [[74, 10], [96, 10], [96, 26]];
    assert!(doc.contains_cell(start) && !doc.contains_cell(outside) && doc.contains_cell(end));
    let (draft, first) = road_tools::plan_route(&doc, &scene, &[start, outside], style).unwrap();
    assert!(first.edits.keys().any(|&[x, y]| x - y == 79));
    let (_, plan) = draft.extend(&doc, &scene, &[end]).unwrap();
    assert!(plan.interior.contains(&start) && plan.interior.contains(&end));
    assert!(plan.edits.contains_key(&start) && plan.edits.contains_key(&end));
    assert!(plan.cliffs.iter().any(|stamp| !stamp.fits(&doc, &scene)));
    assert!(
        plan.edits
            .keys()
            .chain(&plan.interior)
            .all(|&at| doc.contains_cell(at))
    );
    undoable(&mut doc, &plan);
    let followup = road_tools::plan_polyline(&doc, &scene, &[end, [96, 36]], style).unwrap();
    assert!(followup.edits.contains_key(&[96, 36]));
}

#[test]
fn road_cut_can_end_outside_size_and_reconnects_the_kept_road() {
    let (mut doc, scene) = setup();
    let [start, split, last, outside] = [[74, 10], [82, 10], [89, 10], [96, 10]];
    assert!(doc.contains_cell(last) && !doc.contains_cell(outside));
    let road = road_tools::plan(&doc, &scene, start, outside, false).unwrap();
    assert!(road.cliffs.iter().any(|stamp| !stamp.fits(&doc, &scene)));
    undoable(&mut doc, &road);

    let cut = road_tools::plan(&doc, &scene, split, outside, true).unwrap();
    assert_eq!(
        cut.edits,
        road_tools::plan(&doc, &scene, split, last, true)
            .unwrap()
            .edits
    );
    assert!(cut.edits.keys().all(|&at| doc.contains_cell(at)));
    undoable(&mut doc, &cut);
    assert_eq!(
        value(&doc, &scene, last).tile,
        cliff_authoring::clear(&scene, value(&doc, &scene, last), 4)
            .unwrap()
            .tile
    );
    assert_ne!(
        value(&doc, &scene, start).tile,
        value(&doc, &scene, last).tile
    );
    complete(&doc, &scene, &cut);
}

#[test]
fn clipped_road_grade_updates_all_visible_subtiles_and_rejects_partial_selection() {
    let (mut doc, scene) = setup();
    let tile = scene.palette.tile_ids.unwrap().paved_roads as u16;
    let origin = [89, 9]; // A 1x3 road whose first subtile is just outside Size.
    let cells = cliff_authoring::stamp_clipped(&doc, &scene, tile, origin, 4).unwrap();
    assert_eq!(cells.len(), 2);
    for (&at, &v) in &cells {
        doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
            .unwrap();
    }
    doc.commit("edge road");
    let road = road_tools::HeightRoads::new(&scene);
    let mut goals: std::collections::BTreeMap<_, _> =
        cells.keys().map(|&at| (at, (5, 0))).collect();
    let mut plan = PlateauPlan {
        edits: Default::default(),
        overlays: Default::default(),
        cliffs: Vec::new(),
        interior: BTreeSet::new(),
        base: 4,
    };
    road.plan(&doc, &scene, &goals, &mut plan).unwrap();
    assert_eq!(plan.edits.len(), cells.len());
    assert!(
        plan.edits
            .iter()
            .all(|(at, v)| cells.contains_key(at) && v.level == 5)
    );
    undoable(&mut doc, &plan);
    doc.undo();
    let original = doc.snapshot().bytes().unwrap();
    plan.edits.clear();
    goals.pop_last();
    assert!(road.plan(&doc, &scene, &goals, &mut plan).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), original);
}

#[test]
fn roads_reject_broken_templates_dense_bends_and_resource_loss_without_writes() {
    let (mut d, mut s) = setup();
    road_tools::plan(&d, &s, [60, 60], [80, 60], false)
        .unwrap()
        .apply(&mut d)
        .unwrap();
    d.commit("road");
    let before = d.snapshot().bytes().unwrap();
    let p = road_tools::plan(&d, &s, [80, 60], [80, 75], false).unwrap();
    undoable(&mut d, &p);
    assert!(road_tools::plan(&d, &s, [80, 62], [90, 62], false).is_err());
    d.undo();
    assert_eq!(d.snapshot().bytes().unwrap(), before);
    let clear = cliff_authoring::clear(&s, value(&d, &s, [65, 60]), 4).unwrap();
    d.set(Target::Terrain([65, 60]), Some(Value::Terrain(clear)))
        .unwrap();
    d.commit("manual partial overwrite");
    assert!(road_tools::plan(&d, &s, [60, 60], [80, 60], false).is_err());
    d.undo();
    let tile = s.palette.tile_ids.unwrap().paved_roads as u16 + 2;
    Arc::get_mut(&mut s.palette)
        .unwrap()
        .images
        .retain(|k, _| k.tile_id != tile);
    assert!(road_tools::plan(&d, &s, [70, 50], [70, 75], false).is_err());
    assert_eq!(d.snapshot().bytes().unwrap(), before);
}

#[test]
fn a_short_water_set_does_not_let_cliff_tools_overwrite_roads() {
    let fixture = Fixture::with_joining();
    let ini = fixture.0.join("temperatmd.ini");
    let source = std::fs::read_to_string(&ini)
        .unwrap()
        .replace(
            "FileName=water\nTilesInSet=14",
            "FileName=water\nTilesInSet=9",
        )
        .replace("ShorePieces=6\nPavedRoads=7", "ShorePieces=7\nPavedRoads=6")
        .replace(
            "[TileSet0006]\nFileName=shore",
            "[TileSet0007]\nFileName=shore",
        )
        .replace(
            "[TileSet0007]\nFileName=road",
            "[TileSet0006]\nFileName=road",
        );
    std::fs::write(ini, source).unwrap();
    let (mut doc, scene) = setup_fixture(&fixture);
    let ids = scene.palette.tile_ids.unwrap();
    let road = ids.paved_roads as u16;
    assert_eq!(i32::from(road), ids.water_base + 9);
    for (at, v) in cliff_authoring::stamp(&doc, &scene, road, [64, 64], 4).unwrap() {
        doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
            .unwrap();
    }
    let area = cliff_tools::rectangle([60, 60], [72, 72]);
    let before = doc.snapshot().bytes().unwrap();
    assert!(cliff_authoring::reshape(&doc, &scene, area, 4, false).is_err());
    assert!(!shore_tools::wet(&scene, value(&doc, &scene, [64, 64])));
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}
