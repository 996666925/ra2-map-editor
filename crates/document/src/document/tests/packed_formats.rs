use super::*;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[test]
fn native_packed_reader_groups_physical_bytes_across_keys_and_flushes_short_tail() {
    // One LCW frame containing a single literal (42). The two high bytes each
    // occupy a slot in the first quartet, even though together they form UTF-8.
    // '=' ends only the second quartet and the final "KoA" has no padding.
    let raw = RawIni::parse(Arc::from(
        b"[OverlayPack]\n1=A\nother=w\xc3\xa9AA=Z\n1=AQCBKoA\n".as_slice(),
    ))
    .unwrap();
    assert_eq!(
        raw.packed_native("OverlayPack", 8192, PackedCodec::Lcw)
            .unwrap(),
        [42]
    );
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
    assert_eq!(doc.overlay([2, 0]), (NO_OVERLAY_ID, 0));
    assert_eq!(doc.overlay_iter().count(), 0, "both slots are outside Size");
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
fn packed_lines_use_standard_base64_and_wrap_at_70_characters() {
    assert!(pack_lines(b"", b"\n").is_empty());
    assert_eq!(pack_lines(&[0xfb, 0xff], b"\n"), b"1=+/8=\n");

    // The first line ends inside a quartet, leaving only padding on the next line.
    let bytes: Vec<u8> = (0..52).collect();
    assert_eq!(
        pack_lines(&bytes, b"\r\n"),
        b"1=AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8gISIjJCUmJygpKissLS4vMDEyMw\r\n2===\r\n"
    );
}

#[test]
fn overlay_lcw_starts_a_new_frame_after_8192_bytes() {
    let mut data = vec![0xff; 8192];
    data.extend_from_slice(&[1, 2]);
    let packed = lcw_encode(&data);
    assert_eq!(
        packed,
        [
            5, 0, 0, 0x20, 0xfe, 0, 0x20, 0xff, 0x80, // 8192-byte fill
            4, 0, 2, 0, 0x82, 1, 2, 0x80, // two literals
        ]
    );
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
