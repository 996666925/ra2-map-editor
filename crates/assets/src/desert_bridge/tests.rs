use super::test_support::{palette, tmp};
use super::*;

#[test]
fn native_patch_changes_ground_color_and_keeps_geometry_depth_and_structure() {
    let mut source = tmp(0, 15, true, 1);
    source[73] = 3;
    let (fixed, count) = repair(&source, &tmp(0, 13, false, 2), &palette()).unwrap();
    assert_eq!(count, 900);
    // The extra-plane stone also protects the grass color behind it.
    assert_eq!(fixed[72 + 506], source[72 + 506]);
    assert_eq!(&fixed[..72], &source[..72]);
    assert_eq!(&fixed[972..1872], &source[972..1872]);
    assert_eq!(&fixed[1876..], &source[1876..]);
    assert_eq!(fixed[73], 3);
    assert_eq!(&fixed[1872..1876], &[2, 0, 3, 2]);
    let decoded = TmpFile::from_bytes(&fixed).unwrap();
    let tile = decoded.tiles[0].as_ref().unwrap();
    assert_eq!((tile.height, tile.terrain_type, tile.ramp_type), (0, 15, 0));
    assert!(tile.has_damaged_data);
}
#[test]
fn raised_bank_shoulders_use_sand_without_changing_their_height() {
    let source = tmp(4, 15, true, 1);
    let (fixed, count) = repair(&source, &tmp(0, 13, false, 2), &palette()).unwrap();
    assert!(count > 0);
    assert_ne!(fixed, source);
    verify_geometry(&source, &fixed).unwrap();
    assert_eq!(
        TmpFile::from_bytes(&fixed).unwrap().tiles[0]
            .as_ref()
            .unwrap()
            .height,
        4
    );
}

#[test]
fn patch_preserves_road_water_and_colorless_pier_cells() {
    for (height, terrain, color) in [(0, 11, 1), (0, 9, 1), (0, 15, 3), (4, 11, 1)] {
        let source = tmp(height, terrain, true, color);
        let (fixed, count) = repair(&source, &tmp(0, 13, false, 2), &palette()).unwrap();
        assert_eq!(count, 0);
        assert_eq!(fixed, source);
    }
}
