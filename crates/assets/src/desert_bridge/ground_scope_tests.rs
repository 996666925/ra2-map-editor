use super::test_support::{palette, tmp};
use super::*;

#[test]
fn olive_support_pixels_above_the_foot_are_preserved() {
    let mut source = tmp(0, 15, true, 1);
    source[44..48].copy_from_slice(&(-40i32).to_le_bytes());
    let (fixed, _) = repair(&source, &tmp(0, 13, false, 2), &palette()).unwrap();
    assert_eq!(&fixed[1872..], &source[1872..]);
    assert_ne!(&fixed[72..972], &source[72..972]);
}

#[test]
fn verification_rejects_changed_metadata_depth_or_transparency() {
    let source = tmp(0, 15, true, 1);
    for (at, value) in [(61, 11), (972, 7), (1872, 0)] {
        let mut bad = source.clone();
        bad[at] = value;
        assert!(verify_geometry(&source, &bad).is_err());
    }
    let (fixed, _) = repair(&source, &tmp(0, 13, false, 2), &palette()).unwrap();
    verify_geometry(&source, &fixed).unwrap();
}

#[test]
fn isolated_olive_body_pixels_are_not_ground_seeds() {
    let mut source = tmp(0, 15, false, 3);
    source[72] = 1; // An isolated olive pixel at the top of the diamond.
    source[552..972].fill(1); // Real grass in the lower half.
    let (fixed, _) = repair(&source, &tmp(0, 13, false, 2), &palette()).unwrap();
    assert_eq!(fixed[72], 1);
    assert_eq!(fixed[972 - 1], 2);
}
