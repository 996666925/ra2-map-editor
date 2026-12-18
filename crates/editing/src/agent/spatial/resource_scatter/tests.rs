use super::*;
use crate::{agent::Agent, editing::Editor};
use ra2_map_mcp::Call;
use std::{sync::Arc, time::Instant};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

fn setup() -> (
    ra2_map_assets::test_support::Fixture,
    MapScene,
    Editor,
    std::path::PathBuf,
) {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    std::fs::write(fixture.0.join("rulesmd.ini"), b"[OverlayTypes]\n0=TIB01\n1=GEM01\n2=OREVARIANT\n3=GEMVARIANT\n4=BARRIER\n[TIB01]\nImage=GI\nTiberium=yes\n[GEM01]\nImage=GI\nTiberium=yes\n[OREVARIANT]\nImage=GI\nTiberium=true\n[GEMVARIANT]\nImage=GI\nTiberium=1\n[BARRIER]\nImage=GI\nTiberium=no\n").unwrap();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let mut scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "resource-scatter.map",
        "test".into(),
        ra2_map_document::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    scene.sprites = Arc::new(ra2_map_assets::sprites::SpritePalette::load(
        &install,
        &scene.catalog,
    ));
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    (fixture, scene, editor, root)
}

fn scope() -> BTreeSet<Cell> {
    (18..=24)
        .flat_map(|x| (18..=24).map(move |y| [x, y]))
        .collect()
}

fn plan(
    doc: &MapDocument,
    scene: &MapScene,
    cells: &BTreeSet<Cell>,
    quantity: ResourceQuantity,
    distribution: ResourceDistribution,
) -> Result<Plan> {
    prepare(
        doc,
        scene,
        cells,
        ResourceKind::Ore,
        quantity,
        41,
        distribution,
        &[],
        ResourceReplace::EmptyOnly,
        ProtectionPolicy::PreserveMission,
    )
}

#[test]
fn seeded_count_density_and_distribution_share_exact_capacity() {
    let (_fixture, scene, editor, root) = setup();
    let doc = editor.document().unwrap();
    let scope = scope();
    let compact = plan(
        doc,
        &scene,
        &scope,
        ResourceQuantity::Count { count: 12 },
        ResourceDistribution::Compact,
    )
    .unwrap();
    let density = plan(
        doc,
        &scene,
        &scope,
        ResourceQuantity::Density { percent: 25 },
        ResourceDistribution::Compact,
    )
    .unwrap();
    assert_eq!(compact.cells, density.cells);
    assert_eq!(density.result["eligible_cells"], 49);
    assert_eq!(density.result["requested"], 12);
    assert_eq!(density.result["density_denominator"], "eligible_cells");
    let again = plan(
        doc,
        &scene,
        &scope,
        ResourceQuantity::Count { count: 12 },
        ResourceDistribution::Compact,
    )
    .unwrap();
    assert_eq!(compact.cells, again.cells);
    let uniform = plan(
        doc,
        &scene,
        &scope,
        ResourceQuantity::Count { count: 12 },
        ResourceDistribution::Uniform,
    )
    .unwrap();
    assert_ne!(compact.cells, uniform.cells);
    assert!(
        uniform
            .cells
            .windows(2)
            .all(|pair| (hash(41, pair[0]), pair[0]) <= (hash(41, pair[1]), pair[1]))
    );
    let center = compact.cells[0];
    assert!(compact.cells.windows(2).all(|pair| {
        let distance = |at: Cell| at[0].abs_diff(center[0]).max(at[1].abs_diff(center[1]));
        distance(pair[0]) <= distance(pair[1])
    }));
    assert!(
        plan(
            doc,
            &scene,
            &scope,
            ResourceQuantity::Count { count: 50 },
            ResourceDistribution::Compact
        )
        .unwrap_err()
        .to_string()
        .contains("placement_incomplete")
    );
    assert_eq!(
        plan(
            doc,
            &scene,
            &scope,
            ResourceQuantity::Density { percent: 0 },
            ResourceDistribution::Compact
        )
        .unwrap()
        .result["changed_cells"],
        0
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn resource_variants_avoid_mission_policy_and_unchanged_targets_are_explicit() {
    let (_fixture, scene, editor, root) = setup();
    let mut doc = editor.document().unwrap().fork();
    doc.set(Target::Overlay([18, 18]), Some(Value::Overlay(2, 0)))
        .unwrap();
    doc.set(Target::Overlay([19, 18]), Some(Value::Overlay(3, 0)))
        .unwrap();
    doc.set(Target::Overlay([20, 18]), Some(Value::Overlay(4, 0)))
        .unwrap();
    doc.set_ini("CellTags", "18021", Some(b"TASK".to_vec()))
        .unwrap();
    doc.waypoint(0, [22, 18]).unwrap();
    let scope: BTreeSet<_> = (18..=24).map(|x| [x, 18]).collect();
    let build = |doc: &MapDocument, replace, protection| {
        prepare(
            doc,
            &scene,
            &scope,
            ResourceKind::Ore,
            ResourceQuantity::Density { percent: 100 },
            1,
            ResourceDistribution::Uniform,
            &[[24, 18]],
            replace,
            protection,
        )
        .unwrap()
    };
    let empty = build(
        &doc,
        ResourceReplace::EmptyOnly,
        ProtectionPolicy::PreserveMission,
    );
    assert_eq!(empty.result["eligible_cells"], 1);
    let resources = build(
        &doc,
        ResourceReplace::ResourcesOnly,
        ProtectionPolicy::PreserveMission,
    );
    assert_eq!(resources.result["eligible_cells"], 3);
    assert_eq!(resources.result["excluded"]["mission"], 2);
    assert_eq!(resources.result["excluded"]["avoid"], 1);
    assert!(!resources.cells.contains(&[20, 18]));
    assert!(!resources.cells.contains(&[24, 18]));
    resources.apply(&mut doc).unwrap();
    let repeated = build(
        &doc,
        ResourceReplace::ResourcesOnly,
        ProtectionPolicy::PreserveMission,
    );
    assert_eq!(repeated.result["placed"], 3);
    assert_eq!(repeated.result["changed_cells"], 0);
    let allowed = build(
        &doc,
        ResourceReplace::ResourcesOnly,
        ProtectionPolicy::AllowMission,
    );
    assert_eq!(allowed.result["eligible_cells"], 5);
    assert!(allowed.cells.contains(&[21, 18]) && allowed.cells.contains(&[22, 18]));
    assert_eq!(doc.overlay([20, 18]), (4, 0));
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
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
            client: "resource-test".into(),
            tool: tool.into(),
            arguments,
        },
        editor,
        scene,
    )
}

#[test]
fn typed_resource_preview_apply_undo_and_failed_batch_are_atomic() {
    let (_fixture, scene, mut editor, root) = setup();
    let mut agent = Agent::default();
    let cells = scope();
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    let context = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":cells}}),
    );
    assert!(context.get("error").is_none(), "{context}");
    let operation =
        json!({"op":"resources","resource":"ore","quantity":{"mode":"count","count":10}});
    let failed = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":context["context_ref"],"request_id":"bad-resource-batch","mode":"apply","operations":[operation,{"op":"resources","resource":"ore","quantity":{"mode":"count","count":100}}]}),
    );
    assert!(failed.get("error").is_some(), "{failed}");
    assert_eq!(
        before,
        editor.document().unwrap().snapshot().bytes().unwrap()
    );
    let preview = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":context["context_ref"],"request_id":"resource-preview","mode":"preview","operations":[operation]}),
    );
    assert!(preview.get("error").is_none(), "{preview}");
    assert_eq!(
        before,
        editor.document().unwrap().snapshot().bytes().unwrap()
    );
    let applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":preview["plan_id"],"generation":1,"request_id":"resource-apply"}),
    );
    assert!(applied.get("error").is_none(), "{applied}");
    assert_eq!(
        cells
            .iter()
            .filter(|&&at| editor.document().unwrap().overlay(at).0 != NO_OVERLAY_ID)
            .count(),
        10
    );
    editor.history(false, &scene);
    assert_eq!(
        before,
        editor.document().unwrap().snapshot().bytes().unwrap()
    );
    editor.history(true, &scene);
    assert_eq!(
        cells
            .iter()
            .filter(|&&at| editor.document().unwrap().overlay(at).0 != NO_OVERLAY_ID)
            .count(),
        10
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn typed_quantity_rejects_ambiguous_inputs_and_runtime_bounds() {
    for quantity in [
        json!({"mode":"count","count":1,"percent":50}),
        json!({"mode":"density","percent":50,"count":1}),
        json!({"mode":"count"}),
    ] {
        assert!(
            serde_json::from_value::<TerrainOperation>(
                json!({"op":"resources","resource":"ore","quantity":quantity})
            )
            .is_err()
        );
    }
    let (_fixture, scene, editor, root) = setup();
    let doc = editor.document().unwrap();
    for quantity in [
        ResourceQuantity::Count { count: 0 },
        ResourceQuantity::Count { count: 1001 },
        ResourceQuantity::Density { percent: 101 },
    ] {
        assert!(
            plan(
                doc,
                &scene,
                &scope(),
                quantity,
                ResourceDistribution::Compact
            )
            .is_err()
        );
    }
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}
