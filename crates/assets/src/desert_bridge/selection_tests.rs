use super::test_support::{palette, tmp};
use super::*;

#[test]
fn retail_signatures_gate_each_head_and_respect_custom_palette_and_clear() {
    let fixture = crate::test_support::Fixture::new();
    let clear = tmp(0, 13, false, 2);
    let palette = palette();
    let head = tmp(0, 15, true, 1);
    for (name, bytes) in [
        ("clear01.des", &clear),
        ("isodes.pal", &palette),
        ("ovrps01.des", &head),
        ("ovrps03.des", &head),
    ] {
        std::fs::write(fixture.0.join(name), bytes).unwrap();
    }
    let hashes = [sha256_hex(&clear), sha256_hex(&palette), sha256_hex(&head)];
    let stock = [
        ("clear01.des", hashes[0].as_str()),
        ("isodes.pal", hashes[1].as_str()),
        ("ovrps01.des", hashes[2].as_str()),
        ("ovrps03.des", hashes[2].as_str()),
    ];
    let read = || AssetManager::from_loose_root_for_test(&fixture.0);
    let products = overrides_with_stock(&read(), &stock).unwrap();
    assert_eq!(products.len(), 2);
    assert_ne!(products[0].bytes, head);
    verify_geometry(&head, &products[0].bytes).unwrap();
    // A Mod may replace just one head with the same dimensions and colors.
    let mut custom = head.clone();
    custom[73] = 3;
    std::fs::write(fixture.0.join("ovrps03.des"), &custom).unwrap();
    let products = overrides_with_stock(&read(), &stock).unwrap();
    assert_eq!(products.len(), 1);
    assert_eq!(products[0].name, "ovrps01.des");
    assert!(
        overrides(&read()).unwrap().is_empty(),
        "synthetic art is not retail"
    );
    let mut changed_palette = palette.clone();
    changed_palette[3] += 1;
    std::fs::write(fixture.0.join("isodes.pal"), &changed_palette).unwrap();
    assert!(overrides_with_stock(&read(), &stock).unwrap().is_empty());
    std::fs::write(fixture.0.join("isodes.pal"), &palette).unwrap();
    let mut changed_clear = clear.clone();
    changed_clear[72] = 1;
    std::fs::write(fixture.0.join("clear01.des"), &changed_clear).unwrap();
    assert!(overrides_with_stock(&read(), &stock).unwrap().is_empty());
}
