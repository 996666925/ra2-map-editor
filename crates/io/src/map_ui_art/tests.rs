use super::*;
use ra2_map_assets::test_support::Fixture;
use vera20k_core::assets::picture_file::{encode_frames, test_webp};

#[test]
fn scaled_webp_twin_and_button_looks_keep_pixels_and_original_files() {
    let game = Fixture::with_startup_archives();
    let install = game.install();
    let magenta = [255, 0, 255, 255];
    let violet = [150, 0, 220, 128];
    let webp = test_webp(
        [2, 1],
        &[
            ([0, 0, 2, 1], 2, magenta.repeat(2)),
            ([0, 0, 2, 1], 2, violet.repeat(2)),
        ],
    );
    let hover = encode_frames(2, 1, &[[magenta, violet].concat()]).unwrap();
    let mut files = Files::from([
        ("go.webp".into(), webp.clone()),
        ("go.hover.png".into(), hover.clone()),
    ]);
    let mut budget = MAX_BYTES;
    let name = variant("go.png", [4, 2], &install.manager, &mut files, &mut budget)
        .unwrap()
        .unwrap();
    let mut stream = FrameStream::new(&files[&name]).unwrap();
    assert_eq!(stream.size(), [4, 2]);
    assert_eq!(stream.frame_count(), 2);
    assert_eq!(stream.next_frame().unwrap().unwrap(), magenta.repeat(8));
    assert_eq!(stream.next_frame().unwrap().unwrap(), violet.repeat(8));
    let look = name.replace(".png", ".hover.png");
    let mut stream = FrameStream::new(&files[&look]).unwrap();
    assert_eq!(
        stream.next_frame().unwrap().unwrap(),
        [magenta, magenta, violet, violet].concat().repeat(2)
    );
    assert_eq!(files["go.webp"], webp);
    assert_eq!(files["go.hover.png"], hover);
}

#[test]
fn shp_keeps_transparent_frame_offsets_palette_indices_and_pressed_state() {
    let mut shp = vec![0; 8 + 2 * 24];
    shp[..8].copy_from_slice(&[0, 0, 2, 0, 1, 0, 2, 0]);
    for frame in 0..2 {
        let h = 8 + frame * 24;
        shp[h..h + 8].copy_from_slice(&[frame as u8, 0, 0, 0, 1, 0, 1, 0]);
        shp[h + 20] = shp.len() as u8;
        shp.push(7 + frame as u8);
    }
    let mut budget = MAX_BYTES;
    let bytes = resize_shp(&shp, [2, 1], [4, 2], &mut budget).unwrap();
    assert_eq!(ShpFile::canvas_size_from_bytes(&bytes).unwrap(), [4, 2]);
    assert_eq!(
        ShpFile::decode_frame(&bytes, 0).unwrap(),
        [7, 7, 0, 0].repeat(2)
    );
    assert_eq!(
        ShpFile::decode_frame(&bytes, 1).unwrap(),
        [0, 0, 8, 8].repeat(2)
    );
}

#[test]
fn resizing_is_bounded_and_leaves_unresolved_or_native_size_art_alone() {
    let game = Fixture::with_startup_archives();
    let install = game.install();
    let mut files = Files::new();
    let mut budget = MAX_BYTES;
    for (name, size) in [(DEFAULT_ART, [0, 192]), ("missing.png", [10, 50])] {
        assert!(
            variant(name, size, &install.manager, &mut files, &mut budget)
                .unwrap()
                .is_none()
        );
    }
    assert!(
        variant(
            DEFAULT_ART,
            [4097, 1],
            &install.manager,
            &mut files,
            &mut budget
        )
        .is_err()
    );
    assert!(reserve([4096, 4096], 2, &mut budget).is_err());
    assert!(files.is_empty());
    assert_eq!(budget, MAX_BYTES);
}
