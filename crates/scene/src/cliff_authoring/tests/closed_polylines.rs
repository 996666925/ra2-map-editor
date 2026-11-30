use super::*;

#[test]
fn polyline_internal_vertex_keeps_native_corners_for_both_sides_and_all_rotations() {
    let (doc, scene) = setup();
    for rotation in 0..4 {
        let rotate = |at: Cell| {
            let (mut x, mut y) = (i32::from(at[0]) - 60, i32::from(at[1]) - 60);
            for _ in 0..rotation {
                (x, y) = (-y, x);
            }
            [(60 + x) as u16, (60 + y) as u16]
        };
        let path = [[40, 60], [60, 60], [60, 40]].map(rotate);
        let closed = [path[0], path[1], path[2], rotate([40, 40]), path[0]];
        for high_left in [true, false] {
            let reference = polyline(&doc, &scene, &closed, 4, high_left).unwrap();
            let p = polyline(&doc, &scene, &path, 4, high_left).unwrap();
            let reversed: Vec<_> = path.into_iter().rev().collect();
            assert_eq!(
                p.edits,
                polyline(&doc, &scene, &reversed, 4, !high_left)
                    .unwrap()
                    .edits
            );
            let cliff_base = scene.palette.tile_ids.unwrap().cliffs.cliff_set.unwrap();
            let corners: Vec<_> = reference
                .cliffs
                .iter()
                .filter(|s| {
                    let dx = i32::from(s.origin[0]) - 60;
                    let dy = i32::from(s.origin[1]) - 60;
                    dx * dx + dy * dy <= 4
                        && !matches!(s.tile - cliff_base + 1, 5..=8 | 15..=18 | 23..=26 | 35..=38)
                })
                .collect();
            assert!(!corners.is_empty());
            for corner in corners {
                assert!(
                    p.cliffs
                        .iter()
                        .any(|s| s.origin == corner.origin && s.tile == corner.tile),
                    "joint must preserve the whole native corner: rotation={rotation}, left={high_left}, origin={:?}",
                    corner.origin
                );
                for (at, v) in stamp(&doc, &scene, corner.tile, corner.origin, 4).unwrap() {
                    assert_eq!(p.edits.get(&at), Some(&v));
                }
            }
        }
    }
}

#[test]
fn polyline_oblique_joint_matches_the_same_corner_when_closed() {
    let (doc, scene) = setup_size(80);
    for rotation in 0..4 {
        let rotate = |at: Cell| {
            let (mut x, mut y) = (i32::from(at[0]) - 80, i32::from(at[1]) - 80);
            for _ in 0..rotation {
                (x, y) = (-y, x);
            }
            [(80 + x) as u16, (80 + y) as u16]
        };
        let path = [[60, 58], [80, 80], [84, 60]].map(rotate);
        let closed = [path[0], path[1], path[2], rotate([64, 38]), path[0]];
        for high_left in [true, false] {
            let reference = polyline(&doc, &scene, &closed, 4, high_left).unwrap();
            let p = polyline(&doc, &scene, &path, 4, high_left).unwrap();
            assert!(p.interior.is_empty());
            let reversed: Vec<_> = path.into_iter().rev().collect();
            assert_eq!(
                p.edits,
                polyline(&doc, &scene, &reversed, 4, !high_left)
                    .unwrap()
                    .edits
            );
            let cliff_base = scene.palette.tile_ids.unwrap().cliffs.cliff_set.unwrap();
            let corners: Vec<_> = reference
                .cliffs
                .iter()
                .filter(|s| {
                    let dx = i32::from(s.origin[0]) - 80;
                    let dy = i32::from(s.origin[1]) - 80;
                    dx * dx + dy * dy <= 16
                        && !matches!(s.tile - cliff_base + 1, 5..=8 | 15..=18 | 23..=26 | 35..=38)
                })
                .collect();
            assert!(!corners.is_empty());
            for corner in corners {
                assert!(
                    p.cliffs
                        .iter()
                        .any(|s| s.origin == corner.origin && s.tile == corner.tile),
                    "oblique joint must match the closed corner: rotation={rotation}, left={high_left}, missing={corner:?}, actual={:?}",
                    p.cliffs
                        .iter()
                        .filter(|s| s.origin[0].abs_diff(80) <= 4 && s.origin[1].abs_diff(80) <= 4)
                        .collect::<Vec<_>>()
                );
                for (at, v) in stamp(&doc, &scene, corner.tile, corner.origin, 4).unwrap() {
                    assert_eq!(p.edits.get(&at), Some(&v));
                }
            }
        }
    }
}

#[test]
fn polyline_closed_direction_chooses_plateau_or_pit_without_changing_the_exterior() {
    let (mut doc, scene) = setup();
    let clockwise = [[40, 40], [64, 40], [64, 64], [40, 64], [40, 40]];
    let mut counterclockwise = clockwise;
    counterclockwise.reverse();
    let before = doc.snapshot().bytes().unwrap();
    for (path, high_left, target) in [
        (&clockwise, false, 8),
        (&clockwise, true, 0),
        (&counterclockwise, true, 8),
        (&counterclockwise, false, 0),
    ] {
        let p = polyline(&doc, &scene, path, 4, high_left).unwrap();
        assert_eq!(p.edits[&[50, 50]].level, target);
        assert!(
            !p.edits.contains_key(&[30, 30]),
            "the exterior must retain its original height"
        );
        p.apply(&mut doc).unwrap();
        complete(&doc, &scene, &p);
        assert_eq!(value(&doc, &scene, [30, 30]).level, 4);
        doc.commit("directed closed cliff");
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
}

#[test]
fn polyline_pits_require_raised_matching_exterior_and_support_the_height_limit() {
    let (mut doc, scene) = setup();
    let path = [[40, 40], [64, 40], [64, 64], [40, 64], [40, 40]];
    for ground in [0, 127] {
        for c in &scene.cells {
            let at = [c.rx, c.ry];
            if doc.check_cell(at).is_ok() {
                doc.set(
                    Target::Terrain(at),
                    Some(Value::Terrain(TerrainValue {
                        level: ground,
                        ..value(&doc, &scene, at)
                    })),
                )
                .unwrap();
            }
        }
        doc.commit("reference ground");
        let before = doc.snapshot().bytes().unwrap();
        if ground == 0 {
            let error = polyline(&doc, &scene, &path, 0, true).err().unwrap();
            assert!(error.to_string().contains("请先抬高地面"));
            let error = polyline(&doc, &scene, &path, 4, true).err().unwrap();
            assert!(error.to_string().contains("轮廓外侧地面须统一"));
            assert_eq!(doc.snapshot().bytes().unwrap(), before);
            continue;
        }
        let p = polyline(&doc, &scene, &path, ground, true).unwrap();
        assert_eq!(p.base, 123);
        assert!(p.interior.iter().all(|at| p.edits[at].level == 123));
        assert!(p.edits.values().all(|v| (123..=127).contains(&v.level)));
        p.apply(&mut doc).unwrap();
        complete(&doc, &scene, &p);
        for c in &scene.cells {
            let at = [c.rx, c.ry];
            if doc.check_cell(at).is_ok() && !p.edits.contains_key(&at) {
                assert_eq!(value(&doc, &scene, at).level, ground);
            }
        }
        doc.commit("maximum height pit");
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
}

#[test]
fn polyline_closed_unifies_uneven_interior_independent_of_direction() {
    let (mut doc, scene) = setup();
    doc.set(
        Target::Terrain([50, 50]),
        Some(Value::Terrain(TerrainValue {
            level: 12,
            ..value(&doc, &scene, [50, 50])
        })),
    )
    .unwrap();
    doc.commit("uneven ground");
    let before = doc.snapshot().bytes().unwrap();
    let path = [[40, 40], [64, 40], [64, 64], [40, 64], [40, 40]];
    let p = polyline(&doc, &scene, &path, 4, false).unwrap();
    let mut reversed = path;
    reversed.reverse();
    assert_eq!(
        p.edits,
        polyline(&doc, &scene, &reversed, 4, true).unwrap().edits
    );
    assert!(!p.interior.is_empty());
    assert!(p.interior.iter().all(|at| p.edits[at].level == 8));
    p.apply(&mut doc).unwrap();
    complete(&doc, &scene, &p);
    assert_eq!(doc.terrain([50, 50]).unwrap().level, 8);
    doc.commit("closed cliff");
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}
