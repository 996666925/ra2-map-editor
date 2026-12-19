use super::*;

#[test]
fn layer_lighting_remap_toggles_and_transparent_holes_preserve_ground() {
    let mut s = fixture();
    let p = egui::pos2(1.5, 0.5);
    assert_eq!(
        s.sample(
            p,
            ViewOptions {
                objects: false,
                ..Default::default()
            }
        )
        .0,
        [60, 120, 180, 255]
    );
    assert_eq!(
        s.sample(
            p,
            ViewOptions {
                remap: false,
                lighting: false,
                ..Default::default()
            }
        )
        .0,
        [0, 0, 255, 255]
    );
    std::sync::Arc::make_mut(&mut s.surfaces[1]).rgba[7] = 0;
    assert_eq!(s.sample(p, ViewOptions::default()).1, None);
    assert!(
        s.raster(egui::Rect::EVERYTHING, [9000, 9000], ViewOptions::default())
            .is_err()
    );
}

#[test]
fn owner_color_resolves_house_override_country_and_neutral() {
    let schemes = color_scheme::parse_color_schemes(&IniFile::from_str(
        "[Colors]\nRed=0,255,255\nBlue=160,255,255\n",
    ));
    let rules = IniFile::from_str("[Russians]\nColor=Red\n");
    let ini =
        IniFile::from_str("[Custom]\nCountry=Russians\nColor=Blue\n[Other]\nCountry=Russians\n");
    assert_eq!(
        resolve_house_color(&ini, &rules, &schemes, "Custom"),
        Some(1)
    );
    assert_eq!(
        resolve_house_color(&ini, &rules, &schemes, "Other"),
        Some(0)
    );
    assert_eq!(resolve_house_color(&ini, &rules, &schemes, "Neutral"), None);
}

#[test]
fn unlit_picture_mask_pixels_bypass_cell_lighting_in_cpu_previews() {
    let mut scene = VisualScene::default();
    scene.surfaces.push(std::sync::Arc::new(Surface {
        size: [2, 1],
        rgba: vec![200, 100, 50, 255, 200, 100, 50, 255],
        original: Vec::new(),
        framework: Vec::new(),
        mip_mask: Vec::new(),
        unlit: vec![0, 1],
        depth: vec![200, 200],
        blend: 0,
    }));
    scene.draws.push(Draw {
        light_level: None,
        surface: 0,
        position: [0., 0.],
        base: 0,
        tint: [0.5, 0.25, 0.1],
        layer: 2,
        writes: false,
        owner: None,
    });
    scene.index();
    let pixels = scene
        .raster(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2., 1.)),
            [2, 1],
            ViewOptions::default(),
        )
        .unwrap();
    assert_eq!(&pixels[0..4], &[100, 25, 5, 255]);
    assert_eq!(&pixels[4..8], &[200, 100, 50, 255]);
}

#[test]
fn moving_and_removing_a_building_updates_the_shared_lightmap() {
    use ra2_map_document::{
        document::{Target, Value},
        lighting::Profile,
    };
    let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
    let path = fixture.0.join("rulesmd.ini");
    let rules = std::fs::read_to_string(&path)
        .unwrap()
        .replace("[GUN]", "[GUN]\nLightIntensity=-0.5\nLightVisibility=1024");
    std::fs::write(path, rules).unwrap();
    // Use a full-sized TMP so the sample coordinates lie inside the terrain.
    let path = fixture.0.join("clear01.tem");
    let mut tmp = std::fs::read(&path).unwrap();
    tmp[8..12].copy_from_slice(&60u32.to_le_bytes());
    tmp[12..16].copy_from_slice(&30u32.to_le_bytes());
    tmp.resize(20 + 52 + 900, 1);
    std::fs::write(path, tmp).unwrap();
    let (install, scene, id) = turret_scene(&fixture, 512, -30, 0, None);
    let lamp = scene.visual.lamps.as_ref().unwrap();
    let grid = &lamp.grid;
    let center = 20. * 256. + 128.;
    assert!(grid.sample_bilinear(center, center)[3] < -0.45);
    let draw = &scene.visual.draws[scene.visual.terrain_draws[&[20, 20]] as usize];
    let near = scene.visual.pixel_tint(draw, 30, 15);
    // A flat TMP depth of 29 - y must project to the same row as a level-zero tile.
    let mut projected = VisualScene {
        lamps: Some(lamp.clone()),
        surfaces: vec![scene.visual.surfaces[draw.surface].clone()],
        ..Default::default()
    };
    let mut tile = draw.clone();
    tile.surface = 0;
    tile.light_level = Some((0, LampMode::TerrainDepth));
    let i = 15 * projected.surfaces[0].size[0] as usize + 30;
    Arc::make_mut(&mut projected.surfaces[0]).depth[i] = 32768 + 14;
    let mut flat = tile.clone();
    flat.light_level = Some((0, LampMode::Cell));
    assert_eq!(
        projected.pixel_tint(&tile, 30, 15),
        projected.pixel_tint(&flat, 30, 15)
    );
    // Raising this depth byte moves just this pixel's ground sample.
    Arc::make_mut(&mut projected.surfaces[0]).depth[i] += 30;
    assert_ne!(
        projected.pixel_tint(&tile, 30, 15),
        projected.pixel_tint(&flat, 30, 15)
    );
    let edge = scene.visual.pixel_tint(draw, 50, 15);
    assert!(near[0] < edge[0] && edge[0] < 1.);
    let mut doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    let before = doc.snapshot();
    let moved = doc.records()[&id].moved([25, 20]).unwrap();
    doc.set(Target::Record(id), Some(Value::Record(moved)))
        .unwrap();
    doc.commit("move lamp");
    let after = doc.snapshot();
    let next =
        crate::work::update_records(&scene, &before, &after, &install, Profile::Normal, &|| {
            false
        })
        .unwrap()
        .unwrap();
    let moved_grid = &next.visual.lamps.as_ref().unwrap().grid;
    assert_eq!(moved_grid.sample_bilinear(center, center), [0.; 4]);
    assert!(moved_grid.sample_bilinear(center + 5. * 256., center)[3] < -0.45);
    doc.set(Target::Record(id), None).unwrap();
    doc.commit("remove lamp");
    let last = crate::work::update_records(
        &next,
        &after,
        &doc.snapshot(),
        &install,
        Profile::Normal,
        &|| false,
    )
    .unwrap()
    .unwrap();
    assert!(last.visual.lamps.is_none());
}
