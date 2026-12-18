//! Building B8 turret / C0 barrel draw poses from the pinned VERA20k renderer.
//!
//! Keep these separate from limb-local HVA animation in `preview_geometry::pose`.

use crate::vxl_raster;

/// Return `[turret, barrel]` camera-space matrices in column-major order.
///
/// Delegates to VERA20k `render/vxl_raster.rs::building_gun_draw_matrices`
/// at the workspace's pinned revision, 467d1da70dcef9bbfbde1a13c60b469bec236e50.
/// Facing is the canonical 0..=255 turret facing, quantized to 32 voxel steps by
/// the engine. Pitch uses signed voxel steps (`d32 - 8`), not degrees. Recoil is
/// `[turret, barrel]` in voxel units along the yaw's local -X axis.
///
/// For a building with a turret, each TurretOffset component is integer-divided
/// by 8 (truncating toward zero) before rotation. With `has_turret == false`,
/// both offsets and recoils are ignored; the barrel still yaws and pitches.
/// The first matrix is then only a placeholder for the absent turret.
///
/// Matrices already include the engine camera basis and part translations.
/// Compose each with its limb's HVA pose on the right; do not add the camera or
/// TurretOffset again. This helper does not apply screen anchors or projection.
pub fn draw_matrices(
    turret_offset: [i32; 3],
    facing: u8,
    barrel_pitch: i8,
    recoil: [f32; 2],
    has_turret: bool,
) -> [[[f32; 4]; 4]; 2] {
    vxl_raster::building_gun_draw_matrices(turret_offset, facing, barrel_pitch, recoil, has_turret)
        .map(|matrix| matrix.to_cols_array_2d())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::native_trig::native_sin_cos_by_step;

    type Matrix = [[f32; 4]; 4];

    // Pinned vxl_raster::voxel_camera_view: preserve the retail lookup bits,
    // rather than evaluating ideal -60/-45 degree rotations.
    fn camera() -> Matrix {
        [
            [0x3f354bfb, 0xbeb4d24b, 0x3f1c80e9, 0],
            [0x3f34bdcf, 0x3eb56087, 0xbf1cfc05, 0],
            [0, 0x3f5dab76, 0x3f000e82, 0],
            [0, 0, 0, 0x3f800000],
        ]
        .map(|column| column.map(f32::from_bits))
    }

    fn multiply(a: Matrix, b: Matrix) -> Matrix {
        std::array::from_fn(|col| {
            std::array::from_fn(|row| (0..4).map(|i| a[i][row] * b[col][i]).sum())
        })
    }

    fn transform(matrix: Matrix, vector: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|row| (0..3).map(|i| matrix[i][row] * vector[i]).sum())
    }

    fn yaw(facing: u8) -> Matrix {
        let step = (((u32::from(facing) >> 2) + 1) >> 1) & 31;
        let (sin, cos) = native_sin_cos_by_step(step as i32 - 8).unwrap();
        [
            [cos, sin, 0.0, 0.0],
            [-sin, cos, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
    }

    fn pitch(step: i8) -> Matrix {
        let (sin, cos) = native_sin_cos_by_step(-i32::from(step)).unwrap();
        [
            [cos, 0.0, -sin, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [sin, 0.0, cos, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
    }

    fn assert_matrix(actual: Matrix, expected: Matrix) {
        for col in 0..4 {
            for row in 0..4 {
                let a = actual[col][row];
                let b = expected[col][row];
                assert!(
                    (a - b).abs() <= 0.00002 + b.abs() * 0.000002,
                    "column {col}, row {row}: {a:?} != {b:?}"
                );
            }
        }
    }

    fn assert_translation(matrix: Matrix, translation: [f32; 3]) {
        let mut expected = matrix;
        expected[3] = [translation[0], translation[1], translation[2], 1.0];
        assert_matrix(matrix, expected);
    }

    #[test]
    fn facade_vectors_match_pinned_engine_with_and_without_turret() {
        for has_turret in [false, true] {
            for (offset, facing, pitch, recoil) in [
                ([0; 3], 0, 0, [0.0; 2]),
                ([23, -23, 15], 3, -8, [1.25, 3.5]),
                ([-17, 31, -7], 4, 7, [2.75, 0.5]),
                ([8, -16, 24], 127, 23, [0.0, 4.0]),
                ([7, -7, -15], 252, -3, [3.0, 0.0]),
                ([i32::MIN, i32::MAX, 0], 255, 1, [0.5, 2.0]),
            ] {
                let expected = vxl_raster::building_gun_draw_matrices(
                    offset, facing, pitch, recoil, has_turret,
                )
                .map(|matrix| matrix.to_cols_array_2d());
                assert_eq!(
                    draw_matrices(offset, facing, pitch, recoil, has_turret),
                    expected
                );
            }
        }
    }

    #[test]
    fn canonical_facing_rounds_and_wraps_at_each_half_step() {
        for facing in 0..=255u8 {
            let canonical = ((((u16::from(facing) + 4) / 8) & 31) * 8) as u8;
            for has_turret in [false, true] {
                let actual = draw_matrices([23, -17, 31], facing, 5, [1.25, 3.5], has_turret);
                assert_eq!(
                    actual,
                    draw_matrices([23, -17, 31], canonical, 5, [1.25, 3.5], has_turret),
                    "facing {facing}, canonical {canonical}, has_turret {has_turret}"
                );
                let turret = multiply(camera(), yaw(facing));
                let barrel = multiply(camera(), multiply(yaw(facing), pitch(5)));
                // Compare rotation columns independently of part translations.
                for (mut part, rotation) in actual.into_iter().zip([turret, barrel]) {
                    part[3] = rotation[3];
                    assert_matrix(part, rotation);
                }
            }
        }
    }

    #[test]
    fn turret_offset_truncates_each_component_before_yaw_and_camera() {
        for (offset, truncated) in [
            ([7, -7, 0], [0.0, 0.0, 0.0]),
            ([15, -15, 23], [1.0, -1.0, 2.0]),
            ([-17, 31, -23], [-2.0, 3.0, -2.0]),
        ] {
            for facing in [0, 4, 40, 128, 251, 252, 255] {
                let matrices = draw_matrices(offset, facing, 0, [0.0; 2], true);
                let expected = transform(camera(), transform(yaw(facing), truncated));
                for matrix in matrices {
                    assert_translation(matrix, expected);
                }
            }
        }
    }

    #[test]
    fn barrel_pitch_moves_barrel_about_turret_translation_and_preserves_turret() {
        let offset = [23, -31, 17];
        for facing in [0, 37, 128, 251] {
            let yaw = yaw(facing);
            let translation = transform(yaw, [2.0, -3.0, 2.0]);
            let unpitched = draw_matrices(offset, facing, 0, [0.0; 2], true);
            for step in -8..=23 {
                let actual = draw_matrices(offset, facing, step, [0.0; 2], true);
                assert_eq!(actual[0], unpitched[0]);
                let pitched = transform(pitch(step), translation);
                let delta = transform(yaw, std::array::from_fn(|i| pitched[i] - translation[i]));
                let barrel = std::array::from_fn(|i| translation[i] + delta[i]);
                assert_translation(actual[1], transform(camera(), barrel));
                let mut rotation = actual[1];
                rotation[3] = [0.0, 0.0, 0.0, 1.0];
                assert_matrix(rotation, multiply(camera(), multiply(yaw, pitch(step))));
            }
        }
    }

    #[test]
    fn recoils_translate_only_their_own_part_along_unpitched_local_minus_x() {
        for facing in [0, 4, 37, 128, 251, 255] {
            let yaw = yaw(facing);
            let direction = transform(camera(), [-yaw[0][0], -yaw[0][1], -yaw[0][2]]);
            for step in [-8, 0, 5, 23] {
                let base = draw_matrices([23, -31, 17], facing, step, [0.0; 2], true);
                for recoil in [[2.5, 0.0], [0.0, 4.25], [2.5, 4.25]] {
                    let actual = draw_matrices([23, -31, 17], facing, step, recoil, true);
                    for part in 0..2 {
                        let mut expected = base[part];
                        for row in 0..3 {
                            expected[3][row] += direction[row] * recoil[part];
                        }
                        assert_matrix(actual[part], expected);
                    }
                }
            }
        }
    }

    #[test]
    fn c0_only_ignores_offsets_and_recoils_but_retains_yaw_and_pitch() {
        for facing in 0..=255u8 {
            for step in -8..=23 {
                let actual = draw_matrices([23, -31, 17], facing, step, [2.5, 4.25], false);
                assert_eq!(actual, draw_matrices([0; 3], facing, step, [0.0; 2], false));
                assert_matrix(actual[0], multiply(camera(), yaw(facing)));
                assert_matrix(
                    actual[1],
                    multiply(camera(), multiply(yaw(facing), pitch(step))),
                );
            }
        }
    }
}
