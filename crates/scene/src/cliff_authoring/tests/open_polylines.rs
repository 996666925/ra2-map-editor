use super::*;

#[test]
fn polyline_open_faces_all_directions_keep_only_complete_edge_templates() {
    let (mut doc, scene) = setup();
    let before = doc.snapshot().bytes().unwrap();
    for high_left in [false, true] {
        for (dx, dy) in [
            (16, 0),
            (0, 16),
            (-16, 0),
            (0, -16),
            (16, 16),
            (-16, 16),
            (16, -16),
            (-16, -16),
        ] {
            let a = [60, 60];
            let b = offset(a, dx, dy).unwrap();
            let p = polyline(&doc, &scene, &[a, b], 4, high_left).unwrap();
            assert!(!p.cliffs.is_empty());
            assert!(
                p.interior.is_empty(),
                "open edges must never fill a strip or polygon"
            );
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            let reversed = polyline(&doc, &scene, &[b, a], 4, !high_left).unwrap();
            assert_eq!(
                p.edits, reversed.edits,
                "reversing the edge and high side preserves geometry"
            );
            let mut covered = BTreeSet::new();
            let mut main_faces = 0;
            for s in &p.cliffs {
                let x = i32::from(s.origin[0]) - i32::from(a[0]);
                let y = i32::from(s.origin[1]) - i32::from(a[1]);
                let t = dx * x + dy * y;
                if crate::coastal_cliffs::piece(&scene, s.tile).is_some()
                    && (dx * y - dy * x).abs() <= 2 * (dx.abs() + dy.abs())
                    && (0..=dx * dx + dy * dy).contains(&t)
                {
                    main_faces += 1;
                }
                let template = &scene.palette.templates[&(s.tile, 0)];
                for (i, c) in template.cells.iter().enumerate() {
                    if c.is_some() {
                        covered.insert(
                            offset(
                                s.origin,
                                i as i32 % i32::from(template.width),
                                i as i32 / i32::from(template.width),
                            )
                            .unwrap(),
                        );
                    }
                }
            }
            assert!(main_faces > 0, "the requested cliff face must be present");
            assert_eq!(
                covered,
                p.edits.keys().copied().collect(),
                "open paths must write cliff template cells only"
            );
            for s in &p.cliffs {
                assert!(
                    crate::coastal_cliffs::piece(&scene, s.tile).is_some(),
                    "open paths must never add ramp templates"
                );
                let x = i32::from(s.origin[0]) - i32::from(a[0]);
                let y = i32::from(s.origin[1]) - i32::from(a[1]);
                assert!((dx * y - dy * x).abs() <= 2 * (dx.abs() + dy.abs()));
                assert!(
                    (0..=dx * dx + dy * dy).contains(&(dx * x + dy * y)),
                    "no end caps or return faces"
                );
            }
            p.apply(&mut doc).unwrap();
            complete(&doc, &scene, &p);
            doc.commit("open edge");
            let saved = doc.snapshot().bytes().unwrap();
            let (loaded, _) = ra2_map_document::source::SourceMap::parse(
                "open.map".into(),
                "test".into(),
                saved.clone(),
            )
            .unwrap();
            let reopened = MapDocument::new(loaded.edit_base.as_ref().unwrap().clone());
            for (&at, &v) in &p.edits {
                assert_eq!(reopened.terrain(at), Some(v));
            }
            doc.undo();
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            doc.redo();
            assert_eq!(doc.snapshot().bytes().unwrap(), saved);
            doc.undo();
        }
    }
}

#[test]
fn polyline_oblique_edges_do_not_accept_uncovered_height_boundaries() {
    let (doc, scene) = setup();
    let start = [55, 55];
    let mut oblique = 0;
    for dx in [-17, -11, -5, 0, 5, 11, 17] {
        for dy in [-17, -11, -5, 0, 5, 11, 17] {
            if dx == 0 && dy == 0 {
                continue;
            }
            let end = offset(start, dx, dy).unwrap();
            for high_left in [false, true] {
                let Ok(p) = polyline(&doc, &scene, &[start, end], 4, high_left) else {
                    continue;
                };
                if dx != 0 && dy != 0 && dx.abs() != dy.abs() {
                    oblique += 1;
                }
                assert_eq!(
                    p.edits,
                    polyline(&doc, &scene, &[end, start], 4, !high_left)
                        .unwrap()
                        .edits
                );
                let rim: BTreeSet<_> = cell_line(start, end).into_iter().collect();
                let high = |at: Cell| {
                    let x = i32::from(at[0]) - i32::from(start[0]);
                    let y = i32::from(at[1]) - i32::from(start[1]);
                    rim.contains(&at)
                        || if high_left {
                            dx * y - dy * x <= 0
                        } else {
                            dx * y - dy * x >= 0
                        }
                };
                let project = |at: Cell| {
                    let x = i32::from(at[0]) - i32::from(start[0]);
                    let y = i32::from(at[1]) - i32::from(start[1]);
                    (x * dx + y * dy) as f64 / f64::from(dx * dx + dy * dy)
                };
                for at in cliff_tools::rectangle([35, 35], [75, 75]) {
                    for (nx, ny) in [(1, 0), (0, 1)] {
                        let next = offset(at, nx, ny).unwrap();
                        if (0.15..0.85).contains(&project(at))
                            && (0.15..0.85).contains(&project(next))
                            && high(at) != high(next)
                        {
                            assert!(
                                p.edits.contains_key(&at) || p.edits.contains_key(&next),
                                "uncovered edge {start:?}->{end:?}, left={high_left}: {at:?}->{next:?}"
                            );
                        }
                    }
                }
            }
        }
    }
    assert!(
        oblique > 0,
        "the coverage check must exercise accepted oblique lines"
    );
}

#[test]
fn polyline_near_grid_edge_checks_written_templates_not_virtual_padding() {
    let (doc, scene) = setup();
    let path = [[5, 59], [5, 63]];
    for at in path {
        doc.check_cell(at).unwrap();
    }
    for high_left in [true, false] {
        let p = polyline(&doc, &scene, &path, 4, high_left).unwrap();
        assert!(!p.edits.is_empty());
        assert!(p.edits.keys().all(|&at| doc.check_cell(at).is_ok()));
    }
    // Actual template cells can cross Size even when both vertices fit.
    let path = [[2, 60], [2, 61]];
    for high_left in [true, false] {
        let p = polyline(&doc, &scene, &path, 4, high_left).unwrap();
        assert!(!p.edits.is_empty());
        assert!(p.edits.keys().all(|&at| doc.contains_cell(at)));
    }
}

#[test]
fn polyline_open_faces_preserve_surrounding_ground_at_the_maximum_height() {
    let (mut doc, scene) = setup();
    let path = [[50, 55], [70, 55]];
    let p = polyline(&doc, &scene, &path, 4, true).unwrap();
    let stamped: BTreeSet<_> = p
        .cliffs
        .iter()
        .flat_map(|s| {
            stamp(&doc, &scene, s.tile, s.origin, s.base)
                .unwrap()
                .into_keys()
        })
        .collect();
    assert_eq!(stamped, p.edits.keys().copied().collect());
    let at = *p.edits.keys().next().unwrap();
    doc.set(Target::Overlay(at), Some(Value::Overlay(0, 0)))
        .unwrap();
    let before = doc.snapshot().bytes().unwrap();
    assert!(polyline(&doc, &scene, &path, 4, true).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    doc.cancel();
    for c in &scene.cells {
        let at = [c.rx, c.ry];
        if doc.check_cell(at).is_ok() {
            doc.set(
                Target::Terrain(at),
                Some(Value::Terrain(TerrainValue {
                    level: 123,
                    ..value(&doc, &scene, at)
                })),
            )
            .unwrap();
        }
    }
    doc.commit("high ground");
    let before = doc.snapshot().bytes().unwrap();
    let p = polyline(&doc, &scene, &path, 123, true).unwrap();
    assert!(p.edits.values().all(|v| (123..=127).contains(&v.level)));
    assert!(p.edits.values().any(|v| v.level == 127));
    p.apply(&mut doc).unwrap();
    complete(&doc, &scene, &p);
    for c in &scene.cells {
        let at = [c.rx, c.ry];
        if doc.check_cell(at).is_ok() && !p.edits.contains_key(&at) {
            assert_eq!(
                value(&doc, &scene, at).level,
                123,
                "surrounding ground must stay at its original height"
            );
            assert!(
                crate::coastal_cliffs::piece(
                    &scene,
                    scene.palette.raw_ids[&value(&doc, &scene, at).tile]
                )
                .is_none()
            );
        }
    }
    doc.commit("supported high cliff");
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn polyline_turns_and_protected_cells_are_atomic() {
    let (mut doc, scene) = setup();
    for high_left in [false, true] {
        for path in [
            vec![[40, 40], [60, 40], [60, 60]],
            vec![[40, 40], [60, 40], [60, 60], [40, 60]],
            vec![[40, 40], [60, 60], [70, 50]],
        ] {
            let p = polyline(&doc, &scene, &path, 4, high_left).unwrap();
            let middle = [(path[0][0] + path[1][0]) / 2, (path[0][1] + path[1][1]) / 2];
            let at = *p
                .edits
                .iter()
                .find(|(at, v)| {
                    at[0].abs_diff(middle[0]) + at[1].abs_diff(middle[1]) <= 3
                        && crate::coastal_cliffs::piece(&scene, scene.palette.raw_ids[&v.tile])
                            .is_some()
                })
                .expect("the requested face remains at the middle of the first segment")
                .0;
            doc.set(Target::Overlay(at), Some(Value::Overlay(0, 0)))
                .unwrap();
            let before = doc.snapshot().bytes().unwrap();
            assert!(polyline(&doc, &scene, &path, 4, high_left).is_err());
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            doc.cancel();
        }
    }
    for path in [&[][..], &[[40, 40]][..], &[[40, 40], [40, 40]][..]] {
        assert!(polyline(&doc, &scene, path, 4, true).is_err());
    }
    assert!(polyline(&doc, &scene, &[[40, 40], [60, 40]], 124, true).is_err());
    for path in [
        vec![[40, 40], [60, 60], [40, 60], [60, 40]],
        vec![[40, 40], [60, 40], [50, 40]],
        vec![[40, 40], [60, 40], [60, 60], [50, 40]],
    ] {
        assert!(polyline(&doc, &scene, &path, 4, true).is_err());
    }
}
