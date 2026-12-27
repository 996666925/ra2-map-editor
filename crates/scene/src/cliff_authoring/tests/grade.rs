use super::*;
use crate::flatten_tools::RAMPS;

fn heights(scene: &MapScene, v: TerrainValue) -> [u8; 4] {
    let id = scene.palette.raw_ids[&v.tile];
    let slope = scene.palette.templates[&(id, 0)].cells[v.sub as usize]
        .unwrap()
        .slope;
    RAMPS[slope as usize].map(|d| d + v.level)
}

fn continuous(doc: &MapDocument, scene: &MapScene, p: &PlateauPlan) {
    let mut vertices = BTreeMap::new();
    let mut area = BTreeSet::new();
    for &at in p.edits.keys() {
        area.insert(at);
        area.extend(crate::terrain_tools::neighbors(at));
    }
    for at in area {
        let v = p
            .edits
            .get(&at)
            .copied()
            .unwrap_or_else(|| value(doc, scene, at));
        let id = scene.palette.raw_ids[&v.tile];
        if scene.palette.templates[&(id, 0)].cells.len() != 1 || cliff(scene, v, at).is_some() {
            continue;
        }
        for ((x, y), h) in [(0, 0), (1, 0), (1, 1), (0, 1)]
            .into_iter()
            .zip(heights(scene, v))
        {
            let key = [at[0] + x, at[1] + y];
            if let Some(previous) = vertices.insert(key, h) {
                assert_eq!(
                    previous, h,
                    "mismatched heights at {key:?} bordering {at:?}"
                );
            }
        }
    }
}

#[test]
fn graded_ramps_anchor_both_landings_and_blend_each_shared_vertex() {
    let (mut doc, scene) = setup();
    let start = [48, 48];
    let before = doc.snapshot().bytes().unwrap();
    for (end, width, level, steep) in [
        ([61, 48], 4, 10, false),
        ([48, 57], 3, 0, false),
        ([39, 51], 1, 9, false),
        ([54, 40], 5, 11, false),
        ([42, 42], 2, 14, true),
        ([53, 53], 5, 10, true),
        ([40, 56], 4, 9, false),
        ([64, 51], 6, 0, true),
    ] {
        let options = RampOptions {
            width,
            end_level: Some(level),
            steep,
            ..Default::default()
        };
        let p = graded_ramp(&doc, &scene, start, end, options)
            .unwrap_or_else(|e| panic!("{end:?}: {e:#}"));
        assert_eq!(p.base, 4.min(level));
        let after = |at| {
            p.edits
                .get(&at)
                .copied()
                .unwrap_or_else(|| value(&doc, &scene, at))
        };
        assert_eq!(heights(&scene, after(start)), [4; 4]);
        assert_eq!(heights(&scene, after(end)), [level; 4]);
        continuous(&doc, &scene, &p);
        assert_eq!(
            p.interior.len(),
            cell_line(start, end).len() * usize::from(width)
        );
        let reversed = graded_ramp(
            &doc,
            &scene,
            end,
            start,
            RampOptions {
                start_level: Some(level),
                end_level: None,
                ..options
            },
        )
        .unwrap();
        assert_eq!(reversed.edits, p.edits);
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        p.apply(&mut doc).unwrap();
        doc.commit("graded slope");
        let bytes = doc.snapshot().bytes().unwrap();
        let (source, _) = ra2_map_document::source::SourceMap::parse(
            "graded.map".into(),
            "test".into(),
            bytes.clone(),
        )
        .unwrap();
        let reopened = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
        for (&at, &v) in &p.edits {
            assert_eq!(value(&reopened, &scene, at), v);
        }
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        doc.redo();
        assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
        doc.undo();
    }
}

#[test]
fn graded_ramps_cross_each_land_cliff_between_complete_ends() {
    let (mut doc, scene) = setup();
    cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([36, 36], [64, 64]), 4)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");
    let before = doc.snapshot().bytes().unwrap();
    for (start, end) in [
        ([50, 59], [50, 71]),
        ([59, 50], [71, 50]),
        ([42, 50], [30, 50]),
        ([50, 42], [50, 30]),
        ([46, 59], [52, 71]),
        ([42, 48], [30, 52]),
    ] {
        for width in [1, 3, 6] {
            let options = RampOptions {
                width,
                ..Default::default()
            };
            let p = graded_ramp(&doc, &scene, start, end, options)
                .unwrap_or_else(|e| panic!("{start:?}->{end:?} width {width}: {e:#}"));
            continuous(&doc, &scene, &p);
            let rev = graded_ramp(&doc, &scene, end, start, options).unwrap();
            assert_eq!(rev.edits, p.edits);
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            p.apply(&mut doc).unwrap();
            complete(&doc, &scene, &p);
            assert_eq!(heights(&scene, value(&doc, &scene, start)), [8; 4]);
            assert_eq!(heights(&scene, value(&doc, &scene, end)), [4; 4]);
            doc.commit("cross cliff");
            doc.undo();
        }
    }
}

#[test]
fn graded_ramps_cross_convex_corners() {
    check_corner_grades(false);
}

#[test]
fn graded_ramps_cross_inner_corners() {
    check_corner_grades(true);
}

fn check_corner_grades(inner: bool) {
    let (flat, scene) = setup();
    let corner = [53, 53];
    for (ox, oy) in [(1, 1), (-1, 1), (1, -1), (-1, -1)] {
        let mut doc = flat.fork();
        let mut plateau = cliff_tools::rectangle([36, 36], [70, 70]);
        plateau.retain(|at| {
            let x = (i32::from(at[0]) - i32::from(corner[0])) * ox;
            let y = (i32::from(at[1]) - i32::from(corner[1])) * oy;
            if inner {
                x < 0 || y < 0
            } else {
                x <= 0 && y <= 0
            }
        });
        cliff_tools::plan(&doc, &scene, plateau, 4)
            .unwrap()
            .apply(&mut doc)
            .unwrap();
        doc.commit("corner");
        let along = |n: i32| offset(corner, ox * n, oy * n).unwrap();
        let start = along(-6);
        for (width, end, middle) in [(1, along(6), 6), (7, along(6), 6), (7, along(11), 7)] {
            let options = RampOptions {
                width,
                ..Default::default()
            };
            let before = doc.snapshot().bytes().unwrap();
            let plan = graded_ramp(&doc, &scene, start, end, options)
                .unwrap_or_else(|e| panic!("{start:?} -> {end:?}, width {width}: {e:#}"));
            let reversed = graded_ramp(&doc, &scene, end, start, options).unwrap();
            assert_eq!(reversed.edits, plan.edits);
            continuous(&doc, &scene, &plan);
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            plan.apply(&mut doc).unwrap();
            complete(&doc, &scene, &plan);
            assert_eq!(heights(&scene, value(&doc, &scene, start)), [8; 4]);
            assert_eq!(heights(&scene, value(&doc, &scene, end)), [4; 4]);
            // Moving the lower landing changes the profile across the old corner.
            assert_eq!(heights(&scene, value(&doc, &scene, corner)), [middle; 4]);
            doc.commit("corner grade");
            let after = doc.snapshot().bytes().unwrap();
            assert_ne!(before, after);
            doc.undo();
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            doc.redo();
            assert_eq!(doc.snapshot().bytes().unwrap(), after);
            if width == 1 {
                let (source, _) = ra2_map_document::source::SourceMap::parse(
                    "corner-grade.map".into(),
                    "test".into(),
                    after,
                )
                .unwrap();
                doc = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
                complete(&doc, &scene, &plan);
            }
        }
    }
}

#[test]
fn graded_ramps_fit_offset_strokes_and_extend_a_straight_opening_around_a_bend() {
    let (mut plateau, scene) = setup();
    cliff_tools::plan(
        &plateau,
        &scene,
        cliff_tools::rectangle([36, 36], [64, 64]),
        4,
    )
    .unwrap()
    .apply(&mut plateau)
    .unwrap();
    plateau.commit("plateau");
    for (start, end, width) in [
        ([58, 59], [72, 69], 4),
        ([61, 57], [64, 71], 3),
        ([63, 59], [63, 71], 3),
    ] {
        let options = RampOptions {
            width,
            ..Default::default()
        };
        let plan = graded_ramp(&plateau, &scene, start, end, options)
            .unwrap_or_else(|e| panic!("{start:?} -> {end:?}: {e:#}"));
        continuous(&plateau, &scene, &plan);
        assert_eq!(
            plan.edits,
            graded_ramp(&plateau, &scene, end, start, options)
                .unwrap()
                .edits
        );
        let mut copy = plateau.fork();
        plan.apply(&mut copy).unwrap();
        complete(&copy, &scene, &plan);
        assert_eq!(heights(&scene, value(&copy, &scene, start)), [8; 4]);
        assert_eq!(heights(&scene, value(&copy, &scene, end)), [4; 4]);
    }
    let first = graded_ramp(&plateau, &scene, [55, 59], [55, 71], RampOptions::default()).unwrap();
    first.apply(&mut plateau).unwrap();
    plateau.commit("straight opening");
    let second = graded_ramp(&plateau, &scene, [59, 59], [71, 71], RampOptions::default()).unwrap();
    continuous(&plateau, &scene, &second);
    second.apply(&mut plateau).unwrap();
    complete(&plateau, &scene, &second);
    for (&at, &old) in &first.edits {
        if at[0] <= 55 {
            assert_eq!(
                value(&plateau, &scene, at),
                old,
                "unexpected edit at {at:?}"
            );
        }
    }
}

#[test]
fn graded_ramps_widen_and_extend_the_saved_opening_on_each_edge() {
    let (mut plateau, scene) = setup();
    cliff_tools::plan(
        &plateau,
        &scene,
        cliff_tools::rectangle([36, 36], [64, 64]),
        4,
    )
    .unwrap()
    .apply(&mut plateau)
    .unwrap();
    plateau.commit("plateau");
    for (start, end, longer) in [
        ([50, 59], [50, 71], [50, 76]),
        ([59, 50], [71, 50], [76, 50]),
        ([42, 50], [30, 50], [25, 50]),
        ([50, 42], [50, 30], [50, 25]),
        ([46, 59], [52, 71], [54, 76]),
    ] {
        let mut doc = plateau.fork();
        let narrow = RampOptions {
            width: 1,
            ..Default::default()
        };
        let first = graded_ramp(&doc, &scene, start, end, narrow).unwrap();
        first.apply(&mut doc).unwrap();
        doc.commit("narrow");
        let (source, _) = ra2_map_document::source::SourceMap::parse(
            "narrow.map".into(),
            "test".into(),
            doc.snapshot().bytes().unwrap(),
        )
        .unwrap();
        let mut doc = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
        let options = RampOptions { width: 7, ..narrow };
        for to in [end, longer] {
            let before = doc.snapshot().bytes().unwrap();
            let next = graded_ramp(&doc, &scene, start, to, options)
                .unwrap_or_else(|e| panic!("{start:?} -> {to:?}: {e:#}"));
            continuous(&doc, &scene, &next);
            let reverse = graded_ramp(&doc, &scene, to, start, options).unwrap();
            assert_eq!(reverse.edits, next.edits);
            next.apply(&mut doc).unwrap();
            complete(&doc, &scene, &next);
            doc.commit("redraw");
            let after = doc.snapshot().bytes().unwrap();
            assert_ne!(before, after);
            let same = graded_ramp(&doc, &scene, start, to, options).unwrap();
            assert!(
                same.edits
                    .iter()
                    .all(|(&at, &v)| v == value(&doc, &scene, at))
            );
            doc.undo();
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            doc.redo();
            assert_eq!(doc.snapshot().bytes().unwrap(), after);
        }
    }
}

#[test]
fn graded_ramps_shift_one_end_without_overwriting_the_old_run_or_obstacles() {
    let (mut doc, scene) = setup();
    cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([36, 36], [64, 64]), 4)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");
    let first = graded_ramp(&doc, &scene, [50, 59], [50, 71], RampOptions::default()).unwrap();
    first.apply(&mut doc).unwrap();
    doc.commit("first");
    let extend =
        |doc: &MapDocument| graded_ramp(doc, &scene, [54, 59], [54, 71], RampOptions::default());
    let next = extend(&doc).unwrap();
    continuous(&doc, &scene, &next);
    let moved = first
        .edits
        .keys()
        .copied()
        .find(|&at| {
            ramp_join::straight_end(&doc, &scene, at).is_some_and(|e| e.right)
                && next.edits.get(&at).is_some_and(|&v| v != first.edits[&at])
                && !next.interior.contains(&at)
        })
        .expect("the right cap must move beyond the new strip");
    for obstacle in ["overlay", "unit", "broken cap"] {
        match obstacle {
            "overlay" => doc
                .set(Target::Overlay(moved), Some(Value::Overlay(1, 0)))
                .unwrap(),
            "unit" => {
                doc.add_record("Units", moved, "Neutral", "GI").unwrap();
            }
            _ => {
                let cell = clear(&scene, value(&doc, &scene, moved), 4).unwrap();
                doc.set(Target::Terrain(moved), Some(Value::Terrain(cell)))
                    .unwrap();
            }
        }
        doc.commit(obstacle);
        let before = doc.snapshot().bytes().unwrap();
        assert!(extend(&doc).is_err(), "{obstacle}");
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        doc.undo();
    }
    next.apply(&mut doc).unwrap();
    complete(&doc, &scene, &next);
    for (&at, &old) in &first.edits {
        if at[0] <= 50 {
            assert_eq!(value(&doc, &scene, at), old, "unexpected edit at {at:?}");
        }
    }
}

#[test]
fn graded_ramps_reject_invalid_profiles_and_obstructed_shoulders_atomically() {
    let (mut doc, scene) = setup();
    let start = [45, 45];
    let end = [56, 45];
    let opts = RampOptions {
        end_level: Some(8),
        ..Default::default()
    };
    for (b, options) in [
        (end, RampOptions::default()),
        (start, opts),
        ([48, 48], opts),
        ([0, 0], opts),
        (end, RampOptions { width: 0, ..opts }),
        (end, RampOptions { width: 51, ..opts }),
        (
            end,
            RampOptions {
                end_level: Some(128),
                ..opts
            },
        ),
    ] {
        assert!(graded_ramp(&doc, &scene, start, b, options).is_err());
    }
    for at in [[56, 48], [50, 45]] {
        for unit in [false, true] {
            if unit {
                doc.add_record("Units", at, "Neutral", "GI").unwrap();
            } else {
                doc.set(Target::Overlay(at), Some(Value::Overlay(1, 0)))
                    .unwrap();
            }
            doc.commit("blocked");
            let before = doc.snapshot().bytes().unwrap();
            assert!(graded_ramp(&doc, &scene, start, end, opts).is_err());
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            doc.undo();
        }
    }
}
