use super::*;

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
fn overlay_iter_combines_packed_and_pending_overlays_once_inside_size() {
    let mut doc = document();
    for (x, id) in [(2, 102), (3, 27), (4, 127)] {
        doc.set(Target::Overlay([x, 2]), Some(Value::Overlay(id, 3)))
            .unwrap();
    }
    doc.commit("resources");
    let bytes = doc.snapshot().bytes().unwrap();
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut doc = MapDocument::new(Baseline::parse(Arc::from(bytes), &map).unwrap());
    doc.set(
        Target::Overlay([2, 2]),
        Some(Value::Overlay(NO_OVERLAY_ID, 0)),
    )
    .unwrap();
    doc.set(Target::Overlay([3, 2]), Some(Value::Overlay(27, 8)))
        .unwrap();
    doc.set(Target::Overlay([3, 3]), Some(Value::Overlay(147, 4)))
        .unwrap();
    let mut entries: Vec<_> = doc.overlay_iter().collect();
    entries.sort();
    assert_eq!(
        entries,
        [([3, 2], 27, 8), ([3, 3], 147, 4), ([4, 2], 127, 3)]
    );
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
