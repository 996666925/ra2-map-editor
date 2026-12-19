//! GPU-independent, anchor-relative native pixel capture for frozen ART aircraft.
//!
//! The renderer owns the aircraft viewport transform. Each returned camera only
//! maps that preview basis to native pixels and then to a tight WebGPU viewport.
//! Use `pose` for BOTH passes, and composite each crop at its own absolute
//! body/shadow anchor plus crop.xy. Shadow planning is independent of visibility;
//! the caller still owns `model_shadows` admission.
//! Seed bounds retain a whole active part even when some instances are hidden.
//! Shadow seed boxes include empty primitive POSITIONs, but use the actual
//! renderer floor. If an empty-index sibling changes model_draw's all-mesh
//! floor, this deliberately follows the captured renderer rather than that floor.
use super::model3d::{ModelAircraftPose3d, ModelScene3d};
use super::model3d_game::GAME_MODEL_INSTANCES_MAX;
use anyhow::{Context, Result, ensure};
use glam::{Mat4, Vec3, Vec4};
use ra2_map_voxel::vxl_raster::{
    VxlRenderParams, body_draw_matrix, native_draw_bounds_from_extents,
};
use std::collections::{BTreeMap, HashSet};
use vera20k_core::assets::model_file::{
    MODEL_ANIMATION_KEYS_MAX, MODEL_INDICES_MAX, MODEL_NODES_MAX, MODEL_VERTICES_MAX, ModelPart,
    ModelPrimitive,
};

pub const NATIVE_CAPTURE_SIDE_MAX: u32 = 4096;
pub const NATIVE_CAPTURE_PIXELS_MAX: u64 = 16_000_000;
// Below 2^24, so integer crop edges remain exactly representable in f32.
const COORDINATE_MAX: f32 = 1.0e7;
const SAMPLE_WORK_MAX: usize = 32 << 20;
const CHUNK: usize = 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct ModelNativeCrop3d {
    /// [x, y, width, height], in native pixels relative to this pass's anchor.
    /// Left/top are floor(min), right/bottom are ceil(max), without padding.
    pub rect: [i32; 4],
    /// Native depth seed rectangle, relative to this pass's own anchor.
    /// Uses rest-part / posed-node boxes and the native x87 center/span + 8.
    /// For tight row y use `rect[1] - seed_rect[1] + y`, seed top
    /// `anchor_y + seed_rect[1]`, and seed height `seed_rect[3]`.
    pub seed_rect: [i32; 4],
    pub size: [u32; 2],
    /// Actual indexed native-camera depth extrema, before WebGPU conversion.
    /// Larger native Z is nearer and becomes smaller WebGPU depth.
    pub native_z: [f32; 2],
    /// Column-major camera for render::asset_preview3d_model::Frame3d.
    /// The aircraft viewport pose must still be applied once by the renderer.
    pub view_projection: [[f32; 4]; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelAircraftNativePlan3d {
    pub body: Option<ModelNativeCrop3d>,
    pub shadow: Option<ModelNativeCrop3d>,
    /// Supply this to the GPU for both passes: anchor zero, frame-zero floor.
    pub pose: ModelAircraftPose3d,
}

/// Plan a frozen frame from a Backend-decoded ART model, without a GPU.
///
/// Frames MUST match `game.parts` exactly; visibility MUST match game instances
/// (not raw default-scene instances). None is literal rest; Some(k) retains
/// core's frame_time(k) modulo semantics. Every visible named part uses its own
/// requested frame and body/turret/barrel viewport slot, as in the renderer.
/// Named Shadow takes precedence even if empty; otherwise Body supplies shadow
/// geometry, always at Some(0). Empty/zero-width/zero-height passes return None;
/// invalid inputs and crops over 4096 per side or 16,000,000 pixels are errors.
/// Cancellation is checked per primitive, during bounded vertex/key chunks,
/// and on either side of core's bounded, indivisible pose sampler.
pub fn plan_aircraft_native_capture(
    scene: &ModelScene3d,
    pose: ModelAircraftPose3d,
    game_frames: &[Option<u32>],
    visible: &[bool],
    shadows: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<ModelAircraftNativePlan3d> {
    check(cancelled)?;
    // Validate supplied fields before replacing the anchor and derived bottom.
    pose.matrices()?;
    preflight(scene, game_frames, visible, cancelled)?;
    let game = scene
        .game
        .as_ref()
        .context("Native capture needs ART metadata")?;
    let native_basis = body_draw_matrix(&VxlRenderParams::default());
    let screen_basis = Mat4::from_scale(Vec3::new(1., -1., 1.)) * native_basis;
    let mut capture_pose = ModelAircraftPose3d {
        ground_anchor: [0.; 2],
        shadow_bottom: 0.,
        ..pose
    };
    let aircraft = capture_pose.matrices()?;
    let mut sampler = Sampler {
        scene,
        matrices: BTreeMap::new(),
        work: 0,
        cancelled,
    };
    let mut body = Bounds::default();
    let mut body_seed = Bounds::default();
    let mut mesh_bounds = BTreeMap::new();
    let mut seed_vertices = 0usize;
    let to_voxels = Mat4::from_cols_array(&game.gltf_to_voxels);
    let screen_flip = Mat4::from_scale(Vec3::new(1., -1., 1.));
    for (slot, part) in game.parts.iter().enumerate() {
        let mut active = false;
        for index in part.instances.clone() {
            check(cancelled)?;
            let primitive = primitive(scene, index)?;
            if !visible[index] || primitive.indices.is_empty() {
                continue;
            }
            active = true;
            let matrix = aircraft.viewport[super::model3d::ModelGroundMatrices3d::slot(part.part)]
                * sampler.sample(slot, index, game_frames[slot])?;
            indexed_bounds(primitive, matrix, screen_basis, &mut body, cancelled)?;
        }
        if active {
            let camera =
                aircraft.native[super::model3d::ModelGroundMatrices3d::slot(part.part)] * to_voxels;
            if part.clip.is_some() && game_frames[slot].is_some() {
                // model_draw::request: posed nodes use whole-mesh LOCAL AABBs.
                let mut seen_nodes = HashSet::new();
                for index in part.instances.clone() {
                    check(cancelled)?;
                    let instance = &game.instances[index];
                    if seen_nodes.insert(instance.node)
                        && let Some(local) = seed_mesh_bounds(
                            scene,
                            instance.mesh,
                            &mut mesh_bounds,
                            &mut seed_vertices,
                            cancelled,
                        )?
                    {
                        let raw = sampler.raw(slot, index, game_frames[slot])?;
                        add_box(&mut body_seed, local, screen_flip * (camera * raw))?;
                    }
                }
            } else if let Some(rest) = part.rest_bounds {
                // Unposed parts use one tight RAW WORLD part AABB, not a
                // union of transformed node-local AABBs.
                add_box(&mut body_seed, rest, screen_flip * camera)?;
            }
        }
    }

    let mut shadow_seed = Bounds::default();
    let mut shadow = Bounds::default();
    if shadows {
        let source_slot = game
            .parts
            .iter()
            .position(|p| p.part == ModelPart::Shadow)
            .or_else(|| game.parts.iter().position(|p| p.part == ModelPart::Body))
            .context("Native capture needs a named Shadow or Body source")?;
        let source = &game.parts[source_slot];
        let mut sources = Vec::new();
        let mut bottom = f32::INFINITY;
        for index in source.instances.clone() {
            check(cancelled)?;
            let primitive = primitive(scene, index)?;
            if primitive.indices.is_empty() {
                continue;
            }
            let matrix = sampler.sample(source_slot, index, Some(0))?;
            // Match renderer drawable_bounds: ALL positions of a drawable primitive,
            // then the eight transformed local AABB corners. Unreferenced positions
            // affect the floor, but never the final indexed crop or depth bounds.
            let mut local = Bounds::default();
            for chunk in primitive.positions.chunks(CHUNK) {
                check(cancelled)?;
                for &position in chunk {
                    local.add(Vec3::from_array(position))?;
                }
            }
            ensure!(
                local.any,
                "Native shadow source has indices but no positions"
            );
            for corner in 0..8 {
                let point = Vec3::new(
                    if corner & 1 == 0 {
                        local.min.x
                    } else {
                        local.max.x
                    },
                    if corner & 2 == 0 {
                        local.min.y
                    } else {
                        local.max.y
                    },
                    if corner & 4 == 0 {
                        local.min.z
                    } else {
                        local.max.z
                    },
                );
                let voxel = matrix.transform_point3(point);
                validate_point(voxel)?;
                bottom = bottom.min(voxel.z);
            }
            sources.push((index, matrix));
        }
        if !sources.is_empty() {
            capture_pose.shadow_bottom = bottom;
            let aircraft = capture_pose.matrices()?;
            // Native shadow extents use full node-local mesh boxes, including
            // empty-index siblings, projected at the actual renderer floor.
            let mut seen_nodes = HashSet::new();
            for index in source.instances.clone() {
                check(cancelled)?;
                let instance = &game.instances[index];
                if seen_nodes.insert(instance.node)
                    && let Some(local) = seed_mesh_bounds(
                        scene,
                        instance.mesh,
                        &mut mesh_bounds,
                        &mut seed_vertices,
                        cancelled,
                    )?
                {
                    let raw = sampler.raw(source_slot, index, Some(0))?;
                    add_box(
                        &mut shadow_seed,
                        local,
                        screen_flip * (aircraft.shadow_projection_native * (to_voxels * raw)),
                    )?;
                }
            }
            for (index, matrix) in sources {
                check(cancelled)?;
                let model = aircraft.shadow_model_matrix(matrix.to_cols_array());
                indexed_bounds(
                    primitive(scene, index)?,
                    model,
                    screen_basis,
                    &mut shadow,
                    cancelled,
                )?;
            }
        }
    }
    let plan = ModelAircraftNativePlan3d {
        body: body.crop_with_seed(screen_basis, &body_seed)?,
        shadow: shadow.crop_with_seed(screen_basis, &shadow_seed)?,
        pose: capture_pose,
    };
    check(cancelled)?;
    Ok(plan)
}

fn primitive(scene: &ModelScene3d, index: usize) -> Result<&ModelPrimitive> {
    let instance = scene
        .game
        .as_ref()
        .and_then(|g| g.instances.get(index))
        .context("Native capture instance out of range")?;
    scene
        .model
        .meshes
        .get(instance.mesh)
        .and_then(|m| m.primitives.get(instance.primitive))
        .context("Native capture invalid mesh/primitive reference")
}

fn preflight(
    scene: &ModelScene3d,
    frames: &[Option<u32>],
    visible: &[bool],
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let game = scene
        .game
        .as_ref()
        .context("Native capture needs ART metadata")?;
    ensure!(
        frames.len() == game.parts.len(),
        "Native capture frame slots must exactly match ART parts"
    );
    ensure!(
        visible.len() == game.instances.len(),
        "Native capture visibility must exactly match ART instances"
    );
    ensure!(
        game.parts.len() <= MODEL_NODES_MAX && game.instances.len() <= GAME_MODEL_INSTANCES_MAX,
        "Native capture part/instance budget exceeded"
    );
    ensure!(
        scene.model.nodes.len() <= MODEL_NODES_MAX
            && scene.model.parents.len() == scene.model.nodes.len(),
        "Native capture node/parent table outside decoded budget"
    );
    super::model3d::validate_matrix(&game.gltf_to_voxels)?;
    let mut seen_parts = HashSet::new();
    let mut seen_clips = HashSet::new();
    let mut end = 0;
    let mut vertices = 0;
    let mut indices = 0;
    let mut keys = 0;
    let mut channels = 0;
    for part in &game.parts {
        check(cancelled)?;
        ensure!(
            seen_parts.insert(part.part),
            "Native capture duplicate named part"
        );
        ensure!(
            part.root_node < scene.model.nodes.len(),
            "Native capture invalid part root"
        );
        ensure!(
            part.instances.start == end
                && part.instances.end >= end
                && part.instances.end <= game.instances.len(),
            "Native capture inconsistent part instance range"
        );
        end = part.instances.end;
        if let Some(clip) = part.clip {
            let animation = scene
                .model
                .animations
                .get(clip)
                .context("Native capture invalid part clip")?;
            if seen_clips.insert(clip) {
                charge(
                    &mut channels,
                    animation.channels.len(),
                    MODEL_ANIMATION_KEYS_MAX,
                    "animation channels",
                )?;
                for channel in &animation.channels {
                    check(cancelled)?;
                    ensure!(
                        channel.node < scene.model.nodes.len()
                            && !channel.times.is_empty()
                            && channel.times.len() == channel.values.len(),
                        "Native capture invalid animation channel"
                    );
                    charge(
                        &mut keys,
                        channel.times.len(),
                        MODEL_ANIMATION_KEYS_MAX,
                        "animation keys",
                    )?;
                    for (key, (&time, value)) in
                        channel.times.iter().zip(&channel.values).enumerate()
                    {
                        if key.is_multiple_of(CHUNK) {
                            check(cancelled)?;
                        }
                        ensure!(
                            time.is_finite()
                                && (key == 0 || time >= channel.times[key - 1])
                                && value
                                    .iter()
                                    .all(|v| v.is_finite() && v.abs() <= COORDINATE_MAX),
                            "Native capture invalid animation key"
                        );
                    }
                }
            }
        }
        for index in part.instances.clone() {
            check(cancelled)?;
            let instance = &game.instances[index];
            ensure!(
                instance.part == part.part
                    && scene
                        .model
                        .nodes
                        .get(instance.node)
                        .is_some_and(|node| node.mesh == Some(instance.mesh)),
                "Native capture invalid named instance"
            );
            let primitive = primitive(scene, index)?;
            ensure!(
                primitive.indices.len().is_multiple_of(3),
                "Native capture indices must be triangles"
            );
            // Count instanced visits, not just unique meshes. Reject BEFORE any
            // position/index scan, including invisible and empty primitives.
            charge(
                &mut vertices,
                primitive.positions.len(),
                MODEL_VERTICES_MAX,
                "instanced positions",
            )?;
            charge(
                &mut indices,
                primitive.indices.len(),
                MODEL_INDICES_MAX,
                "instanced indices",
            )?;
            for chunk in primitive.indices.chunks(CHUNK) {
                check(cancelled)?;
                ensure!(
                    chunk
                        .iter()
                        .all(|&i| (i as usize) < primitive.positions.len()),
                    "Native capture vertex index out of range"
                );
            }
        }
    }
    ensure!(
        end == game.instances.len(),
        "Native capture uncovered instances"
    );
    Ok(())
}

struct Sampler<'a> {
    scene: &'a ModelScene3d,
    matrices: BTreeMap<(usize, usize, Option<u32>), (Mat4, Mat4)>,
    work: usize,
    cancelled: &'a dyn Fn() -> bool,
}
impl Sampler<'_> {
    fn sample(&mut self, slot: usize, index: usize, frame: Option<u32>) -> Result<Mat4> {
        check(self.cancelled)?;
        let game = self
            .scene
            .game
            .as_ref()
            .context("Native capture needs ART metadata")?;
        let instance = &game.instances[index];
        let key = (slot, instance.node, frame);
        if let Some(&matrix) = self.matrices.get(&key) {
            return Ok(matrix.0);
        }
        let mut depth = 0usize;
        let mut ancestor = Some(instance.node);
        while let Some(node) = ancestor {
            check(self.cancelled)?;
            ensure!(
                node < self.scene.model.nodes.len() && depth < self.scene.model.nodes.len(),
                "Native capture invalid/cyclic parent chain"
            );
            depth += 1;
            ancestor = self.scene.model.parents[node];
        }
        let channels = game.parts[slot]
            .clip
            .filter(|_| frame.is_some())
            .map_or(0, |clip| self.scene.model.animations[clip].channels.len());
        // Bound core's uninterruptible ancestor/channel walks before sampling.
        let work = depth
            .checked_mul(
                depth
                    .checked_add(channels)
                    .context("Native sample size overflow")?,
            )
            .context("Native sample size overflow")?;
        charge(&mut self.work, work, SAMPLE_WORK_MAX, "pose sampling work")?;
        let pose = self.scene.game_instance_pose(index, frame)?;
        check(self.cancelled)?;
        let matrix = Mat4::from_cols_array(&pose.local_to_voxel);
        self.matrices
            .insert(key, (matrix, Mat4::from_cols_array(&pose.raw_world)));
        Ok(matrix)
    }
    fn raw(&mut self, slot: usize, index: usize, frame: Option<u32>) -> Result<Mat4> {
        self.sample(slot, index, frame)?;
        Ok(self.matrices[&(
            slot,
            self.scene.game.as_ref().unwrap().instances[index].node,
            frame,
        )]
            .1)
    }
}

// Cache full mesh bounds with capped cancellable scans, not uninterruptible
// core mesh_bounds on unchecked geometry.
fn seed_mesh_bounds(
    scene: &ModelScene3d,
    mesh: usize,
    cache: &mut BTreeMap<usize, Option<vera20k_core::assets::model_file::ModelBounds>>,
    visits: &mut usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<vera20k_core::assets::model_file::ModelBounds>> {
    if let Some(bounds) = cache.get(&mesh) {
        return Ok(*bounds);
    }
    let data = scene
        .model
        .meshes
        .get(mesh)
        .context("Native seed invalid mesh")?;
    let mut bounds = Bounds::default();
    for primitive in &data.primitives {
        check(cancelled)?;
        charge(
            visits,
            primitive.positions.len().max(1),
            MODEL_VERTICES_MAX,
            "seed positions",
        )?;
        for chunk in primitive.positions.chunks(CHUNK) {
            check(cancelled)?;
            for &point in chunk {
                bounds.add(Vec3::from_array(point))?;
            }
        }
    }
    let result = bounds
        .any
        .then_some(vera20k_core::assets::model_file::ModelBounds {
            min: bounds.min.to_array(),
            max: bounds.max.to_array(),
        });
    cache.insert(mesh, result);
    Ok(result)
}

fn add_box(
    bounds: &mut Bounds,
    local: vera20k_core::assets::model_file::ModelBounds,
    matrix: Mat4,
) -> Result<()> {
    let min = Vec3::from_array(local.min);
    let max = Vec3::from_array(local.max);
    validate_point(min)?;
    validate_point(max)?;
    ensure!(min.cmple(max).all(), "Native seed inverted bounds");
    for corner in 0..8 {
        let point = Vec3::new(
            if corner & 1 == 0 { min.x } else { max.x },
            if corner & 2 == 0 { min.y } else { max.y },
            if corner & 4 == 0 { min.z } else { max.z },
        );
        bounds.add(matrix.transform_point3(point))?;
    }
    Ok(())
}

fn indexed_bounds(
    primitive: &ModelPrimitive,
    model: Mat4,
    screen_basis: Mat4,
    bounds: &mut Bounds,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    ensure!(model.is_finite(), "Native capture nonfinite model matrix");
    for chunk in primitive.indices.chunks(CHUNK) {
        check(cancelled)?;
        for &index in chunk {
            let position = Vec3::from_array(
                *primitive
                    .positions
                    .get(index as usize)
                    .context("Native capture vertex index out of range")?,
            );
            validate_point(position)?;
            let world = model.transform_point3(position);
            validate_point(world)?;
            bounds.add(screen_basis.transform_point3(world))?;
        }
    }
    Ok(())
}

#[derive(Default)]
struct Bounds {
    min: Vec3,
    max: Vec3,
    any: bool,
}
impl Bounds {
    fn add(&mut self, point: Vec3) -> Result<()> {
        validate_point(point)?;
        if self.any {
            self.min = self.min.min(point);
            self.max = self.max.max(point);
        } else {
            self.min = point;
            self.max = point;
            self.any = true;
        }
        Ok(())
    }
    #[cfg(test)]
    fn crop(self, screen_basis: Mat4) -> Result<Option<ModelNativeCrop3d>> {
        let seed = Bounds {
            min: self.min,
            max: self.max,
            any: self.any,
        };
        self.crop_with_seed(screen_basis, &seed)
    }
    fn crop_with_seed(
        self,
        screen_basis: Mat4,
        seed: &Bounds,
    ) -> Result<Option<ModelNativeCrop3d>> {
        if !self.any || self.min.x >= self.max.x || self.min.y >= self.max.y {
            return Ok(None);
        }
        let x = self.min.x.floor() as i32;
        let y = self.min.y.floor() as i32;
        let width = self.max.x.ceil() as i32 - x;
        let height = self.max.y.ceil() as i32 - y;
        let size = [width as u32, height as u32];
        ensure!(
            size.into_iter().all(|v| v <= NATIVE_CAPTURE_SIDE_MAX)
                && u64::from(size[0]) * u64::from(size[1]) <= NATIVE_CAPTURE_PIXELS_MAX,
            "Native capture crop exceeds 4096 side / 16M pixel budget"
        );
        // Keep real geometry inside WebGPU 0..1, with larger native Z nearer.
        // Extra depth room avoids endpoint clipping and makes planar shadows
        // invertible. Relative floor on span limits f32 cancellation far away.
        let min_z = f64::from(self.min.z);
        let max_z = f64::from(self.max.z);
        let span = (max_z - min_z)
            .max(1.)
            .max(min_z.abs().max(max_z.abs()) * 1.0e-4);
        let z_scale = -0.5 / span;
        let z_bias = 0.5 - (min_z + max_z) * 0.5 * z_scale;
        let clip = Mat4::from_cols(
            Vec4::new(2. / width as f32, 0., 0., 0.),
            Vec4::new(0., -2. / height as f32, 0., 0.),
            Vec4::new(0., 0., z_scale as f32, 0.),
            Vec4::new(
                -1. - 2. * x as f32 / width as f32,
                1. + 2. * y as f32 / height as f32,
                z_bias as f32,
                1.,
            ),
        ) * screen_basis;
        ensure!(
            clip.is_finite() && clip.determinant().is_finite() && clip.determinant() != 0.,
            "Native capture invalid view projection"
        );
        ensure!(seed.any, "Native capture missing depth seed bounds");
        let seed_rect =
            native_draw_bounds_from_extents([seed.min.x, seed.min.y], [seed.max.x, seed.max.y])
                .context("Native capture invalid depth seed rectangle")?;
        // Metadata only: no GPU allocation at seed dimensions. Integer math
        // must be safe and every captured pixel must belong to the seed page.
        ensure!(
            seed_rect[0] <= x
                && seed_rect[1] <= y
                && i64::from(seed_rect[0]) + i64::from(seed_rect[2])
                    >= i64::from(x) + i64::from(width)
                && i64::from(seed_rect[1]) + i64::from(seed_rect[3])
                    >= i64::from(y) + i64::from(height),
            "Native seed rectangle does not contain tight capture"
        );
        Ok(Some(ModelNativeCrop3d {
            rect: [x, y, width, height],
            seed_rect,
            size,
            native_z: [self.min.z, self.max.z],
            view_projection: clip.to_cols_array_2d(),
        }))
    }
}
fn validate_point(point: Vec3) -> Result<()> {
    ensure!(
        point.is_finite() && point.abs().max_element() <= COORDINATE_MAX,
        "Native capture coordinates outside finite safe domain (1e7)"
    );
    Ok(())
}
fn charge(used: &mut usize, amount: usize, limit: usize, label: &str) -> Result<()> {
    *used = used
        .checked_add(amount)
        .context("Native capture budget overflow")?;
    ensure!(*used <= limit, "Native capture {label} budget exceeded");
    Ok(())
}
fn check(cancelled: &dyn Fn() -> bool) -> Result<()> {
    ensure!(
        !cancelled(),
        ra2_map_i18n::tr!(model.native_capture_cancelled)
    );
    Ok(())
}

#[cfg(test)]
#[path = "model3d_native_tests.rs"]
mod tests;
