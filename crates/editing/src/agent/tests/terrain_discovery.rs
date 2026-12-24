use super::*;
use ra2_map_scene::terrain_catalog;

fn query(
    agent: &mut Agent,
    editor: &mut Editor,
    scene: &MapScene,
    context: &Json,
    query: Json,
) -> Json {
    invoke(
        agent,
        editor,
        scene,
        "editor_query",
        json!({"context_id":context["context_ref"],"query":query}),
    )
}

#[test]
fn discovery_refs_match_images_raw_material_and_exact_preview_without_mutating_live_map() {
    let (_fixture, mut scene) = scene();
    // Deliberately make the map's raw ID different from the decoded template ID.
    for brush in &mut scene.brushes {
        if brush.key.tile_id == 1 {
            brush.raw = 701;
        }
    }
    Arc::get_mut(&mut scene.palette)
        .unwrap()
        .raw_ids
        .insert(701, 1);
    let (mut editor, _, _root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let context = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,20]]}}),
    );
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let history = doc(&editor).unwrap().history_token(false);
    let dirty = editor.dirty();
    let selected = editor.agent_selection();
    let summary = query(
        &mut agent,
        &mut editor,
        &scene,
        &context,
        json!({"kind":"terrain_catalog"}),
    );
    assert_eq!(
        summary["capabilities"]["ground"]["resource_support"],
        "supported"
    );
    assert_eq!(
        summary["capabilities"]["road"][0]["resource_support"],
        "unsupported"
    );
    let materials = query(
        &mut agent,
        &mut editor,
        &scene,
        &context,
        json!({"kind":"terrain_catalog","view":"materials","filter":"沙地","for_operation":"ground"}),
    );
    assert_eq!(materials["total"], 1, "{materials}");
    let material = &materials["items"][0];
    assert_eq!(material["tile_id"], 1);
    assert_eq!(material["material"], 701);
    assert_eq!(material["category_source"], "theater_declaration");
    let reference = material["material_ref"].as_str().unwrap();
    let details = query(
        &mut agent,
        &mut editor,
        &scene,
        &context,
        json!({"kind":"terrain_details","reference":reference}),
    );
    assert_eq!(
        details["items"][0]["usage"]["operation"]["material_ref"],
        reference
    );
    let request=serde_json::from_value(json!({"context_id":context["context_ref"],"query":{"kind":"terrain_atlas","references":[reference]}})).unwrap();
    let atlas = agent
        .terrain_atlas("test", &request, &editor, &scene)
        .unwrap();
    assert!(Arc::ptr_eq(&atlas.palette, &scene.palette));
    assert_eq!(atlas.manifest()["items"][0]["reference"], reference);
    assert_eq!(atlas.entries[0].tile, 1);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    assert_eq!(doc(&editor).unwrap().history_token(false), history);
    assert_eq!(editor.dirty(), dirty);
    assert_eq!(editor.agent_selection(), selected);
    let preview = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({
        "context_id":context["context_ref"],"request_id":"reference-preview","mode":"preview",
        "operations":[{"op":"ground","material_ref":reference,"auto_lat":false}]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let inspected = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":context["context_ref"],
        "candidate":{"plan_id":preview["plan_id"],"generation":1},"query":{"kind":"terrain_catalog","view":"materials","filter":"sand"}}),
    );
    assert_eq!(inspected["items"][0]["material_ref"], reference);
    let applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":preview["plan_id"],"generation":1,"request_id":"apply-reference"}),
    );
    assert_eq!(applied["applied"], true);
    assert_eq!(
        terrain_tools::value(doc(&editor).unwrap(), &scene, [20, 20]).tile,
        701
    );
    assert!(doc(&editor).unwrap().history_token(false).is_some());
}

#[test]
fn catalog_pagination_is_snapshot_bound_stable_and_templates_are_deduplicated() {
    let (_fixture, scene) = scene();
    let first = terrain_catalog::catalog(
        &scene,
        terrain_catalog::CatalogOptions {
            view: "templates",
            limit: 1,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(first["total"], 2);
    assert_eq!(first["next_offset"], 1);
    let catalog = first["catalog_ref"].as_str().unwrap();
    let second = terrain_catalog::catalog(
        &scene,
        terrain_catalog::CatalogOptions {
            view: "templates",
            offset: 1,
            limit: 1,
            expected_catalog: Some(catalog),
            ..Default::default()
        },
    )
    .unwrap();
    assert_ne!(
        first["items"][0]["template_ref"],
        second["items"][0]["template_ref"]
    );
    assert_eq!(second["next_offset"], Json::Null);
    assert!(
        terrain_catalog::catalog(
            &scene,
            terrain_catalog::CatalogOptions {
                view: "templates",
                offset: 1,
                limit: 1,
                ..Default::default()
            }
        )
        .is_err()
    );
    let unknown = terrain_catalog::catalog(
        &scene,
        terrain_catalog::CatalogOptions {
            view: "templates",
            for_operation: Some("road"),
            limit: 12,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(unknown["total"], 0);
}

#[test]
fn stale_resource_and_theater_references_are_rejected_on_query_write_and_symmetry() {
    let (_fixture, mut scene) = scene();
    let catalog = terrain_catalog::catalog(
        &scene,
        terrain_catalog::CatalogOptions {
            view: "materials",
            limit: 12,
            ..Default::default()
        },
    )
    .unwrap();
    let reference = catalog["items"][1]["material_ref"].as_str().unwrap();
    let old_catalog = catalog["catalog_ref"].as_str().unwrap();
    let mut other = scene.clone();
    Arc::make_mut(&mut other.revision)
        .resources
        .push_str("-changed");
    for changed in [&other] {
        let error = terrain_catalog::details(changed, reference).unwrap_err();
        assert_eq!(
            error
                .downcast_ref::<terrain_catalog::ReferenceError>()
                .unwrap()
                .code,
            "stale_catalog"
        );
        assert!(terrain_catalog::AtlasSnapshot::capture(changed, &[reference.into()]).is_err());
        assert!(
            terrain_catalog::catalog(
                changed,
                terrain_catalog::CatalogOptions {
                    view: "materials",
                    expected_catalog: Some(old_catalog),
                    limit: 12,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
    // Resource IDs alone are insufficient: identical resource sets may serve another theater.
    scene.source.header.theater = "SNOW".into();
    assert!(terrain_catalog::ground_brush(&scene, None, Some(reference)).is_err());
    let (mut editor, _, _root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let context = context(&mut agent, &mut editor, &scene);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    for (i, symmetry) in [
        Json::Null,
        json!({"mode":"vertical","horizontal_offset":0,"vertical_offset":0}),
    ]
    .iter()
    .enumerate()
    {
        let result=agent.handle(&Call {client:"test".into(),tool:"terrain_edit".into(),arguments:json!({
            "context_id":context["context_ref"],"request_id":format!("stale-reference-{i}"),"mode":"preview",
            "operations":[{"op":"ground","material_ref":reference,"symmetry":symmetry}]})},&mut editor,&scene);
        assert_eq!(result["error"]["code"], "stale_catalog", "{result}");
        assert_eq!(result["error"]["operation_index"], 0);
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    }
}

#[test]
fn template_reference_chooses_nonzero_sparse_anchor_and_preserves_legacy_default() {
    use ra2_map_assets::catalog::{TerrainSubtile, TerrainTemplate};
    let (_fixture, mut scene) = scene();
    let original = scene
        .brushes
        .iter()
        .find(|b| b.key.tile_id == 1 && b.key.variant == 0 && b.key.sub_tile == 0)
        .unwrap()
        .clone();
    scene.brushes.retain(|b| b.key.tile_id != 1);
    let mut selected = original.clone();
    selected.key.sub_tile = 1;
    scene.brushes.push(selected.clone());
    let palette = Arc::get_mut(&mut scene.palette).unwrap();
    let image = palette.images.remove(&original.key).unwrap();
    palette.images.insert(selected.key, image);
    palette.templates.insert(
        (1, 0),
        TerrainTemplate {
            width: 2,
            height: 1,
            cells: vec![
                None,
                Some(TerrainSubtile {
                    height: 0,
                    slope: 0,
                    terrain: 0,
                }),
            ],
        },
    );
    let catalog = terrain_catalog::catalog(
        &scene,
        terrain_catalog::CatalogOptions {
            view: "templates",
            limit: 12,
            ..Default::default()
        },
    )
    .unwrap();
    let entry = catalog["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["tile_id"] == 1)
        .unwrap();
    let reference = entry["template_ref"].as_str().unwrap();
    assert_eq!(entry["default_anchor_subtile"], 1);
    assert_eq!(entry["uses"]["stamp"]["resource_support"], "supported");
    assert_eq!(
        terrain_catalog::stamp_brush(&scene, None, None, None, Some(reference))
            .unwrap()
            .key
            .sub_tile,
        1
    );
    assert!(terrain_catalog::stamp_brush(&scene, Some(1), None, None, None).is_err());
    let details = terrain_catalog::details(&scene, reference).unwrap();
    assert_eq!(details["geometry"]["cells"][0], Json::Null);
    assert_eq!(details["geometry"]["cells"][1]["offset"], json!([1, 0]));
    assert_eq!(details["default_anchor"]["offset"], json!([1, 0]));
    Arc::get_mut(&mut scene.palette).unwrap().previews.clear();
    assert!(terrain_catalog::AtlasSnapshot::capture(&scene, &[reference.into()]).is_err());
    let geometry =
        terrain_catalog::AtlasSnapshot::capture_mode(&scene, &[reference.into()], true).unwrap();
    assert_eq!(geometry.manifest()["items"][0]["default_anchor_subtile"], 1);
    let (mut editor, _, _root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let context = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,20]]}}),
    );
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":context["context_ref"],"request_id":"sparse-stamp", "mode":"apply",
        "operations":[{"op":"stamp","template_ref":reference,"cell":[20,20],"auto_lat":false}]}),
    );
    assert_eq!(
        terrain_tools::value(doc(&editor).unwrap(), &scene, [20, 20]).sub,
        1
    );
}

#[test]
fn selectors_reject_ambiguous_wrong_kind_and_missing_inputs() {
    let (_fixture, scene) = scene();
    let catalog = terrain_catalog::catalog(
        &scene,
        terrain_catalog::CatalogOptions {
            view: "materials",
            limit: 12,
            ..Default::default()
        },
    )
    .unwrap();
    let material = catalog["items"][0]["material_ref"].as_str().unwrap();
    let template = catalog["items"][0]["template_ref"].as_str().unwrap();
    assert!(terrain_catalog::ground_brush(&scene, None, None).is_err());
    assert!(terrain_catalog::ground_brush(&scene, Some(0), Some(material)).is_err());
    assert!(terrain_catalog::ground_brush(&scene, None, Some(template)).is_err());
    assert!(terrain_catalog::stamp_brush(&scene, Some(0), None, None, Some(template)).is_err());
    assert!(terrain_catalog::stamp_brush(&scene, None, Some(0), None, Some(template)).is_err());
    assert!(terrain_catalog::stamp_brush(&scene, None, None, None, Some(material)).is_err());
}

#[test]
fn atlas_authenticates_client_candidate_lifecycle_and_preserves_captured_resources() {
    let (_fixture, scene) = scene();
    let (mut editor, _, _root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let context = context(&mut agent, &mut editor, &scene);
    let catalog = query(
        &mut agent,
        &mut editor,
        &scene,
        &context,
        json!({"kind":"terrain_catalog","view":"materials"}),
    );
    let reference = &catalog["items"][1]["material_ref"];
    let preview = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":context["context_ref"],"request_id":"atlas-plan","mode":"preview", "operations":[{"op":"ground","material_ref":reference,"auto_lat":false}]}),
    );
    let request=serde_json::from_value(json!({"context_id":context["context_ref"],"candidate":{"plan_id":preview["plan_id"],"generation":1},
        "query":{"kind":"terrain_atlas","references":[reference]}})).unwrap();
    assert!(
        agent
            .terrain_atlas("other-client", &request, &editor, &scene)
            .is_err()
    );
    let snapshot = agent
        .terrain_atlas("test", &request, &editor, &scene)
        .unwrap();
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_discard",
        json!({"plan_id":preview["plan_id"],"generation":1,"request_id":"discard-atlas"}),
    );
    assert!(
        agent
            .terrain_atlas("test", &request, &editor, &scene)
            .is_err()
    );
    assert!(snapshot.palette.previews.contains_key(&(1, 0)));
    assert_eq!(snapshot.manifest()["items"][0]["reference"], *reference);
}

#[test]
fn road_discovery_uses_the_same_cross_group_kit_as_actual_network_preview() {
    let fixture = ra2_map_assets::test_support::Fixture::with_joining();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "discovery-road.map",
        "test".into(),
        ra2_map_document::new_map::NewMapOptions {
            width: 40,
            height: 40,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut editor, _, _root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let context = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"rectangle":[[32,32],[50,50]]}}),
    );
    let summary = query(
        &mut agent,
        &mut editor,
        &scene,
        &context,
        json!({"kind":"terrain_catalog"}),
    );
    let road = &summary["capabilities"]["road"][0];
    assert_eq!(road["style"], "paved");
    assert_eq!(road["resource_support"], "supported");
    assert_eq!(road["slope_directions"], json!([1, 2, 3, 4]));
    let templates = query(
        &mut agent,
        &mut editor,
        &scene,
        &context,
        json!({"kind":"terrain_catalog","view":"templates","for_operation":"road"}),
    );
    assert!(templates["total"].as_u64().unwrap() > 1);
    assert!(serde_json::to_vec(&templates["items"]).unwrap().len() <= 8 * 1024);
    let mut identities = BTreeSet::new();
    let mut page = templates.clone();
    loop {
        for item in page["items"].as_array().unwrap() {
            assert!(identities.insert(item["template_ref"].as_str().unwrap().to_owned()));
        }
        let Some(offset) = page["next_offset"].as_u64() else {
            break;
        };
        page = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "editor_query",
            json!({"context_id":context["context_ref"],
            "query":{"kind":"terrain_catalog","view":"templates","for_operation":"road","catalog_ref":templates["catalog_ref"]},"offset":offset}),
        );
    }
    assert_eq!(
        identities.len(),
        templates["total"].as_u64().unwrap() as usize
    );
    let details = terrain_catalog::details(
        &scene,
        templates["items"][0]["template_ref"].as_str().unwrap(),
    )
    .unwrap();
    assert_eq!(details["usage"]["operation"]["op"], "road");
    assert_eq!(details["usage"]["operation"]["style"], "paved");
    assert_eq!(details["manual_usage"]["operation"]["op"], "stamp");
    for item in templates["items"].as_array().unwrap() {
        assert_eq!(item["uses"]["road"]["styles"], json!(["paved"]));
    }
    let atlas = terrain_catalog::AtlasSnapshot::capture(
        &scene,
        &[templates["items"][0]["template_ref"]
            .as_str()
            .unwrap()
            .into()],
    )
    .unwrap();
    assert!(atlas.entries[0].dimensions.iter().product::<u16>() > 1);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let preview = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":context["context_ref"],
        "request_id":"road-from-discovery","mode":"preview","operations":[{"op":"road","style":road["style"],"path":[[36,40],[46,40]]}]}),
    );
    assert_eq!(preview["applied"], false);
    assert!(
        preview["changed_targets"].as_u64().unwrap() > 0,
        "{preview}"
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
}

#[test]
fn road_discovery_rejects_incomplete_required_resources_but_keeps_flat_support_without_slopes() {
    use ra2_map_scene::road_tools::{self, RoadStyle};
    let fixture = ra2_map_assets::test_support::Fixture::with_joining();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let mut scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "missing-road.map",
        "test".into(),
        ra2_map_document::new_map::NewMapOptions {
            width: 40,
            height: 40,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    drop(install);
    let kit = road_tools::inspect_style(&scene, RoadStyle::Paved).unwrap();
    assert_eq!(kit.slope_directions.len(), 4);
    let slope_tiles: BTreeSet<_> = kit
        .templates
        .iter()
        .copied()
        .filter(|tile| {
            scene.palette.templates[&(*tile, 0)]
                .cells
                .iter()
                .flatten()
                .any(|c| c.slope != 0)
        })
        .collect();
    assert!(!slope_tiles.is_empty());
    Arc::get_mut(&mut scene.palette)
        .unwrap()
        .images
        .retain(|key, _| !slope_tiles.contains(&key.tile_id));
    let flat = road_tools::inspect_style(&scene, RoadStyle::Paved).unwrap();
    assert!(flat.slope_directions.is_empty());
    assert!(flat.templates.is_disjoint(&slope_tiles));
    let key = *scene
        .palette
        .images
        .keys()
        .find(|key| flat.templates.contains(&key.tile_id))
        .unwrap();
    let image = Arc::get_mut(&mut scene.palette)
        .unwrap()
        .images
        .remove(&key)
        .unwrap();
    assert!(road_tools::inspect_style(&scene, RoadStyle::Paved).is_none());
    assert!(!road_tools::supported_styles(&scene).any(|s| s == RoadStyle::Paved));
    let summary = terrain_catalog::catalog(
        &scene,
        terrain_catalog::CatalogOptions {
            view: "summary",
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        summary["capabilities"]["road"][0]["resource_support"],
        "unsupported"
    );
    Arc::get_mut(&mut scene.palette)
        .unwrap()
        .images
        .insert(key, image);
    assert!(road_tools::inspect_style(&scene, RoadStyle::Paved).is_some());
    Arc::make_mut(&mut scene.catalog)
        .raw_tiles
        .remove(&key.tile_id);
    assert!(road_tools::inspect_style(&scene, RoadStyle::Paved).is_none());
}

#[test]
fn complex_categories_explain_planner_workflow_without_claiming_resource_support() {
    use ra2_map_assets::terrain_library::TerrainCategory;
    let (_fixture, mut scene) = scene();
    let reference = format!("{}/template/1/0", terrain_catalog::catalog_ref(&scene));
    for (category, op, required) in [
        (TerrainCategory::Cliff, "plateau", "base"),
        (TerrainCategory::Ramp, "ramp", "start"),
        (TerrainCategory::Water, "water", "scope"),
        (TerrainCategory::Shore, "water", "scope"),
        (TerrainCategory::Bridge, "bridge", "kind"),
    ] {
        Arc::get_mut(&mut scene.palette)
            .unwrap()
            .groups
            .get_mut(&1)
            .unwrap()
            .category = category;
        let details = terrain_catalog::details(&scene, &reference).unwrap();
        assert_eq!(details["uses"]["recommended_operation"], op);
        assert_eq!(details["usage"]["operation"]["op"], op);
        assert_eq!(details["usage"]["resource_support"], "unknown");
        assert!(
            details["usage"]["required_inputs"]
                .as_array()
                .unwrap()
                .contains(&json!(required))
        );
        assert_eq!(details["usage"]["help"]["arguments"]["op"], op);
        assert!(details["usage"]["operation"].get("template_ref").is_none());
        assert_eq!(details["manual_usage"]["operation"]["op"], "stamp");
    }
}
