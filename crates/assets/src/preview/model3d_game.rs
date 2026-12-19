//! Pure game-model layout and per-part pose helpers; not workbench integration.
//!
//! Unlike raw GLB inspection, named parts use the entire node table, not only
//! the default scene. ModelSize applies once, without moving the raw origin.
//! No ART lookup, VFS, HVA-file matrices, runtime frame controller, mounts,
//! external draw matrices, GPU allocation or animation envelope is supplied.
use anyhow::{Context, Result, ensure};
use std::mem::size_of;
pub use vera20k_core::assets::model_file::ModelPart;
use vera20k_core::{
    assets::model_file::{self, Model, ModelBounds},
    rules::art_data::MODEL_SIZE_MAX,
    util::lepton::MODEL_UNITS_PER_LEPTON_BITS,
};

pub type Matrix4 = [f32; 16];
/// Hard cap across primitive instances in all first-match named parts.
pub const GAME_MODEL_INSTANCES_MAX: usize = 4096;

/// Bounds helper-owned metadata and work; the already-decoded Model is borrowed.
/// Source/parser/image/GPU budgets remain the caller's responsibility.
#[derive(Clone, Copy, Debug)]
pub struct GameModelLimits3d {
    /// Includes conservative transient/core scratch and one sampled output.
    pub max_bytes: usize,
    /// Instanced position visits before calling core's uninterruptible bounds.
    pub max_vertex_visits: usize,
    /// Aggregate channel keys validated before core frame_time/sampling.
    pub max_animation_keys: usize,
    /// Conservative scan/ancestor/channel work units, not elapsed time.
    pub max_work: usize,
}
impl Default for GameModelLimits3d {
    fn default() -> Self {
        Self {
            max_bytes: 8 << 20,
            max_vertex_visits: model_file::MODEL_VERTICES_MAX,
            max_animation_keys: model_file::MODEL_ANIMATION_KEYS_MAX,
            max_work: 32 << 20,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GamePrimitiveRef3d {
    pub node: usize,
    pub mesh: usize,
    pub primitive: usize,
}

#[derive(Debug)]
pub struct GamePartLayout3d {
    pub part: ModelPart,
    pub root_node: usize,
    pub clip: Option<usize>,
    /// Tight raw rest-world vertex bounds, NOT local or axis-converted bounds.
    pub rest_bounds: Option<ModelBounds>,
    instances: Vec<GamePrimitiveRef3d>,
}
impl GamePartLayout3d {
    pub fn instances(&self) -> &[GamePrimitiveRef3d] {
        &self.instances
    }
}

#[derive(Debug)]
pub struct GameModelLayout3d<'a> {
    model: &'a Model,
    model_size: i32,
    body_rest_bounds: ModelBounds,
    gltf_to_voxels: Matrix4,
    scale: f32,
    parts: Vec<GamePartLayout3d>,
    depths: Vec<usize>,
    limits: GameModelLimits3d,
    memory_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameClipPose3d {
    pub animation: usize,
    /// Core frame_time(frame): real, possibly repeated/nonuniform seconds.
    pub seconds: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GamePrimitivePose3d {
    pub node: usize,
    pub mesh: usize,
    pub primitive: usize,
    /// Primitive local -> raw model world, all ancestors included.
    pub raw_world: Matrix4,
    /// Primitive local -> voxel world = gltf_to_voxels * raw_world.
    /// Do NOT add raw inspection's (z,x,y) root a second time.
    pub local_to_voxel: Matrix4,
}

#[derive(Debug)]
pub struct GamePartSample3d {
    pub part: ModelPart,
    pub requested_frame: Option<u32>,
    /// None for literal rest or when this part has no selected clip.
    pub pose: Option<GameClipPose3d>,
    pub primitives: Vec<GamePrimitivePose3d>,
}

/// Default bounded entry point. Missing body, invalid size and zero forward
/// body length are explicit editor refusals, not core/model mutations.
pub fn build_game_model_layout<'a>(
    model: &'a Model,
    model_size: i32,
    cancelled: &dyn Fn() -> bool,
) -> Result<GameModelLayout3d<'a>> {
    build_game_model_layout_with_limits(model, model_size, GameModelLimits3d::default(), cancelled)
}

pub fn build_game_model_layout_with_limits<'a>(
    model: &'a Model,
    model_size: i32,
    limits: GameModelLimits3d,
    cancelled: &dyn Fn() -> bool,
) -> Result<GameModelLayout3d<'a>> {
    check(cancelled)?;
    ensure!(
        (1..=MODEL_SIZE_MAX).contains(&model_size),
        "Game ModelSize must be 1..={MODEL_SIZE_MAX} leptons"
    );
    let count = model.nodes.len();
    ensure!(
        count <= model_file::MODEL_NODES_MAX,
        "Game model node limit exceeded"
    );
    ensure!(
        model.parents.len() == count,
        "Game model parent table length mismatch"
    );
    let mut budget = Ledger {
        limit: limits.max_bytes,
        used: 0,
    };
    // Covers retained depth/layout vectors, DFS stacks, core world-matrix Vec
    // growth and core part_bounds' stack. No allocation of decoded geometry.
    budget.charge(size_of::<GameModelLayout3d<'_>>())?;
    budget.charge(product(count, 320)?)?;
    // ModelPart::from_name lowercases a bounded name into a temporary String.
    // Reserve scratch even for a tiny model whose name is 4096 bytes long.
    budget.charge(8192)?;
    let mut work = Ledger {
        limit: limits.max_work,
        used: 0,
    };
    work.charge(product(count, count)?)?;
    let mut incoming = vec![false; count];
    for (index, node) in model.nodes.iter().enumerate() {
        check(cancelled)?;
        if let Some(name) = &node.name {
            ensure!(
                name.len() <= 4096,
                "Game model node name exceeds 4096 bytes"
            );
            work.charge(product(name.len(), count)?)?;
        }
        super::model3d::validate_matrix(&node.transform.matrix())
            .with_context(|| format!("Game model node {index}"))?;
        if let Some(mesh) = node.mesh {
            ensure!(
                mesh < model.meshes.len(),
                "Game model mesh index out of range"
            );
        }
        for &child in &node.children {
            work.charge(1)?;
            let seen = incoming
                .get_mut(child)
                .context("Game model child index out of range")?;
            ensure!(
                !*seen && model.parents[child] == Some(index),
                "Game model duplicate child or inconsistent parent"
            );
            *seen = true;
        }
    }
    let mut depths = Vec::with_capacity(count);
    for index in 0..count {
        check(cancelled)?;
        ensure!(
            incoming[index] == model.parents[index].is_some(),
            "Game model missing child/parent link"
        );
        let mut depth = 0usize;
        let mut at = Some(index);
        while let Some(node) = at {
            ensure!(node < count, "Game model parent index out of range");
            depth += 1;
            ensure!(depth <= count, "Game model parent cycle");
            at = model.parents[node];
        }
        depths.push(depth);
    }
    validate_animations(model, limits, &mut work, cancelled)?;
    work.charge(product(product(model.animations.len(), count)?, 2)?)?;
    let mut parts = Vec::with_capacity(count);
    let mut instance_count = 0usize;
    let mut vertex_visits = 0usize;
    for (root_node, node) in model.nodes.iter().enumerate() {
        check(cancelled)?;
        let Some(part) = node.name.as_deref().and_then(ModelPart::from_name) else {
            continue;
        };
        // Entire node table, first equivalent name, independent of scene roots.
        if model.part(part) != Some(root_node) {
            continue;
        }
        budget.charge(size_of::<GamePartLayout3d>())?;
        let mut stack = vec![root_node];
        let mut instances = Vec::new();
        while let Some(index) = stack.pop() {
            check(cancelled)?;
            let node = &model.nodes[index];
            if let Some(mesh) = node.mesh {
                work.charge(product(depths[index], depths[index])?)?;
                let world = model.rest_world_matrix(index);
                super::model3d::validate_matrix(&world)?;
                for (primitive, geometry) in model.meshes[mesh].primitives.iter().enumerate() {
                    check(cancelled)?;
                    instance_count = sum(instance_count, 1)?;
                    ensure!(
                        instance_count <= GAME_MODEL_INSTANCES_MAX,
                        "Game model primitive instance limit exceeded (4096)"
                    );
                    vertex_visits = sum(vertex_visits, geometry.positions.len())?;
                    ensure!(
                        vertex_visits <= limits.max_vertex_visits,
                        "Game model instanced vertex visit budget exceeded"
                    );
                    work.charge(product(geometry.positions.len(), 2)?)?;
                    // Vec capacity may double; charge two reference records.
                    budget.charge(product(size_of::<GamePrimitiveRef3d>(), 2)?)?;
                    instances.push(GamePrimitiveRef3d {
                        node: index,
                        mesh,
                        primitive,
                    });
                    // Preflight cancellation/range before core's monolithic
                    // part_bounds, which uses actual transformed vertices.
                    for (vertex, position) in geometry.positions.iter().enumerate() {
                        if vertex.is_multiple_of(1024) {
                            check(cancelled)?;
                        }
                        ensure!(
                            position.iter().all(|v| v.is_finite() && v.abs() <= 1.0e7),
                            "Game model position outside finite preview range"
                        );
                        let point = model_file::transform_point(&world, *position);
                        ensure!(
                            point.iter().all(|v| v.is_finite() && v.abs() <= 1.0e7),
                            "Game model rest bounds outside finite preview range"
                        );
                    }
                }
            }
            stack.extend(node.children.iter().copied().filter(|&child| {
                model.nodes[child]
                    .name
                    .as_deref()
                    .and_then(ModelPart::from_name)
                    .is_none()
            }));
        }
        check(cancelled)?;
        let rest_bounds = model.part_bounds(root_node);
        check(cancelled)?;
        parts.push(GamePartLayout3d {
            part,
            root_node,
            clip: model.part_clip(part),
            rest_bounds,
            instances,
        });
    }
    let body_rest_bounds = parts
        .iter()
        .find(|part| part.part == ModelPart::Body)
        .context("Game model requires a named body part")?
        .rest_bounds
        .context("Game model body has no vertices")?;
    // Match render/model_draw.rs Layout::of's f32 operations, not the catalog's
    // separate f64 simulation-tilt formula. No centre/min subtraction.
    let length = body_rest_bounds.max[2] - body_rest_bounds.min[2];
    ensure!(
        length.is_finite() && length > 0.0,
        "Game model editor requires positive body raw rest-world Z length"
    );
    let units = f64::from_bits(MODEL_UNITS_PER_LEPTON_BITS) as f32;
    let scale = model_size as f32 * units / length;
    ensure!(
        scale.is_finite() && scale > 0.0 && scale <= 1.0e7,
        "Game model scale outside finite preview range"
    );
    let gltf_to_voxels = [
        0., scale, 0., 0., 0., 0., scale, 0., scale, 0., 0., 0., 0., 0., 0., 1.,
    ];
    check(cancelled)?;
    Ok(GameModelLayout3d {
        model,
        model_size,
        body_rest_bounds,
        gltf_to_voxels,
        scale,
        parts,
        depths,
        limits,
        memory_bytes: budget.used,
    })
}

impl<'a> GameModelLayout3d<'a> {
    pub fn model(&self) -> &'a Model {
        self.model
    }
    pub fn model_size(&self) -> i32 {
        self.model_size
    }
    pub fn scale(&self) -> f32 {
        self.scale
    }
    pub fn body_rest_bounds(&self) -> ModelBounds {
        self.body_rest_bounds
    }
    pub fn gltf_to_voxels(&self) -> Matrix4 {
        self.gltf_to_voxels
    }
    pub fn parts(&self) -> &[GamePartLayout3d] {
        &self.parts
    }
    pub fn part(&self, part: ModelPart) -> Option<&GamePartLayout3d> {
        self.parts.iter().find(|layout| layout.part == part)
    }
    /// The VERA unit-shadow source: the first named `shadow` part when present,
    /// otherwise the body. This mirrors locked ModelFrame::request_shadow for
    /// ModelNodes::Unit; it deliberately never treats arbitrary parts as shadow.
    pub fn shadow_part(&self) -> Option<ModelPart> {
        if self.part(ModelPart::Shadow).is_some() {
            Some(ModelPart::Shadow)
        } else {
            self.part(ModelPart::Body).map(|_| ModelPart::Body)
        }
    }

    /// Sample the engine shadow source at HVA frame zero. The runtime renderer
    /// samples frame zero even while the visible body is animated.
    pub fn sample_shadow(&self, cancelled: &dyn Fn() -> bool) -> Result<Option<GamePartSample3d>> {
        let Some(part) = self.shadow_part() else {
            return Ok(None);
        };
        self.sample_part(part, Some(0), cancelled)
    }
    /// Conservative helper metadata/peak ledger, excluding the borrowed Model.
    pub fn memory_bytes(&self) -> usize {
        self.memory_bytes
    }

    /// No runtime body/turret counter or gun selection is inferred. None is
    /// literal rest, Some(0) is the selected clip's first real key, not rest.
    /// A missing named part returns Ok(None), matching production omission.
    pub fn sample_part(
        &self,
        part: ModelPart,
        frame: Option<u32>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<GamePartSample3d>> {
        check(cancelled)?;
        let Some(layout) = self.part(part) else {
            return Ok(None);
        };
        let mut budget = Ledger {
            limit: self.limits.max_bytes,
            used: self.memory_bytes,
        };
        budget.charge(sum(
            size_of::<GamePartSample3d>(),
            product(layout.instances.len(), size_of::<GamePrimitivePose3d>())?,
        )?)?;
        let pose = layout.clip.zip(frame).map(|(animation, frame)| {
            let seconds = self.model.animations[animation].frame_time(frame);
            GameClipPose3d { animation, seconds }
        });
        let channels = pose.map_or(0, |pose| {
            self.model.animations[pose.animation].channels.len()
        });
        let mut work = Ledger {
            limit: self.limits.max_work,
            used: 0,
        };
        let mut last_node = None;
        // Bound core's per-ancestor scan over every channel before sampling.
        for instance in &layout.instances {
            check(cancelled)?;
            if last_node != Some(instance.node) {
                let depth = self.depths[instance.node];
                work.charge(sum(product(depth, depth)?, product(depth, channels)?)?)?;
                last_node = Some(instance.node);
            }
        }
        check(cancelled)?;
        let mut primitives = Vec::with_capacity(layout.instances.len());
        let mut cached = None;
        for instance in &layout.instances {
            check(cancelled)?;
            let (raw_world, local_to_voxel) = match cached {
                Some((node, raw, voxel)) if node == instance.node => (raw, voxel),
                _ => {
                    check(cancelled)?;
                    let world = self
                        .model
                        .world_matrix_at(instance.node, pose.map(|p| (p.animation, p.seconds)));
                    check(cancelled)?;
                    super::model3d::validate_matrix(&world)?;
                    let voxel = model_file::mul_matrix(&self.gltf_to_voxels, &world);
                    super::model3d::validate_matrix(&voxel)?;
                    cached = Some((instance.node, world, voxel));
                    (world, voxel)
                }
            };
            primitives.push(GamePrimitivePose3d {
                node: instance.node,
                mesh: instance.mesh,
                primitive: instance.primitive,
                raw_world,
                local_to_voxel,
            });
        }
        check(cancelled)?;
        Ok(Some(GamePartSample3d {
            part,
            requested_frame: frame,
            pose,
            primitives,
        }))
    }
}

fn validate_animations(
    model: &Model,
    limits: GameModelLimits3d,
    work: &mut Ledger,
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let mut keys = 0usize;
    work.charge(model.animations.len())?;
    for animation in &model.animations {
        check(cancelled)?;
        if let Some(name) = &animation.name {
            ensure!(
                name.len() <= 4096,
                "Game model clip name exceeds 4096 bytes"
            );
            // part_clip can scan names twice (named match, then fallback).
            work.charge(product(product(name.len(), model.nodes.len())?, 2)?)?;
        }
        work.charge(product(
            animation.channels.len(),
            sum(model.nodes.len(), 1)?,
        )?)?;
        for channel in &animation.channels {
            check(cancelled)?;
            ensure!(
                channel.node < model.nodes.len(),
                "Game model animation node out of range"
            );
            ensure!(
                !channel.times.is_empty() && channel.times.len() == channel.values.len(),
                "Game model animation key/value count mismatch"
            );
            keys = sum(keys, channel.times.len())?;
            ensure!(
                keys <= limits.max_animation_keys,
                "Game model animation key budget exceeded"
            );
            work.charge(channel.times.len())?;
            for (key, (&time, value)) in channel.times.iter().zip(&channel.values).enumerate() {
                if key.is_multiple_of(1024) {
                    check(cancelled)?;
                }
                ensure!(
                    time.is_finite() && (key == 0 || channel.times[key - 1] <= time),
                    "Game model key times must be finite and nondecreasing"
                );
                ensure!(
                    value.iter().all(|v| v.is_finite() && v.abs() <= 1.0e7),
                    "Game model animation value outside finite preview range"
                );
            }
        }
    }
    Ok(())
}

struct Ledger {
    limit: usize,
    used: usize,
}
impl Ledger {
    fn charge(&mut self, amount: usize) -> Result<()> {
        self.used = sum(self.used, amount)?;
        ensure!(
            self.used <= self.limit,
            "Game model helper metadata/work budget exceeded"
        );
        Ok(())
    }
}
fn sum(a: usize, b: usize) -> Result<usize> {
    a.checked_add(b).context("Game model size overflow")
}
fn product(a: usize, b: usize) -> Result<usize> {
    a.checked_mul(b).context("Game model size overflow")
}
fn check(cancelled: &dyn Fn() -> bool) -> Result<()> {
    ensure!(
        !cancelled(),
        ra2_map_i18n::tr!(model.game_model_helper_cancelled)
    );
    Ok(())
}

#[cfg(test)]
#[path = "model3d_game_tests.rs"]
mod tests;
