//! Include under `preview/tests.rs`: #[path = "scene3d_tests.rs"] mod scene3d_tests;
use super::*;
use std::cell::Cell;
use vera20k_core::assets::{hva_file::minimal_test_hva, vxl_file::minimal_test_vxl};

fn selected(name: &str) -> scene3d::Selection3d {
    scene3d::Selection3d {
        bound_voxels: None,
        name: name.into(),
        palette: PaletteSelection::Unit,
        hva: None,
        vpl: None,
        attach_companions: false,
    }
}
fn fixture() -> Fixture {
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("tank.vxl"), minimal_test_vxl()).unwrap();
    fixture
}
fn put_hva(fixture: &Fixture, name: &str, frames: usize) {
    let original = minimal_test_hva();
    let mut bytes = original[..40].to_vec();
    bytes[16..20].copy_from_slice(&(frames as u32).to_le_bytes());
    for index in 0..frames {
        let start = 40 + (index % 2) * 48;
        bytes.extend_from_slice(&original[start..start + 48]);
    }
    fs::write(fixture.0.join(name), bytes).unwrap();
}
fn vpl() -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in [16u32, 31, 2, 0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.resize(784, 0);
    bytes.extend(0..=255u8);
    bytes.extend([42; 256]);
    bytes
}
fn tail(bytes: &[u8]) -> usize {
    32 + u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize * 770
        + u32::from_le_bytes(bytes[20..24].try_into().unwrap()) as usize * 28
        + u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize
}
fn error(backend: &mut Backend, selected: &scene3d::Selection3d) -> String {
    format!(
        "{:#}",
        backend.decode_scene3d(selected, &|| false).unwrap_err()
    )
}

#[test]
fn scene3d_rigid_missing_automatic_hva_and_vpl_have_provenance_and_warning() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    let scene = backend(&fixture)
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    assert_eq!(scene.frame_count, 1);
    assert_eq!(scene.voxel_count, 3);
    assert_eq!(scene.parts.len(), 1);
    assert_eq!(scene.parts[0].role, scene3d::PartRole3d::Body);
    assert!(!scene.parts[0].vertices.is_empty());
    assert_eq!(scene.parts[0].animation_bounds, scene.parts[0].bounds);
    assert_eq!(
        scene.parts[0].poses[0],
        [
            [1., 0., 0., 0.],
            [0., 1., 0., 0.],
            [0., 0., 1., 0.],
            [0., 0., 0., 1.],
        ]
    );
    assert!(scene.vpl.is_empty());
    assert!(
        scene
            .warnings
            .iter()
            .any(|s| s.to_string().contains("studio/unlit"))
    );
    for dependency in &scene.dependencies {
        assert_eq!(
            dependency.bytes,
            fs::metadata(fixture.0.join(&dependency.name))
                .unwrap()
                .len() as usize
        );
        assert!(!dependency.source.is_empty());
    }
    assert!(
        scene
            .dependencies
            .iter()
            .any(|d| d.name == "tank.vxl" && d.source == scene.source)
    );
    assert!(
        scene
            .dependencies
            .iter()
            .any(|d| d.name == "unittem.pal" && d.source == scene.palette_source)
    );
}

#[test]
fn scene3d_existing_broken_auto_hva_is_an_error_not_rigid_fallback() {
    let fixture = fixture();
    fs::write(fixture.0.join("tank.hva"), b"broken").unwrap();
    assert!(error(&mut backend(&fixture), &selected("tank.vxl")).contains("tank.hva"));
}

#[test]
fn scene3d_explicit_missing_dependencies_are_errors() {
    let fixture = fixture();
    let mut backend = backend(&fixture);
    for hva in [true, false] {
        let mut request = selected("tank.vxl");
        if hva {
            request.hva = Some("missing.hva".into());
        } else {
            request.vpl = Some("missing.vpl".into());
        }
        assert!(error(&mut backend, &request).contains("missing."));
    }
}

#[test]
fn scene3d_explicit_hva_vpl_and_named_pal_preserve_data_and_real_frames() {
    let fixture = fixture();
    fs::write(fixture.0.join("lighting.vpl"), vpl()).unwrap();
    put_hva(&fixture, "alternate.hva", 2);
    fs::write(fixture.0.join("custom.pal"), [7u8; 768]).unwrap();
    fs::write(fixture.0.join("tank.hva"), b"broken but overridden").unwrap();
    let mut request = selected("tank.vxl");
    request.hva = Some("alternate.hva".into());
    request.vpl = Some("lighting.vpl".into());
    request.palette = PaletteSelection::Named("custom.pal".into());
    let mut backend = backend(&fixture);
    assert!(
        backend
            .catalog
            .entries
            .iter()
            .any(|entry| entry.name == "tank.vxl")
    );
    for name in ["alternate.hva", "tank.hva", "lighting.vpl"] {
        assert!(
            backend.catalog.search(name, None).next().is_none(),
            "{name}"
        );
    }
    let scene = backend.decode_scene3d(&request, &|| false).unwrap();
    assert_eq!(scene.frame_count, 2);
    assert_eq!(scene.parts[0].poses.len(), 2);
    assert_eq!(scene.parts[0].poses[1][3], [1., 2., 3., 1.]);
    assert_eq!(scene.palette[1], [28, 28, 28, 255]);
    assert_eq!(scene.vpl[0][19], 19);
    assert_eq!(scene.vpl[1][19], 42);
    assert!(scene.dependencies.iter().any(|d| d.name == "alternate.hva"));
    assert!(!scene.dependencies.iter().any(|d| d.name == "tank.hva"));
}

#[test]
fn scene3d_vpl_remap_range_is_diagnosed_without_rewriting_pages() {
    let _chinese = ra2_map_i18n::enter(ra2_map_i18n::Language::Chinese);
    let fixture = fixture();
    let mut bytes = vpl();
    bytes[..8].copy_from_slice(&[8u32.to_le_bytes(), 15u32.to_le_bytes()].concat());
    fs::write(fixture.0.join("voxels.vpl"), bytes).unwrap();
    let scene = backend(&fixture)
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    let warning = scene
        .warnings
        .iter()
        .find(|w| w.to_string().contains("8..15"))
        .unwrap();
    assert!(
        warning
            .to_string()
            .contains("voxels.vpl 的换色范围为 8..15")
    );
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    assert!(
        warning
            .to_string()
            .contains("voxels.vpl: remap range 8..15")
    );
    assert_eq!(scene.vpl[1], [42; 256]);
}

#[test]
fn scene3d_existing_broken_automatic_vpl_does_not_enable_unlit_fallback() {
    let fixture = fixture();
    fs::write(fixture.0.join("voxels.vpl"), b"broken").unwrap();
    assert!(error(&mut backend(&fixture), &selected("tank.vxl")).contains("voxels.vpl"));
}

#[test]
fn scene3d_palette_selection_tracks_theater_and_named_override() {
    let fixture = fixture();
    let mut backend = backend(&fixture);
    let mut request = selected("tank.vxl");
    request.palette = PaletteSelection::Iso;
    let iso = backend.decode_scene3d(&request, &|| false).unwrap();
    assert_eq!(iso.palette_name, "isotem.pal");
    assert_eq!(iso.palette[1], [12, 20, 28, 255]);
    request.palette = PaletteSelection::Unit;
    let unit = backend.decode_scene3d(&request, &|| false).unwrap();
    assert_eq!(unit.palette[1], [60, 80, 100, 255]);
    request.palette = PaletteSelection::Named("absent.pal".into());
    assert!(error(&mut backend, &request).contains("absent.pal"));
}

#[test]
fn scene3d_sources_are_bounded_before_reading_and_accumulated() {
    let fixture = fixture();
    let limits = PreviewLimits {
        max_file_bytes: 900,
        ..Default::default()
    };
    let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    assert!(error(&mut backend, &selected("tank.vxl")).contains("budget"));
    let mut bytes = minimal_test_vxl();
    bytes.resize(7_000, 0);
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    put_hva(&fixture, "tank.hva", 2);
    let mut bytes = fs::read(fixture.0.join("tank.hva")).unwrap();
    bytes.resize(7_000, 0);
    fs::write(fixture.0.join("tank.hva"), bytes).unwrap();
    let limits = PreviewLimits {
        max_file_bytes: 8_000,
        max_cached_bytes: 20_000,
        ..Default::default()
    };
    let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    assert!(error(&mut backend, &selected("tank.vxl")).contains("budget"));
}

#[test]
fn scene3d_expanded_grid_is_rejected_before_core_allocates() {
    let fixture = fixture();
    let mut bytes = minimal_test_vxl();
    let tail = tail(&bytes);
    bytes[tail + 88..tail + 91].fill(255);
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    assert!(error(&mut backend(&fixture), &selected("tank.vxl")).contains("grid expansion"));
}

#[test]
fn scene3d_grid_budget_is_independent_of_source_byte_count() {
    let fixture = fixture();
    let limits = PreviewLimits {
        max_pixels: 7,
        ..Default::default()
    };
    let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    assert!(error(&mut backend, &selected("tank.vxl")).contains("grid expansion"));
}

#[test]
fn scene3d_preflight_uses_header_limb_number_to_select_tailer() {
    let fixture = fixture();
    let mut bytes = minimal_test_vxl();
    let at = tail(&bytes);
    let mut second = bytes[at..at + 92].to_vec();
    second[88..91].fill(255);
    bytes.extend(second);
    bytes[24..28].copy_from_slice(&2u32.to_le_bytes());
    bytes[32 + 770 + 16..32 + 770 + 20].copy_from_slice(&1u32.to_le_bytes());
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    assert!(error(&mut backend(&fixture), &selected("tank.vxl")).contains("grid expansion"));
}

#[test]
fn scene3d_malicious_vxl_counts_and_nonfinite_bounds_are_rejected() {
    let fixture = fixture();
    for (offset, value) in [(20, 129u32), (16, u32::MAX), (24, 0), (28, u32::MAX)] {
        let mut bytes = minimal_test_vxl();
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
        assert!(!error(&mut backend(&fixture), &selected("tank.vxl")).is_empty());
    }
    for relative in [12, 16, 64, 76] {
        let mut bytes = minimal_test_vxl();
        let tail = tail(&bytes);
        bytes[tail + relative..tail + relative + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
        assert!(error(&mut backend(&fixture), &selected("tank.vxl")).contains("finite"));
    }
}

#[test]
fn scene3d_hva_frame_count_section_count_and_nonfinite_matrices_are_checked() {
    let fixture = fixture();
    for (offset, value, message) in [
        (16, 0, "frame count"),
        (16, u32::MAX, "frame count"),
        (20, 2, "section count"),
        (40, f32::INFINITY.to_bits(), "finite"),
    ] {
        let mut bytes = minimal_test_hva();
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        fs::write(fixture.0.join("tank.hva"), bytes).unwrap();
        assert!(error(&mut backend(&fixture), &selected("tank.vxl")).contains(message));
    }
    put_hva(&fixture, "tank.hva", 2);
    let limits = PreviewLimits {
        max_frames: 1,
        ..Default::default()
    };
    let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    assert!(error(&mut backend, &selected("tank.vxl")).contains("frame count"));
}

#[test]
fn scene3d_hva_names_diagnose_but_never_reorder_or_reject_native_index_pairing() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    let mut bytes = minimal_test_hva();
    bytes[24..40].fill(0);
    bytes[24..29].copy_from_slice(b"other");
    fs::write(fixture.0.join("tank.hva"), bytes).unwrap();
    let scene = backend(&fixture)
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    assert_eq!(scene.parts[0].poses[1][3], [1., 2., 3., 1.]);
    assert!(
        scene
            .warnings
            .iter()
            .any(|w| w.to_string().contains("paired by native section index"))
    );
}

#[test]
fn scene3d_hva_core_and_output_matrix_budgets_are_combined_before_allocation() {
    let fixture = fixture();
    put_hva(&fixture, "tank.hva", 2_000);
    let limits = PreviewLimits {
        // Let the doubled 96 KiB loose-source peak fit so this still
        // specifically reaches the combined parser/output pose budget.
        max_cached_bytes: 230_000,
        ..Default::default()
    };
    let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    assert!(
        error(&mut backend, &selected("tank.vxl"))
            .contains(ra2_map_i18n::tr!(model.budget_hva_poses))
    );
}

#[test]
fn scene3d_cancel_during_preflight_and_next_request_recover_without_catalog_rebuild() {
    let fixture = fixture();
    let mut backend = backend(&fixture);
    let catalog = backend.catalog.clone();
    let calls = Cell::new(0);
    let cancelled = || {
        calls.set(calls.get() + 1);
        calls.get() >= 12
    };
    assert!(
        backend
            .decode_scene3d(&selected("tank.vxl"), &cancelled)
            .is_err()
    );
    let first = backend
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    let second = backend
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    assert!(Arc::ptr_eq(&catalog, &backend.catalog));
    assert!(!Arc::ptr_eq(&first, &second));
    assert_eq!(
        first.parts[0].vertices.len(),
        second.parts[0].vertices.len()
    );
}

#[test]
fn scene3d_companions_preserve_roles_real_frame_counts_and_max_timeline() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    for (name, mode) in [("tanktur.vxl", 2), ("tankbarl.vxl", 3)] {
        let mut bytes = minimal_test_vxl();
        let at = tail(&bytes);
        bytes[at + 91] = mode;
        fs::write(fixture.0.join(name), bytes).unwrap();
    }
    put_hva(&fixture, "tank.hva", 2);
    put_hva(&fixture, "tanktur.hva", 3);
    let mut request = selected("tank.vxl");
    request.attach_companions = true;
    let scene = backend(&fixture)
        .decode_scene3d(&request, &|| false)
        .unwrap();
    assert_eq!(scene.frame_count, 3);
    assert_eq!(scene.parts.len(), 3);
    assert_eq!(scene.voxel_count, 9);
    for (part, (role, frames)) in scene.parts.iter().zip([
        (scene3d::PartRole3d::Body, 2),
        (scene3d::PartRole3d::Turret, 3),
        (scene3d::PartRole3d::Barrel, 1),
    ]) {
        assert_eq!(part.role, role);
        assert_eq!(part.poses.len(), frames);
        let expected_mode = match role {
            scene3d::PartRole3d::Body => 4,
            scene3d::PartRole3d::Turret => 2,
            scene3d::PartRole3d::Barrel => 3,
        };
        assert_eq!(part.normals_mode, expected_mode);
        assert!(part.animation_bounds.is_some());
    }
    assert!(scene.warnings.iter().any(|w| {
        w.to_string()
            .contains("ART attachment points are NOT applied")
    }));
    for name in [
        "tank.vxl",
        "tank.hva",
        "tanktur.vxl",
        "tanktur.hva",
        "tankbarl.vxl",
    ] {
        assert!(scene.dependencies.iter().any(|d| d.name == name));
    }
}

#[test]
fn scene3d_companion_missing_is_normal_but_broken_present_is_an_error() {
    let fixture = fixture();
    let mut request = selected("tank.vxl");
    request.attach_companions = true;
    assert_eq!(
        backend(&fixture)
            .decode_scene3d(&request, &|| false)
            .unwrap()
            .parts
            .len(),
        1
    );
    fs::write(fixture.0.join("tanktur.vxl"), b"broken").unwrap();
    assert!(error(&mut backend(&fixture), &request).contains("tanktur.vxl"));
    request.attach_companions = false;
    assert!(
        backend(&fixture)
            .decode_scene3d(&request, &|| false)
            .is_ok()
    );
    fs::write(fixture.0.join("tanktur.vxl"), minimal_test_vxl()).unwrap();
    fs::write(fixture.0.join("tanktur.hva"), b"broken").unwrap();
    request.attach_companions = true;
    assert!(error(&mut backend(&fixture), &request).contains("tanktur.hva"));
}

#[test]
fn scene3d_companion_suffix_never_recursively_attaches_more_companions() {
    let fixture = fixture();
    for suffix in ["tur", "barl"] {
        let name = format!("tank{suffix}.vxl");
        fs::write(fixture.0.join(&name), minimal_test_vxl()).unwrap();
        fs::write(fixture.0.join(format!("tank{suffix}tur.vxl")), b"broken").unwrap();
        let mut request = selected(&name);
        request.attach_companions = true;
        assert_eq!(
            backend(&fixture)
                .decode_scene3d(&request, &|| false)
                .unwrap()
                .parts
                .len(),
            1
        );
    }
}

#[test]
fn scene3d_companion_expanded_grids_share_one_budget() {
    let fixture = fixture();
    fs::write(fixture.0.join("tanktur.vxl"), minimal_test_vxl()).unwrap();
    let limits = PreviewLimits {
        max_pixels: 15,
        ..Default::default()
    };
    let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    let mut request = selected("tank.vxl");
    request.attach_companions = true;
    assert!(error(&mut backend, &request).contains("grid expansion"));
}

#[test]
fn scene3d_native_span_tolerances_are_not_replaced_with_a_stricter_grammar() {
    let fixture = fixture();
    let original = minimal_test_vxl();
    let body = 32 + 770 + 28;
    let spans = body + 32;
    // Engine ignores duplicate count. Preserve that behavior in the worker.
    let mut bytes = original.clone();
    bytes[spans + 6] = 99;
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    assert!(
        backend(&fixture)
            .decode_scene3d(&selected("tank.vxl"), &|| false)
            .is_ok()
    );
    // Insert a zero-progress empty span without changing occupied voxels.
    let old_tail = tail(&original);
    let mut bytes = original[..spans].to_vec();
    bytes.extend([0, 0, 0]);
    bytes.extend_from_slice(&original[spans..]);
    let body_size = u32::from_le_bytes(bytes[28..32].try_into().unwrap());
    bytes[28..32].copy_from_slice(&(body_size + 3).to_le_bytes());
    bytes[body + 12..body + 16].copy_from_slice(&10i32.to_le_bytes());
    assert_eq!(tail(&bytes), old_tail + 3);
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    let scene = backend(&fixture)
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    assert_eq!(scene.voxel_count, 3);
}

#[test]
fn scene3d_switch_discards_old_picture_streams_and_refreshes_loose_snapshots() {
    let fixture = fixture();
    let png = vera20k_core::assets::picture_file::encode_frames(2, 1, &[vec![7u8; 8]]).unwrap();
    fs::write(fixture.0.join("color.png"), png).unwrap();
    let mut backend = backend(&fixture);
    backend
        .decode(&selection(AssetKind::Picture, "color.png", 0), &|| false)
        .unwrap();
    assert!(!backend.cached_picture_names().is_empty());
    let catalog = backend.catalog.clone();
    let old = backend
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    assert!(backend.cached_picture_names().is_empty());
    fs::write(fixture.0.join("tank.vxl"), b"broken after old snapshot").unwrap();
    assert!(error(&mut backend, &selected("tank.vxl")).contains("tank.vxl"));
    assert!(!old.parts[0].vertices.is_empty());
    assert!(Arc::ptr_eq(&catalog, &backend.catalog));
}

#[test]
fn scene3d_all_hva_sections_use_limb_zero_scale_and_normals_mode() {
    let fixture = fixture();
    let original = minimal_test_vxl();
    let at = tail(&original);
    let headers = 32 + 770;
    let mut bytes = original[..headers].to_vec();
    bytes[20..24].copy_from_slice(&2u32.to_le_bytes());
    bytes[24..28].copy_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&original[headers..headers + 28]);
    let mut header = original[headers..headers + 28].to_vec();
    header[..16].fill(0);
    header[..6].copy_from_slice(b"turret");
    header[16..20].copy_from_slice(&1u32.to_le_bytes());
    bytes.extend(header);
    bytes.extend_from_slice(&original[headers + 28..at]);
    for (scale, mode) in [(2.5f32, 2), (91.0, 4)] {
        let mut tail = original[at..].to_vec();
        tail[12..16].copy_from_slice(&scale.to_le_bytes());
        tail[91] = mode;
        bytes.extend(tail);
    }
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    let original = minimal_test_hva();
    let mut hva = original[..24].to_vec();
    hva[20..24].copy_from_slice(&2u32.to_le_bytes());
    hva.extend_from_slice(&original[24..40]);
    let mut name = [0u8; 16];
    name[..6].copy_from_slice(b"turret");
    hva.extend(name);
    for frame in 0..2 {
        for _ in 0..2 {
            hva.extend_from_slice(&original[40 + frame * 48..40 + (frame + 1) * 48]);
        }
    }
    fs::write(fixture.0.join("tank.hva"), hva).unwrap();
    let scene = backend(&fixture)
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    assert_eq!(scene.parts.len(), 2);
    for part in &scene.parts {
        assert_eq!(part.poses[1][3], [2.5, 5., 7.5, 1.]);
        assert_eq!(
            part.normals_mode, 2,
            "every section uses this VXL's limb zero"
        );
        let (lo, hi) = part.bounds.unwrap();
        assert_eq!(
            part.animation_bounds,
            Some((lo, [hi[0] + 2.5, hi[1] + 5., hi[2] + 7.5]))
        );
    }
}

#[test]
fn scene3d_engine_valid_zero_page_vpl_is_diagnosed_not_rejected() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    let mut bytes = vpl();
    bytes[8..12].copy_from_slice(&0u32.to_le_bytes());
    bytes.truncate(784);
    fs::write(fixture.0.join("voxels.vpl"), bytes).unwrap();
    let scene = backend(&fixture)
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    assert!(scene.vpl.is_empty());
    assert!(
        scene
            .warnings
            .iter()
            .any(|w| w.to_string().contains("zero lighting pages"))
    );
}

#[test]
fn scene3d_mesh_build_and_companion_meshes_share_total_memory_budget() {
    let fixture = fixture();
    // Isolated voxels expose many faces without requiring a large source file.
    // Search bounded policy sizes rather than rely on architecture struct sizes.
    fs::write(fixture.0.join("tanktur.vxl"), minimal_test_vxl()).unwrap();
    fs::write(fixture.0.join("tankbarl.vxl"), minimal_test_vxl()).unwrap();
    let mut saw_primary_only_fit = false;
    for bytes in (12_000..50_000).step_by(512) {
        let limits = PreviewLimits {
            max_cached_bytes: bytes,
            ..Default::default()
        };
        let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
        let mut request = selected("tank.vxl");
        if backend.decode_scene3d(&request, &|| false).is_ok() {
            request.attach_companions = true;
            if backend.decode_scene3d(&request, &|| false).is_err() {
                saw_primary_only_fit = true;
                break;
            }
        }
    }
    assert!(
        saw_primary_only_fit,
        "companion meshes must not each receive a fresh full byte budget"
    );
}

#[test]
fn scene3d_companion_real_pose_storage_accumulates_across_models() {
    let fixture = fixture();
    fs::write(fixture.0.join("tanktur.vxl"), minimal_test_vxl()).unwrap();
    put_hva(&fixture, "tank.hva", 1_000);
    put_hva(&fixture, "tanktur.hva", 1_000);
    let limits = PreviewLimits {
        max_cached_bytes: 250_000,
        ..Default::default()
    };
    let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    let mut request = selected("tank.vxl");
    assert!(backend.decode_scene3d(&request, &|| false).is_ok());
    request.attach_companions = true;
    assert!(error(&mut backend, &request).contains(ra2_map_i18n::tr!(model.budget_hva_poses)));
}

#[test]
fn scene3d_partial_empty_column_outside_file_uses_core_tolerance() {
    let fixture = fixture();
    let mut bytes = minimal_test_vxl();
    let body = 32 + 770 + 28;
    bytes[body..body + 4].copy_from_slice(&i32::MAX.to_le_bytes());
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    let scene = backend(&fixture)
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    assert_eq!(scene.voxel_count, 1);
}

#[test]
fn scene3d_repeated_zero_span_scans_have_a_separate_work_budget() {
    let fixture = fixture();
    let original = minimal_test_vxl();
    let at = tail(&original);
    let headers = 32 + 770;
    let mut bytes = original[..headers + 28].to_vec();
    // 10x10x1 grid, all columns point at the SAME long empty span sequence.
    let body_size = 100 * 8 + 30_000;
    bytes[28..32].copy_from_slice(&(body_size as u32).to_le_bytes());
    bytes.resize(bytes.len() + body_size, 0);
    // End each repeated column normally before it reaches the tailer. Otherwise
    // core rejects the first scan's accidental tailer span before repetition.
    let final_span = bytes.len() - 3;
    bytes[final_span..].copy_from_slice(&[1, 0, 0]);
    let mut section = original[at..at + 92].to_vec();
    section[..4].copy_from_slice(&0u32.to_le_bytes());
    section[4..8].copy_from_slice(&400u32.to_le_bytes());
    section[8..12].copy_from_slice(&800u32.to_le_bytes());
    section[88..91].copy_from_slice(&[10, 10, 1]);
    bytes.extend(section);
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    let diagnostic = error(&mut backend(&fixture), &selected("tank.vxl"));
    assert!(diagnostic.contains("work budget"), "{diagnostic}");
}

fn put_scene3d_mix(fixture: &Fixture, name: &str, bytes: &[u8]) {
    let mut archive = 1u16.to_le_bytes().to_vec();
    archive.extend((bytes.len() as u32).to_le_bytes());
    archive.extend(vera20k_core::assets::mix_hash::mix_hash(name).to_le_bytes());
    archive.extend(0u32.to_le_bytes());
    archive.extend((bytes.len() as u32).to_le_bytes());
    archive.extend(bytes);
    fs::write(fixture.0.join("cachemd.mix"), archive).unwrap();
}

#[test]
fn scene3d_source_peak_uses_remaining_budget_with_exact_and_odd_boundaries() {
    // MIX is borrowed, but the source-independent read limit intentionally
    // reserves two copies there too. It must still use the same VFS winner.
    for archived in [false, true] {
        let fixture = fixture();
        let mut bytes = vpl();
        bytes.resize(16_384, 0);
        if archived {
            put_scene3d_mix(&fixture, "voxels.vpl", &bytes);
        } else {
            fs::write(fixture.0.join("voxels.vpl"), &bytes).unwrap();
        }
        let already_used = std::mem::size_of::<scene3d::Scene3d>() + 8192 + 768;
        for remaining in [2 * bytes.len() - 1, 2 * bytes.len(), 2 * bytes.len() + 1] {
            let limits = PreviewLimits {
                max_cached_bytes: already_used + remaining,
                ..Default::default()
            };
            let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
            let result = backend.decode_scene3d(&selected("tank.vxl"), &|| false);
            if remaining < 2 * bytes.len() {
                let diagnostic = format!("{:#}", result.unwrap_err());
                assert!(diagnostic.contains("3D source voxels.vpl"), "{diagnostic}");
                assert!(diagnostic.contains("cumulative budget"), "{diagnostic}");
            } else {
                let scene = result.unwrap();
                assert_eq!(scene.vpl.len(), 2);
                let dependency = scene
                    .dependencies
                    .iter()
                    .find(|d| d.name == "voxels.vpl")
                    .unwrap();
                assert_eq!(dependency.bytes, bytes.len());
                assert_eq!(
                    dependency.source.to_lowercase().contains("cachemd.mix"),
                    archived
                );
            }
        }
    }
}

#[test]
fn scene3d_oversized_loose_winner_does_not_fall_back_to_smaller_mix_entry() {
    let fixture = fixture();
    put_scene3d_mix(&fixture, "voxels.vpl", &vpl());
    let mut bytes = vpl();
    bytes.resize(16_384, 0);
    fs::write(fixture.0.join("voxels.vpl"), &bytes).unwrap();
    let limits = PreviewLimits {
        max_cached_bytes: std::mem::size_of::<scene3d::Scene3d>() + 8192 + 768 + 32_767,
        ..Default::default()
    };
    let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    let diagnostic = error(&mut backend, &selected("tank.vxl"));
    assert!(diagnostic.contains("3D source voxels.vpl"), "{diagnostic}");
    // With sufficient allowance, the loose winner still wins over the MIX.
    let scene = super::backend(&fixture)
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    let dependency = scene
        .dependencies
        .iter()
        .find(|d| d.name == "voxels.vpl")
        .unwrap();
    assert_eq!(dependency.bytes, bytes.len());
    assert!(!dependency.source.to_lowercase().contains("cachemd.mix"));
}

#[test]
fn scene3d_vpl_gpu_page_limit_accepts_256_and_rejects_larger_headers_before_copies() {
    let fixture = fixture();
    let mut bytes = vpl();
    bytes[8..12].copy_from_slice(&256u32.to_le_bytes());
    bytes.resize(784 + 256 * 256, 42);
    fs::write(fixture.0.join("voxels.vpl"), &bytes).unwrap();
    let scene = backend(&fixture)
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    assert_eq!(scene.vpl.len(), 256);
    assert_eq!(scene.vpl[255], [42; 256]);
    for pages in [257u32, u32::MAX] {
        bytes[8..12].copy_from_slice(&pages.to_le_bytes());
        // Header alone must produce the GPU diagnostic, not a truncation,
        // arithmetic-overflow or allocation error. No page copying is needed.
        fs::write(fixture.0.join("voxels.vpl"), &bytes[..12]).unwrap();
        let diagnostic = error(&mut backend(&fixture), &selected("tank.vxl"));
        assert!(diagnostic.contains("voxels.vpl"), "{diagnostic}");
        assert!(
            diagnostic.contains(&format!("VPL has {pages}")),
            "{diagnostic}"
        );
        assert!(diagnostic.contains("at most 256"), "{diagnostic}");
    }
}

#[test]
fn scene3d_animation_bounds_union_rotated_corners_not_only_min_and_max() {
    let fixture = fixture();
    let mut hva = minimal_test_hva();
    // Rotate 90 degrees about Z, then translate the second frame.
    let pose = [0f32, -1., 0., 10., 1., 0., 0., 20., 0., 0., 1., 30.];
    for (i, value) in pose.into_iter().enumerate() {
        hva[88 + i * 4..92 + i * 4].copy_from_slice(&value.to_le_bytes());
    }
    fs::write(fixture.0.join("tank.hva"), hva).unwrap();
    let scene = backend(&fixture)
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    let part = &scene.parts[0];
    let (lo, hi) = part.bounds.unwrap();
    assert_eq!(
        part.animation_bounds,
        Some((
            [
                lo[0].min(10. - hi[1]),
                lo[1].min(20. + lo[0]),
                lo[2].min(30. + lo[2])
            ],
            [
                hi[0].max(10. - lo[1]),
                hi[1].max(20. + hi[0]),
                hi[2].max(30. + hi[2])
            ],
        ))
    );
}

#[test]
fn scene3d_unsafe_poses_are_rejected_without_rewriting_hva_and_can_be_repaired() {
    let fixture = fixture();
    for (offset, value, expected) in [
        (40, 0f32, "singular"),
        (40, 1.0e-9, "near-singular"),
        (52, 1.0e7 + 1., "safe range"),
        // A legal matrix can still send geometry beyond the framing limit.
        (52, 1.0e7, "transformed geometry bounds"),
    ] {
        let mut hva = minimal_test_hva();
        hva[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        fs::write(fixture.0.join("tank.hva"), &hva).unwrap();
        let mut backend = backend(&fixture);
        let diagnostic = error(&mut backend, &selected("tank.vxl"));
        assert!(diagnostic.contains(expected), "{diagnostic}");
        assert_eq!(fs::read(fixture.0.join("tank.hva")).unwrap(), hva);
        fs::write(fixture.0.join("tank.hva"), minimal_test_hva()).unwrap();
        assert!(
            backend
                .decode_scene3d(&selected("tank.vxl"), &|| false)
                .is_ok()
        );
    }
    // Reflections have negative determinant but are safe and must remain valid.
    let mut hva = minimal_test_hva();
    hva[40..44].copy_from_slice(&(-1f32).to_le_bytes());
    fs::write(fixture.0.join("tank.hva"), hva).unwrap();
    assert!(
        backend(&fixture)
            .decode_scene3d(&selected("tank.vxl"), &|| false)
            .is_ok()
    );
}

#[test]
fn scene3d_geometry_coordinates_obey_gpu_safe_range() {
    let fixture = fixture();
    for value in [1.0e7f32, 1.0e7 + 1.] {
        let mut bytes = minimal_test_vxl();
        let at = tail(&bytes) + 76;
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
        let result = backend(&fixture).decode_scene3d(&selected("tank.vxl"), &|| false);
        if value <= 1.0e7 {
            assert!(result.is_ok(), "{result:?}");
        } else {
            let diagnostic = format!("{:#}", result.unwrap_err());
            assert!(diagnostic.contains("VXL geometry bounds"), "{diagnostic}");
        }
    }
}

#[test]
fn scene3d_empty_geometry_has_no_animation_bounds() {
    let fixture = fixture();
    let mut bytes = minimal_test_vxl();
    let body = 32 + 770 + 28;
    // Four empty columns, using the core's negative-start sentinel.
    bytes[body..body + 16].fill(0xff);
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    put_hva(&fixture, "tank.hva", 2);
    let scene = backend(&fixture)
        .decode_scene3d(&selected("tank.vxl"), &|| false)
        .unwrap();
    assert_eq!(scene.voxel_count, 0);
    assert!(scene.parts[0].bounds.is_none());
    assert!(scene.parts[0].animation_bounds.is_none());
    assert_eq!(scene.parts[0].poses.len(), 2);
}

/// Opt-in installation survey. Never calls Fixture, writes game files, or applies
/// map/preview fixture overlays. Missing multi-frame HVA is a finding, not a pass
/// for real animation coverage. The report survives individual decode failures.
#[test]
#[ignore = "read-only real installation audit; set RA2_MAP_SCENE3D_AUDIT_GAME_DIR (default D:/rc2/yl)"]
fn scene3d_real_installation_catalog_audit() -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use vera20k_core::assets::{
        asset_manager::{AssetManager, MediaArchiveMode},
        hva_file::HvaFile,
    };

    let directory = std::env::var_os("RA2_MAP_SCENE3D_AUDIT_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("D:/rc2/yl"))
        .canonicalize()
        .context("audit game directory; set RA2_MAP_SCENE3D_AUDIT_GAME_DIR")?;
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .context("audit workspace root")?
        .canonicalize()?;
    ensure!(
        !workspace.starts_with(&directory),
        "audit output must be outside the installation"
    );
    let output = workspace.join("target");
    fs::create_dir_all(&output)?;
    let output = output.canonicalize()?;
    ensure!(
        !output.starts_with(&directory),
        "audit target must be outside the installation"
    );
    let output = output.join("scene3d-installation-audit.json");
    let source = PreviewSource {
        directory: directory.clone(),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: String::new(),
    };
    let limits = PreviewLimits::default();
    let mut backend = Backend::open(&source, limits, &|| false)?;
    // Match Backend's installation-only VFS, including automatic extension and
    // theater archive policy. Re-read only dependencies already validated by
    // decode_scene3d, so raw HVA counts do not conflate rigid fallback with HVA.
    let view = ResourceView::open(&directory, None, &|| false)?;
    let mut manager = AssetManager::with_mod_and_ares(
        &directory,
        None,
        MediaArchiveMode::STOCK_DIGITAL,
        view.ares,
        &Default::default(),
    )?
    .with_selected_ini_roots(
        view.ini_config()
            .resolve(|_| true)
            .map_err(anyhow::Error::msg)?,
    );
    let def =
        vera20k_core::rules::theater::theater_def(&source.theater).context("audit theater")?;
    manager.activate_theater_archives(&source.theater, def.mix_archives)?;
    let names: Vec<_> = backend
        .catalog
        .search("", Some(AssetKind::Vxl))
        .map(|entry| entry.name.clone())
        .collect();
    let mut entries = Vec::new();
    let mut failures = Vec::new();
    let mut excluded = Vec::new();
    let mut multiframe = Vec::new();
    let bounds_json = |bounds: Option<([f32; 3], [f32; 3])>| {
        bounds.map(|(min, max)| {
            serde_json::json!({
                "min": min, "max": max,
                "size": std::array::from_fn::<_, 3, _>(|axis| max[axis] - min[axis]),
            })
        })
    };
    for name in &names {
        if name.to_ascii_lowercase().starts_with("__editor_") {
            excluded.push(name.clone());
            continue;
        }
        let result = (|| -> anyhow::Result<serde_json::Value> {
            // Each Catalog VXL (including turrets/barrels) is audited separately.
            // No authored or explicit alternate HVA/palette is supplied.
            let scene = backend.decode_scene3d(&selected(name), &|| false)?;
            let mut dependencies = Vec::new();
            let mut candidates = Vec::new();
            for dependency in &scene.dependencies {
                let mut record = serde_json::json!({
                    "name": dependency.name, "source": dependency.source,
                    "bytes": dependency.bytes,
                });
                if dependency.name.to_ascii_lowercase().ends_with(".hva") {
                    let asset = manager
                        .resolve_ref_bounded(&dependency.name, limits.max_file_bytes)?
                        .context("decoded HVA dependency disappeared during audit")?;
                    ensure!(
                        asset.source_archive == dependency.source
                            && asset.bytes.len() == dependency.bytes,
                        "HVA dependency source changed during audit: {}",
                        dependency.name
                    );
                    let hva = HvaFile::from_bytes(asset.bytes)?;
                    ensure!(
                        scene.frame_count == hva.frame_count as usize
                            && scene
                                .parts
                                .iter()
                                .all(|part| part.poses.len() == hva.frame_count as usize),
                        "production poses differ from actual HVA frame count: {}",
                        dependency.name
                    );
                    record["actual_frame_count"] = hva.frame_count.into();
                    record["section_count"] = hva.section_count.into();
                    if hva.frame_count > 1 {
                        candidates.push(serde_json::json!({
                            "vxl": name, "hva": dependency.name, "source": dependency.source,
                            "actual_frame_count": hva.frame_count,
                            "pose_changes": scene.parts.iter().any(|part| part.poses.windows(2).any(|p| p[0] != p[1])),
                        }));
                    }
                }
                dependencies.push(record);
            }
            let parts: Vec<_> = scene
                .parts
                .iter()
                .map(|part| {
                    serde_json::json!({
                        "name": part.name, "role": format!("{:?}", part.role),
                        "pose_frames": part.poses.len(), "bounds": bounds_json(part.bounds),
                        "animation_bounds": bounds_json(part.animation_bounds),
                        "vertices": part.vertices.len(), "triangles": part.indices.len() / 3,
                    })
                })
                .collect();
            let mut bounds: Option<([f32; 3], [f32; 3])> = None;
            for (min, max) in scene.parts.iter().filter_map(|part| part.animation_bounds) {
                bounds = Some(match bounds {
                    None => (min, max),
                    Some((lo, hi)) => (
                        std::array::from_fn(|axis| lo[axis].min(min[axis])),
                        std::array::from_fn(|axis| hi[axis].max(max[axis])),
                    ),
                });
            }
            multiframe.extend(candidates);
            Ok(serde_json::json!({
                "name": name, "source": scene.source, "status": "decoded",
                "frame_count": scene.frame_count, "voxel_count": scene.voxel_count,
                "geometry_bytes": scene.geometry_bytes, "animation_bounds": bounds_json(bounds),
                "parts": parts, "dependencies": dependencies, "warnings": scene.warnings.iter().map(ToString::to_string).collect::<Vec<_>>(),
            }))
        })();
        match result {
            Ok(entry) => entries.push(entry),
            Err(error) => {
                let entry = serde_json::json!({"name": name, "status": "error", "error": format!("{error:#}")});
                failures.push(entry.clone());
                entries.push(entry);
            }
        }
    }
    let decoded = entries.len() - failures.len();
    let report = serde_json::json!({
        "directory": directory, "theater": source.theater, "installation_only": true,
        "catalog_scope": "production PreviewCatalog known VXL names; not exhaustive MIX hash enumeration",
        "catalog_truncated": backend.catalog.truncated, "catalog_notes": backend.catalog.notes.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "catalog_vxl_count": names.len(), "decoded_count": decoded,
        "excluded_editor_fixture_names": excluded, "entries": entries, "failures": failures,
        "real_multiframe_hva_candidates": multiframe,
        "real_multiframe_hva_found": !multiframe.is_empty(),
        "real_multiframe_hva_viewport_verified": false,
    });
    fs::write(&output, serde_json::to_vec_pretty(&report)?)?;
    eprintln!(
        "Installation audit: {decoded}/{} VXL decoded, {} real multi-frame HVA candidates; {}",
        names.len(),
        multiframe.len(),
        output.display()
    );
    for candidate in &multiframe {
        eprintln!("real multi-frame HVA candidate: {candidate}");
    }
    ensure!(
        !backend.catalog.truncated,
        "production Catalog was truncated; see {}",
        output.display()
    );
    ensure!(
        decoded > 0,
        "no installation VXL decoded; see {}",
        output.display()
    );
    ensure!(
        failures.is_empty(),
        "{} installation VXL audit failures; see {}",
        failures.len(),
        output.display()
    );
    Ok(())
}

fn bound_part(vxl: &str, hva: Option<&str>) -> scene3d::BoundVoxelPart3d {
    scene3d::BoundVoxelPart3d {
        vxl: vxl.into(),
        hva: hva.map(str::to_owned),
    }
}

fn bound_request() -> scene3d::Selection3d {
    scene3d::Selection3d {
        bound_voxels: Some(scene3d::BoundVoxels3d {
            main: bound_part("tank.vxl", None),
            auxiliary: None,
            barrel: None,
        }),
        ..selected("tank.vxl")
    }
}

#[test]
fn scene3d_rules_binding_uses_exact_parts_and_independent_hva_identities() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture();
    for name in ["alternate.vxl", "gun.vxl"] {
        fs::write(fixture.0.join(name), minimal_test_vxl()).unwrap();
    }
    for name in [
        "tank.hva",
        "alternate.hva",
        "gun.hva",
        "override.hva",
        "tanktur.vxl",
        "tankbarl.vxl",
    ] {
        fs::write(fixture.0.join(name), b"poison guessed dependency").unwrap();
    }
    put_hva(&fixture, "body-pose.hva", 2);
    put_hva(&fixture, "aux-pose.hva", 3);
    put_hva(&fixture, "barrel-pose.hva", 4);
    let mut request = bound_request();
    request.attach_companions = true;
    request.hva = Some("override.hva".into());
    request.bound_voxels = Some(scene3d::BoundVoxels3d {
        main: bound_part("TANK.VXL", Some("body-pose.hva")),
        auxiliary: Some(bound_part("alternate.vxl", Some("aux-pose.hva"))),
        barrel: Some(bound_part("gun.vxl", Some("barrel-pose.hva"))),
    });
    let scene = backend(&fixture)
        .decode_scene3d(&request, &|| false)
        .unwrap();
    assert_eq!(scene.frame_count, 4);
    assert_eq!(scene.parts.len(), 3);
    assert_eq!(
        scene
            .parts
            .iter()
            .map(|p| (p.role, p.poses.len()))
            .collect::<Vec<_>>(),
        [
            (scene3d::PartRole3d::Body, 2),
            (scene3d::PartRole3d::Turret, 3),
            (scene3d::PartRole3d::Barrel, 4)
        ]
    );
    let names: Vec<_> = scene
        .dependencies
        .iter()
        .map(|d| d.name.to_ascii_lowercase())
        .collect();
    assert_eq!(
        names,
        [
            "unittem.pal",
            "tank.vxl",
            "body-pose.hva",
            "alternate.vxl",
            "aux-pose.hva",
            "gun.vxl",
            "barrel-pose.hva"
        ]
    );
    let body = scene
        .dependencies
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case("tank.vxl"))
        .unwrap();
    assert_eq!(scene.source, body.source);
    assert!(scene.warnings.iter().any(|w| {
        w.to_string()
            .contains("ART attachment offsets are not applied")
    }));
}

#[test]
fn scene3d_rules_explicit_rigid_and_absent_parts_suppress_discovery() {
    let fixture = fixture();
    for name in [
        "tank.hva",
        "alternate.hva",
        "gun.hva",
        "tanktur.vxl",
        "tankbarl.vxl",
    ] {
        fs::write(fixture.0.join(name), b"broken auto asset").unwrap();
    }
    let mut request = bound_request();
    request.attach_companions = true;
    request.hva = Some("missing.hva".into());
    let mut backend = backend(&fixture);
    let scene = backend.decode_scene3d(&request, &|| false).unwrap();
    assert_eq!(scene.parts.len(), 1);
    assert_eq!(scene.frame_count, 1);
    assert_eq!(
        scene
            .dependencies
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>(),
        ["unittem.pal", "tank.vxl"]
    );
    for name in ["alternate.vxl", "gun.vxl"] {
        fs::write(fixture.0.join(name), minimal_test_vxl()).unwrap();
    }
    let bound = request.bound_voxels.as_mut().unwrap();
    bound.auxiliary = Some(bound_part("alternate.vxl", None));
    bound.barrel = Some(bound_part("gun.vxl", None));
    let scene = backend.decode_scene3d(&request, &|| false).unwrap();
    assert_eq!(scene.parts.len(), 3);
    assert!(scene.parts.iter().all(|p| p.poses.len() == 1));
    assert!(!scene.dependencies.iter().any(|d| d.name.ends_with(".hva")));
}

#[test]
fn scene3d_rules_every_declared_part_and_hva_is_required() {
    let fixture = fixture();
    // Valid guessed companions must not replace missing explicit bindings.
    for name in ["tanktur.vxl", "tankbarl.vxl"] {
        fs::write(fixture.0.join(name), minimal_test_vxl()).unwrap();
    }
    put_hva(&fixture, "tank.hva", 2);
    let mut backend = backend(&fixture);
    for role in [
        scene3d::PartRole3d::Body,
        scene3d::PartRole3d::Turret,
        scene3d::PartRole3d::Barrel,
    ] {
        let mut request = bound_request();
        let bound = request.bound_voxels.as_mut().unwrap();
        match role {
            scene3d::PartRole3d::Body => {
                request.name = "missing.vxl".into();
                bound.main.vxl = request.name.clone();
            }
            scene3d::PartRole3d::Turret => bound.auxiliary = Some(bound_part("missing.vxl", None)),
            scene3d::PartRole3d::Barrel => bound.barrel = Some(bound_part("missing.vxl", None)),
        }
        assert!(error(&mut backend, &request).contains("missing.vxl"));
        let mut request = bound_request();
        let bound = request.bound_voxels.as_mut().unwrap();
        let part = bound_part("tank.vxl", Some("missing.hva"));
        match role {
            scene3d::PartRole3d::Body => bound.main = part,
            scene3d::PartRole3d::Turret => bound.auxiliary = Some(part),
            scene3d::PartRole3d::Barrel => bound.barrel = Some(part),
        }
        assert!(error(&mut backend, &request).contains("missing.hva"));
        fs::write(fixture.0.join("invalid.hva"), b"broken").unwrap();
        let bound = request.bound_voxels.as_mut().unwrap();
        let part = match role {
            scene3d::PartRole3d::Body => &mut bound.main,
            scene3d::PartRole3d::Turret => bound.auxiliary.as_mut().unwrap(),
            scene3d::PartRole3d::Barrel => bound.barrel.as_mut().unwrap(),
        };
        part.hva = Some("invalid.hva".into());
        assert!(error(&mut backend, &request).contains("invalid.hva"));
    }
}

#[test]
fn scene3d_rules_binding_validates_main_identity_and_file_kinds() {
    let fixture = fixture();
    let mut backend = backend(&fixture);
    let mut request = bound_request();
    request.bound_voxels.as_mut().unwrap().main.vxl = "another.vxl".into();
    assert!(error(&mut backend, &request).contains("does not match bound main VXL"));
    request = bound_request();
    for name in ["../escape.vxl", "wrong.glb", ""] {
        request.bound_voxels.as_mut().unwrap().auxiliary = Some(bound_part(name, None));
        assert!(!error(&mut backend, &request).is_empty());
    }
    request = bound_request();
    request.bound_voxels.as_mut().unwrap().main.hva = Some("wrong.vxl".into());
    assert!(error(&mut backend, &request).contains("bound HVA requires an HVA file"));
}
