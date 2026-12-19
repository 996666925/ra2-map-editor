//! Child of preview::backend::scene3d_backend: shares VFS provenance and Budget.
//! Parent integration: #[path = "model3d_backend.rs"] mod model3d_backend;
use super::*;
use crate::preview::model3d;
use ra2_map_i18n::Message;
use serde_json::Value;
use vera20k_core::assets::{
    model_file::{self, Model, ModelBounds, ModelImage},
    picture_file::PictureHeader,
};

#[path = "model3d_game_backend.rs"]
mod game;
#[path = "model3d_sidecar.rs"]
mod sidecar;

use crate::preview::model3d_game_light as game_light;

#[cfg(test)]
#[path = "model3d_sidecar_test_support.rs"]
mod sidecar_test_support;

#[cfg(test)]
#[path = "model3d_tests.rs"]
mod tests;

fn raw_model_note() -> Message {
    deferred!(model.raw_gl_tf_coordinates_origin_game)
}

fn rest_pose_note() -> Message {
    deferred!(model.framing_bounds_cover_rest_pose_animated)
}

impl Backend {
    /// Worker-facing adapter. The raw payload remains shared with the GPU;
    /// generic parts provide labels and auxiliary framing, never voxel geometry.
    pub(in crate::preview) fn decode_model_scene3d(
        &mut self,
        selection: &model3d::ModelSelection3d,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Arc<scene3d::Scene3d>> {
        let payload = self.decode_model(selection, cancelled)?;
        wrap_model_scene3d(payload, self.limits, cancelled)
    }

    pub(in crate::preview) fn decode_model(
        &mut self,
        selection: &model3d::ModelSelection3d,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Arc<model3d::ModelScene3d>> {
        self.begin_model_request(cancelled)?;
        let mut budget = Budget {
            limit: self.limits.max_cached_bytes,
            used: 0,
        };
        let mut dependencies = Vec::new();
        self.decode_model_in_request(selection, &mut budget, &mut dependencies, cancelled)
    }

    fn begin_model_request(&mut self, cancelled: &dyn Fn() -> bool) -> Result<()> {
        check(cancelled)?;
        // Failed/cancelled requests can retain first-read snapshots. Reset once
        // per request, NEVER between ART/includes and its declared GLB.
        self.reopen_sources()?;
        check(cancelled)
    }

    fn decode_model_in_request(
        &mut self,
        selection: &model3d::ModelSelection3d,
        budget: &mut Budget,
        dependencies: &mut Vec<scene3d::Dependency3d>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Arc<model3d::ModelScene3d>> {
        check(cancelled)?;
        let name = selection.name.trim();
        validate_name(name)?;
        let (stem, extension) = name.rsplit_once('.').context("GLB filename required")?;
        ensure!(
            extension.eq_ignore_ascii_case("glb"),
            "GLB filename required"
        );
        let limits = self.limits;
        budget.charge(16384, tr!(model.budget_glb_scene_dependencies))?;
        let ((model, mut preflight), source) = self
            .scene3d_asset(
                name,
                true,
                budget,
                dependencies,
                cancelled,
                |bytes, budget| {
                    let preflight = preflight_glb(bytes, limits, budget, cancelled)?;
                    check(cancelled)?;
                    // Monolithic engine parser: cooperatively cancellable only on either side.
                    let model = Model::from_glb(bytes).context("locked core Model::from_glb")?;
                    check(cancelled)?;
                    validate_model(&model, cancelled)?;
                    Ok((model, preflight))
                },
            )?
            .context("missing GLB source")?;
        let (instances, rest_bounds) = instances(&model, limits, budget, cancelled)?;
        let clips = clips(&model, limits, budget, cancelled)?;
        let mut sidecars = model3d::ModelSidecars3d::default();
        if selection.load_sidecars {
            let picture_factory = self.picture_factory.clone();
            for (suffix, destination) in [
                ("texture", &mut sidecars.base_color),
                ("normals", &mut sidecars.normals),
                ("mask", &mut sidecars.mask),
            ] {
                // Match production find_picture: PNG wins if present; WebP only on absence.
                // A present corrupt/oversized winner errors instead of a hidden fallback.
                for extension in ["png", "webp"] {
                    let sidecar = format!("{stem}.{suffix}.{extension}");
                    let decoded = self.scene3d_asset(
                        &sidecar,
                        false,
                        budget,
                        dependencies,
                        cancelled,
                        |bytes, budget| {
                            sidecar::decode(
                                bytes,
                                limits,
                                budget,
                                picture_factory.as_deref(),
                                cancelled,
                            )
                        },
                    )?;
                    if let Some((image, source)) = decoded {
                        *destination = Some(model3d::ModelTexture3d {
                            name: sidecar,
                            source,
                            image: Arc::new(image),
                        });
                        break;
                    }
                }
            }
        }
        preflight.warnings.push(raw_model_note());
        if !clips.is_empty() {
            preflight.warnings.push(rest_pose_note());
        }
        check(cancelled)?;
        let dependencies = std::mem::take(dependencies)
            .into_iter()
            .map(|d| model3d::ModelDependency3d {
                name: d.name,
                source: d.source,
                bytes: d.bytes,
            })
            .collect();
        Ok(Arc::new(model3d::ModelScene3d {
            game: None,
            name: name.into(),
            source,
            model: Arc::new(model),
            instances,
            clips,
            rest_bounds,
            animation_bounds: None,
            sidecars,
            dependencies,
            warnings: preflight.warnings,
            memory_bytes: budget.used,
        }))
    }
}

/// The worker owns this freshly decoded Arc exclusively until publication.
fn wrap_model_scene3d(
    mut payload: Arc<model3d::ModelScene3d>,
    limits: PreviewLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<Arc<scene3d::Scene3d>> {
    check(cancelled)?;
    let mut budget = Budget {
        limit: limits.max_cached_bytes,
        used: payload.memory_bytes,
    };
    budget.charge(
        size_of::<scene3d::Scene3d>(),
        tr!(model.budget_glb_scene_metadata),
    )?;
    budget.charge(
        mul(
            payload.instances.len(),
            size_of::<scene3d::Part3d>() + size_of::<Matrix>(),
        )?,
        tr!(model.budget_glb_parts_rest_poses),
    )?;
    let primitive_count = payload
        .model
        .meshes
        .iter()
        .try_fold(0usize, |total, mesh| add(total, mesh.primitives.len()))?;
    budget.charge(
        add(
            mul(primitive_count, size_of::<Option<ModelBounds>>())?,
            mul(
                payload.model.meshes.len(),
                size_of::<Vec<Option<ModelBounds>>>(),
            )?,
        )?,
        tr!(model.budget_glb_primitive_bounds),
    )?;
    budget.charge(
        envelope_scratch_bytes(payload.model.nodes.len())?,
        tr!(model.budget_glb_hierarchy_envelope),
    )?;
    let string_bytes = add(
        add(payload.name.len(), payload.source.len())?,
        payload.dependencies.iter().try_fold(0usize, |total, d| {
            add(total, add(d.name.len(), d.source.len())?)
        })?,
    )?;
    budget.charge(
        add(
            string_bytes,
            mul(
                payload.dependencies.len(),
                size_of::<scene3d::Dependency3d>(),
            )?,
        )?,
        tr!(model.budget_glb_source_metadata),
    )?;
    // Charge owned storage independently of the worker's display language.
    let warning_bytes = payload.warnings.iter().try_fold(
        mul(payload.warnings.capacity(), size_of::<Message>())?,
        |total, warning| add(total, warning.heap_bytes()),
    )?;
    budget.charge(
        add(mul(warning_bytes, 2)?, 2048)?,
        tr!(model.budget_glb_warning_metadata),
    )?;
    let model = &payload.model;
    let mut primitive_bounds = Vec::with_capacity(model.meshes.len());
    let mut geometry_bytes = 0usize;
    for mesh in &model.meshes {
        let mut bounds = Vec::with_capacity(mesh.primitives.len());
        for primitive in &mesh.primitives {
            check(cancelled)?;
            let mut bound = None;
            if !primitive.indices.is_empty() {
                for (index, position) in primitive.positions.iter().enumerate() {
                    if index.is_multiple_of(1024) {
                        check(cancelled)?;
                    }
                    include(&mut bound, *position)?;
                }
            }
            bounds.push(bound);
            geometry_bytes = add(
                geometry_bytes,
                mul(primitive.positions.len(), size_of::<[f32; 3]>())?,
            )?;
            geometry_bytes = add(
                geometry_bytes,
                mul(primitive.indices.len(), size_of::<u32>())?,
            )?;
            if let Some(values) = &primitive.normals {
                geometry_bytes = add(geometry_bytes, mul(values.len(), size_of::<[f32; 3]>())?)?;
            }
            if let Some(values) = &primitive.uvs {
                geometry_bytes = add(geometry_bytes, mul(values.len(), size_of::<[f32; 2]>())?)?;
            }
            if let Some(values) = &primitive.colors {
                geometry_bytes = add(geometry_bytes, mul(values.len(), size_of::<[f32; 4]>())?)?;
            }
        }
        primitive_bounds.push(bounds);
    }
    let animated_clip_count = payload
        .clips
        .iter()
        .filter(|clip| {
            model
                .animations
                .get(clip.animation)
                .is_some_and(|animation| !animation.channels.is_empty())
        })
        .count();
    let envelope_work = mul(model.nodes.len(), animated_clip_count)?;
    ensure!(
        envelope_work <= limits.max_scan_entries,
        "GLB per-clip animation envelope hierarchy work exceeds preview limit"
    );
    admit_instance_clip_work(payload.instances.len(), payload.clips.len())?;
    budget.charge(
        mul(
            payload.instances.len(),
            size_of::<Vec<Option<ModelBounds>>>()
                .checked_add(mul(payload.clips.len(), size_of::<Option<ModelBounds>>())?)
                .context("GLB per-instance clip bounds size overflow")?,
        )?,
        tr!(model.budget_glb_clip_envelopes),
    )?;
    budget.charge(
        mul(payload.instances.len(), size_of::<Option<ModelBounds>>())?,
        tr!(model.budget_glb_instance_bounds),
    )?;
    let mut instance_clip_bounds = Vec::with_capacity(payload.instances.len());
    for _ in &payload.instances {
        check(cancelled)?;
        instance_clip_bounds.push(Vec::with_capacity(payload.clips.len()));
    }
    let mut instance_union_bounds = vec![None; payload.instances.len()];
    if payload.clips.is_empty() {
        for (index, instance) in payload.instances.iter().enumerate() {
            check(cancelled)?;
            if let Some(local) = primitive_bounds[instance.mesh][instance.primitive] {
                instance_union_bounds[index] =
                    Some(transformed_bounds(instance.rest_world, local)?);
            }
        }
    } else {
        for clip in &payload.clips {
            check(cancelled)?;
            let animation = model
                .animations
                .get(clip.animation)
                .context("GLB clip animation index outside model")?;
            let envelopes = if animation.channels.is_empty() {
                None
            } else {
                Some(node_envelopes_for_animation(
                    model,
                    clip.animation,
                    cancelled,
                )?)
            };
            for (index, instance) in payload.instances.iter().enumerate() {
                check(cancelled)?;
                let local = primitive_bounds[instance.mesh][instance.primitive];
                let world = local
                    .map(|local| {
                        if let Some(envelopes) = &envelopes {
                            envelopes[instance.node].bounds(local)
                        } else {
                            transformed_bounds(instance.rest_world, local)
                        }
                    })
                    .transpose()?;
                if let Some(bounds) = world {
                    instance_union_bounds[index] = Some(
                        instance_union_bounds[index]
                            .map_or(bounds, |old: ModelBounds| union_model_bounds(old, bounds)),
                    );
                }
                instance_clip_bounds[index].push(world);
            }
        }
    }
    let mut parts = Vec::with_capacity(payload.instances.len());
    let mut animation_bounds = None;
    for (index, instance) in payload.instances.iter().enumerate() {
        check(cancelled)?;
        let node = &model.nodes[instance.node];
        let base = node
            .name
            .as_deref()
            .or(model.meshes[instance.mesh].name.as_deref())
            .unwrap_or("node");
        budget.charge(add(base.len(), 96)?, tr!(model.budget_glb_part_name))?;
        let name = format!(
            "{base} [{}:{}:{}]",
            instance.node, instance.mesh, instance.primitive
        );
        let local = primitive_bounds[instance.mesh][instance.primitive];
        let world = instance_union_bounds[index];
        if let Some(world) = world {
            include(&mut animation_bounds, world.min)?;
            include(&mut animation_bounds, world.max)?;
        }
        // Part bounds remain RAW primitive local coordinates. The UI applies
        // instance_world_matrix then exactly one (z,x,y) root permutation.
        parts.push(scene3d::Part3d {
            role: scene3d::PartRole3d::Body,
            name,
            vertices: Vec::new(),
            indices: Vec::new(),
            poses: vec![zup_world_matrix(&instance.rest_world)],
            bounds: local.map(|b| (b.min, b.max)),
            animation_bounds: world.map(|b| (zup_point(b.min), zup_point(b.max))),
            normals_mode: 0,
        });
    }
    let frame_count = payload
        .clips
        .iter()
        .map(|clip| clip.frame_times.len())
        .max()
        .unwrap_or(1)
        .max(1);
    let payload_mut =
        Arc::get_mut(&mut payload).context("GLB wrapper requires exclusive unpublished payload")?;
    for (instance, bounds) in payload_mut.instances.iter_mut().zip(instance_clip_bounds) {
        instance.animation_bounds = bounds;
    }
    payload_mut.animation_bounds = animation_bounds;
    let replaced = [rest_pose_note(), raw_model_note()];
    payload_mut
        .warnings
        .retain(|warning| !replaced.contains(warning));
    payload_mut
        .warnings
        .push(deferred!(model.raw_glb_origin_units_inspection_uses));
    if animated_clip_count > 0 {
        payload_mut
            .warnings
            .push(deferred!(model.animation_framing_uses_conservative_per));
    }
    payload_mut.memory_bytes = budget.used;
    check(cancelled)?;
    Ok(Arc::new(scene3d::Scene3d {
        name: payload.name.clone(),
        source: payload.source.clone(),
        palette_name: String::new(),
        palette_source: String::new(),
        palette: [[0; 4]; 256],
        vpl: Vec::new(),
        parts,
        frame_count,
        voxel_count: 0,
        geometry_bytes,
        dependencies: payload
            .dependencies
            .iter()
            .map(|d| scene3d::Dependency3d {
                name: d.name.clone(),
                source: d.source.clone(),
                bytes: d.bytes,
            })
            .collect(),
        warnings: payload.warnings.clone(),
        model: Some(payload),
    }))
}

// Separate from hierarchy traversal and the byte ledger: many primitives on
// few nodes (including empty clips) otherwise evade nodes * animated_clips.
// One million stored/visited entries is also about 28 MiB of bound payload on
// 64-bit builds. The tighter request byte budget still wins independently.
const MAX_INSTANCE_CLIP_ENVELOPES: usize = 1 << 20;

fn admit_instance_clip_work(instances: usize, clips: usize) -> Result<()> {
    ensure!(
        mul(instances, clips.max(1))? <= MAX_INSTANCE_CLIP_ENVELOPES,
        "GLB instance/clip envelope entry work exceeds preview limit"
    );
    Ok(())
}

fn zup_point(point: [f32; 3]) -> [f32; 3] {
    [point[2], point[0], point[1]]
}

/// P * rawWorld: raw local coordinates stay raw; this is NOT conjugation.
/// GLB rendering samples the payload instead; these poses are auxiliary only.
fn zup_world_matrix(raw: &[f32; 16]) -> Matrix {
    let axes = [2, 0, 1, 3];
    std::array::from_fn(|column| std::array::from_fn(|row| raw[column * 4 + axes[row]]))
}
fn corners(bounds: ModelBounds) -> impl Iterator<Item = [f32; 3]> {
    (0..8).map(move |corner| {
        std::array::from_fn(|axis| {
            if corner & (1 << axis) == 0 {
                bounds.min[axis]
            } else {
                bounds.max[axis]
            }
        })
    })
}
fn norm3(value: [f32; 3]) -> f64 {
    value
        .into_iter()
        .map(|v| f64::from(v).powi(2))
        .sum::<f64>()
        .sqrt()
}
fn bound_radius(bounds: ModelBounds) -> f64 {
    corners(bounds).map(norm3).fold(0.0, f64::max)
}

fn transformed_bounds(matrix: [f32; 16], local: ModelBounds) -> Result<ModelBounds> {
    let mut world = None;
    for corner in corners(local) {
        include(&mut world, model_file::transform_point(&matrix, corner))?;
    }
    world.context("GLB primitive has no transformed bounds")
}

fn union_model_bounds(mut left: ModelBounds, right: ModelBounds) -> ModelBounds {
    for axis in 0..3 {
        left.min[axis] = left.min[axis].min(right.min[axis]);
        left.max[axis] = left.max[axis].max(right.max[axis]);
    }
    left
}

// A 3x3 f32 dot product needs an absolute as well as relative error term.
// Subnormal rounding can be magnified by later ancestors; a relative-only
// bound incorrectly treats those rounded coefficients as zero-sized errors.
const F32_AFFINE_ABS_ERROR: f64 = 32.0 * f32::from_bits(1) as f64;

#[derive(Clone, Copy)]
struct NodeEnvelope {
    // Scalar world-origin bound retained for roundoff and the legacy oracle.
    translation: f64,
    linear: f64,
    origin_min: [f64; 3],
    origin_max: [f64; 3],
    // Full rest matrix; its linear part stays exact when only translations
    // animate. None means some ancestor/local rotation or scale can vary.
    basis: Option<[f32; 16]>,
    fixed: bool,
}

impl NodeEnvelope {
    fn identity() -> Self {
        Self {
            translation: 0.,
            linear: 1.,
            origin_min: [0.; 3],
            origin_max: [0.; 3],
            basis: Some(model_file::Trs::default().matrix()),
            fixed: true,
        }
    }

    fn bounds(self, local: ModelBounds) -> Result<ModelBounds> {
        if self.fixed {
            return transformed_bounds(
                self.basis.context("Missing fixed GLB envelope basis")?,
                local,
            );
        }
        let radius = self.linear * bound_radius(local);
        let mut min = self.origin_min;
        let mut max = self.origin_max;
        if let Some(basis) = self.basis {
            // Translation-only motion preserves every linear coefficient:
            // don't turn a thin/sheared/static primitive into a global sphere.
            for row in 0..3 {
                for column in 0..3 {
                    let a = f64::from(basis[column * 4 + row]) * f64::from(local.min[column]);
                    let b = f64::from(basis[column * 4 + row]) * f64::from(local.max[column]);
                    min[row] += a.min(b);
                    max[row] += a.max(b);
                }
            }
        } else {
            // Any rotation between keys is enclosed, including non-unit
            // literal endpoints; the sphere is centered on the actual pivot.
            for row in 0..3 {
                min[row] -= radius;
                max[row] += radius;
            }
        }
        let pad = (self.translation + radius) * 0.001 + 1.0e-5;
        for row in 0..3 {
            min[row] -= pad;
            max[row] += pad;
        }
        ensure!(
            min.into_iter()
                .chain(max)
                .all(|v| v.is_finite() && v.abs() <= 1.0e7),
            "GLB conservative animation envelope exceeds finite preview range (1e7)"
        );
        Ok(ModelBounds {
            min: min.map(|v| v as f32),
            max: max.map(|v| v as f32),
        })
    }
}

#[derive(Clone, Copy)]
struct LocalEnvelope {
    translation: f64,
    translation_min: [f64; 3],
    translation_max: [f64; 3],
    scale: f64,
    rotation: f64,
    animated: bool,
    moving_linear: bool,
}

fn envelope_scratch_bytes(nodes: usize) -> Result<usize> {
    // Account for local extrema, optional memoized worlds, traversal stack,
    // and the returned vector simultaneously; do not rely on Vec reuse.
    mul(
        nodes,
        size_of::<LocalEnvelope>()
            + size_of::<Option<NodeEnvelope>>()
            + size_of::<NodeEnvelope>()
            + size_of::<usize>(),
    )
}

/// Operator norm of the locked core's unnormalised quaternion matrix:
/// eigenvalue 1 along v; perpendicular singular value
/// sqrt((1 - 2 |v|^2)^2 + 4 w^2 |v|^2). Unit interpolants have gain 1.
/// Core holds original (possibly non-unit) STEP/endpoint values verbatim.
fn quaternion_gain(q: [f32; 4]) -> f64 {
    let v2 = q[..3].iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
    (1.0 - 2.0 * v2)
        .hypot(2.0 * f64::from(q[3]) * v2.sqrt())
        .max(1.0)
}

#[cfg(test)]
fn node_envelopes(model: &Model, cancelled: &dyn Fn() -> bool) -> Result<Vec<NodeEnvelope>> {
    node_envelopes_for_clips(model, &|_| true, cancelled)
}

fn node_envelopes_for_clips(
    model: &Model,
    enabled: &dyn Fn(usize) -> bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<NodeEnvelope>> {
    node_envelopes_for_animations(
        model,
        model
            .animations
            .iter()
            .enumerate()
            .filter(|(index, _)| enabled(*index)),
        cancelled,
    )
}

fn node_envelopes_for_animation(
    model: &Model,
    animation: usize,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<NodeEnvelope>> {
    let animation_data = model
        .animations
        .get(animation)
        .context("GLB envelope animation index outside model")?;
    node_envelopes_for_animations(
        model,
        std::iter::once((animation, animation_data)),
        cancelled,
    )
}

fn node_envelopes_for_animations<'a>(
    model: &Model,
    animations: impl IntoIterator<Item = (usize, &'a model_file::ModelAnimation)>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<NodeEnvelope>> {
    use model_file::{AnimationPath, NodeTransform};
    let mut extrema = Vec::with_capacity(model.nodes.len());
    for node in &model.nodes {
        check(cancelled)?;
        let (translation, scale, rotation) = match node.transform {
            NodeTransform::Trs(trs) => (
                trs.translation,
                trs.scale
                    .into_iter()
                    .map(|s| f64::from(s).abs())
                    .fold(0.0, f64::max),
                quaternion_gain(trs.rotation),
            ),
            NodeTransform::Matrix(matrix) => {
                let column = (0..3)
                    .map(|c| {
                        (0..3)
                            .map(|r| f64::from(matrix[c * 4 + r]).abs())
                            .sum::<f64>()
                    })
                    .fold(0.0, f64::max);
                let row = (0..3)
                    .map(|r| {
                        (0..3)
                            .map(|c| f64::from(matrix[c * 4 + r]).abs())
                            .sum::<f64>()
                    })
                    .fold(0.0, f64::max);
                (
                    [matrix[12], matrix[13], matrix[14]],
                    (column * row).sqrt(),
                    1.,
                )
            }
        };
        extrema.push(LocalEnvelope {
            translation: norm3(translation),
            translation_min: translation.map(f64::from),
            translation_max: translation.map(f64::from),
            scale,
            rotation,
            animated: false,
            moving_linear: false,
        });
    }
    for (_clip, animation) in animations {
        check(cancelled)?;
        for channel in &animation.channels {
            check(cancelled)?;
            // Matches core sample_node: animation cannot replace matrix nodes.
            if matches!(
                model.nodes[channel.node].transform,
                NodeTransform::Matrix(_)
            ) {
                continue;
            }
            let extrema = &mut extrema[channel.node];
            extrema.animated = true;
            extrema.moving_linear |= !matches!(channel.path, AnimationPath::Translation);
            for (index, value) in channel.values.iter().enumerate() {
                if index.is_multiple_of(1024) {
                    check(cancelled)?;
                }
                match channel.path {
                    AnimationPath::Translation => {
                        extrema.translation = extrema
                            .translation
                            .max(norm3([value[0], value[1], value[2]]));
                        for (axis, value) in value[..3].iter().enumerate() {
                            extrema.translation_min[axis] =
                                extrema.translation_min[axis].min(f64::from(*value));
                            extrema.translation_max[axis] =
                                extrema.translation_max[axis].max(f64::from(*value));
                        }
                    }
                    AnimationPath::Scale => {
                        extrema.scale = extrema.scale.max(
                            value[..3]
                                .iter()
                                .map(|s| f64::from(*s).abs())
                                .fold(0.0, f64::max),
                        )
                    }
                    AnimationPath::Rotation => {
                        extrema.rotation = extrema.rotation.max(quaternion_gain(*value))
                    }
                }
            }
        }
    }
    let mut world = vec![None; model.nodes.len()];
    let mut chain = Vec::with_capacity(model.nodes.len());
    // Compute full parent chains, including ancestors outside the scene roots,
    // just like Model::world_matrix_at. Each node is evaluated once.
    for node in 0..model.nodes.len() {
        check(cancelled)?;
        let mut at = Some(node);
        while let Some(index) = at {
            if world[index].is_some() {
                break;
            }
            ensure!(
                chain.len() < model.nodes.len(),
                "GLB cyclic envelope hierarchy"
            );
            chain.push(index);
            at = model.parents[index];
        }
        while let Some(index) = chain.pop() {
            let parent: NodeEnvelope = model.parents[index]
                .and_then(|p| world[p])
                .unwrap_or_else(NodeEnvelope::identity);
            let mut local = extrema[index];
            let pad = 1.0 + 8.0 * f64::from(f32::EPSILON);
            let mut translation_radius = local.translation;
            if local.animated && local.translation > 0. {
                // Enclose local interpolation before a potentially large
                // parent matrix amplifies its f32 roundoff.
                let error = local.translation * (pad - 1.) + F32_AFFINE_ABS_ERROR;
                translation_radius += 3.0_f64.sqrt() * error;
                for axis in 0..3 {
                    local.translation_min[axis] -= error;
                    local.translation_max[axis] += error;
                }
            }
            let fixed = parent.fixed && !local.animated;
            let basis = if !local.moving_linear {
                parent.basis.map(|parent| {
                    model_file::mul_matrix(&parent, &model.nodes[index].transform.matrix())
                })
            } else {
                None
            };
            let mut origin_min = parent.origin_min;
            let mut origin_max = parent.origin_max;
            if fixed {
                let basis = basis.context("Missing fixed GLB hierarchy basis")?;
                for row in 0..3 {
                    origin_min[row] = f64::from(basis[12 + row]);
                    origin_max[row] = origin_min[row];
                }
            } else if let Some(basis) = parent.basis {
                for row in 0..3 {
                    for column in 0..3 {
                        let a = f64::from(basis[column * 4 + row]) * local.translation_min[column];
                        let b = f64::from(basis[column * 4 + row]) * local.translation_max[column];
                        origin_min[row] += a.min(b);
                        origin_max[row] += a.max(b);
                    }
                }
            } else {
                let radius = parent.linear * translation_radius;
                for row in 0..3 {
                    origin_min[row] -= radius;
                    origin_max[row] += radius;
                }
            }
            let translation = (parent.translation + parent.linear * translation_radius) * pad;
            if !fixed {
                // Covers interpolation and f32 composition, even when large
                // opposite translations cancel to a small world coordinate.
                let error = translation * 8.0 * f64::from(f32::EPSILON) + 1.0e-7;
                for row in 0..3 {
                    origin_min[row] -= error;
                    origin_max[row] += error;
                }
            }
            let envelope = NodeEnvelope {
                translation,
                // Account separately for local TRS construction and the
                // world-matrix product. Absolute error must survive into the
                // next level even if the ideal product is subnormal.
                linear: (parent.linear
                    * (local.scale * local.rotation * pad + F32_AFFINE_ABS_ERROR))
                    * pad
                    + F32_AFFINE_ABS_ERROR,
                origin_min,
                origin_max,
                basis,
                fixed,
            };
            ensure!(
                envelope.translation.is_finite()
                    && envelope.linear.is_finite()
                    && origin_min.into_iter().chain(origin_max).all(f64::is_finite),
                "GLB conservative animation envelope hierarchy overflow"
            );
            world[index] = Some(envelope);
        }
    }
    Ok(world
        .into_iter()
        .map(|e| e.expect("all nodes visited"))
        .collect())
}

struct Preflight {
    warnings: Vec<Message>,
}
fn array<'a>(value: &'a Value, field: &str) -> Result<&'a [Value]> {
    match value.get(field) {
        None => Ok(&[]),
        Some(Value::Array(values)) => Ok(values),
        _ => anyhow::bail!("GLB {field} must be an array"),
    }
}
fn integer(value: &Value) -> Result<usize> {
    usize::try_from(value.as_u64().context("GLB unsigned integer required")?)
        .context("GLB integer exceeds usize")
}
fn field(value: &Value, key: &str) -> Result<usize> {
    integer(
        value
            .get(key)
            .with_context(|| format!("GLB missing {key}"))?,
    )
}
fn optional(value: &Value, key: &str, default: usize) -> Result<usize> {
    value.get(key).map(integer).unwrap_or(Ok(default))
}
fn chunks(bytes: &[u8]) -> Result<(&[u8], &[u8])> {
    ensure!(
        word(bytes, 0)? == 0x46546c67 && word(bytes, 4)? == 2,
        "GLB v2 header required"
    );
    let length = word(bytes, 8)?;
    // Deliberately stricter than core's trailing-byte acceptance.
    ensure!(
        length == bytes.len() && length >= 12,
        "GLB declared length mismatch"
    );
    let mut at = 12;
    let mut json = None;
    let mut bin: &[u8] = &[];
    while at < length {
        let size = word(bytes, at)?;
        let kind = word(bytes, add(at, 4)?)?;
        let start = add(at, 8)?;
        let end = add(start, size)?;
        let data = bytes.get(start..end).context("GLB truncated chunk")?;
        // Use exactly core's first JSON and first nonempty BIN selection.
        match (kind, json.is_some()) {
            (0x4e4f534a, false) => json = Some(data),
            (0x004e4942, true) if bin.is_empty() => bin = data,
            (_, false) => anyhow::bail!("GLB first chunk must be JSON"),
            _ => {}
        }
        at = end;
    }
    Ok((json.context("GLB missing JSON")?, bin))
}
fn accessor_count(accessors: &[Value], index: usize) -> Result<usize> {
    field(
        accessors
            .get(index)
            .context("GLB accessor index out of range")?,
        "count",
    )
}
fn preflight_glb(
    bytes: &[u8],
    limits: PreviewLimits,
    budget: &mut Budget,
    cancelled: &dyn Fn() -> bool,
) -> Result<Preflight> {
    check(cancelled)?;
    ensure!(
        bytes.len() <= model_file::MODEL_BYTES_MAX,
        "GLB exceeds core file limit"
    );
    let (json, bin) = chunks(bytes)?;
    // Value is dropped before core's typed document is created. Reserve both
    // possible JSON representations conservatively before either allocation.
    budget.charge(mul(json.len(), 96)?, tr!(model.budget_glb_json_storage))?;
    let doc: Value = serde_json::from_slice(json).context("GLB preflight JSON")?;
    let mut result = Preflight {
        warnings: Vec::new(),
    };
    for required in array(&doc, "extensionsRequired")? {
        ensure!(
            required.as_str() == Some("KHR_mesh_quantization"),
            "GLB required extension unsupported: {required}"
        );
    }
    for used in array(&doc, "extensionsUsed")? {
        if used.as_str() != Some("KHR_mesh_quantization") {
            result.warnings.push(deferred!(
                model.optional_extension_used_not_retained_locked,
                used = used
            ));
        }
    }
    ensure!(array(&doc, "skins")?.is_empty(), "GLB skins unsupported");
    for key in [
        "nodes",
        "meshes",
        "materials",
        "images",
        "textures",
        "accessors",
        "bufferViews",
        "buffers",
        "animations",
        "scenes",
    ] {
        ensure!(
            array(&doc, key)?.len() <= limits.max_scan_entries,
            "GLB {key} count exceeds metadata limit"
        );
    }
    let nodes = array(&doc, "nodes")?;
    ensure!(
        nodes.len() <= model_file::MODEL_NODES_MAX,
        "GLB node limit exceeded"
    );
    for node in nodes {
        ensure!(node.get("skin").is_none(), "GLB node skins unsupported");
    }
    for (index, buffer) in array(&doc, "buffers")?.iter().enumerate() {
        ensure!(
            buffer.get("uri").is_none(),
            "GLB external/data URI buffers unsupported"
        );
        ensure!(
            index == 0,
            "GLB multiple buffers unsupported by locked core"
        );
        ensure!(
            field(buffer, "byteLength")? <= bin.len(),
            "GLB buffer exceeds BIN chunk"
        );
    }
    let accessors = array(&doc, "accessors")?;
    for accessor in accessors {
        check(cancelled)?;
        ensure!(
            accessor.get("sparse").is_none(),
            "GLB sparse accessors unsupported"
        );
        let count = field(accessor, "count")?;
        ensure!(
            count <= model_file::MODEL_INDICES_MAX,
            "GLB accessor element limit exceeded"
        );
        let components = match accessor.get("type").and_then(Value::as_str) {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            _ => anyhow::bail!("GLB accessor type unsupported"),
        };
        mul(mul(count, components)?, 4)?;
    }
    let mut vertices = 0;
    let mut indices = 0;
    let mut primitives = 0;
    for mesh in array(&doc, "meshes")? {
        for primitive in array(mesh, "primitives")? {
            check(cancelled)?;
            primitives = add(primitives, 1)?;
            ensure!(
                primitives <= limits.max_scan_entries,
                "GLB primitive count exceeds metadata limit"
            );
            ensure!(
                array(primitive, "targets")?.is_empty(),
                "GLB morph targets unsupported"
            );
            ensure!(
                optional(primitive, "mode", 4)? == 4,
                "GLB only triangle primitives supported"
            );
            ensure!(
                primitive
                    .pointer("/extensions/KHR_draco_mesh_compression")
                    .is_none(),
                "GLB Draco unsupported"
            );
            let attrs = primitive
                .get("attributes")
                .context("GLB missing attributes")?;
            let count = accessor_count(accessors, field(attrs, "POSITION")?)?;
            vertices = add(vertices, count)?;
            ensure!(
                vertices <= model_file::MODEL_VERTICES_MAX,
                "GLB cumulative vertex limit exceeded"
            );
            for attr in ["POSITION", "NORMAL", "TEXCOORD_0", "COLOR_0"] {
                if let Some(index) = attrs.get(attr) {
                    // Charge every use, even aliases and invalid unequal attribute counts.
                    budget.charge(
                        mul(accessor_count(accessors, integer(index)?)?, 64)?,
                        tr!(model.budget_glb_attribute_conversion),
                    )?;
                }
            }
            let count = match primitive.get("indices") {
                Some(index) => accessor_count(accessors, integer(index)?)?,
                None => count,
            };
            indices = add(indices, count)?;
            ensure!(
                indices <= model_file::MODEL_INDICES_MAX,
                "GLB cumulative index limit exceeded"
            );
            budget.charge(mul(count, 8)?, tr!(model.budget_glb_index_conversion))?;
        }
    }
    budget.charge(
        mul(add(nodes.len(), primitives)?, 512)?,
        tr!(model.budget_glb_node_mesh),
    )?;
    let mut keys = 0;
    for animation in array(&doc, "animations")? {
        let samplers = array(animation, "samplers")?;
        for channel in array(animation, "channels")? {
            check(cancelled)?;
            let target = channel
                .get("target")
                .context("GLB missing animation target")?;
            ensure!(
                target.get("path").and_then(Value::as_str) != Some("weights"),
                "GLB morph animation unsupported"
            );
            if target.get("node").is_none() {
                continue;
            }
            let sampler = samplers
                .get(field(channel, "sampler")?)
                .context("GLB sampler index out of range")?;
            ensure!(
                matches!(
                    sampler.get("interpolation").and_then(Value::as_str),
                    None | Some("LINEAR") | Some("STEP")
                ),
                "GLB animation interpolation unsupported"
            );
            let count = accessor_count(accessors, field(sampler, "input")?)?;
            let output = accessor_count(accessors, field(sampler, "output")?)?;
            ensure!(count <= limits.max_frames, "GLB clip frame limit exceeded");
            keys = add(keys, count)?;
            ensure!(
                keys <= model_file::MODEL_ANIMATION_KEYS_MAX,
                "GLB cumulative animation key limit exceeded"
            );
            budget.charge(
                add(mul(count, 32)?, mul(output, 64)?)?,
                tr!(model.budget_glb_animation_decode),
            )?;
        }
    }
    let views = array(&doc, "bufferViews")?;
    for view in views {
        ensure!(
            view.pointer("/extensions/EXT_meshopt_compression")
                .is_none(),
            "GLB meshopt unsupported"
        );
    }
    // Core decodes these in document order and keeps only each first frame.
    // Reserve earlier results beside the next image's decoder peak. The JSON
    // and geometry charges above also cover their allocations in the core call.
    let mut embedded_pixels = 0;
    for image in array(&doc, "images")? {
        check(cancelled)?;
        ensure!(
            image.get("uri").is_none(),
            "GLB external/data URI images unsupported"
        );
        let view = views
            .get(field(image, "bufferView")?)
            .context("GLB image view out of range")?;
        ensure!(
            optional(view, "buffer", 0)? == 0,
            "GLB image buffer unsupported"
        );
        let start = optional(view, "byteOffset", 0)?;
        let end = add(start, field(view, "byteLength")?)?;
        let data = bin.get(start..end).context("GLB image view outside BIN")?;
        ensure!(
            data.starts_with(b"\x89PNG\r\n\x1a\n"),
            "GLB embedded images must be PNG (no JPEG/KTX2)"
        );
        let picture = preflight_picture(data, limits, &mut embedded_pixels, budget, cancelled)?;
        budget.charge(picture.rgba_bytes, tr!(model.budget_glb_embedded_pixels))?;
    }
    check(cancelled)?;
    Ok(result)
}

fn be_word(bytes: &[u8], at: usize) -> Result<usize> {
    let data: [u8; 4] = bytes
        .get(at..add(at, 4)?)
        .context("GLB PNG truncated header")?
        .try_into()?;
    Ok(u32::from_be_bytes(data) as usize)
}
struct PngPreflight {
    header: PictureHeader,
    animated: bool,
    metadata_bytes: usize,
}

// Inspect PNG before calling the codec's header reader: compressed ancillary
// metadata can otherwise inflate independently of the canvas dimensions.
fn png_header(bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<PngPreflight> {
    ensure!(bytes.get(12..16) == Some(b"IHDR"), "GLB PNG missing IHDR");
    let width = be_word(bytes, 16)?;
    let height = be_word(bytes, 20)?;
    let mut at = 8;
    let mut frames = None;
    let mut animated = false;
    let mut metadata_bytes = 0;
    while at < bytes.len() {
        check(cancelled)?;
        let size = be_word(bytes, at)?;
        let start = add(at, 8)?;
        let end = add(start, size)?;
        let kind = bytes
            .get(add(at, 4)?..start)
            .context("GLB PNG truncated chunk")?;
        let data = bytes
            .get(start..end)
            .context("GLB PNG chunk outside file")?;
        ensure!(
            !matches!(kind, b"iCCP" | b"zTXt" | b"iTXt"),
            "GLB PNG compressed/text metadata unsupported in bounded preview"
        );
        if kind == b"acTL" {
            ensure!(
                frames.is_none() && size == 8,
                "GLB PNG invalid animation control"
            );
            frames = Some(be_word(data, 0)?);
        }
        animated |= matches!(kind, b"acTL" | b"fcTL" | b"fdAT");
        if matches!(kind, b"tEXt" | b"eXIf") {
            // Raw chunk capacity/growth, retained Latin-1 strings or EXIF
            // copy, and per-chunk text records (even for tiny payloads).
            metadata_bytes = add(metadata_bytes, add(mul(size, 8)?, 256)?)?;
        }
        at = add(end, 4)?;
        ensure!(at <= bytes.len(), "GLB PNG truncated CRC");
        if kind == b"IEND" {
            break;
        }
    }
    Ok(PngPreflight {
        header: PictureHeader {
            width: width as u32,
            height: height as u32,
            frames: frames.unwrap_or(1) as u32,
        },
        animated,
        metadata_bytes,
    })
}

struct AdmittedPicture {
    header: PictureHeader,
    rgba_bytes: usize,
}

fn preflight_picture(
    bytes: &[u8],
    limits: PreviewLimits,
    pixels: &mut usize,
    budget: &Budget,
    cancelled: &dyn Fn() -> bool,
) -> Result<AdmittedPicture> {
    check(cancelled)?;
    let legacy_codec_bytes = add(mul(bytes.len(), 8)?, 1 << 20)?;
    ensure!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "GLB in-process images must be PNG; WebP requires sidecar isolation"
    );
    let png = png_header(bytes, cancelled)?;
    let header = png.header;
    let width = header.width as usize;
    let height = header.height as usize;
    let frames = header.frames as usize;
    ensure!(
        width > 0 && height > 0 && frames > 0,
        "GLB image has empty canvas/frames"
    );
    let side_limit = (model_file::MODEL_IMAGE_SIDE_MAX as usize).min(limits.max_dimension as usize);
    ensure!(
        width <= side_limit && height <= side_limit,
        "GLB image side limit exceeded"
    );
    ensure!(
        frames <= limits.max_frames,
        "GLB image frame limit exceeded"
    );
    let canvas = mul(width, height)?;
    *pixels = add(*pixels, mul(canvas, frames)?)?;
    ensure!(
        *pixels <= limits.max_pixels && (*pixels as u64) <= model_file::MODEL_IMAGE_PIXELS_MAX,
        "GLB cumulative decoded image pixel limit exceeded"
    );
    let rgba_bytes = mul(canvas, 4)?;
    let frame_table = mul(frames, size_of::<Vec<u8>>())?;
    let decode_peak = if !png.animated {
        // PictureFrames holds one canvas, one normalized sample buffer, and
        // one frame copy. png 0.18.1 streams IDAT through an unfilter window:
        // its shift threshold is max(128 KiB, four raw rows rounded to 64),
        // with two rows, 32 KiB lookback and 8 KiB growth beyond that. Allow
        // Vec growth overlap, decoder tables, and transformed row scratch.
        let raw_row = add(mul(width, 8)?, 1)?;
        let row_and_codec = add(1 << 20, mul(raw_row, 32)?)?;
        add(add(mul(rgba_bytes, 3)?, row_and_codec)?, png.metadata_bytes)?
    } else {
        // APNG working allowance scoped to one image.
        let codec_bytes = legacy_codec_bytes.max(png.metadata_bytes);
        add(mul(rgba_bytes, add(frames, 5)?)?, codec_bytes)?
    };
    budget.check_phase(
        add(decode_peak, frame_table)?,
        tr!(model.budget_glb_image_decode),
    )?;
    let actual = PictureHeader::read(bytes)?;
    ensure!(actual == header, "GLB PNG header mismatch");
    check(cancelled)?;
    Ok(AdmittedPicture { header, rgba_bytes })
}

// Explicit preview subset, NOT a change to core's quaternion semantics.
// The locked slerp sums out[i]^2 in f32 before sqrtf. For tiny non-unit
// endpoints this may be subnormal and rounding can return |q| > 1 by a large
// factor. Require norm >= 1e-6 on endpoints of nonempty LINEAR intervals so
// squared interpolants stay far above f32's normal/subnormal boundary.
// After shortest-arc sign selection dot >= 0 and nonnegative interpolation
// weights give |out| >= min(|a|,|b|)/sqrt(2) in real arithmetic. Values are
// also capped at 1e7 below, so neither squared-sum underflow nor overflow is
// possible in this accepted range. STEP and held-only keys need no such guard.
const MIN_LINEAR_ROTATION_NORM_SQUARED: f64 = 1.0e-12;

fn validate_model(model: &Model, cancelled: &dyn Fn() -> bool) -> Result<()> {
    for (index, node) in model.nodes.iter().enumerate() {
        check(cancelled)?;
        model3d::validate_matrix(&node.transform.matrix())
            .with_context(|| format!("GLB node {index}"))?;
    }
    for mesh in &model.meshes {
        for primitive in &mesh.primitives {
            check(cancelled)?;
            for (index, point) in primitive.positions.iter().enumerate() {
                if index.is_multiple_of(1024) {
                    check(cancelled)?;
                }
                ensure!(
                    point.iter().all(|v| v.is_finite() && v.abs() <= 1.0e7),
                    "GLB position outside finite preview range"
                );
            }
            for (count, value) in primitive
                .normals
                .iter()
                .flatten()
                .flatten()
                .chain(primitive.uvs.iter().flatten().flatten())
                .chain(primitive.colors.iter().flatten().flatten())
                .enumerate()
            {
                if count.is_multiple_of(4096) {
                    check(cancelled)?;
                }
                ensure!(
                    value.is_finite() && value.abs() <= 1.0e7,
                    "GLB attribute outside finite preview range"
                );
            }
        }
    }
    for material in &model.materials {
        ensure!(
            material
                .base_color_factor
                .iter()
                .chain(&material.emissive_factor)
                .chain(std::iter::once(&material.alpha_cutoff))
                .all(|v| v.is_finite() && v.abs() <= 1.0e7),
            "GLB non-finite material"
        );
    }
    for (clip, animation) in model.animations.iter().enumerate() {
        for channel in &animation.channels {
            let linear_rotation = channel.path == model_file::AnimationPath::Rotation
                && channel.interpolation == model_file::Interpolation::Linear
                && matches!(
                    model.nodes[channel.node].transform,
                    model_file::NodeTransform::Trs(_)
                );
            for (index, value) in channel.values.iter().enumerate() {
                if index.is_multiple_of(1024) {
                    check(cancelled)?;
                }
                ensure!(
                    value.iter().all(|v| v.is_finite() && v.abs() <= 1.0e7),
                    "GLB animation value outside finite preview range"
                );
                // Equal-time-only / single-key channels are held, not slerped.
                // Matrix-node channels are ignored by core sample_node.
                let interpolated = linear_rotation
                    && ((index > 0 && channel.times[index - 1] < channel.times[index])
                        || channel
                            .times
                            .get(index + 1)
                            .is_some_and(|next| *next > channel.times[index]));
                if interpolated {
                    let norm_squared = value.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
                    ensure!(
                        norm_squared >= MIN_LINEAR_ROTATION_NORM_SQUARED,
                        "GLB LINEAR rotation norm below preview minimum 1e-6 at clip {clip}, node {}, key {index}; core f32 normalisation underflow cannot be safely bounded; raw quaternion is not modified",
                        channel.node
                    );
                }
            }
        }
    }
    Ok(())
}
fn instances(
    model: &Model,
    limits: PreviewLimits,
    budget: &mut Budget,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Vec<model3d::ModelInstance3d>, Option<ModelBounds>)> {
    let mut local_bounds = Vec::with_capacity(model.meshes.len());
    for mesh in &model.meshes {
        let mut bounds = Vec::with_capacity(mesh.primitives.len());
        for primitive in &mesh.primitives {
            check(cancelled)?;
            let mut bound = None;
            if !primitive.indices.is_empty() {
                for (index, point) in primitive.positions.iter().enumerate() {
                    if index.is_multiple_of(1024) {
                        check(cancelled)?;
                    }
                    include(&mut bound, *point)?;
                }
            }
            bounds.push(bound);
        }
        local_bounds.push(bounds);
    }
    let mut seen = vec![false; model.nodes.len()];
    let mut stack = model.roots.clone();
    let mut instances = Vec::new();
    let mut bounds = None;
    while let Some(index) = stack.pop() {
        check(cancelled)?;
        let visited = seen
            .get_mut(index)
            .context("GLB reachable node index out of range")?;
        if *visited {
            continue;
        }
        *visited = true;
        let node = &model.nodes[index];
        stack.extend(node.children.iter().copied());
        let matrix = model.rest_world_matrix(index);
        model3d::validate_matrix(&matrix)?;
        let Some(mesh) = node.mesh else {
            continue;
        };
        for (primitive, local) in local_bounds[mesh].iter().enumerate() {
            ensure!(
                instances.len() < limits.max_scan_entries,
                "GLB instance limit exceeded"
            );
            // Vec may double capacity. Covers instance + local-bound scratch.
            budget.charge(256, tr!(model.budget_glb_primitive_instances))?;
            instances.push(model3d::ModelInstance3d {
                node: index,
                mesh,
                primitive,
                rest_world: matrix,
                animation_bounds: Vec::new(),
            });
            if let Some(local) = local {
                for corner in 0..8 {
                    let point = std::array::from_fn(|axis| {
                        if corner & (1 << axis) == 0 {
                            local.min[axis]
                        } else {
                            local.max[axis]
                        }
                    });
                    include(&mut bounds, model_file::transform_point(&matrix, point))?;
                }
            }
        }
    }
    Ok((instances, bounds))
}
fn include(bounds: &mut Option<ModelBounds>, point: [f32; 3]) -> Result<()> {
    ensure!(
        point.iter().all(|v| v.is_finite() && v.abs() <= 1.0e7),
        "GLB transformed bounds outside finite preview range"
    );
    if let Some(bounds) = bounds {
        for (axis, value) in point.into_iter().enumerate() {
            bounds.min[axis] = bounds.min[axis].min(value);
            bounds.max[axis] = bounds.max[axis].max(value);
        }
    } else {
        *bounds = Some(ModelBounds {
            min: point,
            max: point,
        });
    }
    Ok(())
}
fn clips(
    model: &Model,
    limits: PreviewLimits,
    budget: &mut Budget,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<model3d::ModelClip3d>> {
    let mut clips = Vec::with_capacity(model.animations.len());
    for (index, animation) in model.animations.iter().enumerate() {
        check(cancelled)?;
        let count = animation.frame_count() as usize;
        ensure!(count <= limits.max_frames, "GLB clip frame limit exceeded");
        budget.charge(
            add(mul(count, 4)?, 256)?,
            tr!(model.budget_glb_clip_timelines),
        )?;
        let mut frame_times = Vec::with_capacity(count);
        for frame in 0..count {
            if frame.is_multiple_of(1024) {
                check(cancelled)?;
            }
            frame_times.push(animation.frame_time(frame as u32));
        }
        let mut range: Option<[f32; 2]> = None;
        for channel in &animation.channels {
            if let (Some(first), Some(last)) = (channel.times.first(), channel.times.last()) {
                let r = range.get_or_insert([*first, *last]);
                r[0] = r[0].min(*first);
                r[1] = r[1].max(*last);
            }
        }
        clips.push(model3d::ModelClip3d {
            animation: index,
            name: animation.name.clone(),
            frame_times,
            time_range: range.unwrap_or([0.0; 2]),
            duration: animation.duration,
        });
    }
    Ok(clips)
}
