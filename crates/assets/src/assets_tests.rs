use super::*;
use crate::test_support::Fixture;

// Tiny uncompressed frames with independent crops on a shared 4x4 canvas.
fn write_shp_frames(fixture: &Fixture, name: &str, frames: &[([u16; 2], [u8; 2])]) {
    let mut shp = Vec::new();
    for value in [0u16, 4, 4, frames.len() as u16] {
        shp.extend(value.to_le_bytes());
    }
    for (index, (at, _)) in frames.iter().enumerate() {
        for value in [at[0], at[1], 2, 1] {
            shp.extend(value.to_le_bytes());
        }
        shp.extend([0; 12]);
        shp.extend((8 + frames.len() as u32 * 24 + index as u32 * 2).to_le_bytes());
    }
    for (_, pixels) in frames {
        shp.extend(pixels);
    }
    std::fs::write(fixture.0.join(name), shp).unwrap();
}

// Two voxel columns in an asymmetric box, with valid native span tables.
fn write_gun_voxel(fixture: &Fixture, name: &str) {
    let mut bytes = b"Voxel Animation\0".to_vec();
    for value in [1u32, 1, 1, 26] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 770]); // Embedded palette page; theater palette is used.
    bytes.extend([0; 28]); // One section header.
    for value in [0u32, 5, 4, 9] {
        // Start/end offsets relative to span data.
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0, 1, 1, 0, 1, 0, 1, 1, 0, 1]);
    for value in [0u32, 8, 16] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(1.0f32.to_le_bytes());
    for value in [1.0f32, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.] {
        bytes.extend(value.to_le_bytes());
    }
    for value in [0.0f32, 0., 0., 12., 4., 8.] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([2, 1, 1, 4]);
    std::fs::write(fixture.0.join(name), bytes).unwrap();
}

#[test]
fn building_voxel_guns_combine_with_shp_bodies_and_preserve_facings_and_shadows() {
    let fixture = Fixture::new();
    write_shp_frames(&fixture, "gi.shp", &[([1, 2], [1, 0]), ([2, 2], [1, 0])]);
    for name in ["sam.vxl", "defensetur.vxl", "defensebarl.vxl"] {
        write_gun_voxel(&fixture, name);
    }
    std::fs::write(fixture.0.join("rulesmd.ini"), b"[BuildingTypes]\n0=PATRIOT\n1=CANNON\n2=DISABLED\n3=MISSING\n[PATRIOT]\nImage=GI\nTurret=yes\nTurretAnim=SAM\nTurretAnimIsVoxel=yes\nTurretAnimX=7\nTurretAnimY=-40\n[CANNON]\nImage=GI\nTurret=yes\nTurretAnim=DEFENSETUR\nTurretAnimIsVoxel=yes\nTurretAnimY=-40\n[DISABLED]\nImage=GI\nTurretAnim=SAM\nTurretAnimIsVoxel=no\n[MISSING]\nImage=GI\nTurretAnim=ABSENT\nTurretAnimIsVoxel=yes\n").unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    for id in ["PATRIOT", "CANNON"] {
        let object = &sprites.objects[&("Structures".into(), id.into())];
        assert_eq!(object.facings.len(), 32);
        for facing in [0, 64, 128, 192] {
            let image = object.image(facing);
            assert!(image.info.offset[1] < -30, "{id}: gun is above the body");
            assert!(image.info.height > 30);
            let body_x = (-1 - image.info.offset[0]) as usize;
            let body_y = -image.info.offset[1] as usize;
            let pixel = (body_y * image.info.width as usize + body_x) * 4;
            assert_eq!(&image.rgba[pixel..pixel + 4], &[60, 80, 100, 255]);
            assert!(
                image
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[3] != 0)
                    .count()
                    > 1
            );
        }
        let shadow = object.shadow.as_ref().unwrap();
        assert_eq!(
            shadow.info.offset,
            [0, 0],
            "gun must not move the body shadow"
        );
        assert_eq!([shadow.info.width, shadow.info.height], [2, 1]);
    }
    for id in ["DISABLED", "MISSING"] {
        let object = &sprites.objects[&("Structures".into(), id.into())];
        assert_eq!(
            [object.image(0).info.width, object.image(0).info.height],
            [2, 1]
        );
    }
}

#[test]
fn building_voxel_barrel_uses_the_engines_explicit_model_slot() {
    let fixture = Fixture::new();
    write_gun_voxel(&fixture, "explicit.vxl");
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=TEST\n[TEST]\nImage=GI\nTurret=yes\n\
          TurretAnim=ABSENT\nBarrelAnimIsVoxel=yes\nVoxelBarrelFile=EXPLICIT\n\
          TurretAnimY=-40\n",
    )
    .unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let object = &sprites.objects[&("Structures".into(), "TEST".into())];
    let gun = object.voxel_turret.as_ref().expect("explicit barrel");
    assert_eq!(gun.parts.len(), 1);
    assert_eq!(gun.parts[0].len(), 32);
    assert_eq!(gun.parts[0][0].info.name, "EXPLICIT.vxl");
    assert!(object.image(0).info.offset[1] < -30);
}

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
fn map_shp_uses_canvas_offsets_and_native_infantry_direction_without_thumbnail_scaling() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=GI\n[GI]\nImage=GI\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GI]\nSequence=ReadySeq\nXDrawOffset=3\nYDrawOffset=4\n[ReadySeq]\nReady=0,1,1\n",
    )
    .unwrap();
    // Eight differently indexed cropped frames on a 4x4 logical canvas.
    let mut shp = Vec::new();
    for v in [0u16, 4, 4, 8] {
        shp.extend(v.to_le_bytes());
    }
    for frame in 0..8u32 {
        for v in [1u16, 2, 2, 1] {
            shp.extend(v.to_le_bytes());
        }
        shp.extend([0; 12]);
        shp.extend((8 + 8 * 24 + frame * 2).to_le_bytes());
    }
    for _ in 0..8 {
        shp.extend([1, 0]);
    }
    std::fs::write(fixture.0.join("gi.shp"), shp).unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let object = &sprites.objects[&("Infantry".into(), "GI".into())];
    assert_eq!(object.anchor, [3., 4.]);
    for (facing, frame) in [(0, 7), (64, 5), (128, 3), (192, 1), (224, 0), (236, 7)] {
        let image = object.image(facing);
        assert_eq!(image.info.index, frame);
        assert_eq!(image.info.offset, [-1, 0]);
        assert_eq!((image.info.width, image.info.height), (2, 1));
        assert_eq!(image.rgba[7], 0);
    }
    assert!(std::sync::Arc::ptr_eq(object.image(0), object.image(8)));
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
fn library_includes_variants_environment_objects_and_map_local_types() {
    let fixture = Fixture::new();
    std::fs::copy(
        fixture.0.join("clear01.tem"),
        fixture.0.join("clear01a.tem"),
    )
    .unwrap();
    std::fs::write(fixture.0.join("rulesmd.ini"), b"[BuildingTypes]\n0=BASE\n[InfantryTypes]\n0=GI\n[TerrainTypes]\n0=TREE\n[SmudgeTypes]\n0=CR1\n[OverlayTypes]\n0=WALL\n1=TIB01\n[Animations]\n0=ANIM\n[TREE]\nImage=GI\n[CR1]\nImage=GI\n[WALL]\nImage=GI\nWall=yes\n").unwrap();
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let palette = catalog.terrain_palette(&install.manager, &install.theater);
    assert!(palette.brushes.iter().any(|b| b.key.variant == 0));
    assert!(palette.brushes.iter().any(|b| b.key.variant == 1));
    let patched = catalog
        .with_map(b"[BuildingTypes]\n0=CUSTOM\n[CUSTOM]\nImage=GI\n[OverlayTypes]\n0=NEWOVERLAY\n");
    assert_eq!(patched.object_types["Structures"], ["BASE", "CUSTOM"]);
    assert_eq!(patched.overlays, ["WALL", "TIB01", "NEWOVERLAY"]);
    assert_eq!(patched.ore, Some(1));
    let sprites = crate::sprites::SpritePalette::load(&install, &patched);
    let image = sprites
        .get("Infantry", "GI")
        .unwrap()
        .image
        .as_ref()
        .unwrap();
    assert_eq!(image.rgba, [60, 80, 100, 255, 0, 0, 0, 0]);
    assert_eq!(image.info.offset, [-1, 0]);
    assert!(sprites.get("Terrain", "TREE").unwrap().image.is_some());
    assert!(sprites.get("Smudge", "CR1").unwrap().image.is_some());
    assert!(sprites.get("Overlay", "WALL").unwrap().image.is_some());
    assert!(sprites.get("Structures", "BASE").unwrap().image.is_none());
    assert!(sprites.get("Structures", "CUSTOM").unwrap().image.is_some());
    assert_eq!(
        &sprites.overlay_frames[&("WALL".into(), 0)].rgba[..4],
        &[60, 80, 100, 255]
    );
    assert!(std::sync::Arc::ptr_eq(
        &catalog,
        &catalog.with_map(b"[Map]\nTheater=TEMPERATE\n")
    ));
}

#[test]
fn picture_art_replaces_shp_and_keeps_canvas_relative_offsets() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=PICT\n[PICT]\nStrength=100\nImage=PICT\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[PICT]\nPicture=unit.png\nPictureSize=2,1\n",
    )
    .unwrap();
    let mut rgba = vec![0; 4 * 2 * 4];
    for y in 0..2 {
        for x in 0..2 {
            let at = (y * 4 + x) * 4;
            rgba[at..at + 4].copy_from_slice(&[255, 10, 20, 255]);
        }
    }
    std::fs::write(
        fixture.0.join("unit.png"),
        vera20k_core::assets::picture_file::encode_frames(4, 2, &[rgba]).unwrap(),
    )
    .unwrap();

    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let image = sprites
        .get("Infantry", "PICT")
        .and_then(|entry| entry.image.as_ref())
        .expect("Picture= should provide the library preview");
    assert_eq!(image.info.name, "unit.png");
    assert_eq!(image.info.count, 1);
    assert_eq!(image.info.offset, [-1, 0]);
    assert_eq!((image.info.width, image.info.height), (1, 1));
    assert_eq!(image.rgba, [255, 10, 20, 255]);
    let object = &sprites.objects[&("Infantry".into(), "PICT".into())];
    assert!(object.facings.len() >= 32);
    for facing in &object.facings {
        assert!(
            std::sync::Arc::ptr_eq(facing, image),
            "identical Picture frames must share their decoded pixels"
        );
    }
}

#[test]
fn missing_picture_declared_structure_reports_the_missing_asset_without_panicking() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=GAPOWR\n[GAPOWR]\nImage=GAPOWR\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GAPOWR]\nPicture=GAPOWR.png\nPictureSize=64,48\n",
    )
    .unwrap();

    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);

    let preview = sprites
        .get("Structures", "GAPOWR")
        .expect("declared object remains available in the catalog");
    assert!(preview.image.is_none());
    assert!(preview.detail.contains("GAPOWR.png"), "{}", preview.detail);
    assert!(
        !sprites
            .objects
            .contains_key(&("Structures".into(), "GAPOWR".into())),
        "an object with no body image must not enter the placement renderer"
    );
}

#[test]
fn picture_mask_marks_house_ramp_steps_and_unlit_pixels_for_static_preview() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=PICT\n[PICT]\nStrength=100\nImage=PICT\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[PICT]\nPicture=unit.png\nPictureSize=3,1\n",
    )
    .unwrap();
    let picture = vec![[255, 255, 255, 255], [20, 20, 20, 255], [80, 100, 120, 255]].concat();
    let mask = vec![[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 0, 255]].concat();
    std::fs::write(
        fixture.0.join("unit.png"),
        vera20k_core::assets::picture_file::encode_frames(3, 1, &[picture]).unwrap(),
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("unit.mask.png"),
        vera20k_core::assets::picture_file::encode_frames(3, 1, &[mask]).unwrap(),
    )
    .unwrap();

    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let image = sprites
        .get("Infantry", "PICT")
        .and_then(|entry| entry.image.as_ref())
        .expect("masked Picture= preview");
    assert_eq!(image.indices, [16, 240, 1]);
}

#[test]
fn picture_art_finds_a_webp_twin_when_the_ini_keeps_a_png_name() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=PICT\n[PICT]\nStrength=100\nImage=PICT\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[PICT]\nPicture=unit.png\nPictureSize=2,1\n",
    )
    .unwrap();
    // A tiny lossless RGBA WebP, 4x2, with its left 2x2 block opaque.  Keeping
    // the fixture here exercises the same WebP decoder and .png -> .webp
    // fallback used by VERA art packs, rather than only testing the filename.
    std::fs::write(
        fixture.0.join("unit.webp"),
        [
            82, 73, 70, 70, 36, 0, 0, 0, 87, 69, 66, 80, 86, 80, 56, 76, 24, 0, 0, 0, 47, 3, 64, 0,
            16, 15, 48, 10, 243, 63, 20, 243, 31, 240, 80, 8, 32, 0, 10, 154, 136, 254, 199, 3,
        ],
    )
    .unwrap();

    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let image = sprites
        .get("Infantry", "PICT")
        .and_then(|entry| entry.image.as_ref())
        .expect("WebP twin should provide the library preview");
    assert_eq!(image.info.name, "unit.webp");
    assert_eq!((image.info.width, image.info.height), (1, 1));
    assert_eq!(image.rgba[3], 255);
}

#[test]
fn picture_art_replaces_overlay_frames_too() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[OverlayTypes]\n0=WALL\n[WALL]\nImage=WALL\nWall=yes\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[WALL]\nPicture=wall.png\nPictureSize=1,1\n",
    )
    .unwrap();
    let frames = [
        vec![255, 0, 0, 255].repeat(4),
        vec![0, 0, 255, 255].repeat(4),
    ];
    std::fs::write(
        fixture.0.join("wall.png"),
        vera20k_core::assets::picture_file::encode_frames(2, 2, &frames).unwrap(),
    )
    .unwrap();

    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    assert_eq!(
        sprites.overlay_frames[&("WALL".into(), 0)].rgba,
        [255, 0, 0, 255]
    );
    assert_eq!(
        sprites.overlay_frames[&("WALL".into(), 1)].rgba,
        [0, 0, 255, 255]
    );
}

#[test]
fn model_art_produces_static_facings_for_map_objects() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[VehicleTypes]\n0=MODEL\n[MODEL]\nStrength=100\nImage=MODEL\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[MODEL]\nVoxel=yes\nModel=MODEL.glb\nModelSize=120\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("MODEL.glb"),
        vera20k_core::assets::model_file::test_glb::box_model(2., 2., 4., &[]),
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("MODEL.mask.webp"),
        vera20k_core::assets::picture_file::encode_frames(1, 1, &[vec![255, 0, 0, 255]]).unwrap(),
    )
    .unwrap();

    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let object = &sprites.objects[&("Units".into(), "MODEL".into())];
    assert_eq!(object.facings.len(), 32);
    assert!(object.facings.iter().all(|image| {
        image.info.name == "MODEL.glb"
            && image.info.width > 0
            && image.info.height > 0
            && image.rgba.iter().any(|&pixel| pixel != 0)
            && image
                .indices
                .iter()
                .filter(|&&index| index != 0)
                .all(|&index| (16..32).contains(&index))
    }));
}

#[test]
fn adapter_keeps_palette_transparency_and_crop_semantics() {
    let fixture = Fixture::new();
    let install = fixture.install();
    let decoded = install.decode(&AssetSelection::default()).unwrap();
    assert_eq!(&decoded.tile.rgba[..8], &[4, 8, 12, 255, 12, 20, 28, 255]);
    assert_eq!(
        decoded.tile.rgba[4 * 4 + 3],
        0,
        "outside TMP diamond stays transparent"
    );
    assert_eq!(decoded.sprite.rgba, [60, 80, 100, 255, 0, 0, 0, 0]);
    assert_eq!(decoded.sprite.info.offset, [1, 2]);
    assert_eq!(
        (decoded.sprite.info.width, decoded.sprite.info.height),
        (2, 1)
    );
    assert_eq!(decoded.tile.info.palette, "isotem.pal");
    assert_eq!(decoded.sprite.info.palette, "unittem.pal");
    assert!(!decoded.tile.info.source.is_empty());
    assert!(!decoded.sprite.info.palette_source.is_empty());

    let mut selection = AssetSelection {
        frame: 1,
        ..Default::default()
    };
    assert!(
        install
            .decode(&selection)
            .err()
            .unwrap()
            .to_string()
            .contains("越界")
    );
    selection.frame = 0;
    selection.sub_tile = 1;
    assert!(
        install
            .decode(&selection)
            .err()
            .unwrap()
            .to_string()
            .contains("不存在或为空")
    );
}

#[test]
fn loader_returns_missing_directory_error_with_request_identity() {
    let fixture = Fixture::new();
    let loader = AssetLoader::new(egui::Context::default()).unwrap();
    loader
        .request(
            42,
            AssetSelection {
                directory: fixture.0.join("missing"),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let response = loader
        .results
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert_eq!(response.generation, 42);
    assert!(
        response
            .result
            .err()
            .unwrap()
            .to_string()
            .contains("游戏目录不存在")
    );
}

/// Run with RA2_DIR pointing to retail YR assets; require actual GPU admission.
#[test]
#[ignore = "requires a GPU adapter and retail YR assets in RA2_DIR"]
fn retail_voxel_gpu_readback_matches_cpu_and_preserves_composite_depth() {
    use ra2_map_voxel::{
        Renderer,
        vxl_raster::{self, VxlRenderParams},
    };
    use vera20k_core::assets::{hva_file::HvaFile, vpl_file::VplFile, vxl_file::VxlFile};
    let root = std::env::var_os("RA2_DIR").expect("RA2_DIR");
    let install = Install::open(std::path::Path::new(&root)).unwrap();
    let vpl = VplFile::from_bytes(install.manager.get_ref("voxels.vpl").unwrap()).unwrap();
    let mut renderer = Renderer::new(Some(&vpl));
    for name in ["mtnk", "mtnktur", "mtnkbarl", "orca"] {
        let model =
            VxlFile::from_bytes(install.manager.get_ref(&format!("{name}.vxl")).unwrap()).unwrap();
        let hva =
            HvaFile::from_bytes(install.manager.get_ref(&format!("{name}.hva")).unwrap()).unwrap();
        let params: Vec<_> = (0..=255)
            .step_by(8)
            .map(|facing| VxlRenderParams {
                facing,
                ..Default::default()
            })
            .collect();
        let sprites = renderer.render_batch(&model, Some(&hva), &params, false);
        for (params, actual) in params.iter().zip(sprites) {
            let facing = params.facing;
            let expected = vxl_raster::render_vxl(&model, Some(&hva), params, Some(&vpl));
            assert_eq!(
                actual.palette_indices, expected.palette_indices,
                "{name} {facing}"
            );
            assert_eq!(
                (
                    actual.width,
                    actual.height,
                    actual.offset_x,
                    actual.offset_y
                ),
                (
                    expected.width,
                    expected.height,
                    expected.offset_x,
                    expected.offset_y
                )
            );
        }
    }
    assert_eq!(
        renderer.gpu_draws(),
        128,
        "all ordinary poses must execute on the GPU"
    );
    assert_eq!(
        renderer.gpu_submissions(),
        4,
        "one submission per model's 32 poses"
    );
    let model = VxlFile::from_bytes(install.manager.get_ref("mtnk.vxl").unwrap()).unwrap();
    let params = VxlRenderParams {
        use_buffer: true,
        ..Default::default()
    };
    let expected = vxl_raster::render_vxl(&model, None, &params, Some(&vpl));
    let actual = renderer.render(&model, None, &params, false);
    assert_eq!(actual.palette_indices, expected.palette_indices);
    assert_eq!(actual.depth, expected.depth);
    assert_eq!(
        renderer.gpu_draws(),
        128,
        "UseBuffer retains CPU rasterization"
    );
    let params: Vec<_> = (0..=255)
        .step_by(8)
        .map(|facing| VxlRenderParams {
            facing,
            ..Default::default()
        })
        .collect();
    for (params, actual) in params
        .iter()
        .zip(renderer.render_batch(&model, None, &params, true))
    {
        let expected = vxl_raster::render_vxl(&model, None, params, Some(&vpl));
        assert_eq!(actual.palette_indices, expected.palette_indices);
        assert_eq!(
            actual.depth, expected.depth,
            "exact geometric depth for part merging"
        );
    }
    assert_eq!(
        renderer.gpu_draws(),
        128,
        "depth requests never duplicate GPU and CPU work"
    );
    assert_eq!(renderer.gpu_submissions(), 4);
    let mixed = [
        VxlRenderParams {
            use_buffer: true,
            ..Default::default()
        },
        VxlRenderParams::default(),
    ];
    for (params, actual) in mixed
        .iter()
        .zip(renderer.render_batch(&model, None, &mixed, false))
    {
        let expected = vxl_raster::render_vxl(&model, None, params, Some(&vpl));
        assert_eq!(actual.palette_indices, expected.palette_indices);
        if params.use_buffer {
            assert_eq!(actual.depth, expected.depth);
        }
    }
    assert_eq!(
        renderer.gpu_draws(),
        129,
        "mixed batch admits only the ordinary pose"
    );
    assert_eq!(renderer.gpu_submissions(), 5);
}

#[test]
fn infantry_ready_uses_retained_type_bank_after_map_image_reread() {
    use vera20k_core::rules::ini_parser::IniFile;
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=GI\n[GI]\nImage=GI\n",
    )
    .unwrap();
    std::fs::write(fixture.0.join("artmd.ini"), b"[GI]\nSequence=BaseSeq\n[BaseSeq]\nReady=2,1,1\n[ALT]\nSequence=MapSeq\n[MapSeq]\nReady=5\n").unwrap();
    let frames: Vec<_> = (0..16).map(|_| ([1, 2], [1, 0])).collect();
    write_shp_frames(&fixture, "gi.shp", &frames);
    write_shp_frames(&fixture, "alt.shp", &frames);
    let install = fixture.install();
    let map = b"[GI]\nImage=ALT\n";
    let mut catalog =
        crate::catalog::Catalog::load(&install.manager, &install.theater).with_map(map);
    let projected = crate::mission_resources::scenario_registries(
        &install.manager,
        &IniFile::from_bytes(map).unwrap(),
        false,
        None,
    )
    .unwrap();
    std::sync::Arc::make_mut(&mut catalog).infantry_appearances = projected.infantry_appearances;
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let object = &sprites.objects[&("Infantry".into(), "GI".into())];
    // MapSeq replaces Start only: the same InfantryType retains count/stride.
    assert_eq!(object.image(0).info.index, 12);
    assert_eq!(object.image(224).info.index, 5);
    assert_eq!(
        sprites
            .get("Infantry", "GI")
            .unwrap()
            .image
            .as_ref()
            .unwrap()
            .info
            .index,
        12
    );
    assert_eq!(object.image(0).info.name.to_ascii_lowercase(), "alt.shp");
}

#[test]
fn infantry_ready_uses_signed_nondirectional_stride() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=GI\n[GI]\nImage=GI\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[GI]\nSequence=ReadySeq\n[ReadySeq]\nReady=2,1,-3\n",
    )
    .unwrap();
    write_shp_frames(&fixture, "gi.shp", &[([1, 2], [1, 0]); 4]);
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let sprites = crate::sprites::SpritePalette::load(&install, &catalog);
    let object = &sprites.objects[&("Infantry".into(), "GI".into())];
    assert_eq!(object.image(0).info.index, 2);
    assert_eq!(object.image(128).info.index, 2);
    assert_eq!(
        sprites
            .get("Infantry", "GI")
            .unwrap()
            .image
            .as_ref()
            .unwrap()
            .info
            .index,
        2
    );
}

#[test]
fn picture_decoder_reuses_animated_pixels_and_mask_after_source_changes() {
    let fixture = Fixture::new();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[OverlayTypes]\n0=WALL\n[WALL]\nImage=WALL\nWall=yes\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        b"[WALL]\nPicture=wall.png\nPictureSize=1,1\n",
    )
    .unwrap();
    let frames = [
        vec![255, 255, 255, 255].repeat(4),
        vec![80, 100, 120, 255].repeat(4),
    ];
    let masks = [
        vec![255, 0, 0, 255].repeat(4),
        vec![0, 255, 0, 255].repeat(4),
    ];
    for (name, frames) in [("wall.png", &frames), ("wall.mask.png", &masks)] {
        std::fs::write(
            fixture.0.join(name),
            vera20k_core::assets::picture_file::encode_frames(2, 2, frames).unwrap(),
        )
        .unwrap();
    }
    let install = fixture.install();
    let catalog = crate::catalog::Catalog::load(&install.manager, &install.theater);
    let decoder =
        crate::sprites::PictureDecoder::read(&install, &catalog, "Overlay", "WALL").unwrap();
    // All frames were composited once, not reopened or decoded per facing.
    std::fs::write(fixture.0.join("wall.png"), b"changed source").unwrap();
    std::fs::write(fixture.0.join("wall.mask.png"), b"changed mask").unwrap();
    assert!(decoder.frame(2).is_err());
    for frame in [1, 0, 1] {
        let image = decoder.frame(frame).unwrap();
        assert_eq!(image.rgba, frames[frame][..4]);
        assert_eq!(image.indices, [if frame == 0 { 16 } else { 240 }]);
        assert_eq!(image.info.index, frame);
        assert_eq!(image.info.count, 2);
        assert_eq!((image.info.width, image.info.height), (1, 1));
    }
}
