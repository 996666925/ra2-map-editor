use super::*;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[test]
fn double_bridges_replace_only_the_low_crossing_in_either_order_and_survive_history() {
    for axis in 0..2 {
        let (doc, scene) = crossing_setup(axis);
        let rotate = |[x, y]: Cell| if axis == 0 { [x, y] } else { [y, x] };
        let high_ends = (rotate([77, 67]), rotate([98, 67]));
        let low_ends = (rotate([86, 55]), rotate([86, 79]));
        let crossing = cliff_tools::rectangle(rotate([85, 67]), rotate([87, 67]));
        let clear = scene.catalog.raw_tiles[&(scene.palette.tile_ids.unwrap().clear as u16)];
        for high in [BridgeKind::HighConcrete, BridgeKind::HighWood] {
            let hp = plan(&doc, &scene, high_ends.0, high_ends.1, high).unwrap();
            for low in [BridgeKind::LowWood, BridgeKind::LowConcrete] {
                let lp = plan(&doc, &scene, low_ends.0, low_ends.1, low).unwrap();
                let mut results = Vec::new();
                for high_first in [false, true] {
                    let mut edited = doc.fork();
                    (if high_first { &hp } else { &lp })
                        .apply(&mut edited)
                        .unwrap();
                    edited.commit("first bridge");
                    let before = edited.snapshot().bytes().unwrap();
                    let (a, b, kind) = if high_first {
                        (low_ends.0, low_ends.1, low)
                    } else {
                        (high_ends.0, high_ends.1, high)
                    };
                    let p = plan(&edited, &scene, a, b, kind).unwrap();
                    let reverse = plan(&edited, &scene, b, a, kind).unwrap();
                    assert_eq!(p.edits, reverse.edits);
                    assert_eq!(p.overlays, reverse.overlays);
                    assert_eq!(edited.snapshot().bytes().unwrap(), before);
                    let changed: BTreeSet<_> = p
                        .edits
                        .keys()
                        .filter(|at| !hp.edits.contains_key(*at))
                        .copied()
                        .collect();
                    assert_eq!(changed, crossing);
                    p.apply(&mut edited).unwrap();
                    edited.commit("crossing bridge");
                    for (&at, &v) in &hp.edits {
                        assert_eq!(edited.terrain(at), Some(v), "keep complete heads");
                    }
                    for (&at, &v) in &hp.overlays {
                        assert_eq!(edited.overlay(at), v, "keep high anchors");
                    }
                    for (&at, &v) in &lp.overlays {
                        if crossing.contains(&at) {
                            assert_eq!(
                                edited.terrain(at),
                                Some(TerrainValue {
                                    tile: clear,
                                    sub: 0,
                                    level: 4,
                                    ice: 0
                                })
                            );
                            assert_eq!(
                                edited.overlay(at),
                                hp.overlays.get(&at).copied().unwrap_or((NO_OVERLAY_ID, 0))
                            );
                        } else {
                            assert_eq!(edited.overlay(at), v, "keep low bridge outside crossing");
                            assert_eq!(edited.terrain(at), doc.terrain(at));
                        }
                    }
                    let after = edited.snapshot().bytes().unwrap();
                    // Repainting either layer must keep the narrow crossing,
                    // including the existing high anchor in the low span.
                    for (start, end, repaint) in [
                        (high_ends.0, high_ends.1, high),
                        (low_ends.0, low_ends.1, low),
                    ] {
                        plan(&edited, &scene, start, end, repaint)
                            .unwrap()
                            .apply(&mut edited)
                            .unwrap();
                        assert_eq!(edited.snapshot().bytes().unwrap(), after);
                    }
                    let (source, _) = ra2_map_document::source::SourceMap::parse(
                        "crossing.map".into(),
                        "test".into(),
                        after.clone(),
                    )
                    .unwrap();
                    let reopened = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
                    for &at in &crossing {
                        assert_eq!(reopened.terrain(at), edited.terrain(at));
                        assert_eq!(reopened.overlay(at), edited.overlay(at));
                    }
                    edited.undo();
                    assert_eq!(edited.snapshot().bytes().unwrap(), before);
                    edited.redo();
                    assert_eq!(edited.snapshot().bytes().unwrap(), after);
                    results.push(after);
                }
                assert_eq!(
                    results[0], results[1],
                    "placement order must not change the result"
                );
            }
        }
    }
}

#[test]
fn double_bridge_crossings_still_reject_blockers_and_modified_overlay_ids() {
    let (mut doc, mut scene) = crossing_setup(0);
    plan(&doc, &scene, [86, 55], [86, 79], BridgeKind::LowWood)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("low bridge");
    assert!(plan(&doc, &scene, [86, 55], [86, 79], BridgeKind::LowConcrete).is_ok());
    let id = doc.overlay([86, 65]).0;
    let name = scene.catalog.overlays[usize::from(id)].clone();
    std::sync::Arc::make_mut(&mut scene.catalog).overlays[usize::from(id)] = "MOD_OVERLAY".into();
    assert!(plan(&doc, &scene, [77, 67], [98, 67], BridgeKind::HighWood).is_err());
    std::sync::Arc::make_mut(&mut scene.catalog).overlays[usize::from(id)] = name;
    doc.set(Target::Overlay([86, 65]), Some(Value::Overlay(1, 0)))
        .unwrap();
    let before = doc.snapshot().bytes().unwrap();
    assert!(plan(&doc, &scene, [77, 67], [98, 67], BridgeKind::HighWood).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    doc.cancel();
    doc.undo();
    plan(&doc, &scene, [77, 67], [98, 67], BridgeKind::HighWood)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("high bridge");
    assert!(plan(&doc, &scene, [77, 67], [98, 67], BridgeKind::HighConcrete).is_ok());
    // This cell has no high anchor, but is still in its structural row.
    doc.set(Target::Overlay([86, 65]), Some(Value::Overlay(1, 0)))
        .unwrap();
    let before = doc.snapshot().bytes().unwrap();
    assert!(plan(&doc, &scene, [86, 55], [86, 79], BridgeKind::LowWood).is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}

#[test]
fn multilayer_crossing_preserves_ground_other_deck_and_hut_ownership() {
    use ra2_map_document::bridge_layers::{Condition, Layers, Span};
    let (mut doc, scene) = setup();
    for (a, b) in [([60, 60], [79, 74]), ([94, 60], [108, 74])] {
        cliff_tools::plan(&doc, &scene, cliff_tools::rectangle(a, b), 4)
            .unwrap()
            .apply(&mut doc)
            .unwrap();
    }
    let upper = Span {
        wood: true,
        start: [86, 55],
        end: [86, 79],
        level: 12,
    };
    let upper_id = Layers::add(&mut doc, upper).unwrap();
    Layers::read(&doc)
        .unwrap()
        .bind(&mut doc, [89, 54], upper_id, false)
        .unwrap();
    doc.set(Target::Overlay([86, 67]), Some(Value::Overlay(27, 3)))
        .unwrap();
    doc.commit("upper");
    let before = doc.snapshot().bytes().unwrap();
    let (preview, transaction) = plan_layers(
        &doc,
        &scene,
        [94, 67],
        [80, 67],
        BridgeKind::HighConcrete,
        true,
        None,
    )
    .unwrap();
    assert_eq!(transaction.huts.len(), 2);
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    transaction.apply(&mut doc, &preview.plan).unwrap();
    doc.commit("lower bridge");
    assert_eq!(doc.overlay([86, 67]), (27, 3));
    let data = Layers::read(&doc).unwrap();
    assert_eq!(data.spans.len(), 2);
    let (&id, &span) = data.spans.iter().find(|(_, s)| s.level == 8).unwrap();
    assert_eq!(data.huts.len(), 3);
    assert_eq!(data.huts[&[89, 54]].id, upper_id);
    for (idx, hut) in transaction.huts.iter().enumerate() {
        let binding = &data.huts[&hut.cell().unwrap()];
        assert_eq!((binding.id, binding.far), (id, idx == 1));
    }
    assert!(erase_head(&doc, &scene, span.bank(false)).is_err());
    let after = doc.snapshot().bytes().unwrap();
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    doc.redo();
    assert_eq!(doc.snapshot().bytes().unwrap(), after);
    let row = 86 - span.start[0];
    data.set_condition(&mut doc, id, row, Condition::Missing)
        .unwrap();
    data.set_condition(&mut doc, upper_id, 12, Condition::Damaged)
        .unwrap();
    doc.commit("gap");
    let (source, _) = ra2_map_document::source::SourceMap::parse(
        "layers.map".into(),
        "test".into(),
        doc.snapshot().bytes().unwrap(),
    )
    .unwrap();
    let mut reopened = MapDocument::new(source.edit_base.unwrap());
    let data = Layers::read(&reopened).unwrap();
    data.validate(&reopened).unwrap();
    assert_eq!(data.spans[&id], span);
    assert_eq!(data.condition(id, row), Condition::Missing);
    assert_eq!(
        data.art()
            .filter(|(p, ..)| *p == [86, 67])
            .collect::<Vec<_>>(),
        [([86, 67], 238, 15, 12)]
    );
    let hut = reopened
        .record_iter()
        .find(|(_, r)| r.type_id() == "CABHUT")
        .unwrap()
        .0;
    let mut moved = reopened.record(hut).unwrap().clone();
    let old = moved.cell().unwrap();
    let new = [old[0], old[1] + 1];
    let mut fields = moved.fields();
    fields[4] = new[1].to_string();
    moved.value = fields.join(",").into_bytes();
    reopened
        .set(Target::Record(hut), Some(Value::Record(moved)))
        .unwrap();
    let bindings = Layers::read(&reopened).unwrap().huts;
    assert!(!bindings.contains_key(&old));
    assert_eq!(bindings[&new].id, id);
    reopened.set(Target::Record(hut), None).unwrap();
    assert!(!Layers::read(&reopened).unwrap().huts.contains_key(&new));
    data.remove(&mut reopened, id).unwrap();
    let other = Layers::read(&reopened).unwrap();
    assert_eq!(other.spans.len(), 1);
    assert_eq!(other.huts.len(), 1);
    assert_eq!(other.condition(upper_id, 12), Condition::Damaged);
    assert_eq!(reopened.overlay([86, 67]), (27, 3));
}

#[test]
fn multilayer_reserves_broken_lanes_and_rejects_native_or_low_clearance() {
    use ra2_map_document::bridge_layers::{Condition, Layers, Span};
    let (mut doc, _scene) = setup();
    let low = Span {
        wood: false,
        start: [72, 67],
        end: [96, 67],
        level: 8,
    };
    let id = Layers::add(&mut doc, low).unwrap();
    Layers::read(&doc)
        .unwrap()
        .set_condition(&mut doc, id, 14, Condition::Missing)
        .unwrap();
    let upper = Span {
        wood: true,
        start: [86, 55],
        end: [86, 79],
        level: 11,
    };
    let mut invalid = doc.fork();
    Layers::add(&mut invalid, upper).unwrap();
    assert!(Layers::read(&invalid).unwrap().validate(&invalid).is_err());
    assert!(invalid.snapshot().bytes().is_err());
    Layers::add(&mut doc, Span { level: 12, ..upper }).unwrap();
    let layers = Layers::read(&doc).unwrap();
    layers.validate(&doc).unwrap();
    for (at, overlay) in [([86, 67], 24), ([86, 67], 74), ([75, 70], 24)] {
        let mut scratch = doc.fork();
        scratch
            .set(Target::Overlay(at), Some(Value::Overlay(overlay, 0)))
            .unwrap();
        assert!(layers.validate(&scratch).is_err());
        assert!(scratch.snapshot().bytes().is_err());
    }
}

#[test]
fn multilayer_huts_do_not_take_over_existing_retail_huts() {
    let (mut doc, scene) = setup();
    for (a, b) in [([60, 60], [79, 74]), ([94, 60], [108, 74])] {
        cliff_tools::plan(&doc, &scene, cliff_tools::rectangle(a, b), 4)
            .unwrap()
            .apply(&mut doc)
            .unwrap();
    }
    let (a, b, kind) = ([80, 67], [94, 67], BridgeKind::HighConcrete);
    let retail = repair_hut_records(&doc, &scene, a, b, kind).unwrap();
    doc.insert_records(retail.clone()).unwrap();
    doc.commit("existing repair huts");
    assert!(
        repair_hut_records(&doc, &scene, a, b, kind)
            .unwrap()
            .is_empty()
    );
    let (preview, transaction) = plan_layers(&doc, &scene, a, b, kind, true, None).unwrap();
    transaction.apply(&mut doc, &preview.plan).unwrap();
    let layers = Layers::read(&doc).unwrap();
    assert_eq!(layers.huts.len(), 2);
    for record in &retail {
        assert!(!layers.huts.contains_key(&record.cell().unwrap()));
    }
    // Conversely, rebuilding a native bridge must not count the hut bound
    // to a different VERA span as its own repair building.
    doc.commit("two new huts");
    doc.undo();
    let upper = ra2_map_document::bridge_layers::Span {
        wood: true,
        start: [72, 53],
        end: [72, 60],
        level: 12,
    };
    let id = Layers::add(&mut doc, upper).unwrap();
    Layers::read(&doc)
        .unwrap()
        .bind(&mut doc, retail[0].cell().unwrap(), id, true)
        .unwrap();
    assert_eq!(
        repair_hut_records(&doc, &scene, a, b, kind).unwrap().len(),
        1
    );
}
