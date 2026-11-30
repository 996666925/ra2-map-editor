use super::*;

#[test]
fn bulk_records_allocate_like_single_insert_and_roll_back_duplicate_trees() {
    let mut source = document();
    let a = source
        .add_record("Units", [2, 2], "Neutral", "HTNK")
        .unwrap();
    let b = source
        .add_record("Terrain", [3, 2], "Neutral", "TREE01")
        .unwrap();
    let records = vec![
        source.record(a).unwrap().clone(),
        source.record(b).unwrap().clone(),
    ];
    let mut bulk = document();
    let mut single = document();
    let ids = bulk.insert_records(records.clone()).unwrap();
    for (r, id) in records.into_iter().zip(ids) {
        let single_id = single.insert_record(r).unwrap();
        assert_eq!(single.record(single_id), bulk.record(id));
    }
    let before = bulk.snapshot().bytes().unwrap();
    let unit = source.record(a).unwrap().clone();
    let tree = source.record(b).unwrap().clone();
    assert!(bulk.insert_records(vec![unit, tree]).is_err());
    assert_eq!(bulk.snapshot().bytes().unwrap(), before);
}

#[test]
fn borrowed_records_merge_pending_updates_and_deletions_in_id_order() {
    let mut doc = document();
    let original = doc.base.records.clone();
    let old = *original
        .iter()
        .find(|(_, record)| record.section == "Infantry")
        .unwrap()
        .0;
    assert!(std::ptr::eq(
        doc.record(old).unwrap(),
        &doc.base.records[&old]
    ));
    let moved = original[&old].moved([3, 2]).unwrap();
    doc.set(Target::Record(old), Some(Value::Record(moved.clone())))
        .unwrap();
    let new = doc.add_record("Units", [2, 2], "Neutral", "HTNK").unwrap();
    let mut expected = original.clone();
    expected.insert(old, moved);
    expected.insert(new, doc.record(new).unwrap().clone());
    let verify = |doc: &MapDocument, expected: &BTreeMap<u64, Record>| {
        assert_eq!(
            doc.record_iter().collect::<Vec<_>>(),
            expected
                .iter()
                .map(|(&id, record)| (id, record))
                .collect::<Vec<_>>()
        );
        for (&id, record) in expected {
            assert_eq!(doc.record(id), Some(record));
        }
    };
    verify(&doc, &expected);
    doc.set(Target::Record(old), None).unwrap();
    expected.remove(&old);
    verify(&doc, &expected);
    assert!(doc.record(old).is_none());
    doc.commit("record changes");
    assert!(doc.undo());
    verify(&doc, &original);
    assert!(doc.redo());
    verify(&doc, &expected);
    doc.set(Target::Record(new), None).unwrap();
    doc.cancel();
    verify(&doc, &expected);
}

#[test]
fn added_records_use_the_smallest_section_local_key_and_preserve_legacy_spellings() {
    for section in ["Units", "Structures", "Infantry", "Aircraft", "Smudge"] {
        let mut doc = numbered_document(
            section,
            &["0", "2", "01", "+1", "3legacy", "999999999999999999999999"],
        );
        let before = doc.snapshot().bytes().unwrap();
        let original_records = doc.records();
        let other_section = if section == "Units" {
            "Aircraft"
        } else {
            "Units"
        };
        for _ in 0..2 {
            doc.add_record(other_section, [2, 2], "Neutral", "HTNK")
                .unwrap();
        }
        let state = doc.state_id;
        let first = doc.add_record(section, [2, 2], "Neutral", "HTNK").unwrap();
        let second = doc.add_record(section, [3, 2], "Neutral", "HTNK").unwrap();
        let current = doc.records();
        assert_eq!(current[&first].key, "1", "{section}");
        assert_eq!(current[&second].key, "3", "{section}");
        assert_eq!(
            doc.state_id, state,
            "pending records must reserve their keys"
        );
        for (id, original) in &original_records {
            assert_eq!(&current[id], original);
        }
        doc.cancel();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
    let mut doc = numbered_document("Units", &["00", "+0", "legacy"]);
    let id = doc.add_record("Units", [2, 2], "Neutral", "HTNK").unwrap();
    assert_eq!(doc.records()[&id].key, "0");
}

#[test]
fn record_key_allocation_tracks_deletion_cancel_undo_redo_and_reopen() {
    let mut doc = numbered_document("Units", &["0", "1", "2", "4"]);
    let before = doc.snapshot().bytes().unwrap();
    let deleted = doc
        .records()
        .into_iter()
        .find(|(_, r)| r.section == "Units" && r.key == "1")
        .unwrap()
        .0;
    doc.set(Target::Record(deleted), None).unwrap();
    let replacement = doc.add_record("Units", [2, 2], "Neutral", "MTNK").unwrap();
    let next = doc.add_record("Units", [3, 2], "Neutral", "HTNK").unwrap();
    assert_eq!(doc.records()[&replacement].key, "1");
    assert_eq!(doc.records()[&next].key, "3");
    assert!(doc.commit("replace and add"));
    let after = doc.snapshot().bytes().unwrap();
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert!(doc.redo());
    assert_eq!(doc.snapshot().bytes().unwrap(), after);

    let id = doc.add_record("Units", [2, 3], "Neutral", "HTNK").unwrap();
    assert_eq!(doc.records()[&id].key, "5");
    doc.cancel();
    assert_eq!(doc.snapshot().bytes().unwrap(), after);
    let map = map_file::load_from_bytes(after.clone()).unwrap();
    let mut reopened = MapDocument::new(Baseline::parse(after.into(), &map).unwrap());
    let id = reopened
        .add_record("Units", [2, 3], "Neutral", "HTNK")
        .unwrap();
    assert_eq!(reopened.records()[&id].key, "5");

    doc.set(Target::Record(replacement), None).unwrap();
    assert!(doc.commit("delete"));
    assert!(doc.undo());
    let id = doc.add_record("Units", [2, 3], "Neutral", "HTNK").unwrap();
    assert_eq!(doc.records()[&id].key, "5");
    doc.cancel();
    assert!(doc.redo());
    let id = doc.add_record("Units", [2, 3], "Neutral", "HTNK").unwrap();
    assert_eq!(doc.records()[&id].key, "1");
}

#[test]
fn record_key_allocation_tracks_pending_checkpoints_and_failed_atomic_edits() {
    let mut doc = numbered_document("Units", &["0", "2"]);
    let prefix = doc.add_record("Units", [2, 2], "Neutral", "HTNK").unwrap();
    assert_eq!(doc.records()[&prefix].key, "1");
    let checkpoint = doc.edit_checkpoint();
    let suffix = doc.add_record("Units", [3, 2], "Neutral", "HTNK").unwrap();
    assert_eq!(doc.records()[&suffix].key, "3");
    doc.restore_edit(&checkpoint).unwrap();
    let result: anyhow::Result<()> = doc.atomic(|doc| {
        let id = doc.add_record("Units", [3, 2], "Neutral", "HTNK")?;
        assert_eq!(doc.records()[&id].key, "3");
        anyhow::bail!("roll back this placement")
    });
    assert!(result.is_err());
    let id = doc.add_record("Units", [3, 2], "Neutral", "HTNK").unwrap();
    assert_eq!(id, suffix);
    assert_eq!(doc.records()[&id].key, "3");
    assert_eq!(doc.records()[&prefix].key, "1");
}

#[test]
fn edit_checkpoint_preserves_pending_prefix_record_ids_and_history() {
    let mut doc = document();
    let original = doc.snapshot().bytes().unwrap();
    doc.set(Target::Overlay([2, 2]), Some(Value::Overlay(1, 2)))
        .unwrap();
    let checkpoint = doc.edit_checkpoint();
    let prefix = doc.snapshot().bytes().unwrap();
    let id = doc.add_record("Units", [2, 2], "Neutral", "HTNK").unwrap();
    doc.set(Target::Overlay([2, 2]), Some(Value::Overlay(3, 4)))
        .unwrap();
    doc.restore_edit(&checkpoint).unwrap();
    assert_eq!(doc.snapshot().bytes().unwrap(), prefix);
    assert!(doc.undo_name().is_none());
    assert_eq!(
        doc.add_record("Units", [2, 2], "Neutral", "HTNK").unwrap(),
        id
    );
    let after = doc.snapshot().bytes().unwrap();
    doc.commit("whole brush");
    assert!(doc.restore_edit(&checkpoint).is_err());
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), original);
    assert!(doc.restore_edit(&checkpoint).is_err());
    doc.redo();
    assert_eq!(doc.snapshot().bytes().unwrap(), after);
    let mut other = document();
    assert!(other.restore_edit(&checkpoint).is_err());
}

#[test]
fn moving_and_deleting_records_preserve_extra_fields_and_duplicate_undo() {
    let mut doc = document();
    let id = *doc
        .records()
        .iter()
        .find(|(_, r)| r.section == "Infantry")
        .unwrap()
        .0;
    let record = doc.records()[&id].clone();
    doc.set(
        Target::Record(id),
        Some(Value::Record(record.moved([3, 2]).unwrap())),
    )
    .unwrap();
    doc.commit("move");
    let bytes = doc.snapshot().bytes().unwrap();
    assert!(
        bytes
            .windows(b"\xD6\xD0 ; keep".len())
            .any(|w| w == b"\xD6\xD0 ; keep")
    );
    let map = map_file::load_from_bytes(bytes).unwrap();
    assert_eq!(map.entities.iter().filter(|e| e.type_id == "E1").count(), 1);
    doc.set(Target::Record(id), None).unwrap();
    doc.commit("delete");
    let bytes = doc.snapshot().bytes().unwrap();
    assert!(!bytes.windows(6).any(|w| w == b"SHADOW"));
    doc.undo();
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), fixture());
    doc.waypoint(0, [3, 2]).unwrap();
    doc.add_record("Structures", [2, 2], "Neutral", "GAPOWR")
        .unwrap();
    let last = crate::mission::schema::MAX_WAYPOINT_INDEX;
    doc.waypoint(last, [3, 4]).unwrap();
    doc.commit("placements");
    let map = map_file::load_from_bytes(doc.snapshot().bytes().unwrap()).unwrap();
    assert_eq!((map.waypoints[&0].rx, map.waypoints[&0].ry), (3, 2));
    assert!(map.entities.iter().any(|e| e.type_id == "GAPOWR"));
    assert_eq!((map.waypoints[&last].rx, map.waypoints[&last].ry), (3, 4));
    assert!(doc.waypoint(last + 1, [2, 2]).is_err());
    assert!(
        doc.add_record("Structures", [511, 511], "Neutral", "GAPOWR")
            .is_err()
    );
    assert!(
        doc.set(Target::Terrain([2, 2]), Some(Value::Overlay(1, 1)))
            .is_err()
    );
}
