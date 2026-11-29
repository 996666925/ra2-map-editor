use crate::{
    document::*,
    raw_ini::{PackedCodec, RawIni, lcw_encode, pack_lines},
};
use std::{collections::BTreeMap, sync::Arc};
use vera20k_core::{
    map::map_file,
    util::{base64::base64_decode, lcw, lzo},
};

use crate::test_support::{document, fixture};

#[test]
fn prepared_replacement_rejects_stale_results_and_preserves_atomic_history() {
    let mut doc = document();
    let original = doc.snapshot().bytes().unwrap();
    let mut bytes = original.clone();
    bytes.extend_from_slice(b"\r\n[Custom]\r\nX=changed\r\n");
    let stale =
        PreparedReplacement::prepare(doc.snapshot(), doc.edit_revision(), bytes.clone()).unwrap();
    doc.set_ini("Custom", "X", Some(b"newer".to_vec())).unwrap();
    doc.commit("newer");
    let edited = doc.snapshot().bytes().unwrap();
    assert!(doc.replace_prepared(stale, "stale").is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), edited);
    let ready =
        PreparedReplacement::prepare(doc.snapshot(), doc.edit_revision(), bytes.clone()).unwrap();
    assert!(doc.replace_prepared(ready, "prepared").unwrap());
    assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), edited);
    assert!(doc.redo());
    assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
}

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
fn resource_selected_ares_dialect_survives_edits_history_and_structural_replacement() {
    let mut bytes = crate::new_map::NewMapOptions {
        title: "First".into(),
        ..Default::default()
    }
    .bytes()
    .unwrap();
    bytes.extend_from_slice(b"\n[Custom]\nX=first\nX=last\n[Units]\n0=Neutral,FIRST,256,20,20,0,Guard\n0=Neutral,LAST,256,20,20,0,Guard\n");
    let text = String::from_utf8(bytes).unwrap();
    let text = text.replace("Name=First", "Name=First\nName=Last");
    let bytes = text.into_bytes();
    let (source, map) = crate::source::SourceMap::parse_with_ares(
        "ares.map".into(),
        "test".into(),
        bytes.clone(),
        true,
    )
    .unwrap();
    assert_eq!(source.title, "Last");
    assert_eq!(map.basic.name.as_deref(), Some("Last"));
    let mut doc = crate::document::MapDocument::new(source.edit_base.unwrap());
    assert!(doc.base.reads_ares);
    assert_eq!(
        doc.records()
            .values()
            .find(|r| r.section == "Units")
            .unwrap()
            .fields()[1],
        "LAST"
    );
    assert_eq!(doc.ini_text("Custom", "X"), "last");
    doc.set_ini("Custom", "X", Some(b"edited".to_vec()))
        .unwrap();
    doc.commit("edit effective duplicate");
    let saved = doc.snapshot().bytes().unwrap();
    let (_, read) = crate::source::SourceMap::parse_with_ares(
        "saved.map".into(),
        "test".into(),
        saved.clone(),
        true,
    )
    .unwrap();
    assert_eq!(
        read.ini.section_or_empty("Custom").read_string("X", "", 64),
        "edited"
    );
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
    assert!(doc.redo());
    assert_eq!(doc.snapshot().bytes().unwrap(), saved);
    doc.replace_bytes(bytes, "structural replacement").unwrap();
    assert!(doc.base.reads_ares);
    assert_eq!(doc.ini_text("Custom", "X"), "last");
    doc.set_ini("Custom", "X", Some(Vec::new())).unwrap();
    assert!(doc.ini_value("Custom", "X").is_none());
    assert!(
        doc.snapshot()
            .bytes()
            .unwrap()
            .windows(b"X=first".len())
            .all(|w| w != b"X=first")
    );

    for syntax in [
        b"[Custom]\n+=item\n".as_slice(),
        b"[Base]\nX=1\n[Child]:[Base]\n",
    ] {
        let mut bytes = crate::new_map::NewMapOptions::default().bytes().unwrap();
        bytes.extend_from_slice(syntax);
        let (source, _) = crate::source::SourceMap::parse_with_ares(
            "inherited.map".into(),
            "test".into(),
            bytes.clone(),
            true,
        )
        .unwrap();
        assert!(source.edit_base.is_err());
        assert_eq!(source.bytes(), bytes);
    }
}

#[test]
fn ares_source_keeps_effective_names_and_preserves_uneditable_syntax_for_export() {
    let bytes = crate::new_map::NewMapOptions {
        title: "First".into(),
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let bytes = String::from_utf8(bytes)
        .unwrap()
        .replace("Name=First", "Name=First\r\nName=Last")
        .into_bytes();
    let (source, map) =
        crate::source::SourceMap::parse_with_ares("names.map".into(), "test".into(), bytes, true)
            .unwrap();
    assert_eq!(source.title, map.basic.name.unwrap());
    for syntax in [
        b"[Custom]\n+=item\n".as_slice(),
        b"[Base]\nX=1\n[Child]:[Base]\n".as_slice(),
        b"[Base]\nX=1\n[Child] : [Base]\n".as_slice(),
    ] {
        let mut bytes = crate::new_map::NewMapOptions::default().bytes().unwrap();
        bytes.extend_from_slice(syntax);
        let (source, _) = crate::source::SourceMap::parse_with_ares(
            "syntax.map".into(),
            "test".into(),
            bytes.clone(),
            true,
        )
        .unwrap();
        assert!(source.edit_base.is_err());
        assert_eq!(source.bytes(), bytes);
    }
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
fn edit_revision_invalidates_pending_and_restored_states_without_rewinding() {
    let mut doc = document();
    let initial = doc.edit_revision();
    let state = doc.state_id;
    doc.set_ini("Events", "T", Some(b"1,13,0,2".to_vec()))
        .unwrap();
    assert_eq!(doc.state_id, state);
    assert!(doc.edit_revision() > initial);
    let first = doc.edit_revision();
    doc.set_ini("Events", "T", Some(b"1,13,0,2".to_vec()))
        .unwrap();
    assert_eq!(
        doc.edit_revision(),
        first,
        "no-op edits keep cached candidates"
    );
    let checkpoint = doc.edit_checkpoint();
    doc.set_ini("Events", "T", Some(b"1,13,0,3".to_vec()))
        .unwrap();
    let changed = doc.edit_revision();
    doc.restore_edit(&checkpoint).unwrap();
    assert!(doc.edit_revision() > changed);
    let restored = doc.edit_revision();
    let result: anyhow::Result<()> = doc.atomic(|doc| {
        doc.set_ini("Events", "T", Some(b"1,13,0,4".to_vec()))?;
        anyhow::bail!("rollback")
    });
    assert!(result.is_err());
    assert!(doc.edit_revision() > restored);
    assert_eq!(doc.ini_text("Events", "T"), "1,13,0,2");
    doc.commit("event");
    let committed = doc.edit_revision();
    doc.undo();
    assert!(doc.edit_revision() > committed);
    let undone = doc.edit_revision();
    doc.redo();
    assert!(doc.edit_revision() > undone);
    let before = doc.edit_revision();
    doc.set_ini("Events", "T", Some(b"1,13,0,5".to_vec()))
        .unwrap();
    doc.cancel();
    assert!(doc.edit_revision() > before);
    let fork = doc.fork();
    assert_ne!(fork.id, doc.id);
    assert_eq!(fork.ini_text("Events", "T"), doc.ini_text("Events", "T"));
    let before = doc.edit_revision();
    let mut replacement = doc.snapshot().bytes().unwrap();
    replacement.extend_from_slice(b"\r\n[EditorGlobalNames]\r\n0=changed\r\n");
    doc.replace_bytes(replacement, "structural").unwrap();
    assert!(doc.edit_revision() > before);
    let before = doc.edit_revision();
    doc.undo();
    assert!(doc.edit_revision() > before);
}

#[test]
fn snapshot_target_differences_follow_ini_edits_and_history() {
    let mut doc = document();
    let original = doc.snapshot();
    let target = doc.ini_entries("Unknown")[0].0.clone();
    doc.set(target.clone(), Some(Value::Ini(b"changed".to_vec())))
        .unwrap();
    doc.set_ini("Events", "TRIGGER", Some(b"1,13,0,2".to_vec()))
        .unwrap();
    let pending: Vec<_> = doc.pending_targets().cloned().collect();
    assert_eq!(pending.len(), 2);
    assert!(doc.commit("INI edit"));
    let after = doc.snapshot();
    let changes: Vec<_> = after.changed_targets_since(&original).unwrap().collect();
    assert_eq!(changes.len(), 2);
    assert_eq!(after.ini_target(&target), Some(("Unknown", "A")));
    assert!(
        changes
            .iter()
            .any(|target| after.ini_target(target) == Some(("Events", "TRIGGER")))
    );
    assert_eq!(
        doc.history_targets(false).cloned().collect::<Vec<_>>(),
        pending
    );
    assert!(doc.undo());
    assert_eq!(
        doc.snapshot()
            .changed_targets_since(&after)
            .unwrap()
            .count(),
        2
    );
    assert_eq!(
        doc.history_targets(true).cloned().collect::<Vec<_>>(),
        pending
    );
    assert!(doc.redo());
    assert_eq!(
        doc.snapshot()
            .changed_targets_since(&after)
            .unwrap()
            .count(),
        0
    );
    let map = map_file::load_from_bytes(after.bytes().unwrap()).unwrap();
    let reopened = MapDocument::new(Baseline::parse(after.bytes().unwrap().into(), &map).unwrap());
    assert!(reopened.snapshot().changed_targets_since(&after).is_none());
}

fn numbered_document(section: &str, keys: &[&str]) -> MapDocument {
    let mut bytes = fixture();
    bytes.extend_from_slice(format!("\r\n[{section}]\r\n").as_bytes());
    let value = if section == "Smudge" {
        "CR1,2,2,0"
    } else {
        "Neutral,HTNK,256,2,2,0,Guard,None,0,-1,0,-1,1,1"
    };
    for key in keys {
        bytes.extend_from_slice(format!("{key}={value}\r\n").as_bytes());
    }
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap())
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
fn scratch_fork_preserves_pending_state_without_copying_history() {
    let mut doc = document();
    doc.set(Target::Overlay([2, 2]), Some(Value::Overlay(1, 2)))
        .unwrap();
    let before = doc.snapshot().bytes().unwrap();
    let mut scratch = doc.fork();
    assert_ne!(scratch.id, doc.id);
    assert_eq!(scratch.snapshot().bytes().unwrap(), before);
    scratch
        .set(Target::Overlay([2, 2]), Some(Value::Overlay(2, 3)))
        .unwrap();
    scratch.commit("scratch");
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    doc.commit("original");
    doc.undo();
    assert_eq!(doc.overlay([2, 2]), (255, 0));
}
#[test]
fn terrain_objects_smudges_and_overlays_move_save_reopen_and_undo() {
    let bytes = crate::new_map::NewMapOptions {
        width: 40,
        height: 40,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut doc = MapDocument::new(Baseline::parse(Arc::from(bytes.clone()), &map).unwrap());
    let tree = doc
        .add_record("Terrain", [30, 30], "Neutral", "TREE01")
        .unwrap();
    let mark = doc
        .add_record("Smudge", [31, 30], "Neutral", "CR1")
        .unwrap();
    doc.set(Target::Overlay([32, 30]), Some(Value::Overlay(0, 3)))
        .unwrap();
    doc.commit("environment objects");
    let records = doc.records();
    assert_eq!(records[&tree].key, "30030");
    assert_eq!(records[&mark].value, b"CR1,31,30,0");
    doc.set(
        Target::Record(tree),
        Some(Value::Record(records[&tree].moved([30, 31]).unwrap())),
    )
    .unwrap();
    doc.set(
        Target::Record(mark),
        Some(Value::Record(records[&mark].moved([31, 31]).unwrap())),
    )
    .unwrap();
    doc.commit("move");
    let saved = doc.snapshot().bytes().unwrap();
    let parsed = map_file::load_from_bytes(saved.clone()).unwrap();
    assert_eq!(parsed.terrain_objects.len(), 1);
    assert_eq!(
        (parsed.terrain_objects[0].rx, parsed.terrain_objects[0].ry),
        (30, 31)
    );
    assert_eq!(parsed.smudges.len(), 1);
    assert_eq!((parsed.smudges[0].rx, parsed.smudges[0].ry), (31, 31));
    let reopened = MapDocument::new(Baseline::parse(Arc::from(saved.clone()), &parsed).unwrap());
    assert_eq!(reopened.overlay([32, 30]), (0, 3));
    assert_eq!(reopened.snapshot().bytes().unwrap(), saved);
    doc.set(Target::Record(tree), None).unwrap();
    doc.commit("delete");
    assert!(
        map_file::load_from_bytes(doc.snapshot().bytes().unwrap())
            .unwrap()
            .terrain_objects
            .is_empty()
    );
    assert!(doc.undo());
    assert!(doc.undo());
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
}

#[test]
fn moving_original_coordinate_key_removes_shadow_duplicates_and_preserves_old_radix() {
    for (format, key) in [(4, 30030), (3, 3870)] {
        let bytes = crate::new_map::NewMapOptions {
            width: 40,
            height: 40,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let text = String::from_utf8(bytes)
            .unwrap()
            .replace("NewINIFormat=4", &format!("NewINIFormat={format}"));
        let bytes = format!("{text}[Terrain]\r\n{key}=TREE01\r\n{key}=TREE02\r\n").into_bytes();
        let map = map_file::load_from_bytes(bytes.clone()).unwrap();
        let mut doc = MapDocument::new(Baseline::parse(Arc::from(bytes.clone()), &map).unwrap());
        let (id, record) = doc
            .records()
            .into_iter()
            .find(|(_, r)| r.section == "Terrain")
            .unwrap();
        assert_eq!(record.cell(), Some([30, 30]));
        let obstacle = doc
            .add_record("Terrain", [31, 31], "Neutral", "TREE03")
            .unwrap();
        assert!(
            doc.set(
                Target::Record(id),
                Some(Value::Record(record.moved([31, 31]).unwrap()))
            )
            .is_err()
        );
        doc.set(Target::Record(obstacle), None).unwrap();
        doc.set(
            Target::Record(id),
            Some(Value::Record(record.moved([30, 31]).unwrap())),
        )
        .unwrap();
        doc.commit("move original");
        let saved = doc.snapshot().bytes().unwrap();
        let parsed = map_file::load_from_bytes(saved).unwrap();
        assert_eq!(parsed.terrain_objects.len(), 1);
        assert_eq!(
            (parsed.terrain_objects[0].rx, parsed.terrain_objects[0].ry),
            (30, 31)
        );
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
    }
}
#[test]
fn native_packed_reader_stops_on_short_frame_without_rejecting_prior_blocks() {
    let payload = vec![1, 2, 3, 4, 5, 6, 7];
    let mut packed = lzo::compress_chunks(&payload, 8192);
    packed.extend_from_slice(&[3, 0]); // incomplete next frame header
    let mut bytes = b"[IsoMapPack5]\r\n".to_vec();
    bytes.extend_from_slice(&pack_lines(&packed, b"\r\n"));
    let raw = RawIni::parse(Arc::from(bytes)).unwrap();

    assert_eq!(
        raw.packed_native("IsoMapPack5", 1024, PackedCodec::Lzo)
            .unwrap(),
        payload
    );
}

#[test]
fn native_terrain_visit_stops_at_sentinel_before_a_malformed_later_frame() {
    let mut payload = Vec::new();
    payload.extend_from_slice(&1i16.to_le_bytes());
    payload.extend_from_slice(&2u16.to_le_bytes());
    payload.extend_from_slice(&[9; 7]);
    payload.extend_from_slice(&[0; 4]);
    let mut packed = lzo::compress_chunks(&payload, 8192);
    packed.extend_from_slice(&[5, 0, 1, 0, 0]); // truncated frame payload
    let mut bytes = b"[IsoMapPack5]\n".to_vec();
    bytes.extend_from_slice(&pack_lines(&packed, b"\n"));
    let raw = RawIni::parse(Arc::from(bytes)).unwrap();
    let mut visited = Vec::new();

    raw.visit_packed_blocks("IsoMapPack5", 1024, PackedCodec::Lzo, |block| {
        visited.extend_from_slice(block);
        Ok(false)
    })
    .unwrap();
    assert_eq!(visited, payload);
}

#[test]
fn native_lcw_reader_truncates_a_final_block_to_the_remaining_grid_budget() {
    let payload = vec![7; 10];
    let mut bytes = b"[OverlayPack]\n".to_vec();
    bytes.extend_from_slice(&pack_lines(&lcw::compress_chunks(&payload, 8192), b"\n"));
    let raw = RawIni::parse(Arc::from(bytes)).unwrap();

    assert_eq!(
        raw.packed_native("OverlayPack", 4, PackedCodec::Lcw)
            .unwrap(),
        vec![7; 4]
    );
}

#[test]
fn baseline_uses_native_packed_stops_and_preserves_short_overlay_values() {
    let raw = RawIni::parse(Arc::from(fixture())).unwrap();
    let mut terrain = Vec::new();
    terrain.extend_from_slice(&2i16.to_le_bytes());
    terrain.extend_from_slice(&2i16.to_le_bytes());
    terrain.extend_from_slice(&17i32.to_le_bytes());
    terrain.extend_from_slice(&[1, 3, 7]);
    terrain.extend_from_slice(&[0; 4]);
    let mut terrain_pack = lzo::compress_chunks(&terrain, 8192);
    terrain_pack.extend_from_slice(&[5, 0, 1, 0, 0]); // truncated frame after the sentinel

    let overlay_pack = lcw::compress_chunks(&[7, 9], 8192);
    let packed = BTreeMap::from([
        ("IsoMapPack5".into(), pack_lines(&terrain_pack, b"\r\n")),
        ("OverlayPack".into(), pack_lines(&overlay_pack, b"\r\n")),
        (
            "OverlayDataPack".into(),
            pack_lines(&lcw::compress_chunks(&[4], 8192), b"\r\n"),
        ),
    ]);
    let bytes = raw.patch(&Default::default(), &packed, &Default::default(), true);
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    let doc = MapDocument::new(Baseline::parse(Arc::from(bytes), &map).unwrap());

    assert_eq!(doc.terrain([2, 2]).unwrap().tile, 17);
    assert_eq!(doc.overlay([0, 0]), (7, 4));
    assert_eq!(doc.overlay([1, 0]), (9, 0));
    assert_eq!(doc.overlay([2, 0]), (255, 0));
}

#[test]
fn terrain_records_and_sentinel_crossing_packed_frames_survive_edits_and_resize() {
    use crate::map_settings::{Footprints, Options, plan};
    let original = crate::new_map::NewMapOptions {
        width: 40,
        height: 40,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let raw = RawIni::parse(Arc::from(original)).unwrap();
    let mut terrain = Vec::new();
    for x in [40i16, 41] {
        terrain.extend_from_slice(&x.to_le_bytes());
        terrain.extend_from_slice(&40i16.to_le_bytes());
        terrain.extend_from_slice(&17i32.to_le_bytes());
        terrain.extend_from_slice(&[1, 3, 7]);
    }
    terrain.extend_from_slice(&[0; 4]);
    // Split both eleven-byte records and the four-byte sentinel at every
    // interesting boundary, then ensure the malformed later frame is ignored.
    for chunk in [1, 2, 3, 4, 7, 10, 11, 12, 21, 22, 23, 24, 25, 26] {
        let mut packed = lzo::compress_chunks(&terrain, chunk);
        packed.extend_from_slice(&[5, 0, 1, 0, 0]);
        let packs = BTreeMap::from([("IsoMapPack5".into(), pack_lines(&packed, b"\r\n"))]);
        let bytes = raw.patch(&Default::default(), &packs, &Default::default(), true);
        let map = map_file::load_from_bytes(bytes.clone()).unwrap();
        let mut doc = MapDocument::new(Baseline::parse(Arc::from(bytes.clone()), &map).unwrap());
        let expected = TerrainValue {
            tile: 17,
            sub: 1,
            level: 3,
            ice: 7,
        };
        assert_eq!(doc.terrain([40, 40]), Some(expected), "chunk={chunk}");
        assert_eq!(doc.terrain([41, 40]), Some(expected), "chunk={chunk}");
        assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
        let edited = TerrainValue {
            level: 4,
            ..expected
        };
        doc.set(Target::Terrain([41, 40]), Some(Value::Terrain(edited)))
            .unwrap();
        doc.commit("edit split record");
        let saved = doc.snapshot().bytes().unwrap();
        let mut options = Options::from_document(&doc);
        options.width = 42;
        plan(&doc, options, &Footprints::new())
            .unwrap()
            .apply(&mut doc)
            .unwrap();
        assert_eq!(doc.terrain([40, 42]), Some(expected), "chunk={chunk}");
        assert_eq!(doc.terrain([41, 42]), Some(edited), "chunk={chunk}");
        assert!(doc.undo());
        assert_eq!(doc.snapshot().bytes().unwrap(), saved);
        assert!(doc.undo());
        assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
    }
}

#[test]
fn formats_roundtrip_chunk_edges_literals_and_full_overlay_grid() {
    for len in [0, 1, 2, 3, 4, 62, 63, 64, 8191, 8192, 8193, 512 * 512] {
        for data in [
            vec![255u8; len],
            (0..len).map(|i| ((i * 37 + i / 11) % 256) as u8).collect(),
        ] {
            assert_eq!(base64_decode(&crate::raw_ini::base64(&data)).unwrap(), data);
            assert_eq!(
                lcw::decompress_chunks(&lcw_encode(&data), 512 * 512).unwrap(),
                data
            );
        }
    }
}
#[test]
fn pack_rewrite_replaces_nonnumeric_payload_keys_and_preserves_comments() {
    let raw = RawIni::parse(Arc::from(
        b"[OverlayPack]\r\nweird=AAAA\r\n; comment\r\n2=BBBB\r\n[Other]\r\nweird=untouched"
            .as_slice(),
    ))
    .unwrap();
    let packed = lcw_encode(&[255; 800]);
    let changes =
        std::collections::BTreeMap::from([("OverlayPack".into(), pack_lines(&packed, b"\r\n"))]);
    let bytes = raw.patch(&Default::default(), &changes, &Default::default(), true);
    let again = RawIni::parse(Arc::from(bytes.clone())).unwrap();
    assert_eq!(again.packed("OverlayPack").unwrap(), packed);
    assert!(bytes.windows(11).any(|w| w == b"; comment\r\n"));
    assert!(bytes.ends_with(b"weird=untouched"));
}
#[test]
fn signed_pack5_alias_edits_the_same_cell_as_the_engine_decoder() {
    let raw = RawIni::parse(Arc::from(fixture())).unwrap();
    let mut terrain = lzo::decompress_chunks(&raw.packed("IsoMapPack5").unwrap(), 1024).unwrap();
    // The second record aliases (2, 2) in the engine's 512-wide cell grid.
    terrain[11..13].copy_from_slice(&1538i16.to_le_bytes());
    terrain[13..15].copy_from_slice(&(-1i16).to_le_bytes());
    terrain[21] = 0x80;
    let packs = BTreeMap::from([(
        "IsoMapPack5".into(),
        pack_lines(&lzo::compress_chunks(&terrain, 8192), b"\r\n"),
    )]);
    let bytes = raw.patch(&Default::default(), &packs, &Default::default(), true);
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    assert_eq!(map.cells.last().unwrap().legacy_ice_byte, 0x80);
    let mut doc = MapDocument::new(Baseline::parse(Arc::from(bytes), &map).unwrap());
    let old = doc.terrain([2, 2]).unwrap();
    assert_eq!(old.tile, map.cells.last().unwrap().tile_index);
    assert_eq!(old.ice, 0x80);
    doc.set(
        Target::Terrain([2, 2]),
        Some(Value::Terrain(TerrainValue { tile: 30, ..old })),
    )
    .unwrap();
    doc.commit("terrain");
    let bytes = doc.snapshot().bytes().unwrap();
    let reopened = map_file::load_from_bytes(bytes.clone()).unwrap();
    assert_eq!(reopened.cells.last().unwrap().tile_index, 30);
    assert_eq!(reopened.cells.last().unwrap().legacy_ice_byte, 0x80);
    let saved = RawIni::parse(Arc::from(bytes)).unwrap();
    let saved = lzo::decompress_chunks(&saved.packed("IsoMapPack5").unwrap(), 1024).unwrap();
    assert_eq!(saved.len(), terrain.len());
    assert_eq!(&saved[..15], &terrain[..15]);
    assert_eq!(&saved[19..], &terrain[19..]);
}

#[test]
fn sparse_terrain_edit_keeps_all_eleven_bytes_duplicate_and_sentinel_tail() {
    let mut doc = document();
    let original = doc.snapshot().bytes().unwrap();
    assert_eq!(original, fixture());
    assert_eq!(doc.terrain([2, 2]).unwrap().ice, 7);
    let value = TerrainValue {
        tile: 30,
        sub: 1,
        level: 4,
        ice: 7,
    };
    doc.set(Target::Terrain([2, 2]), Some(Value::Terrain(value)))
        .unwrap();
    doc.set(
        Target::Terrain([3, 2]),
        Some(Value::Terrain(TerrainValue { ice: 99, ..value })),
    )
    .unwrap();
    doc.commit("terrain");
    let bytes = doc.snapshot().bytes().unwrap();
    let raw = RawIni::parse(Arc::from(bytes.clone())).unwrap();
    let decoded = lzo::decompress_chunks(&raw.packed("IsoMapPack5").unwrap(), 1024).unwrap();
    let before = RawIni::parse(Arc::from(original)).unwrap();
    let before = lzo::decompress_chunks(&before.packed("IsoMapPack5").unwrap(), 1024).unwrap();
    assert_eq!(&decoded[..11], &before[..11]);
    assert_eq!(&decoded[11..15], &before[11..15]);
    assert_eq!(decoded[21], 7);
    assert_eq!(decoded[32], 99);
    assert_eq!(&decoded[33..], &before[22..]);
    assert!(
        !raw.lines
            .iter()
            .any(|line| matches!(line.section.as_str(), "Digest" | "Preview" | "PreviewPack"))
    );
    let untouched = b"A=first\r\nA=second";
    assert!(
        bytes
            .windows(untouched.len())
            .any(|window| window == untouched)
    );
    let parsed = map_file::load_from_bytes(bytes).unwrap();
    assert!(
        parsed
            .cells
            .iter()
            .any(|c| c.rx == 3 && c.ry == 2 && c.tile_index == 30)
    );
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), fixture());
}
#[test]
fn overlay_changes_preserve_unedited_raw_ids_and_frames() {
    let mut doc = document();
    doc.set(Target::Overlay([2, 2]), Some(Value::Overlay(250, 197)))
        .unwrap();
    doc.commit("unknown overlay");
    let bytes = doc.snapshot().bytes().unwrap();
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut doc = MapDocument::new(Baseline::parse(Arc::from(bytes), &map).unwrap());
    doc.set(Target::Overlay([3, 2]), Some(Value::Overlay(102, 11)))
        .unwrap();
    doc.commit("ore");
    let bytes = doc.snapshot().bytes().unwrap();
    let raw = RawIni::parse(Arc::from(bytes)).unwrap();
    let ids = lcw::decompress_chunks(&raw.packed("OverlayPack").unwrap(), 512 * 512).unwrap();
    let frames =
        lcw::decompress_chunks(&raw.packed("OverlayDataPack").unwrap(), 512 * 512).unwrap();
    assert_eq!((ids[1026], frames[1026]), (250, 197));
    assert_eq!((ids[1027], frames[1027]), (102, 11));
    assert_eq!(ids[0], 255);
    assert_eq!(ids.len(), 512 * 512);
}
#[test]
fn stroke_coalesces_cancel_and_saved_state_survive_deterministic_redo_and_branch() {
    let mut doc = document();
    let initial = doc.terrain([2, 2]).unwrap();
    for level in [3, 4, 5] {
        doc.set(
            Target::Terrain([2, 2]),
            Some(Value::Terrain(TerrainValue { level, ..initial })),
        )
        .unwrap();
    }
    doc.commit("one stroke");
    assert!(doc.dirty());
    let state = doc.state_id;
    let bytes = doc.snapshot().bytes().unwrap();
    doc.saved_state = Some(state);
    doc.set(Target::Overlay([3, 2]), Some(Value::Overlay(102, 11)))
        .unwrap();
    doc.cancel();
    assert!(!doc.dirty());
    assert!(doc.undo());
    assert_eq!(doc.terrain([2, 2]), Some(initial));
    assert!(doc.dirty());
    assert!(!doc.undo());
    assert!(doc.redo());
    assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
    assert!(!doc.dirty());
    doc.undo();
    doc.waypoint(1, [3, 2]).unwrap();
    doc.commit("branch");
    assert!(!doc.redo());
    assert!(doc.dirty());
    // An older asynchronous save cannot clear a newer state's dirty marker.
    doc.saved_state = Some(state);
    assert!(doc.dirty());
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

#[test]
fn ini_section_names_preserve_spelling_empty_sections_and_pending_history() {
    let mut bytes = fixture();
    bytes.extend_from_slice(b"\n[Empty.MixedCase]\n[empty.mixedcase]\n; kept header\n");
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut doc = MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap());
    let before = doc.ini_section_names();
    assert!(before.contains(&"Empty.MixedCase".into()));
    assert!(before.contains(&"empty.mixedcase".into()));
    doc.set_ini("New.MixedCase", "Key", Some(b"pending".to_vec()))
        .unwrap();
    let names = doc.ini_section_names();
    assert_eq!(
        names.iter().filter(|name| *name == "New.MixedCase").count(),
        1
    );
    doc.commit("add section");
    doc.set_ini("New.MixedCase", "Other", Some(b"extra".to_vec()))
        .unwrap();
    assert_eq!(doc.ini_section_names(), names);
    doc.cancel();
    assert!(doc.undo());
    assert_eq!(doc.ini_section_names(), before);
    assert!(doc.redo());
    assert_eq!(doc.ini_section_names(), names);
}
