#[test]
fn packed_turret_blends_match_the_pinned_native_blitter_controls() {
    // Typed fields reject out-of-range values instead of silently truncating
    // them with `as u8` / `as u16` and testing a different native control.
    #[derive(serde::Deserialize)]
    struct Control {
        selector_bits: u8,
        rgb: [u8; 3],
        raw: u16,
        expected: u16,
    }
    #[derive(serde::Deserialize)]
    struct Corpus {
        cases: Vec<Control>,
    }
    let corpus: Corpus = serde_json::from_str(include_str!(
        "../../../tests/fixtures/translucent_blitter.json"
    ))
    .unwrap();
    let rows = &corpus.cases;
    assert_eq!(
        rows.len(),
        600,
        "retain every previously checked native control"
    );
    let mut stages = std::collections::BTreeSet::new();
    for row in rows {
        let selector = row.selector_bits;
        stages.insert(selector);
        let rgb = row.rgb;
        let destination = ra2_map_voxel::preview_unpack(row.raw);
        let mixed = ra2_map_voxel::packed_blend(destination, rgb, selector);
        assert_eq!(ra2_map_voxel::preview_pack(mixed), row.expected);
    }
    assert_eq!(stages, [2, 4, 6].into_iter().collect());
}
