//! Grid and occupied-voxel limits have different units. These synthetic files
//! reproduce zep's measured dimensions, not its copyrighted voxel contents.
use super::*;
use crate::test_support::Fixture;
use std::{cell::Cell, fs};
use vera20k_core::assets::vxl_file::minimal_test_vxl;

const ZEP_SIZE: [u8; 3] = [136, 60, 68];
const ZEP_GRID: usize = 554_880;
const BODY: usize = 32 + 770 + 28;

fn tail(bytes: &[u8]) -> usize {
    BODY + word(bytes, 28).unwrap()
}

/// All live columns share the same span. Empty columns have real offset-table
/// entries, so a large grid is valid input rather than mutated small tables.
fn model(size: [u8; 3], live_columns: usize, span: &[u8]) -> Vec<u8> {
    let original = minimal_test_vxl();
    let mut footer = original[tail(&original)..].to_vec();
    let columns = usize::from(size[0]) * usize::from(size[1]);
    assert!(live_columns <= columns);
    let mut bytes = original[..BODY].to_vec();
    for end_table in [false, true] {
        for col in 0..columns {
            let offset: i32 = if col >= live_columns {
                -1
            } else if end_table {
                span.len() as i32 - 1
            } else {
                0
            };
            bytes.extend(offset.to_le_bytes());
        }
    }
    bytes.extend_from_slice(span);
    let body_size = (bytes.len() - BODY) as u32;
    bytes[28..32].copy_from_slice(&body_size.to_le_bytes());
    footer[..4].copy_from_slice(&0u32.to_le_bytes());
    footer[4..8].copy_from_slice(&((columns * 4) as u32).to_le_bytes());
    footer[8..12].copy_from_slice(&((columns * 8) as u32).to_le_bytes());
    for (axis, &n) in size.iter().enumerate() {
        footer[64 + axis * 4..68 + axis * 4].copy_from_slice(&0f32.to_le_bytes());
        footer[76 + axis * 4..80 + axis * 4].copy_from_slice(&f32::from(n).to_le_bytes());
    }
    footer[88..91].copy_from_slice(&size);
    bytes.extend(footer);
    bytes
}

fn sparse() -> Vec<u8> {
    model(ZEP_SIZE, 1, &[67, 1, 10, 20, 1])
}

fn dense(size: [u8; 3]) -> Vec<u8> {
    let mut span = vec![0, size[2]];
    for _ in 0..size[2] {
        span.extend([10, 20]);
    }
    span.push(size[2]);
    model(size, usize::from(size[0]) * usize::from(size[1]), &span)
}

fn backend(fixture: &Fixture, limits: PreviewLimits) -> Backend {
    let source = PreviewSource {
        directory: fixture.0.clone(),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: String::new(),
    };
    Backend::open(&source, limits, &|| false).unwrap()
}

fn selected(companions: bool) -> scene3d::Selection3d {
    scene3d::Selection3d {
        bound_voxels: None,
        name: "tank.vxl".into(),
        palette: PaletteSelection::Unit,
        hva: None,
        vpl: None,
        attach_companions: companions,
    }
}

fn decode_error(fixture: &Fixture, limits: PreviewLimits, companions: bool) -> String {
    format!(
        "{:#}",
        backend(fixture, limits)
            .decode_scene3d(&selected(companions), &|| false)
            .unwrap_err()
    )
}

#[test]
fn sparse_zep_sized_grid_decodes_with_default_limits() {
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("tank.vxl"), sparse()).unwrap();
    let scene = backend(&fixture, PreviewLimits::default())
        .decode_scene3d(&selected(false), &|| false)
        .unwrap();
    assert!(ZEP_GRID > GeometryLimits::default().max_voxels);
    assert_eq!(scene.voxel_count, 1);
    assert_eq!(scene.parts.len(), 1);
    assert_eq!(scene.parts[0].vertices.len(), 24);
    assert_eq!(scene.parts[0].indices.len(), 36);
    assert!(scene.geometry_bytes < GeometryLimits::default().max_bytes);
    assert_eq!(GeometryLimits::default().max_bytes, 128 * 1024 * 1024);
}

#[test]
fn sparse_grid_keeps_exact_expanded_grid_boundary() {
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("tank.vxl"), sparse()).unwrap();
    let limits = PreviewLimits {
        max_pixels: ZEP_GRID - 1,
        ..Default::default()
    };
    assert!(decode_error(&fixture, limits, false).contains("grid expansion exceeds grid budget"));
    let limits = PreviewLimits {
        max_pixels: ZEP_GRID,
        ..limits
    };
    assert!(
        backend(&fixture, limits)
            .decode_scene3d(&selected(false), &|| false)
            .is_ok()
    );
}

#[test]
fn sparse_companion_grids_keep_one_cumulative_budget() {
    let fixture = Fixture::with_startup_archives();
    for name in ["tank.vxl", "tanktur.vxl"] {
        fs::write(fixture.0.join(name), sparse()).unwrap();
    }
    let limits = PreviewLimits {
        max_pixels: ZEP_GRID * 2 - 1,
        ..Default::default()
    };
    let error = decode_error(&fixture, limits, true);
    assert!(error.contains("tanktur.vxl"), "{error}");
    assert!(
        error.contains("grid expansion exceeds grid budget"),
        "{error}"
    );
    let limits = PreviewLimits {
        max_pixels: ZEP_GRID * 2,
        ..limits
    };
    let scene = backend(&fixture, limits)
        .decode_scene3d(&selected(true), &|| false)
        .unwrap();
    assert_eq!(scene.voxel_count, 2);
    assert_eq!(scene.parts.len(), 2);
}

#[test]
fn dense_grid_exceeds_occupied_budget_before_core_decode() {
    let bytes = dense(ZEP_SIZE);
    let error = preflight_vxl_budgeted(
        &bytes,
        PreviewLimits::default().max_pixels,
        GeometryLimits::default().max_voxels,
        &|| false,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("occupied voxel budget"), "{error}");
    assert_eq!(
        preflight_vxl_budgeted(&bytes, ZEP_GRID, ZEP_GRID, &|| false)
            .unwrap()
            .0,
        ZEP_GRID
    );
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    assert!(
        decode_error(&fixture, PreviewLimits::default(), false).contains("occupied voxel budget")
    );
}

#[test]
fn companions_share_occupied_budget_before_second_core_decode() {
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("tank.vxl"), sparse()).unwrap();
    // This companion alone exactly fits 500,000; the primary's one voxel must
    // reduce its allowance. The second mesh is never built in this regression.
    let companion = dense([100, 100, 50]);
    assert!(preflight_vxl_budgeted(&companion, 500_000, 500_000, &|| false).is_ok());
    fs::write(fixture.0.join("tanktur.vxl"), companion).unwrap();
    let error = decode_error(&fixture, PreviewLimits::default(), true);
    assert!(error.contains("tanktur.vxl"), "{error}");
    assert!(error.contains("occupied voxel budget"), "{error}");
}

#[test]
fn sparse_parser_peak_stays_grid_based_and_is_charged_before_decode() {
    let mut bytes = sparse();
    let (grid, allocation) = preflight_vxl_budgeted(&bytes, ZEP_GRID, 1, &|| false).unwrap();
    assert_eq!(grid, ZEP_GRID);
    assert!(allocation >= ZEP_GRID * 3 * size_of::<VxlVoxel>());
    // Deliberately invalid core table: if core were called before the charge,
    // its offset-table error would replace the required memory-budget error.
    let at = tail(&bytes);
    bytes[at + 4..at + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(VxlFile::from_bytes(&bytes).is_err());
    assert_eq!(
        preflight_vxl_budgeted(&bytes, ZEP_GRID, 1, &|| false)
            .unwrap()
            .1,
        allocation
    );
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("tank.vxl"), bytes).unwrap();
    let limits = PreviewLimits {
        max_cached_bytes: allocation - 1,
        ..Default::default()
    };
    for (language, expected) in [
        (
            ra2_map_i18n::Language::Chinese,
            "3D 预览超过累计内存预算（VXL 体素网格展开）",
        ),
        (
            ra2_map_i18n::Language::English,
            "3D VXL grid expansion exceeds the cumulative memory budget.",
        ),
    ] {
        let _language = ra2_map_i18n::enter(language);
        let error = decode_error(&fixture, limits, false);
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains("Column offset tables"), "{error}");
    }
}

#[test]
fn occupied_preflight_matches_locked_core_span_tolerances() {
    let cases: &[(&[u8], usize)] = &[
        (&[2, 4, 10, 20, 11, 21, 12, 22, 13, 23, 99], 2),
        (&[255, 2, 10, 20, 11, 21, 2], 0),
        (&[0, 0, 42, 1, 2, 10, 20, 11, 21, 123, 1, 0, 0], 2),
        (&[3, 1, 10, 20], 1), // genuinely missing dup_count at EOF
        (&[0, 0, 42], 0),     // legal partial empty column at EOF
    ];
    for &(span, expected) in cases {
        let mut bytes = model([1, 1, 4], 1, span);
        let at = tail(&bytes);
        // Put actual spans after the tailer, at EOF, so absent terminal bytes
        // cannot accidentally be supplied by the tailer's first bytes.
        let offset = (bytes.len() - BODY) as u32;
        bytes[at + 8..at + 12].copy_from_slice(&offset.to_le_bytes());
        bytes.extend_from_slice(span);
        let core = VxlFile::from_bytes(&bytes).unwrap();
        let actual: usize = core.limbs.iter().map(|limb| limb.voxels.len()).sum();
        assert_eq!(actual, expected, "{span:?}");
        assert!(
            preflight_vxl_budgeted(&bytes, 4, actual, &|| false).is_ok(),
            "{span:?}"
        );
        if actual > 0 {
            assert!(
                preflight_vxl_budgeted(&bytes, 4, actual - 1, &|| false)
                    .unwrap_err()
                    .to_string()
                    .contains("occupied voxel budget"),
                "{span:?}"
            );
        }
    }
}

#[test]
fn sparse_grid_preflight_remains_cancellable_during_column_walk() {
    let calls = Cell::new(0usize);
    let bytes = sparse();
    let error = preflight_vxl_budgeted(&bytes, ZEP_GRID, 1, &|| {
        calls.set(calls.get() + 1);
        calls.get() >= 5
    })
    .unwrap_err()
    .to_string();
    assert!(error.contains("已取消"), "{error}");
    assert_eq!(calls.get(), 5);
    assert!(preflight_vxl_budgeted(&bytes, ZEP_GRID, 1, &|| false).is_ok());
}
