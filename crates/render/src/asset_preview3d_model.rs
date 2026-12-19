//! Raw glTF materials for the parent's shared-device 3D renderer.
//!
//! Call new -> preflight -> upload, then prepare -> encode_mips -> draw for each callback.
//! The parent supplies Rgba8Unorm + Depth24PlusStencil8, sample count one, and retains
//! ModelDraw with Prepared through submission. No parser/decoder, target,
//! readback, device/queue ownership or window is created here.
//!
//! GpuModel::bytes includes unique geometry, material buffers, four-channel texels (exact full
//! mip chains), white/black/flat fallbacks and EIGHT private frame-uniform slabs. Charge that total
//! to the parent's 128 MiB cache. The eight-live-draw cap enforces the reservation.
//! This is logical payload, not measured driver/descriptor allocation; counts
//! are separately capped. CPU Model/DTO memory belongs to the assets ledger.
//! Sidecars override embedded base/normal; mask is global, emissive embedded.
//! Mips are generated in the parent encoder, never privately submitted.
//! Game is explicit caller-supplied native lighting only; raw defaults reject it.
//! This module does not infer ART layout, part poses, ModelSize or VPL assets.
use crate::asset_preview3d::Style3d;
use glam::{Mat3, Mat4, Vec3, Vec4};
use ra2_map_assets::preview::model3d::{ModelScene3d, ModelTexture3d};
use ra2_map_i18n::{Message, deferred};
use std::{
    collections::BTreeMap,
    num::NonZeroU64,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use vera20k_core::assets::model_file::{
    AlphaMode, Model, ModelBounds, ModelImage, ModelMaterial, ModelPrimitive, TextureRef,
};
use wgpu::util::DeviceExt;

const MAX_BYTES: u64 = 128 * 1024 * 1024;
const MAX_INSTANCES: usize = 4096;
const MAX_PRIMITIVES: usize = 4096;
const MAX_MATERIALS: usize = 2048;
const MAX_TEXTURES: usize = 1024;
const MAX_MIP_PASSES: usize = 8192;
const MAX_PREPARED_DRAWS: usize = 8;
const WHITE_TEXTURE: usize = 0;
const BLACK_TEXTURE: usize = 1;
const FLAT_TEXTURE: usize = 2;
const FALLBACK_TEXTURES: usize = 3;
const VERTEX_BYTES: u64 = std::mem::size_of::<Vertex>() as u64;
const UNIFORM_BYTES: u64 = std::mem::size_of::<DrawUniform>() as u64;
const MATERIAL_BYTES: u64 = std::mem::size_of::<MaterialUniform>() as u64;
const MATERIAL_FRAME_BYTES: u64 = std::mem::size_of::<MaterialFrameUniform>() as u64;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    color: [f32; 4],
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DrawUniform {
    view_projection: [[f32; 4]; 4],
    model: [[f32; 4]; 4],
    normal_model: [[f32; 4]; 4],
    eye: [f32; 4],
    light: [f32; 4],
    /// ambient, style (0 Game / 1 Studio / 2 Unlit / 3 Normals), reserved, reserved.
    /// Game eye.xyz is independent native draw viewer; light.xyz is native light.
    shading: [f32; 4],
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct MaterialUniform {
    factor: [f32; 4],
    /// mode (0 opaque / 1 cutout), cutoff, reserved, reserved.
    alpha: [f32; 4],
    emissive: [f32; 4],
    /// x: a real normal texture is bound; remaining flags reserved.
    flags: [u32; 4],
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct MaterialFrameUniform {
    /// x: house ramp enabled; y: Game Diffuse mode; remaining flags reserved.
    flags: [u32; 4],
    /// Linear RGB, indexed bright to dark exactly as the locked model shader.
    ramp: [[f32; 4]; 16],
    /// Preview to native lighting space ONLY, never inspection projection.
    native_from_preview: [[f32; 4]; 4],
    /// Native continuous-page brightness, packed four scalars per vector.
    pages: [[f32; 4]; 8],
}

/// Optional per-callback material inputs; no change to the parent's Frame3d or
/// ModelFrame literals. These are sixteen sRGB RGB entries, NOT HSV bytes.
/// None keeps red-mask pixels their original colour, still lit; it does not
/// fall through to green when both mask channels are set.
#[derive(Default)]
pub(super) struct ModelMaterialOptions {
    pub house_ramp: Option<[[u8; 3]; 16]>,
    /// Body-only diagnostics opt out; normal ART Game views retain shadows.
    pub disable_shadow: bool,
    /// Explicit opt-in; ignored outside Game. None MUST reject raw Game.
    pub game_lighting: Option<GameModelLighting>,
    pub ground: Option<ra2_map_assets::preview::model3d::ModelGroundMatrices3d>,
    /// Optional aircraft pose; mutually exclusive with ground-unit mounting.
    pub aircraft_pose: Option<ra2_map_assets::preview::model3d::ModelAircraftPose3d>,
}

/// Locked core model shader modes, NOT Studio controls or a VXL normal LUT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GameModelLightMode {
    Unit,
    Diffuse,
}

/// One callback's native lighting context, shared by CURRENT raw instances.
/// No instance selection, part animation, ModelSize or mount semantics implied.
///
/// Caller supplies already resolved preview -> native camera affine matrix
/// (voxel draw basis included, node world matrices excluded). Viewer is the
/// normalized voxel DRAW +Z in that space, independent of glTF node transforms
/// and inspector eye. Curve is exactly 32 finite nonnegative page multipliers;
/// worker/caller owns short-page extension, VPL+unittem.pal parsing and fallback.
/// Core uses the native-light bit pattern, not user direction/intensity/ambient.
/// Mounted ART draws transform each part into this fixed preview basis and
/// select its own draw viewer before building the shader uniforms.
#[derive(Clone, Copy, Debug)]
pub(super) struct GameModelLighting {
    /// Exact affine within 1e7; full-node f32 determinant must exceed EPSILON.
    /// Projection/positions/products have additional checked conservative bounds.
    pub native_from_preview: [[f32; 4]; 4],
    pub draw_viewer_native: [f32; 3],
    /// Explicit supported domain [0, 131072], nonmonotonic curves allowed.
    pub page_brightness: [f32; 32],
    pub mode: GameModelLightMode,
}

/// Logical GPU payload including the bounded concurrent-frame reserve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ModelBudget {
    pub bytes: u64,
    pub geometry_bytes: u64,
    pub material_bytes: u64,
    pub texture_bytes: u64,
    /// Exact number of retained source-view/bind/target-view mip jobs.
    pub mip_passes: usize,
    /// Peak bounded CPU upload scratch, NOT GPU payload and not added to bytes.
    pub upload_scratch_bytes: u64,
    /// One callback's pose slab + material-frame block, reserved eight times.
    pub frame_bytes: u64,
    /// Unique drawable primitives; empty primitives have no GPU geometry.
    pub primitives: usize,
    pub materials: usize,
    pub textures: usize,
    /// Maximum original raw/ART table length, including empty draw slots.
    pub instances: usize,
}

/// Repeated nodes share mesh/material/image allocations. Keep the raw Model
/// alive, including its node hierarchy and real animation data.
pub(super) struct GpuModel {
    pub bytes: u64,
    pub budget: ModelBudget,
    pub model: Arc<Model>,
    pub source: Arc<ModelScene3d>,
    /// Parent can expose this limitation in its warning UI.
    pub uses_blend_cutoff: bool,
    meshes: Vec<GpuMesh>,
    materials: Vec<GpuMaterial>,
    _textures: Vec<GpuTexture>,
    instances: Vec<GpuInstance>,
    game_instances: Vec<GpuInstance>,
    uniform_stride: u64,
    slots: Arc<AtomicUsize>,
    mips_ready: Arc<AtomicBool>,
}
struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
    material: usize,
    /// Drawable primitive positions only; no-draw siblings must not move the shadow bottom.
    bounds: ModelBounds,
    /// Per-component absolute bounds retained at upload for fail-closed Game
    /// matrix-product validation, without per-frame vertex parsing/allocation.
    position_bound: [f32; 3],
    normal_bound: [f32; 3],
}
struct GpuMaterial {
    _uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
}
struct GpuTexture {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    srgb: bool,
    mip_jobs: Vec<MipJob>,
}
struct MipJob {
    source: wgpu::BindGroup,
    target: wgpu::TextureView,
}
struct GpuInstance {
    node: usize,
    /// None retains an empty primitive's original visibility/pose table slot.
    mesh: Option<usize>,
    part_slot: usize,
    /// Index into the original raw or ART DTO table, never a compacted draw index.
    source_instance: usize,
}

/// Parent camera in shared Z-up preview coordinates (root is applied to nodes). Seconds must be actual clip
/// time, not a guessed FPS or frame modulo. Visibility follows DTO instance
/// order (one node/primitive per entry); missing entries are visible.
pub(super) struct ModelFrame<'a> {
    pub view_projection: [[f32; 4]; 4],
    pub eye: [f32; 3],
    pub light_direction: [f32; 3],
    pub light_intensity: f32,
    pub ambient: f32,
    pub style: Style3d,
    pub clip_index: Option<usize>,
    pub seconds: f32,
    pub game_frames: Option<&'a [Option<u32>]>,
    pub visible: &'a [bool],
}

/// Immutable callback-private uniforms; queued views cannot overwrite each
/// other's camera or pose. Retain with the parent's Prepared resources.
pub(super) struct ModelDraw {
    pub bytes: u64,
    source: Arc<ModelScene3d>,
    _uniform: wgpu::Buffer,
    _material_frame: wgpu::Buffer,
    bind: wgpu::BindGroup,
    instances: Vec<(usize, u32)>,
    shadow_instances: Vec<(usize, u32)>,
    _slot: DrawSlot,
}
struct DrawSlot(Arc<AtomicUsize>);
impl Drop for DrawSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
pub(super) struct ModelPipeline {
    pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    draw_layout: wgpu::BindGroupLayout,
    material_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    mip_layout: wgpu::BindGroupLayout,
    mip_color: wgpu::RenderPipeline,
    mip_data: wgpu::RenderPipeline,
}

impl ModelPipeline {
    /// No extra features required; run before pipeline/GPU allocation.
    pub fn check_support(limits: &wgpu::Limits) -> Result<(), Message> {
        if limits.max_bind_groups < 2
            || limits.max_bind_groups_plus_vertex_buffers < 3
            || limits.max_bindings_per_bind_group < 6
            || limits.max_dynamic_uniform_buffers_per_pipeline_layout < 1
            || limits.max_uniform_buffers_per_shader_stage < 3
            || limits.max_uniform_buffer_binding_size < UNIFORM_BYTES.max(MATERIAL_FRAME_BYTES)
            || limits.max_buffer_size < UNIFORM_BYTES.max(MATERIAL_FRAME_BYTES)
            || limits.max_vertex_buffers < 1
            || limits.max_vertex_attributes < 4
            || u64::from(limits.max_vertex_buffer_array_stride) < VERTEX_BYTES
            || limits.max_inter_stage_shader_variables < 4
            || limits.max_sampled_textures_per_shader_stage < 4
            || limits.max_samplers_per_shader_stage < 1
            || limits.max_color_attachments < 1
            || limits.max_color_attachment_bytes_per_sample < 8
            || limits.max_texture_dimension_2d == 0
            || limits.min_uniform_buffer_offset_alignment == 0
        {
            return Err(deferred!(
                render.glb_material_pipeline_exceeds_shared_device
            ));
        }
        Ok(())
    }

    pub fn new(device: &wgpu::Device) -> Result<Self, Message> {
        Self::check_support(&device.limits())?;
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GLB callback-private draw uniform"),
            entries: &[
                uniform_layout_entry(0, UNIFORM_BYTES, true, wgpu::ShaderStages::VERTEX_FRAGMENT),
                uniform_layout_entry(
                    1,
                    MATERIAL_FRAME_BYTES,
                    false,
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                ),
            ],
        });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GLB shared base/emissive/mask/normal material"),
            entries: &[
                uniform_layout_entry(0, MATERIAL_BYTES, false, wgpu::ShaderStages::FRAGMENT),
                texture_layout_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_layout_entry(3),
                texture_layout_entry(4),
                texture_layout_entry(5),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("GLB four-channel Studio / Unlit / Normals"),
            source: wgpu::ShaderSource::Wgsl(include_str!("asset_preview3d_model.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("GLB material pipeline layout"),
            bind_group_layouts: &[Some(&draw_layout), Some(&material_layout)],
            immediate_size: 0,
        });
        const ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("GLB opaque + cutoff, shared RGBA8/depth target"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_BYTES,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &ATTRIBUTES,
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                // Reflected/negative-scale nodes must remain visible.
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth24PlusStencil8,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("GLB native-bottom projected shadow mask blend"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_shadow"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_BYTES,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &ATTRIBUTES,
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_shadow"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth24PlusStencil8,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState {
                    front: wgpu::StencilFaceState {
                        compare: wgpu::CompareFunction::Equal,
                        pass_op: wgpu::StencilOperation::IncrementClamp,
                        ..Default::default()
                    },
                    back: wgpu::StencilFaceState {
                        compare: wgpu::CompareFunction::Equal,
                        pass_op: wgpu::StencilOperation::IncrementClamp,
                        ..Default::default()
                    },
                    read_mask: 0xff,
                    write_mask: 0xff,
                },
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("GLB UV0 repeat / trilinear full chain"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let mip_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GLB mip single source level"),
            entries: &[texture_layout_entry(0)],
        });
        let mip_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("GLB alpha-weighted color/data mip reduction"),
            source: wgpu::ShaderSource::Wgsl(include_str!("asset_preview3d_model_mip.wgsl").into()),
        });
        let mip_color = mip_pipeline(device, &mip_layout, &mip_shader, true);
        let mip_data = mip_pipeline(device, &mip_layout, &mip_shader, false);
        Ok(Self {
            mip_layout,
            mip_color,
            mip_data,
            pipeline,
            shadow_pipeline,
            draw_layout,
            material_layout,
            sampler,
        })
    }

    /// Run before cache eviction/upload. Includes every material/image/geometry
    /// allocation and device limit before the first scene GPU allocation.
    pub fn preflight(scene: &ModelScene3d, limits: &wgpu::Limits) -> Result<ModelBudget, Message> {
        Ok(plan(scene, limits)?.budget)
    }

    pub fn upload(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        source: Arc<ModelScene3d>,
    ) -> Result<GpuModel, Message> {
        let limits = device.limits();
        let plan = plan(&source, &limits)?;
        let model = &source.model;
        let mut textures = Vec::with_capacity(plan.images.len() + FALLBACK_TEXTURES);
        textures.push(upload_texture(
            device,
            queue,
            &self.mip_layout,
            1,
            1,
            &[255; 4],
            true,
        ));
        textures.push(upload_texture(
            device,
            queue,
            &self.mip_layout,
            1,
            1,
            &[0, 0, 0, 255],
            false,
        ));
        textures.push(upload_texture(
            device,
            queue,
            &self.mip_layout,
            1,
            1,
            &[128, 128, 255, 255],
            false,
        ));
        // Slots follow insertion order, not BTreeMap key/pointer order.
        let mut image_order: Vec<_> = plan.images.iter().collect();
        image_order.sort_by_key(|(_, slot)| **slot);
        for (&key, _) in image_order {
            let image = image_for_key(&source, key)?;
            textures.push(upload_texture(
                device,
                queue,
                &self.mip_layout,
                image.width,
                image.height,
                &image.rgba,
                key.srgb,
            ));
        }
        let mut material_order: Vec<_> = plan.materials.iter().collect();
        material_order.sort_by_key(|(_, slot)| **slot);
        let mut materials = Vec::with_capacity(material_order.len());
        let mut uses_blend_cutoff = false;
        for (&index, &slot) in material_order {
            let material = index.map(|index| &model.materials[index]);
            let channels = &plan.material_textures[slot];
            uses_blend_cutoff |= material.is_some_and(|m| m.alpha_mode == AlphaMode::Blend);
            let mut value = material_uniform(material);
            value.flags[0] = u32::from(channels.normal_map);
            let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("GLB immutable factors/cutoff/normal-map flag"),
                contents: bytemuck::bytes_of(&value),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("GLB shared base/emissive/mask/normal material"),
                layout: &self.material_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&textures[channels.base].view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(
                            &textures[channels.emissive].view,
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&textures[channels.mask].view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(
                            &textures[channels.normal].view,
                        ),
                    },
                ],
            });
            materials.push(GpuMaterial {
                _uniform: uniform,
                bind,
            });
        }
        let mut primitive_order: Vec<_> = plan.primitives.iter().collect();
        primitive_order.sort_by_key(|(_, slot)| **slot);
        let mut meshes = Vec::with_capacity(primitive_order.len());
        for (&(mesh, primitive), _) in primitive_order {
            let primitive = &model.meshes[mesh].primitives[primitive];
            let vertices = vertex_data(primitive);
            let (position_bound, normal_bound) = vertex_bounds(&vertices);
            meshes.push(GpuMesh {
                bounds: drawable_bounds(primitive).expect("validated drawable primitive"),
                position_bound,
                normal_bound,
                vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("GLB shared position/normal/UV0/COLOR_0"),
                    contents: bytemuck::cast_slice(&vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                }),
                indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("GLB shared triangle indices"),
                    contents: bytemuck::cast_slice(&primitive.indices),
                    usage: wgpu::BufferUsages::INDEX,
                }),
                count: primitive.indices.len() as u32,
                material: plan.materials[&primitive.material],
            });
        }
        let (instances, game_instances) = plan_instances(&source, &plan.primitives);
        Ok(GpuModel {
            bytes: plan.budget.bytes,
            budget: plan.budget,
            model: source.model.clone(),
            source,
            uses_blend_cutoff,
            meshes,
            materials,
            _textures: textures,
            instances,
            game_instances,
            uniform_stride: uniform_stride(&limits)?,
            slots: Arc::new(AtomicUsize::new(0)),
            mips_ready: Arc::new(AtomicBool::new(plan.budget.mip_passes == 0)),
        })
    }

    /// Record after successful prepare, BEFORE the parent's material render pass.
    /// Returns encoded pass count (zero once a submitted generation completes).
    /// Never submits, polls, allocates GPU resources, or marks ready at encode time.
    /// A dropped encoder does not run its completion callback; the next callback
    /// retries the entire deterministic chain. Concurrent uncompleted callbacks
    /// may encode duplicate chains safely; no pending flag suppresses retries.
    pub fn encode_mips(&self, encoder: &mut wgpu::CommandEncoder, gpu: &GpuModel) -> usize {
        if gpu.mips_ready.load(Ordering::Acquire) {
            return 0;
        }
        for texture in &gpu._textures {
            for job in &texture.mip_jobs {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("GLB alpha-weighted mip step"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &job.target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(if texture.srgb {
                    &self.mip_color
                } else {
                    &self.mip_data
                });
                pass.set_bind_group(0, &job.source, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        let ready = gpu.mips_ready.clone();
        encoder.on_submitted_work_done(move || ready.store(true, Ordering::Release));
        gpu.budget.mip_passes
    }

    /// All visible transforms are sampled/validated before GPU allocation.
    /// Singular scales produce an error, never an invented identity pose.
    pub fn prepare(
        &self,
        device: &wgpu::Device,
        gpu: &GpuModel,
        frame: &ModelFrame<'_>,
    ) -> Result<ModelDraw, Message> {
        self.prepare_with_materials(device, gpu, frame, &ModelMaterialOptions::default())
    }

    /// Same isolated callback path, with optional RGB house ramp. The caller
    /// can use build_scheme_ramp for HSV conversion; no assets are read here.
    /// Game requires explicit native inputs; never derives light/view from
    /// Studio controls. All validation precedes private uniform allocation.
    pub fn prepare_with_materials(
        &self,
        device: &wgpu::Device,
        gpu: &GpuModel,
        frame: &ModelFrame<'_>,
        material_options: &ModelMaterialOptions,
    ) -> Result<ModelDraw, Message> {
        let game = checked_game_options(frame.style, material_options)?;
        if material_options.aircraft_pose.is_some() && material_options.ground.is_some() {
            return Err("GLB aircraft pose and ground-unit pose are mutually exclusive".into());
        }
        if material_options.aircraft_pose.is_some()
            && (frame.style != Style3d::Game || frame.game_frames.is_none())
        {
            return Err("GLB aircraft pose is only valid for ART/Game draws".into());
        }
        let aircraft = material_options
            .aircraft_pose
            .map(|pose| pose.matrices().map_err(|error| error.to_string()))
            .transpose()?;
        if !frame.seconds.is_finite()
            || !finite_values(frame.view_projection.iter().flatten().copied(), 1.0e12)
            || (game.is_none()
                && (!finite_values(frame.eye, 1.0e7)
                    || !finite_values(frame.light_direction, 1.0e7)
                    || !frame.light_intensity.is_finite()
                    || !(0.0..=64.0).contains(&frame.light_intensity)
                    || !frame.ambient.is_finite()
                    || !(0.0..=64.0).contains(&frame.ambient)))
        {
            return Err(deferred!(render.invalid_glb_camera_lighting_sample_time));
        }
        let vp = Mat4::from_cols_array_2d(&frame.view_projection);
        if !vp.determinant().is_finite() || vp.determinant() == 0.0 {
            return Err(deferred!(render.glb_camera_matrix_not_invertible));
        }
        let instance_table = if let Some(frames) = frame.game_frames {
            let metadata = gpu
                .source
                .game
                .as_ref()
                .ok_or("GLB ART parts require a declaration")?;
            if frames.len() != metadata.parts.len() {
                return Err("GLB ART frame slots do not match the declaration part table".into());
            }
            &gpu.game_instances
        } else {
            &gpu.instances
        };
        if let Some(index) = frame.clip_index.filter(|_| frame.game_frames.is_none()) {
            let clip = gpu
                .source
                .clips
                .get(index)
                .ok_or("GLB clip index out of range")?;
            if clip.animation >= gpu.model.animations.len() {
                return Err("GLB animation index out of range".into());
            }
        }
        // Initialized once, never Queue-written: callback order is independent
        // before the parent's shared Queue::submit.
        let size = usize::try_from(gpu.budget.frame_bytes - MATERIAL_FRAME_BYTES)
            .map_err(|_| "GLB uniform size overflow")?;
        let mut data = vec![0u8; size];
        let mut instances = Vec::with_capacity(instance_table.len());
        let mut shadow_instances = Vec::new();
        let mut node_matrices = BTreeMap::new();
        for (index, instance) in instance_table.iter().enumerate() {
            let Some(mesh) = instance.mesh else {
                continue;
            };
            if !frame
                .visible
                .get(instance.source_instance)
                .copied()
                .unwrap_or(true)
            {
                continue;
            }
            let ground_part = material_options.ground.as_ref().and_then(|ground| {
                let part = gpu
                    .source
                    .game
                    .as_ref()?
                    .parts
                    .get(instance.part_slot)?
                    .part;
                Some((ground, part))
            });
            let key = (instance.part_slot, instance.node);
            let (model, normal) = if let Some(&matrices) = node_matrices.get(&key) {
                matrices
            } else {
                let matrix = if let Some(frames) = frame.game_frames {
                    gpu.source
                        .game_instance_pose(instance.source_instance, frames[instance.part_slot])
                        .map_err(|error| error.to_string())?
                        .local_to_voxel
                } else {
                    gpu.source
                        .instance_world_matrix(
                            instance.source_instance,
                            frame.clip_index,
                            frame.seconds,
                        )
                        .map_err(|error| error.to_string())?
                };
                let matrix = if let Some(aircraft) = aircraft.as_ref() {
                    let part = gpu
                        .source
                        .game
                        .as_ref()
                        .and_then(|metadata| metadata.parts.get(instance.part_slot))
                        .map(|part| part.part)
                        .ok_or("GLB aircraft instance lost its named part")?;
                    Mat4::from_cols_array(&aircraft_body_matrix(
                        matrix,
                        aircraft,
                        aircraft_part_slot(part),
                    )?)
                    .to_cols_array()
                } else {
                    ground_part.map_or(matrix, |(ground, part)| ground.mount(part, matrix))
                };
                let already_in_preview = frame.game_frames.is_some();
                let matrices = if let Some(game) = game {
                    checked_game_matrices(matrix, game, already_in_preview)?
                } else if already_in_preview {
                    checked_preview_matrices(Mat4::from_cols_array(&matrix))?
                } else {
                    checked_matrices(matrix)?
                };
                node_matrices.insert(key, matrices);
                matrices
            };
            if let Some(game) = game {
                checked_game_products(&gpu.meshes[mesh], model, normal, game, vp)?;
            }
            let eye = if let Some(game) = game {
                if let Some(aircraft) = aircraft.as_ref() {
                    let part = gpu
                        .source
                        .game
                        .as_ref()
                        .and_then(|metadata| metadata.parts.get(instance.part_slot))
                        .map(|part| part.part)
                        .ok_or("GLB aircraft viewer lost its named part")?;
                    aircraft_viewer_native(aircraft, aircraft_part_slot(part))?
                } else if let Some((ground, part)) = ground_part {
                    let slot = ra2_map_assets::preview::model3d::ModelGroundMatrices3d::slot(part);
                    ground.viewer_native[slot].to_array()
                } else {
                    game.draw_viewer_native
                }
            } else {
                frame.eye
            };
            let light = game.map_or(frame.light_direction, |_| native_model_light());
            let uniform = DrawUniform {
                view_projection: frame.view_projection,
                model,
                normal_model: normal,
                eye: [eye[0], eye[1], eye[2], 1.0],
                light: [
                    light[0],
                    light[1],
                    light[2],
                    if game.is_some() {
                        0.0
                    } else {
                        frame.light_intensity
                    },
                ],
                shading: [
                    if game.is_some() { 0.0 } else { frame.ambient },
                    frame.style as u32 as f32,
                    0.0,
                    0.0,
                ],
            };
            let offset = (index as u64) * gpu.uniform_stride;
            let start = offset as usize;
            data[start..start + UNIFORM_BYTES as usize]
                .copy_from_slice(bytemuck::bytes_of(&uniform));
            instances.push((mesh, offset as u32));
        }
        if frame.style == Style3d::Game
            && !material_options.disable_shadow
            && frame.game_frames.is_some()
            && let (Some(metadata), Some(game_lighting)) =
                (gpu.source.game.as_ref(), material_options.game_lighting)
        {
            let shadow_part = if metadata
                .parts
                .iter()
                .any(|part| part.part == ra2_map_assets::preview::model3d::ModelPart::Shadow)
            {
                ra2_map_assets::preview::model3d::ModelPart::Shadow
            } else {
                ra2_map_assets::preview::model3d::ModelPart::Body
            };
            let Some(shadow_slot) = metadata
                .parts
                .iter()
                .position(|part| part.part == shadow_part)
            else {
                return Err("GLB Game shadow source has no named Shadow or Body part".into());
            };
            let mut sources = Vec::new();
            let mut bottom = f32::INFINITY;
            for instance in gpu
                .game_instances
                .iter()
                .filter(|i| i.part_slot == shadow_slot)
            {
                // Empty Shadow/Body entries have no draw or bounds requirement.
                // Keep the named-part precedence even when that part is all empty.
                let Some(mesh) = instance.mesh else {
                    continue;
                };
                let source_index = instance.source_instance;
                let pose = gpu
                    .source
                    .game_instance_pose(source_index, Some(0))
                    .map_err(|error| error.to_string())?;
                // Aircraft shadow geometry is sampled from native HVA frame 0;
                // independent facing/slope is applied once by its projection matrix.
                let matrix = if aircraft.is_none() {
                    if let Some(ground) = material_options.ground.as_ref() {
                        ground.mount(shadow_part, pose.local_to_voxel)
                    } else {
                        pose.local_to_voxel
                    }
                } else {
                    pose.local_to_voxel
                };
                // This is a renderer-only drawable bound. Core ModelSize and
                // part_bounds retain their original all-position semantics.
                for corner in model_bounds_corners(gpu.meshes[mesh].bounds) {
                    let voxel = Mat4::from_cols_array(&matrix).transform_point3(corner);
                    if !voxel.is_finite() {
                        return Err("GLB Game shadow bounds are nonfinite".into());
                    }
                    bottom = bottom.min(voxel.z);
                }
                sources.push((mesh, matrix));
            }
            if !sources.is_empty() {
                if !bottom.is_finite() {
                    return Err("GLB Game shadow bottom is nonfinite".into());
                }
                for (mesh, matrix) in sources {
                    let shadow_model = if let Some(mut pose) = material_options.aircraft_pose {
                        // Resolve bottom from frame-zero bounds, then let the shared API rebuild
                        // the projection; facing, slope, basis, and viewer ratio stay single-owned.
                        pose.shadow_bottom = bottom;
                        pose.matrices()
                            .map_err(|error| error.to_string())?
                            .shadow_model_matrix(matrix)
                            .to_cols_array_2d()
                    } else {
                        projected_shadow_matrix(game_lighting.native_from_preview, bottom, matrix)?
                    };
                    let uniform = DrawUniform {
                        view_projection: frame.view_projection,
                        model: shadow_model,
                        normal_model: Mat4::IDENTITY.to_cols_array_2d(),
                        eye: [0.0; 4],
                        light: [0.0; 4],
                        shading: [0.0; 4],
                    };
                    let index = instance_table
                        .len()
                        .checked_add(shadow_instances.len())
                        .ok_or("GLB Game shadow uniform index overflow")?;
                    let offset = (index as u64)
                        .checked_mul(gpu.uniform_stride)
                        .ok_or("GLB Game shadow uniform offset overflow")?;
                    let start = usize::try_from(offset)
                        .map_err(|_| "GLB Game shadow uniform offset exceeds address space")?;
                    let end = start
                        .checked_add(UNIFORM_BYTES as usize)
                        .ok_or("GLB Game shadow uniform extent overflow")?;
                    let target = data
                        .get_mut(start..end)
                        .ok_or("GLB Game shadow exceeds its reserved uniform slab")?;
                    target.copy_from_slice(bytemuck::bytes_of(&uniform));
                    shadow_instances.push((mesh, offset as u32));
                }
            }
        }
        gpu.slots
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_PREPARED_DRAWS).then_some(n + 1)
            })
            .map_err(|_| deferred!(render.glb_scene_maximum_8_pending_draws))?;
        let slot = DrawSlot(gpu.slots.clone());
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("GLB callback-private camera and inverse-transpose node poses"),
            contents: &data,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let material_frame = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("GLB callback-private ramp/native context/pages"),
            contents: bytemuck::bytes_of(&material_frame_uniform_for_style(
                material_options,
                frame.style,
            )),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GLB isolated dynamic poses and house ramp"),
            layout: &self.draw_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &uniform,
                        offset: 0,
                        size: NonZeroU64::new(UNIFORM_BYTES),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: material_frame.as_entire_binding(),
                },
            ],
        });
        Ok(ModelDraw {
            bytes: gpu.budget.frame_bytes,
            source: gpu.source.clone(),
            _uniform: uniform,
            _material_frame: material_frame,
            bind,
            instances,
            shadow_instances,
            _slot: slot,
        })
    }

    /// Draw the ART Shadow-or-Body bottom-face projection before opaque GLB meshes.
    pub fn draw_shadow(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        gpu: &GpuModel,
        prepared: &ModelDraw,
    ) -> Result<(), String> {
        if !Arc::ptr_eq(&gpu.source, &prepared.source) {
            return Err("GLB projected shadow belongs to another scene".into());
        }
        if prepared.shadow_instances.is_empty() {
            return Ok(());
        }
        pass.set_pipeline(&self.shadow_pipeline);
        pass.set_stencil_reference(0);
        for &(mesh_index, offset) in &prepared.shadow_instances {
            let mesh = &gpu.meshes[mesh_index];
            pass.set_bind_group(0, &prepared.bind, &[offset]);
            pass.set_bind_group(1, &gpu.materials[mesh.material].bind, &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.count, 0, 0..1);
        }
        Ok(())
    }

    /// Parent owns clear/load, submission, target and readback. Only install
    /// the material pipeline and issue indexed draws into its active pass.
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        gpu: &GpuModel,
        prepared: &ModelDraw,
    ) -> Result<(), String> {
        if !Arc::ptr_eq(&gpu.source, &prepared.source) {
            return Err("GLB prepared draw belongs to another scene".into());
        }
        pass.set_pipeline(&self.pipeline);
        for &(mesh, offset) in &prepared.instances {
            let mesh = &gpu.meshes[mesh];
            pass.set_bind_group(0, &prepared.bind, &[offset]);
            pass.set_bind_group(1, &gpu.materials[mesh.material].bind, &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.count, 0, 0..1);
        }
        Ok(())
    }
}

fn aircraft_part_slot(part: ra2_map_assets::preview::model3d::ModelPart) -> usize {
    use ra2_map_assets::preview::model3d::ModelPart;
    match part {
        ModelPart::Body | ModelPart::Shadow => 0,
        ModelPart::Turret(_) => 1,
        ModelPart::Barrel(_) => 2,
    }
}

fn aircraft_body_matrix(
    local_to_voxel: [f32; 16],
    aircraft: &ra2_map_assets::preview::model3d::ModelAircraftMatrices3d,
    part_slot: usize,
) -> Result<[f32; 16], String> {
    let pose = aircraft
        .viewport
        .get(part_slot)
        .copied()
        .ok_or("GLB aircraft part slot is outside body/turret/barrel domain")?;
    let local = Mat4::from_cols_array(&local_to_voxel);
    let model = pose * local;
    if !model.is_finite() || model.to_cols_array().iter().any(|v| v.abs() > 1.0e12) {
        return Err("GLB aircraft body transform exceeds finite preview domain".into());
    }
    Ok(model.to_cols_array())
}

fn aircraft_viewer_native(
    aircraft: &ra2_map_assets::preview::model3d::ModelAircraftMatrices3d,
    part_slot: usize,
) -> Result<[f32; 3], String> {
    aircraft
        .viewer_native
        .get(part_slot)
        .map(|viewer| viewer.to_array())
        .ok_or_else(|| "GLB aircraft viewer slot is outside body/turret/barrel domain".into())
}

#[cfg(test)]
fn aircraft_shadow_matrix(projection: Mat4, local_to_voxel: [f32; 16]) -> Mat4 {
    projection * Mat4::from_cols_array(&local_to_voxel)
}

fn model_bounds_corners(bounds: ra2_map_assets::preview::model3d::ModelBounds) -> [Vec3; 8] {
    std::array::from_fn(|corner| {
        Vec3::new(
            if corner & 1 == 0 {
                bounds.min[0]
            } else {
                bounds.max[0]
            },
            if corner & 2 == 0 {
                bounds.min[1]
            } else {
                bounds.max[1]
            },
            if corner & 4 == 0 {
                bounds.min[2]
            } else {
                bounds.max[2]
            },
        )
    })
}

/// Convert the locked bottom-face shadow camera into preview coordinates.
fn projected_shadow_matrix(
    native_from_preview: [[f32; 4]; 4],
    bottom: f32,
    model: [f32; 16],
) -> Result<[[f32; 4]; 4], String> {
    if !bottom.is_finite() {
        return Err("GLB Game shadow bottom is nonfinite".into());
    }
    let basis = Mat4::from_cols_array_2d(&native_from_preview);
    let model = Mat4::from_cols_array(&model);
    if !basis.is_finite() || !model.is_finite() || basis.determinant().abs() <= f32::EPSILON {
        return Err("GLB Game shadow basis/model is singular or nonfinite".into());
    }
    let flatten = Mat4::from_cols(
        Vec4::X,
        Vec4::Y,
        Vec4::ZERO,
        Vec4::new(0.0, 0.0, bottom, 1.0),
    );
    let light = f32::from_bits(0x403f_fff1);
    let screen = Mat4::from_cols(
        Vec4::X,
        Vec4::new(0.0, -1.0, 0.0, 0.0),
        Vec4::ZERO,
        Vec4::new(light, 0.0, 0.0, 1.0),
    );
    let projected = basis.inverse() * screen * basis * flatten * model;
    if !projected.is_finite() || projected.to_cols_array().iter().any(|v| v.abs() > 1.0e12) {
        return Err("GLB Game projected shadow exceeds the finite matrix domain".into());
    }
    Ok(projected.to_cols_array_2d())
}

#[cfg(test)]
#[test]
fn projected_shadow_uses_locked_bottom_flatten_light_and_camera_y() {
    let model = Mat4::from_translation(Vec3::new(2.0, 3.0, 7.0)).to_cols_array();
    let matrix = projected_shadow_matrix(Mat4::IDENTITY.to_cols_array_2d(), 0.25, model).unwrap();
    let camera = Mat4::from_cols_array_2d(&matrix);
    let projected = camera.transform_point3(Vec3::new(1.0, 2.0, 99.0));
    assert!((projected.x - (3.0 + f32::from_bits(0x403f_fff1))).abs() < 1e-5);
    assert!((projected.y + 5.0).abs() < 1e-5);
    assert!(projected.z.abs() < 1e-5);
}

#[cfg(test)]
fn assert_mat4_close(a: Mat4, b: Mat4) {
    for (x, y) in a.to_cols_array().into_iter().zip(b.to_cols_array()) {
        assert!((x - y).abs() < 1.0e-5, "{x} != {y}");
    }
}

#[cfg(test)]
#[test]
fn aircraft_shadow_matches_locked_sc_mf_and_keeps_viewport_anchor_separate() {
    use ra2_map_assets::preview::model3d::ModelAircraftPose3d;
    use vera20k_core::rules::locomotor_type::LocomotorKind;

    let pose = ModelAircraftPose3d {
        locomotor: LocomotorKind::Fly,
        primary_facing: 0x2345,
        secondary_facing: 0x6789,
        pitch: 0.31,
        roll: -0.17,
        considered_aircraft: true,
        ground_slope: 5,
        ground_anchor: [19.0, -7.0],
        shadow_bottom: -2.25,
    }
    .matrices()
    .unwrap();
    let source = Mat4::from_translation(Vec3::new(1.25, -3.5, 4.75)) * Mat4::from_rotation_z(0.23);
    let flatten = Mat4::from_cols(
        Vec4::X,
        Vec4::Y,
        Vec4::ZERO,
        Vec4::new(0.0, 0.0, pose.shadow_bottom, 1.0),
    );
    let viewer = pose.shadow_viewer_scale;
    assert_eq!(viewer, 0.5); // ConsideredAircraft is applied by the projection API.
    let mut screen = Mat4::from_scale(Vec3::new(viewer, viewer, 0.0));
    screen.w_axis.x = f32::from_bits(0x403f_fff1);

    // Independent transcription of locked render/model_draw.rs::shadow_camera:
    // S_c * M * F; the light X translation is not scaled by viewer.
    let expected_native = screen * pose.shadow_native * flatten * source;
    let actual_native = pose.shadow_projection_native * source;
    assert_mat4_close(expected_native, actual_native);
    let point = Vec3::new(-0.75, 2.5, 8.0);
    let expected_point = expected_native.transform_point3(point);
    let actual_point = actual_native.transform_point3(point);
    assert!(expected_point.is_finite());
    assert!(expected_point.z.abs() < 1.0e-5);
    assert!((expected_point - actual_point).length() < 1.0e-5);
    let unscaled_light = f32::from_bits(0x403f_fff1);
    assert!((screen.x_axis.x - viewer).abs() < 1.0e-6);
    assert!((screen.y_axis.y - viewer).abs() < 1.0e-6);
    assert!((screen.w_axis.x - unscaled_light).abs() < 1.0e-6);

    // Inverse native camera basis is shared by body and shadow. The screen
    // projection, not this model-space conversion, owns the Y flip.
    let mut viewport_screen = Mat4::from_scale(Vec3::new(viewer, viewer, 0.0));
    viewport_screen.w_axis.x = unscaled_light;
    let native_basis = ra2_map_voxel::vxl_raster::body_draw_matrix(
        &ra2_map_voxel::vxl_raster::VxlRenderParams::default(),
    );
    let expected_viewport =
        native_basis.inverse() * viewport_screen * pose.shadow_native * flatten * source;

    // Consume the API viewport projection once. Ground anchoring is a separate
    // caller translation and is not baked into the reusable projection matrix.
    let viewport_projection = pose.shadow_projection_viewport;
    assert_mat4_close(viewport_projection * source, expected_viewport);
    let before_anchor = aircraft_shadow_matrix(viewport_projection, source.to_cols_array());
    let anchor = native_basis.inverse()
        * Mat4::from_translation(Vec3::new(
            pose.shadow_anchor[0],
            -pose.shadow_anchor[1],
            0.0,
        ))
        * native_basis;
    let after_anchor = pose.shadow_model_matrix(source.to_cols_array());
    assert_mat4_close(before_anchor, viewport_projection * source);
    assert_mat4_close(after_anchor, anchor * before_anchor);
}

#[cfg(test)]
#[test]
fn aircraft_body_transform_uses_pose_viewport_matrix() {
    use ra2_map_assets::preview::model3d::ModelAircraftPose3d;
    use vera20k_core::rules::locomotor_type::LocomotorKind;

    let aircraft = ModelAircraftPose3d {
        locomotor: LocomotorKind::Rocket,
        primary_facing: 0x3456,
        secondary_facing: 0x1234,
        pitch: 0.42,
        roll: 0.0,
        considered_aircraft: false,
        ground_slope: 3,
        ground_anchor: [0.0, 0.0],
        shadow_bottom: -1.0,
    }
    .matrices()
    .unwrap();
    let source = Mat4::from_translation(Vec3::new(2.0, -1.0, 3.0));
    for part in 0..3 {
        let actual = aircraft_body_matrix(source.to_cols_array(), &aircraft, part).unwrap();
        assert_mat4_close(
            Mat4::from_cols_array(&actual),
            aircraft.viewport[part] * source,
        );
        assert_eq!(
            aircraft_viewer_native(&aircraft, part).unwrap(),
            aircraft.viewer_native[part].to_array(),
        );
    }
}
/// Storage identity, never a file name: two sidecars can refer to the same
/// decoded Arc. Format is part of the key (colours decode sRGB, data do not).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ImageSource {
    Embedded(usize),
    Sidecar(usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct TextureKey {
    source: ImageSource,
    srgb: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MaterialTextures {
    base: usize,
    emissive: usize,
    mask: usize,
    normal: usize,
    normal_map: bool,
}
struct UploadPlan {
    primitives: BTreeMap<(usize, usize), usize>,
    materials: BTreeMap<Option<usize>, usize>,
    images: BTreeMap<TextureKey, usize>,
    /// Same insertion slots as `materials`, including the default at slot zero.
    material_textures: Vec<MaterialTextures>,
    budget: ModelBudget,
}

/// Keep DTO slots intact even when the primitive has no GPU allocation. This
/// also makes ART source identity independent of the order of emitted draws.
/// Called only after `plan` has checked node references and ART ranges.
fn plan_instances(
    scene: &ModelScene3d,
    primitives: &BTreeMap<(usize, usize), usize>,
) -> (Vec<GpuInstance>, Vec<GpuInstance>) {
    let instances = scene
        .instances
        .iter()
        .enumerate()
        .map(|(source_instance, instance)| GpuInstance {
            node: instance.node,
            mesh: primitives
                .get(&(instance.mesh, instance.primitive))
                .copied(),
            part_slot: 0,
            source_instance,
        })
        .collect();
    let game_instances = scene.game.as_ref().map_or_else(Vec::new, |game| {
        let mut instances = Vec::with_capacity(game.instances.len());
        for (part_slot, part) in game.parts.iter().enumerate() {
            instances.extend(part.instances.clone().map(|source_instance| {
                let instance = &game.instances[source_instance];
                GpuInstance {
                    node: instance.node,
                    mesh: primitives
                        .get(&(instance.mesh, instance.primitive))
                        .copied(),
                    part_slot,
                    source_instance,
                }
            }));
        }
        instances
    });
    (instances, game_instances)
}

fn image_key(
    sidecar: Option<&ModelTexture3d>,
    embedded: Option<TextureRef>,
    srgb: bool,
) -> Option<TextureKey> {
    sidecar
        .map(|texture| ImageSource::Sidecar(Arc::as_ptr(&texture.image) as usize))
        .or_else(|| embedded.map(|texture| ImageSource::Embedded(texture.image)))
        .map(|source| TextureKey { source, srgb })
}
fn image_for_key(scene: &ModelScene3d, key: TextureKey) -> Result<&ModelImage, String> {
    match key.source {
        ImageSource::Embedded(index) => scene
            .model
            .images
            .get(index)
            .ok_or_else(|| "GLB material image index out of range".into()),
        ImageSource::Sidecar(pointer) => [
            scene.sidecars.base_color.as_ref(),
            scene.sidecars.normals.as_ref(),
            scene.sidecars.mask.as_ref(),
        ]
        .into_iter()
        .flatten()
        .find(|texture| Arc::as_ptr(&texture.image) as usize == pointer)
        .map(|texture| texture.image.as_ref())
        .ok_or_else(|| "GLB sidecar image identity is unavailable".into()),
    }
}
fn plan_material_textures(
    scene: &ModelScene3d,
    material: Option<&ModelMaterial>,
    limits: &wgpu::Limits,
    images: &mut BTreeMap<TextureKey, usize>,
    texture_bytes: &mut u64,
) -> Result<MaterialTextures, String> {
    let base = image_key(
        scene.sidecars.base_color.as_ref(),
        material.and_then(|m| m.base_color_texture),
        true,
    );
    let emissive = image_key(None, material.and_then(|m| m.emissive_texture), true);
    let normal = image_key(
        scene.sidecars.normals.as_ref(),
        material.and_then(|m| m.normal_texture),
        false,
    );
    let mask = image_key(scene.sidecars.mask.as_ref(), None, false);
    let mut allocate = |key: Option<TextureKey>, fallback| -> Result<usize, String> {
        let Some(key) = key else {
            return Ok(fallback);
        };
        if let Some(&slot) = images.get(&key) {
            return Ok(slot);
        }
        if images.len() + FALLBACK_TEXTURES >= MAX_TEXTURES {
            return Err(
                "GLB texture allocation budget exceeded (1024 including white/black/flat)".into(),
            );
        }
        let image = image_for_key(scene, key)?;
        checked_image_bytes(image.width, image.height, image.rgba.len(), limits)?;
        let bytes = mip_chain(image.width, image.height)?.bytes;
        *texture_bytes = checked_add(*texture_bytes, bytes)?;
        if *texture_bytes > MAX_BYTES {
            return Err("GLB four-channel texture payload exceeds 128 MiB".into());
        }
        let slot = images.len() + FALLBACK_TEXTURES;
        images.insert(key, slot);
        Ok(slot)
    };
    Ok(MaterialTextures {
        base: allocate(base, WHITE_TEXTURE)?,
        emissive: allocate(emissive, WHITE_TEXTURE)?,
        mask: allocate(mask, BLACK_TEXTURE)?,
        normal: allocate(normal, FLAT_TEXTURE)?,
        normal_map: normal.is_some(),
    })
}
fn validate_material(material: &ModelMaterial) -> Result<(), String> {
    if !material
        .base_color_factor
        .iter()
        .all(|x| x.is_finite() && (0.0..=1.0).contains(x))
        || !material.alpha_cutoff.is_finite()
        || !(0.0..=1.0e7).contains(&material.alpha_cutoff)
        || !material
            .emissive_factor
            .iter()
            .all(|x| x.is_finite() && (0.0..=1.0e7).contains(x))
    {
        return Err(
            "GLB base factor must be in 0..=1; emissive/cutoff finite and in 0..=1e7".into(),
        );
    }
    Ok(())
}

fn plan(scene: &ModelScene3d, limits: &wgpu::Limits) -> Result<UploadPlan, Message> {
    ModelPipeline::check_support(limits)?;
    let game_count = scene.game.as_ref().map_or(0, |game| game.instances.len());
    let instance_count = scene.instances.len().max(game_count);
    if instance_count == 0 {
        return Err("GLB has no drawable triangles".into());
    }
    if instance_count > MAX_INSTANCES {
        return Err("GLB instance count must be in 1..=4096".into());
    }
    if let Some(game) = &scene.game {
        let mut next = 0;
        if game.parts.len() > MAX_INSTANCES || game.instances.is_empty() {
            return Err("GLB ART part or instance count is invalid".into());
        }
        for part in &game.parts {
            let instances = game
                .instances
                .get(part.instances.clone())
                .ok_or("GLB ART part range exceeds the instance table")?;
            if part.instances.start != next || instances.iter().any(|i| i.part != part.part) {
                return Err(
                    "GLB ART part ranges must partition the instance table in order".into(),
                );
            }
            next = part.instances.end;
        }
        if next != game_count {
            return Err("GLB ART part ranges do not cover the instance table".into());
        }
    }
    let model = &scene.model;
    let mut primitives = BTreeMap::new();
    // Empty primitives still count toward validation/work limits, but never
    // get vertex/index buffers or generated-normal upload scratch.
    let mut validated_primitives = std::collections::BTreeSet::new();
    let mut materials = BTreeMap::from([(None, 0)]);
    let mut images = BTreeMap::new();
    let mut geometry_bytes = 0u64;
    let mut upload_scratch_bytes = 0u64;
    let raw = scene
        .instances
        .iter()
        .map(|i| (i.node, i.mesh, i.primitive, i.rest_world));
    let game = scene.game.iter().flat_map(|game| {
        game.instances
            .iter()
            .map(|i| (i.node, i.mesh, i.primitive, i.rest_world))
    });
    for (node, mesh, primitive, rest_world) in raw.chain(game) {
        let node = model
            .nodes
            .get(node)
            .ok_or("GLB instance node out of range")?;
        if node.mesh != Some(mesh) {
            return Err("GLB instance mesh does not belong to its node".into());
        }
        checked_matrices(rest_world)?;
        let key = (mesh, primitive);
        if validated_primitives.contains(&key) {
            continue;
        }
        if validated_primitives.len() >= MAX_PRIMITIVES {
            return Err("GLB unique primitive budget exceeded (4096)".into());
        }
        let primitive = model
            .meshes
            .get(mesh)
            .and_then(|mesh| mesh.primitives.get(primitive))
            .ok_or("GLB instance primitive out of range")?;
        validate_primitive(primitive)?;
        validated_primitives.insert(key);
        if let Some(index) = primitive.material {
            let material = model
                .materials
                .get(index)
                .ok_or("GLB material index out of range")?;
            if !materials.contains_key(&Some(index)) {
                if materials.len() >= MAX_MATERIALS {
                    return Err("GLB material allocation budget exceeded (2048)".into());
                }
                validate_material(material)?;
                let next = materials.len();
                materials.insert(Some(index), next);
            }
        }
        // An empty triangle list is legal, including POSITION count zero.
        // Validate attributes/materials first so skipping a draw cannot hide
        // malformed indices, mismatched counts or nonfinite input.
        if primitive.indices.is_empty() {
            continue;
        }
        let vertices = checked_size(primitive.positions.len(), VERTEX_BYTES, "vertices")?;
        let indices = checked_size(primitive.indices.len(), 4, "indices")?;
        if vertices > limits.max_buffer_size || indices > limits.max_buffer_size {
            return Err("GLB vertex/index buffer exceeds max_buffer_size".into());
        }
        // Normals: f64 accumulation + f32 output peaks at 36V bytes, then
        // output + interleaved vertices peaks at 60V. Only one primitive lives
        // in upload scratch at a time. Provided normals need just 48V.
        let scratch = checked_size(
            primitive.positions.len(),
            if primitive.normals.is_none() {
                VERTEX_BYTES + 12
            } else {
                VERTEX_BYTES
            },
            "upload scratch",
        )?;
        upload_scratch_bytes = upload_scratch_bytes.max(scratch);
        if upload_scratch_bytes > MAX_BYTES {
            return Err("GLB CPU upload scratch exceeds 128 MiB".into());
        }
        geometry_bytes = checked_add(geometry_bytes, checked_add(vertices, indices)?)?;
        if geometry_bytes > MAX_BYTES {
            return Err("GLB geometry payload exceeds 128 MiB".into());
        }
        let next = primitives.len();
        primitives.insert(key, next);
    }
    // Fail before allocating even fallbacks/uniforms. A nonempty instance
    // table does not imply renderable geometry (in either raw or ART mode).
    if primitives.is_empty() {
        return Err("GLB has no drawable triangles".into());
    }
    // Resolve effective channels only: sidecars suppress replaced embedded
    // resources, all primitive materials (including default) share their slots.
    let mut material_order: Vec<_> = materials.iter().collect();
    material_order.sort_by_key(|(_, slot)| **slot);
    let mut material_textures = Vec::with_capacity(materials.len());
    let mut texture_bytes = (FALLBACK_TEXTURES * 4) as u64;
    for (&index, _) in material_order {
        material_textures.push(plan_material_textures(
            scene,
            index.map(|index| &model.materials[index]),
            limits,
            &mut images,
            &mut texture_bytes,
        )?);
    }
    // Every format-specific chain is charged once; color/data aliases remain
    // separate. Descriptor/pass count is bounded independently of payload bytes.
    let mut mip_passes = 0usize;
    for &key in images.keys() {
        let image = image_for_key(scene, key)?;
        mip_passes = checked_mip_passes(mip_passes, mip_chain(image.width, image.height)?.levels)?;
    }
    let material_bytes = checked_size(materials.len(), MATERIAL_BYTES, "material uniforms")?;
    let stride = uniform_stride(limits)?;
    // Reserve original slots, not compacted draws: visibility and dynamic
    // offsets cannot drift when empty primitives or hidden entries are skipped.
    let callback_draws = instance_count
        .checked_mul(if scene.game.is_some() { 2 } else { 1 })
        .ok_or("callback draw slots overflow")?;
    let slab_bytes = checked_size(callback_draws, stride, "frame uniforms")?;
    if slab_bytes > limits.max_buffer_size
        || slab_bytes
            .checked_sub(stride)
            .ok_or("GLB uniform size underflow")?
            > u64::from(u32::MAX)
    {
        return Err("GLB dynamic uniform slab exceeds device/u32 offset limits".into());
    }
    let frame_bytes = checked_add(slab_bytes, MATERIAL_FRAME_BYTES)?;
    let frame_reserve = checked_size(MAX_PREPARED_DRAWS, frame_bytes, "frame reservation")?;
    let bytes = checked_add(
        checked_add(geometry_bytes, material_bytes)?,
        checked_add(texture_bytes, frame_reserve)?,
    )?;
    if bytes > MAX_BYTES {
        return Err(
            "GLB scene exceeds 128 MiB including material/texture/frame reservation".into(),
        );
    }
    let budget = ModelBudget {
        bytes,
        geometry_bytes,
        material_bytes,
        texture_bytes,
        mip_passes,
        upload_scratch_bytes,
        frame_bytes,
        primitives: primitives.len(),
        materials: materials.len(),
        textures: images.len() + FALLBACK_TEXTURES,
        instances: instance_count,
    };
    Ok(UploadPlan {
        primitives,
        materials,
        images,
        material_textures,
        budget,
    })
}

fn uniform_layout_entry(
    binding: u32,
    size: u64,
    dynamic: bool,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: NonZeroU64::new(size),
        },
        count: None,
    }
}
fn texture_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// Locked renderer generates area-weighted face sums, not per-face-normalized
/// averages. Accumulate in f64 to avoid f32 cross overflow/cancellation; retain
/// relative vertex magnitudes when narrowing (normalization occurs in WGSL).
fn generated_normals(primitive: &ModelPrimitive) -> Vec<[f32; 3]> {
    let mut sums = vec![glam::DVec3::ZERO; primitive.positions.len()];
    for triangle in primitive.indices.as_chunks::<3>().0 {
        let point = |i: usize| {
            glam::DVec3::from_array(primitive.positions[triangle[i] as usize].map(f64::from))
        };
        let face = (point(1) - point(0)).cross(point(2) - point(0));
        for &index in triangle {
            sums[index as usize] += face;
        }
    }
    // Separate exact-capacity output: IntoIter::collect can reuse the larger
    // DVec3 allocation, retaining 24V bytes while interleaving 48V vertices.
    // Explicit output keeps the advertised upload scratch bound at 60V.
    let mut normals = Vec::with_capacity(sums.len());
    for sum in sums {
        normals.push(sum.to_array().map(|x| x as f32));
    }
    normals
}
fn vertex_data(primitive: &ModelPrimitive) -> Vec<Vertex> {
    let generated = primitive
        .normals
        .is_none()
        .then(|| generated_normals(primitive));
    let normals = primitive
        .normals
        .as_ref()
        .or(generated.as_ref())
        .expect("provided or generated normals");
    primitive
        .positions
        .iter()
        .enumerate()
        .map(|(index, &position)| Vertex {
            position,
            normal: normals[index],
            uv: primitive.uvs.as_ref().map_or([0.0; 2], |v| v[index]),
            color: primitive.colors.as_ref().map_or([1.0; 4], |v| v[index]),
        })
        .collect()
}
fn srgb_byte_to_linear(value: u8) -> f32 {
    let c = f32::from(value) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}
#[cfg(test)]
fn material_frame_uniform(options: &ModelMaterialOptions) -> MaterialFrameUniform {
    material_frame_uniform_for_style(options, Style3d::Unlit)
}
fn material_frame_uniform_for_style(
    options: &ModelMaterialOptions,
    style: Style3d,
) -> MaterialFrameUniform {
    let game = (style == Style3d::Game)
        .then_some(options.game_lighting.as_ref())
        .flatten();
    MaterialFrameUniform {
        flags: [
            u32::from(options.house_ramp.is_some()),
            u32::from(game.is_some_and(|g| g.mode == GameModelLightMode::Diffuse)),
            0,
            0,
        ],
        ramp: options.house_ramp.map_or([[0.0; 4]; 16], |ramp| {
            ramp.map(|c| {
                [
                    srgb_byte_to_linear(c[0]),
                    srgb_byte_to_linear(c[1]),
                    srgb_byte_to_linear(c[2]),
                    1.0,
                ]
            })
        }),
        native_from_preview: game
            .map_or(Mat4::IDENTITY.to_cols_array_2d(), |g| g.native_from_preview),
        pages: std::array::from_fn(|v| {
            std::array::from_fn(|c| game.map_or(0.0, |g| g.page_brightness[v * 4 + c]))
        }),
    }
}

fn checked_add(a: u64, b: u64) -> Result<u64, String> {
    a.checked_add(b)
        .ok_or_else(|| "GLB byte budget overflow".into())
}
fn checked_size(count: usize, stride: u64, what: &str) -> Result<u64, String> {
    u64::try_from(count)
        .ok()
        .and_then(|n| n.checked_mul(stride))
        .ok_or_else(|| format!("GLB {what} byte size overflow"))
}
fn uniform_stride(limits: &wgpu::Limits) -> Result<u64, String> {
    let alignment = u64::from(limits.min_uniform_buffer_offset_alignment);
    if alignment == 0 {
        return Err("GLB uniform alignment is zero".into());
    }
    checked_add(UNIFORM_BYTES, alignment - 1).map(|n| n / alignment * alignment)
}
fn checked_image_bytes(
    width: u32,
    height: u32,
    len: usize,
    limits: &wgpu::Limits,
) -> Result<u64, String> {
    if width == 0
        || height == 0
        || width > limits.max_texture_dimension_2d
        || height > limits.max_texture_dimension_2d
    {
        return Err("GLB base image dimensions exceed device limits or are zero".into());
    }
    let row = width
        .checked_mul(4)
        .ok_or("GLB base image row size overflow")?;
    let bytes = u64::from(row)
        .checked_mul(u64::from(height))
        .ok_or("GLB base image byte size overflow")?;
    if bytes > MAX_BYTES || u64::try_from(len).ok() != Some(bytes) {
        return Err("GLB base image must be exact decoded straight RGBA8 within 128 MiB".into());
    }
    Ok(bytes)
}
fn finite_values(values: impl IntoIterator<Item = f32>, bound: f32) -> bool {
    values
        .into_iter()
        .all(|x| x.is_finite() && x.abs() <= bound)
}
fn validate_primitive(p: &ModelPrimitive) -> Result<(), String> {
    let count = p.positions.len();
    if count > u32::MAX as usize
        || p.indices.len() > u32::MAX as usize
        || !p.indices.len().is_multiple_of(3)
        || p.indices.iter().any(|&i| i as usize >= count)
        || !finite_values(p.positions.iter().flatten().copied(), 1.0e7)
        || p.normals
            .as_ref()
            .is_some_and(|v| v.len() != count || !finite_values(v.iter().flatten().copied(), 1.0e7))
        || p.uvs
            .as_ref()
            .is_some_and(|v| v.len() != count || !finite_values(v.iter().flatten().copied(), 1.0e7))
        || p.colors.as_ref().is_some_and(|v| {
            v.len() != count
                || !v
                    .iter()
                    .flatten()
                    .all(|x| x.is_finite() && (0.0..=1.0).contains(x))
        })
    {
        return Err("GLB primitive has invalid attributes, indices or triangle count".into());
    }
    Ok(())
}

type Matrix = [[f32; 4]; 4];
/// Raw glTF Y-up -> parent's preview Z-up: (x,y,z) -> (z,x,y).
/// Multiply BEFORE node world matrices; no scaling or origin translation.
/// Assets must apply this same permutation to rest/animated bounds corners.
pub(super) fn model_to_preview_matrix() -> Matrix {
    [
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}
fn checked_matrices(value: [f32; 16]) -> Result<(Matrix, Matrix), String> {
    if !finite_values(value, 1.0e7)
        || [3, 7, 11].into_iter().any(|i| value[i].abs() >= 1.0e-5)
        || (value[15] - 1.0).abs() >= 1.0e-5
    {
        return Err("GLB node transform must be finite, affine and within 1e7".into());
    }
    checked_preview_matrices(
        Mat4::from_cols_array_2d(&model_to_preview_matrix()) * Mat4::from_cols_array(&value),
    )
}

fn checked_preview_matrices(model: Mat4) -> Result<(Matrix, Matrix), String> {
    // Double precision prevents determinant/inverse overflow for otherwise
    // valid nonuniform f32 scales. Positive common normalization preserves all
    // normal directions (including reflections) before narrowing to WGSL f32.
    let linear =
        glam::DMat3::from_cols_array(&Mat3::from_mat4(model).to_cols_array().map(f64::from));
    let determinant = linear.determinant();
    if determinant == 0.0 || !determinant.is_finite() {
        return Err("GLB node transform is singular".into());
    }
    let normal = linear.inverse().transpose();
    let values = normal.to_cols_array();
    let scale = values.into_iter().map(f64::abs).fold(0.0, f64::max);
    if !normal.is_finite() || scale == 0.0 {
        return Err("GLB node transform has no finite inverse-transpose".into());
    }
    let bounded = Mat3::from_cols_array(&values.map(|x| (x / scale) as f32));
    Ok((
        model.to_cols_array_2d(),
        Mat4::from_mat3(bounded).to_cols_array_2d(),
    ))
}

/// Native initialization output, deliberately NOT normalized/rebuilt from angles.
fn native_model_light() -> [f32; 3] {
    [0xbeff_ffed, 0xbf35_04e6, 0x3eff_ffed].map(f32::from_bits)
}
fn checked_game_affine(value: Matrix) -> Result<Mat4, String> {
    if !finite_values(value.into_iter().flatten(), 1.0e7)
        || [value[0][3], value[1][3], value[2][3]] != [0.0; 3]
        || value[3][3] != 1.0
    {
        return Err("GLB Game native_from_preview must be finite exact affine within 1e7".into());
    }
    let matrix = Mat4::from_cols_array_2d(&value);
    let determinant = Mat3::from_mat4(matrix).determinant();
    if !determinant.is_finite() || determinant.abs() <= f32::EPSILON {
        return Err("GLB Game native basis is singular or outside core inverse domain".into());
    }
    Ok(matrix)
}
fn checked_game_options(
    style: Style3d,
    options: &ModelMaterialOptions,
) -> Result<Option<&GameModelLighting>, String> {
    if style != Style3d::Game {
        return Ok(None);
    }
    let game = options
        .game_lighting
        .as_ref()
        .ok_or("Raw GLB Game requires explicit native lighting semantics (no Studio fallback)")?;
    checked_game_affine(game.native_from_preview)?;
    let view = glam::Vec3::from_array(game.draw_viewer_native);
    if !view.is_finite()
        || (view.length_squared() - 1.0).abs() > 1.0e-5
        || (view + glam::Vec3::from_array(native_model_light())).length_squared() < 1.0e-6
    {
        return Err(
            "GLB Game draw viewer must be unit native direction with nondegenerate halfway".into(),
        );
    }
    // Finite bounded multiplier, no monotonicity/page-8/coverage normalization.
    // The limit covers the maximum ratio from valid palette entries.
    // A caller must expand short VPLs.
    if !game
        .page_brightness
        .iter()
        .all(|b| b.is_finite() && (0.0..=131_072.0).contains(b))
    {
        return Err(
            "GLB Game requires exactly 32 finite page brightness values within 0..=131072".into(),
        );
    }
    Ok(Some(game))
}
fn checked_game_matrices(
    value: [f32; 16],
    game: &GameModelLighting,
    already_in_preview: bool,
) -> Result<(Matrix, Matrix), String> {
    if [value[3], value[7], value[11]] != [0.0; 3] || value[15] != 1.0 {
        return Err("GLB Game node transform must be exact affine".into());
    }
    let model = if already_in_preview {
        if !finite_values(value, 1.0e7) {
            return Err("GLB ART world transform must be finite and within 1e7".into());
        }
        Mat4::from_cols_array(&value).to_cols_array_2d()
    } else {
        checked_matrices(value)?.0
    };
    let full =
        Mat4::from_cols_array_2d(&game.native_from_preview) * Mat4::from_cols_array_2d(&model);
    let linear = Mat3::from_mat4(full);
    let determinant = linear.determinant();
    // Core falls back to identity outside this determinant domain. Game opt-in
    // fails closed instead: never invent an identity normal matrix.
    if !full.is_finite() || !determinant.is_finite() || determinant.abs() <= f32::EPSILON {
        return Err("GLB Game full native/node transform outside core inverse domain".into());
    }
    let normal = linear.inverse().transpose();
    if !normal.is_finite()
        || !normal
            .to_cols_array()
            .into_iter()
            .all(|v| v.abs() <= 1.0e12 && (v == 0.0 || v.abs() >= 1.0e-30))
    {
        return Err("GLB Game unscaled inverse-transpose overflows/underflows valid domain".into());
    }
    // UNscaled f32 inverse-transpose preserves the locked shader's
    // n / max(length(n), 1e-6), including transformed normals below epsilon.
    Ok((model, Mat4::from_mat3(normal).to_cols_array_2d()))
}
/// Local visual/shadow bounds, deliberately separate from core mesh/part bounds.
fn drawable_bounds(primitive: &ModelPrimitive) -> Option<ModelBounds> {
    if primitive.indices.is_empty() {
        return None;
    }
    let (&first, rest) = primitive.positions.split_first()?;
    let mut bounds = ModelBounds {
        min: first,
        max: first,
    };
    for point in rest {
        for axis in 0..3 {
            bounds.min[axis] = bounds.min[axis].min(point[axis]);
            bounds.max[axis] = bounds.max[axis].max(point[axis]);
        }
    }
    Some(bounds)
}

fn vertex_bounds(vertices: &[Vertex]) -> ([f32; 3], [f32; 3]) {
    let mut position = [0.0f32; 3];
    let mut normal = [0.0f32; 3];
    for v in vertices {
        for c in 0..3 {
            position[c] = position[c].max(v.position[c].abs());
            normal[c] = normal[c].max(v.normal[c].abs());
        }
    }
    (position, normal)
}
fn checked_game_product(
    matrix: Mat4,
    bound: [f32; 3],
    point: bool,
    cap: f64,
) -> Result<(), String> {
    if !matrix.is_finite() || !bound.iter().all(|v| v.is_finite()) {
        return Err("GLB Game nonfinite vertex/product bound".into());
    }
    let cols = matrix.to_cols_array_2d();
    for row in 0..4 {
        let limit = (0..3)
            .map(|c| f64::from(cols[c][row]).abs() * f64::from(bound[c]))
            .sum::<f64>()
            + if point {
                f64::from(cols[3][row]).abs()
            } else {
                0.0
            };
        if limit > cap || (limit > 0.0 && limit < 1.0e-30) {
            return Err("GLB Game vertex/product bounds overflow/underflow valid domain".into());
        }
    }
    Ok(())
}
fn checked_game_products(
    mesh: &GpuMesh,
    model: Matrix,
    normal: Matrix,
    game: &GameModelLighting,
    vp: Mat4,
) -> Result<(), String> {
    let model = Mat4::from_cols_array_2d(&model);
    checked_game_product(model, mesh.position_bound, true, 1.0e9)?;
    checked_game_product(
        Mat4::from_cols_array_2d(&game.native_from_preview) * model,
        mesh.position_bound,
        true,
        1.0e9,
    )?;
    checked_game_product(
        Mat4::from_cols_array_2d(&normal),
        mesh.normal_bound,
        false,
        1.0e12,
    )?;
    let clip = vp * model;
    checked_game_product(clip, mesh.position_bound, true, 1.0e12)?;
    // Conservative whole-primitive positive-w bound. No crossing eye plane or
    // near-zero perspective divide in the explicitly supported Game domain.
    let c = clip.to_cols_array_2d();
    let w_min = f64::from(c[3][3])
        - (0..3)
            .map(|i| f64::from(c[i][3]).abs() * f64::from(mesh.position_bound[i]))
            .sum::<f64>();
    if w_min < 1.0e-6 {
        return Err("GLB Game geometry crosses/approaches inspection eye plane".into());
    }
    Ok(())
}

fn material_uniform(material: Option<&ModelMaterial>) -> MaterialUniform {
    let Some(material) = material else {
        return MaterialUniform {
            factor: [1.0; 4],
            alpha: [0.0; 4],
            emissive: [0.0; 4],
            flags: [0; 4],
        };
    };
    // Locked core treats BLEND as >= half coverage. Real translucent blending
    // needs a separate ordered, non-depth-writing pipeline in a later phase.
    let (mode, cutoff) = match material.alpha_mode {
        AlphaMode::Opaque => (0.0, 0.0),
        AlphaMode::Mask => (1.0, material.alpha_cutoff),
        AlphaMode::Blend => (1.0, 0.5),
    };
    MaterialUniform {
        factor: material.base_color_factor,
        alpha: [mode, cutoff, 0.0, 0.0],
        emissive: [
            material.emissive_factor[0],
            material.emissive_factor[1],
            material.emissive_factor[2],
            0.0,
        ],
        flags: [0; 4],
    }
}

/// Floor-halved NPOT chain, including level zero. Thin textures approach 2x,
/// NOT 4/3. No image allocation/codec is involved in this arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MipChain {
    levels: u32,
    bytes: u64,
}
fn mip_chain(mut width: u32, mut height: u32) -> Result<MipChain, String> {
    if width == 0 || height == 0 {
        return Err("GLB mip dimensions must be nonzero".into());
    }
    let mut bytes = 0u64;
    let mut levels = 0;
    loop {
        let level = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|n| n.checked_mul(4))
            .ok_or("GLB mip byte size overflow")?;
        bytes = checked_add(bytes, level)?;
        levels += 1;
        if width == 1 && height == 1 {
            break;
        }
        width = (width / 2).max(1);
        height = (height / 2).max(1);
    }
    Ok(MipChain { levels, bytes })
}
fn checked_mip_passes(current: usize, levels: u32) -> Result<usize, String> {
    let count = current
        .checked_add(
            levels
                .checked_sub(1)
                .ok_or("GLB mip levels must be nonzero")? as usize,
        )
        .ok_or("GLB mip pass count overflow")?;
    if count > MAX_MIP_PASSES {
        return Err("GLB mip descriptor/pass budget exceeded (8192)".into());
    }
    Ok(count)
}
fn mip_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    shader: &wgpu::ShaderModule,
    srgb: bool,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("GLB mip pipeline layout"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("GLB linear alpha-weighted reduction to RGBA8"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_mip"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(if srgb { "fs_color" } else { "fs_data" }),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: if srgb {
                    wgpu::TextureFormat::Rgba8UnormSrgb
                } else {
                    wgpu::TextureFormat::Rgba8Unorm
                },
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mip_layout: &wgpu::BindGroupLayout,
    width: u32,
    height: u32,
    rgba: &[u8],
    srgb: bool,
) -> GpuTexture {
    // Colour views decode RGB once; linear data views do not. Alpha is linear.
    // Input is worker-decoded straight RGBA8. No PNG/codec work here.
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("GLB decoded colour/data (straight alpha, full mip chain)"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: mip_chain(width, height)
            .expect("preflighted mip dimensions")
            .levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: if srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        },
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | if cfg!(test) {
                wgpu::TextureUsages::COPY_SRC
            } else {
                wgpu::TextureUsages::empty()
            },
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue.write_texture(
        texture.as_image_copy(),
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        texture.size(),
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut mip_jobs = Vec::with_capacity((texture.mip_level_count() - 1) as usize);
    for level in 1..texture.mip_level_count() {
        let source = texture.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: level - 1,
            mip_level_count: Some(1),
            ..Default::default()
        });
        let target = texture.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: level,
            mip_level_count: Some(1),
            ..Default::default()
        });
        let source = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GLB mip previous-level binding"),
            layout: mip_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&source),
            }],
        });
        mip_jobs.push(MipJob { source, target });
    }
    GpuTexture {
        _texture: texture,
        view,
        srgb,
        mip_jobs,
    }
}

#[cfg(test)]
#[path = "asset_preview3d_model_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "asset_preview3d_model_mip_tests.rs"]
mod mip_tests;

#[cfg(test)]
#[path = "asset_preview3d_model_game_tests.rs"]
mod game_tests;

#[cfg(test)]
#[path = "asset_preview3d_model_empty_tests.rs"]
mod empty_tests;

#[cfg(test)]
#[test]
fn aircraft_shadow_roundtrips_native_screen_geometry_and_anchor() {
    use ra2_map_assets::preview::model3d::ModelAircraftPose3d;
    use ra2_map_voxel::vxl_raster::{VxlRenderParams, body_draw_matrix};
    use vera20k_core::rules::locomotor_type::LocomotorKind;
    let basis = body_draw_matrix(&VxlRenderParams::default());
    let screen = |v: Vec3| {
        let p = basis.transform_point3(v);
        [p.x, -p.y]
    };
    let local = Mat4::from_translation(Vec3::new(7., -4., 2.)) * Mat4::from_rotation_z(0.31);
    let vertex = Vec3::new(-2., 5., 9.);
    for anchor in [[0., 0.], [13., 29.], [-7., -19.]] {
        let input = ModelAircraftPose3d {
            locomotor: LocomotorKind::Fly,
            primary_facing: 0,
            secondary_facing: 0x6000,
            pitch: 0.2,
            roll: -0.3,
            considered_aircraft: true,
            ground_slope: 3,
            ground_anchor: anchor,
            shadow_bottom: -2.,
        };
        let pose = input.matrices().unwrap();
        let mut flat = Mat4::from_scale(Vec3::new(1., 1., 0.));
        flat.w_axis.z = -2.;
        let mut scale = Mat4::from_scale(Vec3::new(0.5, 0.5, 0.));
        scale.w_axis.x = f32::from_bits(0x403f_fff1);
        let native = scale
            * body_draw_matrix(&VxlRenderParams {
                facing: 96,
                slope_type: 3,
                ..Default::default()
            })
            * flat
            * local;
        let expected_camera = native.transform_point3(vertex);
        let actual = screen(
            pose.shadow_model_matrix(local.to_cols_array())
                .transform_point3(vertex),
        );
        let expected = [
            expected_camera.x + anchor[0],
            -expected_camera.y + anchor[1],
        ];
        for axis in 0..2 {
            assert!(
                (actual[axis] - expected[axis]).abs() < 0.0001,
                "anchor={anchor:?}, screen={actual:?}, expected={expected:?}"
            );
        }
    }
}
