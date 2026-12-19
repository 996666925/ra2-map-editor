//! Independent native-depth counterexamples. Terrain and placement come from
//! decoded map fixtures; page colors/rectangles are explicitly synthetic so a
//! single pixel has an unambiguous expected visibility and blend result.
use super::*;
use crate::asset_preview::aircraft_placement::tests::{browser, fixture_with_parts_and_slope};
use ra2_map_assets::{
    assets::AssetInfo,
    preview::{AssetKind, PaletteSelection, PreviewImage, PreviewMetadata},
};

fn page(shadow: bool) -> AircraftRasterPage3d {
    let rgba = if shadow {
        [71, 29, 11, 1]
    } else {
        [255, 0, 0, 255]
    }
    .repeat(6);
    AircraftRasterPage3d {
        canvas: [1, 6],
        image: PreviewImage {
            width: 1,
            height: 6,
            rgba,
            info: AssetInfo {
                name: "labelled-depth-page".into(),
                source: "synthetic test pixels".into(),
                palette: String::new(),
                palette_source: String::new(),
                index: 0,
                count: 1,
                offset: [0, 0],
                width: 1,
                height: 6,
            },
        },
        metadata: PreviewMetadata {
            resolved_name: "labelled-depth-page".into(),
            name: "labelled-depth-page".into(),
            frame_duration_ms: None,
            view_note: "synthetic page, decoded terrain".into(),
            kind: AssetKind::Vxl,
            source: "synthetic test pixels".into(),
            palette: "".into(),
            palette_source: String::new(),
            index: 0,
            count: 1,
            available_indices: vec![0],
            actual_size: [1, 6],
            canvas_size: [1, 6],
            offset: [0, 0],
            empty: false,
        },
    }
}

fn compose(sprite: ContextSprite, blocker_z: u16) -> Vec<u8> {
    let mut visual = VisualScene::default();
    visual.surfaces.push(Arc::new(Surface {
        size: [1, 6],
        rgba: [240, 200, 160, 255].repeat(6),
        original: Vec::new(),
        framework: Vec::new(),
        mip_mask: Vec::new(),
        unlit: Vec::new(),
        depth: vec![blocker_z; 6],
        blend: 0,
    }));
    visual.draws.push(Draw {
        light_level: None,
        surface: 0,
        position: [0., 600.],
        base: 0,
        tint: [1.; 3],
        layer: 0,
        writes: true,
        owner: None,
    });
    visual.surfaces.push(sprite.surface);
    visual.draws.push(Draw {
        light_level: None,
        surface: 1,
        ..sprite.draw
    });
    visual
        .raster_controlled(
            egui::Rect::from_min_size(egui::pos2(0., 600.), egui::vec2(1., 6.)),
            [1, 6],
            ViewOptions::default(),
            &|| false,
        )
        .unwrap()
}

#[test]
fn voxel_body_and_shadow_use_independent_world_z_and_native_occlusion_on_slopes() {
    // Native evidence at pinned d95a671:
    // FootClass::GetZAdjustment 004DAFC0 + 00704350: without bridge/cliff/rock
    // selectors, adjustment = -AdjustForZ(world_z)-1. 006D1BDD's binary64
    // multiplier is 0x3fc25e5374344960; for 0,52,416,468 leptons the rounded
    // heights are 0,7,60,67 pixels. All values here are below the 728 correction.
    // Vertical table 00817710: bottom seed, 3-row quantization, +1/3 row.
    // A six-row page at top=0 therefore starts at 32699/32759 (flat body/shadow)
    // or 32693/32753 (ramp). These constants are not computed by production
    // depth helpers in this test. Draw base -600 is applied only at composition.
    for (slope, expected_z, expected_depth, blocker) in [
        (0, [416, 0], [32699, 32759], 32130),
        (1, [468, 52], [32693, 32753], 32120),
        (17, [468, 52], [32693, 32753], 32120),
    ] {
        let (_fixture, scene, source, owner) = fixture_with_parts_and_slope(&[], slope);
        let mut b = browser(scene.clone(), source.clone(), owner);
        let placement = AircraftPlacement {
            owner,
            height: 416,
            on_bridge: false,
        };
        b.aircraft_view.as_mut().unwrap().placement = Some(placement);
        let sample = b.aircraft_placement_sample().unwrap().unwrap();
        assert_eq!(
            [sample.xyz[2], sample.shadow_z.unwrap()],
            expected_z,
            "slope={slope}"
        );
        assert_eq!(sample.terrain_slope, slope);
        let published = b.current_scene().unwrap();
        let input = Input {
            key: Key {
                visual: Arc::as_ptr(&scene.visual) as usize,
                baseline: Arc::as_ptr(&published.baseline) as usize,
                catalog: Arc::as_ptr(&scene.catalog) as usize,
                placement,
                source,
                request: RasterSelection3d {
                    selection: scene3d::Selection3d {
                        attach_companions: false,
                        bound_voxels: None,
                        name: "labelled-depth-page.vxl".into(),
                        palette: PaletteSelection::Unit,
                        hva: None,
                        vpl: None,
                    },
                    aircraft: None,
                    frame: 0,
                    facing: 0,
                    use_buffer: false,
                    remap: None,
                },
                rules_id: "TESTAIR".into(),
            },
            visual: scene.visual.clone(),
            terrain: published.terrain.clone().unwrap(),
            baseline: published.baseline.clone(),
            catalog: scene.catalog.clone(),
            sample,
        };
        let body = sprite(page(false), [0., 600.], &input, false, &|| false)
            .unwrap()
            .unwrap();
        let shadow = sprite(page(true), [0., 600.], &input, true, &|| false)
            .unwrap()
            .unwrap();
        for (sprite, seed) in [(&body, expected_depth[0]), (&shadow, expected_depth[1])] {
            assert_eq!(sprite.draw.base, -600);
            assert_eq!(
                sprite.surface.depth,
                [seed, seed, seed, seed + 1, seed + 1, seed + 1],
                "slope={slope}"
            );
        }
        // An obstacle strictly between the two depths admits the airborne body
        // but rejects the ground shadow. Reusing body Z for shadow would darken
        // the obstacle; reusing shadow Z for body would hide the aircraft.
        assert_eq!(compose(body, blocker), [255, 0, 0, 255].repeat(6));
        assert_eq!(
            compose(shadow.clone(), blocker),
            [240, 200, 160, 255].repeat(6)
        );
        // Once its surface is behind the shadow, native RGB565 half-shadow
        // maps 240/200/160 -> packed 30/25/20 -> bit-expanded 123/101/82.
        assert_eq!(compose(shadow, 32200), [123, 101, 82, 255].repeat(6));
    }
}
