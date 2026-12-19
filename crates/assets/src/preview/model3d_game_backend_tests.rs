use super::*;
use crate::{
    map_resources::{AresMode, MapResources},
    test_support::Fixture,
};
use serde_json::json;
use std::{cell::Cell, fs};
use vera20k_core::assets::model_file::test_glb::{GlbBuilder, box_model};
use vera20k_core::rules::ini_parser::directives::{DiagnosticKind, ExpandedIni};

fn test_budget() -> Budget {
    Budget {
        limit: 128 << 20,
        used: 0,
    }
}

fn backend(fixture: &Fixture, ares: AresMode, limits: PreviewLimits) -> Backend {
    Backend::open(
        &PreviewSource {
            directory: fixture.0.clone(),
            resources: Some(MapResources {
                ini: [("art".into(), "custom-art.ini".into())].into(),
                ares,
                ..MapResources::default()
            }),
            theater: "TEMPERATE".into(),
            revision: String::new(),
            bundled_ice: false,
        },
        limits,
        &|| false,
    )
    .unwrap()
}

fn write(fixture: &Fixture, name: &str, bytes: impl AsRef<[u8]>) {
    fs::write(fixture.0.join(name), bytes).unwrap();
}

fn fixture(art: &[u8]) -> Fixture {
    let fixture = Fixture::with_startup_archives();
    write(&fixture, "custom-art.ini", art);
    write(&fixture, "unit.glb", box_model(2., 1., 4., &[]));
    fixture
}

fn selection(expected: Option<&str>) -> GameModelSelection3d {
    GameModelSelection3d {
        art_section: "Tank".into(),
        expected_model: expected.map(str::to_owned),
        load_sidecars: true,
    }
}

#[test]
fn game_declaration_uses_production_vera_only_sections_and_modelvoxels() {
    let ini =
        IniFile::from_bytes(b"[Tank]\nModel=unit.glb\nModelSize=256\nModelVoxels=4,8\n").unwrap();
    let registry = ArtRegistry::from_ini(&ini);
    assert!(registry.get("Tank").is_none());
    let expected = registry.resolve_declared_model("tank", "tank").unwrap();
    let actual = extract_declaration(&ini, "tank", &mut test_budget(), &|| false).unwrap();
    assert_eq!(actual.0, expected.0);
    assert_eq!(&actual.1, expected.1);
    assert_eq!(actual.1.voxels, Some([4, 8]));
}

#[test]
fn game_declaration_invalid_or_missing_modelsize_never_falls_back() {
    for body in [
        "Model=x.glb\n",
        "Model=x.glb\nModelSize=0\n",
        "Model=x.glb\nModelSize=1537\n",
        "ModelSize=120\n",
    ] {
        let ini = IniFile::from_bytes(format!("[Tank]\n{body}").as_bytes()).unwrap();
        let error = extract_declaration(&ini, "Tank", &mut test_budget(), &|| false).unwrap_err();
        assert!(format!("{error:#}").contains("no raw/VXL fallback"));
    }
}

#[test]
fn model_ground_pose_keeps_native_mount_and_viewer_per_role() {
    use crate::preview::model3d::{ModelGroundPose3d, ModelPart};
    use glam::{Mat4, Vec3};
    use ra2_map_voxel::vxl_raster::{
        GroundPose, VxlRenderParams, body_draw_matrix, ground_unit_pose_matrices,
    };

    let pose = ModelGroundPose3d {
        body_facing: 40,
        turret_facing: 72,
        barrel_pitch: 3,
        three_axis_offset: true,
        ..Default::default()
    };
    let offset = [24, 8, 4];
    let tilt_half_sizes = [15.5, 20.5];
    let baseline = body_draw_matrix(&VxlRenderParams::default());
    let mounted = pose.matrices(offset, tilt_half_sizes).unwrap();
    let expected = ground_unit_pose_matrices(
        0,
        GroundPose {
            angles: [0.; 2],
            tunnel_tilt: None,
            body_facing: 40,
            slope_blend: None,
            turret_offset: offset,
        },
        [0.; 2],
        72,
        3,
    );
    let node = Mat4::from_scale_rotation_translation(
        Vec3::new(1., 2., 3.),
        glam::Quat::IDENTITY,
        Vec3::new(2., 3., 4.),
    );
    for (slot, part) in [ModelPart::Body, ModelPart::Turret(7), ModelPart::Barrel(7)]
        .into_iter()
        .enumerate()
    {
        let actual = baseline * Mat4::from_cols_array(&mounted.mount(part, node.to_cols_array()));
        assert!(actual.abs_diff_eq(expected[slot] * node, 1e-5));
        assert!(
            mounted.viewer_native[slot]
                .abs_diff_eq(expected[slot].transform_vector3(Vec3::Z).normalize(), 1e-6)
        );
    }
    let stock = ModelGroundPose3d {
        three_axis_offset: false,
        ..pose
    }
    .matrices(offset, tilt_half_sizes)
    .unwrap();
    assert_eq!(stock.viewport[0], mounted.viewport[0]);
    assert_ne!(stock.viewport[1].w_axis, mounted.viewport[1].w_axis);
    assert_eq!(stock.viewer_native, mounted.viewer_native);
}

#[test]
fn game_model_publishes_native_support_half_sizes() {
    for (voxels, expected) in [
        ("ModelVoxels=4,8\n", [4.5, 2.]),
        ("ModelVoxels=0,8\n", [11., 21.]),
        ("", [11., 21.]),
    ] {
        let art = format!("[Tank]\nModel=unit.glb\nModelSize=256\n{voxels}");
        let fixture = fixture(art.as_bytes());
        let scene = backend(&fixture, AresMode::Off, PreviewLimits::default())
            .decode_game_model_scene3d(&selection(Some("unit.glb")), &|| false)
            .unwrap();
        let game = scene.model.as_ref().unwrap().game.as_ref().unwrap();
        assert_eq!(game.tilt_half_sizes, expected, "ART {art:?}");
    }
}

#[test]
fn model_ground_slope_uses_native_settled_and_all_three_transition_samples() {
    use crate::preview::model3d::{ModelGroundPose3d, ModelGroundSlope3d as Slope};
    use glam::Vec3;
    use ra2_map_voxel::vxl_raster::{
        GroundPose, VxlRenderParams, body_draw_matrix, ground_unit_pose_matrices,
    };
    use vera20k_core::map::voxel_pose::VxlSlopeBlend;

    let pose = ModelGroundPose3d {
        body_facing: 40,
        turret_facing: 72,
        barrel_pitch: 3,
        three_axis_offset: true,
        ..Default::default()
    };
    let offset = [24, 8, 4];
    let tilt_half_sizes = [15.5, 20.5];
    let camera = body_draw_matrix(&VxlRenderParams::default());
    let sample = |slope| {
        ModelGroundPose3d { slope, ..pose }
            .matrices(offset, tilt_half_sizes)
            .unwrap()
    };
    let transition = |tick| Slope::Transition {
        from: 1,
        to: 2,
        tick,
    };
    for (slope, target, blend) in [
        (Slope::Stable(0), 0, None),
        (Slope::Stable(2), 2, None),
        (Slope::Stable(16), 16, None),
    ]
    .into_iter()
    .chain((0..3).map(|tick| {
        (
            transition(tick),
            2,
            Some(VxlSlopeBlend {
                from_slope: 1,
                to_slope: 2,
                phase_num: i32::from(tick),
                phase_den: 3,
            }),
        )
    })) {
        let actual = sample(slope);
        let expected = ground_unit_pose_matrices(
            target,
            GroundPose {
                angles: [0.; 2],
                tunnel_tilt: None,
                body_facing: pose.body_facing,
                slope_blend: blend,
                turret_offset: offset,
            },
            tilt_half_sizes,
            pose.turret_facing,
            pose.barrel_pitch,
        );
        for (slot, (viewport, native)) in actual.viewport.into_iter().zip(expected).enumerate() {
            assert!(
                (camera * viewport).abs_diff_eq(native, 1e-5),
                "{slope:?} slot {slot}"
            );
            assert!(
                actual.viewer_native[slot]
                    .abs_diff_eq(native.transform_vector3(Vec3::Z).normalize(), 1e-6),
                "{slope:?} slot {slot}"
            );
        }
    }
    for (a, b) in [
        (Slope::Stable(0), Slope::Stable(2)),
        (transition(0), transition(1)),
        (transition(1), transition(2)),
        (transition(2), Slope::Stable(2)),
    ] {
        assert!(!sample(a).viewport[0].abs_diff_eq(sample(b).viewport[0], 1e-5));
    }
    assert_eq!(
        sample(Slope::Transition {
            from: 2,
            to: 2,
            tick: 1
        })
        .viewport,
        sample(Slope::Stable(2)).viewport
    );
}

#[test]
fn model_ground_slope_rejects_invalid_id_tick_and_support_size() {
    use crate::preview::model3d::{ModelGroundPose3d, ModelGroundSlope3d as Slope};

    assert_eq!(ModelGroundPose3d::default().slope, Slope::Stable(0));
    for slope in [
        Slope::Stable(17),
        Slope::Transition {
            from: 17,
            to: 2,
            tick: 0,
        },
        Slope::Transition {
            from: 1,
            to: 17,
            tick: 0,
        },
        Slope::Transition {
            from: 2,
            to: 2,
            tick: 3,
        },
    ] {
        let pose = ModelGroundPose3d {
            slope,
            ..Default::default()
        };
        assert!(pose.matrices([0; 3], [15.5, 20.5]).is_err(), "{slope:?}");
    }
    for sizes in [[0., 20.5], [15.5, f32::NAN], [128., 128.]] {
        assert!(
            ModelGroundPose3d::default()
                .matrices([0; 3], sizes)
                .is_err()
        );
    }
}

#[test]
fn game_expected_model_compares_full_validated_virtual_names() {
    let declaration = GameDeclaration {
        turret_offset: [0; 3],
        art_root: "artmd.ini".into(),
        art_section: "Tank".into(),
        warnings: Vec::new(),
        declaration: ModelDecl {
            file: r"units\tank.glb".into(),
            size: 256,
            voxels: None,
        },
    };
    assert_eq!(
        checked_model_name(&declaration, Some("UNITS/TANK.GLB")).unwrap(),
        "units/tank.glb"
    );
    for wrong in [
        "tank.glb",
        "others/tank.glb",
        "units//tank.glb",
        "units/./tank.glb",
    ] {
        let error = checked_model_name(&declaration, Some(wrong)).unwrap_err();
        assert!(error.to_string().contains("does not match selected GLB"));
    }
    assert!(
        checked_model_name(&declaration, Some("units/../tank.glb"))
            .unwrap_err()
            .to_string()
            .contains("invalid expected Model")
    );
}

#[test]
fn game_expected_mismatch_does_not_read_declared_glb_and_retry_succeeds() {
    let fixture = fixture(b"[Tank]\nModel=unit.glb\nModelSize=256\n");
    let mut backend = backend(&fixture, AresMode::Off, PreviewLimits::default());
    let error = backend
        .decode_game_model_scene3d(&selection(Some("other.glb")), &|| false)
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Model=unit.glb does not match selected GLB other.glb")
    );
    assert!(!backend.retained.contains_key("unit.glb"));
    assert!(!backend.retained.contains_key("voxels.vpl"));
    let response = backend
        .decode_game_model_scene3d(&selection(Some("UNIT.GLB")), &|| false)
        .unwrap();
    assert!(response.model.as_ref().unwrap().game.is_some());
}

#[test]
fn game_ordinary_ares_art_comment_colons_fit_default_budget() {
    let fixture = fixture(b"; Example: [Child]:[Base] $Inherits=ignored\n[Tank] ; note: tanks\nModel=unit.glb ; see: reference\nModelSize=256\n");
    let scene = backend(&fixture, AresMode::On, PreviewLimits::default())
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    assert_eq!(
        scene
            .model
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .declaration
            .size,
        256
    );
}

#[test]
fn game_ares_include_and_lighting_share_mounted_provenance() {
    let fixture = fixture(b"[#include]\n0=extra.ini\n[Unrelated]\nVoxel=yes\n");
    // Include merge, unlike the fresh arm, accepts the unterminated final entry.
    write(
        &fixture,
        "extra.ini",
        b"[Tank]\nModel=unit.glb\nModelSize=321",
    );
    let mut identity = vec![0; 784];
    identity[8] = 1;
    identity.extend(0..=255u8);
    write(&fixture, "VOXELS.VPL", &identity);
    write(&fixture, "unittem.pal", [19; 768]);
    let scene = backend(&fixture, AresMode::On, PreviewLimits::default())
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    let model = scene.model.as_ref().unwrap();
    let game = model.game.as_ref().unwrap();
    assert_eq!(game.art_root, "custom-art.ini");
    assert_eq!(game.declaration.size, 321);
    assert_eq!(game.page_brightness, [1.; 32]);
    for (name, bytes) in [
        (
            "custom-art.ini",
            fs::metadata(fixture.0.join("custom-art.ini"))
                .unwrap()
                .len() as usize,
        ),
        ("extra.ini", b"[Tank]\nModel=unit.glb\nModelSize=321".len()),
        ("VOXELS.VPL", identity.len()),
        ("unittem.pal", 768),
        (
            "unit.glb",
            fs::metadata(fixture.0.join("unit.glb")).unwrap().len() as usize,
        ),
    ] {
        let matches = scene
            .dependencies
            .iter()
            .filter(|dependency| dependency.name == name)
            .collect::<Vec<_>>();
        assert_eq!(matches.len(), 1, "{name}");
        assert_eq!(matches[0].bytes, bytes, "{name}");
        assert!(!matches[0].source.is_empty(), "{name}");
    }
}

fn ares_core_declaration(root: &[u8], load: impl FnMut(&str) -> Option<Vec<u8>>) -> ModelDecl {
    let expanded = ares_core_expanded(root, load);
    ArtRegistry::from_ini(&expanded.ini)
        .resolve_declared_model("Tank", "Tank")
        .unwrap()
        .1
        .clone()
}

#[test]
fn game_ares_header_chain_matches_core_art_declaration() {
    // A prior duplicate key is overwritten by CRC. '+' creates a separate
    // iterator name. Both keys may be cloned by each inherited header.
    let root = b"[Base]\nModel=unit.glb\nModelSize=42\nModelSize=296\n+=item\n[Middle]:[Base]\n[Tank]:[Middle]\n";
    let expected = ares_core_declaration(root, |_| None);
    assert_eq!(expected.size, 296);
    let fixture = fixture(root);
    let scene = backend(&fixture, AresMode::On, PreviewLimits::default())
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    assert_eq!(
        scene
            .model
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .declaration,
        expected
    );
}

#[test]
fn game_ares_header_chain_crosses_includes_and_can_extend_the_include_list() {
    let root = b"[#include]\n0=first.ini\n[Base]\nModel=unit.glb\nModelSize=256\n[MoreIncludes]\n1=second.ini\n";
    let first = b"[First]\nPresent=yes\n[Middle]:[Base]\n[#include]:[MoreIncludes]\n";
    let second = b"[Second]\nPresent=yes\n[Tank]:[Middle]\nModelSize=317";
    let expected = ares_core_declaration(root, |name| match name {
        "first.ini" => Some(first.to_vec()),
        "second.ini" => Some(second.to_vec()),
        _ => None,
    });
    assert_eq!(expected.size, 317);
    let fixture = fixture(root);
    write(&fixture, "first.ini", first);
    write(&fixture, "second.ini", second);
    let scene = backend(&fixture, AresMode::On, PreviewLimits::default())
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    assert_eq!(
        scene
            .model
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .declaration,
        expected
    );
    for name in ["custom-art.ini", "first.ini", "second.ini", "unit.glb"] {
        assert!(
            scene.dependencies.iter().any(|dep| dep.name == name),
            "{name}"
        );
    }
}

fn ares_core_expanded(root: &[u8], load: impl FnMut(&str) -> Option<Vec<u8>>) -> ExpandedIni {
    let _ares = vera20k_core::rules::ares_switch::read_ares_way(true);
    let mut load = load;
    process_directives(
        IniFile::from_bytes(root).unwrap(),
        "custom-art.ini",
        |name| Ok(load(name)),
        DirectiveOptions::production(),
    )
    .unwrap()
}

fn expected_art_warnings(expanded: &ExpandedIni, required: &[DiagnosticKind]) -> Vec<String> {
    // Display intentionally omits the internal variant. Check its identity
    // independently of the complete user-facing text and diagnostic ordering.
    for kind in required {
        assert!(
            expanded.diagnostics.iter().any(|d| d.kind == *kind),
            "missing {kind:?} diagnostic"
        );
    }
    expanded
        .diagnostics
        .iter()
        .map(|d| format!("GameModel ART {d}"))
        .collect()
}

#[test]
fn game_dollar_chain_multiple_parents_matches_core_and_preserves_child_values() {
    for child_size in ["", "ModelSize=319\n"] {
        let root = format!(
            "[Base]\nModel=unit.glb\nModelSize=256\n[Middle]\n$Inherits=Base\n[Other]\nModel=other.glb\nModelSize=123\n[Tank]\n$Inherits= Middle, Other\n{child_size}"
        );
        let expected = ares_core_declaration(root.as_bytes(), |_| None);
        assert_eq!(expected.file, "unit.glb");
        assert_eq!(expected.size, if child_size.is_empty() { 256 } else { 319 });
        let fixture = fixture(root.as_bytes());
        let actual = backend(&fixture, AresMode::On, PreviewLimits::default())
            .read_game_model_declaration("Tank", &mut test_budget(), &mut Vec::new(), &|| false)
            .unwrap();
        assert_eq!(actual.declaration, expected);
        assert!(actual.warnings.is_empty());
    }
}

#[test]
fn game_dollar_cross_include_header_copied_directive_matches_core() {
    let root = b"[#include]\n0=child.ini\n[Base]\nModel=unit.glb\nModelSize=283\n[Template]\n$Inherits=Base\n";
    // Production's first included header has no header-copy hook.
    let child = b"[First]\nPresent=yes\n[Middle]:[Template]\n[Tank]\n$Inherits=Middle";
    let expected =
        ares_core_declaration(root, |name| (name == "child.ini").then(|| child.to_vec()));
    assert_eq!(expected.size, 283);
    let fixture = fixture(root);
    write(&fixture, "child.ini", child);
    let scene = backend(&fixture, AresMode::On, PreviewLimits::default())
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    assert_eq!(
        scene
            .model
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .declaration,
        expected
    );
    assert!(scene.dependencies.iter().any(|dep| dep.name == "child.ini"));
}

#[test]
fn game_dollar_crc_alias_matches_core_and_set_switches_to_exact_key_lookup() {
    // Raw CRCEngine bytes, including the target's Westwood padding. The
    // eight-byte alias is aligned and receives no padding or case folding.
    let alias = "K015_(L@";
    assert_eq!(crc_engine(b"$Inherits"), 0x9071_0e4b);
    assert_eq!(crc_engine(alias.as_bytes()), crc_engine(b"$Inherits"));
    let root = format!("[Base]\nModel=unit.glb\nModelSize=271\n[Tank]\n{alias}=Base\n");
    let mut reserves = ArtReservations::default();
    reserves
        .source(
            "custom-art.ini",
            root.as_bytes(),
            true,
            &mut test_budget(),
            &|| false,
        )
        .unwrap();
    assert!(reserves.directive_bytes > 0);
    let _ares = vera20k_core::rules::ares_switch::read_ares_way(true);
    let ini = IniFile::from_bytes(root.as_bytes()).unwrap();
    let mut section = ini.section("Tank").unwrap().clone();
    assert!(section.is_present("$Inherits"));
    section.set("Copied", "yes");
    assert!(!section.is_present("$Inherits"));
    assert!(section.is_present(alias));
    let expected = ares_core_declaration(root.as_bytes(), |_| None);
    let fixture = fixture(root.as_bytes());
    let actual = backend(&fixture, AresMode::On, PreviewLimits::default())
        .read_game_model_declaration("Tank", &mut test_budget(), &mut Vec::new(), &|| false)
        .unwrap();
    assert_eq!(actual.declaration, expected);
    assert_eq!(actual.declaration.size, 271);
}

#[test]
fn game_dollar_crc_colliding_exact_spellings_can_coexist_after_core_set() {
    let alias = "K106><wN";
    assert_eq!(crc_engine(b"ModelSize"), 0xf945_f57f);
    assert_eq!(crc_engine(alias.as_bytes()), crc_engine(b"ModelSize"));
    let _ares = vera20k_core::rules::ares_switch::read_ares_way(true);
    let ini = IniFile::from_bytes(format!("[Base]\n{alias}=91\n").as_bytes()).unwrap();
    let mut section = ini.section("Base").unwrap().clone();
    assert!(section.is_present("ModelSize"));
    section.set("ModelSize", "312");
    assert_eq!(section.raw_value(alias), Some("91"));
    assert_eq!(section.raw_value("ModelSize"), Some("312"));
    let root = format!(
        "[First]\n{alias}=91\n[Second]\nModel=unit.glb\nModelSize=312\n[Tank]\n$Inherits=First,Second\n"
    );
    let expected = ares_core_declaration(root.as_bytes(), |_| None);
    assert_eq!(expected.size, 312);
    let fixture = fixture(root.as_bytes());
    let actual = backend(&fixture, AresMode::On, PreviewLimits::default())
        .read_game_model_declaration("Tank", &mut test_budget(), &mut Vec::new(), &|| false)
        .unwrap();
    assert_eq!(actual.declaration, expected);
}

#[test]
fn game_dollar_missing_parent_cycle_and_duplicate_header_diagnostics_match_core() {
    let root = b"[Tank]\nModel=unit.glb\nModelSize=256\n$Inherits=Missing,A\n[A]\n$Inherits=B\n[B]\n$Inherits=A\n[A]\n$Inherits=B\n";
    let expected = ares_core_expanded(root, |_| None);
    let diagnostics = expected_art_warnings(
        &expected,
        &[
            DiagnosticKind::InheritanceCycle,
            DiagnosticKind::InheritanceParentMissing,
        ],
    );
    let fixture = fixture(root);
    let actual = backend(&fixture, AresMode::On, PreviewLimits::default())
        .read_game_model_declaration("Tank", &mut test_budget(), &mut Vec::new(), &|| false)
        .unwrap();
    assert_eq!(actual.declaration.size, 256);
    assert_eq!(actual.warnings, diagnostics);
}

#[test]
fn game_dollar_depth_diagnostics_match_core_without_partial_parent_copy() {
    use std::fmt::Write as _;
    let mut root = String::from("[Tank]\nModel=unit.glb\nModelSize=291\n$Inherits=N0\n");
    for index in 0..65 {
        writeln!(root, "[N{index}]\n$Inherits=N{}", index + 1).unwrap();
    }
    root.push_str("[N65]\nModelSize=1\n");
    let expected = ares_core_expanded(root.as_bytes(), |_| None);
    let diagnostics = expected_art_warnings(&expected, &[DiagnosticKind::InheritanceDepthLimit]);
    let fixture = fixture(root.as_bytes());
    let actual = backend(&fixture, AresMode::On, PreviewLimits::default())
        .read_game_model_declaration("Tank", &mut test_budget(), &mut Vec::new(), &|| false)
        .unwrap();
    assert_eq!(actual.declaration.size, 291);
    assert_eq!(actual.warnings, diagnostics);
}

#[test]
fn game_dollar_cyclic_fanout_rejects_root_and_include_before_glb_read() {
    use std::fmt::Write as _;
    // A shared unfinished child never enters core's completed set. Repeating
    // it at every level multiplies real work before the leaf cycle is reached.
    let mut bomb = String::new();
    for index in 0..24 {
        writeln!(
            bomb,
            "[N{index}]\n$Inherits=N{next},N{next}",
            next = index + 1
        )
        .unwrap();
    }
    bomb.push_str("[N24]\n$Inherits=N24\n[Tank]\nModel=unit.glb\nModelSize=256\n");
    for included in [false, true] {
        let root = if included {
            b"[#include]\n0=child.ini\n".as_slice()
        } else {
            bomb.as_bytes()
        };
        let fixture = fixture(root);
        write(&fixture, "child.ini", &bomb);
        let mut backend = backend(&fixture, AresMode::On, PreviewLimits::default());
        let error = backend
            .decode_game_model_scene3d(&selection(None), &|| false)
            .unwrap_err();
        let diagnostic = format!("{error:#}");
        assert!(
            diagnostic.contains("$Inherits traversal work limit"),
            "{diagnostic}"
        );
        if included {
            assert!(
                diagnostic.contains("GameModel ART include child.ini"),
                "{diagnostic}"
            );
        }
        assert!(!backend.retained.contains_key("unit.glb"));
    }
}

#[test]
fn game_dollar_include_prefix_reserves_copy_growth_before_core_load() {
    let root = b"[Base]\nModel=unit.glb\nModelSize=256\n[Tank]\n$Inherits=Base\n";
    let child =
        b"[First]\nPresent=yes\n[Extra]\nNewLongKey=longer-value\n[Other]\n$Inherits=Tank\n";
    let mut reserves = ArtReservations::default();
    let mut budget = test_budget();
    reserves
        .source("custom-art.ini", root, true, &mut budget, &|| false)
        .unwrap();
    let first = reserves.directive_bytes;
    assert!(first > 0);
    // Leave the next parser and graph room but no room for the larger copy peak.
    budget.limit = budget.used + child.len() * 128 + 8192 + 4096;
    let error = reserves
        .source("child.ini", child, true, &mut budget, &|| false)
        .unwrap_err();
    assert!(format!("{error:#}").contains(tr!(model.budget_game_inherits_memory)));
    assert_eq!(reserves.directive_bytes, first);
    let mut fresh = ArtReservations::default();
    let mut fresh_budget = test_budget();
    fresh
        .source("custom-art.ini", root, true, &mut fresh_budget, &|| false)
        .unwrap();
    fresh
        .source("child.ini", child, true, &mut fresh_budget, &|| false)
        .unwrap();
    assert!(fresh.directive_bytes > first);
}

#[test]
fn game_dollar_preflight_cancel_is_fatal_and_next_request_recovers() {
    let root = b"[Tank]\nModel=unit.glb\nModelSize=256\n$Inherits=Base\n[Base]\nPresent=yes\n";
    let mut reserves = ArtReservations::default();
    let mut budget = test_budget();
    reserves
        .source("custom-art.ini", root, true, &mut budget, &|| false)
        .unwrap();
    let calls = Cell::new(0usize);
    let error = reserves
        .directives
        .prefix_reserve(
            &reserves.inheritance,
            (reserves.sections, reserves.entries),
            DirectiveOptions::production().max_depth,
            &mut budget,
            &|| {
                calls.set(calls.get() + 1);
                calls.get() >= 2
            },
        )
        .unwrap_err();
    assert!(format!("{error:#}").contains("已取消"));
    let fixture = fixture(root);
    let mut backend = backend(&fixture, AresMode::On, PreviewLimits::default());
    assert!(
        backend
            .decode_game_model_scene3d(&selection(None), &|| true)
            .is_err()
    );
    assert!(
        backend
            .decode_game_model_scene3d(&selection(None), &|| false)
            .is_ok()
    );
}

#[test]
fn game_dollar_parser_and_graph_peak_are_released_after_declaration() {
    let root = b"[Base]\nModel=unit.glb\nModelSize=256\n[Tank]\n$Inherits=Base\n";
    let fixture = fixture(root);
    let mut backend = backend(&fixture, AresMode::On, PreviewLimits::default());
    let mut budget = test_budget();
    let actual = backend
        .read_game_model_declaration("Tank", &mut budget, &mut Vec::new(), &|| false)
        .unwrap();
    assert_eq!(actual.declaration.size, 256);
    assert!(budget.used >= root.len());
    assert!(
        budget.used < root.len() + 4096,
        "unexpected ART retained cost: {}",
        budget.used
    );
}

#[test]
fn game_dollar_small_repeated_parent_cycle_keeps_core_diagnostics() {
    let root = b"[Tank]\nModel=unit.glb\nModelSize=256\n$Inherits=A,B\n[A]\n$Inherits=B,B\n[B]\n$Inherits=A,A\n";
    let expected = ares_core_expanded(root, |_| None);
    let diagnostics = expected_art_warnings(&expected, &[DiagnosticKind::InheritanceCycle]);
    let fixture = fixture(root);
    let actual = backend(&fixture, AresMode::On, PreviewLimits::default())
        .read_game_model_declaration("Tank", &mut test_budget(), &mut Vec::new(), &|| false)
        .unwrap();
    assert_eq!(actual.warnings, diagnostics);
}

#[test]
fn game_dollar_duplicate_unfinished_headers_increase_traversal_reserve() {
    let root = "[Tank]\nModel=unit.glb\nModelSize=256\n[Loop]\n$Inherits=Loop\n";
    let mut small = ArtReservations::default();
    small
        .source(
            "custom-art.ini",
            root.as_bytes(),
            true,
            &mut test_budget(),
            &|| false,
        )
        .unwrap();
    let repeated = root.to_owned() + &"[Loop]\n$Inherits=Loop\n".repeat(8);
    let mut larger = ArtReservations::default();
    larger
        .source(
            "custom-art.ini",
            repeated.as_bytes(),
            true,
            &mut test_budget(),
            &|| false,
        )
        .unwrap();
    assert!(larger.directive_bytes > small.directive_bytes);
    assert_eq!(
        ares_core_expanded(root.as_bytes(), |_| None)
            .diagnostics
            .len(),
        1
    );
    assert_eq!(
        ares_core_expanded(repeated.as_bytes(), |_| None)
            .diagnostics
            .len(),
        9
    );
}

#[test]
fn game_dollar_single_chain_in_flat_two_thousand_sections_fits_default_budget() {
    use std::fmt::Write as _;
    let mut root = String::from("[Base]\nModel=unit.glb\nModelSize=256\n");
    for index in 0..1998 {
        writeln!(root, "[Art{index}]\nVoxel=yes").unwrap();
    }
    root.push_str("[Tank]\n$Inherits=Base\n");
    let fixture = fixture(root.as_bytes());
    let scene = backend(&fixture, AresMode::On, PreviewLimits::default())
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    assert_eq!(
        scene
            .model
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .declaration
            .size,
        256
    );
}

#[test]
fn game_ares_header_work_limit_rejects_include_prefix_before_model_read() {
    use std::fmt::Write as _;
    let root = b"[#include]\n0=child.ini\n[Base]\nModel=unit.glb\nModelSize=256\n[Tank]:[Base]\n";
    let fixture = fixture(root);
    let mut include = String::from("[Data]\n");
    for index in 0..1000 {
        writeln!(include, "Key{index:04}=x").unwrap();
    }
    for index in 0..20 {
        writeln!(include, "[Child{index}]:[Data]").unwrap();
    }
    write(&fixture, "child.ini", include);
    let mut backend = backend(&fixture, AresMode::On, PreviewLimits::default());
    let error = backend
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap_err();
    let diagnostic = format!("{error:#}");
    assert!(
        diagnostic.contains("GameModel ART include child.ini"),
        "{diagnostic}"
    );
    assert!(diagnostic.contains("copy work limit"), "{diagnostic}");
    assert!(!backend.retained.contains_key("unit.glb"));
}

#[test]
fn game_ares_header_text_bound_rejects_before_core_can_skip_copies() {
    use std::fmt::Write as _;
    let mut root = String::from("[Data]\n");
    let value = "v".repeat(450);
    for index in 0..100 {
        writeln!(root, "Key{index:03}={value}").unwrap();
    }
    for index in 0..100 {
        writeln!(root, "[Child{index}]:[Data]").unwrap();
    }
    let error = ArtReservations::default()
        .source(
            "custom-art.ini",
            root.as_bytes(),
            true,
            &mut test_budget(),
            &|| false,
        )
        .unwrap_err();
    let diagnostic = format!("{error:#}");
    assert!(
        diagnostic.contains("copy text bound") && diagnostic.contains("locked core limit"),
        "{diagnostic}"
    );
}

#[test]
fn game_ares_header_memory_reserve_grows_at_each_prefix() {
    let root = b"[Base]\nModel=unit.glb\nModelSize=256\n[Tank]:[Base]\n";
    let child = b"[Data]\nOne=123456789\nTwo=longer\n[Child]:[Tank]\n";
    let mut budget = test_budget();
    let mut reserves = ArtReservations::default();
    reserves
        .source("custom-art.ini", root, true, &mut budget, &|| false)
        .unwrap();
    let first = reserves.inheritance_bytes;
    assert!(first > 0);
    // Measure the graph growth under the normal budget first. Header-only
    // sources still retain section names for later $Inherits traversal.
    let mut probe = ArtReservations::default();
    let mut probe_budget = test_budget();
    probe
        .source("custom-art.ini", root, true, &mut probe_budget, &|| false)
        .unwrap();
    probe
        .source("child.ini", child, true, &mut probe_budget, &|| false)
        .unwrap();
    assert!(probe.inheritance_bytes > first);
    let graph_growth = probe.directives.graph_bytes() - reserves.directives.graph_bytes();
    assert!(graph_growth > 0);
    // Allow the parser and the new graph records, leaving no capacity for
    // the growing header-copy reserve. Its failed charge must keep the
    // previously committed inheritance reservation intact.
    budget.limit = budget.used + child.len() * 128 + 8192 + graph_growth;
    let error = reserves
        .source("child.ini", child, true, &mut budget, &|| false)
        .unwrap_err();
    let diagnostic = format!("{error:#}");
    assert!(
        diagnostic.contains(tr!(model.budget_game_ares_inheritance)),
        "{diagnostic}"
    );
    assert_eq!(
        reserves.directives.graph_bytes(),
        probe.directives.graph_bytes()
    );
    assert_eq!(reserves.inheritance_bytes, first);
}

#[test]
fn game_parts_outside_default_scene_keep_distinct_indices_and_real_key_pose() {
    let fixture = fixture(b"[Tank]\nModel=unit.glb\nModelSize=256\n");
    let mut builder = GlbBuilder::default();
    let pos = builder.floats(&[-1., 0., -2., 1., 0., 2., 0., 1., 0.], "VEC3", 3);
    let times = builder.floats(&[0., 0.2, 0.2, 1.75], "SCALAR", 1);
    let translations = builder.floats(
        &[4., 0., 0., 8., 0., 0., 12., 0., 0., 16., 0., 0.],
        "VEC3",
        3,
    );
    let glb = builder.build(json!({
        "scene": 0, "scenes": [{"nodes":[0]}],
        "nodes": [
            {"name":"Raw", "mesh":0},
            {"name":"HiddenParent", "translation":[1,2,3], "children":[2]},
            {"name":"body", "mesh":0, "translation":[2,0,0], "children":[3]},
            {"name":"turret", "mesh":0}
        ],
        "meshes":[{"primitives":[{"attributes":{"POSITION":pos}}]}],
        "animations":[{"name":"body", "samplers":[{"input":times,"output":translations,"interpolation":"STEP"}],
            "channels":[{"sampler":0,"target":{"node":2,"path":"translation"}}]}]
    }));
    write(&fixture, "unit.glb", glb);
    let mut backend = backend(&fixture, AresMode::Off, PreviewLimits::default());
    let raw = backend
        .decode_model_scene3d(
            &model3d::ModelSelection3d {
                name: "unit.glb".into(),
                load_sidecars: true,
            },
            &|| false,
        )
        .unwrap();
    let game = backend
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    let plain = raw.model.as_ref().unwrap();
    let enriched = game.model.as_ref().unwrap();
    assert!(plain.game.is_none());
    assert_eq!(enriched.instances.len(), 1);
    assert_eq!(enriched.instances[0].node, plain.instances[0].node);
    assert_eq!(game.parts[0].bounds, raw.parts[0].bounds);
    assert_eq!(
        enriched.instance_world_matrix(0, None, 0.).unwrap(),
        plain.instance_world_matrix(0, None, 0.).unwrap()
    );
    let game = enriched.game.as_ref().unwrap();
    assert_game_animation_envelopes(enriched);
    assert!(game.animation_bounds.is_some());
    assert!(
        game.instances
            .iter()
            .all(|instance| instance.animation_bounds.is_some())
    );
    let body = game
        .parts
        .iter()
        .find(|part| part.part == model3d::ModelPart::Body)
        .unwrap();
    assert_eq!(body.root_node, 2);
    assert_eq!(body.instances.len(), 1);
    assert_eq!(game.instances[body.instances.start].node, 2);
    let instance = body.instances.start;
    assert_eq!(
        enriched.game_part_frame_count(model3d::ModelPart::Body),
        Some(4)
    );
    let rest = enriched.game_instance_pose(instance, None).unwrap();
    assert_eq!(rest.raw_world[12..15], [3., 2., 3.]);
    assert_eq!(rest.raw_world, game.instances[instance].rest_world);
    assert_ne!(
        rest.raw_world,
        enriched
            .game_instance_pose(instance, Some(0))
            .unwrap()
            .raw_world
    );
    for frame in [0, 1, 2, 3, 99] {
        let clip = body.clip.unwrap();
        let seconds = enriched.model.animations[clip].frame_time(frame);
        let sampled = enriched.game_instance_pose(instance, Some(frame)).unwrap();
        assert_eq!(sampled.pose.unwrap().seconds, seconds);
        assert_eq!(
            sampled.raw_world,
            enriched.model.world_matrix_at(2, Some((clip, seconds)))
        );
        assert_eq!(
            sampled.local_to_voxel,
            model_file::mul_matrix(&game.gltf_to_voxels, &sampled.raw_world)
        );
    }
}

// All named GAME parts are outside scene 0. Body has two primitives and an
// unnamed mesh child; turret shares that mesh under a separate animated pivot.
// Shadow is a recognised part-clip name with no corresponding node, so its huge
// raw-only animation cannot become the unnamed fallback clip for static barrel.
fn game_envelope_glb(
    raw_origin: f32,
    raw_travel: f32,
    body_travel: f32,
    turret_travel: f32,
) -> Vec<u8> {
    let mut builder = GlbBuilder::default();
    let first = builder.floats(&[8., -1., -2., 12., 1., 2., 10., 0., 0.], "VEC3", 3);
    let second = builder.floats(&[-12., -2., -1., -8., 2., 3., -10., 0., 0.], "VEC3", 3);
    let small = builder.floats(&[1., -2., -1., 2., 1., 3., -1., 0., 1.], "VEC3", 3);
    let times = builder.floats(&[0., 2.], "SCALAR", 1);
    let raw_translation = builder.floats(
        &[raw_origin, 0., 0., raw_origin + raw_travel, 0., 0.],
        "VEC3",
        3,
    );
    let body_translation = builder.floats(&[7., 11., 13., 7. + body_travel, -5., 23.], "VEC3", 3);
    let body_scale = builder.floats(&[2., 3., 4., 3., 2., 5.], "VEC3", 3);
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let body_rotation = builder.floats(&[0., 0., -half, half, 0., 0., half, half], "VEC4", 4);
    let turret_translation = builder.floats(&[0., 5., 1., turret_travel, -3., 2.], "VEC3", 3);
    let turret_scale = builder.floats(&[1., 1., 1., -2., 3., 0.5], "VEC3", 3);
    let turret_rotation = builder.floats(&[0., -half, 0., half, 0., half, 0., half], "VEC4", 4);
    builder.build(json!({
        "scene": 0, "scenes": [{"nodes":[0]}],
        "nodes": [
            {"name":"RawDefault", "mesh":0, "translation":[raw_origin,0,0]},
            {"name":"OutsideAncestor", "translation":[7,11,13], "scale":[2,3,4], "children":[2]},
            {"name":"BodyPivot", "translation":[1,-2,3], "children":[3]},
            {"name":"body", "mesh":0, "translation":[4,0,2], "children":[4,6]},
            {"name":"TurretPivot", "translation":[0,5,1], "children":[5]},
            {"name":"turret", "mesh":0, "translation":[-3,1,0]},
            {"name":"UnnamedBodyMesh", "mesh":1, "translation":[19,-4,2]},
            {"name":"barrel", "mesh":1, "translation":[-21,17,9], "scale":[2,1,3]}
        ],
        "meshes":[
            {"primitives":[{"attributes":{"POSITION":first}}, {"attributes":{"POSITION":second}}]},
            {"primitives":[{"attributes":{"POSITION":small}}]}
        ],
        "animations":[
            {"name":"shadow", "samplers":[{"input":times,"output":raw_translation}],
             "channels":[{"sampler":0,"target":{"node":0,"path":"translation"}}]},
            {"name":"body", "samplers":[
                {"input":times,"output":body_translation},
                {"input":times,"output":body_scale},
                {"input":times,"output":body_rotation}],
             "channels":[
                {"sampler":0,"target":{"node":1,"path":"translation"}},
                {"sampler":1,"target":{"node":1,"path":"scale"}},
                {"sampler":2,"target":{"node":2,"path":"rotation"}}]},
            {"name":"turret", "samplers":[
                {"input":times,"output":turret_translation},
                {"input":times,"output":turret_scale},
                {"input":times,"output":turret_rotation}],
             "channels":[
                {"sampler":0,"target":{"node":4,"path":"translation"}},
                {"sampler":1,"target":{"node":4,"path":"scale"}},
                {"sampler":2,"target":{"node":4,"path":"rotation"}}]}
        ]
    }))
}

fn game_envelope_corners(bounds: model3d::ModelBounds) -> [[f32; 3]; 8] {
    std::array::from_fn(|corner| {
        std::array::from_fn(|axis| {
            if corner & (1 << axis) == 0 {
                bounds.min[axis]
            } else {
                bounds.max[axis]
            }
        })
    })
}

fn game_envelope_include(bounds: &mut Option<model3d::ModelBounds>, point: [f32; 3]) {
    let bounds = bounds.get_or_insert(model3d::ModelBounds {
        min: point,
        max: point,
    });
    for axis in 0..3 {
        bounds.min[axis] = bounds.min[axis].min(point[axis]);
        bounds.max[axis] = bounds.max[axis].max(point[axis]);
    }
}

fn assert_game_animation_envelopes(payload: &model3d::ModelScene3d) {
    let game = payload.game.as_ref().unwrap();
    let mut combined = None;
    for (index, instance) in game.instances.iter().enumerate() {
        let part = game
            .parts
            .iter()
            .find(|part| part.instances.contains(&index))
            .unwrap();
        assert_eq!(instance.part, part.part);
        let primitive = &payload.model.meshes[instance.mesh].primitives[instance.primitive];
        let mut local = None;
        for &position in &primitive.positions {
            game_envelope_include(&mut local, position);
        }
        let local = local.unwrap();
        let envelope = instance
            .animation_bounds
            .expect("nonempty GAME primitive envelope");
        assert!((0..3).all(|axis| envelope.min[axis].is_finite()
            && envelope.max[axis].is_finite()
            && envelope.min[axis] <= envelope.max[axis]));
        game_envelope_include(&mut combined, envelope.min);
        game_envelope_include(&mut combined, envelope.max);
        let mut rest_bounds = None;
        for corner in game_envelope_corners(local) {
            game_envelope_include(
                &mut rest_bounds,
                model_file::transform_point(&instance.rest_world, corner),
            );
        }
        // An unselected/no-clip part must keep its exact rest envelope, not an
        // origin-centred sphere or the envelope of another part's animation.
        if part.clip.is_none() {
            assert_eq!(Some(envelope), rest_bounds, "static GAME instance {index}");
        }
        let mut poses = vec![(None, instance.rest_world)];
        for frame in [None, Some(0), Some(1), Some(99)] {
            let sampled = payload.game_instance_pose(index, frame).unwrap();
            let pose = sampled.pose.map(|pose| (pose.animation, pose.seconds));
            assert_eq!(
                sampled.raw_world,
                payload.model.world_matrix_at(instance.node, pose)
            );
            assert_eq!(
                sampled.local_to_voxel,
                model_file::mul_matrix(&game.gltf_to_voxels, &sampled.raw_world)
            );
            poses.push((pose, sampled.raw_world));
        }
        if let Some(clip) = part.clip {
            // The public frame API samples real keys. The core sampler also
            // admits these between-key times, including the rotation midpoint,
            // negative scale interpolation and endpoint clamping. Sample only
            // THIS part's selected clip; other part clips are independent.
            for seconds in [
                -1., 0., 0.125, 0.25, 0.5, 0.75, 1., 1.25, 1.5, 1.75, 1.875, 2., 3.,
            ] {
                let pose = Some((clip, seconds));
                poses.push((pose, payload.model.world_matrix_at(instance.node, pose)));
            }
        }
        for (pose, world) in poses {
            for corner in game_envelope_corners(local) {
                let point = model_file::transform_point(&world, corner);
                for axis in 0..3 {
                    assert!(
                        point[axis].is_finite()
                            && point[axis] >= envelope.min[axis]
                            && point[axis] <= envelope.max[axis],
                        "GAME instance {index} node {} primitive {} {:?}, pose {pose:?}, corner {corner:?}, point {point:?}, envelope {envelope:?}",
                        instance.node,
                        instance.primitive,
                        instance.part
                    );
                }
            }
        }
    }
    // Metadata is exactly the union of GAME instance envelopes, never the
    // unrelated raw default-scene envelope. No tightness is assumed for clips.
    assert_eq!(game.animation_bounds, combined);
}

#[test]
fn game_animation_envelopes_cover_named_hierarchy_rest_and_interpolated_corners() {
    let fixture = fixture(b"[Tank]\nModel=unit.glb\nModelSize=256\n");
    write(
        &fixture,
        "unit.glb",
        game_envelope_glb(50_000., 70_000., 8., 16.),
    );
    let scene = backend(&fixture, AresMode::Off, PreviewLimits::default())
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    let payload = scene.model.as_ref().unwrap();
    let game = payload.game.as_ref().unwrap();
    assert_eq!(payload.instances.len(), 2);
    assert!(payload.instances.iter().all(|instance| instance.node == 0));
    assert_eq!(game.instances.len(), 6);
    assert!(game.instances.iter().all(|instance| instance.node != 0));
    let body = game
        .parts
        .iter()
        .find(|part| part.part == model3d::ModelPart::Body)
        .unwrap();
    let turret = game
        .parts
        .iter()
        .find(|part| part.part == model3d::ModelPart::Turret(0))
        .unwrap();
    let barrel = game
        .parts
        .iter()
        .find(|part| part.part == model3d::ModelPart::Barrel(0))
        .unwrap();
    assert_eq!(
        (body.clip, turret.clip, barrel.clip),
        (Some(1), Some(2), None)
    );
    assert_eq!(
        (
            body.instances.len(),
            turret.instances.len(),
            barrel.instances.len()
        ),
        (3, 2, 1)
    );
    assert_game_animation_envelopes(payload);
    assert_ne!(
        payload
            .game_instance_pose(body.instances.start, None)
            .unwrap()
            .raw_world,
        payload
            .game_instance_pose(body.instances.start, Some(0))
            .unwrap()
            .raw_world,
        "literal rest must not be silently substituted by clip frame zero"
    );

    // A concrete midpoint witness: the body ancestor rotates -90 -> +90 deg.
    // Unioning just the endpoint AABBs misses this corner's positive-X sweep.
    let point = [12., 1., 2.];
    let sample = |seconds| {
        model_file::transform_point(
            &payload
                .model
                .world_matrix_at(3, Some((body.clip.unwrap(), seconds))),
            point,
        )
    };
    let middle = sample(1.);
    assert!(middle[0] > sample(0.)[0].max(sample(2.)[0]) + 10.);
    assert!(
        middle[0]
            <= game.instances[body.instances.start]
                .animation_bounds
                .unwrap()
                .max[0]
    );
}

#[test]
fn game_animation_envelopes_exclude_raw_scene_and_unselected_huge_clip() {
    let fixture = fixture(b"[Tank]\nModel=unit.glb\nModelSize=256\n");
    let load = |origin, travel| {
        write(
            &fixture,
            "unit.glb",
            game_envelope_glb(origin, travel, 8., 16.),
        );
        backend(&fixture, AresMode::Off, PreviewLimits::default())
            .decode_game_model_scene3d(&selection(None), &|| false)
            .unwrap()
    };
    let baseline = load(50_000., 70_000.);
    // Change the off-part scene and its unselected clip independently.
    for scene in [load(150_000., 70_000.), load(50_000., 300_000.)] {
        let before = baseline.model.as_ref().unwrap();
        let after = scene.model.as_ref().unwrap();
        assert_ne!(
            before.animation_bounds, after.animation_bounds,
            "RAW envelope must actually change"
        );
        let (before, after) = (before.game.as_ref().unwrap(), after.game.as_ref().unwrap());
        assert_eq!(before.animation_bounds, after.animation_bounds);
        assert_eq!(before.instances.len(), after.instances.len());
        for (before, after) in before.instances.iter().zip(&after.instances) {
            assert_eq!(
                (before.node, before.mesh, before.primitive),
                (after.node, after.mesh, after.primitive)
            );
            assert_eq!(before.animation_bounds, after.animation_bounds);
        }
        assert_game_animation_envelopes(scene.model.as_ref().unwrap());
    }
    let game = baseline.model.as_ref().unwrap().game.as_ref().unwrap();
    let envelope = game.animation_bounds.unwrap();
    // A deliberately broad scale check, not a tight-envelope requirement:
    // the GAME asset spans hundreds, whereas the decoy reaches 120,000.
    assert!(
        envelope
            .min
            .into_iter()
            .chain(envelope.max)
            .all(|value| value.abs() < 4_000.)
    );
}

#[test]
fn game_animation_envelopes_keep_body_and_turret_clips_independent() {
    let fixture = fixture(b"[Tank]\nModel=unit.glb\nModelSize=256\n");
    let load = |body_travel, turret_travel| {
        write(
            &fixture,
            "unit.glb",
            game_envelope_glb(50_000., 70_000., body_travel, turret_travel),
        );
        backend(&fixture, AresMode::Off, PreviewLimits::default())
            .decode_game_model_scene3d(&selection(None), &|| false)
            .unwrap()
    };
    let baseline = load(8., 16.);
    for (scene, changed, unchanged) in [
        (
            load(8_000., 16.),
            model3d::ModelPart::Body,
            model3d::ModelPart::Turret(0),
        ),
        (
            load(8., 16_000.),
            model3d::ModelPart::Turret(0),
            model3d::ModelPart::Body,
        ),
    ] {
        let before = baseline.model.as_ref().unwrap().game.as_ref().unwrap();
        let after = scene.model.as_ref().unwrap().game.as_ref().unwrap();
        assert_ne!(before.animation_bounds, after.animation_bounds);
        for (before, after) in before.instances.iter().zip(&after.instances) {
            if before.part == unchanged || before.part == model3d::ModelPart::Barrel(0) {
                assert_eq!(
                    before.animation_bounds, after.animation_bounds,
                    "unrelated clip polluted {:?}",
                    before.part
                );
            } else {
                assert_eq!(before.part, changed);
                let old = before.animation_bounds.unwrap();
                let new = after.animation_bounds.unwrap();
                // Orders-of-magnitude separation only; allow very loose
                // conservative hierarchy spheres and outward rounding.
                assert!(old.max.into_iter().all(|value| value.abs() < 4_000.));
                assert!(new.max[0] > 5_000.);
            }
        }
        assert_game_animation_envelopes(scene.model.as_ref().unwrap());
    }
}

#[test]
fn game_animation_envelopes_stay_raw_when_modelsize_changes() {
    let fixture = fixture(b"[Tank]\nModel=unit.glb\nModelSize=64\n");
    write(
        &fixture,
        "unit.glb",
        game_envelope_glb(50_000., 70_000., 8., 16.),
    );
    let small = backend(&fixture, AresMode::Off, PreviewLimits::default())
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    write(
        &fixture,
        "custom-art.ini",
        b"[Tank]\nModel=unit.glb\nModelSize=768\n",
    );
    let large = backend(&fixture, AresMode::Off, PreviewLimits::default())
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    let small = small.model.as_ref().unwrap();
    let large = large.model.as_ref().unwrap();
    assert_game_animation_envelopes(small);
    assert_game_animation_envelopes(large);
    let (small_game, large_game) = (small.game.as_ref().unwrap(), large.game.as_ref().unwrap());
    assert_eq!(
        (small_game.declaration.size, large_game.declaration.size),
        (64, 768)
    );
    assert_eq!(small_game.instances.len(), large_game.instances.len());
    assert_eq!(small_game.body_rest_bounds, large_game.body_rest_bounds);
    assert_eq!(small_game.animation_bounds, large_game.animation_bounds);
    assert_ne!(small_game.gltf_to_voxels, large_game.gltf_to_voxels);
    for (index, (small_instance, large_instance)) in small_game
        .instances
        .iter()
        .zip(&large_game.instances)
        .enumerate()
    {
        assert_eq!(
            small_instance.animation_bounds,
            large_instance.animation_bounds
        );
        for frame in [None, Some(0), Some(1)] {
            let small_pose = small.game_instance_pose(index, frame).unwrap();
            let large_pose = large.game_instance_pose(index, frame).unwrap();
            assert_eq!(small_pose.raw_world, large_pose.raw_world);
            assert_ne!(small_pose.local_to_voxel, large_pose.local_to_voxel);
        }
    }
}

#[test]
fn game_bad_light_input_falls_back_locally_but_source_budget_aborts() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = fixture(b"[Tank]\nModel=unit.glb\nModelSize=256\n");
    write(&fixture, "VOXELS.VPL", [0u8; 2]);
    fs::remove_file(fixture.0.join("unittem.pal")).unwrap();
    let mut backend = backend(&fixture, AresMode::Off, PreviewLimits::default());
    let scene = backend
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    let model = scene.model.as_ref().unwrap();
    assert_eq!(
        model.game.as_ref().unwrap().page_brightness,
        game_light::RETAIL_VPL_PAGE_BRIGHTNESS
    );
    assert!(
        model
            .warnings
            .iter()
            .any(|w| w.to_string().contains("invalid VOXELS.VPL"))
    );
    assert!(
        model
            .warnings
            .iter()
            .any(|w| w.to_string().contains("missing unittem.pal"))
    );
    assert!(
        model
            .dependencies
            .iter()
            .any(|d| d.name == "VOXELS.VPL" && d.bytes == 2)
    );
    backend.begin_model_request(&|| false).unwrap();
    let mut dependencies = Vec::new();
    let error = backend
        .read_game_model_light(
            &mut Budget { limit: 1, used: 0 },
            &mut dependencies,
            &|| false,
        )
        .unwrap_err();
    assert!(format!("{error:#}").contains("budget"));
}

#[test]
fn game_mid_art_cancel_and_cumulative_budget_refusal_allow_clean_retry() {
    let fixture = fixture(b"[Tank]\nModel=unit.glb\nModelSize=120\n");
    let mut backend = backend(&fixture, AresMode::On, PreviewLimits::default());
    let calls = Cell::new(0u32);
    let error = backend
        .decode_game_model_scene3d(&selection(None), &|| {
            calls.set(calls.get() + 1);
            calls.get() >= 8
        })
        .unwrap_err();
    assert!(format!("{error:#}").contains("已取消"));
    let original_limits = backend.limits;
    backend.limits.max_cached_bytes = 20 << 10;
    let error = backend
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap_err();
    assert!(format!("{error:#}").contains(tr!(model.budget_game_art_registry)));
    backend.limits = original_limits;
    let scene = backend
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    assert_eq!(
        scene
            .model
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .declaration
            .size,
        120
    );
}

#[test]
fn game_ares_missing_include_warns_and_later_include_still_applies() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let root = b"[#include]\n0=missing.ini\n1=present.ini\n";
    let present = b"[Tank]\nModel=unit.glb\nModelSize=339\n";
    let expected = ares_core_expanded(root, |name| {
        (name == "present.ini").then(|| present.to_vec())
    });
    let diagnostics = expected_art_warnings(&expected, &[DiagnosticKind::IncludeMissing]);
    assert_eq!(diagnostics.len(), 1);
    let fixture = fixture(root);
    write(&fixture, "present.ini", present);
    let scene = backend(&fixture, AresMode::On, PreviewLimits::default())
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    let model = scene.model.as_ref().unwrap();
    assert_eq!(model.game.as_ref().unwrap().declaration.size, 339);
    assert!(
        scene
            .warnings
            .iter()
            .map(ToString::to_string)
            .any(|warning| {
                warning.contains("static bottom shadow projection")
                    && warning.contains("terrain depth sorting")
            })
    );
    let diagnostic = scene
        .warnings
        .iter()
        .find(|warning| warning.to_string() == diagnostics[0])
        .unwrap();
    let original = diagnostic.to_string();
    assert!(original.contains("missing.ini"));
    let _chinese = ra2_map_i18n::enter(ra2_map_i18n::Language::Chinese);
    assert!(
        scene
            .warnings
            .iter()
            .any(|warning| warning.to_string().contains("静态底部阴影投影"))
    );
    assert_eq!(diagnostic.to_string(), original);
    assert!(
        scene
            .dependencies
            .iter()
            .any(|source| source.name == "present.ini")
    );
    assert!(
        !scene
            .dependencies
            .iter()
            .any(|source| source.name == "missing.ini")
    );
}

#[test]
fn game_ares_include_source_errors_stay_fatal_in_non_strict_mode() {
    for request in ["too-large.ini", "../outside.ini"] {
        let art = format!("[#include]\n0={request}\n[Tank]\nModel=unit.glb\nModelSize=321\n");
        let fixture = fixture(art.as_bytes());
        write(&fixture, "too-large.ini", vec![b' '; 4097]);
        let mut backend = backend(&fixture, AresMode::On, PreviewLimits::default());
        backend.limits.max_file_bytes = 4096;
        let error = backend
            .decode_game_model_scene3d(&selection(None), &|| false)
            .unwrap_err();
        let diagnostic = format!("{error:#}");
        assert!(
            diagnostic.contains(&format!("GameModel ART include {request}")),
            "{diagnostic}"
        );
        if request == "too-large.ini" {
            assert!(
                diagnostic.contains("file / cumulative budget"),
                "{diagnostic}"
            );
        } else {
            assert!(diagnostic.contains("无效资源名"), "{diagnostic}");
        }
        assert!(!backend.retained.contains_key("unit.glb"));
    }
}

#[test]
fn game_ares_include_cancel_is_fatal_and_next_request_recovers() {
    let fixture = fixture(b"[#include]\n0=child.ini\n[Base]\nModel=unit.glb\nModelSize=321\n");
    let child =
        "[Child]\nPresent=yes\n[Tank]:[Base]\n".to_owned() + &"; ordinary comment\n".repeat(128);
    write(&fixture, "child.ini", child);
    let mut backend = backend(&fixture, AresMode::On, PreviewLimits::default());
    let calls = Cell::new(0u32);
    let error = backend
        .decode_game_model_scene3d(&selection(None), &|| {
            // Root contains six physical records including the final empty line.
            // This threshold lands inside the included source preflight.
            calls.set(calls.get() + 1);
            calls.get() >= 32
        })
        .unwrap_err();
    let diagnostic = format!("{error:#}");
    assert!(
        diagnostic.contains("GameModel ART include child.ini"),
        "{diagnostic}"
    );
    assert!(diagnostic.contains("已取消"), "{diagnostic}");
    assert!(!backend.retained.contains_key("unit.glb"));
    let scene = backend
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    assert!(
        scene
            .dependencies
            .iter()
            .any(|source| source.name == "child.ini")
    );
}

#[test]
fn game_flat_two_thousand_section_art_releases_parser_and_registry_peak() {
    let art = (0..1999).fold(String::new(), |mut art, index| {
        use std::fmt::Write as _;
        writeln!(art, "[Art{index}]\nVoxel=yes").unwrap();
        art
    }) + "[Tank]\nModel=unit.glb\nModelSize=256\n";
    let fixture = fixture(art.as_bytes());
    let mut backend = backend(&fixture, AresMode::On, PreviewLimits::default());
    let mut budget = test_budget();
    let mut dependencies = Vec::new();
    let declaration = backend
        .read_game_model_declaration("Tank", &mut budget, &mut dependencies, &|| false)
        .unwrap();
    assert_eq!(declaration.declaration.size, 256);
    assert!(budget.used >= art.len());
    assert!(
        budget.used < art.len() + 4096,
        "unexpected ART retained cost: {}",
        budget.used
    );
    assert_eq!(dependencies.len(), 1);
    let scene = backend
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap();
    assert_eq!(
        scene
            .model
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .declaration
            .size,
        256
    );
}

#[test]
fn game_model_sidecar_signature_isolates_all_slots_and_keeps_art_glb_provenance() {
    use super::super::sidecar_test_support::TestFactory;
    use vera20k_core::assets::picture_file::test_webp;
    let fixture = fixture(b"[Tank]\nModel=unit.glb\nModelSize=256\n");
    let bytes = test_webp([1, 1], &[([0, 0, 1, 1], 0, vec![19, 37, 73, 255])]);
    for suffix in ["texture", "normals", "mask"] {
        write(&fixture, &format!("unit.{suffix}.png"), &bytes);
        write(&fixture, &format!("unit.{suffix}.webp"), b"unused fallback");
    }
    let factory = Arc::new(TestFactory::default());
    let mut backend = backend(&fixture, AresMode::Off, PreviewLimits::default());
    backend.set_picture_factory(factory.clone());
    let scene = backend
        .decode_game_model_scene3d(&selection(Some("unit.glb")), &|| false)
        .unwrap();
    let model = scene.model.as_ref().unwrap();
    assert!(model.game.is_some());
    assert!(
        model
            .dependencies
            .iter()
            .any(|d| d.name == "custom-art.ini")
    );
    assert!(model.dependencies.iter().any(|d| d.name == "unit.glb"));
    for texture in [
        &model.sidecars.base_color,
        &model.sidecars.normals,
        &model.sidecars.mask,
    ] {
        let texture = texture.as_ref().unwrap();
        assert_eq!(texture.image.rgba, [19, 37, 73, 255]);
        assert!(model.dependencies.iter().any(|d| d.name == texture.name
            && d.source == texture.source
            && d.bytes == bytes.len()));
    }
    assert_eq!(factory.counts(), [3, 3, 3]);
    assert_eq!(*factory.inputs.lock().unwrap(), vec![bytes; 3]);
    assert!(backend.isolated_picture.is_none());
}

#[test]
fn game_model_sidecar_failure_cancel_and_replaced_source_recover_without_native_fallback() {
    use super::super::sidecar_test_support::{Fault, TestFactory};
    use std::sync::atomic::Ordering;
    use vera20k_core::assets::picture_file::test_webp;
    for fault in [
        Fault::Open,
        Fault::Sample,
        Fault::ResponseHeader,
        Fault::CancelOpen,
        Fault::CancelSample,
    ] {
        let fixture = fixture(b"[Tank]\nModel=unit.glb\nModelSize=256\n");
        write(
            &fixture,
            "unit.texture.png",
            test_webp([1, 1], &[([0, 0, 1, 1], 0, vec![1, 2, 3, 255])]),
        );
        let factory = Arc::new(TestFactory::default());
        factory.fault(fault);
        let mut backend = backend(&fixture, AresMode::Off, PreviewLimits::default());
        backend.set_picture_factory(factory.clone());
        assert!(
            backend
                .decode_game_model_scene3d(&selection(None), &|| factory
                    .cancelled
                    .load(Ordering::SeqCst))
                .is_err()
        );
        let [opens, _, drops] = factory.counts();
        assert_eq!(opens, 1);
        assert_eq!(drops, usize::from(!matches!(fault, Fault::Open)));
        assert!(backend.isolated_picture.is_none());
        factory.fault(Fault::None);
        factory.cancelled.store(false, Ordering::SeqCst);
        write(
            &fixture,
            "unit.texture.png",
            test_webp([1, 1], &[([0, 0, 1, 1], 0, vec![3, 2, 1, 255])]),
        );
        let scene = backend
            .decode_game_model_scene3d(&selection(None), &|| false)
            .unwrap();
        let model = scene.model.as_ref().unwrap();
        assert!(model.game.is_some());
        assert_eq!(
            model.sidecars.base_color.as_ref().unwrap().image.rgba,
            [3, 2, 1, 255]
        );
        assert_eq!(factory.counts()[0], 2);
        assert_eq!(factory.counts()[2], drops + 1);
    }
}

#[test]
fn game_model_sidecar_missing_factory_errors_but_disabled_sidecars_do_not_open() {
    let fixture = fixture(b"[Tank]\nModel=unit.glb\nModelSize=256\n");
    write(&fixture, "unit.texture.png", b"RIFFxxxxWEBPbroken");
    let mut backend = backend(&fixture, AresMode::Off, PreviewLimits::default());
    let error = backend
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("bounded Picture isolation factory"),
        "{error:#}"
    );
    let scene = backend
        .decode_game_model_scene3d(
            &GameModelSelection3d {
                load_sidecars: false,
                ..selection(None)
            },
            &|| false,
        )
        .unwrap();
    let model = scene.model.as_ref().unwrap();
    assert!(model.game.is_some());
    assert!(model.sidecars.base_color.is_none());
    assert!(
        !model
            .dependencies
            .iter()
            .any(|d| d.name == "unit.texture.png")
    );
}

#[test]
fn game_model_sidecar_open_shares_art_and_model_budget_with_raw_glb() {
    use super::super::sidecar_test_support::TestFactory;
    use crate::preview::{model3d::ModelSelection3d, picture_session, picture_worker};
    use vera20k_core::assets::picture_file::test_webp;
    let fixture = fixture(b"[Tank]\nModel=unit.glb\nModelSize=256\n");
    let bytes = test_webp([1, 1], &[([0, 0, 1, 1], 0, vec![7, 11, 13, 255])]);
    let raw_selection = ModelSelection3d {
        name: "unit.glb".into(),
        load_sidecars: false,
    };
    let mut backend = backend(&fixture, AresMode::Off, PreviewLimits::default());
    let raw_bytes = backend
        .decode_model(&raw_selection, &|| false)
        .unwrap()
        .memory_bytes;
    let open_extra = picture_session::open_host_bytes(
        bytes.len(),
        picture_worker::Limits::from(PreviewLimits {
            max_dimension: 4096,
            ..PreviewLimits::default()
        }),
    )
    .unwrap()
        - bytes.len();
    // Raw has just enough space for its GLB, sidecar snapshot and Open peak.
    // Game must carry ART/light metadata alongside that same peak.
    backend.limits.max_cached_bytes = raw_bytes + bytes.len() + open_extra;
    write(&fixture, "unit.texture.webp", &bytes);
    let factory = Arc::new(TestFactory::default());
    backend.set_picture_factory(factory.clone());
    assert!(
        backend
            .decode_model(
                &ModelSelection3d {
                    load_sidecars: true,
                    ..raw_selection
                },
                &|| false
            )
            .is_ok()
    );
    assert_eq!(factory.counts(), [1, 1, 1]);
    let error = backend
        .decode_game_model_scene3d(&selection(None), &|| false)
        .unwrap_err();
    assert!(
        format!("{error:#}").contains(tr!(model.budget_glb_sidecar_open)),
        "{error:#}"
    );
    assert_eq!(factory.counts(), [1, 1, 1]);
    backend.limits.max_cached_bytes = PreviewLimits::default().max_cached_bytes;
    assert!(
        backend
            .decode_game_model_scene3d(&selection(None), &|| false)
            .is_ok()
    );
    assert_eq!(factory.counts(), [2, 2, 2]);
}
