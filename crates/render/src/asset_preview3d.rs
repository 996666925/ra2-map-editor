//! True geometry preview sharing eframe's Device/Queue. Prepare renders an
//! independent RGBA8 + Depth24PlusStencil8 target; paint only composites it.
//! Game shading reuses native normal-index -> VPL pages, NOT native raster.
use glam::{Mat3, Mat4, Vec3};
use ra2_map_assets::preview::scene3d::{Part3d, PartRole3d, Scene3d};
use ra2_map_i18n::{Message, deferred, tr};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
};
use wgpu::util::DeviceExt;

#[path = "asset_preview3d_model.rs"]
mod model;

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const MAX_EDGE: u32 = 4096;
const MAX_PIXELS: u64 = 16_000_000;
const GEOMETRY_BUDGET: u64 = 128 * 1024 * 1024;
const TARGET_BUDGET: u64 = 256 * 1024 * 1024;
const MAX_SCENES: usize = 8;
const MAX_TARGETS: usize = 8;
const MAX_PARTS: usize = 256;
const MAX_READBACKS: usize = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Style3d {
    Game = 0,
    #[default]
    Studio = 1,
    Unlit = 2,
    Normals = 3,
}

/// Immutable viewport inputs. Column-major matrices, WebGPU 0..1 clip depth
/// (glam's perspective_rh, NOT perspective_rh_gl).
#[derive(Clone, Debug)]
pub struct Frame3d {
    pub scene: Arc<Scene3d>,
    pub view_projection: [[f32; 4]; 4],
    pub eye: [f32; 3],
    pub frame_index: usize,
    /// GLB animation clip and real seconds; None displays literal rest transforms.
    pub model_clip: Option<usize>,
    pub model_seconds: f32,
    /// None: raw default-scene instances; Some: ART named parts in voxel units.
    /// One frame per metadata part in order. A None slot means literal rest.
    pub model_game_frames: Option<Vec<Option<u32>>>,
    /// Include the binary bottom projection in ART Game views. Disable for body-only comparisons.
    pub model_shadows: bool,
    pub model_ground_pose: Option<ra2_map_assets::preview::model3d::ModelGroundPose3d>,
    /// Optional native aircraft pose for GLB ART/Game draws only.
    pub model_aircraft_pose: Option<ra2_map_assets::preview::model3d::ModelAircraftPose3d>,
    /// Missing entries mean visible; extra entries ignored.
    pub visible: Vec<bool>,
    pub turret_yaw: f32,
    pub barrel_pitch: f32,
    pub style: Style3d,
    /// Native house scheme HSV bytes, NOT RGB. Applied after VPL shading.
    pub remap: Option<[u8; 3]>,
    pub grid: bool,
    pub axes: bool,
    /// Straight-alpha sRGB, internally stored premultiplied for egui.
    pub background: [f32; 4],
    /// Physical pixels, proportionally reduced to fixed/device caps.
    pub size: [u32; 2],
    /// World-space direction FROM a face TOWARDS the Studio main light.
    pub light_direction: [f32; 3],
    pub light_intensity: f32,
    pub ambient: f32,
}

/// Exact GPU pose, also usable by caller-side fit bounds. Parts loop over
/// their own real HVA frames; missing/invalid/singular poses become identity.
/// Rz(yaw) * [Ry(pitch)] * HVA, around raw origins. No guessed ART mounts.
pub fn part_matrix(
    part: &Part3d,
    frame_index: usize,
    turret_yaw: f32,
    barrel_pitch: f32,
) -> [[f32; 4]; 4] {
    let pose = part
        .poses
        .get(frame_index.checked_rem(part.poses.len()).unwrap_or(0));
    let pose = pose
        .map(Mat4::from_cols_array_2d)
        .filter(safe_pose)
        .unwrap_or(Mat4::IDENTITY);
    (Mat4::from_cols_array_2d(&role_matrix(part.role, turret_yaw, barrel_pitch)) * pose)
        .to_cols_array_2d()
}

/// The same role-only transform used by rendering, without HVA. Apply this to
/// all eight corners of Part3d::animation_bounds for animation-stable fitting.
/// Angles are radians; nonfinite angles become zero, as in `part_matrix`.
pub fn role_matrix(role: PartRole3d, turret_yaw: f32, barrel_pitch: f32) -> [[f32; 4]; 4] {
    match role {
        PartRole3d::Body => Mat4::IDENTITY,
        PartRole3d::Turret => Mat4::from_rotation_z(finite_angle(turret_yaw)),
        PartRole3d::Barrel => {
            Mat4::from_rotation_z(finite_angle(turret_yaw))
                * Mat4::from_rotation_y(finite_angle(barrel_pitch))
        }
    }
    .to_cols_array_2d()
}

fn finite_angle(x: f32) -> f32 {
    if x.is_finite() {
        x.rem_euclid(std::f32::consts::TAU)
    } else {
        0.0
    }
}
fn safe_pose(m: &Mat4) -> bool {
    let linear = Mat3::from_mat4(*m);
    m.to_cols_array()
        .iter()
        .all(|x| x.is_finite() && x.abs() <= 1.0e7)
        && m.x_axis.w.abs() < 1.0e-5
        && m.y_axis.w.abs() < 1.0e-5
        && m.z_axis.w.abs() < 1.0e-5
        && (m.w_axis.w - 1.0).abs() < 1.0e-5
        && linear.determinant().abs() > 1.0e-8
        && linear.inverse().is_finite()
}
/// Native LUTs use the engine's camera/facing-zero draw basis and role pose,
/// NEVER section HVA (including its rotation/reflection). The inspector orbit
/// camera is deliberately independent of the fixed native Game lighting.
fn lighting_rotation(role: PartRole3d, yaw: f32, pitch: f32) -> Mat3 {
    let native = ra2_map_voxel::vxl_raster::body_draw_matrix(
        &ra2_map_voxel::vxl_raster::VxlRenderParams::default(),
    );
    Mat3::from_mat4(native * Mat4::from_cols_array_2d(&role_matrix(role, yaw, pitch)))
}

/// One positive common scale preserves every transformed normal's direction.
/// Bounding the matrix before upload also prevents large finite input normals
/// from overflowing the vertex-stage matrix product.
fn normal_matrix(model: Mat4) -> Mat4 {
    let inverse = Mat3::from_mat4(model).inverse().transpose();
    let scale = inverse
        .to_cols_array()
        .into_iter()
        .map(f32::abs)
        .fold(0.0, f32::max);
    Mat4::from_mat3(inverse * scale.recip())
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
    game_normal: [f32; 3],
    color_index: u32,
    normal_index: u32,
}
const VERTEX_ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Uint32, 4 => Uint32];
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct AuxiliaryVertex {
    position: [f32; 3],
    color: [f32; 4],
}
const AUX_ATTRS: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
    view_projection: [[f32; 4]; 4],
    model: [[f32; 4]; 4],
    normal_model: [[f32; 4]; 4],
    eye: [f32; 4],
    light: [f32; 4],
    ambient: [f32; 4],
    options: [u32; 4], // style, VPL page count, remap enabled, unused
    pages: [[u32; 4]; 64],
    ramp: [[u32; 4]; 4],
}
type LightingCache = Option<((u8, [u32; 9]), [u8; 256])>;
struct GpuPart {
    lighting: Mutex<LightingCache>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}
struct GpuScene {
    model: Option<model::GpuModel>,
    source: Weak<Scene3d>,
    parts: Vec<Option<GpuPart>>,
    tables: wgpu::Buffer,
    auxiliary: wgpu::Buffer,
    grid_count: u32,
    axes_count: u32,
    bytes: u64,
}
struct Target {
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    _depth: wgpu::Texture,
    depth_view: wgpu::TextureView,
    quad_bind: wgpu::BindGroup,
    size: [u32; 2],
    bytes: u64,
}
#[derive(Default)]
struct Cache {
    scenes: Vec<Arc<GpuScene>>,
    targets: Vec<Arc<Target>>,
    #[cfg(test)]
    cleanup_probe: Option<Arc<()>>,
}
impl Cache {
    fn clear(&mut self) {
        self.scenes.clear();
        self.targets.clear();
        #[cfg(test)]
        {
            self.cleanup_probe = None;
        }
    }
}
// A single persistent worker owns only the receiver and shared cache state.
// It cannot keep Renderer3d (or its sender) alive. One queued wake coalesces any
// number of requests; unlike a guard handoff, progress needs no later UI frame.
fn spawn_cleanup_worker(
    cache: Arc<Mutex<Cache>>,
    pending: Arc<AtomicBool>,
) -> Result<SyncSender<()>, String> {
    spawn_cleanup_worker_with(cache, pending, |task| {
        std::thread::Builder::new()
            .name("3d-preview-cache-cleanup".into())
            .spawn(task)
            .map(|_| ())
    })
}

fn spawn_cleanup_worker_with(
    cache: Arc<Mutex<Cache>>,
    pending: Arc<AtomicBool>,
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
) -> Result<SyncSender<()>, String> {
    let (wake, receiver) = mpsc::sync_channel(1);
    spawn(Box::new(move || {
        cleanup_worker(cache, pending, receiver, || {}, || {});
    }))
    .map_err(|error| format!("Unable to start 3D cache cleanup worker: {error}"))?;
    Ok(wake)
}

// Hooks are local deterministic test seams; production uses no-ops. Only this
// background thread may wait for the mutex. Each received wake services once.
fn cleanup_worker(
    cache: Arc<Mutex<Cache>>,
    pending: Arc<AtomicBool>,
    receiver: Receiver<()>,
    mut after_take: impl FnMut(),
    mut after_unlock: impl FnMut(),
) {
    while receiver.recv().is_ok() {
        let mut guard = cache.lock().unwrap_or_else(|error| error.into_inner());
        let requested = pending.swap(false, Ordering::AcqRel);
        after_take();
        // A wake already consumed by the fast path must not evict a newer
        // prepare. Later requests enqueue another wake even while we hold lock.
        if requested {
            guard.clear();
        }
        drop(guard);
        after_unlock();
    }
}

fn request_cache_clear(
    cache: &Mutex<Cache>,
    pending: &AtomicBool,
    wake: &SyncSender<()>,
) -> Result<(), String> {
    pending.store(true, Ordering::Release);
    // Notify even when pending was already true. A request after the worker's
    // swap, but before unlock, then leaves a wake for its next recv iteration.
    let notified = match wake.try_send(()) {
        Ok(()) | Err(TrySendError::Full(())) => Ok(()),
        Err(TrySendError::Disconnected(())) => {
            Err("3D cache cleanup worker disconnected".to_owned())
        }
    };
    let guard = match cache.try_lock() {
        Ok(guard) => Some(guard),
        Err(std::sync::TryLockError::Poisoned(error)) => Some(error.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    };
    if let Some(mut guard) = guard
        && pending.swap(false, Ordering::AcqRel)
    {
        guard.clear();
    }
    notified
}

/// Nonblocking application-owned cache accounting. This is not driver VRAM
/// residency and does not count callbacks already holding detached leases.
#[derive(Clone, Copy, Debug, Default, serde::Serialize, PartialEq, Eq)]
pub struct ResourceStats3d {
    pub scenes: usize,
    pub targets: usize,
    pub geometry_bytes: u64,
    pub target_bytes: u64,
    pub readbacks: usize,
    pub clear_pending: bool,
}

pub struct Renderer3d {
    model: Result<model::ModelPipeline, Message>,
    geometry: wgpu::RenderPipeline,
    auxiliary: wgpu::RenderPipeline,
    quad: wgpu::RenderPipeline,
    geometry_layout: wgpu::BindGroupLayout,
    quad_layout: wgpu::BindGroupLayout,
    quad_options: wgpu::Buffer,
    sampler: wgpu::Sampler,
    cache: Arc<Mutex<Cache>>,
    clear_requested: Arc<AtomicBool>,
    cleanup_wake: SyncSender<()>,
    error: Mutex<Option<String>>,
    readbacks: Arc<AtomicUsize>,
}
impl Renderer3d {
    /// Allocation-free preflight for the exact device used by egui. Call before
    /// installing the 3D UI; failures should disable 3D, not start another device.
    /// Checks guaranteed format support conservatively, not adapter-only extras.
    pub fn check_support(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        Self::check_support_limits(&device.limits(), device.features(), target_format)
    }

    /// Pure counterpart for device selection and regression tests. Scene-sized
    /// allocations are still checked independently by `prepare`.
    pub fn check_support_limits(
        limits: &wgpu::Limits,
        features: wgpu::Features,
        target_format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        let required = [
            ("max_bind_groups", u64::from(limits.max_bind_groups), 1),
            (
                "max_bindings_per_bind_group",
                u64::from(limits.max_bindings_per_bind_group),
                3,
            ),
            (
                "max_storage_buffers_per_shader_stage",
                u64::from(limits.max_storage_buffers_per_shader_stage),
                1,
            ),
            (
                "max_uniform_buffers_per_shader_stage",
                u64::from(limits.max_uniform_buffers_per_shader_stage),
                1,
            ),
            (
                "max_sampled_textures_per_shader_stage",
                u64::from(limits.max_sampled_textures_per_shader_stage),
                1,
            ),
            (
                "max_samplers_per_shader_stage",
                u64::from(limits.max_samplers_per_shader_stage),
                1,
            ),
            (
                "max_uniform_buffer_binding_size",
                limits.max_uniform_buffer_binding_size,
                std::mem::size_of::<Uniform>() as u64,
            ),
            (
                "max_storage_buffer_binding_size",
                limits.max_storage_buffer_binding_size,
                1024,
            ),
            (
                "max_buffer_size",
                limits.max_buffer_size,
                std::mem::size_of::<Uniform>() as u64,
            ),
            (
                "max_vertex_buffers",
                u64::from(limits.max_vertex_buffers),
                1,
            ),
            (
                "max_vertex_attributes",
                u64::from(limits.max_vertex_attributes),
                5,
            ),
            (
                "max_vertex_buffer_array_stride",
                u64::from(limits.max_vertex_buffer_array_stride),
                std::mem::size_of::<Vertex>() as u64,
            ),
            (
                "max_inter_stage_shader_variables",
                u64::from(limits.max_inter_stage_shader_variables),
                5,
            ),
            (
                "max_texture_dimension_2d",
                u64::from(limits.max_texture_dimension_2d),
                1,
            ),
            (
                "max_color_attachments",
                u64::from(limits.max_color_attachments),
                1,
            ),
            (
                "max_color_attachment_bytes_per_sample",
                u64::from(limits.max_color_attachment_bytes_per_sample),
                8,
            ),
        ];
        for (name, actual, minimum) in required {
            if actual < minimum {
                return Err(format!(
                    "3D preview requires {name} >= {minimum}; device has {actual}"
                ));
            }
        }
        // This compositor emits float color and enables premultiplied blending.
        // Restrict host targets to egui's ordinary 8-bit RGBA/BGRA surfaces.
        if !matches!(
            target_format,
            wgpu::TextureFormat::Rgba8Unorm
                | wgpu::TextureFormat::Rgba8UnormSrgb
                | wgpu::TextureFormat::Bgra8Unorm
                | wgpu::TextureFormat::Bgra8UnormSrgb
        ) {
            return Err(format!(
                "3D preview unsupported egui target format: {target_format:?}"
            ));
        }
        for format in [
            COLOR,
            wgpu::TextureFormat::Depth24PlusStencil8,
            target_format,
        ] {
            let support = format.guaranteed_format_features(features);
            if !support
                .allowed_usages
                .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
            {
                return Err(format!("3D preview format is not renderable: {format:?}"));
            }
        }
        Ok(())
    }

    /// Graceful construction: validates before creating ANY GPU resources.
    pub fn try_new(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
    ) -> Result<Self, String> {
        Self::check_support(device, target_format)?;
        Self::new_supported(device, target_format)
    }

    /// Host's single-sample egui pass; no private device/queue is created.
    /// Prefer `try_new` for UI initialization. Panics on unsupported devices
    /// or cleanup worker startup failure. Device preflight precedes GPU creation.
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        Self::try_new(device, target_format).expect("unsupported 3D preview device")
    }

    fn new_supported(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
    ) -> Result<Self, String> {
        let geometry_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("3D scene bindings"),
            entries: &[
                buffer_binding(
                    0,
                    wgpu::BufferBindingType::Uniform,
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    std::mem::size_of::<Uniform>() as u64,
                ),
                buffer_binding(
                    1,
                    wgpu::BufferBindingType::Storage { read_only: true },
                    wgpu::ShaderStages::FRAGMENT,
                    1024,
                ),
            ],
        });
        let quad_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("3D composite bindings"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                buffer_binding(
                    2,
                    wgpu::BufferBindingType::Uniform,
                    wgpu::ShaderStages::FRAGMENT,
                    16,
                ),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("3D geometry + guides"),
            source: wgpu::ShaderSource::Wgsl(include_str!("asset_preview3d.wgsl").into()),
        });
        let quad_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("3D composite"),
            source: wgpu::ShaderSource::Wgsl(include_str!("asset_preview3d_quad.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("3D geometry layout"),
            bind_group_layouts: &[Some(&geometry_layout)],
            immediate_size: 0,
        });
        let make_pipeline = |label, vs, fs, vertex: wgpu::VertexBufferLayout<'_>, topology| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    buffers: &[Some(vertex)],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology,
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
            })
        };
        let geometry = make_pipeline(
            "3D triangles",
            "vs_geometry",
            "fs_geometry",
            wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &VERTEX_ATTRS,
            },
            wgpu::PrimitiveTopology::TriangleList,
        );
        let auxiliary = make_pipeline(
            "3D depth-tested world guides",
            "vs_auxiliary",
            "fs_auxiliary",
            wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<AuxiliaryVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &AUX_ATTRS,
            },
            wgpu::PrimitiveTopology::LineList,
        );
        let quad_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("3D composite layout"),
            bind_group_layouts: &[Some(&quad_layout)],
            immediate_size: 0,
        });
        let quad = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("3D composite (no egui depth writes)"),
            layout: Some(&quad_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &quad_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &quad_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let quad_options = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3D target color space"),
            contents: bytemuck::cast_slice(&[u32::from(target_format.has_srgb_suffix()), 0, 0, 0]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("3D composite sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let cache = Arc::new(Mutex::new(Cache::default()));
        let clear_requested = Arc::new(AtomicBool::new(false));
        let cleanup_wake = spawn_cleanup_worker(cache.clone(), clear_requested.clone())?;
        Ok(Self {
            model: model::ModelPipeline::new(device),
            geometry,
            auxiliary,
            quad,
            geometry_layout,
            quad_layout,
            quad_options,
            sampler,
            cache,
            clear_requested,
            cleanup_wake,
            error: Mutex::new(None),
            readbacks: Arc::new(AtomicUsize::new(0)),
        })
    }
    pub fn callback(
        self: &Arc<Self>,
        rect: egui::Rect,
        frame: Arc<Frame3d>,
    ) -> egui::PaintCallback {
        self.make_callback(rect, frame, None)
    }
    /// At most two outstanding tickets per renderer. Drop the ticket AND its
    /// callback after success/failure/cancel to release a readback slot.
    /// PNG encoding belongs on a worker; this captures background/grid/axes too.
    pub fn callback_with_readback(
        self: &Arc<Self>,
        rect: egui::Rect,
        frame: Arc<Frame3d>,
    ) -> Result<(egui::PaintCallback, Readback3d), String> {
        self.readbacks
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_READBACKS).then_some(n + 1)
            })
            .map_err(|_| tr!(render.value_3d_export_queue_full_most_two).to_owned())?;
        let shared = Arc::new(ReadbackShared {
            state: Mutex::new(ReadbackState::Pending),
            slots: self.readbacks.clone(),
        });
        Ok((
            self.make_callback(rect, frame, Some(shared.clone())),
            Readback3d { shared },
        ))
    }
    /// Submit one isolated offscreen capture without touching egui's window
    /// renderer, uniform buffer or mesh slices. Intended for bounded worker jobs.
    /// Retain the returned ticket until consumed; dropping it cancels ownership
    /// without waiting for the GPU. All commands and uniforms own their resources.
    pub fn capture_offscreen(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame3d,
    ) -> Result<Readback3d, String> {
        self.readbacks
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_READBACKS).then_some(n + 1)
            })
            .map_err(|_| "3D offscreen readback queue is full".to_owned())?;
        let shared = Arc::new(ReadbackShared {
            state: Mutex::new(ReadbackState::Pending),
            slots: self.readbacks.clone(),
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("isolated 3D offscreen capture"),
        });
        // Prepared retains target/geometry while commands are encoded/submitted.
        // WGPU commands retain their own references after submission.
        let (prepared, _warning) = self
            .prepare(device, queue, &mut encoder, frame, Some(&shared))
            .map_err(|error| error.to_string())?;
        queue.submit([encoder.finish()]);
        drop(prepared);
        Ok(Readback3d { shared })
    }
    fn make_callback(
        self: &Arc<Self>,
        rect: egui::Rect,
        frame: Arc<Frame3d>,
        readback: Option<Arc<ReadbackShared>>,
    ) -> egui::PaintCallback {
        egui_wgpu::Callback::new_paint_callback(
            rect,
            Draw3d {
                language: ra2_map_i18n::selected_language(),
                renderer: self.clone(),
                frame,
                prepared: Mutex::new(None),
                readback,
            },
        )
    }
    /// Release cached geometry and offscreen textures even when leaving 3D.
    /// Active callback/submission leases stay valid until dropped. Independent
    /// readback tickets are not cancelled. This never waits for a GPU or mutex.
    pub fn clear(&self) {
        let result = request_cache_clear(&self.cache, &self.clear_requested, &self.cleanup_wake);
        self.set_error(result.err());
    }
    /// None means another operation owns the cache, not an empty cache.
    /// Sampled counts only; asynchronous cleanup may still own or await the lock.
    pub fn resource_stats(&self) -> Option<ResourceStats3d> {
        let cache = self.cache.try_lock().ok()?;
        Some(ResourceStats3d {
            scenes: cache.scenes.len(),
            targets: cache.targets.len(),
            geometry_bytes: cache.scenes.iter().map(|scene| scene.bytes).sum(),
            target_bytes: cache.targets.iter().map(|target| target.bytes).sum(),
            readbacks: self.readbacks.load(Ordering::Acquire),
            clear_pending: self.clear_requested.load(Ordering::Acquire),
        })
    }
    /// Recoverable warnings (size reduction/missing VPL) and rejected renders.
    /// A subsequent successful prepare clears previous errors.
    pub fn last_error(&self) -> Option<String> {
        self.error.try_lock().ok().and_then(|x| x.clone())
    }
    fn set_error(&self, error: Option<String>) {
        if let Ok(mut slot) = self.error.try_lock() {
            *slot = error;
        }
    }

    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Frame3d,
        readback: Option<&Arc<ReadbackShared>>,
    ) -> Result<(Prepared, Option<String>), Message> {
        if !frame
            .view_projection
            .iter()
            .flatten()
            .all(|v| v.is_finite() && v.abs() <= 1.0e12)
        {
            return Err(deferred!(render.invalid_camera_matrix_values));
        }
        if Mat4::from_cols_array_2d(&frame.view_projection).determinant() == 0.0 {
            return Err(deferred!(render.cannot_render_because_3d_camera_matrix));
        }
        let limits = device.limits();
        let size = bounded_size(frame.size, limits.max_texture_dimension_2d)?;
        let mut warnings = Vec::new();
        if size != frame.size {
            warnings.push(tr!(
                render.value_3d_offscreen_size_reduced_w_h,
                from_w = frame.size[0],
                from_h = frame.size[1],
                width = size[0],
                height = size[1]
            ));
        }
        if frame.style == Style3d::Game && frame.scene.model.is_none() && frame.scene.vpl.is_empty()
        {
            return Err(deferred!(render.game_mode_requires_vpl_switch_studio));
        }
        for part in &frame.scene.parts {
            if let Some(pose) = part
                .poses
                .get(frame.frame_index.checked_rem(part.poses.len()).unwrap_or(0))
                && !safe_pose(&Mat4::from_cols_array_2d(pose))
            {
                warnings.push(tr!(
                    render.invalid_hva_pose_part_name_using,
                    name = part.name
                ));
                break;
            }
        }
        let mut cache = self
            .cache
            .try_lock()
            .map_err(|_| deferred!(render.value_3d_gpu_cache_busy_redraw_current))?;
        if self.clear_requested.swap(false, Ordering::AcqRel) {
            cache.clear();
        }
        cache.scenes.retain(|s| s.source.strong_count() > 0);
        let gpu = if let Some(gpu) = cache.scenes.iter().find(|gpu| {
            gpu.source
                .upgrade()
                .is_some_and(|source| Arc::ptr_eq(&source, &frame.scene))
        }) {
            gpu.clone()
        } else {
            let bytes = geometry_bytes(&frame.scene, &limits)?;
            while cache.scenes.len() >= MAX_SCENES
                || cache.scenes.iter().map(|s| s.bytes).sum::<u64>() + bytes > GEOMETRY_BUDGET
            {
                let Some(index) = cache.scenes.iter().position(|s| Arc::strong_count(s) == 1)
                else {
                    return Err(deferred!(render.value_3d_geometry_cache_full_128_mi));
                };
                cache.scenes.remove(index);
            }
            let pipeline = if frame.scene.model.is_some() {
                Some(self.model.as_ref().map_err(Clone::clone)?)
            } else {
                None
            };
            let gpu = Arc::new(upload_scene(device, queue, pipeline, &frame.scene, bytes)?);
            cache.scenes.push(gpu.clone());
            gpu
        };
        let target = if let Some(t) = cache
            .targets
            .iter()
            .find(|t| t.size == size && Arc::strong_count(t) == 1)
        {
            t.clone()
        } else {
            let bytes = u64::from(size[0]) * u64::from(size[1]) * 8;
            while cache.targets.len() >= MAX_TARGETS
                || cache.targets.iter().map(|t| t.bytes).sum::<u64>() + bytes > TARGET_BUDGET
            {
                let Some(index) = cache.targets.iter().position(|t| Arc::strong_count(t) == 1)
                else {
                    return Err(deferred!(render.value_3d_offscreen_cache_full_256_mi));
                };
                cache.targets.remove(index);
            }
            let target = Arc::new(self.make_target(device, size));
            cache.targets.push(target.clone());
            target
        };
        drop(cache);
        let base = frame_uniform(frame);
        let mut draws = Vec::new();
        for (index, part) in frame.scene.parts.iter().enumerate() {
            if !frame.visible.get(index).copied().unwrap_or(true) || gpu.parts[index].is_none() {
                continue;
            }
            let model = Mat4::from_cols_array_2d(&part_matrix(
                part,
                frame.frame_index,
                frame.turret_yaw,
                frame.barrel_pitch,
            ));
            let mut uniform = base;
            uniform.model = model.to_cols_array_2d();
            uniform.normal_model = normal_matrix(model).to_cols_array_2d();
            if frame.style == Style3d::Game && !frame.scene.vpl.is_empty() {
                let pages = native_pages(
                    gpu.parts[index].as_ref().expect("visible GPU part"),
                    part.normals_mode,
                    lighting_rotation(part.role, frame.turret_yaw, frame.barrel_pitch),
                );
                for (i, page) in pages.into_iter().enumerate() {
                    uniform.pages[i / 4][i % 4] = u32::from(page);
                }
            }
            draws.push((index, self.uniform_bind(device, &gpu, &uniform)));
        }
        let auxiliary_bind =
            (frame.grid || frame.axes).then(|| self.uniform_bind(device, &gpu, &base));
        let model_draw = if let Some(model) = &gpu.model {
            let pipeline = self.model.as_ref().map_err(Clone::clone)?;
            if model.uses_blend_cutoff {
                warnings.push(tr!(render.glb_blend_uses_engine_0).into());
            }
            let model_frame = model::ModelFrame {
                view_projection: frame.view_projection,
                eye: frame.eye,
                light_direction: frame.light_direction,
                light_intensity: frame.light_intensity,
                ambient: frame.ambient,
                style: frame.style,
                clip_index: frame.model_clip,
                seconds: frame.model_seconds,
                game_frames: frame.model_game_frames.as_deref(),
                visible: &frame.visible,
            };
            let game_lighting =
                if frame.style == Style3d::Game && model_frame.game_frames.is_some() {
                    let declaration = model.source.game.as_ref().ok_or_else(|| {
                        deferred!(render.glb_art_mode_requires_loaded_declaration)
                    })?;
                    let basis = ra2_map_voxel::vxl_raster::body_draw_matrix(
                        &ra2_map_voxel::vxl_raster::VxlRenderParams::default(),
                    );
                    Some(model::GameModelLighting {
                        native_from_preview: basis.to_cols_array_2d(),
                        draw_viewer_native: basis.transform_vector3(Vec3::Z).normalize().to_array(),
                        page_brightness: declaration.page_brightness,
                        mode: model::GameModelLightMode::Unit,
                    })
                } else {
                    None
                };
            if frame.model_aircraft_pose.is_some()
                && (frame.style != Style3d::Game || model_frame.game_frames.is_none())
            {
                return Err("Aircraft pose is only valid for GLB ART/Game draws".into());
            }
            // Preserve the legacy ground-unit mount exactly when aircraft pose is absent.
            // Aircraft owns an independent body/shadow transform and must not inherit it.
            let ground = if frame.model_aircraft_pose.is_none() {
                frame
                    .model_ground_pose
                    .zip(model_frame.game_frames)
                    .zip(model.source.game.as_ref())
                    .map(|((pose, _), game)| {
                        pose.matrices(game.turret_offset, game.tilt_half_sizes)
                    })
                    .transpose()
                    .map_err(|error| error.to_string())?
            } else {
                None
            };
            let house_ramp = frame.remap.map(|hsv| {
                vera20k_core::rules::house_colors::build_scheme_ramp(hsv)
                    .map(|color| [color.r, color.g, color.b])
            });
            Some(
                if house_ramp.is_some()
                    || game_lighting.is_some()
                    || ground.is_some()
                    || frame.model_aircraft_pose.is_some()
                {
                    pipeline.prepare_with_materials(
                        device,
                        model,
                        &model_frame,
                        &model::ModelMaterialOptions {
                            house_ramp,
                            game_lighting,
                            ground,
                            aircraft_pose: frame.model_aircraft_pose,
                            disable_shadow: !frame.model_shadows,
                        },
                    )?
                } else {
                    pipeline.prepare(device, model, &model_frame)?
                },
            )
        } else {
            None
        };
        if let (Some(model), Some(draw)) = (&gpu.model, &model_draw)
            && draw.bytes > model.budget.frame_bytes
        {
            return Err("GLB per-frame uniforms exceed the reserved GPU budget".into());
        }
        // Mips share this callback's encoder and lifetime. Generate only after
        // every fallible prepare/budget check and before sampling the texture.
        if let Some(model) = &gpu.model {
            self.model
                .as_ref()
                .map_err(Clone::clone)?
                .encode_mips(encoder, model);
        }
        let bg = frame.background.map(|x| finite_clamp(x, 0.0, 1.0, 0.0));
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("3D offscreen geometry color + Depth24PlusStencil8"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.color_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: f64::from(bg[0] * bg[3]),
                            g: f64::from(bg[1] * bg[3]),
                            b: f64::from(bg[2] * bg[3]),
                            a: f64::from(bg[3]),
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Discard,
                    }),
                }),
                ..Default::default()
            });
            // Real depth-tested guides, drawn first so solid faces win ties.
            if let Some(bind) = &auxiliary_bind {
                pass.set_pipeline(&self.auxiliary);
                pass.set_bind_group(0, bind, &[]);
                pass.set_vertex_buffer(0, gpu.auxiliary.slice(..));
                if frame.grid {
                    pass.draw(0..gpu.grid_count, 0..1);
                }
                if frame.axes {
                    pass.draw(gpu.grid_count..gpu.grid_count + gpu.axes_count, 0..1);
                }
            }
            if let (Some(model), Some(draw)) = (&gpu.model, &model_draw) {
                let pipeline = self.model.as_ref().map_err(Clone::clone)?;
                pipeline.draw_shadow(&mut pass, model, draw)?;
                pipeline.draw(&mut pass, model, draw)?;
            }
            pass.set_pipeline(&self.geometry);
            for (index, bind) in &draws {
                if let Some(part) = &gpu.parts[*index] {
                    pass.set_bind_group(0, bind, &[]);
                    pass.set_vertex_buffer(0, part.vertices.slice(..));
                    pass.set_index_buffer(part.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..part.count, 0, 0..1);
                }
            }
        }
        if let Some(readback) = readback {
            encode_readback(device, encoder, &target, readback)?;
        }
        Ok((
            Prepared {
                target,
                _scene: gpu,
                _model_draw: model_draw,
                _draws: draws,
                _auxiliary_bind: auxiliary_bind,
            },
            (!warnings.is_empty()).then(|| warnings.join(tr!(common.separator))),
        ))
    }
    fn uniform_bind(
        &self,
        device: &wgpu::Device,
        scene: &GpuScene,
        value: &Uniform,
    ) -> wgpu::BindGroup {
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3D callback-private part uniform"),
            contents: bytemuck::bytes_of(value),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("3D isolated part pose/pages/remap"),
            layout: &self.geometry_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: scene.tables.as_entire_binding(),
                },
            ],
        })
    }
    fn make_target(&self, device: &wgpu::Device, size: [u32; 2]) -> Target {
        let texture = |label, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let color = texture(
            "3D offscreen color",
            COLOR,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        let depth = texture(
            "3D offscreen depth",
            wgpu::TextureFormat::Depth24PlusStencil8,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let color_view = color.create_view(&Default::default());
        let depth_view = depth.create_view(&Default::default());
        let quad_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("3D offscreen composite"),
            layout: &self.quad_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.quad_options.as_entire_binding(),
                },
            ],
        });
        Target {
            color,
            color_view,
            _depth: depth,
            depth_view,
            quad_bind,
            size,
            bytes: u64::from(size[0]) * u64::from(size[1]) * 8,
        }
    }
}
fn buffer_binding(
    binding: u32,
    ty: wgpu::BufferBindingType,
    visibility: wgpu::ShaderStages,
    size: u64,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(size),
        },
        count: None,
    }
}
fn bounded_size(size: [u32; 2], device_edge: u32) -> Result<[u32; 2], Message> {
    if size.contains(&0) || device_edge == 0 {
        return Err(deferred!(render.value_3d_offscreen_dimensions_positive));
    }
    let edge = f64::from(device_edge.min(MAX_EDGE));
    let scale = (edge / f64::from(size[0]))
        .min(edge / f64::from(size[1]))
        .min((MAX_PIXELS as f64 / (f64::from(size[0]) * f64::from(size[1]))).sqrt())
        .min(1.0);
    Ok(size.map(|x| (f64::from(x) * scale).floor().max(1.0) as u32))
}
fn geometry_bytes(scene: &Scene3d, limits: &wgpu::Limits) -> Result<u64, Message> {
    if let Some(model) = &scene.model {
        let bytes = model::ModelPipeline::preflight(model, limits)?
            .bytes
            .checked_add(33 * 1024)
            .ok_or("GLB GPU budget overflow")?;
        if bytes > GEOMETRY_BUDGET {
            return Err(deferred!(render.glb_scene_guides_exceed_128_mi));
        }
        return Ok(bytes);
    }
    if !scene
        .parts
        .iter()
        .any(|p| !p.vertices.is_empty() && !p.indices.is_empty())
    {
        return Err(deferred!(render.value_3d_scene_no_triangles_draw));
    }
    if scene.parts.len() > MAX_PARTS {
        return Err(deferred!(
            render.value_3d_part_count_count_exceeds_limit,
            count = scene.parts.len(),
            max_parts = MAX_PARTS
        ));
    }
    if scene.vpl.len() > 256 {
        return Err(deferred!(render.value_3d_vpl_page_count_exceeds_safety));
    }
    let tables = 1024 + scene.vpl.len() as u64 * 1024;
    if tables > limits.max_storage_buffer_binding_size || tables > limits.max_buffer_size {
        return Err(deferred!(render.value_3d_pal_vpl_lookup_table_exceeds));
    }
    if limits.max_storage_buffers_per_shader_stage < 1
        || limits.max_uniform_buffer_binding_size < std::mem::size_of::<Uniform>() as u64
    {
        return Err(deferred!(render.gpu_lacks_integer_lookup_table_part));
    }
    let mut total = tables + 32 * 1024; // conservative world-guide reservation
    for part in &scene.parts {
        let vb = part.vertices.len() as u64 * std::mem::size_of::<Vertex>() as u64;
        let ib = part.indices.len() as u64 * 4;
        if vb > limits.max_buffer_size
            || ib > limits.max_buffer_size
            || part.indices.len() > u32::MAX as usize
            || part.vertices.len() > u32::MAX as usize
        {
            return Err(deferred!(
                render.geometry_3d_part_name_exceeds_gpu,
                name = part.name
            ));
        }
        total = total
            .checked_add(vb)
            .and_then(|n| n.checked_add(ib))
            .ok_or_else(|| deferred!(render.value_3d_geometry_size_overflow))?;
    }
    if total > GEOMETRY_BUDGET {
        return Err(deferred!(
            render.value_3d_scene_requires_size_mib,
            size = total / 1024 / 1024
        ));
    }
    Ok(total)
}
fn upload_scene(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    model_pipeline: Option<&model::ModelPipeline>,
    scene: &Arc<Scene3d>,
    bytes: u64,
) -> Result<GpuScene, Message> {
    // Validate ALL parts before allocating any GPU geometry.
    for part in &scene.parts {
        if part.indices.len() % 3 != 0 {
            return Err(deferred!(
                render.triangle_index_count_3d_part_name,
                name = part.name
            ));
        }
        if part
            .indices
            .iter()
            .any(|&i| i as usize >= part.vertices.len())
        {
            return Err(deferred!(
                render.value_3d_part_name_contains_out_range,
                name = part.name
            ));
        }
        if part.vertices.iter().any(|v| {
            v.position
                .iter()
                .chain(&v.normal)
                .chain(&v.game_normal)
                .any(|n| !n.is_finite() || n.abs() > 1.0e7)
                || v.color_index > 255
                || v.normal_index > 255
        }) {
            return Err(deferred!(
                render.value_3d_part_name_invalid_vertices_normals,
                name = part.name
            ));
        }
    }
    let model = scene
        .model
        .as_ref()
        .map(|source| {
            model_pipeline
                .ok_or_else(|| deferred!(render.glb_material_pipeline_unavailable))?
                .upload(device, queue, source.clone())
        })
        .transpose()?;
    if model.as_ref().is_some_and(|model| model.bytes > bytes) {
        return Err("GLB upload exceeds the scene GPU budget".into());
    }
    let mut parts = Vec::with_capacity(scene.parts.len());
    let mut extent = if model.is_some() { 1.0_f32 } else { 16.0_f32 };
    for part in &scene.parts {
        if let Some((lo, hi)) = part.animation_bounds.or(part.bounds) {
            for value in lo.into_iter().chain(hi) {
                extent = extent.max(value.abs());
            }
        }
    }
    for part in &scene.parts {
        if part.indices.is_empty() || part.vertices.is_empty() {
            parts.push(None);
            continue;
        }
        let vertices: Vec<Vertex> = part
            .vertices
            .iter()
            .map(|v| {
                extent = extent
                    .max(v.position[0].abs())
                    .max(v.position[1].abs())
                    .max(v.position[2].abs());
                Vertex {
                    position: v.position,
                    normal: v.normal,
                    game_normal: v.game_normal,
                    color_index: v.color_index,
                    normal_index: v.normal_index,
                }
            })
            .collect();
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3D cached vertices"),
            contents: bytemuck::cast_slice(&vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3D cached indices"),
            contents: bytemuck::cast_slice(&part.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        parts.push(Some(GpuPart {
            lighting: Mutex::new(None),
            vertices,
            indices,
            count: part.indices.len() as u32,
        }));
    }
    let mut tables = Vec::with_capacity(256 + scene.vpl.len() * 256);
    tables.extend(scene.palette.iter().copied().map(pack_rgba));
    tables.extend(
        scene
            .vpl
            .iter()
            .flat_map(|page| page.iter().map(|&i| u32::from(i))),
    );
    let tables = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("3D immutable integer PAL/VPL"),
        contents: bytemuck::cast_slice(&tables),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let (guides, grid_count, axes_count) = auxiliary_vertices(extent.clamp(1.0, 1.0e6));
    let auxiliary = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("3D cached world grid + XYZ axes"),
        contents: bytemuck::cast_slice(&guides),
        usage: wgpu::BufferUsages::VERTEX,
    });
    Ok(GpuScene {
        model,
        source: Arc::downgrade(scene),
        parts,
        tables,
        auxiliary,
        grid_count,
        axes_count,
        bytes,
    })
}
fn auxiliary_vertices(extent: f32) -> (Vec<AuxiliaryVertex>, u32, u32) {
    let step = 10.0_f32.powf((extent / 8.0).log10().floor());
    let half = (extent / step).ceil().clamp(2.0, 32.0) as i32;
    let radius = half as f32 * step;
    let mut vertices = Vec::new();
    let mut line = |a, b, color| {
        vertices.push(AuxiliaryVertex { position: a, color });
        vertices.push(AuxiliaryVertex { position: b, color });
    };
    for i in -half..=half {
        let t = i as f32 * step;
        let color = if i == 0 {
            [0.44, 0.46, 0.5, 1.0]
        } else {
            [0.28, 0.30, 0.34, 1.0]
        };
        line([-radius, t, 0.0], [radius, t, 0.0], color);
        line([t, -radius, 0.0], [t, radius, 0.0], color);
    }
    let grid_count = (2 * half + 1) as u32 * 4;
    let length = extent * 0.8;
    line([0.0; 3], [length, 0.0, 0.0], [1.0, 0.2, 0.15, 1.0]);
    line([0.0; 3], [0.0, length, 0.0], [0.25, 1.0, 0.3, 1.0]);
    line([0.0; 3], [0.0, 0.0, length], [0.3, 0.55, 1.0, 1.0]);
    (vertices, grid_count, 6)
}
fn pack_rgba(rgba: [u8; 4]) -> u32 {
    u32::from_le_bytes(rgba)
}
fn finite_clamp(x: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if x.is_finite() {
        x.clamp(min, max)
    } else {
        fallback
    }
}
fn stable_direction(vector: Vec3) -> Option<Vec3> {
    if !vector.is_finite() {
        return None;
    }
    let scale = vector.abs().max_element();
    if scale <= 0.0 {
        return None;
    }
    // Division (rather than multiplication by reciprocal) also handles tiny
    // finite input whose reciprocal would overflow.
    (vector / scale).try_normalize()
}
fn frame_uniform(frame: &Frame3d) -> Uniform {
    let direction = stable_direction(Vec3::from_array(frame.light_direction))
        .unwrap_or(Vec3::new(0.4, -0.6, 0.75).normalize());
    let mut uniform = Uniform {
        view_projection: frame.view_projection,
        model: Mat4::IDENTITY.to_cols_array_2d(),
        normal_model: Mat4::IDENTITY.to_cols_array_2d(),
        eye: [
            finite_clamp(frame.eye[0], -1.0e10, 1.0e10, 0.0),
            finite_clamp(frame.eye[1], -1.0e10, 1.0e10, 0.0),
            finite_clamp(frame.eye[2], -1.0e10, 1.0e10, 1.0),
            1.0,
        ],
        light: [
            direction.x,
            direction.y,
            direction.z,
            finite_clamp(frame.light_intensity, 0.0, 8.0, 1.0),
        ],
        ambient: [finite_clamp(frame.ambient, 0.0, 2.0, 0.25), 0.0, 0.0, 0.0],
        options: [
            frame.style as u32,
            frame.scene.vpl.len().min(256) as u32,
            u32::from(frame.remap.is_some()),
            0,
        ],
        pages: [[0; 4]; 64],
        ramp: [[0; 4]; 4],
    };
    if let Some(hsv) = frame.remap {
        for (i, color) in vera20k_core::rules::house_colors::build_scheme_ramp(hsv)
            .into_iter()
            .enumerate()
        {
            uniform.ramp[i / 4][i % 4] = pack_rgba([color.r, color.g, color.b, color.a]);
        }
    }
    uniform
}
struct Prepared {
    target: Arc<Target>,
    _scene: Arc<GpuScene>,
    _model_draw: Option<model::ModelDraw>,
    _draws: Vec<(usize, wgpu::BindGroup)>,
    _auxiliary_bind: Option<wgpu::BindGroup>,
}
struct Draw3d {
    language: ra2_map_i18n::Language,
    renderer: Arc<Renderer3d>,
    frame: Arc<Frame3d>,
    prepared: Mutex<Option<Prepared>>,
    readback: Option<Arc<ReadbackShared>>,
}
impl Drop for Draw3d {
    fn drop(&mut self) {
        if let Some(readback) = &self.readback {
            let _language = ra2_map_i18n::enter(self.language);
            readback.callback_discarded();
        }
    }
}
impl egui_wgpu::CallbackTrait for Draw3d {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        _resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let _language = ra2_map_i18n::enter(self.language);
        let Ok(mut slot) = self.prepared.try_lock() else {
            self.renderer.set_error(Some(
                tr!(render.value_3d_viewport_busy_preparing_frame_redraw).into(),
            ));
            return Vec::new();
        };
        *slot = None; // release previous lease before reusing a retained callback
        match self
            .renderer
            .prepare(device, queue, encoder, &self.frame, self.readback.as_ref())
        {
            Ok((prepared, warning)) => {
                *slot = Some(prepared);
                self.renderer.set_error(warning);
            }
            Err(error) => {
                self.renderer.set_error(Some(error.to_string()));
                if let Some(readback) = &self.readback {
                    readback.fail(error);
                }
            }
        }
        Vec::new()
    }
    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _resources: &egui_wgpu::CallbackResources,
    ) {
        let _language = ra2_map_i18n::enter(self.language);
        let Ok(slot) = self.prepared.try_lock() else {
            self.renderer.set_error(Some(
                tr!(render.value_3d_viewport_busy_drawing_redraw_retry).into(),
            ));
            return;
        };
        if let Some(prepared) = slot.as_ref() {
            pass.set_pipeline(&self.renderer.quad);
            pass.set_bind_group(0, &prepared.target.quad_bind, &[]);
            pass.draw(0..6, 0..1);
        }
    }
}
/// Tight top-to-bottom RGBA8, straight alpha, sRGB bytes for a PNG worker.
#[derive(Debug)]
pub struct ReadbackImage3d {
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
}
/// Single-use asynchronous ticket; never waits for completion. A clipped or
/// unpainted callback fails when its final callback lease is dropped. Retain the
/// callback across repeated passes of the same frame; Mapping is not cancelled.
pub struct Readback3d {
    shared: Arc<ReadbackShared>,
}
struct ReadbackShared {
    state: Mutex<ReadbackState>,
    slots: Arc<AtomicUsize>,
}
impl Drop for ReadbackShared {
    fn drop(&mut self) {
        self.slots.fetch_sub(1, Ordering::AcqRel);
    }
}
enum ReadbackState {
    Pending,
    Mapping {
        buffer: wgpu::Buffer,
        size: [u32; 2],
        row: u32,
        receiver: Receiver<Result<(), wgpu::BufferAsyncError>>,
    },
    Failed(Message),
    Consumed,
}
impl ReadbackShared {
    fn callback_discarded(&self) {
        self.fail(deferred!(
            render.capture_callback_discarded_before_gpu_submission
        ));
    }
    fn fail(&self, error: Message) {
        if let Ok(mut state) = self.state.try_lock()
            && matches!(*state, ReadbackState::Pending)
        {
            *state = ReadbackState::Failed(error);
        }
    }
}
impl Readback3d {
    /// Only Poll, NEVER Wait. Ok(None) pending, Ok(Some) consumed; Err terminal.
    /// Keep repainting while pending. Copy/unpremultiply may cost CPU time on
    /// large targets: preferably consume on a worker, then PNG-encode there.
    pub fn try_take(&self, device: &wgpu::Device) -> Result<Option<ReadbackImage3d>, String> {
        self.try_take_localized(device)
            .map_err(|error| error.to_string())
    }

    /// Keep diagnostics translatable when a worker forwards the result to the UI.
    pub fn try_take_localized(
        &self,
        device: &wgpu::Device,
    ) -> Result<Option<ReadbackImage3d>, Message> {
        device
            .poll(wgpu::PollType::Poll)
            .map_err(|e| deferred!(render.asynchronous_3d_readback_poll_failed_e, e = e))?;
        let Ok(mut state) = self.shared.state.try_lock() else {
            return Ok(None);
        };
        let result = match &*state {
            ReadbackState::Pending => return Ok(None),
            ReadbackState::Consumed => {
                return Err(deferred!(render.value_3d_readback_request_consumed));
            }
            ReadbackState::Failed(error) => return Err(error.clone()),
            ReadbackState::Mapping { receiver, .. } => match receiver.try_recv() {
                Ok(result) => {
                    result.map_err(|e| deferred!(render.value_3d_gpu_mapping_failed_e, e = e))
                }
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => {
                    Err(deferred!(render.value_3d_gpu_mapping_callback_canceled))
                }
            },
        };
        if let Err(error) = result {
            *state = ReadbackState::Failed(error.clone());
            return Err(error);
        }
        let previous = std::mem::replace(&mut *state, ReadbackState::Consumed);
        drop(state);
        let ReadbackState::Mapping {
            buffer, size, row, ..
        } = previous
        else {
            unreachable!()
        };
        let mapped = buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|e| deferred!(render.cannot_read_mapped_3d_data_e, e = e))?;
        let mut rgba = Vec::with_capacity(size[0] as usize * size[1] as usize * 4);
        for source in mapped.chunks_exact(row as usize).take(size[1] as usize) {
            rgba.extend_from_slice(&source[..size[0] as usize * 4]);
        }
        drop(mapped);
        buffer.unmap();
        unpremultiply_rgba(&mut rgba);
        Ok(Some(ReadbackImage3d { size, rgba }))
    }
}
fn unpremultiply_rgba(rgba: &mut [u8]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = (u32::from(*channel) * 255 + alpha / 2)
                .checked_div(alpha)
                .unwrap_or(0)
                .min(255) as u8;
        }
    }
}
fn encode_readback(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    target: &Target,
    shared: &Arc<ReadbackShared>,
) -> Result<(), Message> {
    let mut state = shared
        .state
        .try_lock()
        .map_err(|_| deferred!(render.value_3d_export_request_state_busy))?;
    if !matches!(*state, ReadbackState::Pending) {
        return Ok(());
    }
    let row = (target.size[0] * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
        * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let bytes = u64::from(row) * u64::from(target.size[1]);
    if bytes > device.limits().max_buffer_size {
        return Err(deferred!(
            render.value_3d_export_staging_buffer_exceeds_device
        ));
    }
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("3D bounded async RGBA readback"),
        size: bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        target.color.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(target.size[1]),
            },
        },
        target.color.size(),
    );
    let (sender, receiver) = mpsc::sync_channel(1);
    // Deferred mapping: map_async before egui submits would map a staging buffer
    // still needed by a pending copy command. Completion only sends a flag.
    encoder.map_buffer_on_submit(&buffer, wgpu::MapMode::Read, .., move |result| {
        let _ = sender.try_send(result);
    });
    *state = ReadbackState::Mapping {
        buffer,
        size: target.size,
        row,
        receiver,
    };
    Ok(())
}

#[cfg(test)]
#[path = "asset_preview3d_tests.rs"]
mod tests;

// Cache the last rigid lighting basis per GPU part. Camera/Studio controls and
// static Game repaints do not repeatedly run the native software-x87 page LUT.
// Contention never waits; computing a local copy is safe and bounded (256 IDs).
fn native_pages(part: &GpuPart, mode: u8, rotation: Mat3) -> [u8; 256] {
    let key = (mode, rotation.to_cols_array().map(f32::to_bits));
    if let Ok(cache) = part.lighting.try_lock()
        && let Some((old_key, pages)) = cache.as_ref()
        && *old_key == key
    {
        return *pages;
    }
    let pages = ra2_map_voxel::vxl_normals::blinn_phong_pages(mode, rotation, Default::default());
    if let Ok(mut cache) = part.lighting.try_lock() {
        *cache = Some((key, pages));
    }
    pages
}
