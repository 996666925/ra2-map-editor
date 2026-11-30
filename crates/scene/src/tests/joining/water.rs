use super::*;

#[test]
fn water_polyline_keeps_concavities_for_both_directions_and_closure_methods() {
    let (mut d, s) = setup();
    let path = [[60, 60], [78, 60], [78, 66], [69, 66], [69, 78], [60, 78]];
    let open = shore_tools::polyline(&d, &s, &path).unwrap();
    let closed: Vec<_> = path.into_iter().chain([path[0]]).collect();
    assert_eq!(
        open.edits,
        shore_tools::polyline(&d, &s, &closed).unwrap().edits
    );
    let reversed: Vec<_> = path.into_iter().rev().collect();
    assert_eq!(
        open.edits,
        shore_tools::polyline(&d, &s, &reversed).unwrap().edits
    );
    undoable(&mut d, &open);
    complete(&d, &s, &open);
    assert!(shore_tools::wet(&s, value(&d, &s, [64, 72])));
    assert!(shore_tools::wet(&s, value(&d, &s, [75, 63])));
    assert!(
        !shore_tools::wet(&s, value(&d, &s, [72, 71])),
        "preserve the dry notch inside the convex hull"
    );
}

#[test]
fn water_polyline_preserves_a_dry_bay_behind_a_narrow_diagonal_mouth() {
    let (mut d, s) = setup();
    let path = [
        [60, 60],
        [68, 60],
        [74, 66],
        [74, 74],
        [87, 74],
        [87, 66],
        [76, 66],
        [70, 60],
        [94, 60],
        [94, 86],
        [60, 86],
    ];
    let p = shore_tools::polyline(&d, &s, &path).unwrap();
    p.apply(&mut d).unwrap();
    assert!(shore_tools::wet(&s, value(&d, &s, [82, 80])));
    assert!(
        !shore_tools::wet(&s, value(&d, &s, [80, 70])),
        "the bay is outside the polygon"
    );
}

#[test]
fn water_polyline_rejects_ambiguous_closures_without_editing_the_map() {
    let (d, s) = setup();
    let before = d.snapshot().bytes().unwrap();
    let start = [60, 60];
    let east = [78, 60];
    let corner = [78, 78];
    let upper = [60, 78];
    for (path, message) in [
        (vec![start, east], "至少三个"),
        // Drawn edges do not cross. The closing edge crosses x = 66.
        (
            vec![
                start,
                east,
                corner,
                [66, 78],
                [66, 66],
                [72, 66],
                [72, 72],
                [69, 72],
            ],
            "自交",
        ),
        (vec![start, corner, upper, east, start], "自交"),
        (vec![start, east, [72, 60]], "重叠"),
        (vec![start, east, corner, upper, east], "自交"),
    ] {
        let error = shore_tools::polyline(&d, &s, &path).err().unwrap();
        assert!(error.to_string().contains(message), "{path:?}: {error}");
        assert_eq!(d.snapshot().bytes().unwrap(), before);
    }
}

#[test]
fn freehand_water_outlines_fit_diagonal_edges_and_small_pointer_jitter() {
    let (mut d, s) = setup();
    let path = [
        [60, 70],
        [63, 65],
        [68, 61],
        [72, 60],
        [75, 63],
        [79, 65],
        [81, 70],
        [80, 74],
        [76, 78],
        [71, 80],
        [66, 78],
        [62, 75],
    ];
    let raw = cliff_tools::enclose(&path).unwrap();
    assert!(
        shore_tools::plan(&d, &s, raw, Some(true)).is_err(),
        "fixture must reproduce the one-cell shoreline failure"
    );
    let before = d.snapshot().bytes().unwrap();
    let p = shore_tools::outline(&d, &s, &path).unwrap();
    assert_eq!(d.snapshot().bytes().unwrap(), before);
    undoable(&mut d, &p);
    complete(&d, &s, &p);
}

#[test]
fn freehand_water_is_bounded_reversible_and_preserves_valid_contours() {
    let (mut d, s) = setup();
    for path in [
        vec![[60, 70], [70, 60], [80, 70], [70, 80]],
        vec![[60, 60], [78, 60], [78, 66], [69, 66], [69, 78], [60, 78]],
        vec![
            [60, 60],
            [67, 60],
            [68, 59],
            [69, 60],
            [78, 60],
            [78, 68],
            [77, 69],
            [78, 70],
            [78, 78],
            [60, 78],
        ],
    ] {
        for shift in [[0, 0], [1, 0], [0, 1], [1, 1]] {
            let mut path: Vec<_> = path
                .iter()
                .map(|p| [p[0] + shift[0], p[1] + shift[1]])
                .collect();
            let raw = cliff_tools::enclose(&path).unwrap();
            let p = shore_tools::outline(&d, &s, &path).unwrap();
            assert!(raw.is_subset(&p.interior), "removed enclosed water");
            assert!(
                p.interior
                    .iter()
                    .all(|at| (-1..=1).any(|dx| (-1..=1).any(|dy| {
                        shore_tools::offset(*at, dx, dy).is_some_and(|n| raw.contains(&n))
                    }))),
                "expanded by more than one cell"
            );
            if let Ok(exact) = shore_tools::plan(&d, &s, raw.clone(), Some(true)) {
                assert_eq!(p.edits, exact.edits, "changed a valid contour");
            }
            path.reverse();
            assert_eq!(p.edits, shore_tools::outline(&d, &s, &path).unwrap().edits);
            undoable(&mut d, &p);
            complete(&d, &s, &p);
            assert!(
                raw.iter()
                    .all(|&at| shore_tools::wet(&s, value(&d, &s, at)))
            );
            assert!(
                shore_tools::outline(&d, &s, &path)
                    .unwrap()
                    .edits
                    .is_empty(),
                "repaint changed contour"
            );
            let repair = cliff_tools::rectangle([54, 54], [86, 86]);
            assert!(
                shore_tools::plan(&d, &s, repair, None)
                    .unwrap()
                    .edits
                    .is_empty()
            );
            d.undo();
        }
    }
}
