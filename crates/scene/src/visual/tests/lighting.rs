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
        unlit: vec![0, 1],
        depth: vec![200, 200],
        blend: 0,
    }));
    scene.draws.push(Draw {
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
