#[test]
fn packed_turret_blends_match_the_pinned_native_blitter_controls() {
    let corpus: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/vera20k/tools/procedural_drawing_oracle/translucent_blitter_a.json"
    )))
    .unwrap();
    let mut checked = 0;
    for row in corpus["cases"].as_array().unwrap() {
        if row["profile"] != "plain1"
            || row["route"] != "shp"
            || row["displacement"] != 0
            || row["index"] == 0
            || row["prior_depths"][0].as_u64().unwrap_or(0) <= 4096
        {
            continue;
        }
        let selector = row["selector_bits"].as_u64().unwrap() as u8;
        if ![2, 4, 6].contains(&selector) {
            continue;
        }
        let rgb = std::array::from_fn(|i| row["rgb"][i].as_u64().unwrap() as u8);
        // The upstream corpus retains the initial surface word as `raw`;
        // its redundant prior_colors array was removed in 0.3.4.
        let destination = ra2_map_voxel::preview_unpack(row["raw"].as_u64().unwrap() as u16);
        let mixed = ra2_map_voxel::packed_blend(destination, rgb, selector);
        assert_eq!(
            u64::from(ra2_map_voxel::preview_pack(mixed)),
            row["colors"][0].as_u64().unwrap()
        );
        checked += 1;
    }
    assert!(
        checked >= 9,
        "must cover the three transparency stages and background colours"
    );
}
