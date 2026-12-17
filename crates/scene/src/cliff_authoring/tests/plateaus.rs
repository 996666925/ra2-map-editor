use super::*;

#[test]
fn recover_plateau_then_expand_merge_and_cut_without_old_internal_cliffs() {
    let (mut doc, scene) = setup();
    let p = cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([40, 40], [50, 50]), 4).unwrap();
    p.apply(&mut doc).unwrap();
    doc.commit("original");
    let core = existing(&doc, &scene, &BTreeSet::from([[45, 45]]), 4, 2)
        .unwrap()
        .core;
    assert_eq!(
        core, p.interior,
        "recover logical interior from disk geometry"
    );
    let before = doc.snapshot().bytes().unwrap();
    let p = reshape(
        &doc,
        &scene,
        cliff_tools::rectangle([48, 40], [60, 50]),
        4,
        false,
    )
    .unwrap();
    p.apply(&mut doc).unwrap();
    complete(&doc, &scene, &p);
    doc.commit("expand");
    assert_eq!(value(&doc, &scene, [57, 45]).level, 8);
    assert!(cliff(&scene, value(&doc, &scene, [50, 45]), [50, 45]).is_none());
    let p = reshape(
        &doc,
        &scene,
        cliff_tools::rectangle([55, 37], [64, 54]),
        4,
        true,
    )
    .unwrap();
    p.apply(&mut doc).unwrap();
    complete(&doc, &scene, &p);
    doc.commit("cut");
    assert_eq!(value(&doc, &scene, [58, 45]).level, 4);
    doc.undo();
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn merge_two_plateaus_then_remove_everything_and_recover_after_reload() {
    let (mut doc, scene) = setup();
    for (a, b) in [([35, 40], [44, 52]), ([54, 40], [65, 52])] {
        cliff_tools::plan(&doc, &scene, cliff_tools::rectangle(a, b), 4)
            .unwrap()
            .apply(&mut doc)
            .unwrap();
        doc.commit("bank");
    }
    let p = reshape(
        &doc,
        &scene,
        cliff_tools::rectangle([42, 40], [57, 52]),
        4,
        false,
    )
    .unwrap();
    p.apply(&mut doc).unwrap();
    doc.commit("merge");
    for x in 36..64 {
        assert_eq!(value(&doc, &scene, [x, 45]).level, 8);
    }
    let bytes = doc.snapshot().bytes().unwrap();
    let (source, _) =
        ra2_map_document::source::SourceMap::parse("saved.map".into(), "test".into(), bytes)
            .unwrap();
    let mut reopened = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
    let p = reshape(
        &reopened,
        &scene,
        cliff_tools::rectangle([30, 35], [70, 57]),
        4,
        true,
    )
    .unwrap();
    assert!(p.cliffs.is_empty());
    p.apply(&mut reopened).unwrap();
    for x in 34..67 {
        for y in 39..54 {
            assert_eq!(value(&reopened, &scene, [x, y]).level, 4);
        }
    }
}

#[test]
fn stacking_plateaus_can_cross_the_previous_fourteen_level_limit() {
    let (mut doc, scene) = setup();
    for (base, low, high) in [(4, 35, 65), (8, 39, 61), (12, 43, 57), (16, 47, 53)] {
        let p = reshape(
            &doc,
            &scene,
            cliff_tools::rectangle([low, low], [high, high]),
            base,
            false,
        )
        .unwrap();
        p.apply(&mut doc).unwrap();
        complete(&doc, &scene, &p);
        doc.commit("stacked cliff");
        assert_eq!(value(&doc, &scene, [50, 50]).level, base + 4);
    }
    assert_eq!(infer_base(&doc, &scene, [50, 50]), 16);
}

#[test]
fn expanding_a_plateau_beside_a_ramp_preserves_the_complete_entrance() {
    let (mut doc, scene) = setup();
    cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([40, 40], [58, 58]), 4)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");

    let entrance = ramp(&doc, &scene, [49, 58], [53, 58], 4).unwrap();
    entrance.apply(&mut doc).unwrap();
    doc.commit("ramp");

    let ids = scene.palette.tile_ids.unwrap();
    let slopes: BTreeSet<_> = entrance
        .edits
        .keys()
        .filter_map(|&at| {
            let id = scene.palette.raw_ids[&value(&doc, &scene, at).tile];
            (ids.ramp_base..ids.ramp_base + 8)
                .contains(&i32::from(id))
                .then_some(at)
        })
        .collect();
    assert!(!slopes.is_empty(), "the entrance has ramp-slope templates");
    let slope = *slopes.first().unwrap();
    assert_eq!(
        super::super::ramp_join::slope_cells(&doc, &scene, entrance.edits.keys().copied(), 4)
            .unwrap(),
        slopes,
        "recover the complete slope run from its saved terrain templates"
    );
    let before = doc.snapshot().bytes().unwrap();
    let error = reshape(&doc, &scene, cliff_tools::rectangle(slope, slope), 4, false)
        .err()
        .expect("plateau selection must not overwrite an entrance slope");

    assert!(error.to_string().contains("已有坡道"), "{error:#}");
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    for (&at, &terrain) in &entrance.edits {
        assert_eq!(value(&doc, &scene, at), terrain, "ramp changed at {at:?}");
    }

    let redraw = reshape(
        &doc,
        &scene,
        cliff_tools::rectangle([44, 54], [44, 54]),
        4,
        false,
    )
    .unwrap();
    assert!(redraw.edits.is_empty(), "the existing plateau is unchanged");

    let expansion = reshape(
        &doc,
        &scene,
        cliff_tools::rectangle([59, 58], [59, 58]),
        4,
        false,
    )
    .unwrap();
    assert!(
        !expansion.edits.is_empty(),
        "the plateau expansion is applied"
    );
    expansion.apply(&mut doc).unwrap();
    assert_eq!(value(&doc, &scene, [59, 58]).level, 8);
    for (&at, &terrain) in &entrance.edits {
        assert_eq!(value(&doc, &scene, at), terrain, "ramp changed at {at:?}");
    }
}

#[test]
fn selected_ramp_toe_is_protected_and_ordinary_slopes_remain_editable() {
    let (mut doc, scene) = setup();
    cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([40, 40], [58, 58]), 4)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");
    let entrance = ramp(&doc, &scene, [49, 58], [53, 58], 4).unwrap();
    entrance.apply(&mut doc).unwrap();
    doc.commit("ramp");

    let ids = scene.palette.tile_ids.unwrap();
    let toe = entrance
        .edits
        .keys()
        .copied()
        .filter(|&at| {
            let terrain = value(&doc, &scene, at);
            let id = scene.palette.raw_ids[&terrain.tile];
            (ids.ramp_base..ids.ramp_base + 8).contains(&i32::from(id)) && terrain.level == 4
        })
        .next()
        .expect("the entrance has a low ramp cell");
    let before = doc.snapshot().bytes().unwrap();
    let error = reshape(&doc, &scene, BTreeSet::from([toe]), 4, false)
        .err()
        .expect("selecting the low end must not overwrite the entrance");
    assert!(error.to_string().contains("已有坡道"), "{error:#}");
    assert_eq!(doc.snapshot().bytes().unwrap(), before);

    let ordinary_slope = scene
        .cells
        .iter()
        .map(|cell| [cell.rx, cell.ry])
        .find(|&at| {
            doc.check_cell(at).is_ok()
                && value(&doc, &scene, at).level == 4
                && !entrance.edits.contains_key(&at)
        })
        .expect("fixture has ordinary low ground outside the entrance");
    let raw = scene.catalog.raw_tiles[&(ids.ramp_base as u16)];
    let old = value(&doc, &scene, ordinary_slope);
    doc.set(
        Target::Terrain(ordinary_slope),
        Some(Value::Terrain(TerrainValue {
            tile: raw,
            sub: 0,
            level: 4,
            ..old
        })),
    )
    .unwrap();
    assert!(
        super::super::ramp_join::slope_cells(&doc, &scene, [ordinary_slope], 4)
            .unwrap()
            .is_empty()
    );
    super::super::reject_selected_ramp_slopes(&doc, &scene, &BTreeSet::from([ordinary_slope]), 4)
        .expect("a standalone terrain slope is not a cliff entrance");
}

#[test]
fn expanding_beside_a_ramp_without_existing_core_keeps_the_entrance_intact() {
    let (mut doc, scene) = setup();
    cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([40, 40], [58, 58]), 4)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");
    let entrance = ramp(&doc, &scene, [49, 58], [53, 58], 4).unwrap();
    entrance.apply(&mut doc).unwrap();
    doc.commit("ramp");

    let entrance_cells: BTreeSet<_> = entrance.edits.keys().copied().collect();
    let slope_cells: Vec<_> = entrance
        .edits
        .keys()
        .copied()
        .filter(|&at| {
            let terrain = value(&doc, &scene, at);
            let id = scene.palette.raw_ids[&terrain.tile];
            (scene.palette.tile_ids.unwrap().ramp_base
                ..scene.palette.tile_ids.unwrap().ramp_base + 8)
                .contains(&i32::from(id))
        })
        .collect();
    let selection = slope_cells
        .iter()
        .flat_map(|&at| {
            (-2..=1).flat_map(move |dx| {
                (-2..=1).filter_map(move |dy| {
                    let x = i32::from(at[0]) + dx;
                    let y = i32::from(at[1]) + dy;
                    (x >= 0 && y >= 0).then_some([x as u16, y as u16])
                })
            })
        })
        .map(|at| cliff_tools::rectangle(at, [at[0] + 1, at[1] + 1]))
        .find(|selection| {
            selection.is_disjoint(&entrance_cells)
                && slope_cells.iter().any(|&slope| {
                    selection
                        .iter()
                        .any(|&at| at[0].abs_diff(slope[0]) <= 1 && at[1].abs_diff(slope[1]) <= 1)
                })
                && selection
                    .iter()
                    .all(|&at| doc.contains_cell(at) && value(&doc, &scene, at).level == 4)
                && existing(&doc, &scene, selection, 4, 2)
                    .is_ok_and(|topology| topology.core.is_empty())
        })
        .expect("fixture has a flat 2x2 expansion beside the ramp toe");
    assert!(
        existing(&doc, &scene, &selection, 4, 2)
            .unwrap()
            .core
            .is_empty()
    );

    let expansion = reshape(&doc, &scene, selection, 4, false).unwrap();
    assert!(!expansion.edits.is_empty());
    expansion.apply(&mut doc).unwrap();
    complete(&doc, &scene, &expansion);
    for (&at, &terrain) in &entrance.edits {
        assert_eq!(value(&doc, &scene, at), terrain, "ramp changed at {at:?}");
    }
}

#[test]
fn recoverable_ramp_slopes_are_found_for_all_edges_and_corners() {
    let (mut doc, scene) = setup();
    cliff_tools::plan(&doc, &scene, cliff_tools::rectangle([40, 40], [58, 58]), 4)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");

    for (start, end) in [
        ([49, 58], [53, 58]),
        ([58, 49], [58, 53]),
        ([49, 40], [53, 40]),
        ([40, 49], [40, 53]),
        ([40, 40], [40, 40]),
        ([58, 40], [58, 40]),
        ([40, 58], [40, 58]),
        ([58, 58], [58, 58]),
    ] {
        let entrance = ramp(&doc, &scene, start, end, 4)
            .unwrap_or_else(|e| panic!("recover entrance at {start:?} to {end:?}: {e:#}"));
        entrance.apply(&mut doc).unwrap();
        let expected: BTreeSet<_> = entrance
            .edits
            .keys()
            .copied()
            .filter(|&at| {
                let terrain = value(&doc, &scene, at);
                let id = scene.palette.raw_ids[&terrain.tile];
                (scene.palette.tile_ids.unwrap().ramp_base
                    ..scene.palette.tile_ids.unwrap().ramp_base + 8)
                    .contains(&i32::from(id))
            })
            .collect();
        assert_eq!(
            super::super::ramp_join::slope_cells(&doc, &scene, entrance.edits.keys().copied(), 4)
                .unwrap(),
            expected,
            "recover entrance slopes from {start:?} to {end:?}"
        );
        doc.commit("entrance");
        doc.undo();
    }
}

#[test]
fn cutting_lower_nested_tiers_keeps_the_higher_cliff_templates_intact() {
    let (mut doc, scene) = setup_size_at(100, 0);
    for (bounds, base) in [
        (([40, 40], [120, 120]), 0),
        (([52, 52], [108, 108]), 4),
        (([64, 64], [96, 96]), 8),
    ] {
        reshape(
            &doc,
            &scene,
            cliff_tools::rectangle(bounds.0, bounds.1),
            base,
            false,
        )
        .unwrap()
        .apply(&mut doc)
        .unwrap();
        doc.commit("nested tier");
    }
    assert_eq!(value(&doc, &scene, [45, 80]).level, 4);
    assert_eq!(value(&doc, &scene, [55, 80]).level, 8);
    assert_eq!(value(&doc, &scene, [80, 80]).level, 12);
    assert_eq!(infer_base(&doc, &scene, [50, 80]), 0);
    assert_eq!(infer_base(&doc, &scene, [62, 80]), 4);

    for (selection, base, sample, expected) in [
        (cliff_tools::rectangle([44, 75], [47, 85]), 0, [45, 80], 0),
        (cliff_tools::rectangle([55, 75], [58, 85]), 4, [56, 80], 4),
    ] {
        let protected: BTreeMap<_, _> = scene
            .cells
            .iter()
            .filter_map(|cell| {
                let at = [cell.rx, cell.ry];
                let terrain = value(&doc, &scene, at);
                cliff(&scene, terrain, at)
                    .filter(|(_, _, cliff_base)| *cliff_base != base)
                    .map(|_| (at, terrain))
            })
            .collect();
        let before = doc.snapshot().bytes().unwrap();
        let plan = reshape(&doc, &scene, selection, base, true).unwrap();
        assert!(
            plan.edits
                .iter()
                .any(|(&at, v)| at == sample && v.level == expected)
        );
        plan.apply(&mut doc).unwrap();
        doc.commit("cut nested tier");
        assert_eq!(value(&doc, &scene, sample).level, expected);
        assert_eq!(value(&doc, &scene, [80, 80]).level, 12);
        assert_eq!(infer_base(&doc, &scene, [50, 80]), 0);
        assert_eq!(infer_base(&doc, &scene, [62, 80]), 4);
        for (&at, &terrain) in &protected {
            assert_eq!(
                value(&doc, &scene, at),
                terrain,
                "foreign cliff changed at {at:?}"
            );
        }
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        doc.redo();
        assert_eq!(value(&doc, &scene, sample).level, expected);
    }

    let protected: BTreeMap<_, _> = scene
        .cells
        .iter()
        .filter_map(|cell| {
            let at = [cell.rx, cell.ry];
            let terrain = value(&doc, &scene, at);
            cliff(&scene, terrain, at)
                .filter(|(_, _, cliff_base)| *cliff_base > 0)
                .map(|_| (at, terrain))
        })
        .collect();
    let before_expand = doc.snapshot().bytes().unwrap();
    let expand = reshape(
        &doc,
        &scene,
        cliff_tools::rectangle([44, 75], [47, 85]),
        0,
        false,
    )
    .unwrap();
    expand.apply(&mut doc).unwrap();
    doc.commit("expand lower tier");
    assert_eq!(value(&doc, &scene, [45, 80]).level, 4);
    assert_eq!(value(&doc, &scene, [80, 80]).level, 12);
    assert_eq!(infer_base(&doc, &scene, [50, 80]), 0);
    assert_eq!(infer_base(&doc, &scene, [62, 80]), 4);
    for (&at, &terrain) in &protected {
        assert_eq!(
            value(&doc, &scene, at),
            terrain,
            "expansion changed a higher cliff at {at:?}"
        );
    }
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), before_expand);
    doc.redo();
    assert_eq!(value(&doc, &scene, [45, 80]).level, 4);

    let bytes = doc.snapshot().bytes().unwrap();
    let (source, _) =
        ra2_map_document::source::SourceMap::parse("nested.map".into(), "test".into(), bytes)
            .unwrap();
    let reopened = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
    assert_eq!(value(&reopened, &scene, [45, 80]).level, 4);
    assert_eq!(value(&reopened, &scene, [56, 80]).level, 4);
    assert_eq!(value(&reopened, &scene, [80, 80]).level, 12);
}

#[test]
fn rectangle_cut_rejects_selections_that_overlap_upper_tiers() {
    let (mut doc, scene) = setup_size_at(100, 0);
    for (lo, hi, base) in [(40, 120, 0), (52, 108, 4), (64, 96, 8)] {
        reshape(
            &doc,
            &scene,
            cliff_tools::rectangle([lo; 2], [hi; 2]),
            base,
            false,
        )
        .unwrap()
        .apply(&mut doc)
        .unwrap();
        doc.commit("nested tier");
    }
    let before = doc.snapshot().bytes().unwrap();
    let upper_wall = scene
        .cells
        .iter()
        .find_map(|cell| {
            let at = [cell.rx, cell.ry];
            cliff(&scene, value(&doc, &scene, at), at)
                .filter(|(_, _, cliff_base)| *cliff_base > 0)
                .map(|_| at)
        })
        .expect("fixture must contain an upper-tier cliff cell");
    let error = reshape(&doc, &scene, BTreeSet::from([upper_wall]), 0, true)
        .err()
        .expect("selecting only an upper cliff subtile must be rejected");
    assert!(error.to_string().contains("一次只能切除一层"), "{error:#}");
    assert_eq!(doc.snapshot().bytes().unwrap(), before);

    for (start, end) in [
        ([45, 80], [125, 125]),
        ([115, 80], [35, 35]),
        ([80, 45], [125, 125]),
        ([80, 115], [35, 35]),
        ([35, 35], [125, 125]),
    ] {
        let error = reshape(&doc, &scene, cliff_tools::rectangle(start, end), 0, true)
            .err()
            .expect("a rectangle crossing an upper terrace must be rejected");
        assert!(error.to_string().contains("一次只能切除一层"), "{error:#}");
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }

    let error = rectangle_cut(
        &doc,
        &scene,
        [45, 80],
        cliff_tools::rectangle([45, 80], [125, 125]),
        None,
    )
    .err()
    .expect("the editor entry point must reject the same invalid cut");
    assert!(error.to_string().contains("上层悬崖或高台"), "{error:#}");
    assert_eq!(doc.snapshot().bytes().unwrap(), before);

    doc.set(Target::Overlay([45, 80]), Some(Value::Overlay(0, 0)))
        .unwrap();
    doc.commit("single-tier cut obstruction");
    let obstructed = doc.snapshot().bytes().unwrap();
    let error = rectangle_cut(
        &doc,
        &scene,
        [44, 75],
        cliff_tools::rectangle([44, 75], [47, 85]),
        None,
    )
    .err()
    .expect("a valid single-tier cut must still reject occupied cells");
    assert!(error.to_string().contains("覆盖物"), "{error:#}");
    assert_eq!(doc.snapshot().bytes().unwrap(), obstructed);
}

#[test]
fn rectangle_cut_never_leaves_an_unstamped_height_seam_on_nested_rims() {
    let (mut doc, scene) = setup_size_at(100, 0);
    for (lo, hi, base) in [(40, 120, 0), (52, 108, 4), (64, 96, 8)] {
        reshape(
            &doc,
            &scene,
            cliff_tools::rectangle([lo; 2], [hi; 2]),
            base,
            false,
        )
        .unwrap()
        .apply(&mut doc)
        .unwrap();
        doc.commit("nested tier");
    }

    let multi_tier = rectangle_cut(
        &doc,
        &scene,
        [44, 75],
        cliff_tools::rectangle([44, 75], [70, 95]),
        None,
    );
    assert!(multi_tier.is_err());

    let start = [117, 75];
    let end = [111, 95];
    let plan = rectangle_cut(
        &doc,
        &scene,
        start,
        cliff_tools::rectangle(start, end),
        None,
    )
    .unwrap_or_else(|e| panic!("{start:?} -> {end:?}: {e:#}"));
    let mut result = doc.fork();
    plan.apply(&mut result).unwrap();
    for &at in plan.edits.keys() {
        let a = value(&result, &scene, at);
        for next in crate::terrain_tools::neighbors(at).filter(|&p| result.contains_cell(p)) {
            let b = value(&result, &scene, next);
            if a.level == b.level {
                continue;
            }
            assert!(
                a.level.abs_diff(b.level) <= 4,
                "unsupported height gap {at:?} ({}) -> {next:?} ({})",
                a.level,
                b.level
            );
            if cliff(&scene, a, at).is_some() || cliff(&scene, b, next).is_some() {
                continue;
            }
            let slope = |v: TerrainValue| {
                scene
                    .palette
                    .raw_ids
                    .get(&v.tile)
                    .and_then(|id| scene.palette.templates.get(&(*id, 0)))
                    .and_then(|t| t.cells.get(usize::from(v.sub)))
                    .and_then(|s| *s)
                    .is_some_and(|s| s.slope != 0)
            };
            assert!(
                slope(a) || slope(b),
                "unstamped seam {at:?} ({}) -> {next:?} ({}) for {start:?}->{end:?}",
                a.level,
                b.level
            );
        }
    }
}

#[test]
fn rectangle_cut_covers_each_nested_tier_and_side_up_to_the_height_limit() {
    for ground in [0, cliff_tools::MAX_CLIFF_BASE - 8] {
        let (mut doc, scene) = setup_size_at(100, ground);
        for (lo, hi, base) in [
            (40, 120, ground),
            (52, 108, ground + 4),
            (64, 96, ground + 8),
        ] {
            reshape(
                &doc,
                &scene,
                cliff_tools::rectangle([lo; 2], [hi; 2]),
                base,
                false,
            )
            .unwrap()
            .apply(&mut doc)
            .unwrap();
            doc.commit("nested tier");
        }
        let before = doc.snapshot().bytes().unwrap();
        let original_cliffs: BTreeMap<_, _> = scene
            .cells
            .iter()
            .filter_map(|cell| {
                let at = [cell.rx, cell.ry];
                let terrain = value(&doc, &scene, at);
                cliff(&scene, terrain, at).map(|(_, _, base)| (at, (base, terrain)))
            })
            .collect();
        // Every subtile of each upper wall must block a lower-tier cut,
        // including low faces whose saved height equals the lower plateau top.
        for (&at, &(base, _)) in &original_cliffs {
            if base > ground {
                let error = rectangle_cut(&doc, &scene, at, BTreeSet::from([at]), Some(ground))
                    .err()
                    .expect("an upper cliff subtile must block the cut");
                assert!(
                    error.to_string().contains("一次只能切除一层"),
                    "{at:?}: {error:#}"
                );
            }
        }
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        for tier in 0..3 {
            let base = ground + tier * 4;
            let lo = 45 + u16::from(tier) * 12;
            let hi = 117 - u16::from(tier) * 12;
            for (start, end, sample) in [
                ([lo, 80], [lo + 2, 85], [lo + 1, 82]),
                ([hi, 85], [hi - 2, 80], [hi - 1, 82]),
                ([85, lo + 2], [80, lo], [82, lo + 1]),
                ([80, hi - 2], [85, hi], [82, hi - 1]),
            ] {
                for explicit in [None, Some(base)] {
                    let plan = rectangle_cut(&doc, &scene, start, cliff_tools::rectangle(start, end), explicit)
                        .unwrap_or_else(|e| panic!("ground={ground}, base={base}, {start:?}->{end:?}, explicit={explicit:?}: {e:#}"));
                    assert_eq!(plan.base, base);
                    assert!(!plan.edits.is_empty());
                    assert_eq!(doc.snapshot().bytes().unwrap(), before);
                    plan.apply(&mut doc).unwrap();
                    complete(&doc, &scene, &plan);
                    assert_eq!(value(&doc, &scene, sample).level, base, "{sample:?}");
                    for (&at, &(old_base, terrain)) in &original_cliffs {
                        if old_base != base {
                            assert_eq!(value(&doc, &scene, at), terrain, "foreign tier at {at:?}");
                        }
                    }
                    doc.commit("single tier cut");
                    doc.undo();
                    assert_eq!(doc.snapshot().bytes().unwrap(), before);
                }
            }
        }
    }
}

#[test]
fn rectangle_cut_from_low_ground_uses_the_only_wall_tier_in_the_selection() {
    let (mut doc, scene) = setup_size_at(100, 0);
    for (lo, hi, base) in [(40, 120, 0), (52, 108, 4), (64, 96, 8)] {
        reshape(
            &doc,
            &scene,
            cliff_tools::rectangle([lo; 2], [hi; 2]),
            base,
            false,
        )
        .unwrap()
        .apply(&mut doc)
        .unwrap();
        doc.commit("nested tier");
    }
    let selection = cliff_tools::rectangle([56, 80], [72, 90]);
    let walls: BTreeSet<_> = selection
        .iter()
        .filter_map(|&at| cliff(&scene, value(&doc, &scene, at), at).map(|(_, _, base)| base))
        .collect();
    assert_eq!(walls, BTreeSet::from([8]));
    assert_eq!(value(&doc, &scene, [56, 80]).level, 8);
    assert_eq!(value(&doc, &scene, [72, 90]).level, 12);
    for start in [[56, 80], [72, 90], [56, 90], [72, 80]] {
        let plan = rectangle_cut(&doc, &scene, start, selection.clone(), None)
            .unwrap_or_else(|e| panic!("start={start:?}: {e:#}"));
        assert_eq!(plan.base, 8);
        assert_eq!(plan.edits[&[69, 85]].level, 8);
    }
    // Selecting both middle and upper walls is ambiguous in either direction
    // and must still fail the single-tier guard without modifying the map.
    let before = doc.snapshot().bytes().unwrap();
    for start in [[45, 80], [72, 90]] {
        let error = rectangle_cut(
            &doc,
            &scene,
            start,
            cliff_tools::rectangle([45, 80], [72, 90]),
            None,
        )
        .err()
        .unwrap();
        assert!(error.to_string().contains("一次只能切除一层"), "{error:#}");
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
}

#[test]
#[ignore = "requires retail assets in RA2_DIR and test3.yrm in RA2_CLIFF_MAP"]
fn retail_rectangle_cut_from_low_ground_on_test3() {
    let game = std::env::var_os("RA2_DIR").expect("RA2_DIR");
    let map = std::env::var("RA2_CLIFF_MAP").expect("RA2_CLIFF_MAP");
    let mut install = ra2_map_assets::assets::Install::open(std::path::Path::new(&game)).unwrap();
    let scene = crate::map::load_scene(&mut install, &map).unwrap();
    let doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    let source_bytes = std::fs::read(&map).unwrap();
    let before = doc.snapshot().bytes().unwrap();
    let selection = cliff_tools::rectangle([47, 84], [65, 99]);
    let walls: BTreeSet<_> = selection
        .iter()
        .filter_map(|&at| cliff(&scene, value(&doc, &scene, at), at).map(|(_, _, base)| base))
        .collect();
    assert_eq!(walls, BTreeSet::from([8]));
    assert_eq!(value(&doc, &scene, [47, 84]).level, 12);
    assert_eq!(value(&doc, &scene, [65, 99]).level, 8);
    let foreign: BTreeMap<_, _> = scene
        .cells
        .iter()
        .filter_map(|cell| {
            let at = [cell.rx, cell.ry];
            let terrain = value(&doc, &scene, at);
            cliff(&scene, terrain, at)
                .filter(|(_, _, base)| *base != 8)
                .map(|_| (at, terrain))
        })
        .collect();
    let mut expected = None;
    for start in [[65, 99], [47, 84], [65, 84], [47, 99]] {
        let plan = rectangle_cut(&doc, &scene, start, selection.clone(), None)
            .unwrap_or_else(|e| panic!("start={start:?}: {e:#}"));
        assert_eq!(plan.base, 8);
        let explicit = rectangle_cut(&doc, &scene, start, selection.clone(), Some(8)).unwrap();
        assert_eq!(plan.edits, explicit.edits);
        if let Some(expected) = &expected {
            assert_eq!(
                &plan.edits, expected,
                "drag direction must not change the result"
            );
        } else {
            expected = Some(plan.edits.clone());
        }
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        let mut result = doc.fork();
        plan.apply(&mut result).unwrap();
        complete(&result, &scene, &plan);
        for (at, level) in [([50, 90], 8), ([45, 90], 12), ([61, 96], 8)] {
            assert_eq!(value(&result, &scene, at).level, level, "{at:?}");
        }
        for (&at, &terrain) in &foreign {
            assert_eq!(value(&result, &scene, at), terrain, "foreign wall {at:?}");
        }
        if start == [65, 99] {
            let rebuilt = crate::map::load_scene_bytes(
                &mut install,
                "test3-cut.yrm",
                "retail cut regression".into(),
                result.snapshot().bytes().unwrap(),
                std::time::Instant::now(),
            )
            .unwrap();
            let reopened = MapDocument::new(rebuilt.source.edit_base.as_ref().unwrap().clone());
            complete(&reopened, &rebuilt, &plan);
            for (&at, &terrain) in &plan.edits {
                assert_eq!(value(&reopened, &rebuilt, at), terrain);
            }
            if let Some(output) = std::env::var_os("RA2_CLIFF_OUTPUT") {
                let output = std::path::PathBuf::from(output);
                std::fs::create_dir_all(&output).unwrap();
                std::fs::write(
                    output.join("test3-cut.yrm"),
                    result.snapshot().bytes().unwrap(),
                )
                .unwrap();
                let mut bounds = egui::Rect::NOTHING;
                for c in &scene.cells {
                    if (39..=74).contains(&c.rx)
                        && (74..=108).contains(&c.ry)
                        && let Some(rect) = scene.cell_rect(c)
                    {
                        bounds = bounds.union(rect);
                    }
                }
                let bounds = bounds.expand(45.);
                let scale = (1400. / bounds.width().max(bounds.height())).min(1.);
                let size = [
                    (bounds.width() * scale).ceil() as u32,
                    (bounds.height() * scale).ceil() as u32,
                ];
                for (name, render_scene) in [("before", &scene), ("after", &rebuilt)] {
                    let rgba = render_scene
                        .visual
                        .raster(
                            bounds,
                            size,
                            crate::visual::ViewOptions {
                                lighting: false,
                                ..Default::default()
                            },
                        )
                        .unwrap();
                    image::save_buffer(
                        output.join(format!("{name}.png")),
                        &rgba,
                        size[0],
                        size[1],
                        image::ColorType::Rgba8,
                    )
                    .unwrap();
                }
            }
        }
        let error = rectangle_cut(&doc, &scene, start, selection.clone(), Some(4))
            .err()
            .unwrap();
        assert!(error.to_string().contains("一次只能切除一层"));
    }
    let error = rectangle_cut(
        &doc,
        &scene,
        [65, 99],
        cliff_tools::rectangle([35, 84], [65, 99]),
        None,
    )
    .err()
    .unwrap();
    assert!(error.to_string().contains("一次只能切除一层"));
    assert_eq!(std::fs::read(&map).unwrap(), source_bytes);
}
