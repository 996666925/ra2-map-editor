use super::*;
use ra2_map_document::test_support::document;

#[test]
fn candidate_cache_tracks_pending_history_rollback_and_different_documents() {
    let mut doc = document();
    let scene = crate::test_support::terrain_scene();
    let ctx = egui::Context::default();
    let scripts =
        |doc: &MapDocument| get(&ctx, ParameterKind::Reference(Kind::Script), doc, &scene);
    let initial = scripts(&doc);
    assert!(Arc::ptr_eq(&initial, &scripts(&doc)));
    let state = doc.state_id;
    doc.set_ini("ScriptTypes", "0", Some(b"SCRIPT".to_vec()))
        .unwrap();
    doc.set_ini("SCRIPT", "0", Some(b"3,0".to_vec())).unwrap();
    assert_eq!(doc.state_id, state);
    let pending = scripts(&doc);
    assert!(pending.iter().any(|(id, _)| id == "SCRIPT"));
    assert!(!Arc::ptr_eq(&initial, &pending));
    assert!(
        Arc::ptr_eq(
            &pending,
            &references(&ctx, Kind::Script, &doc, &scene.mission_definitions)
        ),
        "CSV and parameter controls share candidates"
    );
    let checkpoint = doc.edit_checkpoint();
    doc.set_ini("ScriptTypes", "1", Some(b"OTHER".to_vec()))
        .unwrap();
    assert!(scripts(&doc).iter().any(|(id, _)| id == "OTHER"));
    doc.restore_edit(&checkpoint).unwrap();
    assert!(!scripts(&doc).iter().any(|(id, _)| id == "OTHER"));
    let result: anyhow::Result<()> = doc.atomic(|doc| {
        doc.set_ini("ScriptTypes", "1", Some(b"TEMP".to_vec()))?;
        assert!(scripts(doc).iter().any(|(id, _)| id == "TEMP"));
        anyhow::bail!("rollback")
    });
    assert!(result.is_err());
    assert!(!scripts(&doc).iter().any(|(id, _)| id == "TEMP"));
    doc.commit("script");
    let bytes = doc.snapshot().bytes().unwrap();
    doc.undo();
    assert!(!scripts(&doc).iter().any(|(id, _)| id == "SCRIPT"));
    doc.redo();
    assert!(scripts(&doc).iter().any(|(id, _)| id == "SCRIPT"));
    let other = document();
    assert!(!scripts(&other).iter().any(|(id, _)| id == "SCRIPT"));
    let fork = doc.fork();
    assert!(scripts(&fork).iter().any(|(id, _)| id == "SCRIPT"));
    assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
    doc.set_ini("ScriptTypes", "1", Some(b"CANCEL".to_vec()))
        .unwrap();
    assert!(scripts(&doc).iter().any(|(id, _)| id == "CANCEL"));
    doc.cancel();
    assert!(!scripts(&doc).iter().any(|(id, _)| id == "CANCEL"));
    doc.replace_bytes(ra2_map_document::test_support::fixture(), "replace")
        .unwrap();
    assert!(!scripts(&doc).iter().any(|(id, _)| id == "SCRIPT"));
    doc.undo();
    assert!(scripts(&doc).iter().any(|(id, _)| id == "SCRIPT"));
}

#[test]
fn waypoint_candidates_and_validation_follow_pending_additions_and_deletions() {
    let mut doc = document();
    let scene = crate::test_support::terrain_scene();
    let ctx = egui::Context::default();
    let choices =
        |letters, doc: &MapDocument| get(&ctx, ParameterKind::Waypoint { letters }, doc, &scene);
    assert_eq!(choices(false, &doc)[0].0, "0");
    let original = choices(true, &doc);
    assert_eq!(original[0].0, "A");
    doc.waypoint(26, [3, 2]).unwrap();
    assert!(choices(true, &doc).iter().any(|(id, _)| id == "AA"));
    assert!(choices(false, &doc).iter().any(|(id, _)| id == "26"));
    assert!(
        mission::schema::parameter_error(&doc, ParameterKind::Waypoint { letters: true }, "AA")
            .is_none()
    );
    let waypoint = doc
        .record_iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == "26")
        .unwrap()
        .0;
    doc.set(ra2_map_document::document::Target::Record(waypoint), None)
        .unwrap();
    assert!(!choices(true, &doc).iter().any(|(id, _)| id == "AA"));
    assert!(
        mission::schema::parameter_error(&doc, ParameterKind::Waypoint { letters: true }, "AA")
            .is_some()
    );
    doc.cancel();
    assert_eq!(choices(true, &doc).as_ref(), original.as_ref());
}

#[test]
fn candidate_cache_tracks_language_catalog_and_fixed_definitions() {
    let mut doc = document();
    doc.set_ini("ScriptTypes", "0", Some(b"SCRIPT".to_vec()))
        .unwrap();
    let mut scene = crate::test_support::terrain_scene();
    Arc::make_mut(&mut scene.catalog)
        .object_types
        .insert("Units".into(), vec!["HTNK".into()]);
    Arc::make_mut(&mut scene.catalog)
        .object_types
        .insert("Structures".into(), vec!["BUILDING".into()]);
    assert!(
        !get(
            &egui::Context::default(),
            ParameterKind::Type("Foot"),
            &doc,
            &scene
        )
        .iter()
        .any(|(id, _)| id == "BUILDING")
    );
    let ctx = egui::Context::default();
    let _chinese = i18n::enter(i18n::Language::Chinese);
    let types = get(&ctx, ParameterKind::Type(""), &doc, &scene);
    let refs = get(&ctx, ParameterKind::Reference(Kind::Script), &doc, &scene);
    assert!(refs.iter().any(|(_, label)| label == "SCRIPT · 地图"));
    let countries = get(&ctx, ParameterKind::Country, &doc, &scene);
    doc.set_ini("EditorGlobalNames", "0", Some(b"first".to_vec()))
        .unwrap();
    assert!(
        Arc::ptr_eq(&types, &get(&ctx, ParameterKind::Type(""), &doc, &scene)),
        "static choices survive document edits"
    );
    assert_eq!(
        get(&ctx, ParameterKind::Reference(Kind::Global), &doc, &scene)[0].1,
        "0 · first"
    );
    doc.set_ini("EditorGlobalNames", "0", Some(b"second".to_vec()))
        .unwrap();
    assert_eq!(
        get(&ctx, ParameterKind::Reference(Kind::Global), &doc, &scene)[0].1,
        "0 · second"
    );
    {
        let _english = i18n::enter(i18n::Language::English);
        let translated = get(&ctx, ParameterKind::Reference(Kind::Script), &doc, &scene);
        assert!(translated.iter().any(|(_, label)| label == "SCRIPT · Map"));
        assert_ne!(
            countries.as_ref(),
            get(&ctx, ParameterKind::Country, &doc, &scene).as_ref()
        );
    }
    assert!(
        get(&ctx, ParameterKind::Reference(Kind::Script), &doc, &scene)
            .iter()
            .any(|(_, label)| label == "SCRIPT · 地图")
    );
    Arc::make_mut(&mut scene.catalog)
        .object_types
        .get_mut("Units")
        .unwrap()
        .push("MOD".into());
    assert!(
        get(&ctx, ParameterKind::Type(""), &doc, &scene)
            .iter()
            .any(|(id, _)| id == "MOD")
    );
    let mut definitions = (*scene.mission_definitions).clone();
    definitions.scripts.insert("EXTERNAL".into());
    definitions.source = "fixed.ini".into();
    scene.mission_definitions = Arc::new(definitions);
    assert!(
        get(&ctx, ParameterKind::Reference(Kind::Script), &doc, &scene)
            .iter()
            .any(|(id, label)| id == "EXTERNAL" && label == "EXTERNAL · fixed.ini")
    );
    let separate = egui::Context::default();
    assert!(!Arc::ptr_eq(
        &get(&separate, ParameterKind::Type(""), &doc, &scene),
        &get(&ctx, ParameterKind::Type(""), &doc, &scene)
    ));
}

#[test]
fn reference_labels_use_business_names_and_preserve_ids() {
    let mut doc = document();
    let definitions = Arc::new(mission::ExternalDefinitions::default());
    let ctx = egui::Context::default();
    let _language = i18n::enter(i18n::Language::English);
    for (section, key, value) in [
        (
            "Triggers",
            "TRIGGER_ID",
            "Neutral,<none>,  Base alarm  ,0,1,1,1,0",
        ),
        ("Tags", "TAG_ID", "0,Alarm tag,TRIGGER_ID"),
        ("VariableNames", "7", "桥梁已毁,0"),
        ("TeamTypes", "0", "TEAM_ID"),
        ("TEAM_ID", "Name", "  Reinforcements  "),
        ("ScriptTypes", "0", "SCRIPT_ID"),
        ("SCRIPT_ID", "Name", "Attack base"),
        ("TaskForces", "0", "TASK_ID"),
        ("TASK_ID", "Name", "Tank platoon"),
        ("Houses", "0", "HOUSE_ID"),
        ("HOUSE_ID", "Name", "Defenders"),
        (
            "AITriggerTypes",
            "AI_ID",
            "Build tanks,TEAM_ID,<all>,0,-1,<none>",
        ),
        ("EditorGlobalNames", "3", "Campaign progress"),
    ] {
        doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    for (kind, id, name) in [
        (Kind::Trigger, "TRIGGER_ID", "Base alarm"),
        (Kind::Tag, "TAG_ID", "Alarm tag"),
        (Kind::Variable, "7", "桥梁已毁"),
        (Kind::Team, "TEAM_ID", "Reinforcements"),
        (Kind::Script, "SCRIPT_ID", "Attack base"),
        (Kind::TaskForce, "TASK_ID", "Tank platoon"),
        (Kind::House, "HOUSE_ID", "Defenders"),
        (Kind::AiTrigger, "AI_ID", "Build tanks"),
    ] {
        let choices = references(&ctx, kind, &doc, &definitions);
        let choice = choices.iter().find(|(value, _)| value == id).unwrap();
        assert_eq!(choice.1, format!("{name} · {id} · Map"), "{kind:?}");
        // Existing candidate search matches labels, so both name and ID remain searchable.
        assert!(choice.1.to_lowercase().contains(&name.to_lowercase()));
        assert!(choice.1.to_lowercase().contains(&id.to_lowercase()));
    }
    let globals = references(&ctx, Kind::Global, &doc, &definitions);
    assert!(
        globals
            .iter()
            .any(|(id, label)| id == "3" && label == "3 · Campaign progress")
    );
}

#[test]
fn reference_labels_fall_back_to_ids_without_leaking_other_fields() {
    let mut doc = document();
    let definitions = Arc::new(mission::ExternalDefinitions::default());
    let ctx = egui::Context::default();
    let _language = i18n::enter(i18n::Language::English);
    for (section, key, value) in [
        ("Triggers", "SHORT", "Neutral,OTHER_TRIGGER"),
        ("Triggers", "BLANK", "Neutral,<none>,   ,0,1,1,1,0"),
        ("Tags", "NO_NAME", "0, <NoNe> ,SHORT"),
        ("Tags", "DAMAGED", "0,broken\u{fffd}name,SHORT"),
        ("VariableNames", "8", " ,1"),
        ("ScriptTypes", "0", "UNNAMED"),
        ("ScriptTypes", "1", "SAME_ID"),
        ("SAME_ID", "Name", "SAME_ID"),
        ("TeamTypes", "0", "NONE_NAME"),
        ("NONE_NAME", "Name", "None"),
        ("AITriggerTypesEnable", "ENABLE_ONLY", "yes"),
    ] {
        doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    for (kind, id) in [
        (Kind::Trigger, "SHORT"),
        (Kind::Trigger, "BLANK"),
        (Kind::Tag, "NO_NAME"),
        (Kind::Tag, "DAMAGED"),
        (Kind::Variable, "8"),
        (Kind::Script, "UNNAMED"),
        (Kind::Script, "SAME_ID"),
        (Kind::Team, "NONE_NAME"),
        (Kind::AiTrigger, "ENABLE_ONLY"),
    ] {
        let choices = references(&ctx, kind, &doc, &definitions);
        let choice = choices.iter().find(|(value, _)| value == id).unwrap();
        assert_eq!(choice.1, format!("{id} · Map"));
    }
}

#[test]
fn same_name_references_keep_distinct_ids_and_refresh_after_name_edits_and_undo() {
    let mut doc = document();
    let definitions = Arc::new(mission::ExternalDefinitions::default());
    let ctx = egui::Context::default();
    let _language = i18n::enter(i18n::Language::English);
    for (section, key, value) in [
        ("ScriptTypes", "0", "SCRIPT_A"),
        ("ScriptTypes", "1", "SCRIPT_B"),
        ("SCRIPT_A", "Name", "Shared name"),
        ("SCRIPT_B", "Name", "Shared name"),
    ] {
        doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    doc.commit("named scripts");
    let choices = || references(&ctx, Kind::Script, &doc, &definitions);
    let initial = choices();
    for id in ["SCRIPT_A", "SCRIPT_B"] {
        assert!(initial.iter().any(|(value, label)| {
            value == id && label == &format!("Shared name · {id} · Map")
        }));
    }
    assert!(Arc::ptr_eq(&initial, &choices()));
    let state = doc.state_id;
    doc.set_ini("SCRIPT_A", "Name", Some(b"Renamed script".to_vec()))
        .unwrap();
    assert_eq!(doc.state_id, state, "name edits refresh before commit");
    let renamed = references(&ctx, Kind::Script, &doc, &definitions);
    assert!(!Arc::ptr_eq(&initial, &renamed));
    assert!(
        renamed.iter().any(|(id, label)| {
            id == "SCRIPT_A" && label == "Renamed script · SCRIPT_A · Map"
        })
    );
    assert!(
        renamed
            .iter()
            .any(|(id, label)| { id == "SCRIPT_B" && label == "Shared name · SCRIPT_B · Map" })
    );
    doc.commit("rename script");
    doc.undo();
    assert_eq!(references(&ctx, Kind::Script, &doc, &definitions), initial);
    doc.redo();
    assert_eq!(references(&ctx, Kind::Script, &doc, &definitions), renamed);
}

#[test]
fn fixed_reference_labels_keep_source_ids_and_read_only_data() {
    let mut doc = document();
    let mut definitions = mission::ExternalDefinitions {
        source: "aimd.ini".into(),
        ..Default::default()
    };
    definitions.teams.insert("FIXED_TEAM".into());
    definitions.scripts.insert("FIXED_SCRIPT".into());
    definitions.scripts.insert("OVERRIDE".into());
    definitions.task_forces.insert("FIXED_TASK".into());
    definitions
        .ai_triggers
        .extend(["FIXED_AI".into(), "MISSING_AI".into()]);
    definitions.ai_trigger_rows.insert(
        "fixed_ai".into(),
        "Fixed attack,FIXED_TEAM,<all>,0,-1,<none>".into(),
    );
    // Unregistered map sections must not supply names for installation definitions.
    for id in ["FIXED_TEAM", "FIXED_SCRIPT", "FIXED_TASK"] {
        doc.set_ini(id, "Name", Some(b"Unrelated map name".to_vec()))
            .unwrap();
    }
    doc.set_ini("ScriptTypes", "0", Some(b"override".to_vec()))
        .unwrap();
    doc.set_ini("override", "Name", Some(b"Local override".to_vec()))
        .unwrap();
    let definitions = Arc::new(definitions);
    let original_definitions = format!("{definitions:?}");
    let bytes = doc.snapshot().bytes().unwrap();
    let revision = doc.edit_revision();
    let state = doc.state_id;
    let ctx = egui::Context::default();
    let _language = i18n::enter(i18n::Language::English);
    for (kind, id, label) in [
        (Kind::Team, "FIXED_TEAM", "FIXED_TEAM · aimd.ini"),
        (Kind::Script, "FIXED_SCRIPT", "FIXED_SCRIPT · aimd.ini"),
        (Kind::TaskForce, "FIXED_TASK", "FIXED_TASK · aimd.ini"),
        (
            Kind::AiTrigger,
            "FIXED_AI",
            "Fixed attack · FIXED_AI · aimd.ini",
        ),
        (Kind::AiTrigger, "MISSING_AI", "MISSING_AI · aimd.ini"),
        (Kind::Script, "override", "Local override · override · Map"),
    ] {
        let choices = references(&ctx, kind, &doc, &definitions);
        assert!(
            choices
                .iter()
                .any(|(value, text)| value == id && text == label)
        );
        assert!(!choices.iter().any(|(value, _)| value == "OVERRIDE"));
    }
    let mut replacement = (*definitions).clone();
    replacement.ai_trigger_rows.insert(
        "fixed_ai".into(),
        "Updated attack,FIXED_TEAM,<all>,0,-1,<none>".into(),
    );
    let choices = references(&ctx, Kind::AiTrigger, &doc, &Arc::new(replacement));
    assert!(choices.iter().any(|(id, label)| {
        id == "FIXED_AI" && label == "Updated attack · FIXED_AI · aimd.ini"
    }));
    assert_eq!(format!("{definitions:?}"), original_definitions);
    assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
    assert_eq!(doc.edit_revision(), revision);
    assert_eq!(doc.state_id, state);
}

#[test]
#[ignore = "opt-in synthetic CPU performance audit; writes target/step5-caches.json"]
fn synthetic_candidate_and_occupancy_profile() {
    use ra2_map_document::{document::Baseline, new_map::NewMapOptions};
    use ra2_map_scene::placement;
    use std::{collections::BTreeSet, hint::black_box, time::Instant};
    let mut reports = Vec::new();
    for count in [1000, 3000] {
        let mut scene = crate::test_support::terrain_scene();
        Arc::make_mut(&mut scene.catalog).object_types.insert(
            "Units".into(),
            (0..count).map(|index| format!("TYPE{index}")).collect(),
        );
        let mut bytes = NewMapOptions {
            width: 40,
            height: 40,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        bytes.extend_from_slice(b"\r\n[Units]\r\n");
        for index in 0..count {
            bytes.extend_from_slice(
                format!("{index}=Neutral,HTNK,256,20,20,0,Guard,None,0,-1,0,-1,1,1\r\n").as_bytes(),
            );
        }
        let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
        let doc = MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap());
        let proposed = doc
            .record_iter()
            .find(|(_, record)| record.section == "Units")
            .unwrap()
            .1
            .moved([22, 20])
            .unwrap();
        let ignored = BTreeSet::new();
        let terrain = BTreeMap::new();
        let ctx = egui::Context::default();
        let occupancy = placement::Occupancy::new(&doc, &scene, &ignored);
        black_box(get(&ctx, ParameterKind::Type(""), &doc, &scene));
        let measure = |mut operation: Box<dyn FnMut() + '_>| {
            let mut samples = Vec::new();
            for _ in 0..7 {
                let started = Instant::now();
                for _ in 0..20 {
                    operation();
                }
                samples.push(started.elapsed().as_secs_f64() * 1000. / 20.);
            }
            samples.sort_by(f64::total_cmp);
            samples[3]
        };
        let candidates_rebuilt_ms = measure(Box::new(|| {
            black_box(Cache::default().get(
                Family::Type(""),
                &doc,
                &scene.catalog,
                &scene.mission_definitions,
            ));
        }));
        let candidates_cached_ms = measure(Box::new(|| {
            black_box(get(&ctx, ParameterKind::Type(""), &doc, &scene));
        }));
        let occupancy_rebuilt_ms = measure(Box::new(|| {
            placement::validate(
                &doc,
                &scene,
                std::slice::from_ref(&proposed),
                &ignored,
                false,
                &terrain,
            )
            .unwrap();
        }));
        let occupancy_cached_ms = measure(Box::new(|| {
            occupancy
                .validate(
                    &doc,
                    &scene,
                    std::slice::from_ref(&proposed),
                    false,
                    &terrain,
                )
                .unwrap();
        }));
        reports.push(serde_json::json!({"records_and_candidates": count, "candidates_rebuilt_ms": candidates_rebuilt_ms, "candidates_cached_ms": candidates_cached_ms, "occupancy_rebuilt_ms": occupancy_rebuilt_ms, "occupancy_cached_ms": occupancy_cached_ms}));
    }
    let report = serde_json::json!({"scope": "synthetic CPU candidate lookup and single-placement validation; setup and document writes excluded", "samples": 7, "operations_per_sample": 20, "reports": reports});
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/step5-caches.json");
    std::fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    println!("{report}");
}
