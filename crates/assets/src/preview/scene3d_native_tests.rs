use super::*;
use crate::test_support::Fixture;
use std::{cell::Cell, fs};
use vera20k_core::assets::{hva_file::minimal_test_hva, vxl_file::minimal_test_vxl};

fn vxl_bytes() -> Vec<u8> {
    let mut bytes = minimal_test_vxl();
    // Core's fixture ignores the reverse table. Native consumes it: retain
    // actual duplicate-count locations and mark the two empty columns empty.
    let ends = 32 + 770 + 28 + 16;
    for (i, value) in [6i32, -1, -1, 11].into_iter().enumerate() {
        bytes[ends + i * 4..ends + i * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}
fn vpl_bytes(fill: Option<u8>) -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in [16u32, 31, 1, 0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.resize(784, 0);
    bytes.extend((0..=255u8).map(|i| fill.unwrap_or(i)));
    bytes
}
fn fixture() -> Fixture {
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("tank.vxl"), vxl_bytes()).unwrap();
    fs::write(fixture.0.join("voxels.vpl"), vpl_bytes(None)).unwrap();
    fixture
}
fn backend(fixture: &Fixture, limits: PreviewLimits) -> Backend {
    Backend::open(
        &PreviewSource {
            directory: fixture.0.clone(),
            resources: None,
            theater: "TEMPERATE".into(),
            bundled_ice: false,
            revision: String::new(),
        },
        limits,
        &|| false,
    )
    .unwrap()
}
fn selected() -> scene3d::RasterSelection3d {
    scene3d::RasterSelection3d {
        aircraft: None,
        selection: scene3d::Selection3d {
            bound_voxels: None,
            attach_companions: true,
            name: "tank.vxl".into(),
            palette: PaletteSelection::Unit,
            hva: None,
            vpl: None,
        },
        frame: 0,
        facing: 0,
        use_buffer: false,
        remap: None,
    }
}
fn error(backend: &mut Backend, request: &scene3d::RasterSelection3d) -> String {
    format!(
        "{:#}",
        backend
            .decode_vxl_raster(request, &|| false)
            .err()
            .expect("must reject")
    )
}
fn tail(bytes: &[u8]) -> usize {
    32 + 770 + 28 + u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize
}

#[test]
fn fixed_native_matches_production_for_facings_buffer_requests_and_hva() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    // Invalid companions must never be resolved, even with attach=true.
    fs::write(fixture.0.join("tanktur.vxl"), b"broken companion").unwrap();
    fs::write(fixture.0.join("tankbarl.vxl"), b"broken companion").unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let model = VxlFile::from_bytes(&vxl_bytes()).unwrap();
    let hva = HvaFile::from_bytes(&minimal_test_hva()).unwrap();
    let vpl = VplFile::from_bytes(&vpl_bytes(None)).unwrap();
    for facing in [0, 8, 64, 128] {
        for use_buffer in [false, true] {
            for frame in [0, 1] {
                let request = scene3d::RasterSelection3d {
                    facing,
                    use_buffer,
                    frame,
                    ..selected()
                };
                let params = VxlRenderParams {
                    facing,
                    use_buffer,
                    frame: frame as u32,
                    ..Default::default()
                };
                let draw =
                    vxl_raster::prepare_native_draw(&model, Some(&hva), &params, Some(&vpl), None)
                        .unwrap();
                let expected = draw.render_cpu(false).unwrap();
                let loaded = backend.decode_vxl_raster(&request, &|| false).unwrap();
                assert_eq!(loaded.indices, expected.palette_indices);
                assert_eq!(loaded.canvas, [expected.width, expected.height]);
                assert_eq!(loaded.metadata.offset, [draw.rect[0], draw.rect[1]]);
                assert_eq!(loaded.image.info.offset, [0, 0]);
                assert_eq!(loaded.metadata.count, 2);
                assert_eq!(loaded.metadata.index, frame);
                assert_eq!(loaded.metadata.available_indices, vec![0, 1]);
                assert!(loaded.metadata.view_note.contains("rawprimary=tank.vxl"));
                assert!(loaded.metadata.view_note.contains("requested UseBuffer="));
                assert!(loaded.metadata.view_note.contains("engine-owned"));
                assert!(!loaded.metadata.source.is_empty());
            }
        }
    }
}

#[test]
fn missing_default_or_explicit_vpl_is_error_and_new_snapshot_recovers() {
    let fixture = fixture();
    let mut backend = backend(&fixture, PreviewLimits::default());
    fs::remove_file(fixture.0.join("voxels.vpl")).unwrap();
    assert!(error(&mut backend, &selected()).contains("voxels.vpl"));
    let mut request = selected();
    request.selection.vpl = Some("missing.vpl".into());
    assert!(error(&mut backend, &request).contains("missing.vpl"));
    fs::write(fixture.0.join("voxels.vpl"), vpl_bytes(None)).unwrap();
    assert!(
        !backend
            .decode_vxl_raster(&selected(), &|| false)
            .unwrap()
            .indices
            .is_empty()
    );
}

#[test]
fn native_rejects_zero_truncated_and_excessive_vpl_pages() {
    let fixture = fixture();
    let mut backend = backend(&fixture, PreviewLimits::default());
    for (pages, length, diagnostic) in [
        (0u32, 784, "1..=256"),
        (257, 784, "1..=256"),
        (1, 800, "truncated"),
    ] {
        let mut bytes = vpl_bytes(None);
        bytes[8..12].copy_from_slice(&pages.to_le_bytes());
        bytes.truncate(length);
        fs::write(fixture.0.join("voxels.vpl"), bytes).unwrap();
        assert!(error(&mut backend, &selected()).contains(diagnostic));
    }
}

#[test]
fn primary_frame_count_ignores_companion_and_reports_out_of_range() {
    let fixture = fixture();
    fs::write(fixture.0.join("tanktur.hva"), minimal_test_hva()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    assert_eq!(
        backend
            .decode_vxl_raster(&selected(), &|| false)
            .unwrap()
            .metadata
            .count,
        1
    );
    for frame in [1, usize::MAX] {
        let request = scene3d::RasterSelection3d {
            frame,
            ..selected()
        };
        let diagnostic = error(&mut backend, &request);
        assert!(diagnostic.contains("primary_frame_count=1"), "{diagnostic}");
        assert!(diagnostic.contains(&format!("requested={frame}")));
    }
}

#[test]
fn hva_missing_override_bad_later_pose_and_section_mismatch_are_errors() {
    let fixture = fixture();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let mut request = selected();
    request.selection.hva = Some("absent.hva".into());
    assert!(error(&mut backend, &request).contains("absent.hva"));
    request.selection.hva = Some("alternate.hva".into());
    fs::write(fixture.0.join("alternate.hva"), minimal_test_hva()).unwrap();
    assert_eq!(
        backend
            .decode_vxl_raster(&request, &|| false)
            .unwrap()
            .metadata
            .count,
        2
    );
    request = selected();
    for value in [f32::NAN, f32::INFINITY, 1.0e20, 0.0] {
        let mut bytes = minimal_test_hva();
        // Invalid frame 1 must fail even while requesting valid frame 0.
        bytes[88..92].copy_from_slice(&value.to_le_bytes());
        fs::write(fixture.0.join("tank.hva"), bytes).unwrap();
        let diagnostic = error(&mut backend, &request);
        assert!(
            diagnostic.contains("finite")
                || diagnostic.contains("singular")
                || diagnostic.contains("safe range"),
            "{diagnostic}"
        );
    }
    let mut bytes = minimal_test_hva();
    bytes[20..24].copy_from_slice(&2u32.to_le_bytes());
    fs::write(fixture.0.join("tank.hva"), bytes).unwrap();
    assert!(error(&mut backend, &request).contains("section count mismatch"));
    fs::write(fixture.0.join("tank.hva"), b"broken automatic HVA").unwrap();
    assert!(error(&mut backend, &request).contains("tank.hva"));
}

#[test]
fn hsv_is_applied_after_vpl_and_zero_stays_transparent() {
    let fixture = fixture();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let hsv = [128, 255, 200];
    let request = scene3d::RasterSelection3d {
        remap: Some(hsv),
        ..selected()
    };
    fs::write(fixture.0.join("voxels.vpl"), vpl_bytes(Some(17))).unwrap();
    let loaded = backend.decode_vxl_raster(&request, &|| false).unwrap();
    assert!(loaded.indices.contains(&17));
    let c = build_scheme_ramp(hsv)[1];
    for (&index, pixel) in loaded
        .indices
        .iter()
        .zip(loaded.image.rgba.as_chunks::<4>().0)
    {
        assert_eq!(
            *pixel,
            if index == 0 {
                [0; 4]
            } else {
                [c.r, c.g, c.b, c.a]
            }
        );
    }
    fs::write(fixture.0.join("voxels.vpl"), vpl_bytes(Some(0))).unwrap();
    let loaded = backend.decode_vxl_raster(&request, &|| false).unwrap();
    assert!(loaded.metadata.empty);
    assert!(loaded.image.rgba.iter().all(|&v| v == 0));
}

#[test]
fn native_limits_reject_write_peak_dimensions_pixels_and_file_expansion() {
    let fixture = fixture();
    let base = PreviewLimits::default();
    let mut limited = backend(
        &fixture,
        PreviewLimits {
            max_cached_bytes: 1 << 20,
            ..base
        },
    );
    assert!(error(&mut limited, &selected()).contains(tr!(model.budget_native_draw)));
    let mut limited = backend(
        &fixture,
        PreviewLimits {
            max_dimension: 1,
            ..base
        },
    );
    assert!(error(&mut limited, &selected()).contains("dimension"));
    let mut limited = backend(
        &fixture,
        PreviewLimits {
            max_pixels: 8,
            ..base
        },
    );
    assert!(error(&mut limited, &selected()).contains("output pixels"));
    let mut limited = backend(
        &fixture,
        PreviewLimits {
            max_file_bytes: 1000,
            ..base
        },
    );
    assert!(error(&mut limited, &selected()).contains("budget"));
    let mut bytes = vxl_bytes();
    let tail = tail(&bytes);
    bytes[tail + 88..tail + 91].fill(255);
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    assert!(error(&mut backend(&fixture, base), &selected()).contains("grid expansion"));
}

#[test]
fn crop_outside_native_surface_is_error_without_fallback() {
    let fixture = fixture();
    let mut bytes = vxl_bytes();
    let tail = tail(&bytes);
    for axis in 0..3 {
        bytes[tail + 64 + axis * 4..tail + 68 + axis * 4].copy_from_slice(&(-400f32).to_le_bytes());
        bytes[tail + 76 + axis * 4..tail + 80 + axis * 4].copy_from_slice(&400f32.to_le_bytes());
    }
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    let diagnostic = error(
        &mut backend(&fixture, PreviewLimits::default()),
        &selected(),
    );
    assert!(diagnostic.contains("no fallback"), "{diagnostic}");
}

#[test]
fn cancellation_during_preflight_allows_next_request_and_corrupt_file_recovery() {
    let fixture = fixture();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let calls = Cell::new(0usize);
    let cancelled = || {
        calls.set(calls.get() + 1);
        calls.get() >= 12
    };
    let result = backend.decode_vxl_raster(&selected(), &cancelled);
    assert!(result.is_err());
    assert!(calls.get() >= 12);
    assert!(backend.decode_vxl_raster(&selected(), &|| false).is_ok());
    fs::write(fixture.0.join("tank.vxl"), b"truncated").unwrap();
    assert!(error(&mut backend, &selected()).contains("VXL"));
    fs::write(fixture.0.join("tank.vxl"), vxl_bytes()).unwrap();
    assert!(backend.decode_vxl_raster(&selected(), &|| false).is_ok());
}

#[test]
fn native_work_checks_reverse_zero_run_amplification_and_size_overflow() {
    assert!(native_peak(usize::MAX, 1, true).is_err());
    let mut model = VxlFile::from_bytes(&vxl_bytes()).unwrap();
    let spans = model.limbs[0].native_spans.as_mut().unwrap();
    let mut body = vec![0u8; 4096];
    for column in 0..16 {
        body[column * 4..column * 4 + 4].copy_from_slice(&(-1i32).to_le_bytes());
        body[64 + column * 4..68 + column * 4].copy_from_slice(&4090i32.to_le_bytes());
    }
    // Sixteen columns alias one long backwards zero-run stream. Forward
    // starts are empty, so the core parser's forward walk cannot detect it.
    spans.start_offset = 0;
    spans.end_offset = 64;
    spans.data_offset = 0;
    spans.body = body.into();
    model.limbs[0].size_x = 4;
    model.limbs[0].size_y = 4;
    assert!(preflight_native_work(&model, 32, &|| false).is_err());
}

fn bound_part(vxl: &str, hva: Option<&str>) -> scene3d::BoundVoxelPart3d {
    scene3d::BoundVoxelPart3d {
        vxl: vxl.into(),
        hva: hva.map(str::to_owned),
    }
}

#[test]
fn native_rules_binding_uses_independent_primary_hva_identity() {
    let fixture = fixture();
    // A broken automatic same-name HVA must not shadow the exact Rules HVA.
    fs::write(fixture.0.join("tank.hva"), b"wrong automatic HVA").unwrap();
    fs::write(fixture.0.join("aircraft-pose.hva"), minimal_test_hva()).unwrap();
    let mut request = selected();
    request.selection.bound_voxels = Some(scene3d::BoundVoxels3d {
        main: bound_part("TANK.VXL", Some("aircraft-pose.hva")),
        auxiliary: None,
        barrel: None,
    });
    request.selection.hva = Some("ignored-override.hva".into());
    let loaded = backend(&fixture, PreviewLimits::default())
        .decode_vxl_raster(&request, &|| false)
        .unwrap();
    assert!(loaded.metadata.view_note.contains("aircraft-pose.hva"));
    assert_eq!(loaded.metadata.count, 2);
}

#[test]
fn missing_automatic_hva_reports_rigid_pose_in_the_current_language() {
    let _chinese = ra2_map_i18n::enter(ra2_map_i18n::Language::Chinese);
    let fixture = fixture();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let note = backend
        .decode_vxl_raster(&selected(), &|| false)
        .unwrap()
        .metadata
        .view_note;
    assert!(note.contains("刚性姿态"));
    assert!(!note.contains("tank.hva"));
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    assert!(note.contains("rigid (no HVA bound/available)"));
    assert!(!note.contains("tank.hva"));
}

#[test]
fn native_rules_explicit_rigid_suppresses_automatic_hva() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), b"must not be parsed").unwrap();
    let mut request = selected();
    request.selection.bound_voxels = Some(scene3d::BoundVoxels3d {
        main: bound_part("tank.vxl", None),
        auxiliary: None,
        barrel: None,
    });
    request.selection.hva = Some("also-ignored.hva".into());
    let loaded = backend(&fixture, PreviewLimits::default())
        .decode_vxl_raster(&request, &|| false)
        .unwrap();
    assert_eq!(loaded.metadata.count, 1);
    assert!(
        loaded
            .metadata
            .view_note
            .contains("rigid (no HVA bound/available)")
    );
}

#[test]
fn native_rules_binding_rejects_selection_main_identity_mismatch() {
    let fixture = fixture();
    let mut request = selected();
    request.selection.bound_voxels = Some(scene3d::BoundVoxels3d {
        main: bound_part("other.vxl", None),
        auxiliary: Some(bound_part("tanktur.vxl", None)),
        barrel: Some(bound_part("tankbarl.vxl", None)),
    });
    let diagnostic = error(&mut backend(&fixture, PreviewLimits::default()), &request);
    assert!(
        diagnostic.contains("selection name does not match bound main VXL"),
        "{diagnostic}"
    );
}

// These are synthetic VXL/HVA fixtures, checked against the pinned native CPU
// entry points. They are not live-game/runtime locomotor parity captures.
fn aircraft_request(kind: scene3d::AircraftRasterKind3d) -> scene3d::RasterSelection3d {
    let mut request = selected();
    request.selection.bound_voxels = Some(scene3d::BoundVoxels3d {
        main: bound_part("tank.vxl", Some("tank.hva")),
        auxiliary: None,
        barrel: None,
    });
    request.aircraft = Some(scene3d::AircraftRaster3d {
        kind,
        primary_facing: 0x1200,
        secondary_facing: 0x9800,
        pitch_radians: 0.15,
        roll_radians: -0.2,
        shadow_slope: 4,
        shadow_index: 0,
        considered_aircraft: true,
        no_shadow: false,
        shadow_only: false,
    });
    request
}

#[test]
fn aircraft_none_preserves_raw_primary_params_and_output_contract() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let mut request = selected();
    request.facing = 71;
    request.frame = 1;
    request.use_buffer = true;
    let params = native_raster_params(&request);
    assert_eq!(params.facing, 71);
    assert_eq!(params.frame, 1);
    assert_eq!(params.slope_type, 0);
    assert_eq!(params.body_tilt, None);
    assert!(params.use_buffer);
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let loaded = backend(&fixture, PreviewLimits::default())
        .decode_vxl_raster(&request, &|| false)
        .unwrap();
    assert!(
        loaded
            .metadata
            .view_note
            .starts_with("fixed native CPU rawprimary=")
    );
    assert!(!loaded.metadata.view_note.contains("aircraft static pose"));
    assert_eq!(loaded.metadata.index, 1);
}

#[test]
fn aircraft_body_uses_secondary_fly_and_primary_rocket_with_independent_tilt() {
    for kind in [
        scene3d::AircraftRasterKind3d::Fly,
        scene3d::AircraftRasterKind3d::Rocket,
    ] {
        let request = aircraft_request(kind);
        let aircraft = request.aircraft.unwrap();
        let params = native_raster_params(&request);
        let (facing, tilt) = match kind {
            scene3d::AircraftRasterKind3d::Fly => (
                aircraft.secondary_facing,
                vxl_raster::BodyTilt::FlyNormal {
                    aircraft_pitch: 0.0,
                    pitch: aircraft.pitch_radians,
                    roll: aircraft.roll_radians,
                },
            ),
            scene3d::AircraftRasterKind3d::Rocket => (
                aircraft.primary_facing,
                vxl_raster::BodyTilt::Rocket(aircraft.pitch_radians),
            ),
        };
        assert_ne!(aircraft.primary_facing, aircraft.secondary_facing);
        assert_eq!(params.facing, vxl_raster::voxel_facing_step_u16(facing) * 8);
        assert_eq!(params.body_tilt, Some(tilt));
        assert_eq!(params.slope_type, 0);
    }
}

#[test]
fn aircraft_body_output_matches_strict_native_prepare_and_keeps_frame() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let model = VxlFile::from_bytes(&vxl_bytes()).unwrap();
    let hva = HvaFile::from_bytes(&minimal_test_hva()).unwrap();
    let vpl = VplFile::from_bytes(&vpl_bytes(None)).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    for kind in [
        scene3d::AircraftRasterKind3d::Fly,
        scene3d::AircraftRasterKind3d::Rocket,
    ] {
        let mut request = aircraft_request(kind);
        request.frame = 1;
        let a = request.aircraft.unwrap();
        let params = VxlRenderParams {
            frame: 1,
            facing: vxl_raster::voxel_facing_step_u16(match kind {
                scene3d::AircraftRasterKind3d::Fly => a.secondary_facing,
                scene3d::AircraftRasterKind3d::Rocket => a.primary_facing,
            }) * 8,
            body_tilt: Some(match kind {
                scene3d::AircraftRasterKind3d::Fly => vxl_raster::BodyTilt::FlyNormal {
                    aircraft_pitch: 0.0,
                    pitch: a.pitch_radians,
                    roll: a.roll_radians,
                },
                scene3d::AircraftRasterKind3d::Rocket => {
                    vxl_raster::BodyTilt::Rocket(a.pitch_radians)
                }
            }),
            ..Default::default()
        };
        let prepared =
            vxl_raster::prepare_native_draw(&model, Some(&hva), &params, Some(&vpl), None).unwrap();
        let rect = prepared.rect;
        let expected = prepared.render_cpu(false).unwrap();
        let loaded = backend.decode_vxl_raster(&request, &|| false).unwrap();
        assert_eq!(loaded.indices, expected.palette_indices);
        assert_eq!(loaded.metadata.offset, [rect[0], rect[1]]);
        assert_eq!(loaded.metadata.index, 1);
        assert_eq!(loaded.metadata.count, 2);
        assert!(
            loaded
                .metadata
                .view_note
                .contains("static pose (not runtime)")
        );
        assert!(loaded.metadata.view_note.contains("no fallback"));
    }
}

#[test]
fn aircraft_requires_binding_and_finite_angles_then_recovers() {
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let mut request = aircraft_request(scene3d::AircraftRasterKind3d::Fly);
    request.selection.bound_voxels = None;
    assert!(error(&mut backend, &request).contains("requires bound_voxels"));
    for shadow_only in [false, true] {
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for pitch in [true, false] {
                request = aircraft_request(scene3d::AircraftRasterKind3d::Fly);
                let a = request.aircraft.as_mut().unwrap();
                a.shadow_only = shadow_only;
                if pitch {
                    a.pitch_radians = value;
                } else {
                    a.roll_radians = value;
                }
                assert!(error(&mut backend, &request).contains("must be finite"));
            }
        }
    }
    let good = aircraft_request(scene3d::AircraftRasterKind3d::Fly);
    assert!(backend.decode_vxl_raster(&good, &|| false).is_ok());
    assert!(backend.decode_vxl_raster(&good, &|| true).is_err());
    assert!(backend.decode_vxl_raster(&good, &|| false).is_ok());
}

#[test]
fn aircraft_shadow_uses_frame_zero_no_body_tilt_and_native_black_mask() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let model = VxlFile::from_bytes(&vxl_bytes()).unwrap();
    let hva = HvaFile::from_bytes(&minimal_test_hva()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    for kind in [
        scene3d::AircraftRasterKind3d::Fly,
        scene3d::AircraftRasterKind3d::Rocket,
    ] {
        for slope in [0, 4, 16] {
            for considered in [false, true] {
                let mut request = aircraft_request(kind);
                request.frame = 1;
                request.remap = Some([128, 255, 200]);
                let a = request.aircraft.as_mut().unwrap();
                a.shadow_only = true;
                a.shadow_slope = slope;
                a.considered_aircraft = considered;
                let facing = match kind {
                    scene3d::AircraftRasterKind3d::Fly => a.secondary_facing,
                    scene3d::AircraftRasterKind3d::Rocket => a.primary_facing,
                };
                let params = native_raster_params(&request);
                assert_eq!(params.frame, 0);
                assert_eq!(params.body_tilt, None);
                let expected = vxl_raster::shadow::render(
                    &model,
                    Some(&hva),
                    &VxlRenderParams {
                        frame: 0,
                        slope_type: slope,
                        facing: vxl_raster::voxel_facing_step_u16(facing) * 8,
                        ..Default::default()
                    },
                    0,
                    considered,
                )
                .unwrap();
                assert!(expected.palette_indices.iter().any(|&i| i != 0));
                let loaded = backend.decode_vxl_raster(&request, &|| false).unwrap();
                assert_eq!(loaded.indices, expected.palette_indices);
                assert_eq!(loaded.canvas, [expected.width, expected.height]);
                assert_eq!(
                    loaded.metadata.offset,
                    [expected.offset_x as i32, expected.offset_y as i32]
                );
                assert_eq!(loaded.metadata.index, 1, "body frame must remain selected");
                assert_eq!(loaded.image.info.index, 1);
                assert_eq!(loaded.metadata.count, 2);
                assert!(loaded.metadata.view_note.contains("shadow frame=0"));
                for (&index, rgba) in loaded
                    .indices
                    .iter()
                    .zip(loaded.image.rgba.as_chunks::<4>().0)
                {
                    assert_eq!(
                        rgba,
                        if index == 0 {
                            &[0, 0, 0, 0]
                        } else {
                            &[0, 0, 0, 255]
                        }
                    );
                }
                // Changing body animation/tilt cannot change this shadow.
                request.frame = 0;
                let a = request.aircraft.as_mut().unwrap();
                a.pitch_radians = -0.7;
                a.roll_radians = 0.9;
                let other = backend.decode_vxl_raster(&request, &|| false).unwrap();
                assert_eq!(other.image.rgba, loaded.image.rgba);
                assert_eq!(other.metadata.offset, loaded.metadata.offset);
            }
        }
    }
}

#[test]
fn aircraft_shadow_none_cases_are_explicit_transparent_not_body_fallback() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    for (no_shadow, index, slope, note) in [
        (true, 0, 0, "NoShadow"),
        (false, -1, 0, "invalid ShadowIndex"),
        (false, 1, 0, "invalid ShadowIndex"),
        (false, i32::MAX, 0, "invalid ShadowIndex"),
        (false, 0, 17, "unsupported shadow slope"),
        (false, 0, 255, "unsupported shadow slope"),
    ] {
        let mut request = aircraft_request(scene3d::AircraftRasterKind3d::Fly);
        request.frame = 1;
        let a = request.aircraft.as_mut().unwrap();
        a.shadow_only = true;
        a.no_shadow = no_shadow;
        a.shadow_index = index;
        a.shadow_slope = slope;
        let loaded = backend.decode_vxl_raster(&request, &|| false).unwrap();
        assert_eq!(loaded.canvas, [1, 1]);
        assert_eq!(loaded.indices, [0]);
        assert_eq!(loaded.image.rgba, [0, 0, 0, 0]);
        assert!(loaded.metadata.empty);
        assert_eq!(loaded.metadata.index, 1);
        assert!(loaded.metadata.view_note.contains("shadow=none"));
        assert!(loaded.metadata.view_note.contains(note));
    }
    let mut empty = vxl_bytes();
    let body = 32 + 770 + 28;
    for column in 0..8 {
        empty[body + column * 4..body + column * 4 + 4].copy_from_slice(&(-1i32).to_le_bytes());
    }
    fs::write(fixture.0.join("tank.vxl"), empty).unwrap();
    let mut request = aircraft_request(scene3d::AircraftRasterKind3d::Fly);
    request.aircraft.as_mut().unwrap().shadow_only = true;
    let loaded = backend.decode_vxl_raster(&request, &|| false).unwrap();
    assert_eq!(loaded.canvas, [1, 1]);
    assert!(loaded.metadata.view_note.contains("empty native shadow"));
}

#[test]
fn aircraft_shadow_index_selects_native_section_and_considered_changes_geometry() {
    let fixture = fixture();
    // Two sections share the bounded span stream but have distinct bounds.
    let mut bytes = vxl_bytes();
    let header = 32 + 770;
    let mut second_header = bytes[header..header + 28].to_vec();
    second_header[16..20].copy_from_slice(&1u32.to_le_bytes());
    bytes.splice(header + 28..header + 28, second_header);
    bytes[20..24].copy_from_slice(&2u32.to_le_bytes());
    bytes[24..28].copy_from_slice(&2u32.to_le_bytes());
    let mut second_tail = bytes[bytes.len() - 92..].to_vec();
    for (i, value) in [3f32, -2., 1., 15., 6., 8.].into_iter().enumerate() {
        second_tail[64 + 4 * i..68 + 4 * i].copy_from_slice(&value.to_le_bytes());
    }
    bytes.extend(second_tail);
    fs::write(fixture.0.join("tank.vxl"), &bytes).unwrap();
    let model = VxlFile::from_bytes(&bytes).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let mut outputs = Vec::new();
    for index in [0, 1] {
        for considered in [false, true] {
            let mut request = aircraft_request(scene3d::AircraftRasterKind3d::Fly);
            request.selection.bound_voxels.as_mut().unwrap().main.hva = None;
            let a = request.aircraft.as_mut().unwrap();
            a.shadow_only = true;
            a.shadow_slope = 0;
            a.shadow_index = index;
            a.considered_aircraft = considered;
            let expected = vxl_raster::shadow::render(
                &model,
                None,
                &native_raster_params(&request),
                index,
                considered,
            )
            .unwrap();
            let loaded = backend.decode_vxl_raster(&request, &|| false).unwrap();
            assert_eq!(loaded.indices, expected.palette_indices);
            assert_eq!(loaded.canvas, [expected.width, expected.height]);
            outputs.push((loaded.canvas, loaded.metadata.offset, loaded.indices));
        }
    }
    assert_ne!(
        outputs[0], outputs[2],
        "selected section must affect native geometry"
    );
    assert_ne!(
        outputs[2], outputs[3],
        "ConsideredAircraft must select half viewer"
    );
}

#[test]
fn aircraft_body_keeps_strict_crop_and_hva_validation_including_shadow_requests() {
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let mut request = aircraft_request(scene3d::AircraftRasterKind3d::Fly);
    request.frame = 2;
    assert!(error(&mut backend, &request).contains("frame out of range"));
    request.frame = 0;
    request.aircraft.as_mut().unwrap().shadow_only = true;
    fs::write(fixture.0.join("tank.hva"), b"malformed HVA").unwrap();
    assert!(backend.decode_vxl_raster(&request, &|| false).is_err());
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    request.aircraft.as_mut().unwrap().shadow_only = false;
    let mut bytes = vxl_bytes();
    let tail = tail(&bytes);
    for axis in 0..3 {
        bytes[tail + 64 + axis * 4..tail + 68 + axis * 4].copy_from_slice(&(-400f32).to_le_bytes());
        bytes[tail + 76 + axis * 4..tail + 80 + axis * 4].copy_from_slice(&400f32.to_le_bytes());
    }
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    assert!(error(&mut backend, &request).contains("no fallback"));
    fs::write(fixture.0.join("tank.vxl"), vxl_bytes()).unwrap();
    assert!(backend.decode_vxl_raster(&request, &|| false).is_ok());
}

// Synchronous dual-page tests use the same synthetic native fixtures as the
// single-page tests above. They do not claim live locomotor parity.
fn aircraft_source(fixture: &Fixture) -> PreviewSource {
    PreviewSource {
        directory: fixture.0.clone(),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: String::new(),
    }
}

fn pair_error(
    source: &PreviewSource,
    request: &scene3d::RasterSelection3d,
    limits: PreviewLimits,
) -> String {
    format!(
        "{:#}",
        scene3d::load_aircraft_raster_pages(source, request, limits, &|| false)
            .err()
            .expect("must reject pair")
    )
}

fn assert_pair_page_matches(page: &scene3d::AircraftRasterPage3d, single: &Loaded) {
    assert_eq!(page.image.width, single.image.width);
    assert_eq!(page.image.height, single.image.height);
    assert_eq!(page.image.rgba, single.image.rgba);
    assert_eq!(page.canvas, single.canvas);
    assert_eq!(
        serde_json::to_value(&page.image.info).unwrap(),
        serde_json::to_value(&single.image.info).unwrap()
    );
    assert_eq!(
        format!("{:?}", page.metadata),
        format!("{:?}", single.metadata)
    );
}

#[test]
fn aircraft_pair_matches_each_single_page_and_ignores_requested_page() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let source = aircraft_source(&fixture);
    let limits = PreviewLimits::default();
    let mut backend = backend(&fixture, limits);
    for kind in [
        scene3d::AircraftRasterKind3d::Fly,
        scene3d::AircraftRasterKind3d::Rocket,
    ] {
        for use_buffer in [false, true] {
            let mut request = aircraft_request(kind);
            request.frame = 1;
            request.remap = Some([100, 255, 200]);
            request.use_buffer = use_buffer;
            let body = backend.decode_vxl_raster(&request, &|| false).unwrap();
            request.aircraft.as_mut().unwrap().shadow_only = true;
            let shadow = backend.decode_vxl_raster(&request, &|| false).unwrap();
            for requested_shadow in [false, true] {
                request.aircraft.as_mut().unwrap().shadow_only = requested_shadow;
                let pages =
                    scene3d::load_aircraft_raster_pages(&source, &request, limits, &|| false)
                        .unwrap();
                assert_pair_page_matches(&pages.body, &body);
                assert_pair_page_matches(&pages.shadow, &shadow);
                assert_eq!(pages.shadow.metadata.index, 1);
                assert_eq!(pages.shadow.metadata.count, 2);
                assert!(pages.shadow.metadata.view_note.contains("rendered frame=0"));
                for pixel in pages.shadow.image.rgba.as_chunks::<4>().0.iter() {
                    assert_eq!(&pixel[..3], &[0, 0, 0]);
                    assert!(pixel[3] == 0 || pixel[3] == 255);
                }
            }
        }
    }
}

#[test]
fn aircraft_pair_absent_shadow_does_not_block_or_change_body() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let source = aircraft_source(&fixture);
    let limits = PreviewLimits::default();
    let request = aircraft_request(scene3d::AircraftRasterKind3d::Fly);
    let expected = backend(&fixture, limits)
        .decode_vxl_raster(&request, &|| false)
        .unwrap();
    for (no_shadow, index, slope, reason) in [
        (true, 0, 4, "NoShadow"),
        (false, -1, 4, "invalid ShadowIndex"),
        (false, 1, 4, "invalid ShadowIndex"),
        (false, 0, 17, "unsupported shadow slope"),
        (false, 0, 255, "unsupported shadow slope"),
    ] {
        let mut request = request.clone();
        let aircraft = request.aircraft.as_mut().unwrap();
        aircraft.no_shadow = no_shadow;
        aircraft.shadow_index = index;
        aircraft.shadow_slope = slope;
        aircraft.shadow_only = true;
        let pages =
            scene3d::load_aircraft_raster_pages(&source, &request, limits, &|| false).unwrap();
        assert_eq!(pages.body.image.rgba, expected.image.rgba);
        assert_eq!(pages.body.metadata.offset, expected.metadata.offset);
        assert_eq!(pages.shadow.canvas, [1, 1]);
        assert_eq!(pages.shadow.image.rgba, [0; 4]);
        assert!(pages.shadow.metadata.empty);
        assert!(pages.shadow.metadata.view_note.contains(reason));
    }
}

#[test]
fn aircraft_pair_limits_charge_both_retained_pages_and_sum_pixels() {
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let source = aircraft_source(&fixture);
    let base = PreviewLimits::default();
    let request = aircraft_request(scene3d::AircraftRasterKind3d::Fly);
    // The old page fits this budget, but the new pair must reserve both pages
    // while all native/parser/source allocations are still charged.
    let limited = PreviewLimits {
        max_cached_bytes: 1536 * 1024,
        ..base
    };
    assert!(
        backend(&fixture, limited)
            .decode_vxl_raster(&request, &|| false)
            .is_ok()
    );
    assert!(pair_error(&source, &request, limited).contains(tr!(model.budget_aircraft_pages)));
    let pages = scene3d::load_aircraft_raster_pages(&source, &request, base, &|| false).unwrap();
    let pixels = |page: &scene3d::AircraftRasterPage3d| {
        page.image.width as usize * page.image.height as usize
    };
    let total = pixels(&pages.body) + pixels(&pages.shadow);
    assert!(
        pair_error(
            &source,
            &request,
            PreviewLimits {
                max_pixels: total - 1,
                ..base
            }
        )
        .contains("pixels")
    );
    let exact = scene3d::load_aircraft_raster_pages(
        &source,
        &request,
        PreviewLimits {
            max_pixels: total,
            ..base
        },
        &|| false,
    )
    .unwrap();
    assert_eq!(exact.body.image.rgba, pages.body.image.rgba);
    assert_eq!(exact.shadow.image.rgba, pages.shadow.image.rgba);
    assert!(
        pair_error(
            &source,
            &request,
            PreviewLimits {
                max_dimension: 1,
                ..base
            }
        )
        .contains("dimension")
    );
    assert!(
        pair_error(
            &source,
            &request,
            PreviewLimits {
                max_file_bytes: 1,
                ..base
            }
        )
        .contains("budget")
    );
    assert!(
        pair_error(
            &source,
            &request,
            PreviewLimits {
                max_frames: 1,
                ..base
            }
        )
        .contains("HVA")
    );
    for limits in [
        PreviewLimits {
            max_file_bytes: 0,
            ..base
        },
        PreviewLimits {
            max_cached_bytes: 0,
            ..base
        },
        PreviewLimits {
            max_pixels: 0,
            ..base
        },
        PreviewLimits {
            max_dimension: 0,
            ..base
        },
        PreviewLimits {
            max_frames: 0,
            ..base
        },
    ] {
        assert!(pair_error(&source, &request, limits).contains("positive"));
    }
}

#[test]
fn aircraft_pair_cancellation_rejects_partial_outputs_and_fresh_call_recovers() {
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let source = aircraft_source(&fixture);
    let limits = PreviewLimits::default();
    let request = aircraft_request(scene3d::AircraftRasterKind3d::Fly);
    // Warm materialization before measuring cancellation checkpoints: the cold
    // cache creation path can legitimately have more checkpoints than reuse.
    scene3d::load_aircraft_raster_pages(&source, &request, limits, &|| false).unwrap();
    let calls = Cell::new(0usize);
    let expected = scene3d::load_aircraft_raster_pages(&source, &request, limits, &|| {
        calls.set(calls.get() + 1);
        false
    })
    .unwrap();
    let total = calls.get();
    assert!(total > 12);
    for stop in [1, 12, total / 2, total - 1, total] {
        let calls = Cell::new(0usize);
        let cancelled = || {
            calls.set(calls.get() + 1);
            calls.get() >= stop
        };
        let diagnostic = format!(
            "{:#}",
            scene3d::load_aircraft_raster_pages(&source, &request, limits, &cancelled)
                .err()
                .expect("cancelled pair cannot expose either page")
        );
        assert!(diagnostic.contains("取消"), "{diagnostic}");
        assert!(calls.get() >= stop);
    }
    let retry = scene3d::load_aircraft_raster_pages(&source, &request, limits, &|| false).unwrap();
    assert_eq!(retry.body.image.rgba, expected.body.image.rgba);
    assert_eq!(retry.shadow.image.rgba, expected.shadow.image.rgba);
}

#[test]
fn aircraft_pair_binding_pose_and_corrupt_source_errors_recover_without_fallback() {
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let source = aircraft_source(&fixture);
    let limits = PreviewLimits::default();
    let request = aircraft_request(scene3d::AircraftRasterKind3d::Fly);
    let mut invalid = request.clone();
    invalid.aircraft = None;
    assert!(pair_error(&source, &invalid, limits).contains("aircraft inputs"));
    invalid = request.clone();
    invalid.selection.bound_voxels = None;
    assert!(pair_error(&source, &invalid, limits).contains("bound_voxels"));
    for angle in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        invalid = request.clone();
        invalid.aircraft.as_mut().unwrap().pitch_radians = angle;
        assert!(pair_error(&source, &invalid, limits).contains("finite"));
        invalid = request.clone();
        invalid.aircraft.as_mut().unwrap().roll_radians = angle;
        assert!(pair_error(&source, &invalid, limits).contains("finite"));
    }
    fs::write(fixture.0.join("tank.hva"), b"broken HVA").unwrap();
    let diagnostic = pair_error(&source, &request, limits);
    assert!(
        diagnostic.contains("HVA") && diagnostic.contains("tank.hva"),
        "{diagnostic}"
    );
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let mut bytes = vxl_bytes();
    let tail = tail(&bytes);
    for axis in 0..3 {
        bytes[tail + 64 + axis * 4..tail + 68 + axis * 4].copy_from_slice(&(-400f32).to_le_bytes());
        bytes[tail + 76 + axis * 4..tail + 80 + axis * 4].copy_from_slice(&400f32.to_le_bytes());
    }
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    assert!(pair_error(&source, &request, limits).contains("no fallback"));
    fs::write(fixture.0.join("tank.vxl"), vxl_bytes()).unwrap();
    assert!(scene3d::load_aircraft_raster_pages(&source, &request, limits, &|| false).is_ok());
}

#[test]
fn aircraft_pair_checks_revision_skips_catalog_and_owns_results_after_source_drop() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
    let mut source = aircraft_source(&fixture);
    let request = aircraft_request(scene3d::AircraftRasterKind3d::Fly);
    // These limits are irrelevant to the pair: no browser catalog is built.
    let limits = PreviewLimits {
        max_catalog_entries: 0,
        max_scan_entries: 0,
        ..Default::default()
    };
    let view = ResourceView::open(&source.directory, None, &|| false).unwrap();
    source.revision = view.revision.id();
    drop(view);
    let pages = scene3d::load_aircraft_raster_pages(&source, &request, limits, &|| false).unwrap();
    source.revision.push_str("-wrong");
    assert!(pair_error(&source, &request, limits).contains("revision"));
    drop(source);
    drop(fixture);
    assert_eq!(
        pages.body.image.rgba.len(),
        pages.body.image.width as usize * pages.body.image.height as usize * 4
    );
    assert!(
        pages
            .body
            .image
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] != 0)
    );
    assert_eq!(
        pages.shadow.image.rgba.len(),
        pages.shadow.image.width as usize * pages.shadow.image.height as usize * 4
    );
    assert!(
        pages
            .body
            .metadata
            .view_note
            .contains("static pose (not runtime)")
    );
}
