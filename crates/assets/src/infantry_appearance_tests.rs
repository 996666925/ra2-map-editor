use crate::{
    catalog::Catalog,
    sprites::SpritePalette,
    test_support::{Fixture, write_shp},
};
use std::fs;

fn fixture(art: &[u8]) -> Fixture {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=GI\n[GI]\nImage=GI\n",
    )
    .unwrap();
    fs::write(fixture.0.join("artmd.ini"), art).unwrap();
    write_shp(&fixture.0.join("gi.shp"), 16);
    fixture
}

#[test]
fn retained_ready_plan_and_map_select_the_same_shp_frame_and_palette() {
    let fixture = fixture(b"[GI]\nSequence=TestSeq\nPalette=team\n[TestSeq]\nReady=2,1,1\n");
    let mut palette = [0; 768];
    palette[3..6].copy_from_slice(&[4, 5, 6]);
    fs::write(fixture.0.join("teamtem.pal"), palette).unwrap();
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    let sprites = SpritePalette::load(&install, &catalog);
    let object = &sprites.objects[&("Infantry".into(), "GI".into())];
    for (facing, expected) in [(0, 9), (64, 7), (224, 2)] {
        let plan = catalog
            .infantry_shp_plan("gi", "tem", "TEMPERATE", 0, facing, 0)
            .unwrap();
        assert_eq!(plan.image(), "GI");
        assert_eq!(plan.candidates().first().unwrap(), "GI.SHP");
        assert_eq!(plan.palette_filename(), Some("teamtem.pal"));
        assert!(!plan.uses_iso_palette_fallback());
        assert_eq!(plan.physical_frame(), expected);
        assert_eq!(plan.action_frame_count(), 1);
        assert_eq!(catalog.infantry_frame("GI", facing), Some(expected));
        let map = object.image(facing);
        assert!(map.info.name.eq_ignore_ascii_case(&plan.candidates()[0]));
        assert_eq!(map.info.index, expected);
        assert_eq!(&map.rgba[..4], &[16, 20, 24, 255]);
    }
}

#[test]
fn retained_walk_keeps_negative_stride_and_lists_only_positive_count_actions() {
    let fixture =
        fixture(b"[GI]\nSequence=TestSeq\n[TestSeq]\nReady=2,1,1\nWalk=12,3,-4\nCrawl=-1,2,0\n");
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    let actions: Vec<_> = catalog
        .infantry_shp_actions("GI")
        .into_iter()
        .map(|entry| (entry.action(), entry.name(), entry.frame_count()))
        .collect();
    assert_eq!(actions, [(0, "Ready", 1), (3, "Walk", 3), (6, "Crawl", 2)]);
    assert!(catalog.infantry_shp_actions("MISSING").is_empty());
    let plan = |action, facing, step| {
        catalog.infantry_shp_plan("GI", "tem", "TEMPERATE", action, facing, step)
    };
    // A negative native stride selects the same nondirectional frames for all facings.
    for facing in [0, 64, 224] {
        let walk = plan(3, facing, 2).unwrap();
        assert_eq!(walk.physical_frame(), 14);
        assert_eq!(walk.action_frame_count(), 3);
        assert_eq!(walk.palette_filename(), None);
    }
    assert!(plan(3, 0, 3).is_none());
    assert!(plan(1, 0, 0).is_none()); // Guard is an unpopulated record.
    assert!(plan(100, 0, 0).is_none());
    assert!(plan(6, 0, 0).is_none()); // Negative physical frame.
    assert_eq!(plan(6, 0, 1).unwrap().physical_frame(), 0);
}

#[test]
fn declared_picture_wins_over_retained_shp_action() {
    let fixture = fixture(
        b"[GI]\nPicture=unit.png\nPictureSize=1,1\nSequence=TestSeq\n[TestSeq]\nReady=2,1,1\n",
    );
    let picture =
        vera20k_core::assets::picture_file::encode_frames(1, 1, &[vec![52, 78, 104, 255]]).unwrap();
    fs::write(fixture.0.join("unit.png"), picture).unwrap();
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    assert_eq!(catalog.infantry_frame("GI", 0), Some(9));
    assert!(catalog.infantry_shp_actions("GI").is_empty());
    assert!(
        catalog
            .infantry_shp_plan("GI", "tem", "TEMPERATE", 0, 0, 0)
            .is_none()
    );
    let sprites = SpritePalette::load(&install, &catalog);
    let preview = sprites
        .get("Infantry", "GI")
        .unwrap()
        .image
        .as_ref()
        .unwrap();
    assert_eq!(preview.info.name, "unit.png");
}

#[test]
fn retained_plan_exposes_the_map_iso_palette_fallback() {
    let fixture = fixture(
        b"[GI]\nSequence=TestSeq\nPalette=missing.pal\nTerrainPalette=yes\n[TestSeq]\nReady=2,1,1\n",
    );
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    let plan = catalog
        .infantry_shp_plan("GI", "tem", "TEMPERATE", 0, 0, 0)
        .unwrap();
    assert_eq!(plan.palette_filename(), Some("missing.pal"));
    assert!(plan.uses_iso_palette_fallback());
    let sprites = SpritePalette::load(&install, &catalog);
    let object = &sprites.objects[&("Infantry".into(), "GI".into())];
    let color = install.theater.iso_palette.color(1);
    assert_eq!(
        &object.image(0).rgba[..4],
        &[color.r, color.g, color.b, 255]
    );
}
