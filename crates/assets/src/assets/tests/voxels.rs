use super::*;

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
            let expected = vxl_raster::render_vxl(&model, Some(&hva), params, Some(&vpl), false);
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
    let expected = vxl_raster::render_vxl(&model, None, &params, Some(&vpl), false);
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
        let expected = vxl_raster::render_vxl(&model, None, params, Some(&vpl), false);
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
        let expected = vxl_raster::render_vxl(&model, None, params, Some(&vpl), false);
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
