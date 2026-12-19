//! Synthetic labeled draw lists: extraction contracts, not runtime/native parity.
use super::*;
use std::{cell::Cell as Counter, ops::Range};

const AIRCRAFT: u64 = 42;

fn material(size: [u32; 2]) -> Arc<Surface> {
    let pixels = size[0] as usize * size[1] as usize;
    Arc::new(Surface {
        size,
        rgba: vec![255; pixels * 4],
        original: Vec::new(),
        framework: Vec::new(),
        mip_mask: Vec::new(),
        unlit: Vec::new(),
        depth: vec![32768; pixels],
        blend: 0,
    })
}

fn record(passes: [Range<usize>; 3]) -> CachedRecord {
    CachedRecord {
        record: ra2_map_document::document::Record {
            section: "Aircraft".into(),
            key: "synthetic-aircraft".into(),
            value: b"Neutral,SYNTHETIC,256,10,10,0,Guard".to_vec(),
            coordinate_radix: 1000,
            derelict: false,
        },
        passes,
    }
}

fn draw(label: i32, owner: Option<u64>) -> Draw {
    Draw {
        light_level: None,
        surface: 0,
        position: [1., 1.],
        base: label,
        tint: [0.75, 0.5, 1.],
        layer: 2,
        writes: false,
        owner,
    }
}

fn synthetic_scene() -> VisualScene {
    let mut scene = VisualScene::default();
    scene.surfaces.push(material([2, 2]));
    scene.draws = vec![
        draw(10, None),           // terrain
        draw(11, None),           // unrelated ownerless shadow
        draw(12, None),           // selected ownerless shadow
        draw(13, None),           // unrelated ownerless shadow, tied with body
        draw(14, Some(7)),        // unrelated depth writer
        draw(15, Some(AIRCRAFT)), // selected body
        draw(16, None),           // selected extra ownerless leaf in body pass
        draw(17, Some(8)),        // unrelated read-only body
        draw(18, Some(AIRCRAFT)), // owned leaf outside cached ranges
    ];
    scene.draws[0].layer = 0;
    scene.draws[0].writes = true;
    scene.draws[4].writes = true;
    scene.draws[7].base = 13; // Preserve this depth tie and its painter order.
    scene
        .owners
        .insert(AIRCRAFT, ("Aircraft".into(), "synthetic-aircraft".into()));
    scene
        .records
        .insert((AIRCRAFT, false), record([0..0, 2..3, 5..7]));
    scene
}

fn rect() -> egui::Rect {
    egui::Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(8., 8.))
}

fn extract(scene: &VisualScene) -> AircraftContextSnapshot {
    scene
        .aircraft_context_controlled(AIRCRAFT, rect(), &|| false)
        .unwrap()
}

fn labels(snapshot: &AircraftContextSnapshot) -> Vec<i32> {
    snapshot
        .commands()
        .iter()
        .map(|command| match command {
            AircraftContextCommand::Existing { draw, .. } => draw.base,
            AircraftContextCommand::ShadowSlot => -1,
            AircraftContextCommand::BodySlot => -2,
        })
        .collect()
}

#[test]
fn synthetic_ownerless_shadows_and_all_selected_leaves_are_excluded_in_order() {
    let scene = synthetic_scene();
    let snapshot = extract(&scene);
    assert_eq!(labels(&snapshot), [10, 11, -1, 13, 14, -2, 13]);
    assert_eq!(snapshot.owner(), AIRCRAFT);
    assert_eq!(snapshot.bounds(), rect());
    assert_eq!(snapshot.size(), [8, 8]);
    let retained = [0, 1, 3, 4, 7];
    let existing: Vec<_> = snapshot
        .commands()
        .iter()
        .filter_map(|command| match command {
            AircraftContextCommand::Existing { draw, surface } => Some((draw, surface)),
            _ => None,
        })
        .collect();
    for ((draw, surface), index) in existing.into_iter().zip(retained) {
        assert!(*draw == scene.draws[index]);
        assert!(Arc::ptr_eq(
            surface,
            &scene.surfaces[scene.draws[index].surface]
        ));
    }
    // Extraction neither removes nor patches the source's selected leaves.
    assert_eq!(scene.draws.len(), 9);
    assert_eq!(scene.draws[2].base, 12);
    assert_eq!(scene.records[&(AIRCRAFT, false)].passes[2], 5..7);
}

#[test]
fn synthetic_empty_shadow_and_eof_body_keep_original_insertion_boundaries() {
    let mut scene = synthetic_scene();
    scene.records.get_mut(&(AIRCRAFT, false)).unwrap().passes = [0..0, 2..2, 9..9];
    scene.draws[5].owner = None;
    scene.draws[8].owner = None;
    let snapshot = extract(&scene);
    assert_eq!(
        labels(&snapshot),
        [10, 11, -1, 12, 13, 14, 15, 16, 13, 18, -2]
    );
}

#[test]
fn synthetic_coincident_empty_slots_emit_shadow_before_body_even_without_draws() {
    let mut scene = synthetic_scene();
    scene.draws.clear();
    scene.records.get_mut(&(AIRCRAFT, false)).unwrap().passes = [0..0, 0..0, 0..0];
    assert_eq!(labels(&extract(&scene)), [-1, -2]);
}

#[test]
fn synthetic_large_surface_intersects_despite_far_anchor_and_edge_touch_does_not() {
    let mut scene = synthetic_scene();
    scene.surfaces.push(material([128, 4]));
    scene.draws[0].surface = 1;
    scene.draws[0].position = [-120., 2.];
    scene.draws[1].position = [-2., 1.]; // Right edge is exactly zero.
    scene.draws[3].position = [8., 1.]; // Left edge touches right boundary.
    scene.draws[4].position = [1., 8.];
    scene.draws[7].position = [1., -2.];
    assert_eq!(labels(&extract(&scene)), [10, -1, -2]);
}

#[test]
fn synthetic_slots_survive_when_every_source_draw_is_outside_context() {
    let mut scene = synthetic_scene();
    for draw in &mut scene.draws {
        draw.position = [200., 200.];
    }
    assert_eq!(labels(&extract(&scene)), [-1, -2]);
}

#[test]
fn synthetic_nonempty_selected_first_pass_is_excluded_too() {
    let mut scene = synthetic_scene();
    scene.records.get_mut(&(AIRCRAFT, false)).unwrap().passes[0] = 0..1;
    assert_eq!(labels(&extract(&scene)), [11, -1, 13, 14, -2, 13]);
}

#[test]
fn synthetic_ambiguous_turret_ranges_reject_even_ownerless_shadow_only() {
    for passes in [[1..2, 2..2, 3..3], [0..0, 2..3, 3..3], [0..0, 0..0, 5..7]] {
        let mut scene = synthetic_scene();
        scene.records.insert((AIRCRAFT, true), record(passes));
        assert!(
            scene
                .aircraft_context_controlled(AIRCRAFT, rect(), &|| false)
                .is_err()
        );
    }
    let mut scene = synthetic_scene();
    scene
        .records
        .insert((AIRCRAFT, true), record([0..0, 3..3, 9..9]));
    assert_eq!(labels(&extract(&scene)), [10, 11, -1, 13, 14, -2, 13]);
    scene.records.get_mut(&(AIRCRAFT, true)).unwrap().record.key = "wrong".into();
    assert!(
        scene
            .aircraft_context_controlled(AIRCRAFT, rect(), &|| false)
            .is_err()
    );
}

#[test]
fn synthetic_missing_or_mismatched_aircraft_identity_rejects() {
    for case in 0..6 {
        let mut scene = synthetic_scene();
        match case {
            0 => {
                scene.owners.remove(&AIRCRAFT);
            }
            1 => {
                scene.records.remove(&(AIRCRAFT, false));
            }
            2 => scene.owners.get_mut(&AIRCRAFT).unwrap().0 = "Units".into(),
            3 => {
                scene
                    .records
                    .get_mut(&(AIRCRAFT, false))
                    .unwrap()
                    .record
                    .section = "Units".into()
            }
            4 => scene.owners.get_mut(&AIRCRAFT).unwrap().1 = "other".into(),
            _ => {
                scene
                    .records
                    .get_mut(&(AIRCRAFT, false))
                    .unwrap()
                    .record
                    .key = "other".into()
            }
        }
        assert!(
            scene
                .aircraft_context_controlled(AIRCRAFT, rect(), &|| false)
                .is_err(),
            "case {case}"
        );
    }
}

#[test]
fn synthetic_invalid_ranges_or_foreign_owned_leaves_reject() {
    for passes in [
        // Deliberately malformed cache range, not an iterator.
        [0..0, Range { start: 4, end: 3 }, 5..7],
        [0..0, 2..3, 5..10],
        [0..3, 2..3, 5..7],
        [0..0, 5..5, 3..7],
    ] {
        let mut scene = synthetic_scene();
        scene.records.get_mut(&(AIRCRAFT, false)).unwrap().passes = passes;
        assert!(
            scene
                .aircraft_context_controlled(AIRCRAFT, rect(), &|| false)
                .is_err()
        );
    }
    let mut scene = synthetic_scene();
    scene.draws[2].owner = Some(99);
    assert!(
        scene
            .aircraft_context_controlled(AIRCRAFT, rect(), &|| false)
            .is_err()
    );
    let mut scene = synthetic_scene();
    scene
        .records
        .insert((AIRCRAFT, true), record([0..0, 10..10, 10..10]));
    assert!(
        scene
            .aircraft_context_controlled(AIRCRAFT, rect(), &|| false)
            .is_err()
    );
}

#[test]
fn synthetic_bounds_require_positive_finite_budgeted_ceil_dimensions() {
    let scene = synthetic_scene();
    let from = |min, max| egui::Rect::from_min_max(min, max);
    for bounds in [
        from(egui::pos2(0., 0.), egui::pos2(0., 8.)),
        from(egui::pos2(2., 2.), egui::pos2(1., 8.)),
        from(egui::pos2(f32::NAN, 0.), egui::pos2(8., 8.)),
        from(egui::pos2(0., 0.), egui::pos2(f32::INFINITY, 8.)),
        from(egui::pos2(-f32::MAX, 0.), egui::pos2(f32::MAX, 8.)),
        from(egui::pos2(0., 0.), egui::pos2(8193., 1.)),
        from(egui::pos2(0., 0.), egui::pos2(4096.1, 4096.)),
    ] {
        assert!(
            scene
                .aircraft_context_controlled(AIRCRAFT, bounds, &|| false)
                .is_err()
        );
    }
    for size in [[4096., 4096.], [8192., 2048.]] {
        let bounds = egui::Rect::from_min_size(egui::pos2(0., 0.), size.into());
        assert!(
            scene
                .aircraft_context_controlled(AIRCRAFT, bounds, &|| false)
                .is_ok()
        );
    }
    let bounds = from(egui::pos2(-0.25, 0.5), egui::pos2(6.95, 3.6));
    let snapshot = scene
        .aircraft_context_controlled(AIRCRAFT, bounds, &|| false)
        .unwrap();
    assert_eq!(snapshot.bounds(), bounds);
    assert_eq!(snapshot.size(), [8, 4]);
}

#[test]
fn synthetic_visible_surface_buffers_indices_positions_and_tints_are_checked() {
    for case in 0..11 {
        let mut scene = synthetic_scene();
        let surface = Arc::make_mut(&mut scene.surfaces[0]);
        match case {
            0 => {
                surface.rgba.pop();
            }
            1 => {
                surface.depth.pop();
            }
            2 => surface.original = vec![0],
            3 => surface.framework = vec![0],
            4 => surface.unlit = vec![0],
            5 => surface.blend = 3,
            6 => surface.size = [0, 2],
            7 => scene.draws[0].surface = usize::MAX,
            8 => scene.draws[0].position = [f32::NAN, 1.],
            9 => scene.draws[0].tint[0] = f32::INFINITY,
            _ => scene.draws[0].base = i32::MAX,
        }
        assert!(
            scene
                .aircraft_context_controlled(AIRCRAFT, rect(), &|| false)
                .is_err(),
            "case {case}"
        );
    }
}

#[test]
fn synthetic_offscreen_buffers_and_excluded_selected_draws_are_not_validated() {
    let mut scene = synthetic_scene();
    let mut invalid = (*material([2, 2])).clone();
    invalid.rgba.clear();
    invalid.depth.clear();
    invalid.framework = vec![0];
    scene.surfaces.push(Arc::new(invalid));
    scene.draws[0].surface = 1;
    scene.draws[0].position = [200., 200.];
    for index in [2, 5, 6, 8] {
        scene.draws[index].surface = usize::MAX;
        scene.draws[index].position = [f32::NAN, f32::NAN];
    }
    assert_eq!(labels(&extract(&scene)), [11, -1, 13, 14, -2, 13]);
}

#[test]
fn synthetic_complete_optional_buffers_and_packed_shadow_metadata_are_retained() {
    let mut scene = synthetic_scene();
    let surface = Arc::make_mut(&mut scene.surfaces[0]);
    surface.original = vec![127; 16];
    surface.framework = vec![63; 16];
    surface.unlit = vec![1; 4];
    surface.blend = 1;
    let snapshot = extract(&scene);
    for command in snapshot.commands() {
        if let AircraftContextCommand::Existing { surface, .. } = command {
            assert_eq!(surface.blend, 1);
            assert!(Arc::ptr_eq(surface, &scene.surfaces[0]));
        }
    }
}

#[test]
fn synthetic_snapshot_owns_shared_surfaces_after_source_drop() {
    let scene = synthetic_scene();
    let weak = Arc::downgrade(&scene.surfaces[0]);
    let snapshot = extract(&scene);
    drop(scene);
    assert!(weak.upgrade().is_some());
    assert_eq!(labels(&snapshot), [10, 11, -1, 13, 14, -2, 13]);
    drop(snapshot);
    assert!(weak.upgrade().is_none());
}

#[test]
fn synthetic_cancellation_is_observed_initially_during_walk_and_before_return() {
    let scene = synthetic_scene();
    assert!(
        scene
            .aircraft_context_controlled(AIRCRAFT, rect(), &|| true)
            .is_err()
    );
    // Calls: entry, source index zero, final checkpoint.
    let calls = Counter::new(0);
    assert!(
        scene
            .aircraft_context_controlled(AIRCRAFT, rect(), &|| {
                calls.set(calls.get() + 1);
                calls.get() == 3
            })
            .is_err()
    );
    let mut scene = scene;
    scene.draws.extend((0..256).map(|_| draw(99, None)));
    let calls = Counter::new(0);
    assert!(
        scene
            .aircraft_context_controlled(AIRCRAFT, rect(), &|| {
                calls.set(calls.get() + 1);
                calls.get() == 3 // source index 128, not the final checkpoint
            })
            .is_err()
    );
    assert_eq!(calls.get(), 3);
}

fn colored_surface(colors: &[[u8; 4]], depths: &[u16], blend: u8) -> Arc<Surface> {
    assert_eq!(colors.len(), depths.len());
    Arc::new(Surface {
        size: [colors.len() as u32, 1],
        rgba: colors.iter().flatten().copied().collect(),
        original: Vec::new(),
        framework: Vec::new(),
        mip_mask: Vec::new(),
        unlit: Vec::new(),
        depth: depths.to_vec(),
        blend,
    })
}

fn replacement(surface: Arc<Surface>, owner: Option<u64>) -> ContextSprite {
    ContextSprite {
        surface,
        draw: Draw {
            light_level: None,
            surface: usize::MAX, // Composition must remap, never dereference this.
            position: [0., 0.],
            base: 0,
            tint: [1.; 3],
            layer: 2,
            writes: false,
            owner,
        },
    }
}

fn composition_fixture() -> (AircraftContextSnapshot, ContextSprite, ContextSprite) {
    let terrain = colored_surface(&[[200, 180, 160, 255]; 4], &[100; 4], 0);
    let transparent = [0, 0, 0, 0];
    let between = colored_surface(
        &[transparent, transparent, transparent, [0, 0, 255, 255]],
        &[90; 4],
        0,
    );
    let later = colored_surface(
        &[[0, 255, 0, 255], transparent, transparent, transparent],
        &[95; 4],
        0,
    );
    let body = replacement(
        colored_surface(
            &[
                [255, 0, 0, 255],
                [255, 0, 0, 255],
                transparent,
                [255, 0, 0, 255],
            ],
            &[90, 100, 90, 90],
            0,
        ),
        Some(AIRCRAFT),
    );
    let shadow = replacement(
        colored_surface(&[[0, 0, 0, 255]; 4], &[90, 100, 90, 110], 1),
        None,
    );
    let mut scene = synthetic_scene();
    scene.surfaces = vec![terrain, between, later];
    scene.draws = vec![
        draw(0, None),
        draw(0, None),
        draw(0, Some(7)),
        draw(0, Some(AIRCRAFT)),
        draw(0, Some(8)),
    ];
    for draw in &mut scene.draws {
        draw.position = [0., 0.];
        draw.tint = [1.; 3];
    }
    scene.draws[0].layer = 0;
    scene.draws[0].writes = true;
    scene.draws[2].surface = 1;
    scene.draws[4].surface = 2;
    scene.records.get_mut(&(AIRCRAFT, false)).unwrap().passes = [0..0, 1..2, 3..4];
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(4., 1.));
    let snapshot = scene
        .aircraft_context_controlled(AIRCRAFT, bounds, &|| false)
        .unwrap();
    (snapshot, body, shadow)
}

#[test]
fn synthetic_composition_uses_native_ties_rgb565_and_read_only_painter_order() {
    let (snapshot, body, shadow) = composition_fixture();
    let image = snapshot
        .raster_controlled(Some(body), Some(shadow), unlit(), &|| false)
        .unwrap();
    let half = ra2_map_voxel::packed_blend([200, 180, 160], [0, 0, 0], 1);
    let expected = [
        [0, 255, 0, 255], // Later native body wins despite greater Z: no body depth write.
        [200, 180, 160, 255], // Both replacements at equal terrain Z fail Less.
        [half[0], half[1], half[2], 255], // Shadow darkens actual destination once.
        [255, 0, 0, 255], // Body is after the unrelated blue body between slots.
    ];
    assert_eq!(image.size, [4, 1]);
    assert_eq!(
        image.rgba,
        expected.into_iter().flatten().collect::<Vec<_>>()
    );
}

#[test]
fn synthetic_optional_replacements_leave_empty_slots_without_resurrecting_source() {
    let (snapshot, body, shadow) = composition_fixture();
    let none = snapshot
        .raster_controlled(None, None, unlit(), &|| false)
        .unwrap();
    assert_eq!(&none.rgba[4..12], &[200, 180, 160, 255, 200, 180, 160, 255]);
    assert_eq!(&none.rgba[12..16], &[0, 0, 255, 255]);
    let only_body = snapshot
        .raster_controlled(Some(body), None, unlit(), &|| false)
        .unwrap();
    assert_eq!(&only_body.rgba[8..12], &[200, 180, 160, 255]);
    assert_eq!(&only_body.rgba[12..16], &[255, 0, 0, 255]);
    let only_shadow = snapshot
        .raster_controlled(None, Some(shadow), unlit(), &|| false)
        .unwrap();
    assert_ne!(&only_shadow.rgba[8..12], &none.rgba[8..12]);
    assert_eq!(&only_shadow.rgba[12..16], &[0, 0, 255, 255]);
}

#[test]
fn synthetic_composition_preserves_inputs_remaps_indices_and_honors_options() {
    let (snapshot, body, shadow) = composition_fixture();
    let body_draw = body.draw.clone();
    let count = Arc::strong_count(&body.surface);
    let hidden = snapshot
        .raster_controlled(
            Some(body.clone()),
            Some(shadow.clone()),
            ViewOptions {
                objects: false,
                ..unlit()
            },
            &|| false,
        )
        .unwrap();
    assert_eq!(hidden.rgba, [200, 180, 160, 255].repeat(4));
    assert!(body.draw == body_draw);
    assert_eq!(body.draw.surface, usize::MAX);
    assert_eq!(Arc::strong_count(&body.surface), count);
    let first = snapshot
        .raster_controlled(Some(body.clone()), Some(shadow.clone()), unlit(), &|| false)
        .unwrap();
    let second = snapshot
        .raster_controlled(Some(body), Some(shadow), unlit(), &|| false)
        .unwrap();
    assert_eq!(first.rgba, second.rgba);
    assert_eq!(snapshot.commands().len(), 5);
}

#[test]
fn synthetic_composition_rejects_wrong_layer_writer_blend_owner_and_bad_buffers() {
    for is_shadow in [false, true] {
        for case in 0..16 {
            let (snapshot, body, shadow) = composition_fixture();
            let mut sprite = if is_shadow { shadow } else { body };
            match case {
                0 => sprite.draw.layer = 0,
                1 => sprite.draw.writes = true,
                2 => Arc::make_mut(&mut sprite.surface).blend = if is_shadow { 0 } else { 1 },
                3 => sprite.draw.owner = if is_shadow { Some(AIRCRAFT) } else { None },
                4 => sprite.draw.owner = Some(999),
                5 => sprite.draw.position[0] = f32::NAN,
                6 => sprite.draw.tint[1] = f32::INFINITY,
                7 => sprite.draw.base = i32::MAX,
                8 => {
                    Arc::make_mut(&mut sprite.surface).rgba.pop();
                }
                9 => {
                    Arc::make_mut(&mut sprite.surface).depth.pop();
                }
                10 => Arc::make_mut(&mut sprite.surface).original = vec![0],
                11 => Arc::make_mut(&mut sprite.surface).framework = vec![0],
                12 => Arc::make_mut(&mut sprite.surface).unlit = vec![0],
                13 => Arc::make_mut(&mut sprite.surface).size = [0, 1],
                14 => Arc::make_mut(&mut sprite.surface).size = [8193, 1],
                _ => Arc::make_mut(&mut sprite.surface).size = [4097, 4096],
            }
            let result = if is_shadow {
                snapshot.raster_controlled(None, Some(sprite), unlit(), &|| false)
            } else {
                snapshot.raster_controlled(Some(sprite), None, unlit(), &|| false)
            };
            assert!(result.is_err(), "shadow={is_shadow}, case={case}");
        }
    }
}

#[test]
fn synthetic_composition_clips_replacements_to_snapshot_without_changing_it() {
    let (snapshot, mut body, _) = composition_fixture();
    body.draw.position = [100., 100.];
    let expected = snapshot
        .raster_controlled(None, None, unlit(), &|| false)
        .unwrap();
    let image = snapshot
        .raster_controlled(Some(body), None, unlit(), &|| false)
        .unwrap();
    assert_eq!(image.rgba, expected.rgba);
    assert_eq!(snapshot.size(), [4, 1]);
}

#[test]
fn synthetic_composition_cancellation_covers_command_walk_and_raster() {
    let (snapshot, body, shadow) = composition_fixture();
    assert!(
        snapshot
            .raster_controlled(None, None, unlit(), &|| true)
            .is_err()
    );
    for stop in [2, 3, 4] {
        let calls = Counter::new(0);
        assert!(
            snapshot
                .raster_controlled(Some(body.clone()), Some(shadow.clone()), unlit(), &|| {
                    calls.set(calls.get() + 1);
                    calls.get() == stop
                })
                .is_err()
        );
        assert_eq!(calls.get(), stop);
    }
}
