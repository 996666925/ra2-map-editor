use super::*;

#[test]
fn building_shp_turrets_use_rules_names_parent_palette_offsets_and_facing_frames() {
    let fixture = Fixture::new();
    write_shp_frames(&fixture, "gi.shp", &[([1, 2], [1, 0]), ([2, 2], [1, 0])]);
    let frames: Vec<_> = (0..32).map(|frame| ([1, 2], [frame + 3, 0])).collect();
    write_shp_frames(&fixture, "gunpic.shp", &frames);
    let mut palette = std::fs::read(fixture.0.join("unittem.pal")).unwrap();
    for index in 3..35 {
        palette[index * 3] = index as u8;
    }
    std::fs::write(fixture.0.join("unittem.pal"), palette).unwrap();
    std::fs::write(fixture.0.join("anim.pal"), [63; 768]).unwrap();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=GUN\n1=ARTONLY\n2=DISABLED\n3=UNLISTED\n4=MISSING\n\
          [Animations]\n0=GUNTUR\n1=ARTTUR\n2=ABSENT\n\
          [GUN]\nImage=GI\nTurret=yes\nTurretAnim=GUNTUR\nTurretAnimX=7\nTurretAnimY=-10\nTurretAnimYSort=7\nTurretAnimZAdjust=-30\n\
          [ARTONLY]\nImage=GI\nTurret=yes\n\
          [DISABLED]\nImage=GI\nTurretAnim=GUNTUR\n\
          [UNLISTED]\nImage=GI\nTurret=yes\nTurretAnim=UNLISTEDTUR\n\
          [MISSING]\nImage=GI\nTurret=yes\nTurretAnim=ABSENT\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GI]\nTurretAnim=ARTTUR\n\
          [GUNTUR]\nImage=GUNPIC\nXDrawOffset=3\nYDrawOffset=4\n\
          [ARTTUR]\nImage=GUNPIC\n\
          [UNLISTEDTUR]\nImage=GUNPIC\n",
    )
    .unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let gun = &sprites.objects[&("Structures".into(), "GUN".into())];
    let turret = gun.shp_turret.as_ref().unwrap();
    assert_eq!((turret.y_sort, turret.z_adjust), (7, -30));
    assert_eq!(turret.pixel_offset, [7, -10]);
    assert_eq!(turret.world_offset, [-55, -115]);
    assert_eq!(turret.y_draw_offset, 4);
    assert!(!turret.flat);
    assert_eq!([turret.body.info.width, turret.body.info.height], [2, 1]);
    assert_eq!(gun.facings.len(), 32);
    for (facing, frame) in [(0, 28), (64, 20), (128, 12), (192, 4), (224, 0)] {
        assert_eq!(turret.image(facing).info.index, usize::from(frame));
        let image = gun.image(facing);
        assert_eq!(image.info.offset, [-1, -6]);
        let turret_pixel = 10 * 4; // (-1, 0) crop + (7, -10) RULES + (3, 4) ART.
        assert_eq!(
            &image.rgba[turret_pixel..turret_pixel + 4],
            &[(frame + 3) * 4, 0, 0, 255],
            "facing {facing} must hold SHP frame {frame} in the building palette"
        );
        let body_pixel = 6 * image.info.width as usize * 4;
        assert_eq!(&image.rgba[body_pixel..body_pixel + 4], &[60, 80, 100, 255]);
    }
    assert_eq!(gun.shadow.as_ref().unwrap().info.offset, [0, 0]);
    for id in ["ARTONLY", "DISABLED", "UNLISTED", "MISSING"] {
        let image = sprites.objects[&("Structures".into(), id.into())].image(0);
        assert_eq!([image.info.width, image.info.height], [2, 1], "{id}");
    }
}

#[test]
fn phobos_building_turret_uses_first_idle_frame_for_each_facing() {
    let fixture = Fixture::with_shp_turret();
    let path = fixture.0.join("rulesmd.ini");
    let text = std::fs::read_to_string(&path).unwrap().replace(
        "TurretAnim=GUNTUR",
        "TurretAnim=GUNTUR\nTurretAnim.IdleFrames=2",
    );
    std::fs::write(path, format!("{text}\n[General]\nPhobos=yes\n")).unwrap();
    write_shp_frames(&fixture, "guntur.shp", &[([1, 2], [3, 0]); 128]);
    let mut anim = vec![0; 768];
    anim[9..12].copy_from_slice(&[10, 20, 30]);
    std::fs::write(fixture.0.join("anim.pal"), anim).unwrap();
    let mut unit = std::fs::read(fixture.0.join("unittem.pal")).unwrap();
    unit[9..12].copy_from_slice(&[30, 20, 10]);
    std::fs::write(fixture.0.join("unittem.pal"), unit).unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    assert!(catalog.phobos);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let turret = sprites.objects[&("Structures".into(), "GUN".into())]
        .shp_turret
        .as_ref()
        .unwrap();
    for (step, frame) in vera20k_core::util::direction_tables::DRAGON_FRAME_TABLE
        .iter()
        .enumerate()
    {
        assert_eq!(turret.facings[step].info.index, *frame as usize * 2);
        assert_eq!(&turret.facings[step].rgba[..4], &[120, 80, 40, 255]);
    }
    assert!(turret.remap);
}

#[test]
fn turret_start_and_global_palette_apply_to_all_facings_and_shadow_frames() {
    let fixture = Fixture::with_shp_turret();
    let frames: Vec<_> = (0..128)
        .map(|frame| {
            (
                [1, 2],
                [
                    if frame < 32 {
                        3
                    } else if frame < 64 {
                        4
                    } else {
                        1
                    },
                    0,
                ],
            )
        })
        .collect();
    write_shp_frames(&fixture, "guntur.shp", &frames);
    let path = fixture.0.join("artmd.ini");
    let art = std::fs::read_to_string(&path).unwrap().replace(
        "LoopEnd=32",
        "Start=32\nEnd=64\nLoopEnd=64\nShadow=yes\nShouldUseCellDrawer=no\nTranslucency=50",
    );
    std::fs::write(&path, art).unwrap();
    let mut anim = vec![0; 768];
    anim[12..15].copy_from_slice(&[0, 0, 50]);
    std::fs::write(fixture.0.join("anim.pal"), anim).unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let turret = sprites.objects[&("Structures".into(), "GUN".into())]
        .shp_turret
        .as_ref()
        .unwrap();
    for (step, frame) in vera20k_core::util::direction_tables::DRAGON_FRAME_TABLE
        .iter()
        .enumerate()
    {
        assert_eq!(turret.facings[step].info.index, *frame as usize + 32);
        assert_eq!(&turret.facings[step].rgba[..4], &[0, 0, 200, 255]);
        assert_eq!(turret.blend[step], 4);
        assert_eq!(
            turret.shadows[step].as_ref().unwrap().info.index,
            *frame as usize + 96
        );
    }
    assert!(!turret.remap);
    // Global AltPalette uses the theater unit palette, not the building's custom palette.
    let art = std::fs::read_to_string(&path).unwrap() + "AltPalette=yes\n";
    std::fs::write(path, art).unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let turret = sprites.objects[&("Structures".into(), "GUN".into())]
        .shp_turret
        .as_ref()
        .unwrap();
    assert_eq!(&turret.image(0).rgba[..4], &[0, 200, 0, 255]);
}

#[test]
fn building_art_anchor_stays_on_north_west_cell_for_all_foundations() {
    let fixture = Fixture::new();
    let mut rules = String::from("[BuildingTypes]\n");
    let mut art = String::new();
    for (index, foundation) in ["1x1", "3x2", "2x3", "3x3"].iter().enumerate() {
        let id = format!("BUILD{index}");
        rules.push_str(&format!("{index}={id}\n"));
        art.push_str(&format!(
            "[{id}]\nFoundation={foundation}\nXDrawOffset=3\nYDrawOffset=4\n"
        ));
        write_shp_frames(
            &fixture,
            &format!("build{index}.shp"),
            &[([1, 2], [1, 0]), ([2, 3], [1, 0])],
        );
    }
    std::fs::write(fixture.0.join("rulesmd.ini"), rules).unwrap();
    std::fs::write(fixture.0.join("artmd.ini"), art).unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    for index in 0..4 {
        let building = &sprites.objects[&("Structures".into(), format!("BUILD{index}"))];
        assert_eq!(
            building.anchor,
            [3., -11.],
            "foundation must not translate art"
        );
        assert_eq!(building.image(0).info.offset, [-1, 0]);
        assert_eq!(building.shadow.as_ref().unwrap().info.offset, [0, 1]);
    }
}

#[test]
fn building_shadow_uses_companion_crop_and_nonzero_indices_and_respects_no_shadow() {
    let fixture = Fixture::new();
    let frames = [
        ([1, 2], [1, 0]), // Healthy body.
        ([1, 2], [1, 1]), // Damaged body.
        ([5, 6], [2, 0]), // Healthy shadow; palette index 2 is black.
        ([7, 8], [0, 1]), // Damaged shadow must not be selected.
    ];
    write_shp_frames(&fixture, "gi.shp", &frames);
    write_shp_frames(&fixture, "empty.shp", &[frames[0], ([5, 6], [0, 0])]);
    write_shp_frames(&fixture, "single.shp", &frames[..1]);
    write_shp_frames(&fixture, "broken.shp", &frames[..2]);
    let mut broken = std::fs::read(fixture.0.join("broken.shp")).unwrap();
    broken.truncate(broken.len() - 2); // Body readable, companion payload missing.
    std::fs::write(fixture.0.join("broken.shp"), broken).unwrap();
    std::fs::write(fixture.0.join("rulesmd.ini"), b"[BuildingTypes]\n0=GI\n1=DISABLED\n2=EMPTY\n3=SINGLE\n4=BROKEN\n[DISABLED]\nImage=GI\nNoShadow=yes\n").unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GI]\nXDrawOffset=3\nYDrawOffset=4\n",
    )
    .unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let building = &sprites.objects[&("Structures".into(), "GI".into())];
    assert_eq!(building.anchor, [3., -11.]);
    let body = building.image(0);
    assert_eq!(body.info.offset, [-1, 0]);
    assert_eq!(body.rgba, [60, 80, 100, 255, 0, 0, 0, 0]);
    let shadow = building.shadow.as_ref().unwrap();
    assert_eq!(shadow.info.index, 2);
    assert_eq!(shadow.info.offset, [3, 4]);
    assert_eq!((shadow.info.width, shadow.info.height), (2, 1));
    assert_eq!(shadow.rgba, [0, 0, 0, 128, 0, 0, 0, 0]);
    for id in ["DISABLED", "EMPTY", "SINGLE", "BROKEN"] {
        let object = &sprites.objects[&("Structures".into(), id.into())];
        assert!(object.shadow.is_none(), "{id} must not fabricate a shadow");
        assert_eq!(object.image(0).rgba[3], 255, "{id} body remains visible");
    }
}

#[test]
fn building_with_empty_body_uses_only_uncharged_super_art_for_thumbnail_and_map() {
    let fixture = Fixture::new();
    // NAMISL's generic body has a frame table but no rectangles or pixels.
    let mut blank = vec![0; 8 + 6 * 24];
    blank[2..8].copy_from_slice(&[4, 0, 4, 0, 6, 0]);
    std::fs::write(fixture.0.join("ngmisl.shp"), &blank).unwrap();
    std::fs::write(fixture.0.join("bare.shp"), &blank).unwrap();
    std::fs::write(fixture.0.join("broken.shp"), &blank[..8]).unwrap();
    write_shp_frames(
        &fixture,
        "ngmisl_e.shp",
        &[([1, 2], [1, 0]), ([3, 2], [1, 0])],
    );
    for phase in ["f", "g", "h"] {
        write_shp_frames(
            &fixture,
            &format!("ngmisl_{phase}.shp"),
            &[([0, 0], [2, 2]), ([0, 0], [2, 2])],
        );
    }
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=NAMISL\n1=BARE\n2=BROKEN\n\
          [Animations]\n0=NAMISL_E\n1=NAMISL_F\n2=NAMISL_G\n3=NAMISL_H\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[NAMISL]\nFoundation=3x3\nNewTheater=yes\nSuperAnim=NAMISL_E\nSuperAnimX=3\nSuperAnimY=2\n\
          SuperAnimTwo=NAMISL_F\nSuperAnimThree=NAMISL_G\nSuperAnimFour=NAMISL_H\n\
          [BROKEN]\nSuperAnim=NAMISL_E\n[NAMISL_E]\nNewTheater=yes\nShadow=yes\n\
          [NAMISL_F]\nShadow=yes\n[NAMISL_G]\nShadow=yes\n[NAMISL_H]\nShadow=yes\n",
    )
    .unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let building = &sprites.objects[&("Structures".into(), "NAMISL".into())];
    let image = building.image(0);
    let preview = sprites.get("Structures", "NAMISL").unwrap();
    assert!(std::sync::Arc::ptr_eq(
        preview.image.as_ref().unwrap(),
        image
    ));
    assert!(image.info.name.eq_ignore_ascii_case("ngmisl_e.shp"));
    assert_eq!(image.info.offset, [2, 2]);
    assert_eq!(building.anchor, [0., -15.]);
    assert_eq!(image.rgba[..4], [60, 80, 100, 255]);
    assert_eq!(building.shadow.as_ref().unwrap().info.offset, [4, 2]);
    for phase in ["NAMISL_F", "NAMISL_G", "NAMISL_H"] {
        assert!(sprites.get("Animations", phase).unwrap().image.is_some());
    }
    for id in ["BARE", "BROKEN"] {
        assert!(sprites.get("Structures", id).unwrap().image.is_none());
        assert!(
            !sprites
                .objects
                .contains_key(&("Structures".into(), id.into()))
        );
    }
}

#[test]
fn building_bib_and_opted_in_animation_shadows_keep_layer_offsets_without_double_darkening() {
    let fixture = Fixture::new();
    let frames = [([1, 2], [1, 0]), ([2, 2], [2, 0])];
    for name in ["gi.shp", "bib.shp", "glow.shp", "plain.shp", "flat.shp"] {
        write_shp_frames(&fixture, name, &frames);
    }
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=GI\n[Animations]\n0=GLOW\n1=PLAIN\n2=FLAT\n",
    )
    .unwrap();
    std::fs::write(fixture.0.join("artmd.ini"), b"[GI]\nBibShape=BIB\nActiveAnim=GLOW\nActiveAnimX=3\nActiveAnimY=2\nIdleAnim=PLAIN\nIdleAnimX=20\nSuperAnim=FLAT\nSuperAnimX=30\n[GLOW]\nShadow=yes\nXDrawOffset=2\nYDrawOffset=-7\n[PLAIN]\nShadow=no\n[FLAT]\nShadow=yes\nFlat=yes\n").unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let building = &sprites.objects[&("Structures".into(), "GI".into())];
    let shadow = building.shadow.as_ref().unwrap();
    assert_eq!(shadow.info.offset, [0, 0]);
    assert_eq!((shadow.info.width, shadow.info.height), (7, 3));
    let pixel = |x: usize, y: usize| &shadow.rgba[(y * 7 + x) * 4..(y * 7 + x + 1) * 4];
    assert_eq!(pixel(0, 0), [0, 0, 0, 128], "body and bib overlap once");
    assert_eq!(
        pixel(5, 2),
        [0, 0, 0, 128],
        "animation uses its own crop and slot/X offset"
    );
    assert_eq!(
        shadow
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] != 0)
            .count(),
        2
    );
}

#[test]
fn phobos_slots_select_building_scheme_cell_or_global_palette() {
    for (flag, expected, remap) in [
        ("", [60, 80, 100, 255], true),
        ("TheaterPalette=no", [60, 80, 100, 255], true),
        ("TheaterPalette=yes", [12, 20, 28, 255], false),
        ("ShouldUseCellDrawer=no", [252, 0, 252, 255], false),
        (
            "ShouldUseCellDrawer=no\nTheaterPalette=yes",
            [12, 20, 28, 255],
            false,
        ),
    ] {
        let fixture = Fixture::new();
        std::fs::write(
            fixture.0.join("rulesmd.ini"),
            b"[General]\nPhobos=yes\n[BuildingTypes]\n0=GI\n[Animations]\n0=GLOW\n",
        )
        .unwrap();
        std::fs::write(
            fixture.0.join("artmd.ini"),
            format!("[GI]\nActiveAnim=GLOW\n[GLOW]\nLoopEnd=1\n{flag}\n"),
        )
        .unwrap();
        write_shp_frames(&fixture, "glow.shp", &[([1, 2], [16, 0])]);
        for name in ["unittem.pal", "isotem.pal"] {
            let mut palette = std::fs::read(fixture.0.join(name)).unwrap();
            let color: [u8; 3] = palette[3..6].try_into().unwrap();
            palette[48..51].copy_from_slice(&color);
            std::fs::write(fixture.0.join(name), palette).unwrap();
        }
        let mut anim = vec![0; 768];
        anim[48..51].copy_from_slice(&[63, 0, 63]);
        std::fs::write(fixture.0.join("anim.pal"), anim).unwrap();
        let install = fixture.install();
        let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
        assert!(catalog.phobos);
        let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
        let building = &sprites.objects[&("Structures".into(), "GI".into())];
        assert_eq!(&building.image(0).rgba[..4], &expected, "{flag}");
        let ramp = [vera20k_core::assets::pal_file::Color::rgb(9, 18, 27); 16];
        let remapped = building.image(0).remapped_rgba(&ramp);
        assert_eq!(
            &remapped[..4],
            &if remap { [9, 18, 27, 255] } else { expected },
            "{flag}"
        );
    }
}

#[test]
fn map_building_attached_art_uses_parent_palette_and_tree_uses_theater_palette() {
    let fixture = Fixture::new();
    std::fs::copy(fixture.0.join("gi.shp"), fixture.0.join("glow.shp")).unwrap();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=GI\n[TerrainTypes]\n0=TREE\n[TREE]\nImage=GI\n[Animations]\n0=GLOW\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GI]\nActiveAnim=GLOW\n[GLOW]\nLoopStart=0\nLoopEnd=1\n",
    )
    .unwrap();
    let mut anim = vec![0; 768];
    anim[3..6].copy_from_slice(&[63, 0, 63]);
    std::fs::write(fixture.0.join("anim.pal"), anim).unwrap();
    let mut terrain = vec![0; 768];
    terrain[3..6].copy_from_slice(&[1, 2, 30]);
    std::fs::write(fixture.0.join("isotem.pal"), terrain).unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let building = &sprites.objects[&("Structures".into(), "GI".into())];
    assert_eq!(&building.image(0).rgba[..4], &[60, 80, 100, 255]);
    assert_eq!(building.anchor, [0., -15.]);
    assert_eq!(
        &sprites
            .get("Animations", "GLOW")
            .unwrap()
            .image
            .as_ref()
            .unwrap()
            .rgba[..4],
        &[252, 0, 252, 255]
    );
    let tree = &sprites.objects[&("Terrain".into(), "TREE".into())];
    assert_eq!(&tree.image(0).rgba[..4], &[4, 8, 120, 255]);
}

#[test]
fn building_health_samples_body_bib_attached_start_and_matching_shadows() {
    let fixture = Fixture::with_startup_archives();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=GI\n[GI]\nStrength=256\n\
          [Animations]\n0=IDLE\n1=IDLEDMG\n[AudioVisual]\nConditionYellow=50%\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GI]\nBibShape=BIB\nIdleAnim=IDLE\nIdleAnimDamaged=IDLEDMG\nIdleAnimX=4\n\
          [IDLE]\nStart=0\n[IDLEDMG]\nStart=1\nShadow=yes\nXDrawOffset=1\nYDrawOffset=2\n",
    )
    .unwrap();
    write_shp_frames(
        &fixture,
        "gi.shp",
        &[
            ([2, 2], [1, 0]),
            ([2, 2], [2, 0]),
            ([2, 4], [1, 0]),
            ([3, 4], [1, 0]),
        ],
    );
    write_shp_frames(
        &fixture,
        "bib.shp",
        &[
            ([2, 3], [3, 0]),
            ([2, 3], [4, 0]),
            ([2, 4], [1, 0]),
            ([3, 4], [1, 0]),
        ],
    );
    write_shp_frames(&fixture, "idle.shp", &[([2, 2], [5, 0])]);
    write_shp_frames(
        &fixture,
        "idledmg.shp",
        &[
            ([2, 2], [6, 0]),
            ([2, 2], [7, 0]),
            ([2, 2], [0, 0]),
            ([2, 2], [1, 0]),
        ],
    );
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let base = &sprites.objects[&("Structures".into(), "GI".into())];
    let rules = catalog.building_appearance("GI").unwrap();
    let normal = base.for_building_state(rules.select(129)).unwrap();
    let damaged = base.for_building_state(rules.select(128)).unwrap();
    assert!(std::ptr::eq(normal, base));
    assert!(std::ptr::eq(
        damaged,
        base.for_building_state(rules.select(64)).unwrap()
    ));
    let index_at = |image: &DecodedImage, x: i32, y: i32| {
        let x = (x - image.info.offset[0]) as usize;
        let y = (y - image.info.offset[1]) as usize;
        image.indices[y * image.info.width as usize + x]
    };
    assert_eq!(index_at(normal.image(0), 0, 0), 1);
    assert_eq!(index_at(normal.image(0), 0, 1), 3);
    assert_eq!(index_at(normal.image(0), 4, 0), 5);
    assert_eq!(index_at(damaged.image(0), 0, 0), 2);
    assert_eq!(index_at(damaged.image(0), 0, 1), 4);
    assert_eq!(index_at(damaged.image(0), 5, 2), 7);
    assert_eq!(normal.shadow.as_ref().unwrap().info.offset, [0, 2]);
    let shadow = damaged.shadow.as_ref().unwrap();
    assert_eq!(shadow.info.offset, [1, 0]);
    let alpha = |x: usize, y: usize| shadow.rgba[(y * shadow.info.width as usize + x - 1) * 4 + 3];
    assert_eq!(
        alpha(1, 2),
        128,
        "overlapping body and bib masks darken once"
    );
    assert_eq!(
        alpha(5, 0),
        128,
        "the animation shadow excludes visual YDrawOffset"
    );
}

#[test]
fn building_house_blackout_keeps_authored_body_and_swaps_only_powered_special_attachment() {
    let fixture = Fixture::with_startup_archives();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=GI\n1=ORDINARY\n[GI]\nStrength=256\nPoweredSpecial=yes\n\
          [ORDINARY]\nImage=GI\nStrength=256\nPowered=yes\n\
          [Animations]\n0=LIT\n1=LITDMG\n2=IDLE\n3=DARK\n4=DARKDMG\n\
          [AudioVisual]\nConditionYellow=50%\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GI]\nActiveAnim=LIT\nActiveAnimDamaged=LITDMG\nActiveAnimX=4\n\
          ActiveAnimPowered=no\nActiveAnimPoweredSpecial=yes\nIdleAnim=IDLE\nIdleAnimX=8\n\
          LowPower=DARK\nLowPowerDamaged=DARKDMG\nLowPowerX=4\n\
          [LIT]\nStart=0\n[LITDMG]\nStart=0\n[IDLE]\nStart=0\n[DARK]\nStart=0\n[DARKDMG]\nStart=0\n",
    )
    .unwrap();
    write_shp_frames(
        &fixture,
        "gi.shp",
        &[
            ([2, 2], [1, 0]),
            ([2, 2], [2, 0]),
            ([2, 3], [1, 0]),
            ([2, 3], [1, 0]),
        ],
    );
    for (name, index) in [
        ("lit", 3),
        ("litdmg", 4),
        ("idle", 5),
        ("dark", 6),
        ("darkdmg", 7),
    ] {
        write_shp_frames(&fixture, &format!("{name}.shp"), &[([2, 2], [index, 0])]);
    }
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let rules = catalog.building_appearance("GI").unwrap();
    let base = &sprites.objects[&("Structures".into(), "GI".into())];
    for (health, body, lit, dark) in [(256, 1, 3, 6), (128, 2, 4, 7)] {
        let selected = base.for_building_state(rules.select(health)).unwrap();
        let normal = selected.image(0);
        let blackout = selected.house_blackout.as_ref().unwrap();
        assert_eq!(blackout.body.info.index, normal.info.index);
        assert_eq!(blackout.body.info.offset, normal.info.offset);
        assert_eq!(blackout.body.info.source, normal.info.source);
        assert_eq!(normal.indices[0], body);
        assert_eq!(blackout.body.indices[0], body);
        assert_eq!(normal.indices[4], lit);
        assert_eq!(blackout.body.indices[4], dark);
        assert_eq!(normal.indices[8], 5);
        assert_eq!(blackout.body.indices[8], 5);
        assert_eq!(
            blackout.shadow.as_ref().unwrap().rgba,
            selected.shadow.as_ref().unwrap().rgba
        );
    }
    let ordinary = &sprites.objects[&("Structures".into(), "ORDINARY".into())];
    assert!(
        ordinary.house_blackout.is_none(),
        "ART flag alone cannot qualify the building"
    );
}
