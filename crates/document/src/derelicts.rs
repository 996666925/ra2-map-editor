//! VERA's per-Structures-key origin marker; not an extra CSV column.
use crate::document::{MapDocument, Record};
use anyhow::Result;

pub(crate) fn record_change(
    doc: &mut MapDocument,
    old: Option<&Record>,
    new: Option<&Record>,
) -> Result<()> {
    let key = |r: &Record| (r.section == "Structures").then(|| (r.key.clone(), r.derelict));
    let old_key = old.and_then(key);
    let new_key = new.and_then(key);
    if old_key == new_key {
        return Ok(());
    }
    if let Some((key, true)) = old_key {
        doc.set_ini("VeraDerelicts", &key, None)?;
    }
    if let Some((key, derelict)) = new_key {
        // A newly allocated Structures key may have an orphaned marker in the
        // source INI. Reusing that key must not turn an ordinary building into
        // a derelict after saving and reopening.
        doc.set_ini("VeraDerelicts", &key, derelict.then(|| b"yes".to_vec()))?;
    }
    Ok(())
}

pub(crate) fn remove_clipped(doc: &mut MapDocument, records: &[Record]) -> Result<()> {
    for record in records {
        if record.derelict {
            doc.set_ini("VeraDerelicts", &record.key, None)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Baseline, Target, Value};
    use crate::region::{Clipboard, RegionLayers};
    use std::{collections::BTreeSet, sync::Arc};
    use vera20k_core::map::map_file::MapFile;

    #[test]
    fn new_buildings_do_not_inherit_orphaned_derelict_markers() {
        for bulk in [false, true] {
            let mut bytes = crate::new_map::NewMapOptions {
                width: 20,
                height: 20,
                ..Default::default()
            }
            .bytes()
            .unwrap();
            bytes.extend_from_slice(b"\n[VeraDerelicts]\n0=yes\n1=yes\n");
            let map = MapFile::from_bytes(&bytes).unwrap();
            let mut doc =
                MapDocument::new(Baseline::parse(Arc::from(bytes.clone()), &map).unwrap());
            let record = Record {
                section: "Structures".into(),
                key: "unused".into(),
                value: b"Neutral,GAPILE,256,20,20,0,None,1,0,0,0,0,None,None,None,0".to_vec(),
                coordinate_radix: 1000,
                derelict: false,
            };
            let id = if bulk {
                doc.insert_records(vec![record]).unwrap()[0]
            } else {
                doc.insert_record(record).unwrap()
            };
            assert_eq!(doc.record(id).unwrap().key, "0");
            assert_eq!(doc.ini_text("VeraDerelicts", "0"), "", "bulk={bulk}");
            assert_eq!(doc.ini_text("VeraDerelicts", "1"), "yes");
            let saved = MapFile::from_bytes(&doc.snapshot().bytes().unwrap()).unwrap();
            assert!(!saved.entities[0].structure_columns.derelict, "bulk={bulk}");
            doc.commit("insert ordinary building");
            doc.undo();
            assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
            doc.redo();
            assert_eq!(doc.ini_text("VeraDerelicts", "0"), "");
        }
    }

    #[test]
    fn origin_survives_copy_move_save_delete_and_undo_without_changing_unedited_bytes() {
        let mut bytes = crate::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        bytes.extend_from_slice(b"\n[Structures]\n7=Neutral,GAPILE,128,20,20,0,None,1,0,0,0,0,None,None,None,0\n[VeraDerelicts]\n7=true\n");
        let map = MapFile::from_bytes(&bytes).unwrap();
        let mut doc = MapDocument::new(Baseline::parse(Arc::from(bytes.clone()), &map).unwrap());
        assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
        let (original, record) = doc
            .record_iter()
            .find(|(_, r)| r.section == "Structures")
            .unwrap();
        assert!(record.derelict);
        let clip =
            Clipboard::capture(&doc, &BTreeSet::from([[20, 20]]), RegionLayers::default()).unwrap();
        let plan = clip.plan(&doc, [24, 24]).unwrap();
        let copy = plan.apply(&mut doc, true).unwrap()[0];
        let copy_key = doc.record(copy).unwrap().key.clone();
        assert_eq!(doc.ini_text("VeraDerelicts", &copy_key), "yes");
        let moved = doc.record(copy).unwrap().moved([25, 25]).unwrap();
        doc.set(Target::Record(copy), Some(Value::Record(moved)))
            .unwrap();
        let saved = doc.snapshot().bytes().unwrap();
        assert_eq!(
            MapFile::from_bytes(&saved)
                .unwrap()
                .entities
                .iter()
                .filter(|e| e.structure_columns.derelict)
                .count(),
            2
        );
        doc.commit("copy and move");
        doc.set(Target::Record(original), None).unwrap();
        assert_eq!(doc.ini_text("VeraDerelicts", "7"), "");
        doc.commit("delete");
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), saved);
        let mut ordinary = doc.record(copy).unwrap().clone();
        ordinary.derelict = false;
        doc.set(Target::Record(copy), Some(Value::Record(ordinary)))
            .unwrap();
        assert_eq!(doc.ini_text("VeraDerelicts", &copy_key), "");
    }
}
