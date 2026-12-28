use super::*;
use image::Rgb;
use vera20k_core::assets::picture_file::PictureFrames;

// A front-facing synthetic 1x2 cliff. The last 60 rows above the lower
// diamond include the vertical face. No installation or game artwork needed.
fn geometry() -> Vec<u8> {
    let mut data = Vec::new();
    for n in [1u32, 2, 60, 30, 24, 976] {
        data.extend(n.to_le_bytes());
    }
    data.resize(976, 0);
    data[24 + 40] = 4;
    for n in [-30i32, 15, 952, 0, 0, 0, -45, 30, 75, 1] {
        data.extend(n.to_le_bytes());
    }
    data.resize(976 + 952, 0);
    for y in 0..75 {
        for x in 0..30 {
            data.push(u8::from((x / 2..x / 2 + 60).contains(&y)));
        }
    }
    data
}

fn texture(base: [u8; 3], terrain: u8) -> Texture {
    let mut pixels = RgbImage::from_fn(96, 96, |x, y| {
        let u = x as f32 / 48.;
        let v = y as f32 / 48.;
        let grain =
            12. * noise(u, v, 2, 3, 7) + 8. * noise(u, v, 2, 10, 23) + 14. * noise(u, v, 2, 32, 97);
        Rgb(base.map(|c| (c as f32 + grain) as u8))
    });
    blend::close_seams(&mut pixels);
    Texture { pixels, terrain }
}
fn straight(id: u16, phase: Cell) -> Foot {
    Foot {
        phase,
        neighbors: (-1..=1).map(|i| ([i, 2], Cover::Paint(id))).collect(),
    }
}

#[test]
fn sketch_cliff_base_matches_lower_texture_phase_and_preserves_the_face() {
    let textures = [texture([64, 162, 52], 0), texture([20, 93, 178], 9)];
    let ground = texture([190, 162, 90], 0);
    let wall = texture([168, 64, 32], 7);
    let palette = (0..=255u8).flat_map(|v| [v, v, v, 255]).collect::<Vec<_>>();
    let bake = |foot: &Foot| {
        let (tmp, png) = encode(
            &geometry(),
            &palette,
            &ground.pixels,
            &wall.pixels,
            (7, false),
            foot,
            &textures,
        )
        .unwrap();
        let images = PictureFrames::decode(&png).unwrap();
        let indexed = TmpFile::from_bytes(&tmp).unwrap();
        let lower = indexed.tiles[1].as_ref().unwrap();
        assert_eq!((lower.pixel_width, lower.pixel_height), (60, 90));
        assert!(
            lower
                .pixels
                .iter()
                .zip(images.frames[1].as_chunks::<4>().0)
                .all(|(&v, p)| (v != 0) == (p[3] != 0))
        );
        (images.frames, lower.pixels.clone())
    };
    let (plain, old) = bake(&Foot {
        phase: [1, 0],
        ..Default::default()
    });
    let (grass, soil) = bake(&straight(0, [1, 0]));
    let (water, lake) = bake(&straight(1, [1, 0]));
    assert_ne!(old, soil);
    assert_ne!(soil, lake);
    assert_eq!(plain[0], grass[0]);
    assert_eq!(plain[0], water[0]);
    let at = |frames: &[Vec<u8>], x: usize, y: usize| {
        let i = 4 * (y * 60 + x);
        <[u8; 3]>::try_from(&frames[1][i..i + 3]).unwrap()
    };
    for x in 2..28 {
        let mid = x / 2 + 30;
        assert_eq!(at(&plain, 30 + x, mid), at(&grass, 30 + x, mid));
        assert_eq!(at(&plain, 30 + x, mid), at(&water, 30 + x, mid));
        let edge = x / 2 + 74;
        let color = at(&grass, x, edge);
        assert!(color[1] > 120 && color[0] < 100, "{color:?}");
        let blue = at(&water, x, edge);
        assert!(blue[2] > 135 && blue[0] < 60, "{blue:?}");
    }
    // The same template at a different map phase must sample the next
    // column of the lower material. Test a pixel exactly on the ground.
    let rock = [190, 45, 32];
    for phase in [[0, 0], [1, 0]] {
        let rgb = straight(0, phase).apply(&textures, -45, 38, rock);
        let expected = textures[0].pixels.get_pixel(48 * phase[0] as u32 + 26, 1).0;
        assert_eq!(rgb, expected);
    }
    let margin = Foot {
        phase: [0; 2],
        neighbors: vec![(
            [0, 2],
            Cover::Margin {
                color: [99, 102, 115],
                water: false,
            },
        )],
    };
    assert_eq!(margin.apply(&[], -45, 38, rock), [99, 102, 115]);
    assert_eq!(margin.apply(&[], -45, 3, rock), rock);
}

#[cfg(feature = "ui-test-video")]
#[test]
fn sketch_cliff_foot_comparison_from_encoded_tiles() {
    use image::{RgbaImage, imageops::overlay};
    let textures = [
        texture([107, 143, 69], 0),
        texture([205, 165, 98], 10),
        texture([24, 108, 157], 9),
    ];
    let top = texture([162, 144, 94], 0);
    let face = RgbImage::from_fn(96, 96, |x, y| {
        let u = x as f32 / 48.;
        let v = y as f32 / 48.;
        let layer = (v * 27. + noise(u, v, 2, 3, 23) * 1.2).sin();
        let brightness = layer * 15. + noise(u, v, 2, 6, 17) * 20. + noise(u, v, 2, 29, 71) * 23.;
        Rgb([145., 78., 51.].map(|c| (c + brightness) as u8))
    });
    let mut sheet = RgbaImage::new(3 * 216, 2 * 226);
    let dir = tempfile::tempdir().unwrap();
    for id in 0..3 {
        let mut panel = RgbaImage::new(212, 222);
        for y in -10i32..14 {
            if y == 0 || y == 1 {
                continue;
            }
            let texture = if y < 0 { &top } else { &textures[id] };
            for x in -10i32..14 {
                let left = 106 + 30 * (x - y);
                let start = 98 + 15 * (x + y) - if y < 0 { 60 } else { 0 };
                if !(-60..212).contains(&left) || !(-30..222).contains(&start) {
                    continue;
                }
                let layer = std::slice::from_ref(texture);
                let key = Variant::new(
                    [x.rem_euclid(2) as u16, y.rem_euclid(2) as u16],
                    0,
                    [Cover::Paint(0); 9],
                    layer,
                    1,
                );
                tile::write(dir.path(), "floor", "tem", &[27; 1024], layer, key).unwrap();
                overlay(
                    &mut panel,
                    &image::open(dir.path().join("floor.png"))
                        .unwrap()
                        .into_rgba8(),
                    left.into(),
                    start.into(),
                );
            }
        }
        for row in 0..2 {
            let mut img = panel.clone();
            for x in -6i32..6 {
                let foot = if row == 0 {
                    Foot {
                        phase: [x.rem_euclid(2) as u16, 0],
                        ..Default::default()
                    }
                } else {
                    straight(id as u16, [x.rem_euclid(2) as u16, 0])
                };
                let (_, png) = encode(
                    &geometry(),
                    &[27; 1024],
                    &top.pixels,
                    &face,
                    (7, id == 2),
                    &foot,
                    &textures,
                )
                .unwrap();
                let frames = PictureFrames::decode(&png).unwrap().frames;
                for (i, pixels) in frames.into_iter().enumerate() {
                    let tile = RgbaImage::from_raw(60, 90, pixels).unwrap();
                    overlay(
                        &mut img,
                        &tile,
                        (106 + 30 * (x - i as i32)).into(),
                        (38 + 15 * (x + i as i32)).into(),
                    );
                }
            }
            overlay(&mut sheet, &img, (id * 216) as i64, row * 226);
        }
    }
    sheet
        .save(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sketch-cliff-foot.png"))
        .unwrap();
}
