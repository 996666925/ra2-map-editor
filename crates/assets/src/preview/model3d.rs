//! Shared raw GLB payload with optional, separately indexed ART declaration inspection.
//! The model keeps shared meshes/images; instances reference node + primitive.
pub use super::model3d_game::{GameClipPose3d, ModelPart};
use anyhow::{Context, Result, ensure};
use glam::{Mat4, Vec3};
use ra2_map_i18n::Message;
use std::sync::Arc;
pub use vera20k_core::{
    assets::model_file::{Model, ModelBounds, ModelImage},
    rules::art_data::ModelDecl,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelSelection3d {
    pub name: String,
    /// Resolve production stem.texture/normals/mask PNG, else WebP, via VFS.
    pub load_sidecars: bool,
}

/// Inspect one mounted ART declaration, not a Rules object or runtime load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameModelSelection3d {
    pub art_section: String,
    /// UI switches from a selected GLB must supply its complete virtual name.
    /// Only slash direction and ASCII case are equivalent; None selects by ART.
    pub expected_model: Option<String>,
    pub load_sidecars: bool,
}

#[derive(Debug)]
pub struct GameModelMetadata3d {
    pub art_root: String,
    pub art_section: String,
    pub declaration: ModelDecl,
    /// Authored ART TurretOffset in leptons. Stock inspection uses X only.
    pub turret_offset: [i32; 3],
    /// Ground support half sizes [across, along], in native voxel units.
    pub tilt_half_sizes: [f32; 2],
    /// Locked core light-page multipliers from VOXELS.VPL and unittem.pal.
    pub page_brightness: [f32; 32],
    /// ModelSize and (z,x,y), with no recentering or external mount matrix.
    pub gltf_to_voxels: [f32; 16],
    /// Tight RAW rest-world actual body vertex bounds.
    pub body_rest_bounds: ModelBounds,
    pub parts: Vec<GameModelPart3d>,
    /// Whole-node-table named parts, NOT the raw default-scene index space.
    pub instances: Vec<GameModelInstance3d>,
    /// Conservative RAW world envelope of named GAME instances, including rest.
    /// Separate from the raw default-scene index space; never use its bounds here.
    pub animation_bounds: Option<ModelBounds>,
}

/// A sampled Drive/Ship hull slope in the unit renderer's 0..=16 ID range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelGroundSlope3d {
    /// Slope 0 is flat.
    Stable(u8),
    /// A committed transition sample at tick/3, where tick is 0, 1, or 2.
    /// Use `Stable(to)` for the settled sample.
    Transition { from: u8, to: u8, tick: u8 },
}

impl Default for ModelGroundSlope3d {
    fn default() -> Self {
        Self::Stable(0)
    }
}

/// Ground unit inspection inputs with an independent inspection camera.
/// Facing is a native byte and barrel pitch is in native 32-way steps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelGroundPose3d {
    pub body_facing: u8,
    pub turret_facing: u8,
    pub barrel_pitch: i8,
    pub three_axis_offset: bool,
    pub slope: ModelGroundSlope3d,
}

pub struct ModelGroundMatrices3d {
    /// Pose in the same coordinate space as the unmounted ART viewport.
    pub viewport: [Mat4; 3],
    pub viewer_native: [Vec3; 3],
}

impl ModelGroundPose3d {
    pub fn matrices(
        self,
        mut offset: [i32; 3],
        tilt_half_sizes: [f32; 2],
    ) -> Result<ModelGroundMatrices3d> {
        use ra2_map_voxel::vxl_raster::{
            GroundPose, VxlRenderParams, body_draw_matrix, ground_unit_pose_matrices,
        };
        use vera20k_core::{
            map::voxel_pose::VxlSlopeBlend,
            sim::movement::slope_transition::SLOPE_TRANSITION_FRAMES,
        };

        let (slope_type, slope_blend) = match self.slope {
            ModelGroundSlope3d::Stable(slope) => {
                ensure!(slope <= 16, "Ground slope ID must be in 0..=16");
                (slope, None)
            }
            ModelGroundSlope3d::Transition { from, to, tick } => {
                ensure!(from <= 16 && to <= 16, "Ground slope IDs must be in 0..=16");
                ensure!(
                    tick < SLOPE_TRANSITION_FRAMES,
                    "Ground slope tick must be in 0..=2"
                );
                let blend = (from != to).then_some(VxlSlopeBlend {
                    from_slope: from,
                    to_slope: to,
                    phase_num: i32::from(tick),
                    phase_den: SLOPE_TRANSITION_FRAMES,
                });
                (to, blend)
            }
        };
        ensure!(
            (1.0..=128.0).contains(&tilt_half_sizes[0])
                && (0.5..=127.5).contains(&tilt_half_sizes[1]),
            "Ground tilt half sizes outside native voxel range"
        );
        if !self.three_axis_offset {
            offset[1..].fill(0);
        }
        let native = ground_unit_pose_matrices(
            slope_type,
            GroundPose {
                angles: [0.; 2],
                tunnel_tilt: None,
                body_facing: self.body_facing,
                slope_blend,
                turret_offset: offset,
            },
            tilt_half_sizes,
            self.turret_facing,
            self.barrel_pitch.clamp(-8, 8),
        );
        let from_native = body_draw_matrix(&VxlRenderParams::default()).inverse();
        Ok(ModelGroundMatrices3d {
            viewport: native.map(|matrix| from_native * matrix),
            viewer_native: native
                .map(|matrix| matrix.transform_vector3(Vec3::Z).normalize_or(Vec3::Z)),
        })
    }
}

/// Pure aircraft/model pose inputs. Ground projection state is deliberately
/// separate from the airborne body transform: the locked engine draws Fly and
/// Rocket bodies through their locomotor matrix while their shadows use a
/// ground-facing/slope matrix and a separately supplied anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelAircraftPose3d {
    pub locomotor: vera20k_core::rules::locomotor_type::LocomotorKind,
    /// Native 16-bit PrimaryFacing owner.
    pub primary_facing: u16,
    /// Native 16-bit SecondaryFacing owner. Fly uses this for body + shadow.
    pub secondary_facing: u16,
    /// Explicit native tilt in radians in -TAU..=TAU. Fly uses normal-flight
    /// pitch and signed bank; Rocket uses CurrentPitch (positive nose-up).
    /// Other locomotors require zero tilt and use a level primary-facing hull.
    pub pitch: f32,
    pub roll: f32,
    /// `ConsideredAircraft=` affects only the shadow viewer scale.
    pub considered_aircraft: bool,
    /// Raw resolved TMP slope for the model shadow, 0..=20. The native model
    /// matrix uses level rotation for 17..=20; ground-height sampling must still
    /// retain the raw value. This is not the VXL shadow fast-path admission.
    pub ground_slope: u8,
    /// Caller-resolved native screen anchor (X right, Y down), not baked into matrices.
    pub ground_anchor: [f32; 2],
    /// Shadow-source bottom Z after node pose and ModelSize/axis conversion,
    /// but before ground slope, facing or the camera. Use the frame-zero source.
    pub shadow_bottom: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct ModelAircraftMatrices3d {
    /// Body/turret/barrel all use the same locomotor body matrix for aircraft.
    pub viewport: [Mat4; 3],
    /// Corresponding locked-engine native camera-space matrices.
    pub native: [Mat4; 3],
    /// Native viewer direction after the body transform.
    pub viewer_native: [Vec3; 3],
    /// Unprojected ground slope/facing in viewport space; does not inherit body tilt.
    pub shadow_viewport: Mat4,
    /// Unprojected ground slope/facing in native camera space.
    pub shadow_native: Mat4,
    /// Voxel space to anchor-relative native camera pixels (X right, Y up, Z=0).
    /// Screen Y is -camera Y. Includes flattening, scale and unscaled light.
    pub shadow_projection_native: Mat4,
    /// The same camera-plane projection in the preview's voxel-oriented basis.
    /// Left-multiply the frame-zero `local_to_voxel` by this for shadow geometry.
    pub shadow_projection_viewport: Mat4,
    /// Native shadow viewer scale: 0.5 for ConsideredAircraft, otherwise 1.0.
    pub shadow_viewer_scale: f32,
    /// Echoed projection inputs so callers/tests can verify anchoring explicitly.
    pub shadow_bottom: f32,
    pub shadow_anchor: [f32; 2],
    /// The native screen displacement converted to the preview basis. It is
    /// not a translation along the preview model's X/Y axes.
    pub shadow_anchor_viewport: Vec3,
    /// Canonical 8-bit voxel facings selected from native 16-bit owners.
    pub body_facing: u8,
    pub shadow_facing: u8,
    pub shadow_slope: u8,
}

impl ModelAircraftPose3d {
    /// Builds inspection transforms only. For other locomotors the shadow is
    /// a level-body inspection fallback sampled against the supplied slope;
    /// it does not imply the engine admits an AircraftClass shadow. The caller
    /// owns shadow admission, frame-zero source selection, and ground placement.
    pub fn matrices(self) -> Result<ModelAircraftMatrices3d> {
        use ra2_map_voxel::vxl_raster::{
            BodyTilt, VxlRenderParams, body_draw_matrix, voxel_facing_step_u16,
        };
        use vera20k_core::rules::locomotor_type::LocomotorKind;

        const DOMAIN: f32 = 1.0e7;
        ensure!(
            self.ground_slope <= 20,
            "Aircraft ground slope ID must be in 0..=20"
        );
        ensure!(
            self.pitch.is_finite() && self.roll.is_finite(),
            "Aircraft native tilt must be finite"
        );
        ensure!(
            self.pitch.abs() <= std::f32::consts::TAU && self.roll.abs() <= std::f32::consts::TAU,
            "Aircraft native tilt exceeds one-turn domain"
        );
        ensure!(
            self.ground_anchor
                .iter()
                .all(|v| v.is_finite() && v.abs() <= DOMAIN),
            "Aircraft ground anchor must be finite and within preview range (1e7)"
        );
        ensure!(
            self.shadow_bottom.is_finite() && self.shadow_bottom.abs() <= DOMAIN,
            "Aircraft shadow bottom must be finite and within preview range (1e7)"
        );
        if self.locomotor != LocomotorKind::Fly {
            ensure!(
                self.roll == 0.0,
                "Aircraft roll is only defined for explicit Fly native tilt"
            );
        }
        if !matches!(self.locomotor, LocomotorKind::Fly | LocomotorKind::Rocket) {
            ensure!(
                self.pitch == 0.0,
                "Aircraft pitch is only defined for explicit Fly/Rocket native tilt"
            );
        }

        let facing16 = if self.locomotor == LocomotorKind::Fly {
            self.secondary_facing
        } else {
            self.primary_facing
        };
        let canonical_facing = voxel_facing_step_u16(facing16) * 8;
        let body_tilt = match self.locomotor {
            LocomotorKind::Fly => Some(BodyTilt::FlyNormal {
                aircraft_pitch: 0.0,
                pitch: self.pitch,
                roll: self.roll,
            }),
            LocomotorKind::Rocket => Some(BodyTilt::Rocket(self.pitch)),
            _ => None,
        };
        let body_native = body_draw_matrix(&VxlRenderParams {
            facing: canonical_facing,
            body_tilt,
            ..VxlRenderParams::default()
        });
        ensure!(
            body_native.is_finite(),
            "Aircraft body matrix must be finite"
        );

        // Shadow is independently sampled from ground state and never reuses
        // the airborne body tilt matrix.
        let shadow_native = body_draw_matrix(&VxlRenderParams {
            facing: canonical_facing,
            slope_type: self.ground_slope,
            ..VxlRenderParams::default()
        });
        ensure!(
            shadow_native.is_finite(),
            "Aircraft shadow matrix must be finite"
        );

        let from_native = body_draw_matrix(&VxlRenderParams::default()).inverse();
        ensure!(
            from_native.is_finite(),
            "Aircraft native preview basis must be finite"
        );
        let body_viewport = from_native * body_native;
        let shadow_viewport = from_native * shadow_native;
        ensure!(
            body_viewport.is_finite() && shadow_viewport.is_finite(),
            "Aircraft preview matrices must be finite"
        );
        // Column vectors: local_to_voxel -> bottom face -> native shadow draw
        // -> native camera XY (drop depth, scale XY) -> light offset. The
        // camera-to-screen Y flip belongs to the eventual screen projection,
        // not the inverse native draw basis used by the 3D viewport.
        let shadow_viewer_scale = if self.considered_aircraft { 0.5 } else { 1.0 };
        let mut flatten = Mat4::from_scale(Vec3::new(1.0, 1.0, 0.0));
        flatten.w_axis.z = self.shadow_bottom;
        let light_x = f32::from_bits(0x403f_fff1);
        // ModelDraw keeps camera Y positive. Both body and shadow must use
        // the same inverse camera basis; flipping it here mirrors the shadow.
        let mut native_screen =
            Mat4::from_scale(Vec3::new(shadow_viewer_scale, shadow_viewer_scale, 0.0));
        native_screen.w_axis.x = light_x;
        let shadow_projection_native = native_screen * shadow_native * flatten;
        let shadow_projection_viewport = from_native * shadow_projection_native;
        ensure!(
            shadow_projection_native.is_finite() && shadow_projection_viewport.is_finite(),
            "Aircraft shadow projection must be finite"
        );

        let native = [body_native; 3];
        Ok(ModelAircraftMatrices3d {
            viewport: [body_viewport; 3],
            native,
            viewer_native: native
                .map(|matrix| matrix.transform_vector3(Vec3::Z).normalize_or(Vec3::Z)),
            shadow_viewport,
            shadow_native,
            shadow_projection_native,
            shadow_projection_viewport,
            shadow_viewer_scale,
            shadow_bottom: self.shadow_bottom,
            shadow_anchor: self.ground_anchor,
            shadow_anchor_viewport: from_native.transform_vector3(Vec3::new(
                self.ground_anchor[0],
                -self.ground_anchor[1],
                0.0,
            )),
            body_facing: canonical_facing,
            shadow_facing: canonical_facing,
            shadow_slope: self.ground_slope,
        })
    }
}
impl ModelAircraftMatrices3d {
    /// Frame-zero geometry -> native screen shadow -> preview basis, followed
    /// by the independently sampled ground anchor in that same basis.
    pub fn shadow_model_matrix(&self, local_to_voxel: [f32; 16]) -> Mat4 {
        Mat4::from_translation(self.shadow_anchor_viewport)
            * self.shadow_projection_viewport
            * Mat4::from_cols_array(&local_to_voxel)
    }
}

impl ModelGroundMatrices3d {
    pub fn mount(&self, part: ModelPart, local_to_voxel: [f32; 16]) -> [f32; 16] {
        (self.viewport[Self::slot(part)] * Mat4::from_cols_array(&local_to_voxel)).to_cols_array()
    }

    pub const fn slot(part: ModelPart) -> usize {
        match part {
            ModelPart::Body | ModelPart::Shadow => 0,
            ModelPart::Turret(_) => 1,
            ModelPart::Barrel(_) => 2,
        }
    }
}

#[derive(Debug)]
pub struct GameModelPart3d {
    pub part: ModelPart,
    pub root_node: usize,
    /// Core model.animations index (not an index into a filtered clip list).
    pub clip: Option<usize>,
    pub frame_count: u32,
    pub rest_bounds: Option<ModelBounds>,
    /// Contiguous half-open range in GameModelMetadata3d::instances.
    pub instances: std::ops::Range<usize>,
}

#[derive(Clone, Debug)]
pub struct GameModelInstance3d {
    pub part: ModelPart,
    pub node: usize,
    pub mesh: usize,
    pub primitive: usize,
    pub rest_world: [f32; 16],
    /// Conservative RAW world selected-part-clip envelope, including literal rest.
    /// The UI applies ModelSize/axis conversion and the part mount once. None
    /// means no primitive geometry, not permission to use raw scene bounds.
    pub animation_bounds: Option<ModelBounds>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameInstancePose3d {
    pub raw_world: [f32; 16],
    /// Includes ModelSize + zxy exactly once; no ART mounts/external matrix.
    pub local_to_voxel: [f32; 16],
    pub pose: Option<GameClipPose3d>,
}

#[derive(Clone, Debug)]
pub struct ModelDependency3d {
    pub name: String,
    pub source: String,
    pub bytes: usize,
}

#[derive(Clone, Debug)]
pub struct ModelInstance3d {
    pub node: usize,
    pub mesh: usize,
    pub primitive: usize,
    /// Column-major rest transform, including every ancestor.
    pub rest_world: [f32; 16],
    /// Conservative RAW world envelope per `ModelScene3d::clips` entry.
    /// Each envelope includes this instance's literal rest pose and only the
    /// selected clip; empty when the adapter could not publish swept bounds.
    pub animation_bounds: Vec<Option<ModelBounds>>,
}

#[derive(Debug)]
pub struct ModelClip3d {
    pub animation: usize,
    pub name: Option<String>,
    /// Exactly core frame_time(k), including repeated/nonuniform key times.
    pub frame_times: Vec<f32>,
    /// Earliest and latest actual keys across every channel; [0,0] if empty.
    pub time_range: [f32; 2],
    pub duration: f32,
}

#[derive(Debug)]
pub struct ModelTexture3d {
    pub name: String,
    pub source: String,
    /// First composited frame; straight RGBA8. No GPU allocation here.
    pub image: Arc<ModelImage>,
}

#[derive(Debug, Default)]
pub struct ModelSidecars3d {
    /// sRGB, globally overrides embedded base colour textures when present.
    pub base_color: Option<ModelTexture3d>,
    /// Linear vectors, globally overrides embedded normal textures.
    pub normals: Option<ModelTexture3d>,
    /// Linear data: red remap, green unlit; no embedded equivalent.
    pub mask: Option<ModelTexture3d>,
}

#[derive(Debug)]
pub struct ModelScene3d {
    /// Additive ART declaration and named-part metadata. Raw APIs/indices remain
    /// unchanged; this does not imply Rules admission, runtime object state, or
    /// map atlas/terrain composition. Preview lighting and bottom shadows are
    /// applied by the renderer from explicit inspection context.
    pub game: Option<GameModelMetadata3d>,
    pub name: String,
    pub source: String,
    pub model: Arc<Model>,
    pub instances: Vec<ModelInstance3d>,
    pub clips: Vec<ModelClip3d>,
    /// Conservative rest AABB from transformed primitive AABB corners.
    /// Not an animated swept bound; coordinates/origin remain native glTF.
    pub rest_bounds: Option<ModelBounds>,
    /// RAW glTF world bound across rest and all clips, before the (z,x,y) root.
    /// The worker adapter unions the independent instance/clip hierarchy sphere
    /// envelopes for LINEAR/STEP TRS, including intermediate rotation; static
    /// models use rest. The UI fits selected per-instance bounds, not this union.
    /// Preview rejects non-affine matrices and near-zero LINEAR rotation keys
    /// that participate in a nonempty interval; raw core values are not repaired.
    /// Raw decode_model alone leaves None: do not substitute rest for animation.
    pub animation_bounds: Option<ModelBounds>,
    pub sidecars: ModelSidecars3d,
    pub dependencies: Vec<ModelDependency3d>,
    pub warnings: Vec<Message>,
    /// Conservative request ledger, including source/parser/codec peak.
    /// Not measured resident bytes or GPU memory. GPU must budget uploads/mips.
    pub memory_bytes: usize,
}

impl ModelScene3d {
    pub fn game_part_frame_count(&self, part: ModelPart) -> Option<u32> {
        self.game
            .as_ref()?
            .parts
            .iter()
            .find(|p| p.part == part)
            .map(|p| p.frame_count)
    }

    /// Caller supplies this instance's part frame independently (body/guns/
    /// shadow). None is literal rest, Some(0) is the clip's first real key.
    /// No clip means rest for every frame. Does not infer a runtime controller.
    pub fn game_instance_pose(
        &self,
        instance: usize,
        frame: Option<u32>,
    ) -> Result<GameInstancePose3d> {
        let game = self
            .game
            .as_ref()
            .context("GameModel pose: no ART declaration metadata")?;
        let index = instance;
        let instance = game
            .instances
            .get(index)
            .context("GameModel pose: instance index out of range")?;
        let part = game
            .parts
            .iter()
            .find(|p| p.part == instance.part && p.instances.contains(&index))
            .context("GameModel pose: inconsistent part instance range")?;
        ensure!(
            self.model
                .nodes
                .get(instance.node)
                .is_some_and(|n| n.mesh == Some(instance.mesh))
                && self
                    .model
                    .meshes
                    .get(instance.mesh)
                    .and_then(|m| m.primitives.get(instance.primitive))
                    .is_some(),
            "GameModel pose: invalid node/mesh/primitive reference"
        );
        let pose = part
            .clip
            .zip(frame)
            .map(|(animation, frame)| {
                let clip = self
                    .model
                    .animations
                    .get(animation)
                    .context("GameModel pose: animation index out of range")?;
                let seconds = clip.frame_time(frame);
                ensure!(seconds.is_finite(), "GameModel pose: non-finite key time");
                Ok::<_, anyhow::Error>(GameClipPose3d { animation, seconds })
            })
            .transpose()?;
        let raw_world = self
            .model
            .world_matrix_at(instance.node, pose.map(|p| (p.animation, p.seconds)));
        validate_matrix(&raw_world)?;
        let local_to_voxel =
            vera20k_core::assets::model_file::mul_matrix(&game.gltf_to_voxels, &raw_world);
        validate_matrix(&local_to_voxel)?;
        Ok(GameInstancePose3d {
            raw_world,
            local_to_voxel,
            pose,
        })
    }

    /// Node hierarchy and TRS interpolation are evaluated by the locked core.
    /// Clip times are seconds, not a fixed FPS/frame modulo. Outside keys core
    /// holds endpoints. clip=None uses the literal rest matrix, including matrix
    /// nodes; no body/turret splitting, axis remapping or ModelSize is applied.
    pub fn instance_world_matrix(
        &self,
        instance: usize,
        clip: Option<usize>,
        seconds: f32,
    ) -> Result<[f32; 16]> {
        ensure!(seconds.is_finite(), "GLB sample time must be finite");
        let instance = self
            .instances
            .get(instance)
            .context("GLB instance index out of range")?;
        ensure!(
            instance.node < self.model.nodes.len(),
            "GLB instance node out of range"
        );
        let pose = clip
            .map(|index| {
                let clip = self
                    .clips
                    .get(index)
                    .context("GLB clip index out of range")?;
                ensure!(
                    clip.animation < self.model.animations.len(),
                    "GLB animation index out of range"
                );
                Ok::<_, anyhow::Error>((clip.animation, seconds))
            })
            .transpose()?;
        let matrix = self.model.world_matrix_at(instance.node, pose);
        validate_matrix(&matrix)?;
        Ok(matrix)
    }
}

pub(super) fn validate_matrix(matrix: &[f32; 16]) -> Result<()> {
    ensure!(
        matrix.iter().all(|v| v.is_finite() && v.abs() <= 1.0e7),
        "GLB world matrix must be finite and within preview range (1e7)"
    );
    // The hierarchy envelope assumes affine composition exactly. A tiny
    // projective bottom-row value couples with an ancestor's translation and
    // can produce a large unaccounted linear term; a tolerance is not safe.
    // Do not repair/normalise the matrix: keep core's raw model unchanged.
    ensure!(
        [3, 7, 11].into_iter().all(|i| matrix[i] == 0.0) && matrix[15] == 1.0,
        "GLB node matrix must be strictly affine: bottom row [0,0,0,1] required; raw matrix is not modified"
    );
    Ok(())
}
