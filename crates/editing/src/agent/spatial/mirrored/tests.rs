use super::*;
use crate::agent::Agent;
use ra2_map_mcp::Call;
use ra2_map_scene::terrain_tools::TerrainMode;
use std::time::Instant;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

fn setup() -> (
    ra2_map_assets::test_support::Fixture,
    MapScene,
    Editor,
    std::path::PathBuf,
) {
    let fixture = ra2_map_assets::test_support::Fixture::with_joining();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "explicit-symmetry.map",
        "test".into(),
        ra2_map_document::new_map::NewMapOptions {
            width: 80,
            height: 80,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    (fixture, scene, editor, root)
}

fn configuration() -> SymmetryConfiguration {
    SymmetryConfiguration {
        mode: ContractMode::Vertical,
        horizontal_offset: 0,
        vertical_offset: 0,
    }
}

fn operation(mut input: Json) -> TerrainOperation {
    input["symmetry"] = json!(configuration());
    serde_json::from_value(input).unwrap()
}

fn apply_terrain(
    doc: &mut MapDocument,
    scene: &MapScene,
    op: &TerrainOperation,
    cells: &BTreeSet<Cell>,
) -> Result<()> {
    terrain_with_path(
        doc,
        scene,
        std::slice::from_ref(op),
        cells,
        ProtectionPolicy::PreserveMission,
        None,
    )?;
    Ok(())
}

fn invoke(
    agent: &mut Agent,
    editor: &mut Editor,
    scene: &MapScene,
    tool: &str,
    arguments: Json,
) -> Json {
    agent.handle(
        &Call {
            client: "explicit-symmetry-test".into(),
            tool: tool.into(),
            arguments,
        },
        editor,
        scene,
    )
}

fn publish_once(
    editor: &mut Editor,
    scene: &MapScene,
    operation: TerrainOperation,
    expected: &MapDocument,
) {
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    let after = expected.snapshot().bytes().unwrap();
    assert_ne!(before, after);
    // The GUI may change to an unrelated axis before publication.
    editor.symmetry = SymmetryMode::Horizontal;
    editor.set_symmetry_offset(scene, 7);
    let mut agent = Agent::default();
    let scope: BTreeSet<_> = expected
        .pending_targets()
        .filter_map(|target| match target {
            Target::Terrain(at) | Target::Overlay(at) => Some(*at),
            _ => None,
        })
        .collect();
    let context = invoke(
        &mut agent,
        editor,
        scene,
        "editor_get_context",
        json!({"scope":{"cells":scope}}),
    );
    assert!(context.get("error").is_none(), "{context}");
    let prepared = invoke(
        &mut agent,
        editor,
        scene,
        "terrain_edit",
        json!({"context_id":context["context_ref"],"request_id":"joint-preview","mode":"preview","operations":[operation]}),
    );
    assert!(prepared.get("error").is_none(), "{prepared}");
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    let applied = invoke(
        &mut agent,
        editor,
        scene,
        "edit_apply",
        json!({"plan_id":prepared["plan_id"],"generation":1,"request_id":"joint-apply"}),
    );
    assert!(applied.get("error").is_none(), "{applied}");
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        after
    );
    editor.history(false, scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
}

#[test]
fn explicit_symmetry_and_legacy_requests_share_the_same_bounded_contract() {
    for input in [
        json!({"op":"ground","material":1}),
        json!({"op":"ground_fill","seed":[30,30],"material":1}),
        json!({"op":"stamp","tile_id":1,"cell":[30,30]}),
        json!({"op":"height","mode":"raise","change":{"op":"step","steps":1}}),
        json!({"op":"height_fill","seed":[30,30],"level":4}),
        json!({"op":"cliff_height_repair","base":4}),
        json!({"op":"overlay","type_id":"ROAD","frame":0}),
        json!({"op":"remove_overlays"}),
        json!({"op":"erase","layers":{"terrain":true}}),
        json!({"op":"bridge","start":[30,30],"end":[42,30],"kind":"low_wood"}),
        json!({"op":"plateau","base":4}),
        json!({"op":"cliff_polyline","path":[[30,30],[42,30]],"base":4,"high_left":true}),
        json!({"op":"water"}),
        json!({"op":"shore_repair"}),
        json!({"op":"water_polyline","path":[[30,30],[42,30],[42,42]]}),
        json!({"op":"water_outline","path":[[30,30],[42,30],[42,42]]}),
        json!({"op":"ramp","start":[30,30],"end":[42,30],"base":4}),
        json!({"op":"graded_ramp","start":[30,30],"end":[42,30],"width":3,"end_level":8}),
        json!({"op":"ice","mark_growth":true,"soften_shore":true}),
        json!({"op":"ice_growth","enabled":true}),
        json!({"op":"road","path":[[30,30],[42,30]],"style":"paved"}),
        json!({"op":"road_segment","start":[30,30],"end":[42,30],"style":"paved"}),
    ] {
        for input in [input.clone(), json!(operation(input))] {
            let request = json!({"context_id":"context","request_id":"request","mode":"preview","operations":[input]});
            ra2_map_mcp::tools::validate("terrain_edit", &request).unwrap();
        }
    }
}

#[test]
fn height_fill_requires_a_source_seed_in_scope_even_when_expansion_is_allowed() {
    let (_fixture, scene, mut editor, root) = setup();
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let context = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[60,40]]}}),
    );
    // The seed is on the reflected side. Even a no-op fill must reject it
    // before the preceding ice edit can be published.
    for mode in [None, Some("off"), Some("vertical"), Some("horizontal")] {
        let mut fill = json!({"op":"height_fill","seed":[40,60],"level":4});
        if let Some(mode) = mode {
            fill["symmetry"] = json!({"mode":mode,"horizontal_offset":0,"vertical_offset":0});
        }
        let result = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "terrain_edit",
            json!({
                "context_id":context["context_ref"],
                "request_id":mode.unwrap_or("omitted"),
                "mode":"apply",
                "scope_policy":"expand",
                "operations":[{"op":"ice_growth","enabled":true},fill]
            }),
        );
        let error = &result["error"];
        assert_eq!(error["operation_index"], 1, "{result}");
        assert_eq!(error["op"], "height_fill");
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains("Height fill seed must be inside the frozen scope"),
            "{result}"
        );
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        assert!(agent.plans.is_empty());
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn height_fill_follows_source_connectivity_and_only_reflects_the_resolved_cells() {
    let (_fixture, scene, editor, root) = setup();
    let mut baseline = editor.document().unwrap().fork();
    let seed = [60, 40];
    let neighbor = [61, 40];
    for at in [seed, neighbor] {
        let mut value = baseline.terrain(at).unwrap();
        value.level = 2;
        baseline
            .set(Target::Terrain(at), Some(Value::Terrain(value)))
            .unwrap();
    }
    let cells = BTreeSet::from([seed]);
    let input = json!({"op":"height_fill","seed":seed,"level":6});
    let mut expected = baseline.fork();
    ra2_map_scene::height_tools::fill(&baseline, &scene, seed, 6)
        .unwrap()
        .apply(&mut expected)
        .unwrap();
    assert_eq!(expected.terrain(neighbor).unwrap().level, 6);
    let mut off = input.clone();
    off["symmetry"] = json!({"mode":"off","horizontal_offset":3,"vertical_offset":5});
    for plain in [input.clone(), off] {
        let mut doc = baseline.fork();
        let op = serde_json::from_value(plain).unwrap();
        apply_terrain(&mut doc, &scene, &op, &cells).unwrap();
        assert_eq!(
            doc.snapshot().bytes().unwrap(),
            expected.snapshot().bytes().unwrap()
        );
    }

    // The reflected side is flat to the edge, so flooding from a second seed would fail.
    for [x, y] in [seed, neighbor] {
        let value = expected.terrain([x, y]).unwrap();
        expected
            .set(Target::Terrain([y, x]), Some(Value::Terrain(value)))
            .unwrap();
    }
    let mut actual = baseline.fork();
    apply_terrain(&mut actual, &scene, &operation(input), &cells).unwrap();
    assert_eq!(
        actual.snapshot().bytes().unwrap(),
        expected.snapshot().bytes().unwrap()
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn height_changes_apply_once_on_the_axis_and_mirror_the_source_level() {
    let (_fixture, scene, editor, root) = setup();
    let source = [60, 40];
    let reflected = [40, 60];
    let axis = [60, 60];
    let cells = BTreeSet::from([source, axis]);
    for (mode, change, expected) in [
        ("raise", json!({"op":"step","steps":1}), 5),
        ("lower", json!({"op":"step","steps":2}), 2),
        ("set", json!({"op":"to","level":7}), 7),
    ] {
        let mut doc = editor.document().unwrap().fork();
        let mut value = doc.terrain(reflected).unwrap();
        value.level = 10;
        doc.set(Target::Terrain(reflected), Some(Value::Terrain(value)))
            .unwrap();
        let op = operation(json!({"op":"height","mode":mode,"change":change,"auto_lat":false}));
        apply_terrain(&mut doc, &scene, &op, &cells).unwrap();
        for at in [source, reflected, axis] {
            assert_eq!(doc.terrain(at).unwrap().level, expected, "{mode} at {at:?}");
        }
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn no_op_height_fill_still_validates_the_whole_mirrored_scope() {
    let (_fixture, scene, editor, root) = setup();
    let mut doc = editor.document().unwrap().fork();
    let seed = [60, 40];
    let op = serde_json::from_value(json!({
        "op":"height_fill","seed":seed,"level":4,
        "symmetry":{"mode":"vertical","horizontal_offset":0,"vertical_offset":5}
    }))
    .unwrap();
    apply_terrain(&mut doc, &scene, &op, &BTreeSet::from([seed])).unwrap();
    let err = apply_terrain(&mut doc, &scene, &op, &BTreeSet::from([seed, [1, 80]])).unwrap_err();
    assert!(
        err.to_string()
            .contains("Terrain input cannot map completely"),
        "{err}"
    );
    assert!(doc.pending_targets().next().is_none());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn mirrored_stamp_includes_unchanged_source_tiles() {
    let (_fixture, scene, editor, root) = setup();
    let at = [60, 40];
    let reflected = [40, 60];
    let cells = BTreeSet::from([at]);
    for whole in [true, false] {
        let mut doc = editor.document().unwrap().fork();
        let input = json!({
            "op":"stamp","tile_id":0,"cell":at,"whole_template":whole,
            "base_level":5,"auto_lat":false
        });
        let plain = serde_json::from_value(input.clone()).unwrap();
        apply_terrain(&mut doc, &scene, &plain, &cells).unwrap();
        let stamped = doc.terrain(at).unwrap();
        assert_eq!(stamped.level, 5);
        assert_ne!(doc.terrain(reflected), Some(stamped));
        apply_terrain(&mut doc, &scene, &operation(input), &cells).unwrap();
        assert_eq!(doc.terrain(reflected), Some(stamped));
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn water_paths_fit_the_combined_logical_shape_and_publish_one_exact_candidate() {
    for (kind, path) in [
        (
            "water_polyline",
            vec![[90, 55], [108, 55], [108, 73], [90, 73]],
        ),
        (
            "water_outline",
            vec![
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
            ],
        ),
    ] {
        let (_fixture, scene, mut editor, root) = setup();
        let mut expected = editor.document().unwrap().fork();
        let selection = if kind == "water_polyline" {
            shore_tools::polyline_selection(&expected, &path).unwrap()
        } else {
            shore_tools::outline_selection(&expected, &path).unwrap()
        };
        let plan = shore_tools::fit_outline(&expected, &scene, selection, |mut selection| {
            selection.extend(selection.clone().into_iter().map(|[x, y]| [y, x]));
            Ok(selection)
        })
        .unwrap();
        plan.apply(&mut expected).unwrap();
        publish_once(
            &mut editor,
            &scene,
            operation(json!({"op":kind,"path":path})),
            &expected,
        );
        drop(editor);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn raised_closed_cliff_and_plateau_match_the_gui_joint_contour() {
    for cliff in [false, true] {
        let (_fixture, scene, mut editor, root) = setup();
        let (start, end) = ([60, 48], [74, 62]);
        let path = vec![start, [74, 48], end, [60, 62], start];
        editor.symmetry = SymmetryMode::Vertical;
        editor.template_level = Some(4);
        let mut configuration = editor.terrain_configuration();
        configuration.cliff_high_side = ra2_map_mcp::contracts::TerrainSide::Right;
        editor.publish_terrain_configuration(&configuration);
        editor.activate_terrain_mode(if cliff {
            TerrainMode::CliffPolyline
        } else {
            TerrainMode::Plateau
        });
        let op = if cliff {
            for &at in &path {
                editor.pointer(&scene, Some(at), true, true, false, None);
                editor.pointer(&scene, Some(at), false, false, true, None);
            }
            operation(json!({"op":"cliff_polyline","path":path,"base":4,"high_left":false}))
        } else {
            editor.pointer(&scene, Some(start), true, true, false, None);
            editor.pointer(&scene, Some(end), false, false, true, None);
            operation(json!({"op":"plateau","base":4}))
        };
        assert!(!editor.gesture_active(), "{}", editor.status);
        let gui = editor.document().unwrap().snapshot().bytes().unwrap();
        editor.history(false, &scene);
        let mut actual = editor.document().unwrap().fork();
        let cells = ra2_map_scene::cliff_tools::rectangle(start, end);
        apply_terrain(&mut actual, &scene, &op, &cells).unwrap();
        assert_eq!(actual.snapshot().bytes().unwrap(), gui);
        drop(editor);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn high_bridge_uses_both_directional_heads_and_rejects_a_blocked_reflected_deck() {
    let (_fixture, scene, mut editor, root) = setup();
    let mut low = editor.document().unwrap().fork();
    editor
        .edit_document(&scene, "both banks", |doc| {
            for (a, b) in [([66, 48], [80, 63]), ([94, 48], [110, 63])] {
                for (a, b) in [(a, b), ([a[1], a[0]], [b[1], b[0]])] {
                    ra2_map_scene::cliff_tools::plan(
                        doc,
                        &scene,
                        ra2_map_scene::cliff_tools::rectangle(a, b),
                        4,
                    )?
                    .apply(doc)?;
                }
            }
            Ok(())
        })
        .unwrap();
    let mut expected = editor.document().unwrap().fork();
    let plan = bridge_tools::plan_mirrored(
        &expected,
        &scene,
        [78, 55],
        [97, 55],
        bridge_tools::BridgeKind::HighConcrete,
        |[x, y]| Ok([y, x]),
    )
    .unwrap()
    .plan;
    assert!(plan.overlays.values().any(|&v| v == (24, 0)));
    assert!(plan.overlays.values().any(|&v| v == (25, 9)));
    plan.apply(&mut expected).unwrap();
    publish_once(
        &mut editor,
        &scene,
        operation(json!({"op":"bridge","start":[78,55],"end":[97,55],"kind":"concrete"})),
        &expected,
    );

    bridge_tools::plan_mirrored(
        &low,
        &scene,
        [90, 55],
        [104, 55],
        bridge_tools::BridgeKind::LowWood,
        |[x, y]| Ok([y, x]),
    )
    .unwrap();
    low.set(Target::Overlay([55, 96]), Some(Value::Overlay(1, 0)))
        .unwrap();
    low.commit("block reflected low deck");
    let before = low.snapshot().bytes().unwrap();
    let result = apply_terrain(
        &mut low,
        &scene,
        &operation(json!({"op":"bridge","start":[90,55],"end":[104,55],"kind":"low_wood"})),
        &BTreeSet::from([[90, 55]]),
    );
    assert!(result.is_err());
    assert_eq!(low.snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn explicit_axes_validate_both_offsets_and_reject_unsupported_contours_before_writes() {
    let (_fixture, scene, editor, root) = setup();
    let mut doc = editor.document().unwrap().fork();
    let before = doc.snapshot().bytes().unwrap();
    let cells = BTreeSet::from([[60, 60]]);
    for input in [
        json!({"op":"cliff_polyline","path":[[60,60],[74,60]],"base":4,"high_left":false}),
        json!({"op":"cliff_polyline","path":[[60,60],[74,60],[74,74],[60,74],[60,60]],"base":4,"high_left":true}),
        json!({"op":"plateau","base":4,"cut":true}),
    ] {
        assert!(apply_terrain(&mut doc, &scene, &operation(input), &cells).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
    let invalid: TerrainOperation = serde_json::from_value(
        json!({"op":"water","symmetry":{"mode":"off","horizontal_offset":80,"vertical_offset":0}}),
    )
    .unwrap();
    assert!(apply_terrain(&mut doc, &scene, &invalid, &cells).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn mirrored_roads_keep_parent_edits_outside_the_operation_and_reflect_resolved_route() {
    let (_fixture, scene, editor, root) = setup();
    let mut doc = editor.document().unwrap().fork();
    doc.set(Target::Overlay([110, 90]), Some(Value::Overlay(1, 0)))
        .unwrap();
    let path = vec![[90, 55], [96, 55], [100, 61]];
    let mut expected = doc.fork();
    road_tools::plan_route_with_mirror(
        &expected,
        &scene,
        &path,
        road_tools::RoadStyle::Paved,
        Some(&|[x, y]| Ok([y, x])),
    )
    .unwrap()
    .1
    .apply(&mut expected)
    .unwrap();
    apply_terrain(
        &mut doc,
        &scene,
        &operation(json!({"op":"road","path":path,"style":"paved"})),
        &BTreeSet::from([[90, 55]]),
    )
    .unwrap();
    assert_eq!(
        doc.snapshot().bytes().unwrap(),
        expected.snapshot().bytes().unwrap()
    );
    assert_eq!(doc.overlay([110, 90]), (1, 0));
    assert_eq!(doc.overlay([90, 110]), (NO_OVERLAY_ID, 0));
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn low_bridge_repair_huts_match_the_gui_joint_placement() {
    let (_fixture, scene, mut editor, root) = setup();
    let mut expected = editor.document().unwrap().fork();
    let bridge = operation(json!({
        "op":"bridge","start":[90,55],"end":[104,55],"kind":"low_wood","repair_huts":true
    }));
    apply_terrain(&mut expected, &scene, &bridge, &BTreeSet::from([[90, 55]])).unwrap();
    assert_eq!(
        expected
            .record_iter()
            .filter(|(_, record)| record.type_id() == "CABHUT")
            .count(),
        4
    );
    editor.symmetry = SymmetryMode::Vertical;
    let mut configuration = editor.terrain_configuration();
    configuration.bridge_kind = ra2_map_mcp::contracts::BridgeKind::LowWood;
    configuration.bridge_repair_huts = true;
    editor.publish_terrain_configuration(&configuration);
    editor.activate_terrain_mode(TerrainMode::Bridge);
    editor.pointer(&scene, Some([90, 55]), true, true, false, None);
    editor.pointer(&scene, Some([104, 55]), false, false, true, None);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        expected.snapshot().bytes().unwrap(),
        "{}",
        editor.status
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn shifted_water_axes_expand_inputs_before_fitting_and_reject_unmappable_cells() {
    let (_fixture, scene, editor, root) = setup();
    let mut doc = editor.document().unwrap().fork();
    let cells = ra2_map_scene::cliff_tools::rectangle([100, 60], [112, 72]);
    let mut selection = cells.clone();
    selection.extend(cells.iter().map(|[x, y]| [y + 5, x - 5]));
    let mut expected = doc.fork();
    shore_tools::plan(&expected, &scene, selection, Some(true))
        .unwrap()
        .apply(&mut expected)
        .unwrap();
    let op:TerrainOperation=serde_json::from_value(json!({"op":"water","symmetry":{"mode":"vertical","horizontal_offset":0,"vertical_offset":5}})).unwrap();
    apply_terrain(&mut doc, &scene, &op, &cells).unwrap();
    assert_eq!(
        doc.snapshot().bytes().unwrap(),
        expected.snapshot().bytes().unwrap()
    );
    let before = doc.snapshot().bytes().unwrap();
    let edge:TerrainOperation=serde_json::from_value(json!({"op":"water","symmetry":{"mode":"vertical","horizontal_offset":0,"vertical_offset":79}})).unwrap();
    assert!(apply_terrain(&mut doc, &scene, &edge, &BTreeSet::from([[1, 80]])).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ordinary_ground_mirrors_the_source_fill_result_including_height_and_prior_batch_isolation() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    std::fs::write(
        fixture.0.join("temperatmd.ini"),
        b"[General]\nClearTile=0\nSandTile=1\n[TileSet0000]\nSetName=Clear\nFileName=clear\nTilesInSet=1\n[TileSet0001]\nSetName=Sand\nFileName=sand\nTilesInSet=1\n",
    )
    .unwrap();
    std::fs::copy(fixture.0.join("clear01.tem"), fixture.0.join("sand01.tem")).unwrap();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "ordinary-ground-symmetry.map",
        "test".into(),
        ra2_map_document::new_map::NewMapOptions {
            width: 80,
            height: 80,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let material = scene
        .brushes
        .iter()
        .find(|brush| brush.key.tile_id == 1 && brush.key.sub_tile == 0)
        .unwrap()
        .raw;
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut doc = editor.document().unwrap().fork();
    let source = [60, 40];
    let reflected = [40, 60];
    let mut source_value = ra2_map_scene::terrain_tools::value(&doc, &scene, source);
    source_value.level = 2;
    doc.set(Target::Terrain(source), Some(Value::Terrain(source_value)))
        .unwrap();
    let prior = [68, 52];
    let mut prior_value = ra2_map_scene::terrain_tools::value(&doc, &scene, prior);
    prior_value.level = 1;
    doc.set(Target::Terrain(prior), Some(Value::Terrain(prior_value)))
        .unwrap();
    let before_reflected = doc.terrain(reflected).unwrap();
    let prior_reflected = [52, 68];
    let before_prior_reflected = doc.terrain(prior_reflected).unwrap();
    let cells = BTreeSet::from([source]);
    let op = operation(json!({"op":"ground","material":material,"auto_lat":false}));
    apply_terrain(&mut doc, &scene, &op, &cells).unwrap();
    assert_eq!(doc.terrain(reflected).unwrap().level, 2);
    assert_eq!(doc.terrain(prior).unwrap(), prior_value);
    assert_eq!(
        doc.terrain(prior_reflected).unwrap(),
        before_prior_reflected
    );
    assert_ne!(before_reflected, doc.terrain(reflected).unwrap());
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ordinary_ground_rejects_an_invalid_explicit_axis_without_writes() {
    let (_fixture, scene, editor, root) = setup();
    let mut doc = editor.document().unwrap().fork();
    let before = doc.snapshot().bytes().unwrap();
    let op: TerrainOperation = serde_json::from_value(json!({"op":"ground","material":1,"symmetry":{"mode":"vertical","horizontal_offset":0,"vertical_offset":80}})).unwrap();
    assert!(apply_terrain(&mut doc, &scene, &op, &BTreeSet::from([[79, 40]])).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ordinary_overlay_and_erase_apply_the_reflected_logical_selection_once() {
    let (_fixture, scene, editor, root) = setup();
    let source = [90, 50];
    let reflected = [50, 90];
    let type_id = scene.catalog.overlays.first().unwrap().clone();
    let overlay_id = scene
        .catalog
        .overlays
        .iter()
        .position(|id| id == &type_id)
        .unwrap() as u16;
    let mut doc = editor.document().unwrap().fork();
    apply_terrain(
        &mut doc,
        &scene,
        &operation(json!({"op":"overlay","type_id":type_id,"frame":3,"auto_walls":false})),
        &BTreeSet::from([source]),
    )
    .unwrap();
    assert_eq!(doc.overlay(source), (overlay_id, 3));
    assert_eq!(doc.overlay(reflected), (overlay_id, 3));
    doc.set(Target::Overlay(source), Some(Value::Overlay(overlay_id, 0)))
        .unwrap();
    doc.set(
        Target::Overlay(reflected),
        Some(Value::Overlay(overlay_id, 0)),
    )
    .unwrap();
    apply_terrain(
        &mut doc,
        &scene,
        &operation(json!({"op":"remove_overlays","auto_walls":false})),
        &BTreeSet::from([source]),
    )
    .unwrap();
    assert_eq!(doc.overlay(source), (NO_OVERLAY_ID, 0));
    assert_eq!(doc.overlay(reflected), (NO_OVERLAY_ID, 0));
    apply_terrain(
        &mut doc,
        &scene,
        &operation(json!({"op":"erase","layers":{"terrain":true},"auto_walls":false})),
        &BTreeSet::from([source]),
    )
    .unwrap();
    let clear = ra2_map_scene::terrain_tools::clear_terrain(&scene);
    assert_eq!(doc.terrain(source).unwrap().tile, clear.tile);
    assert_eq!(doc.terrain(reflected).unwrap().tile, clear.tile);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ice_growth_mirrors_the_frozen_selection_and_rejects_an_unmappable_edge_atomically() {
    let (_fixture, scene, editor, root) = setup();
    let source = [60, 40];
    let reflected = [40, 60];
    let op = operation(json!({"op":"ice_growth","enabled":true}));
    let mut doc = editor.document().unwrap().fork();
    apply_terrain(&mut doc, &scene, &op, &BTreeSet::from([source])).unwrap();
    assert_eq!(doc.terrain(source).unwrap().ice, 1);
    assert_eq!(doc.terrain(reflected).unwrap().ice, 1);

    let before = doc.snapshot().bytes().unwrap();
    let invalid: TerrainOperation = serde_json::from_value(json!({
        "op":"ice_growth", "enabled":false,
        "symmetry":{"mode":"vertical","horizontal_offset":0,"vertical_offset":80}
    }))
    .unwrap();
    assert!(apply_terrain(&mut doc, &scene, &invalid, &BTreeSet::from([[79, 40]])).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn graded_ramp_publishes_exact_profiles_and_rejects_a_blocked_reflection() {
    let (_fixture, scene, mut editor, root) = setup();
    let (start, end) = ([83, 52], [95, 56]);
    let options = cliff_authoring::RampOptions {
        width: 4,
        end_level: Some(8),
        ..Default::default()
    };
    let input = json!({"op":"graded_ramp","start":start,"end":end,"width":4,"end_level":8});
    let mut expected = editor.document().unwrap().fork();
    cliff_authoring::graded_ramp(&expected, &scene, start, end, options)
        .unwrap()
        .apply(&mut expected)
        .unwrap();
    publish_once(
        &mut editor,
        &scene,
        serde_json::from_value(input.clone()).unwrap(),
        &expected,
    );
    let reflected = [56, 95];
    cliff_authoring::graded_ramp(&expected, &scene, [52, 83], reflected, options)
        .unwrap()
        .apply(&mut expected)
        .unwrap();
    let mirrored = operation(input);
    publish_once(&mut editor, &scene, mirrored.clone(), &expected);

    let mut blocked = editor.document().unwrap().fork();
    blocked
        .set(Target::Overlay(reflected), Some(Value::Overlay(1, 0)))
        .unwrap();
    let before = blocked.snapshot().bytes().unwrap();
    assert!(
        apply_terrain(
            &mut blocked,
            &scene,
            &mirrored,
            &BTreeSet::from([start, end])
        )
        .is_err()
    );
    assert_eq!(blocked.snapshot().bytes().unwrap(), before);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ramp_mirrors_the_planned_directional_terrain_delta() {
    let (_fixture, scene, editor, root) = setup();
    let mut baseline = editor.document().unwrap().fork();
    ra2_map_scene::cliff_tools::plan(
        &baseline,
        &scene,
        ra2_map_scene::cliff_tools::rectangle([65, 65], [95, 95]),
        4,
    )
    .unwrap()
    .apply(&mut baseline)
    .unwrap();
    let start = [80, 95];
    let end = [80, 91];
    let mut source = baseline.fork();
    cliff_authoring::ramp(&baseline, &scene, start, end, 4)
        .unwrap()
        .apply(&mut source)
        .unwrap();

    let operation: TerrainOperation = serde_json::from_value(json!({
        "op":"ramp", "start":start, "end":end, "base":4,
        "symmetry":{"mode":"vertical","horizontal_offset":0,"vertical_offset":0}
    }))
    .unwrap();
    let mut actual = baseline.fork();
    apply_terrain(
        &mut actual,
        &scene,
        &operation,
        &BTreeSet::from([start, end]),
    )
    .unwrap();
    let mut mirrored = 0;
    for target in source.pending_targets() {
        let Target::Terrain(at) = *target else {
            continue;
        };
        let before = baseline.terrain(at).unwrap();
        let Some(value) = source.terrain(at) else {
            continue;
        };
        if value == before {
            continue;
        }
        assert_eq!(actual.terrain(at), Some(value), "source ramp cell {at:?}");
        let reflected = symmetry::mirror_cell(&scene, at, SymmetryMode::Vertical, 0).unwrap();
        let reflected_value =
            Editor::mirror_terrain_value(&scene, value, at, reflected, SymmetryMode::Vertical, 0)
                .unwrap();
        assert_eq!(
            actual.terrain(reflected),
            Some(reflected_value),
            "mirrored ramp cell {reflected:?}"
        );
        mirrored += 1;
    }
    assert!(
        mirrored > 0,
        "the GUI ramp planner must produce terrain edits"
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}
