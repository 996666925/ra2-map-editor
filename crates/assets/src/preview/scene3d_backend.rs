//! Bounded scene snapshots. Included as a child of `preview::backend`.
//!
//! Core VXL/HVA parsers are deliberately unbounded. Preflight their exact disk
//! layout before calling them; a small compressed file is not a memory bound.
use super::*;
use ra2_map_voxel::preview_geometry::{self, GeometryLimits};
use std::mem::size_of;
use vera20k_core::assets::{
    hva_file::HvaFile,
    vpl_file::VplFile,
    vxl_file::{VxlFile, VxlLimb, VxlVoxel},
};

#[path = "scene3d_native.rs"]
mod native;

#[path = "model3d_backend.rs"]
mod model3d_backend;

#[cfg(test)]
#[path = "scene3d_grid_budget_tests.rs"]
mod grid_budget_tests;

const MAX_LIMBS: usize = 128;
const MAX_VPL_PAGES: usize = 256;
const MAX_SCENE_COORDINATE: f32 = 1.0e7;
type Matrix = [[f32; 4]; 4];

/// Includes first-read source snapshots (including the loose Vec -> Arc peak),
/// parser copies, mesh conversion peak,
/// VPL pages and all real-frame poses. Small metadata is charged conservatively.
struct Budget {
    limit: usize,
    used: usize,
}
impl Budget {
    fn available(&self) -> usize {
        self.limit.saturating_sub(self.used)
    }
    /// Check storage that coexists with the current ledger for one phase.
    fn check_phase(&self, bytes: usize, what: &str) -> Result<()> {
        ensure!(
            bytes <= self.available(),
            tr!(
                model.value_3d_what_exceeds_cumulative_memory_budget,
                what = what
            )
        );
        Ok(())
    }
    fn charge(&mut self, bytes: usize, what: &str) -> Result<()> {
        self.check_phase(bytes, what)?;
        self.used += bytes;
        Ok(())
    }
    fn release(&mut self, bytes: usize) {
        self.used = self.used.saturating_sub(bytes);
    }
}

fn add(a: usize, b: usize) -> Result<usize> {
    a.checked_add(b).context("3D size overflow")
}
fn mul(a: usize, b: usize) -> Result<usize> {
    a.checked_mul(b).context("3D size overflow")
}
fn word(data: &[u8], at: usize) -> Result<usize> {
    let bytes: [u8; 4] = data
        .get(at..add(at, 4)?)
        .context("3D truncated header")?
        .try_into()?;
    Ok(u32::from_le_bytes(bytes) as usize)
}
fn float(data: &[u8], at: usize) -> Result<f32> {
    Ok(f32::from_bits(word(data, at)? as u32))
}

/// None is an explicit lack of HVA; the bool is required vs raw optional.
/// Shared with the native raster entry so it can preserve the same contract.
fn hva_request(
    selection: &scene3d::Selection3d,
    model_name: &str,
    role: scene3d::PartRole3d,
) -> Result<Option<(String, bool)>> {
    if let Some(bound) = &selection.bound_voxels {
        validate_bound_voxels(selection)?;
        let part = match role {
            scene3d::PartRole3d::Body => Some(&bound.main),
            scene3d::PartRole3d::Turret => bound.auxiliary.as_ref(),
            scene3d::PartRole3d::Barrel => bound.barrel.as_ref(),
        }
        .context("requested VXL part is absent from Rules binding")?;
        ensure!(
            part.vxl.trim().eq_ignore_ascii_case(model_name.trim()),
            "requested VXL does not match Rules binding"
        );
        return Ok(part.hva.as_ref().map(|name| (name.trim().to_owned(), true)));
    }
    if role == scene3d::PartRole3d::Body
        && let Some(name) = &selection.hva
    {
        return Ok(Some((name.trim().to_owned(), true)));
    }
    let stem = model_name.rsplit_once('.').context("VXL extension")?.0;
    Ok(Some((format!("{stem}.hva"), false)))
}

fn validate_bound_voxels(selection: &scene3d::Selection3d) -> Result<()> {
    let Some(bound) = &selection.bound_voxels else {
        return Ok(());
    };
    ensure!(
        selection
            .name
            .trim()
            .eq_ignore_ascii_case(bound.main.vxl.trim()),
        "selection name does not match bound main VXL"
    );
    for part in [
        Some(&bound.main),
        bound.auxiliary.as_ref(),
        bound.barrel.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        let vxl = part.vxl.trim();
        validate_name(vxl)?;
        ensure!(
            vxl.to_ascii_lowercase().ends_with(".vxl"),
            "bound part requires a VXL file: {vxl}"
        );
        if let Some(hva) = &part.hva {
            let hva = hva.trim();
            validate_name(hva)?;
            ensure!(
                hva.to_ascii_lowercase().ends_with(".hva"),
                "bound HVA requires an HVA file: {hva}"
            );
        }
    }
    Ok(())
}

impl Backend {
    // `pub(super)` here would expose this only inside backend, not to its
    // sibling worker/tests. Keep the intended preview-internal API visible.
    pub(in crate::preview) fn decode_scene3d(
        &mut self,
        selection: &scene3d::Selection3d,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Arc<scene3d::Scene3d>> {
        check(cancelled)?;
        let name = selection.name.trim();
        validate_name(name)?;
        let (stem, extension) = name
            .rsplit_once('.')
            .context("3D preview requires a VXL file")?;
        ensure!(
            extension.eq_ignore_ascii_case("vxl"),
            "3D preview requires a VXL file"
        );
        validate_bound_voxels(selection)?;
        // Reopen ONLY the manager: no materialize, resource rescan or catalog
        // rebuild. Even failed previous requests may have first-read snapshots.
        self.pictures.clear();
        self.picture_key.clear();
        self.manager = open_manager(&self.source, &self._view, &self.root)?;
        self.retained.clear();
        check(cancelled)?;
        let limits = self.limits;
        let mut budget = Budget {
            limit: limits.max_cached_bytes,
            used: 0,
        };
        budget.charge(
            size_of::<scene3d::Scene3d>() + 8192,
            tr!(model.budget_scene_dependencies),
        )?;
        let mut dependencies = Vec::new();
        let mut warnings = Vec::new();
        let def = definition(&self.source)?;
        let palette_name = match &selection.palette {
            PaletteSelection::Iso => def.iso_palette_name,
            PaletteSelection::Unit => def.unit_palette_name,
            PaletteSelection::Named(name) => name.trim(),
        };
        let (palette, palette_source) = self
            .scene3d_asset(
                palette_name,
                true,
                &mut budget,
                &mut dependencies,
                cancelled,
                |bytes, _| {
                    let palette = Palette::from_bytes(bytes)?;
                    Ok(std::array::from_fn(|i| {
                        let c = palette.color(i as u8);
                        [c.r, c.g, c.b, c.a]
                    }))
                },
            )?
            .context("missing 3D palette")?;
        let vpl_name = selection.vpl.as_deref().unwrap_or("voxels.vpl").trim();
        let vpl = self.scene3d_asset(
            vpl_name,
            selection.vpl.is_some(),
            &mut budget,
            &mut dependencies,
            cancelled,
            |bytes, budget| {
                let pages = word(bytes, 8)?;
                ensure!(
                    pages <= MAX_VPL_PAGES,
                    "VPL has {pages} lighting pages; 3D GPU preview supports at most {MAX_VPL_PAGES}"
                );
                let page_bytes = mul(pages, 256)?;
                ensure!(add(784, page_bytes)? <= bytes.len(), "VPL truncated pages");
                // The core parser owns pages; DTO copying briefly owns a second set.
                budget.charge(mul(page_bytes, 2)?, tr!(model.budget_vpl_pages))?;
                let parsed = VplFile::from_bytes(bytes)?;
                let remap = (parsed.first_remap, parsed.last_remap);
                let pages = parsed.pages_slice().to_vec();
                drop(parsed);
                budget.release(page_bytes);
                Ok((pages, remap))
            },
        )?;
        let vpl = match vpl {
            Some(((pages, (first, last)), _)) => {
                if (first, last) != (16, 31) {
                    warnings.push(deferred!(
                        model.vpl_vpl_name_remap_range_first,
                        vpl_name = vpl_name,
                        first = first,
                        last = last
                    ));
                }
                if pages.is_empty() {
                    warnings.push(deferred!(
                        model.vpl_vpl_name_zero_lighting_pages,
                        vpl_name = vpl_name
                    ));
                }
                pages
            }
            None => {
                warnings.push(deferred!(model.voxels_vpl_missing_studio_unlit_inspection));
                Vec::new()
            }
        };
        // Required and primary are independent: bound optional-role parts are
        // still mandatory dependencies, while raw guessed companions are not.
        let mut requested = vec![(name.to_owned(), scene3d::PartRole3d::Body, true)];
        if let Some(bound) = &selection.bound_voxels {
            for (part, role) in [
                (bound.auxiliary.as_ref(), scene3d::PartRole3d::Turret),
                (bound.barrel.as_ref(), scene3d::PartRole3d::Barrel),
            ] {
                if let Some(part) = part {
                    requested.push((part.vxl.trim().to_owned(), role, true));
                }
            }
            if requested.len() > 1 {
                warnings.push(deferred!(model.rules_bound_vxl_parts_combined_their));
            }
        } else {
            let lower_stem = stem.to_ascii_lowercase();
            if selection.attach_companions
                && !lower_stem.ends_with("tur")
                && !lower_stem.ends_with("barl")
            {
                requested.push((format!("{stem}tur.vxl"), scene3d::PartRole3d::Turret, false));
                requested.push((
                    format!("{stem}barl.vxl"),
                    scene3d::PartRole3d::Barrel,
                    false,
                ));
                warnings.push(deferred!(model.same_name_companions_combined_their_origins));
            }
        }
        let defaults = GeometryLimits::default();
        let mut parts = Vec::new();
        let mut source = String::new();
        let mut frame_count = 1;
        let mut voxel_count = 0usize;
        let mut vertex_count = 0usize;
        let mut index_count = 0usize;
        let mut geometry_bytes = 0usize;
        // Bound the expanded grids independently of occupied voxels. Sparse
        // models can exceed the occupied-voxel limit in dimensions alone; core
        // Vec growth is still charged conservatively against the byte budget.
        let mut grid_count = 0usize;
        for (model_name, role, required) in requested {
            check(cancelled)?;
            let grid_limit = limits.max_pixels.saturating_sub(grid_count);
            let voxel_limit = defaults.max_voxels.saturating_sub(voxel_count);
            let parsed = self.scene3d_asset(
                &model_name,
                required,
                &mut budget,
                &mut dependencies,
                cancelled,
                |bytes, budget| {
                    let (grids, allocation) =
                        preflight_vxl_budgeted(bytes, grid_limit, voxel_limit, cancelled)?;
                    budget.charge(allocation, tr!(model.budget_vxl_grid))?;
                    // Preflight included native body copy + Vec growth/reallocation.
                    let vxl = VxlFile::from_bytes(bytes)?;
                    check(cancelled)?;
                    Ok((vxl, grids, allocation))
                },
            )?;
            let Some(((vxl, grids, vxl_allocation), model_source)) = parsed else {
                continue;
            };
            grid_count = add(grid_count, grids)?;
            if role == scene3d::PartRole3d::Body {
                source = model_source;
            }
            let hva_request = hva_request(selection, &model_name, role)?;
            let hva_name = hva_request
                .as_ref()
                .map_or("<rigid>", |(name, _)| name.as_str());
            let hva = if let Some((name, required)) = &hva_request {
                self.scene3d_asset(
                    name,
                    *required,
                    &mut budget,
                    &mut dependencies,
                    cancelled,
                    |bytes, budget| {
                        let (frames, allocation) = preflight_hva(bytes, &vxl, limits, cancelled)?;
                        let poses = pose_bytes(vxl.limbs.len(), frames)?;
                        // Account parser and final poses before either allocation.
                        budget.charge(add(allocation, poses)?, tr!(model.budget_hva_poses))?;
                        Ok((HvaFile::from_bytes(bytes)?, allocation, frames))
                    },
                )?
            } else {
                None
            };
            let (hva, hva_allocation, frames) = if let Some(((hva, allocation, frames), _)) = hva {
                (Some(hva), allocation, frames)
            } else {
                budget.charge(
                    pose_bytes(vxl.limbs.len(), 1)?,
                    tr!(model.budget_rigid_poses),
                )?;
                (None, 0, 1)
            };
            if let Some(hva) = &hva {
                for (index, (limb, section)) in vxl.limbs.iter().zip(&hva.section_names).enumerate()
                {
                    if !limb.name.eq_ignore_ascii_case(section) {
                        budget.charge(1024, tr!(model.budget_section_diagnostics))?;
                        warnings.push(deferred!(
                            model.hva_hva_name_section_index_name,
                            hva_name = hva_name,
                            index = index,
                            section = format!("{section:?}"),
                            limb = format!("{:?}", limb.name)
                        ));
                    }
                }
            }
            frame_count = frame_count.max(frames);
            budget.charge(
                mul(vxl.limbs.len(), 2 * size_of::<scene3d::Part3d>() + 48)?,
                tr!(model.budget_part_metadata),
            )?;
            parts
                .try_reserve_exact(vxl.limbs.len())
                .context("3D part allocation failed")?;
            let temporary_pose = mul(vxl.limbs.len(), size_of::<Matrix>())?;
            budget.charge(temporary_pose, tr!(model.budget_pose_workspace))?;
            // build's byte limit includes its workspace. During DTO conversion
            // both source and destination vertex allocations can coexist.
            let mesh_allowance =
                (budget.available() / 2).min(defaults.max_bytes.saturating_sub(geometry_bytes));
            let geometry_limits = GeometryLimits {
                max_voxels: defaults.max_voxels.saturating_sub(voxel_count),
                max_vertices: defaults.max_vertices.saturating_sub(vertex_count),
                max_indices: defaults.max_indices.saturating_sub(index_count),
                max_bytes: mesh_allowance,
            };
            let geometry = preview_geometry::build(&vxl, geometry_limits, cancelled)
                .map_err(anyhow::Error::msg)
                .with_context(|| format!("VXL mesh {model_name}"))?;
            check(cancelled)?;
            let mut output_bytes = 0usize;
            for limb in &geometry.limbs {
                output_bytes = add(
                    output_bytes,
                    mul(limb.vertices.len(), size_of::<scene3d::Vertex3d>())?,
                )?;
                output_bytes = add(
                    output_bytes,
                    mul(limb.indices.capacity(), size_of::<u32>())?,
                )?;
            }
            ensure!(
                output_bytes <= mesh_allowance,
                "3D mesh conversion exceeds byte budget"
            );
            budget.charge(output_bytes, tr!(model.budget_mesh_output))?;
            voxel_count = add(voxel_count, geometry.voxel_count)?;
            geometry_bytes = add(geometry_bytes, geometry.bytes)?;
            let first_part = parts.len();
            // The locked engine chooses the normal table once per VXL, from
            // limb zero, including when another section has a different mode.
            let normals_mode = vxl.limbs[0].normals_mode;
            for limb in geometry.limbs {
                vertex_count = add(vertex_count, limb.vertices.len())?;
                index_count = add(index_count, limb.indices.len())?;
                parts.push(scene3d::Part3d {
                    role,
                    name: limb.name,
                    vertices: limb
                        .vertices
                        .into_iter()
                        .map(|v| scene3d::Vertex3d {
                            position: v.position,
                            normal: v.face_normal,
                            game_normal: v.game_normal,
                            color_index: v.color_index,
                            normal_index: v.normal_index,
                        })
                        .collect(),
                    indices: limb.indices,
                    bounds: limb.bounds,
                    animation_bounds: None,
                    normals_mode,
                    poses: Vec::with_capacity(frames),
                });
            }
            ensure!(
                parts.len() - first_part == vxl.limbs.len(),
                "VXL mesh section mismatch"
            );
            for frame in 0..frames {
                check(cancelled)?;
                // Shared native pose applies limb zero's scale to every HVA
                // section; do not substitute tailer transforms or limb-local scale.
                let matrices = preview_geometry::pose(&vxl, hva.as_ref(), frame as u32)
                    .map_err(anyhow::Error::msg)
                    .with_context(|| format!("HVA pose {hva_name}, frame {frame}"))?;
                ensure!(
                    matrices.len() == vxl.limbs.len(),
                    "HVA pose section mismatch"
                );
                for (part, matrix) in parts[first_part..].iter_mut().zip(matrices) {
                    validate_pose(&matrix)
                        .with_context(|| format!("HVA pose {hva_name}, frame {frame}"))?;
                    part.poses.push(matrix);
                }
            }
            for part in &mut parts[first_part..] {
                part.animation_bounds = animation_bounds(part.bounds, &part.poses, cancelled)
                    .with_context(|| {
                        format!("3D animation bounds {model_name}, section {}", part.name)
                    })?;
            }
            drop(hva);
            drop(vxl);
            budget.release(add(add(vxl_allocation, hva_allocation)?, temporary_pose)?);
        }
        check(cancelled)?;
        Ok(Arc::new(scene3d::Scene3d {
            model: None,
            name: name.into(),
            source,
            palette_name: palette_name.into(),
            palette_source,
            palette,
            vpl,
            parts,
            frame_count,
            voxel_count,
            geometry_bytes,
            dependencies,
            warnings,
        }))
    }

    /// Keep exact resolved provenance, never infer it from a catalog entry.
    /// Resolution bounds the read BEFORE AssetManager snapshots loose bytes.
    fn scene3d_asset<T>(
        &mut self,
        name: &str,
        required: bool,
        budget: &mut Budget,
        dependencies: &mut Vec<scene3d::Dependency3d>,
        cancelled: &dyn Fn() -> bool,
        parse: impl FnOnce(&[u8], &mut Budget) -> Result<T>,
    ) -> Result<Option<(T, String)>> {
        check(cancelled)?;
        validate_name(name)?;
        let key = name.to_ascii_lowercase();
        let known = self.retained.get(&key).copied();
        let available = if let Some(bytes) = known {
            // Already charged, and AssetManager borrows its first-read snapshot.
            add(budget.available(), bytes)?
        } else {
            // A first loose read temporarily owns BOTH its Vec and the Arc
            // snapshot. All earlier sources/parser/output allocations remain
            // live, so halve the REMAINING budget, not the total limit. Only
            // one source copy stays charged after resolution returns.
            // Deliberately conservative for borrowed MIX entries: this API
            // cannot distinguish them before resolving the VFS winner. Keep
            // normal loose precedence and never retry an oversized winner via
            // an archive fallback. Known snapshots above need no second copy.
            budget.available() / 2
        };
        let asset = self
            .manager
            .resolve_ref_bounded(name, self.limits.max_file_bytes.min(available))
            .with_context(|| format!("3D source {name}: file / cumulative budget"))?;
        let Some(asset) = asset else {
            ensure!(
                !required,
                tr!(model.value_3d_asset_name_not_found, name = name)
            );
            return Ok(None);
        };
        if known.is_none() {
            budget.charge(asset.bytes.len(), tr!(model.budget_source_snapshots))?;
            self.retained.insert(key, asset.bytes.len());
            dependencies.push(scene3d::Dependency3d {
                name: name.into(),
                source: asset.source_archive.into(),
                bytes: asset.bytes.len(),
            });
        }
        check(cancelled)?;
        let source = asset.source_archive.to_owned();
        let value = parse(asset.bytes, budget).with_context(|| format!("3D parse {name}"))?;
        check(cancelled)?;
        Ok(Some((value, source)))
    }
}

// Mirror the renderer's safe_pose acceptance without a renderer/glam dependency.
// Reject rather than silently fit bounds around a pose the renderer replaces
// with identity. Reflections are valid; only the determinant magnitude matters.
fn validate_pose(matrix: &Matrix) -> Result<()> {
    ensure!(
        matrix
            .iter()
            .flatten()
            .all(|v| v.is_finite() && v.abs() <= MAX_SCENE_COORDINATE),
        "HVA pose must be finite and within 3D GPU safe range (1e7)"
    );
    ensure!(
        matrix[..3].iter().all(|column| column[3].abs() < 1.0e-5)
            && (matrix[3][3] - 1.0).abs() < 1.0e-5,
        "HVA pose must be affine"
    );
    let cross = |a: &[f32; 4], b: &[f32; 4]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let cofactors = [
        cross(&matrix[1], &matrix[2]),
        cross(&matrix[2], &matrix[0]),
        cross(&matrix[0], &matrix[1]),
    ];
    let det = matrix[0][0] * cofactors[0][0]
        + matrix[0][1] * cofactors[0][1]
        + matrix[0][2] * cofactors[0][2];
    ensure!(
        det.abs() > 1.0e-8,
        "HVA pose is singular or near-singular (|det| <= 1e-8)"
    );
    let reciprocal = det.recip();
    ensure!(
        cofactors
            .iter()
            .flatten()
            .all(|v| (v * reciprocal).is_finite()),
        "HVA pose inverse is not finite"
    );
    Ok(())
}

fn animation_bounds(
    bounds: Option<([f32; 3], [f32; 3])>,
    poses: &[Matrix],
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<([f32; 3], [f32; 3])>> {
    let Some((lo, hi)) = bounds else {
        return Ok(None);
    };
    ensure!(
        lo.iter()
            .chain(&hi)
            .all(|v| v.is_finite() && v.abs() <= MAX_SCENE_COORDINATE),
        "geometry bounds must be finite and within 3D GPU safe range (1e7)"
    );
    let mut result: Option<([f32; 3], [f32; 3])> = None;
    for (frame, matrix) in poses.iter().enumerate() {
        if frame.is_multiple_of(128) {
            check(cancelled)?;
        }
        for corner in 0..8 {
            let point: [f32; 3] = std::array::from_fn(|axis| {
                if corner & (1 << axis) == 0 {
                    lo[axis]
                } else {
                    hi[axis]
                }
            });
            let transformed: [f32; 3] = std::array::from_fn(|axis| {
                matrix[0][axis] * point[0]
                    + matrix[1][axis] * point[1]
                    + matrix[2][axis] * point[2]
                    + matrix[3][axis]
            });
            ensure!(
                transformed
                    .iter()
                    .all(|v| v.is_finite() && v.abs() <= MAX_SCENE_COORDINATE),
                "transformed geometry bounds overflow or exceed 3D GPU safe range (1e7), frame {frame}"
            );
            if let Some((min, max)) = &mut result {
                for (axis, value) in transformed.into_iter().enumerate() {
                    min[axis] = min[axis].min(value);
                    max[axis] = max[axis].max(value);
                }
            } else {
                result = Some((transformed, transformed));
            }
        }
    }
    Ok(result)
}

fn pose_bytes(limbs: usize, frames: usize) -> Result<usize> {
    mul(mul(limbs, frames)?, size_of::<Matrix>())
}

/// Native raster supplies its own grid/work/byte limits. Preserve that API;
/// the scene path additionally caps occupied voxels before the core allocates.
fn preflight_vxl(
    data: &[u8],
    max_grid: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<(usize, usize)> {
    preflight_vxl_budgeted(data, max_grid, usize::MAX, cancelled)
}

/// Returns grid sum and the unbounded core parser's conservative peak bytes.
fn preflight_vxl_budgeted(
    data: &[u8],
    max_grid: usize,
    max_voxels: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<(usize, usize)> {
    ensure!(
        data.get(..16) == Some(&b"Voxel Animation\0"[..]),
        "VXL magic is invalid"
    );
    let palettes = word(data, 16)?;
    let limbs = word(data, 20)?;
    let tailers = word(data, 24)?;
    let body_size = word(data, 28)?;
    ensure!(
        (1..=MAX_LIMBS).contains(&limbs),
        "VXL limb count must be 1..128"
    );
    ensure!(
        (1..=MAX_LIMBS).contains(&tailers),
        "VXL tailer count must be 1..128"
    );
    let headers = add(32, mul(palettes, 770)?)?;
    let body = add(headers, mul(limbs, 28)?)?;
    let tails = add(body, body_size)?;
    ensure!(
        add(tails, mul(tailers, 92)?)? <= data.len(),
        "VXL truncated layout"
    );
    let mut grids = 0usize;
    let mut voxel_capacity_bound = 0usize;
    for i in 0..limbs {
        check(cancelled)?;
        // Native layout selects a tailer by header limb_number, NOT loop index.
        let number = word(data, headers + i * 28 + 16)?;
        ensure!(number < tailers, "VXL limb_number selects a missing tailer");
        let tail = tails + number * 92;
        let size = &data[tail + 88..tail + 91];
        ensure!(size.iter().all(|n| *n > 0), "VXL zero grid dimension");
        let grid = mul(mul(size[0] as usize, size[1] as usize)?, size[2] as usize)?;
        grids = add(grids, grid)?;
        voxel_capacity_bound = add(voxel_capacity_bound, grid.max(4))?;
        ensure!(grids <= max_grid, "VXL grid expansion exceeds grid budget");
        for offset in (12..88).step_by(4) {
            ensure!(
                float(data, tail + offset)?.is_finite(),
                "VXL scale / transform / bounds must be finite"
            );
        }
        for (axis, &axis_size) in size.iter().enumerate() {
            let lo = float(data, tail + 64 + axis * 4)?;
            let hi = float(data, tail + 76 + axis * 4)?;
            ensure!(
                lo.abs() <= MAX_SCENE_COORDINATE && hi.abs() <= MAX_SCENE_COORDINATE,
                "VXL geometry bounds exceed 3D GPU safe range (1e7)"
            );
            let step = (hi - lo) / f32::from(axis_size);
            ensure!(
                lo < hi && step.is_finite() && step > 0.0,
                "VXL invalid bounds"
            );
        }
    }
    // Vec::push can double capacity and temporarily retain the old buffer.
    // Charge 3x grid (including a tiny Vec's minimum capacity), plus body Arc.
    let voxel_peak = mul(mul(voxel_capacity_bound, 3)?, size_of::<VxlVoxel>())?;
    let allocation = add(
        add(body_size, 768)?,
        add(voxel_peak, mul(limbs, size_of::<VxlLimb>() + 256)?)?,
    )?;
    // Do not impose a second span grammar: core intentionally ignores duplicate
    // count bytes and tolerates partial empty columns / saturated Z. Its loops
    // always consume source bytes, and push at most size_x*size_y*size_z voxels.
    // The allocation-free walk bounds repeated empty spans and counts exactly
    // the voxels core would push. Reject occupied-voxel overflow BEFORE parser
    // Vec growth; core still owns all table/span parse errors.
    let voxels = preflight_core_work(data, headers, body, tails, limbs, grids, cancelled)?;
    ensure!(voxels <= max_voxels, "VXL occupied voxel budget exceeded");
    check(cancelled)?;
    Ok((grids, allocation))
}

/// Mirror core input progress and count its pushes before entering the
/// non-cancellable parser. In particular: any negative start is empty,
/// offsets may read beyond body into the rest of the file, zero spans consume
/// bytes, skip/count saturate Z, missing terminal empty spans and dup bytes are
/// tolerated, and duplicate count values are ignored. No new span validity rule.
fn preflight_core_work(
    data: &[u8],
    headers: usize,
    body: usize,
    tails: usize,
    limbs: usize,
    grids: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<usize> {
    // Normal columns take <= grid steps. Allow substantial zero-span padding,
    // but not columns*file_size repeated scans of attacker-controlled bytes.
    let maximum = add(mul(grids, 16)?, data.len())?;
    let mut steps = 0usize;
    let mut voxels = 0usize;
    for i in 0..limbs {
        check(cancelled)?;
        let number = word(data, headers + i * 28 + 16)?;
        let tail = tails + number * 92;
        let columns = mul(data[tail + 88] as usize, data[tail + 89] as usize)?;
        let sz = data[tail + 90];
        let starts = add(body, word(data, tail)?)?;
        let ends = add(body, word(data, tail + 4)?)?;
        let spans = add(body, word(data, tail + 8)?)?;
        // Let core report truncated table/span errors, without parsing them in
        // advance under a subtly different definition of corruption.
        if add(starts, mul(columns, 4)?)? > data.len() || add(ends, mul(columns, 4)?)? > data.len()
        {
            return Ok(voxels);
        }
        for col in 0..columns {
            if col % 256 == 0 {
                check(cancelled)?;
            }
            let start = word(data, starts + col * 4)? as u32 as i32;
            if start < 0 {
                continue;
            }
            let mut at = add(spans, start as usize)?;
            let mut z = 0u8;
            while z < sz && at <= data.len().saturating_sub(3) {
                steps = add(steps, 1)?;
                ensure!(
                    steps <= maximum,
                    "VXL decoder work budget exceeded (repeated empty spans)"
                );
                if steps.is_multiple_of(256) {
                    check(cancelled)?;
                }
                let skip = data[at];
                let count = data[at + 1];
                z = z.saturating_add(skip);
                at += 2;
                if count == 0 {
                    at += 1;
                    continue;
                }
                let after = add(at, mul(count as usize, 2)?)?;
                if after > data.len() {
                    return Ok(voxels);
                }
                // Core clips saturated Z to the limb height, but still consumes
                // all color/normal pairs. Count pushes, not encoded count bytes.
                voxels = add(voxels, usize::from(count.min(sz.saturating_sub(z))))?;
                // Missing dup_count is legal to core; its remaining slice is empty.
                at = add(after, 1)?;
                z = z.saturating_add(count);
            }
        }
    }
    Ok(voxels)
}

fn preflight_hva(
    data: &[u8],
    vxl: &VxlFile,
    limits: PreviewLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<(usize, usize)> {
    let frames = word(data, 16)?;
    let sections = word(data, 20)?;
    ensure!(
        frames > 0 && frames <= limits.max_frames,
        "HVA frame count exceeds budget or is zero"
    );
    ensure!(
        sections == vxl.limbs.len() && sections <= MAX_LIMBS,
        "HVA / VXL section count mismatch"
    );
    let matrices = add(24, mul(sections, 16)?)?;
    let matrix_bytes = mul(mul(frames, sections)?, 48)?;
    let end = add(matrices, matrix_bytes)?;
    ensure!(end <= data.len(), "HVA truncated matrices");
    for at in (matrices..end).step_by(4) {
        if (at - matrices) % (48 * 128) == 0 {
            check(cancelled)?;
        }
        ensure!(float(data, at)?.is_finite(), "HVA matrix must be finite");
    }
    Ok((
        frames,
        add(matrix_bytes, mul(sections, size_of::<String>() + 48)?)?,
    ))
}
