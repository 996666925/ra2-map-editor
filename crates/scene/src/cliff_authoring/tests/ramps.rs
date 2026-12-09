use super::*;

#[test]
fn ramps_in_all_four_directions_replace_complete_cliffs_and_undo_as_one() {
    let (mut doc, scene) = setup();
    cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([40, 40], [58, 58]), 4)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");
    let before = doc.snapshot().bytes().unwrap();
    for (start, end) in [
        ([49, 58], [49, 63]),
        ([58, 49], [63, 49]),
        ([49, 40], [49, 35]),
        ([40, 49], [35, 49]),
    ] {
        let p = ramp(&doc, &scene, start, end, 4).unwrap();
        p.apply(&mut doc).unwrap();
        complete(&doc, &scene, &p);
        assert!(p.edits.values().any(|v| (5..8).contains(&v.level)));
        doc.commit("ramp");
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
    assert!(
        ramp(&doc, &scene, [49, 49], [49, 54], 4).is_err(),
        "flat centre has no cliff to replace"
    );
    doc.add_record("Units", [49, 58], "Neutral", "GI").unwrap();
    doc.commit("block");
    assert!(ramp(&doc, &scene, [49, 58], [49, 63], 4).is_err());
}

#[test]
fn reshaping_another_edge_preserves_existing_ramp_templates() {
    let (mut doc, scene) = setup();
    cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([40, 40], [58, 58]), 4)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");
    let entrance = ramp(&doc, &scene, [49, 58], [49, 63], 4).unwrap();
    entrance.apply(&mut doc).unwrap();
    doc.commit("ramp");
    let p = reshape(
        &doc,
        &scene,
        cliff_tools::rectangle([55, 40], [65, 53]),
        4,
        false,
    )
    .unwrap();
    p.apply(&mut doc).unwrap();
    for (&at, &v) in &entrance.edits {
        assert_eq!(value(&doc, &scene, at), v);
    }
}

#[test]
fn ramp_width_drag_fills_continuous_slopes_in_both_directions_on_every_edge() {
    let (mut doc, scene) = setup();
    cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([40, 40], [58, 58]), 4)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");
    let before = doc.snapshot().bytes().unwrap();
    for (start, axis, slope) in [
        ([49, 58], 0, 4),
        ([58, 49], 1, 3),
        ([49, 40], 0, 2),
        ([40, 49], 1, 1),
    ] {
        let narrow = ramp(&doc, &scene, start, start, 4).unwrap();
        for delta in [-4, -2, 2, 4] {
            let mut end = start;
            end[axis] = (i32::from(end[axis]) + delta) as u16;
            let p = ramp(&doc, &scene, start, end, 4)
                .unwrap_or_else(|e| panic!("{start:?} -> {end:?}: {e:#}"));
            assert_eq!(
                p.edits.len(),
                narrow.edits.len() + delta.unsigned_abs() as usize * 4
            );
            let id = (scene.palette.tile_ids.unwrap().ramp_base + slope - 1) as u16;
            let strips: Vec<_> = p.cliffs.iter().filter(|s| s.tile == id).collect();
            assert_eq!(strips.len(), delta.unsigned_abs() as usize * 4);
            // Each inserted lane has the same four consecutive slope cells,
            // with one level per step, as the inner edges of the two end caps.
            let lanes: BTreeSet<_> = strips.iter().map(|s| s.origin[axis]).collect();
            for lane in lanes {
                let mut steps: Vec<_> = strips
                    .iter()
                    .filter(|s| s.origin[axis] == lane)
                    .copied()
                    .collect();
                steps.sort_by_key(|s| s.origin[1 - axis]);
                assert_eq!(steps.len(), 4);
                assert_eq!(
                    steps.iter().map(|s| s.base).collect::<Vec<_>>(),
                    if slope >= 3 {
                        vec![7, 6, 5, 4]
                    } else {
                        vec![4, 5, 6, 7]
                    }
                );
                assert_eq!(steps[3].origin[1 - axis] - steps[0].origin[1 - axis], 3);
            }
            assert_eq!(
                doc.snapshot().bytes().unwrap(),
                before,
                "preview must be read-only"
            );
            p.apply(&mut doc).unwrap();
            complete(&doc, &scene, &p);
            doc.commit("wide ramp");
            let after = doc.snapshot().bytes().unwrap();
            let (source, _) = ra2_map_document::source::SourceMap::parse(
                "wide.map".into(),
                "test".into(),
                after.clone(),
            )
            .unwrap();
            let reopened = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
            complete(&reopened, &scene, &p);
            doc.undo();
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            doc.redo();
            assert_eq!(doc.snapshot().bytes().unwrap(), after);
            doc.undo();
        }
    }
}

#[test]
fn wide_ramp_rejects_obstructions_and_corners_without_partial_changes() {
    let (mut doc, scene) = setup();
    cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([40, 40], [58, 58]), 4)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");
    let start = [49, 58];
    let end = [53, 58];
    let narrow = ramp(&doc, &scene, start, start, 4).unwrap();
    let wide = ramp(&doc, &scene, start, end, 4).unwrap();
    let at = *wide
        .edits
        .keys()
        .find(|at| !narrow.edits.contains_key(*at))
        .unwrap();
    for unit in [false, true] {
        if unit {
            doc.add_record("Units", at, "Neutral", "GI").unwrap();
        } else {
            doc.set(Target::Overlay(at), Some(Value::Overlay(1, 0)))
                .unwrap();
        }
        doc.commit("obstruction");
        let before = doc.snapshot().bytes().unwrap();
        assert!(ramp(&doc, &scene, start, start, 4).is_ok());
        assert!(ramp(&doc, &scene, start, end, 4).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        doc.undo();
    }
    let before = doc.snapshot().bytes().unwrap();
    for end in [[65, 58], [30, 58]] {
        assert!(ramp(&doc, &scene, start, end, 4).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
}

#[test]
fn rectangular_corner_slopes_cover_the_corner_and_join_both_edges() {
    let (mut doc, scene) = setup();
    cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([40, 40], [58, 58]), 4)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");
    let before = doc.snapshot().bytes().unwrap();
    let ramp_base = scene.palette.tile_ids.unwrap().ramp_base as u16;
    for (corner, outward, slope) in [
        ([40, 40], [-1, -1], 5),
        ([58, 40], [1, -1], 6),
        ([40, 58], [-1, 1], 8),
        ([58, 58], [1, 1], 7),
    ] {
        for (dx, dy) in [(0, 0), (2, 0), (0, 2), (4, 0), (0, 4), (2, 2), (-2, -2)] {
            let end = offset(corner, -outward[0] * dx, -outward[1] * dy).unwrap();
            let p = ramp(&doc, &scene, corner, end, 4)
                .unwrap_or_else(|e| panic!("{corner:?} -> {end:?}: {e:#}"));
            for k in 0..4 {
                let at = offset(corner, outward[0] * k, outward[1] * k).unwrap();
                assert_eq!(
                    p.edits[&at].tile,
                    scene.catalog.raw_tiles[&(ramp_base + slope - 1)]
                );
                assert_eq!(p.edits[&at].level, 7 - k as u8);
            }
            // Shared vertices must have identical heights throughout the
            // straight and diagonal body, including its unchanged flat rim.
            let patterns = [
                [0, 0, 0, 0],
                [0, 1, 1, 0],
                [0, 0, 1, 1],
                [1, 0, 0, 1],
                [1, 1, 0, 0],
                [0, 0, 1, 0],
                [0, 0, 0, 1],
                [1, 0, 0, 0],
                [0, 1, 0, 0],
            ];
            let mut vertices = BTreeMap::new();
            for (&at, &v) in &p.edits {
                let id = scene.palette.raw_ids[&v.tile];
                if !(ramp_base..ramp_base + 8).contains(&id) {
                    continue;
                }
                let shape = usize::from(id - ramp_base + 1);
                for ((x, y), h) in [(0, 0), (1, 0), (1, 1), (0, 1)]
                    .into_iter()
                    .zip(patterns[shape])
                {
                    let vertex = (at[0] + x, at[1] + y);
                    let height = v.level + h;
                    if let Some(old) = vertices.insert(vertex, height) {
                        assert_eq!(old, height, "surface seam at {vertex:?}");
                    }
                }
                for (dx, dy, own) in [
                    (1, 0, [1, 2]),
                    (-1, 0, [0, 3]),
                    (0, 1, [3, 2]),
                    (0, -1, [0, 1]),
                ] {
                    let n = offset(at, dx, dy).unwrap();
                    if p.edits.contains_key(&n) {
                        continue;
                    }
                    let old = value(&doc, &scene, n);
                    let old_id = scene.palette.raw_ids[&old.tile];
                    if old_id != scene.palette.tile_ids.unwrap().clear as u16 {
                        continue;
                    }
                    for a in own {
                        assert_eq!(
                            v.level + patterns[shape][a],
                            old.level,
                            "slope must meet flat ground at {at:?} -> {n:?}"
                        );
                    }
                }
            }
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            p.apply(&mut doc).unwrap();
            complete(&doc, &scene, &p);
            doc.commit("corner ramp");
            let after = doc.snapshot().bytes().unwrap();
            let (source, _) = ra2_map_document::source::SourceMap::parse(
                "corner.map".into(),
                "test".into(),
                after.clone(),
            )
            .unwrap();
            let reopened = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
            complete(&reopened, &scene, &p);
            doc.undo();
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            doc.redo();
            assert_eq!(doc.snapshot().bytes().unwrap(), after);
            doc.undo();
        }
    }
}

#[test]
fn corner_slope_obstructions_and_excess_width_are_atomic() {
    let (mut doc, scene) = setup();
    cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([40, 40], [58, 58]), 4)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");
    for start in [[40, 40], [58, 40], [40, 58], [58, 58]] {
        for unit in [false, true] {
            if unit {
                doc.add_record("Units", start, "Neutral", "GI").unwrap();
            } else {
                doc.set(Target::Overlay(start), Some(Value::Overlay(1, 0)))
                    .unwrap();
            }
            doc.commit("obstruction");
            let before = doc.snapshot().bytes().unwrap();
            assert!(
                ramp(&doc, &scene, start, start, 4).is_err(),
                "corner must actually be edited"
            );
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            doc.undo();
        }
    }
    let before = doc.snapshot().bytes().unwrap();
    assert!(ramp(&doc, &scene, [58, 58], [28, 58], 4).is_err());
    assert!(ramp(&doc, &scene, [49, 49], [51, 49], 4).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn tall_cliffs_support_reshaping_ramps_save_reload_and_atomic_height_limits() {
    for base in [11, 24, 100, cliff_tools::MAX_CLIFF_BASE] {
        let (mut doc, scene) = setup();
        for cell in &scene.cells {
            let at = [cell.rx, cell.ry];
            let v = clear(&scene, value(&doc, &scene, at), base).unwrap();
            doc.set(Target::Terrain(at), Some(Value::Terrain(v)))
                .unwrap();
        }
        doc.commit("elevated ground");
        let ground = doc.snapshot().bytes().unwrap();
        let p = cliff_tools::plan(
            &doc,
            &scene,
            cliff_tools::rectangle([40, 40], [58, 58]),
            base,
        )
        .unwrap();
        p.apply(&mut doc).unwrap();
        complete(&doc, &scene, &p);
        doc.commit("tall plateau");
        let plateau = doc.snapshot().bytes().unwrap();
        assert_eq!(value(&doc, &scene, [49, 49]).level, base + 4);
        for (start, end) in [
            ([49, 58], [51, 58]),
            ([58, 49], [58, 51]),
            ([49, 40], [51, 40]),
            ([40, 49], [40, 51]),
            ([58, 58], [54, 58]),
            ([40, 40], [44, 40]),
            ([58, 40], [54, 40]),
            ([40, 58], [44, 58]),
        ] {
            assert_eq!(infer_base(&doc, &scene, start), base);
            let p = ramp(&doc, &scene, start, end, base).unwrap();
            p.apply(&mut doc).unwrap();
            complete(&doc, &scene, &p);
            doc.commit("tall ramp");
            let after = doc.snapshot().bytes().unwrap();
            let (source, _) = ra2_map_document::source::SourceMap::parse(
                "tall.map".into(),
                "test".into(),
                after.clone(),
            )
            .unwrap();
            let reopened = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
            complete(&reopened, &scene, &p);
            doc.undo();
            assert_eq!(doc.snapshot().bytes().unwrap(), plateau);
            doc.redo();
            assert_eq!(doc.snapshot().bytes().unwrap(), after);
            doc.undo();
        }
        for cut in [false, true] {
            let p = reshape(
                &doc,
                &scene,
                cliff_tools::rectangle([52, 40], [64, 54]),
                base,
                cut,
            )
            .unwrap();
            p.apply(&mut doc).unwrap();
            complete(&doc, &scene, &p);
            doc.commit("tall reshape");
            doc.undo();
            assert_eq!(doc.snapshot().bytes().unwrap(), plateau);
        }
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), ground);
        let path = [[43, 50], [59, 50]];
        let p = polyline(&doc, &scene, &path, base, false).unwrap();
        p.apply(&mut doc).unwrap();
        complete(&doc, &scene, &p);
        doc.commit("tall open cliff");
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), ground);
        for invalid in [cliff_tools::MAX_CLIFF_BASE + 1, u8::MAX] {
            assert!(
                cliff_tools::plan(
                    &doc,
                    &scene,
                    cliff_tools::rectangle([40, 40], [58, 58]),
                    invalid
                )
                .is_err()
            );
            assert!(
                reshape(
                    &doc,
                    &scene,
                    cliff_tools::rectangle([40, 40], [58, 58]),
                    invalid,
                    false
                )
                .is_err()
            );
            assert!(polyline(&doc, &scene, &path, invalid, false).is_err());
            assert!(ramp(&doc, &scene, [49, 58], [51, 58], invalid).is_err());
            assert_eq!(doc.snapshot().bytes().unwrap(), ground);
        }
    }
}

#[test]
fn cliff_variants_do_not_move_the_ramp_landing() {
    let (flat, scene) = setup();
    let region = cliff_tools::rectangle([40, 40], [58, 58]);
    let mut narrow = flat.fork();
    let mut wide = flat.fork();
    cliff_tools::geometry(&flat, &scene, region.clone(), 4)
        .unwrap()
        .apply(&mut narrow)
        .unwrap();
    cliff_tools::plan(&flat, &scene, region, 4)
        .unwrap()
        .apply(&mut wide)
        .unwrap();
    let ramp_cells = |p: PlateauPlan| {
        p.edits
            .into_iter()
            .filter(|(_, v)| {
                crate::coastal_cliffs::piece(&scene, scene.palette.raw_ids[&v.tile]).is_none()
            })
            .collect::<BTreeMap<_, _>>()
    };
    for n in 44..=54 {
        for (start, end) in [
            ([n, 58], [n, 63]),
            ([58, n], [63, n]),
            ([n, 40], [n, 35]),
            ([40, n], [35, n]),
        ] {
            let baseline = ramp(&narrow, &scene, start, end, 4).unwrap();
            let styled = ramp(&wide, &scene, start, end, 4).unwrap();
            assert!(
                ramp_cells(styled) == ramp_cells(baseline),
                "ramp landing shifted at {start:?}"
            );
        }
    }
}
