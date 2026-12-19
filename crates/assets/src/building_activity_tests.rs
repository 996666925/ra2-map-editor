use super::*;
use crate::{assets::DecodedImage, test_support::Fixture};
use std::cell::Cell;

// Uncompressed real SHP frames, independently positioned in a 16x8 canvas.
fn shp(fixture: &Fixture, name: &str, frames: &[(u16, u16, [u8; 2])]) {
    let mut bytes = Vec::new();
    for n in [0u16, 16, 8, frames.len() as u16] {
        bytes.extend(n.to_le_bytes());
    }
    let first = 8 + frames.len() * 24;
    for (i, &(x, y, _)) in frames.iter().enumerate() {
        for n in [x + 8, y + 4, 2, 1] {
            bytes.extend(n.to_le_bytes());
        }
        bytes.extend([0; 12]);
        bytes.extend(((first + i * 2) as u32).to_le_bytes());
    }
    for &(_, _, pixels) in frames {
        bytes.extend(pixels);
    }
    std::fs::write(fixture.0.join(name), bytes).unwrap();
}

fn fixture(finite: bool) -> (Fixture, Arc<Install>) {
    let fixture = Fixture::with_startup_archives();
    let mut palette = vec![0; 768];
    for i in 1..16 {
        palette[i * 3..i * 3 + 3].copy_from_slice(&[i as u8 * 3, 0, 0]);
    }
    for name in ["unittem.pal", "anim.pal"] {
        std::fs::write(fixture.0.join(name), &palette).unwrap();
    }
    std::fs::write(fixture.0.join("rulesmd.ini"),
        "[BuildingTypes]\n0=GI\n[GI]\nStrength=256\n[Animations]\n0=IDLE\n1=DAMAGED\n[AudioVisual]\nConditionYellow=50%\n").unwrap();
    std::fs::write(fixture.0.join("artmd.ini"), format!(
        "[GI]\nFoundation=1x1\nBibShape=BIB\nIdleAnim=IDLE\nIdleAnimDamaged=DAMAGED\nIdleAnimX=4\n\
         [IDLE]\nRate=900\nNormalized=no\nEnd=3\nLoopEnd=3\nLoopCount={}\nShadow=yes\n\
         [DAMAGED]\nStart=1\nRate=0\nEnd=3\nLoopEnd=3\nLoopCount=-1\nShadow=yes\n",
         if finite { 1 } else { -1 })).unwrap();
    shp(
        &fixture,
        "gi.shp",
        &[
            (0, 0, [1, 0]),
            (0, 0, [2, 0]),
            (0, 2, [1, 0]),
            (0, 3, [1, 0]),
        ],
    );
    shp(
        &fixture,
        "bib.shp",
        &[
            (0, 1, [3, 0]),
            (0, 1, [4, 0]),
            (1, 2, [1, 0]),
            (1, 3, [1, 0]),
        ],
    );
    shp(
        &fixture,
        "idle.shp",
        &[
            (0, 0, [5, 0]),
            (1, 0, [6, 0]),
            (2, 0, [7, 0]),
            (0, 2, [1, 0]),
            (1, 2, [1, 0]),
            (2, 2, [1, 0]),
        ],
    );
    shp(
        &fixture,
        "damaged.shp",
        &[
            (0, 0, [8, 0]),
            (1, 0, [9, 0]),
            (2, 0, [10, 0]),
            (0, 3, [1, 0]),
            (1, 3, [1, 0]),
            (2, 3, [1, 0]),
        ],
    );
    let install = Arc::new(fixture.install());
    (fixture, install)
}

fn session(install: Arc<Install>) -> BuildingActivitySession {
    BuildingActivitySession::open(
        install,
        &IniFile::from_str("[Map]\nTheater=TEMPERATE\n"),
        false,
        None,
        None,
        "GI",
        &|| false,
    )
    .unwrap()
}

fn index(image: &DecodedImage, x: i32, y: i32) -> u8 {
    let x = x - image.info.offset[0];
    let y = y - image.info.offset[1];
    if x < 0 || y < 0 || x >= image.info.width as i32 || y >= image.info.height as i32 {
        return 0;
    }
    image.indices[y as usize * image.info.width as usize + x as usize]
}

#[test]
fn actual_scenario_owner_samples_body_bib_activity_and_matching_shadow() {
    let (_fixture, install) = fixture(false);
    let session = session(install);
    let first = session.sample(256, false, 0, &|| false).unwrap();
    assert_eq!(first.slots.len(), 1);
    assert_eq!(first.slots[0].sample.frame, Some(0));
    assert_eq!(index(&first.pose.body, 0, 0), 1);
    assert_eq!(index(&first.pose.body, 0, 1), 3);
    assert_eq!(index(&first.pose.body, 4, 0), 5);
    let next = session.sample(256, false, 2, &|| false).unwrap();
    assert_eq!(next.slots[0].sample.frame, Some(1));
    assert_eq!(index(&next.pose.body, 0, 0), 1);
    assert_eq!(index(&next.pose.body, 0, 1), 3);
    assert_eq!(index(&next.pose.body, 5, 0), 6);
    assert_eq!(index(next.pose.shadow.as_ref().unwrap(), 5, 2), 1);
    assert_ne!(first.pose.body.rgba, next.pose.body.rgba);
    let repeated = session.sample(256, false, 0, &|| false).unwrap();
    assert_eq!(first.pose.body.rgba, repeated.pose.body.rgba);
    assert_eq!(
        first.pose.shadow.unwrap().rgba,
        repeated.pose.shadow.unwrap().rgba
    );
}

#[test]
fn damage_selects_authored_body_bib_and_nonzero_start_rate_zero_slot() {
    let (_fixture, install) = fixture(false);
    let session = session(install);
    for tick in [0, 1, 3, 100] {
        let sample = session.sample(128, false, tick, &|| false).unwrap();
        assert!(sample.damaged);
        assert_eq!(sample.body_frame, 1);
        assert_eq!(index(&sample.pose.body, 0, 0), 2);
        assert_eq!(index(&sample.pose.body, 0, 1), 4);
        assert_eq!(sample.slots[0].sample.frame, Some(1));
        assert_eq!(index(&sample.pose.body, 5, 0), 9);
        assert_eq!(index(sample.pose.shadow.as_ref().unwrap(), 5, 3), 1);
    }
}

#[test]
fn completed_activity_removes_old_pixels_and_seeking_back_restores_them() {
    let (_fixture, install) = fixture(true);
    let session = session(install);
    let end = session.sample(256, false, 20, &|| false).unwrap();
    assert_eq!(end.slots[0].sample.frame, None);
    assert_eq!(index(&end.pose.body, 4, 0), 0);
    assert_eq!(index(&end.pose.body, 0, 0), 1);
    assert_eq!(index(end.pose.shadow.as_ref().unwrap(), 4, 2), 0);
    let start = session.sample(256, false, 0, &|| false).unwrap();
    assert_eq!(index(&start.pose.body, 4, 0), 5);
}

#[test]
fn cancellation_and_tick_limits_never_poison_next_seek() {
    let (_fixture, install) = fixture(false);
    let session = session(install);
    assert!(session.sample(256, false, 4097, &|| false).is_err());
    assert!(session.sample(256, false, 0, &|| true).is_err());
    let polls = Cell::new(0);
    assert!(
        session
            .sample(256, false, 100, &|| {
                polls.set(polls.get() + 1);
                polls.get() >= 10
            })
            .is_err()
    );
    assert_eq!(
        session.sample(256, false, 2, &|| false).unwrap().slots[0]
            .sample
            .frame,
        Some(1)
    );
}

#[test]
fn two_native_slots_keep_independent_frames_and_offsets() {
    let (fixture, _) = fixture(false);
    let path = fixture.0.join("artmd.ini");
    let art = std::fs::read_to_string(&path).unwrap().replace(
        "IdleAnim=IDLE\nIdleAnimDamaged=DAMAGED\nIdleAnimX=4",
        "ActiveAnim=IDLE\nActiveAnimX=4\nIdleAnim=DAMAGED\nIdleAnimX=8",
    );
    std::fs::write(path, art).unwrap();
    let session = session(Arc::new(fixture.install()));
    let sample = session.sample(256, false, 2, &|| false).unwrap();
    assert_eq!(sample.slots.len(), 2);
    let frames: std::collections::BTreeMap<_, _> = sample
        .slots
        .iter()
        .map(|slot| {
            (
                slot.sample.metadata.animation_type.as_str(),
                slot.sample.frame,
            )
        })
        .collect();
    assert_eq!(frames["IDLE"], Some(1));
    assert_eq!(frames["DAMAGED"], Some(1));
    assert_ne!(sample.slots[0].native_slot, sample.slots[1].native_slot);
    assert_eq!(index(&sample.pose.body, 5, 0), 6);
    assert_eq!(index(&sample.pose.body, 9, 0), 9);
    let later = session.sample(256, false, 3, &|| false).unwrap();
    assert_eq!(index(&later.pose.body, 6, 0), 7);
    assert_eq!(index(&later.pose.body, 9, 0), 9);
}

#[test]
fn scenario_image_override_is_used_instead_of_installation_body() {
    let (fixture, _) = fixture(false);
    let path = fixture.0.join("artmd.ini");
    let art = std::fs::read_to_string(&path).unwrap()
        + "\n[ALT]\nIdleAnim=IDLE\nIdleAnimX=4\nBibShape=BIB\n";
    std::fs::write(path, art).unwrap();
    shp(
        &fixture,
        "alt.shp",
        &[
            (0, 0, [11, 0]),
            (0, 0, [12, 0]),
            (0, 2, [1, 0]),
            (0, 3, [1, 0]),
        ],
    );
    let session = BuildingActivitySession::open(
        Arc::new(fixture.install()),
        &IniFile::from_str("[Map]\nTheater=TEMPERATE\n[GI]\nImage=ALT\n"),
        false,
        None,
        None,
        "GI",
        &|| false,
    )
    .unwrap();
    assert_eq!(session.body_name.as_deref(), Some("ALT.SHP"));
    assert_eq!(
        index(
            &session.sample(256, false, 0, &|| false).unwrap().pose.body,
            0,
            0
        ),
        11
    );
}

#[test]
fn malformed_current_frame_fails_instead_of_publishing_partial_composite() {
    let (fixture, _) = fixture(false);
    let path = fixture.0.join("idle.shp");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
    std::fs::write(path, bytes).unwrap();
    let session = session(Arc::new(fixture.install()));
    let error = session
        .sample(256, false, 0, &|| false)
        .err()
        .expect("corrupt current frame must fail");
    assert!(format!("{error:#}").contains("Decode activity SHP"));
}

#[test]
fn shared_shp_and_bib_use_each_buildings_retained_palette_in_map_and_activity() {
    use crate::map_resources::{AresMode, MapResources};

    let (fixture, _) = fixture(false);
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        "[BuildingTypes]\n0=MISSING\n1=FIRST\n2=SECOND\n3=GROUND\n4=EMPTY\n\
         [MISSING]\nStrength=256\n[FIRST]\nStrength=256\nImage=ORIGINAL\n\
         [SECOND]\nStrength=256\n[GROUND]\nStrength=256\n[EMPTY]\nStrength=256\n\
         [Animations]\n0=IDLE\n",
    )
    .unwrap();
    let mut art = String::from("[ORIGINAL]\nPalette=first\n[IDLE]\nLoopEnd=3\n");
    for (id, image, flags) in [
        ("MISSING", "GI", "Palette=missing"),
        ("CHANGED", "GI", ""),
        ("SECOND", "GI", "Palette=second"),
        ("GROUND", "GI", "Palette=first\nTerrainPalette=yes"),
        ("EMPTY", "BLANK", "Palette=first"),
    ] {
        art.push_str(&format!(
            "[{id}]\nImage={image}\n{flags}\nBibShape=BIB\nIdleAnim=IDLE\nIdleAnimX=4\n"
        ));
    }
    std::fs::write(fixture.0.join("artmd.ini"), art).unwrap();
    shp(&fixture, "blank.shp", &[(0, 0, [0, 0]); 4]);
    for (name, value) in [("first", 10u8), ("second", 20), ("iso", 30)] {
        std::fs::write(fixture.0.join(format!("{name}tem.pal")), [value; 768]).unwrap();
    }
    for (ares, second) in [
        (AresMode::Off, [12, 0, 0, 255]),
        (AresMode::On, [80, 80, 80, 255]),
    ] {
        let resources = MapResources {
            ares,
            ..Default::default()
        };
        let install =
            Arc::new(Install::open_with_resources(&fixture.0, Some(resources), &|| false).unwrap());
        let map = IniFile::from_str("[Map]\nTheater=TEMPERATE\n[FIRST]\nImage=CHANGED\n");
        let session = BuildingActivitySession::open(
            install.clone(),
            &map,
            false,
            None,
            None,
            "FIRST",
            &|| false,
        )
        .unwrap();
        let sprites = crate::sprites::SpritePalette::load(&install, &session.catalog);
        for (id, expected) in [
            ("MISSING", [12, 0, 0, 255]),
            ("FIRST", [40, 40, 40, 255]),
            ("SECOND", second),
            ("GROUND", [120, 120, 120, 255]),
            ("EMPTY", [40, 40, 40, 255]),
        ] {
            let object = &sprites.objects[&("Structures".to_owned(), id.to_owned())];
            let pixels = visible_pixels(object.image(0));
            if id == "EMPTY" {
                assert!(!pixels.contains_key(&(0, 0)));
            } else {
                assert_eq!(pixels[&(0, 0)], expected, "{ares:?} {id} body");
            }
            let mut bib = expected;
            if expected == [12, 0, 0, 255] {
                bib[0] = 36; // The ordinary unit palette uses a gradient.
            }
            assert_eq!(pixels[&(0, 1)], bib, "{ares:?} {id} bib");
            let live = BuildingActivitySession::open(
                install.clone(),
                &map,
                false,
                None,
                None,
                id,
                &|| false,
            )
            .unwrap();
            let sample = live.sample(256, false, 0, &|| false).unwrap();
            assert_eq!(pixels, visible_pixels(&sample.pose.body), "{ares:?} {id}");
        }
    }
}

#[test]
fn native_zero_frame_matches_published_static_composition_and_retains_no_history() {
    let (_fixture, install) = fixture(false);
    let session = session(install.clone());
    let sprites = crate::sprites::SpritePalette::load(&install, &session.catalog);
    let published = &sprites.objects[&("Structures".to_owned(), "GI".to_owned())];
    let image = session.sample(256, false, 0, &|| false).unwrap();
    assert_eq!(image.pose.body.rgba, published.image(0).rgba);
    assert_eq!(image.pose.body.info.offset, published.image(0).info.offset);
    assert_eq!(
        image.pose.shadow.as_ref().unwrap().rgba,
        published.shadow.as_ref().unwrap().rgba
    );
    let weak = Arc::downgrade(&image.pose.body);
    drop(image);
    assert!(
        weak.upgrade().is_none(),
        "session must not retain output images"
    );
    assert_eq!(
        index(
            &session.sample(256, false, 2, &|| false).unwrap().pose.body,
            5,
            0
        ),
        6
    );
}

#[test]
fn attachment_only_blackout_and_transparent_low_power_frames_are_valid() {
    let (fixture, _) = fixture(false);
    let rules_path = fixture.0.join("rulesmd.ini");
    let rules = std::fs::read_to_string(&rules_path)
        .unwrap()
        .replace("Strength=256", "Strength=256\nPoweredSpecial=yes");
    std::fs::write(&rules_path, rules).unwrap();
    let art_path = fixture.0.join("artmd.ini");
    let art = std::fs::read_to_string(&art_path)
        .unwrap()
        .replace("BibShape=BIB\n", "")
        .replace(
            "Foundation=1x1",
            "Foundation=1x1\nLowPower=DAMAGED\nLowPowerX=8",
        );
    std::fs::write(&art_path, &art).unwrap();
    // A declared body can be absent: normal/blackout attachments still draw.
    std::fs::remove_file(fixture.0.join("gi.shp")).unwrap();
    let first = session(Arc::new(fixture.install()))
        .sample(256, true, 0, &|| false)
        .unwrap();
    assert_eq!(index(&first.pose.body, 4, 0), 5);
    assert_eq!(index(&first.pose.body, 9, 0), 9);
    // Blank-but-valid low power is distinct from a corrupt/missing asset.
    shp(
        &fixture,
        "damaged.shp",
        &[
            (0, 0, [0, 0]),
            (1, 0, [0, 0]),
            (2, 0, [0, 0]),
            (0, 3, [0, 0]),
            (1, 3, [0, 0]),
            (2, 3, [0, 0]),
        ],
    );
    let blank = session(Arc::new(fixture.install()))
        .sample(256, true, 0, &|| false)
        .unwrap();
    assert_eq!(index(&blank.pose.body, 4, 0), 5);
    assert_eq!(
        blank
            .slots
            .iter()
            .find(|s| s.native_slot == 19)
            .unwrap()
            .sample
            .drawable_frame,
        Some(1)
    );
    assert_eq!(index(&blank.pose.body, 9, 0), 0);
}

#[test]
fn missing_picture_root_does_not_fall_back_to_existing_shp() {
    let (fixture, _) = fixture(false);
    let path = fixture.0.join("artmd.ini");
    let art = std::fs::read_to_string(&path)
        .unwrap()
        .replace("[IDLE]\n", "[IDLE]\nPicture=oversized.webp\n");
    std::fs::write(path, art).unwrap();
    // A declared but missing Picture must not silently use the present SHP.
    let error = BuildingActivitySession::open(
        Arc::new(fixture.install()),
        &IniFile::from_str("[Map]\nTheater=TEMPERATE\n"),
        false,
        None,
        None,
        "GI",
        &|| false,
    )
    .err()
    .expect("Missing Picture must be rejected");
    assert!(format!("{error:#}").contains("Picture"));
}

#[test]
fn completed_attachment_only_building_returns_empty_and_can_seek_back() {
    let (fixture, _) = fixture(true);
    let art_path = fixture.0.join("artmd.ini");
    let art = std::fs::read_to_string(&art_path)
        .unwrap()
        .replace("BibShape=BIB\n", "");
    std::fs::write(&art_path, art).unwrap();
    std::fs::remove_file(fixture.0.join("gi.shp")).unwrap();
    let session = session(Arc::new(fixture.install()));
    let first = session.sample(256, false, 0, &|| false).unwrap();
    assert!(
        first
            .pose
            .body
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] != 0)
    );
    for blackout in [false, true] {
        let end = session.sample(256, blackout, 100, &|| false).unwrap();
        assert!(end.slots.iter().all(|slot| slot.sample.frame.is_none()));
        assert_eq!(
            [end.pose.body.info.width, end.pose.body.info.height],
            [1, 1]
        );
        assert_eq!(end.pose.body.rgba, [0; 4]);
        assert_eq!(end.pose.body.indices, [0]);
        assert!(end.pose.shadow.is_none());
    }
    let again = session.sample(256, false, 0, &|| false).unwrap();
    assert_eq!(again.pose.body.rgba, first.pose.body.rgba);
}

fn visible_pixels(image: &DecodedImage) -> std::collections::BTreeMap<(i32, i32), [u8; 4]> {
    image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(at, pixel)| {
            (pixel[3] != 0).then_some((
                (
                    image.info.offset[0] + (at % image.info.width as usize) as i32,
                    image.info.offset[1] + (at / image.info.width as usize) as i32,
                ),
                *pixel,
            ))
        })
        .collect()
}

fn replace_shp_with_picture(
    fixture: &Fixture,
    install: &Install,
    name: &str,
    count: usize,
    scale: u32,
) {
    let width = 16 * scale;
    let height = 8 * scale;
    let frames: Vec<_> = (0..count)
        .map(|index| {
            let image = crate::sprites::decode_shp_frame(
                install,
                &format!("{name}.shp"),
                &install.theater.unit_palette,
                index,
            )
            .unwrap();
            let mut rgba = vec![0; (width * height * 4) as usize];
            for ((x, y), pixel) in visible_pixels(&image) {
                for dy in 0..scale {
                    for dx in 0..scale {
                        let x = (x + 8) as u32 * scale + dx;
                        let y = (y + 4) as u32 * scale + dy;
                        let at = ((y * width + x) * 4) as usize;
                        rgba[at..at + 4].copy_from_slice(&pixel);
                    }
                }
            }
            rgba
        })
        .collect();
    std::fs::write(
        fixture.0.join(format!("{name}.png")),
        vera20k_core::assets::picture_file::encode_frames(width, height, &frames).unwrap(),
    )
    .unwrap();
    std::fs::remove_file(fixture.0.join(format!("{name}.shp"))).unwrap();
}

#[test]
fn picture_body_bib_and_activity_keep_native_clock_offsets_damage_and_shadows() {
    let (fixture, install) = fixture(false);
    let shp = session(install.clone());
    let states = [(256, 0), (256, 2), (256, 4), (128, 0), (128, 4)];
    let expected: Vec<_> = states
        .iter()
        .map(|&(health, tick)| shp.sample(health, false, tick, &|| false).unwrap())
        .collect();
    for (name, count) in [("gi", 4), ("bib", 4), ("idle", 6), ("damaged", 6)] {
        replace_shp_with_picture(&fixture, &install, name, count, 2);
    }
    let path = fixture.0.join("artmd.ini");
    let art = std::fs::read_to_string(&path)
        .unwrap()
        .replace("[GI]\n", "[GI]\nPicture=gi.png\nPictureSize=16,8\n")
        .replace("[IDLE]\n", "[IDLE]\nPicture=idle.png\nPictureSize=16,8\n")
        .replace(
            "[DAMAGED]\n",
            "[DAMAGED]\nPicture=damaged.png\nPictureSize=16,8\n",
        );
    std::fs::write(
        path,
        format!("{art}\n[BIB]\nPicture=wrong-must-not-load.png\nPictureSize=1,1\n"),
    )
    .unwrap();
    let picture = session(Arc::new(fixture.install()));
    let sprites = crate::sprites::SpritePalette::load(&picture.install, &picture.catalog);
    let published = &sprites.objects[&("Structures".to_owned(), "GI".to_owned())];
    for ((health, tick), expected) in states.into_iter().zip(expected) {
        let actual = picture.sample(health, false, tick, &|| false).unwrap();
        if tick == 0 {
            let state = picture
                .catalog
                .building_appearance("GI")
                .unwrap()
                .select(health);
            let published = published.for_building_state(state).unwrap();
            assert_eq!(
                visible_pixels(published.image(0)),
                visible_pixels(&actual.pose.body)
            );
            assert_eq!(
                published.shadow.as_ref().map(|image| visible_pixels(image)),
                actual
                    .pose
                    .shadow
                    .as_ref()
                    .map(|image| visible_pixels(image))
            );
        }
        assert_eq!(actual.body_frame, expected.body_frame);
        assert_eq!(actual.damaged, expected.damaged);
        assert_eq!(actual.slots.len(), expected.slots.len());
        for (actual, expected) in actual.slots.iter().zip(&expected.slots) {
            assert_eq!(actual.native_slot, expected.native_slot);
            assert_eq!(actual.sample, expected.sample);
        }
        assert_eq!(
            visible_pixels(&actual.pose.body),
            visible_pixels(&expected.pose.body),
            "Picture body/bib/activity differs at health {health}, tick {tick}"
        );
        assert_eq!(
            actual
                .pose
                .shadow
                .as_ref()
                .map(|image| visible_pixels(image)),
            expected
                .pose
                .shadow
                .as_ref()
                .map(|image| visible_pixels(image)),
            "Picture shadow differs at health {health}, tick {tick}"
        );
    }
}

#[test]
fn picture_activity_attaches_to_shp_body_without_changing_other_slots() {
    let (fixture, install) = fixture(false);
    let original = session(install.clone())
        .sample(256, false, 4, &|| false)
        .unwrap();
    replace_shp_with_picture(&fixture, &install, "idle", 6, 1);
    let path = fixture.0.join("artmd.ini");
    let art = std::fs::read_to_string(&path)
        .unwrap()
        .replace("[IDLE]\n", "[IDLE]\nPicture=idle.png\nPictureSize=16,8\n");
    std::fs::write(path, art).unwrap();
    let mixed = session(Arc::new(fixture.install()))
        .sample(256, false, 4, &|| false)
        .unwrap();
    assert_eq!(mixed.slots[0].sample, original.slots[0].sample);
    assert_eq!(
        visible_pixels(&mixed.pose.body),
        visible_pixels(&original.pose.body)
    );
    assert_eq!(
        mixed
            .pose
            .shadow
            .as_ref()
            .map(|image| visible_pixels(image)),
        original
            .pose
            .shadow
            .as_ref()
            .map(|image| visible_pixels(image))
    );
}

#[test]
fn odd_picture_count_uses_absolute_frame_plus_half_for_shadow() {
    let (fixture, install) = fixture(false);
    replace_shp_with_picture(&fixture, &install, "idle", 5, 1);
    let path = fixture.0.join("artmd.ini");
    let art = std::fs::read_to_string(&path)
        .unwrap()
        .replace("[IDLE]\n", "[IDLE]\nPicture=idle.png\nPictureSize=16,8\n");
    std::fs::write(path, art).unwrap();
    let session = session(Arc::new(fixture.install()));
    // Tick zero is construction and tick one keeps the first-AI guard. With
    // Rate=900, tick three draws frame two; tick four has already looped.
    let result = session.sample(256, false, 3, &|| false).unwrap();
    assert_eq!(result.slots[0].sample.metadata.raw_shp_frame_count, 5);
    assert_eq!(result.slots[0].sample.metadata.effective_end, 3);
    assert_eq!(result.slots[0].sample.metadata.effective_loop_end, 3);
    assert_eq!(result.slots[0].sample.drawable_frame, Some(2));
    // Absolute frame 2 + floor(physical count 5 / 2) = shadow frame 4.
    // Testing index < count/2 would incorrectly discard this valid shadow.
    assert_eq!(index(result.pose.shadow.as_ref().unwrap(), 5, 2), 1);
    let looped = session.sample(256, false, 4, &|| false).unwrap();
    assert_eq!(looped.slots[0].sample.drawable_frame, Some(0));
}

#[test]
fn picture_missing_optional_bib_keeps_body_but_corrupt_bib_is_an_error() {
    for corrupt in [false, true] {
        let (fixture, install) = fixture(false);
        replace_shp_with_picture(&fixture, &install, "gi", 4, 1);
        std::fs::remove_file(fixture.0.join("bib.shp")).unwrap();
        if corrupt {
            std::fs::write(fixture.0.join("bib.png"), b"not an image").unwrap();
        }
        let path = fixture.0.join("artmd.ini");
        let art = std::fs::read_to_string(&path)
            .unwrap()
            .replace("[GI]\n", "[GI]\nPicture=gi.png\nPictureSize=16,8\n");
        std::fs::write(path, art).unwrap();
        let result = BuildingActivitySession::open(
            Arc::new(fixture.install()),
            &IniFile::from_str("[Map]\nTheater=TEMPERATE\n"),
            false,
            None,
            None,
            "GI",
            &|| false,
        );
        if corrupt {
            assert!(
                result.is_err(),
                "a corrupt present Bib is not an absent optional Bib"
            );
            continue;
        }
        let session = result.unwrap();
        assert!(session.pictures[&("NamedBib".into(), "BIB".into())].is_none());
        let sampled = session.sample(256, false, 0, &|| false).unwrap();
        assert_eq!(index(&sampled.pose.body, 0, 1), 0);
        assert!(!visible_pixels(&sampled.pose.body).is_empty());
        let sprites = crate::sprites::SpritePalette::load(&session.install, &session.catalog);
        let published = &sprites.objects[&("Structures".into(), "GI".into())];
        assert_eq!(
            visible_pixels(published.image(0)),
            visible_pixels(&sampled.pose.body)
        );
    }
}

#[test]
fn picture_animation_uses_own_declaration_not_image_alias() {
    let (fixture, install) = fixture(false);
    let expected = session(install.clone())
        .sample(256, false, 2, &|| false)
        .unwrap();
    replace_shp_with_picture(&fixture, &install, "idle", 6, 1);
    let path = fixture.0.join("artmd.ini");
    let art = std::fs::read_to_string(&path).unwrap().replace(
        "[IDLE]\n",
        "[IDLE]\nImage=OTHER\nPicture=idle.png\nPictureSize=16,8\n",
    );
    std::fs::write(path, format!("{art}\n[OTHER]\nPicture=must-not-load.png\n")).unwrap();
    let actual = session(Arc::new(fixture.install()))
        .sample(256, false, 2, &|| false)
        .unwrap();
    assert_eq!(actual.slots[0].sample, expected.slots[0].sample);
    assert_eq!(
        visible_pixels(&actual.pose.body),
        visible_pixels(&expected.pose.body)
    );
    assert_eq!(
        actual
            .pose
            .shadow
            .as_ref()
            .map(|image| visible_pixels(image)),
        expected
            .pose
            .shadow
            .as_ref()
            .map(|image| visible_pixels(image)),
    );
}
