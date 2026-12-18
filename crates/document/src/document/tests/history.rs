use super::*;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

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
    assert_eq!(doc.overlay([2, 2]), (NO_OVERLAY_ID, 0));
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
