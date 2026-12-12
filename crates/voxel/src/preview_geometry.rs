//! Bounded, palette-independent VXL surface geometry for the resource inspector.
//!
//! Vertices are in each limb's bounds space, not tailer-transform space. HVA
//! animation changes only [`pose`], never this mesh. This is real exposed-face
//! geometry, not a promise of pixel parity with the game's voxel splats.

use std::mem::size_of;

use crate::{
    assets::{
        hva_file::HvaFile,
        vxl_file::{VxlFile, VxlLimb},
    },
    vxl_normals, vxl_raster,
};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceVertex {
    pub position: [f32; 3],
    pub face_normal: [f32; 3],
    pub game_normal: [f32; 3],
    pub color_index: u32,
    pub normal_index: u32,
}

#[derive(Debug)]
pub struct LimbMesh {
    pub name: String,
    pub vertices: Vec<SurfaceVertex>,
    pub indices: Vec<u32>,
    /// Bounds of the emitted geometry; empty limbs have no geometry bounds.
    pub bounds: Option<([f32; 3], [f32; 3])>,
    pub normals_mode: u8,
}

#[derive(Debug)]
pub struct VoxelGeometry {
    pub limbs: Vec<LimbMesh>,
    /// Number of stored source voxels, including palette index zero.
    pub voxel_count: usize,
    /// Retained payload bytes: Self, limb capacity, names and mesh capacities.
    /// Does not include the borrowed VXL, allocator headers or temporary tables.
    /// Temporary tables ARE included when enforcing GeometryLimits::max_bytes.
    pub bytes: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct GeometryLimits {
    pub max_voxels: usize,
    pub max_vertices: usize,
    pub max_indices: usize,
    /// Peak payload budget, including metadata and temporary sparse occupancy.
    pub max_bytes: usize,
}

impl Default for GeometryLimits {
    fn default() -> Self {
        Self {
            max_voxels: 500_000,
            max_vertices: 12_000_000,
            max_indices: 18_000_000,
            max_bytes: 128 * 1024 * 1024,
        }
    }
}

// Four unshared vertices per face preserve flat normals, colors and limb seams.
// Viewed from outside, all faces have counter-clockwise triangle winding.
struct Face {
    delta: [i16; 3],
    normal: [f32; 3],
    corners: [[u8; 3]; 4],
}

const FACES: [Face; 6] = [
    Face {
        delta: [-1, 0, 0],
        normal: [-1.0, 0.0, 0.0],
        corners: [[0, 0, 0], [0, 0, 1], [0, 1, 1], [0, 1, 0]],
    },
    Face {
        delta: [1, 0, 0],
        normal: [1.0, 0.0, 0.0],
        corners: [[1, 0, 0], [1, 1, 0], [1, 1, 1], [1, 0, 1]],
    },
    Face {
        delta: [0, -1, 0],
        normal: [0.0, -1.0, 0.0],
        corners: [[0, 0, 0], [1, 0, 0], [1, 0, 1], [0, 0, 1]],
    },
    Face {
        delta: [0, 1, 0],
        normal: [0.0, 1.0, 0.0],
        corners: [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]],
    },
    Face {
        delta: [0, 0, -1],
        normal: [0.0, 0.0, -1.0],
        corners: [[0, 0, 0], [0, 1, 0], [1, 1, 0], [1, 0, 0]],
    },
    Face {
        delta: [0, 0, 1],
        normal: [0.0, 0.0, 1.0],
        corners: [[0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]],
    },
];

fn add(a: usize, b: usize) -> Result<usize, String> {
    a.checked_add(b)
        .ok_or_else(|| "VXL geometry size arithmetic overflow".to_owned())
}

fn mul(a: usize, b: usize) -> Result<usize, String> {
    a.checked_mul(b)
        .ok_or_else(|| "VXL geometry size arithmetic overflow".to_owned())
}

fn cap(value: usize, limit: usize, label: &str) -> Result<(), String> {
    if value > limit {
        return Err(format!(
            "VXL geometry {label} budget exceeded: {value} > {limit}"
        ));
    }
    Ok(())
}

fn check_cancelled(cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    if cancelled() {
        return Err("VXL geometry preparation cancelled".to_owned());
    }
    Ok(())
}

fn checkpoint(index: usize, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    if index.is_multiple_of(256) {
        check_cancelled(cancelled)?;
    }
    Ok(())
}

fn reserved<T>(count: usize) -> Result<Vec<T>, String> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(count)
        .map_err(|e| format!("VXL geometry allocation failed: {e}"))?;
    Ok(result)
}

fn grid(limb: &VxlLimb) -> Result<([u8; 3], [f32; 3]), String> {
    let size = [limb.size_x, limb.size_y, limb.size_z];
    let mut step = [0.0; 3];
    for axis in 0..3 {
        let lo = limb.bounds[axis];
        let hi = limb.bounds[axis + 3];
        if size[axis] == 0 || !lo.is_finite() || !hi.is_finite() || hi <= lo {
            return Err(format!(
                "VXL limb {:?} has invalid size/bounds on axis {axis}",
                limb.name
            ));
        }
        step[axis] = (hi - lo) / f32::from(size[axis]);
        // Finite endpoints alone do not prevent overflow/underflow in mapping.
        if !step[axis].is_finite() || step[axis] <= 0.0 {
            return Err(format!("VXL limb {:?} has invalid grid step", limb.name));
        }
        if !(lo + f32::from(size[axis]) * step[axis]).is_finite() {
            return Err(format!(
                "VXL limb {:?} has non-finite grid endpoint",
                limb.name
            ));
        }
    }
    Ok((size, step))
}

fn key(at: [u8; 3]) -> u32 {
    u32::from(at[0]) | (u32::from(at[1]) << 8) | (u32::from(at[2]) << 16)
}

fn exposed(keys: &[u32], at: [u8; 3], size: [u8; 3], face: &Face) -> bool {
    let mut neighbor = [0; 3];
    for axis in 0..3 {
        let n = i16::from(at[axis]) + face.delta[axis];
        if n < 0 || n >= i16::from(size[axis]) {
            return true;
        }
        neighbor[axis] = n as u8;
    }
    keys.binary_search(&key(neighbor)).is_err()
}

/// Build one independent, indexed exposed-face mesh per limb.
///
/// All stored voxels occlude their neighbors, even with different colors or
/// normal indices. In particular source color zero is NOT an empty-cell flag:
/// VPL lookup can map it to a visible output index. Missing coordinates are air.
/// Duplicate or out-of-grid coordinates are errors rather than overlapping faces.
///
/// Admission is staged: check voxel/metadata/temporary worst-case allocations,
/// count exact exposed faces without geometry allocations, then check the entire
/// peak budget before reserving output. No allocation is proportional to grid
/// volume. `bytes` accounts for capacities, not just initialized vector lengths.
/// Sorting a limb's sparse keys has cancellation checkpoints immediately before
/// and after it; the remaining scans check cancellation every 256 voxels/limbs.
pub fn build(
    vxl: &VxlFile,
    limits: GeometryLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<VoxelGeometry, String> {
    check_cancelled(cancelled)?;
    let limb_count = vxl.limbs.len();
    let mut metadata = add(
        size_of::<VoxelGeometry>(),
        mul(limb_count, size_of::<LimbMesh>())?,
    )?;
    cap(metadata, limits.max_bytes, "bytes (limb metadata)")?;
    let mut voxel_count = 0;
    for (i, limb) in vxl.limbs.iter().enumerate() {
        checkpoint(i, cancelled)?;
        voxel_count = add(voxel_count, limb.voxels.len())?;
        cap(voxel_count, limits.max_voxels, "voxels")?;
        metadata = add(metadata, limb.name.len())?;
        cap(metadata, limits.max_bytes, "bytes (names)")?;
        grid(limb)?;
    }
    // All limbs share one sparse key allocation; ranges are sorted separately.
    // Include the per-limb face-count allocation even for empty limbs.
    let temporary = add(
        mul(voxel_count, size_of::<u32>())?,
        mul(limb_count, size_of::<usize>())?,
    )?;
    cap(
        add(metadata, temporary)?,
        limits.max_bytes,
        "bytes (temporary tables)",
    )?;
    // Validate the arithmetic upper bound before any temporary allocation. We
    // reserve exact counted faces later, NOT this potentially excessive bound.
    let worst_faces = mul(voxel_count, 6)?;
    let _worst_bytes = add(
        add(metadata, temporary)?,
        add(
            mul(mul(worst_faces, 4)?, size_of::<SurfaceVertex>())?,
            mul(mul(worst_faces, 6)?, size_of::<u32>())?,
        )?,
    )?;
    check_cancelled(cancelled)?;
    let mut keys = reserved::<u32>(voxel_count)?;
    let mut face_counts = reserved::<usize>(limb_count)?;
    let temporary = add(
        mul(keys.capacity(), size_of::<u32>())?,
        mul(face_counts.capacity(), size_of::<usize>())?,
    )?;
    cap(
        add(metadata, temporary)?,
        limits.max_bytes,
        "bytes (temporary capacities)",
    )?;
    let mut total_vertices = 0;
    let mut total_indices = 0;
    let mut start = 0;
    for limb in &vxl.limbs {
        check_cancelled(cancelled)?;
        let (size, _) = grid(limb)?;
        for (i, voxel) in limb.voxels.iter().enumerate() {
            checkpoint(i, cancelled)?;
            let at = [voxel.x, voxel.y, voxel.z];
            if at.iter().zip(size).any(|(&a, s)| a >= s) {
                return Err(format!(
                    "VXL limb {:?} has out-of-grid voxel {at:?}",
                    limb.name
                ));
            }
            keys.push(key(at));
        }
        check_cancelled(cancelled)?;
        let occupied = &mut keys[start..];
        occupied.sort_unstable();
        check_cancelled(cancelled)?;
        for (i, pair) in occupied.windows(2).enumerate() {
            checkpoint(i, cancelled)?;
            if pair[0] == pair[1] {
                return Err(format!(
                    "VXL limb {:?} has duplicate voxel coordinates",
                    limb.name
                ));
            }
        }
        let mut count = 0;
        for (i, voxel) in limb.voxels.iter().enumerate() {
            checkpoint(i, cancelled)?;
            let at = [voxel.x, voxel.y, voxel.z];
            for face in &FACES {
                if exposed(occupied, at, size, face) {
                    count = add(count, 1)?;
                }
            }
        }
        let vertices = mul(count, 4)?;
        // Indices are local to the limb. Never truncate a usize into u32.
        cap(vertices, u32::MAX as usize, "per-limb u32 vertices")?;
        total_vertices = add(total_vertices, vertices)?;
        total_indices = add(total_indices, mul(count, 6)?)?;
        cap(total_vertices, limits.max_vertices, "vertices")?;
        cap(total_indices, limits.max_indices, "indices")?;
        let output = add(
            mul(total_vertices, size_of::<SurfaceVertex>())?,
            mul(total_indices, size_of::<u32>())?,
        )?;
        cap(
            add(add(metadata, temporary)?, output)?,
            limits.max_bytes,
            "bytes (mesh)",
        )?;
        face_counts.push(count);
        start = keys.len();
    }
    check_cancelled(cancelled)?;
    let mut limbs = reserved::<LimbMesh>(limb_count)?;
    let mut bytes = add(
        size_of::<VoxelGeometry>(),
        mul(limbs.capacity(), size_of::<LimbMesh>())?,
    )?;
    // This is retained metadata plus every requested mesh, before allocation.
    let output = add(
        mul(total_vertices, size_of::<SurfaceVertex>())?,
        mul(total_indices, size_of::<u32>())?,
    )?;
    let names = metadata - size_of::<VoxelGeometry>() - mul(limb_count, size_of::<LimbMesh>())?;
    cap(
        add(add(add(bytes, names)?, temporary)?, output)?,
        limits.max_bytes,
        "bytes (output capacities)",
    )?;
    start = 0;
    for (limb, &count) in vxl.limbs.iter().zip(&face_counts) {
        check_cancelled(cancelled)?;
        let (size, step) = grid(limb)?;
        let end = add(start, limb.voxels.len())?;
        let occupied = &keys[start..end];
        let mut name = String::new();
        name.try_reserve_exact(limb.name.len())
            .map_err(|e| format!("VXL limb name allocation failed: {e}"))?;
        name.push_str(&limb.name);
        let mut vertices = reserved::<SurfaceVertex>(mul(count, 4)?)?;
        let mut indices = reserved::<u32>(mul(count, 6)?)?;
        bytes = add(
            bytes,
            add(
                name.capacity(),
                add(
                    mul(vertices.capacity(), size_of::<SurfaceVertex>())?,
                    mul(indices.capacity(), size_of::<u32>())?,
                )?,
            )?,
        )?;
        cap(
            add(bytes, temporary)?,
            limits.max_bytes,
            "bytes (retained capacities)",
        )?;
        let mut bounds: Option<([f32; 3], [f32; 3])> = None;
        for (i, voxel) in limb.voxels.iter().enumerate() {
            checkpoint(i, cancelled)?;
            let at = [voxel.x, voxel.y, voxel.z];
            let game_normal =
                vxl_normals::get_normal(limb.normals_mode, voxel.normal_index).to_array();
            for face in &FACES {
                if !exposed(occupied, at, size, face) {
                    continue;
                }
                let base = u32::try_from(vertices.len())
                    .map_err(|_| "VXL geometry vertex index overflow".to_owned())?;
                for corner in face.corners {
                    let position = std::array::from_fn(|axis| {
                        limb.bounds[axis]
                            + f32::from(u16::from(at[axis]) + u16::from(corner[axis])) * step[axis]
                    });
                    if let Some((lo, hi)) = &mut bounds {
                        for axis in 0..3 {
                            lo[axis] = lo[axis].min(position[axis]);
                            hi[axis] = hi[axis].max(position[axis]);
                        }
                    } else {
                        bounds = Some((position, position));
                    }
                    vertices.push(SurfaceVertex {
                        position,
                        face_normal: face.normal,
                        game_normal,
                        color_index: u32::from(voxel.color_index),
                        normal_index: u32::from(voxel.normal_index),
                    });
                }
                indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            }
        }
        limbs.push(LimbMesh {
            name,
            vertices,
            indices,
            bounds,
            normals_mode: limb.normals_mode,
        });
        start = end;
    }
    check_cancelled(cancelled)?;
    Ok(VoxelGeometry {
        limbs,
        voxel_count,
        bytes,
    })
}

const IDENTITY: [[f32; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// Return column-major limb matrices, paired with HVA sections by physical index.
///
/// No HVA means identity, including when a nonzero frame was requested; VXL
/// tailer matrices are deliberately ignored. An explicitly supplied HVA must
/// have exactly as many sections as VXL limbs and contain the requested frame.
/// There is no implicit modulo, first-frame fallback, interpolation or name-based
/// reordering. Names may differ: the caller can diagnose them by comparing
/// `vxl.limbs[i].name` with `hva.section_names[i]` without rejecting the pose.
/// As in native preparation, ALL HVA translations use limb zero's scale.
pub fn pose(
    vxl: &VxlFile,
    hva: Option<&HvaFile>,
    frame: u32,
) -> Result<Vec<[[f32; 4]; 4]>, String> {
    if let Some(hva) = hva {
        if hva.section_count as usize != vxl.limbs.len() {
            return Err(format!(
                "HVA section count {} does not match VXL limb count {}",
                hva.section_count,
                vxl.limbs.len()
            ));
        }
        if hva.section_names.len() != vxl.limbs.len() {
            return Err("HVA section-name metadata count does not match its sections".to_owned());
        }
        if hva.frame_count == 0 || frame >= hva.frame_count {
            return Err(format!(
                "HVA frame {frame} is out of range (frame count {})",
                hva.frame_count
            ));
        }
        // get_transform uses usize multiplication internally; guard it first
        // even for manually constructed, malformed files on 32-bit targets.
        add(
            mul(frame as usize, hva.section_count as usize)?,
            hva.section_count as usize,
        )?;
    }
    let mut result = reserved(vxl.limbs.len())?;
    let Some(hva) = hva else {
        result.resize(vxl.limbs.len(), IDENTITY);
        return Ok(result);
    };
    let scale = vxl.limbs.first().map_or(1.0, |limb| limb.scale);
    if !scale.is_finite() {
        return Err("VXL limb zero has a non-finite HVA translation scale".to_owned());
    }
    for (index, _) in vxl.limbs.iter().enumerate() {
        let section = u32::try_from(index).map_err(|_| "HVA section index overflow".to_owned())?;
        let raw = hva
            .get_transform(frame, section)
            .ok_or_else(|| format!("HVA missing transform for frame {frame}, section {index}"))?;
        if !raw.iter().all(|n| n.is_finite()) {
            return Err(format!(
                "HVA non-finite transform for frame {frame}, section {index}"
            ));
        }
        let matrix = vxl_raster::hva_to_mat4(raw, scale).to_cols_array_2d();
        if !matrix.iter().flatten().all(|n| n.is_finite()) {
            return Err(format!(
                "HVA transform overflow for frame {frame}, section {index}"
            ));
        }
        result.push(matrix);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::vxl_file::VxlVoxel;
    use std::cell::Cell;

    const RAW_IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

    fn voxel(x: u8, y: u8, z: u8, color_index: u8) -> VxlVoxel {
        VxlVoxel {
            x,
            y,
            z,
            color_index,
            normal_index: 7,
        }
    }

    fn limb(voxels: Vec<VxlVoxel>) -> VxlLimb {
        VxlLimb {
            name: "body".to_owned(),
            scale: 1.0,
            bounds: [0.0, 0.0, 0.0, 4.0, 4.0, 4.0],
            transform: RAW_IDENTITY,
            size_x: 4,
            size_y: 4,
            size_z: 4,
            normals_mode: 4,
            voxels,
            native_spans: None,
        }
    }

    // Parse the envelope instead of constructing VxlFile directly: the engine's
    // optional test-support feature adds a palette field to that public type.
    fn model(limbs: Vec<VxlLimb>) -> VxlFile {
        let mut data = b"Voxel Animation\0".to_vec();
        for word in [0u32, 1, 1, 8] {
            data.extend_from_slice(&word.to_le_bytes());
        }
        data.extend_from_slice(&[0; 28]);
        data.extend_from_slice(&(-1i32).to_le_bytes());
        data.extend_from_slice(&(-1i32).to_le_bytes());
        for offset in [0u32, 4, 8] {
            data.extend_from_slice(&offset.to_le_bytes());
        }
        data.extend_from_slice(&1f32.to_le_bytes());
        for n in RAW_IDENTITY {
            data.extend_from_slice(&n.to_le_bytes());
        }
        for n in [0f32, 0.0, 0.0, 1.0, 1.0, 1.0] {
            data.extend_from_slice(&n.to_le_bytes());
        }
        data.extend_from_slice(&[1, 1, 1, 4]);
        let mut result = VxlFile::from_bytes(&data).unwrap();
        result.limb_count = limbs.len() as u32;
        result.limbs = limbs;
        result
    }

    fn geometry(vxl: &VxlFile) -> VoxelGeometry {
        build(vxl, GeometryLimits::default(), &|| false).unwrap()
    }

    fn animation(sections: usize) -> HvaFile {
        HvaFile {
            frame_count: 2,
            section_count: sections as u32,
            section_names: (0..sections).map(|i| format!("section{i}")).collect(),
            transforms: vec![RAW_IDENTITY; sections * 2],
        }
    }

    #[test]
    fn isolated_voxel_has_six_faces_and_raw_indices() {
        let result = geometry(&model(vec![limb(vec![voxel(1, 2, 3, 19)])]));
        let mesh = &result.limbs[0];
        assert_eq!(result.voxel_count, 1);
        assert_eq!((mesh.vertices.len(), mesh.indices.len()), (24, 36));
        assert_eq!(mesh.bounds, Some(([1.0, 2.0, 3.0], [2.0, 3.0, 4.0])));
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v.color_index == 19 && v.normal_index == 7)
        );
        assert!(
            mesh.indices
                .iter()
                .all(|&i| (i as usize) < mesh.vertices.len())
        );
    }

    #[test]
    fn neighbors_cull_both_internal_faces_on_every_axis() {
        for at in [[1, 0, 0], [0, 1, 0], [0, 0, 1]] {
            let result = geometry(&model(vec![limb(vec![
                voxel(0, 0, 0, 1),
                voxel(at[0], at[1], at[2], 1),
            ])]));
            assert_eq!(
                (
                    result.limbs[0].vertices.len(),
                    result.limbs[0].indices.len()
                ),
                (40, 60)
            );
        }
    }

    #[test]
    fn different_colors_and_normals_still_occlude_each_other() {
        let mut second = voxel(1, 0, 0, 99);
        second.normal_index = 23;
        let result = geometry(&model(vec![limb(vec![voxel(0, 0, 0, 10), second])]));
        let vertices = &result.limbs[0].vertices;
        assert_eq!(vertices.len(), 40);
        assert_eq!(
            vertices
                .iter()
                .filter(|v| v.color_index == 10 && v.normal_index == 7)
                .count(),
            20
        );
        assert_eq!(
            vertices
                .iter()
                .filter(|v| v.color_index == 99 && v.normal_index == 23)
                .count(),
            20
        );
    }

    #[test]
    fn source_palette_zero_is_not_air_before_vpl_lookup() {
        let result = geometry(&model(vec![limb(vec![
            voxel(0, 0, 0, 0),
            voxel(1, 0, 0, 2),
        ])]));
        assert_eq!(result.voxel_count, 2);
        assert_eq!(result.limbs[0].vertices.len(), 40);
        assert!(result.limbs[0].vertices.iter().any(|v| v.color_index == 0));
    }

    #[test]
    fn diagonal_voxels_do_not_occlude_and_input_order_is_irrelevant() {
        let result = geometry(&model(vec![limb(vec![
            voxel(1, 1, 0, 2),
            voxel(0, 0, 0, 1),
        ])]));
        assert_eq!(result.limbs[0].vertices.len(), 48);
    }

    #[test]
    fn enclosed_voxel_emits_no_faces() {
        let mut voxels = Vec::new();
        for z in 0..3 {
            for y in 0..3 {
                for x in 0..3 {
                    voxels.push(voxel(x, y, z, if [x, y, z] == [1, 1, 1] { 99 } else { 2 }));
                }
            }
        }
        let result = geometry(&model(vec![limb(voxels)]));
        assert_eq!(result.limbs[0].vertices.len(), 6 * 9 * 4);
        assert!(!result.limbs[0].vertices.iter().any(|v| v.color_index == 99));
    }

    #[test]
    fn empty_model_and_empty_named_limb_retain_no_geometry_buffers() {
        let empty = geometry(&model(vec![]));
        assert!(empty.limbs.is_empty());
        assert_eq!(empty.voxel_count, 0);
        assert_eq!(empty.bytes, size_of::<VoxelGeometry>());
        let result = geometry(&model(vec![limb(vec![])]));
        let mesh = &result.limbs[0];
        assert_eq!(mesh.name, "body");
        assert_eq!(mesh.bounds, None);
        assert_eq!((mesh.vertices.capacity(), mesh.indices.capacity()), (0, 0));
    }

    #[test]
    fn nonuniform_bounds_map_grid_corners_without_tailer_or_scale() {
        let mut source = limb(vec![voxel(1, 2, 0, 2)]);
        source.bounds = [-10.0, 4.0, 100.0, 10.0, 16.0, 108.0];
        source.size_x = 2;
        source.size_y = 3;
        source.size_z = 4;
        source.scale = 87.0;
        source.transform = [f32::NAN; 12];
        let result = geometry(&model(vec![source]));
        assert_eq!(
            result.limbs[0].bounds,
            Some(([0.0, 12.0, 100.0], [10.0, 16.0, 102.0]))
        );
    }

    #[test]
    fn sparse_maximal_grid_uses_only_occupied_coordinates() {
        let mut source = limb(vec![voxel(0, 0, 0, 2), voxel(254, 254, 254, 3)]);
        source.size_x = 255;
        source.size_y = 255;
        source.size_z = 255;
        source.bounds = [0.0, 0.0, 0.0, 255.0, 255.0, 255.0];
        let result = build(
            &model(vec![source]),
            GeometryLimits {
                max_bytes: 8192,
                ..Default::default()
            },
            &|| false,
        )
        .unwrap();
        assert_eq!(result.limbs[0].vertices.len(), 48);
        assert_eq!(result.limbs[0].bounds, Some(([0.0; 3], [255.0; 3])));
        assert!(result.bytes < 8192);
    }

    #[test]
    fn coincident_limbs_are_independent_and_preserve_names() {
        let mut other = limb(vec![voxel(0, 0, 0, 3)]);
        other.name = "turret".to_owned();
        let result = geometry(&model(vec![limb(vec![voxel(0, 0, 0, 2)]), other]));
        assert_eq!(result.limbs[0].vertices.len(), 24);
        assert_eq!(result.limbs[1].vertices.len(), 24);
        assert_eq!(result.limbs[1].name, "turret");
    }

    #[test]
    fn triangle_winding_points_outward_on_all_six_faces() {
        let result = geometry(&model(vec![limb(vec![voxel(0, 0, 0, 1)])]));
        let mesh = &result.limbs[0];
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let a = mesh.vertices[triangle[0] as usize];
            let b = mesh.vertices[triangle[1] as usize];
            let c = mesh.vertices[triangle[2] as usize];
            let ab: [f32; 3] = std::array::from_fn(|i| b.position[i] - a.position[i]);
            let ac: [f32; 3] = std::array::from_fn(|i| c.position[i] - a.position[i]);
            let cross = [
                ab[1] * ac[2] - ab[2] * ac[1],
                ab[2] * ac[0] - ab[0] * ac[2],
                ab[0] * ac[1] - ab[1] * ac[0],
            ];
            assert!(
                cross
                    .iter()
                    .zip(a.face_normal)
                    .map(|(x, n)| x * n)
                    .sum::<f32>()
                    > 0.0
            );
        }
    }

    #[test]
    fn game_normals_use_shared_tables_and_fallback() {
        for mode in [2, 4, 99] {
            for normal in [7, 255] {
                let mut source = limb(vec![voxel(0, 0, 0, 4)]);
                source.normals_mode = mode;
                source.voxels[0].normal_index = normal;
                let result = geometry(&model(vec![source]));
                assert_eq!(result.limbs[0].normals_mode, mode);
                assert!(
                    result.limbs[0]
                        .vertices
                        .iter()
                        .all(|v| v.game_normal == vxl_normals::get_normal(mode, normal).to_array())
                );
            }
        }
    }

    #[test]
    fn invalid_grid_bounds_and_coordinates_are_errors() {
        for axis in 0..3 {
            let mut zero = limb(vec![]);
            match axis {
                0 => zero.size_x = 0,
                1 => zero.size_y = 0,
                _ => zero.size_z = 0,
            }
            assert!(build(&model(vec![zero]), GeometryLimits::default(), &|| false).is_err());
            for invalid in [f32::NAN, f32::INFINITY, -1.0, 0.0] {
                let mut source = limb(vec![]);
                source.bounds[axis + 3] = invalid;
                assert!(build(&model(vec![source]), GeometryLimits::default(), &|| false).is_err());
            }
        }
        let source = limb(vec![voxel(4, 0, 0, 2)]);
        assert!(
            build(&model(vec![source]), GeometryLimits::default(), &|| false)
                .unwrap_err()
                .contains("out-of-grid")
        );
    }

    #[test]
    fn duplicate_coordinates_are_diagnosed() {
        let vxl = model(vec![limb(vec![voxel(0, 0, 0, 1), voxel(0, 0, 0, 2)])]);
        assert!(
            build(&vxl, GeometryLimits::default(), &|| false)
                .unwrap_err()
                .contains("duplicate")
        );
    }

    #[test]
    fn independent_voxel_vertex_and_index_budgets_are_enforced_globally() {
        let vxl = model(vec![
            limb(vec![voxel(0, 0, 0, 1)]),
            limb(vec![voxel(0, 0, 0, 2)]),
        ]);
        for (limits, message) in [
            (
                GeometryLimits {
                    max_voxels: 1,
                    ..Default::default()
                },
                "voxels",
            ),
            (
                GeometryLimits {
                    max_vertices: 47,
                    ..Default::default()
                },
                "vertices",
            ),
            (
                GeometryLimits {
                    max_indices: 71,
                    ..Default::default()
                },
                "indices",
            ),
        ] {
            assert!(
                build(&vxl, limits, &|| false)
                    .unwrap_err()
                    .contains(message)
            );
        }
    }

    #[test]
    fn exact_face_budget_allows_dense_model_without_worst_case_reservation() {
        let vxl = model(vec![limb(vec![voxel(0, 0, 0, 1), voxel(1, 0, 0, 2)])]);
        let limits = GeometryLimits {
            max_vertices: 40,
            max_indices: 60,
            ..Default::default()
        };
        assert_eq!(
            build(&vxl, limits, &|| false).unwrap().limbs[0]
                .indices
                .len(),
            60
        );
    }

    #[test]
    fn byte_budget_includes_metadata_names_and_sparse_temporary_tables() {
        let vxl = model(vec![limb(vec![voxel(0, 0, 0, 1)])]);
        let first = geometry(&vxl);
        let peak = first.bytes + size_of::<u32>() + size_of::<usize>();
        assert_eq!(
            build(
                &vxl,
                GeometryLimits {
                    max_bytes: peak,
                    ..Default::default()
                },
                &|| false
            )
            .unwrap()
            .bytes,
            first.bytes
        );
        assert!(
            build(
                &vxl,
                GeometryLimits {
                    max_bytes: peak - 1,
                    ..Default::default()
                },
                &|| false
            )
            .is_err()
        );
        let empty = model((0..100).map(|_| limb(vec![])).collect());
        assert!(
            build(
                &empty,
                GeometryLimits {
                    max_bytes: 1024,
                    ..Default::default()
                },
                &|| false
            )
            .unwrap_err()
            .contains("metadata")
        );
        let mut named = limb(vec![]);
        named.name = "x".repeat(4096);
        assert!(
            build(
                &model(vec![named]),
                GeometryLimits {
                    max_bytes: 1024,
                    ..Default::default()
                },
                &|| false
            )
            .unwrap_err()
            .contains("names")
        );
    }

    #[test]
    fn cancellation_before_start_and_during_a_single_limb() {
        let vxl = model(vec![limb(vec![voxel(0, 0, 0, 1)])]);
        assert!(
            build(&vxl, GeometryLimits::default(), &|| true)
                .unwrap_err()
                .contains("cancelled")
        );
        // Enough checks to reach each phase, including output emission.
        for stop in [4, 7, 10, 12] {
            let checks = Cell::new(0);
            assert!(
                build(&vxl, GeometryLimits::default(), &|| {
                    checks.set(checks.get() + 1);
                    checks.get() >= stop
                })
                .unwrap_err()
                .contains("cancelled")
            );
        }
        let voxels = (0..1024)
            .map(|i| voxel((i % 4) as u8, ((i / 4) % 4) as u8, (i / 16) as u8, 1))
            .collect();
        let mut source = limb(voxels);
        source.size_z = 64;
        let large = model(vec![source]);
        let checks = Cell::new(0);
        assert!(
            build(&large, GeometryLimits::default(), &|| {
                checks.set(checks.get() + 1);
                checks.get() >= 7
            })
            .unwrap_err()
            .contains("cancelled")
        );
    }

    #[test]
    fn checked_size_arithmetic_reports_overflow() {
        assert!(add(usize::MAX, 1).is_err());
        assert!(mul(usize::MAX, 2).is_err());
    }

    #[test]
    fn no_hva_returns_identity_without_using_tailer_or_scale() {
        let mut source = limb(vec![]);
        source.transform = [f32::NAN; 12];
        source.scale = f32::NAN;
        let vxl = model(vec![source]);
        assert_eq!(pose(&vxl, None, 99).unwrap(), vec![IDENTITY]);
        assert!(pose(&model(vec![]), None, 0).unwrap().is_empty());
    }

    #[test]
    fn hva_actual_nonzero_frame_and_limb_zero_scale_apply_to_all_sections() {
        let mut body = limb(vec![]);
        body.scale = 2.5;
        let mut turret = limb(vec![]);
        turret.scale = 91.0;
        let vxl = model(vec![body, turret]);
        let mut hva = animation(2);
        hva.transforms[2][3] = 2.0;
        hva.transforms[2][7] = 4.0;
        hva.transforms[2][11] = 6.0;
        hva.transforms[3][3] = -4.0;
        assert_eq!(pose(&vxl, Some(&hva), 0).unwrap(), vec![IDENTITY; 2]);
        let result = pose(&vxl, Some(&hva), 1).unwrap();
        assert_eq!(result[0][3], [5.0, 10.0, 15.0, 1.0]);
        assert_eq!(result[1][3], [-10.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn hva_matrix_is_column_major_and_not_transposed_or_tailer_composed() {
        let mut source = limb(vec![]);
        source.scale = 3.0;
        source.transform = [f32::NAN; 12];
        let vxl = model(vec![source]);
        let mut hva = animation(1);
        hva.transforms[1] = [0.0, -1.0, 0.0, 2.0, 1.0, 0.0, 0.0, 4.0, 0.0, 0.0, 2.0, 6.0];
        assert_eq!(
            pose(&vxl, Some(&hva), 1).unwrap()[0],
            [
                [0.0, 1.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 2.0, 0.0],
                [6.0, 12.0, 18.0, 1.0],
            ]
        );
    }

    #[test]
    fn hva_different_section_names_do_not_reorder_or_reject() {
        let vxl = model(vec![limb(vec![]), limb(vec![])]);
        let mut hva = animation(2);
        hva.section_names = vec!["turret".to_owned(), "unrelated".to_owned()];
        hva.transforms[0][3] = 10.0;
        hva.transforms[1][3] = 20.0;
        let result = pose(&vxl, Some(&hva), 0).unwrap();
        assert_eq!(result[0][3][0], 10.0);
        assert_eq!(result[1][3][0], 20.0);
    }

    #[test]
    fn hva_bad_section_counts_frames_and_truncated_transforms_are_errors() {
        let vxl = model(vec![limb(vec![])]);
        for count in [0, 2] {
            assert!(
                pose(&vxl, Some(&animation(count)), 0)
                    .unwrap_err()
                    .contains("section count")
            );
        }
        let mut hva = animation(1);
        assert!(pose(&vxl, Some(&hva), 2).unwrap_err().contains("frame"));
        assert!(pose(&vxl, Some(&hva), u32::MAX).is_err());
        hva.transforms.pop();
        assert!(
            pose(&vxl, Some(&hva), 1)
                .unwrap_err()
                .contains("missing transform")
        );
        assert!(pose(&vxl, Some(&hva), 0).is_ok());
        hva.frame_count = 0;
        assert!(pose(&vxl, Some(&hva), 0).unwrap_err().contains("frame"));
        hva.frame_count = 2;
        hva.section_names.clear();
        assert!(pose(&vxl, Some(&hva), 0).unwrap_err().contains("metadata"));
    }

    #[test]
    fn hva_nonfinite_raw_scale_and_conversion_overflow_are_errors() {
        let mut vxl = model(vec![limb(vec![])]);
        let mut hva = animation(1);
        hva.transforms[0][1] = f32::NAN;
        assert!(pose(&vxl, Some(&hva), 0).is_err());
        hva.transforms[0] = RAW_IDENTITY;
        vxl.limbs[0].scale = f32::INFINITY;
        assert!(pose(&vxl, Some(&hva), 0).is_err());
        vxl.limbs[0].scale = f32::MAX;
        hva.transforms[0][3] = 2.0;
        assert!(pose(&vxl, Some(&hva), 0).unwrap_err().contains("overflow"));
    }
}
