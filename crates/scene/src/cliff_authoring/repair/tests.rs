use super::*;
use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
use ra2_map_document::{
    document::{Target, Value},
    new_map::NewMapOptions,
};

fn setup(level: u8) -> (MapDocument, MapScene) {
    let f = Fixture::with_authoring();
    let mut i = f.install();
    i.catalog = Catalog::load(&i.manager, &i.theater);
    let s = crate::map::load_scene_bytes(
        &mut i,
        "repair.map",
        "test".into(),
        NewMapOptions {
            width: 60,
            height: 80,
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

fn erase(doc: &mut MapDocument, scene: &MapScene, cells: impl IntoIterator<Item = Cell>, base: u8) {
    for at in cells {
        doc.set(
            Target::Terrain(at),
            Some(Value::Terrain(
                clear(scene, value(doc, scene, at), base).unwrap(),
            )),
        )
        .unwrap();
    }
    doc.commit("erase cliff");
}

fn plateau(doc: &mut MapDocument, scene: &MapScene, base: u8) -> PlateauPlan {
    let p =
        cliff_tools::plan(doc, scene, cliff_tools::rectangle([40, 40], [54, 54]), base).unwrap();
    p.apply(doc).unwrap();
    doc.commit("plateau");
    p
}

#[test]
fn partial_template_restores_exact_subtiles_and_variant_at_low_and_max_heights() {
    for base in [0, 4, cliff_tools::MAX_CLIFF_BASE] {
        let (mut doc, scene) = setup(base);
        let p = plateau(&mut doc, &scene, base);
        let s = p
            .cliffs
            .iter()
            .find(|s| stamp(&doc, &scene, s.tile, s.origin, base).unwrap().len() > 1)
            .unwrap();
        let cells = stamp(&doc, &scene, s.tile, s.origin, base).unwrap();
        let at = *cells.keys().next().unwrap();
        erase(&mut doc, &scene, [at], base);
        let before = doc.snapshot().bytes().unwrap();
        let repaired = plan(&doc, &scene, &BTreeSet::from([at])).unwrap();
        assert_eq!(
            doc.snapshot().bytes().unwrap(),
            before,
            "preview must not write"
        );
        assert_eq!(repaired.edits.get(&at), cells.get(&at));
        assert_eq!(repaired.edits.len(), 1, "healthy neighbors must not change");
        repaired.apply(&mut doc).unwrap();
        doc.commit("repair");
        for (&at, &v) in &cells {
            assert_eq!(value(&doc, &scene, at), v);
        }
        assert!(
            plan(&doc, &scene, &BTreeSet::from([at]))
                .unwrap()
                .edits
                .is_empty()
        );
        let after = doc.snapshot().bytes().unwrap();
        let (source, _) = ra2_map_document::source::SourceMap::parse(
            "repaired.map".into(),
            "test".into(),
            after.clone(),
        )
        .unwrap();
        let reopened = MapDocument::new(source.edit_base.unwrap());
        for (&at, &v) in &cells {
            assert_eq!(value(&reopened, &scene, at), v);
        }
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        doc.redo();
        assert_eq!(doc.snapshot().bytes().unwrap(), after);
    }
}

#[test]
fn whole_missing_faces_and_corners_repair_without_changing_intact_templates() {
    let (mut doc, scene) = setup(4);
    let p = plateau(&mut doc, &scene, 4);
    for s in &p.cliffs {
        let cells = stamp(&doc, &scene, s.tile, s.origin, 4).unwrap();
        let selected: BTreeSet<_> = cells.keys().copied().collect();
        erase(&mut doc, &scene, selected.iter().copied(), 4);
        let repaired = plan(&doc, &scene, &selected).unwrap();
        assert!(!repaired.edits.is_empty(), "missing stamp {s:?}");
        for &at in repaired.edits.keys() {
            assert!(
                selected.contains(&at),
                "repair changed healthy neighbor at {at:?}, stamp {s:?}"
            );
        }
        repaired.apply(&mut doc).unwrap();
        for &at in &selected {
            assert!(
                cliff(&scene, value(&doc, &scene, at), at).is_some(),
                "unrepaired {at:?} of {s:?}"
            );
        }
        doc.cancel();
        doc.undo();
    }
}

#[test]
fn straight_open_line_gaps_are_bridged_for_all_facings_without_filling_ground() {
    for path in [[[40, 40], [55, 40]], [[40, 40], [40, 55]]] {
        for left in [false, true] {
            let (mut doc, scene) = setup(4);
            let p = super::super::polyline(&doc, &scene, &path, 4, left).unwrap();
            assert!(p.interior.is_empty());
            p.apply(&mut doc).unwrap();
            doc.commit("open line");
            let s = &p.cliffs[p.cliffs.len() / 2];
            let cells = stamp(&doc, &scene, s.tile, s.origin, 4).unwrap();
            let selected = cells.keys().copied().collect();
            erase(&mut doc, &scene, cells.keys().copied(), 4);
            let repaired = plan(&doc, &scene, &selected).unwrap();
            assert!(!repaired.edits.is_empty(), "{path:?}, left={left}, {s:?}");
            assert!(repaired.interior.is_empty());
            assert!(repaired.edits.keys().all(|at| cells.contains_key(at)));
            repaired.apply(&mut doc).unwrap();
            for at in cells.keys() {
                assert!(cliff(&scene, value(&doc, &scene, *at), *at).is_some());
            }
        }
    }
}

#[test]
fn healthy_cliffs_and_plain_ground_are_noops_and_do_not_extend_free_ends() {
    let (mut doc, scene) = setup(4);
    assert!(
        plan(&doc, &scene, &BTreeSet::from([[40, 40]]))
            .unwrap()
            .edits
            .is_empty()
    );
    let p = plateau(&mut doc, &scene, 4);
    let selected = p.edits.keys().copied().collect();
    let repaired = plan(&doc, &scene, &selected).unwrap();
    assert!(repaired.edits.is_empty());
    let (mut doc, scene) = setup(4);
    let p = super::super::polyline(&doc, &scene, &[[40, 40], [55, 40]], 4, false).unwrap();
    p.apply(&mut doc).unwrap();
    doc.commit("open line");
    assert!(
        plan(&doc, &scene, &cliff_tools::rectangle([35, 35], [59, 46]))
            .unwrap()
            .edits
            .is_empty()
    );
}

#[test]
fn occupied_gap_rejects_the_entire_plan_without_writing() {
    for object in [false, true] {
        let (mut doc, scene) = setup(4);
        let p = plateau(&mut doc, &scene, 4);
        let s = &p.cliffs[p.cliffs.len() / 2];
        let cells = stamp(&doc, &scene, s.tile, s.origin, 4).unwrap();
        let at = *cells.keys().next().unwrap();
        erase(&mut doc, &scene, cells.keys().copied(), 4);
        if object {
            doc.add_record("Units", at, "Neutral", "GI").unwrap();
        } else {
            doc.set(Target::Overlay(at), Some(Value::Overlay(1, 0)))
                .unwrap();
        }
        doc.commit("obstacle");
        let before = doc.snapshot().bytes().unwrap();
        assert!(plan(&doc, &scene, &cells.keys().copied().collect()).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
}

#[test]
fn erased_cliff_cannot_replace_a_smoothing_ramp() {
    let (mut doc, scene) = setup(4);
    let p = plateau(&mut doc, &scene, 4);
    let s = &p.cliffs[p.cliffs.len() / 2];
    let cells = stamp(&doc, &scene, s.tile, s.origin, 4).unwrap();
    erase(&mut doc, &scene, cells.keys().copied(), 4);
    let at = *cells.keys().next().unwrap();
    let ramp = scene.palette.tile_ids.unwrap().ramp_base as u16;
    doc.set(
        Target::Terrain(at),
        Some(Value::Terrain(TerrainValue {
            tile: scene.catalog.raw_tiles[&ramp],
            sub: 0,
            level: 4,
            ice: 0,
        })),
    )
    .unwrap();
    doc.commit("ramp");
    let before = doc.snapshot().bytes().unwrap();
    assert!(plan(&doc, &scene, &cells.keys().copied().collect()).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn clipped_cliff_repairs_only_in_map_subtiles() {
    let (mut doc, scene) = setup(4);
    let p = super::super::reshape(
        &doc,
        &scene,
        cliff_tools::rectangle([65, 20], [94, 44]),
        4,
        false,
    )
    .unwrap();
    p.apply(&mut doc).unwrap();
    doc.commit("edge plateau");
    let s = p
        .cliffs
        .iter()
        .find(|s| !s.fits(&doc, &scene))
        .expect("clipped stamp");
    let cells = stamp_clipped(&doc, &scene, s.tile, s.origin, 4).unwrap();
    assert!(!cells.is_empty());
    erase(&mut doc, &scene, cells.keys().copied(), 4);
    let repaired = plan(&doc, &scene, &cells.keys().copied().collect()).unwrap();
    assert!(!repaired.edits.is_empty());
    assert!(repaired.edits.keys().all(|&at| doc.contains_cell(at)));
    repaired.apply(&mut doc).unwrap();
    for at in cells.keys() {
        assert!(cliff(&scene, value(&doc, &scene, *at), *at).is_some());
    }
}

const MANUAL_ORIGINS: [Cell; 11] = [
    [38, 50],
    [39, 52],
    [40, 54],
    [40, 55],
    [42, 56],
    [43, 58],
    [44, 59],
    [45, 61],
    [47, 63],
    [48, 65],
    [49, 66],
];

fn manual_run(
    doc: &mut MapDocument,
    scene: &MapScene,
    piece: u16,
    origins: &[Cell],
    base: u8,
) -> BTreeSet<Cell> {
    let tile = scene.palette.tile_ids.unwrap().cliffs.cliff_set.unwrap() + piece - 1;
    let mut owned = BTreeSet::new();
    for &origin in origins {
        for (at, terrain) in stamp(doc, scene, tile, origin, base).unwrap() {
            doc.set(Target::Terrain(at), Some(Value::Terrain(terrain)))
                .unwrap();
            owned.insert(at);
        }
    }
    doc.commit("misplaced hand-assembled cliff run");
    owned
}

fn assert_complete(doc: &MapDocument, scene: &MapScene, repaired: &PlateauPlan) {
    let mut owners = BTreeMap::new();
    for s in &repaired.cliffs {
        for (at, v) in stamp_clipped(doc, scene, s.tile, s.origin, s.base).unwrap() {
            assert!(
                owners.insert(at, s).is_none(),
                "overlapping repair templates at {at:?}"
            );
            assert_eq!(
                value(doc, scene, at),
                v,
                "incomplete repair template at {at:?}"
            );
        }
    }
    assert_connected(&owners.into_keys().collect());
}

fn assert_connected(cells: &BTreeSet<Cell>) {
    let mut reached = BTreeSet::new();
    let mut queue: VecDeque<_> = cells.first().copied().into_iter().collect();
    while let Some(at) = queue.pop_front() {
        if !reached.insert(at) {
            continue;
        }
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(p) =
                    offset(at, dx, dy).filter(|p| cells.contains(p) && !reached.contains(p))
                {
                    queue.push_back(p);
                }
            }
        }
    }
    assert_eq!(&reached, cells, "repaired line still contains a gap");
}

#[test]
fn misplaced_manual_straights_rebuild_native_joins_for_all_facings_and_small_brushes() {
    for base in [0, 4, cliff_tools::MAX_CLIFF_BASE] {
        for rotation in 0..4 {
            for small in [false, true] {
                let (mut doc, scene) = setup(base);
                let rotate = |at: Cell| {
                    let [mut x, mut y] = at.map(|v| i32::from(v) - 50);
                    for _ in 0..rotation {
                        (x, y) = (-y, x);
                    }
                    [(50 + x) as u16, (50 + y) as u16]
                };
                let piece = [18, 8, 38, 26][rotation];
                let owned = manual_run(&mut doc, &scene, piece, &MANUAL_ORIGINS.map(rotate), base);
                let mut selection = if small {
                    BTreeSet::from([rotate([42, 56])])
                } else {
                    cliff_tools::rectangle([30, 30], [74, 74])
                };
                selection.retain(|&at| doc.contains_cell(at));
                let before = doc.snapshot().bytes().unwrap();
                let repaired = plan(&doc, &scene, &selection).unwrap();
                assert_eq!(
                    doc.snapshot().bytes().unwrap(),
                    before,
                    "preview wrote to the map"
                );
                assert!(
                    !repaired.edits.is_empty(),
                    "rotation={rotation}, small={small}"
                );
                assert!(repaired.interior.is_empty());
                assert!(
                    repaired.cliffs.len() < 40,
                    "manual line grew a surrounding plateau"
                );
                let changed = repaired.apply(&mut doc).unwrap();
                assert_complete(&doc, &scene, &repaired);
                let new_cells: BTreeSet<_> = repaired
                    .cliffs
                    .iter()
                    .flat_map(|s| {
                        stamp_clipped(&doc, &scene, s.tile, s.origin, s.base)
                            .unwrap()
                            .into_keys()
                    })
                    .collect();
                for at in owned.difference(&new_cells) {
                    assert_eq!(
                        value(&doc, &scene, *at).level,
                        base,
                        "raised remnant at {at:?}"
                    );
                    assert!(cliff(&scene, value(&doc, &scene, *at), *at).is_none());
                }
                assert!(
                    changed
                        .iter()
                        .all(|at| (30..=74).contains(&at[0]) && (30..=74).contains(&at[1]))
                );
                doc.commit("repair manual joins");
                let again = plan(&doc, &scene, &selection).unwrap();
                assert!(
                    again.edits.is_empty(),
                    "repair is not idempotent: rotation={rotation}, small={small}"
                );
                let after = doc.snapshot().bytes().unwrap();
                doc.undo();
                assert_eq!(doc.snapshot().bytes().unwrap(), before);
                doc.redo();
                assert_eq!(doc.snapshot().bytes().unwrap(), after);
            }
        }
    }
}

#[test]
fn oblique_native_lines_are_stable_and_erased_middle_joins_are_repaired() {
    for rotation in 0..4 {
        for left in [false, true] {
            let (mut doc, scene) = setup(0);
            let rotate = |at: Cell| {
                let [mut x, mut y] = at.map(|v| i32::from(v) - 50);
                for _ in 0..rotation {
                    (x, y) = (-y, x);
                }
                [(50 + x) as u16, (50 + y) as u16]
            };
            let path = [[38, 40], [54, 63]].map(rotate);
            let line = super::super::polyline(&doc, &scene, &path, 0, left).unwrap();
            line.apply(&mut doc).unwrap();
            doc.commit("sound oblique line");
            let mut selection = cliff_tools::rectangle([25, 25], [75, 75]);
            selection.retain(|&at| doc.contains_cell(at));
            assert!(
                plan(&doc, &scene, &selection).unwrap().edits.is_empty(),
                "healthy oblique line changed: rotation={rotation}, left={left}"
            );
            let center = rotate([46, 51]);
            let missing: BTreeSet<_> = line
                .cliffs
                .iter()
                .filter(|s| {
                    s.origin[0]
                        .abs_diff(center[0])
                        .max(s.origin[1].abs_diff(center[1]))
                        <= 2
                })
                .flat_map(|s| {
                    stamp_clipped(&doc, &scene, s.tile, s.origin, s.base)
                        .unwrap()
                        .into_keys()
                })
                .collect();
            assert!(!missing.is_empty());
            erase(&mut doc, &scene, missing.iter().copied(), 0);
            let repaired = plan(&doc, &scene, &selection).unwrap();
            assert!(
                !repaired.edits.is_empty(),
                "no repair: rotation={rotation}, left={left}"
            );
            repaired.apply(&mut doc).unwrap();
            assert_complete(&doc, &scene, &repaired);
            for (&at, &expected) in &line.edits {
                if !missing.contains(&at) {
                    assert_eq!(
                        value(&doc, &scene, at),
                        expected,
                        "changed an intact oblique template"
                    );
                }
            }
            let actual: BTreeSet<_> = line
                .edits
                .keys()
                .chain(repaired.edits.keys())
                .copied()
                .filter(|&at| cliff(&scene, value(&doc, &scene, at), at).is_some())
                .collect();
            assert_connected(&actual);
            assert!(
                repaired.edits.keys().all(|at| line
                    .edits
                    .keys()
                    .any(|old| at[0].abs_diff(old[0]).max(at[1].abs_diff(old[1])) <= 1)),
                "repair moved away from the oblique line"
            );
            assert!(plan(&doc, &scene, &selection).unwrap().edits.is_empty());
        }
    }
}

#[test]
fn misplaced_flat_manual_line_can_be_repaired_with_a_small_brush() {
    let (mut doc, scene) = setup(4);
    let owned = manual_run(&mut doc, &scene, 18, &MANUAL_ORIGINS, 4);
    for at in owned {
        let v = value(&doc, &scene, at);
        doc.set(
            Target::Terrain(at),
            Some(Value::Terrain(TerrainValue { level: 4, ..v })),
        )
        .unwrap();
    }
    doc.commit("flattened manual tiles");
    let selected = BTreeSet::from([[42, 56]]);
    let repaired = plan(&doc, &scene, &selected).unwrap();
    assert!(!repaired.edits.is_empty());
    repaired.apply(&mut doc).unwrap();
    assert_complete(&doc, &scene, &repaired);
    assert!(plan(&doc, &scene, &selected).unwrap().edits.is_empty());
}

#[test]
fn manual_run_repair_rejects_occupied_cells_without_partial_changes() {
    for object in [false, true] {
        let (mut doc, scene) = setup(0);
        manual_run(&mut doc, &scene, 18, &MANUAL_ORIGINS, 0);
        let selection = cliff_tools::rectangle([35, 47], [53, 70]);
        let repaired = plan(&doc, &scene, &selection).unwrap();
        let at = *repaired
            .edits
            .keys()
            .find(|&&at| cliff(&scene, value(&doc, &scene, at), at).is_none())
            .unwrap();
        if object {
            doc.add_record("Units", at, "Neutral", "GI").unwrap();
        } else {
            doc.set(Target::Overlay(at), Some(Value::Overlay(1, 0)))
                .unwrap();
        }
        doc.commit("obstacle in manual join");
        let before = doc.snapshot().bytes().unwrap();
        assert!(plan(&doc, &scene, &selection).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
}

#[test]
fn manual_run_and_unrelated_plateau_gap_both_repair_in_one_stroke() {
    let (mut doc, scene) = setup(0);
    manual_run(&mut doc, &scene, 18, &MANUAL_ORIGINS, 0);
    let plateau =
        cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([70, 50], [82, 62]), 0).unwrap();
    plateau.apply(&mut doc).unwrap();
    doc.commit("unrelated plateau");
    let s = &plateau.cliffs[plateau.cliffs.len() / 2];
    let missing = stamp(&doc, &scene, s.tile, s.origin, s.base).unwrap();
    erase(&mut doc, &scene, missing.keys().copied(), 0);
    let mut selection = cliff_tools::rectangle([35, 45], [88, 74]);
    selection.retain(|&at| doc.contains_cell(at));
    let repaired = plan(&doc, &scene, &selection).unwrap();
    repaired.apply(&mut doc).unwrap();
    for at in missing.keys() {
        assert!(
            cliff(&scene, value(&doc, &scene, *at), *at).is_some(),
            "unrelated gap skipped at {at:?}"
        );
    }
    let again = plan(&doc, &scene, &selection).unwrap();
    assert!(
        again.edits.is_empty(),
        "a second stroke changed the repaired line or plateau"
    );
}

#[test]
fn manually_erased_open_corner_repairs_without_any_filled_high_ground() {
    for oblique in [false, true] {
        for radius in [2u16, 4] {
            for rotation in 0..4 {
                for left in [false, true] {
                    let (mut doc, scene) = setup(0);
                    let rotate = |at: Cell| {
                        let [mut x, mut y] = at.map(|v| i32::from(v) - 50);
                        for _ in 0..rotation {
                            (x, y) = (-y, x);
                        }
                        [(50 + x) as u16, (50 + y) as u16]
                    };
                    let path = if oblique {
                        [[36, 50], [50, 50], [62, 38]]
                    } else {
                        [[36, 50], [50, 50], [50, 36]]
                    }
                    .map(rotate);
                    let original = super::super::polyline(&doc, &scene, &path, 0, left).unwrap();
                    assert!(original.interior.is_empty());
                    original.apply(&mut doc).unwrap();
                    doc.commit("manually assembled outline");
                    let selected = cliff_tools::rectangle(
                        [47 - radius, 47 - radius],
                        [53 + radius, 53 + radius],
                    );
                    assert!(
                        plan(&doc, &scene, &selected).unwrap().edits.is_empty(),
                        "healthy manual corner changed: rotation={rotation}, left={left}, oblique={oblique}, radius={radius}"
                    );
                    let missing: BTreeSet<_> = original
                        .cliffs
                        .iter()
                        .filter(|s| {
                            s.origin[0].abs_diff(50) <= radius && s.origin[1].abs_diff(50) <= radius
                        })
                        .flat_map(|s| {
                            stamp(&doc, &scene, s.tile, s.origin, 0)
                                .unwrap()
                                .into_keys()
                        })
                        .collect();
                    assert!(!missing.is_empty());
                    erase(&mut doc, &scene, missing.iter().copied(), 0);
                    let before = doc.snapshot().bytes().unwrap();
                    let repaired = plan(&doc, &scene, &selected).unwrap();
                    assert!(
                        !repaired.edits.is_empty(),
                        "0 changes for manual corner: rotation={rotation}, left={left}, oblique={oblique}, radius={radius}"
                    );
                    assert_eq!(doc.snapshot().bytes().unwrap(), before);
                    assert!(repaired.interior.is_empty());
                    for (&at, &v) in &repaired.edits {
                        assert!(cliff(&scene, v, at).is_some());
                        assert!(
                            !original.edits.contains_key(&at) || missing.contains(&at),
                            "changed intact template {at:?}"
                        );
                    }
                    repaired.apply(&mut doc).unwrap();
                    for s in &repaired.cliffs {
                        for (at, v) in
                            stamp_clipped(&doc, &scene, s.tile, s.origin, s.base).unwrap()
                        {
                            assert_eq!(value(&doc, &scene, at), v, "incomplete repaired template");
                        }
                    }
                    let unfilled: Vec<_> = missing
                        .iter()
                        .copied()
                        .filter(|&at| cliff(&scene, value(&doc, &scene, at), at).is_none())
                        .collect();
                    assert!(
                        unfilled.is_empty(),
                        "missing corner cells {unfilled:?}: rotation={rotation}, left={left}, oblique={oblique}, radius={radius}"
                    );
                    // The two arms must be connected after painting across the corner.
                    let cliff_cells: BTreeSet<_> = original
                        .edits
                        .keys()
                        .chain(repaired.edits.keys())
                        .copied()
                        .filter(|&at| cliff(&scene, value(&doc, &scene, at), at).is_some())
                        .collect();
                    let start = *cliff_cells
                        .iter()
                        .min_by_key(|at| at[0].abs_diff(path[0][0]) + at[1].abs_diff(path[0][1]))
                        .unwrap();
                    let end = *cliff_cells
                        .iter()
                        .min_by_key(|at| at[0].abs_diff(path[2][0]) + at[1].abs_diff(path[2][1]))
                        .unwrap();
                    let mut reached = BTreeSet::from([start]);
                    let mut queue = VecDeque::from([start]);
                    while let Some(at) = queue.pop_front() {
                        for dx in -1..=1 {
                            for dy in -1..=1 {
                                if let Some(p) = offset(at, dx, dy)
                                    && cliff_cells.contains(&p)
                                    && reached.insert(p)
                                {
                                    queue.push_back(p);
                                }
                            }
                        }
                    }
                    assert!(
                        reached.contains(&end),
                        "repair did not close the manual corner: rotation={rotation}, left={left}, oblique={oblique}, radius={radius}"
                    );
                    doc.commit("repair corner");
                    assert!(
                        plan(&doc, &scene, &selected).unwrap().edits.is_empty(),
                        "repair must be idempotent: rotation={rotation}, left={left}, oblique={oblique}, radius={radius}"
                    );
                    let after = doc.snapshot().bytes().unwrap();
                    doc.undo();
                    assert_eq!(doc.snapshot().bytes().unwrap(), before);
                    doc.redo();
                    assert_eq!(doc.snapshot().bytes().unwrap(), after);
                }
            }
        }
    }
}

#[test]
fn repair_normalizes_a_manually_flattened_cliff_run_before_joining_the_gap() {
    use ra2_map_document::document::{Target, TerrainValue, Value};

    let (mut doc, scene) = setup(0);
    let original = super::super::polyline(&doc, &scene, &[[28, 40], [52, 40]], 0, false).unwrap();
    original.apply(&mut doc).unwrap();
    doc.commit("native-height cliff run");

    // Simulate hand-painted cliff subtiles whose height byte was left at the
    // surrounding ground level. Erase a small middle section as well.
    let missing: BTreeSet<_> = original
        .edits
        .keys()
        .copied()
        .filter(|at| (39..=42).contains(&at[0]))
        .collect();
    assert!(!missing.is_empty());
    let clear_id = scene.palette.tile_ids.unwrap().clear as u16;
    let clear = scene.catalog.raw_tiles[&clear_id];
    for (&at, &expected) in &original.edits {
        let terrain = if missing.contains(&at) {
            TerrainValue {
                tile: clear,
                sub: 0,
                level: 0,
                ..expected
            }
        } else {
            TerrainValue {
                level: 0,
                ..expected
            }
        };
        doc.set(Target::Terrain(at), Some(Value::Terrain(terrain)))
            .unwrap();
    }
    doc.commit("manually flattened and opened cliff");
    let selection = cliff_tools::rectangle([37, 36], [44, 44]);
    let before = doc.snapshot().bytes().unwrap();
    let repaired = plan(&doc, &scene, &selection).unwrap();
    assert!(!repaired.edits.is_empty());
    assert_eq!(
        doc.snapshot().bytes().unwrap(),
        before,
        "preview must be read-only"
    );
    repaired.apply(&mut doc).unwrap();
    for (&at, &expected) in &original.edits {
        let actual = value(&doc, &scene, at);
        assert_eq!(actual.level, expected.level, "cliff height seam at {at:?}");
        let actual_id = scene.palette.raw_ids[&actual.tile];
        let expected_id = scene.palette.raw_ids[&expected.tile];
        let actual_shape =
            scene.palette.templates[&(actual_id, 0)].cells[usize::from(actual.sub)].unwrap();
        let expected_shape =
            scene.palette.templates[&(expected_id, 0)].cells[usize::from(expected.sub)].unwrap();
        assert_eq!(
            (
                actual_shape.height,
                actual_shape.slope,
                actual_shape.terrain
            ),
            (
                expected_shape.height,
                expected_shape.slope,
                expected_shape.terrain
            ),
            "cliff template seam at {at:?}"
        );
    }
    assert!(
        plan(&doc, &scene, &selection).unwrap().edits.is_empty(),
        "repair must be idempotent"
    );
}
