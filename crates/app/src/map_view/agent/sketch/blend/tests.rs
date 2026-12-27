use super::*;
use Cover::Paint;
use image::Rgb;

fn texture(terrain: u8, repeat: u16, base: [u8; 3]) -> Texture {
    let size = u32::from(repeat) * 48;
    let mut pixels = RgbImage::from_fn(size, size, |i, j| {
        let (x, y) = (i as f32 / 48., j as f32 / 48.);
        let seed = u32::from(terrain) * 31;
        let luma = if terrain == 9 {
            8. * noise(x, y, repeat, 2, seed)
                + 6. * noise(x + y, x - y + 8., repeat, 5, seed + 1)
                + 4. * noise(x, y, repeat, 18, seed)
        } else {
            14. * noise(x, y, repeat, 2, seed)
                + 10. * noise(x, y, repeat, 8, seed + 1)
                + 20. * noise(x, y, repeat, 36, seed)
        };
        Rgb(base.map(|c| (f32::from(c) + luma).round() as u8))
    });
    close_seams(&mut pixels);
    Texture { pixels, terrain }
}
fn textures() -> [Texture; 3] {
    [
        texture(0, 3, [105, 132, 62]),
        texture(9, 4, [25, 102, 146]),
        texture(14, 2, [196, 160, 103]),
    ]
}

fn variant(
    textures: &[Texture],
    x: u16,
    y: u16,
    slope: u8,
    cover: impl Fn(u16, u16) -> Cover,
) -> Variant {
    let neighbors = std::array::from_fn(|i| cover(x - 1 + i as u16 % 3, y - 1 + i as u16 / 3));
    Variant::new([x, y], slope, neighbors, textures, 4)
}

#[test]
fn sketch_shared_edges_match_across_texture_periods_ramps_and_three_way_corners() {
    let textures = textures();
    let cover = |x, y| {
        if x > 11 {
            Paint(1)
        } else if y > 11 {
            Paint(2)
        } else {
            Paint(0)
        }
    };
    let a = variant(&textures, 11, 11, 3, cover);
    let right = variant(&textures, 12, 11, 0, cover);
    let bottom = variant(&textures, 11, 12, 3, cover);
    for i in 0..=64 {
        let v = i as f32 / 64.;
        for (p, q) in [
            (a.sample(&textures, 1., v), right.sample(&textures, 0., v)),
            (a.sample(&textures, v, 1.), bottom.sample(&textures, v, 0.)),
        ] {
            assert!(
                p.into_iter().zip(q).all(|(a, b)| a.abs_diff(b) <= 1),
                "{p:?} vs {q:?}"
            );
        }
    }
    let interior = variant(&textures, 11, 11, 3, |_, _| Paint(0));
    // A displaced shoreline can fall on either side of the nominal edge.
    assert!((0..=64).any(|i| {
        let v = i as f32 / 64.;
        a.sample(&textures, 1., v)[2] > interior.sample(&textures, 1., v)[2] + 20
    }));
    assert_eq!(
        a.sample(&textures, 0.5, 0.5),
        interior.sample(&textures, 0.5, 0.5)
    );
    for t in &textures {
        let last = t.pixels.width() - 1;
        for i in 0..=last {
            assert_eq!(t.pixels[(0, i)], t.pixels[(last, i)]);
            assert_eq!(t.pixels[(i, 0)], t.pixels[(i, last)]);
        }
    }
}

#[test]
fn sketch_single_cell_island_keeps_center_and_blends_into_old_ground() {
    let textures = textures();
    let island = variant(&textures, 6, 6, 0, |x, y| {
        if (x, y) == (6, 6) {
            Paint(2)
        } else {
            Cover::Margin {
                water: true,
                color: [25, 102, 146],
            }
        }
    });
    let plain = variant(&textures, 6, 6, 0, |_, _| Paint(2));
    assert_eq!(
        island.sample(&textures, 0.5, 0.5),
        plain.sample(&textures, 0.5, 0.5)
    );
    assert_eq!(island.terrain, 14);
    for (u, v) in [(0., 0.), (0., 1.), (1., 1.), (1., 0.), (0.5, 0.), (0., 0.5)] {
        assert!(island.sample(&textures, u, v)[0] < 130);
    }
}

#[cfg(feature = "ui-test-video")]
#[test]
fn sketch_transition_sheet_from_exported_tiles() {
    use image::{RgbaImage, imageops::overlay};
    let textures = textures();
    let dir = tempfile::tempdir().unwrap();
    let cover = |x: u16, y: u16| match (i32::from(x) - 12, i32::from(y) - 12) {
        (11, 11) => Paint(2),
        (9..=13, 9..=13) | (10, 14..) | (..=8, 10..=11) | (12..=13, 8) => Paint(1),
        (15.., _) | (13.., 14..) | (8..=10, 6..=8) | (8, 9..=12) | (..=8, 13..=15) => Paint(2),
        _ => Paint(0),
    };
    for blend in [false, true] {
        let mut cache = BTreeMap::new();
        let mut img = RgbaImage::new(720, 320);
        for y in 9..=37 {
            for x in 9..=37 {
                let slope = if x == 26 { 1 } else { 0 };
                let left = 330 + 30 * (i64::from(x) - i64::from(y));
                let top =
                    145 + 15 * (i64::from(x) + i64::from(y) - 46) - if x > 26 { 15 } else { 0 };
                if !(-60..720).contains(&left) || !(-30..320).contains(&top) {
                    continue;
                }
                let key = variant(&textures, x, y, slope, |i, j| {
                    if blend { cover(i, j) } else { cover(x, y) }
                });
                let tile = cache.entry(key).or_insert_with(|| {
                    tile::write(dir.path(), "preview", "tem", &[32; 1024], &textures, key).unwrap();
                    image::open(dir.path().join("preview.png"))
                        .unwrap()
                        .into_rgba8()
                });
                overlay(&mut img, tile, left, top);
            }
        }
        let name = if blend { "transitions" } else { "unblended" };
        img.save(
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/sketch-{name}.png")),
        )
        .unwrap();
        assert_eq!(img.enumerate_pixels().find(|(_, _, p)| p[3] != 255), None);
    }
}
