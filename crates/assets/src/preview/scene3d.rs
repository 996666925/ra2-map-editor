//! Immutable, renderer-independent geometry snapshot for the resource workbench.
//! VXL geometry and raw GLB payloads share metadata and Z-up world framing.
use ra2_map_i18n::Message;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub struct Vertex3d {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub game_normal: [f32; 3],
    pub color_index: u32,
    pub normal_index: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartRole3d {
    Body,
    Turret,
    Barrel,
}

#[derive(Debug)]
pub struct Part3d {
    pub role: PartRole3d,
    pub name: String,
    pub vertices: Vec<Vertex3d>,
    pub indices: Vec<u32>,
    /// Column-major matrices. VXL: one per real HVA frame, or identity.
    /// GLB: auxiliary root * raw rest world pose (raw local -> Z-up world).
    /// GLB rendering samples model.instance_world_matrix instead of these poses.
    pub poses: Vec<[[f32; 4]; 4]>,
    /// VXL local box. GLB: RAW glTF primitive local box, NOT axis-converted.
    /// Apply raw instance_world_matrix, then the (z,x,y) root exactly once.
    pub bounds: Option<([f32; 3], [f32; 3])>,
    /// World-space Z-up framing. VXL: union over real HVA poses.
    /// GLB: rest bounds for static models, or a conservative all-clip envelope.
    pub animation_bounds: Option<([f32; 3], [f32; 3])>,
    /// Native normal table selected by this VXL model's limb zero.
    pub normals_mode: u8,
}

#[derive(Clone, Debug)]
pub struct Dependency3d {
    pub name: String,
    pub source: String,
    pub bytes: usize,
}

#[derive(Debug)]
pub struct Scene3d {
    /// Raw GLB coordinates and shared engine meshes; None for VXL.
    /// For GLB, parts[i] corresponds to model.instances[i].
    pub model: Option<Arc<super::model3d::ModelScene3d>>,
    pub name: String,
    pub source: String,
    pub palette_name: String,
    pub palette_source: String,
    pub palette: [[u8; 4]; 256],
    pub vpl: Vec<[u8; 256]>,
    pub parts: Vec<Part3d>,
    pub frame_count: usize,
    pub voxel_count: usize,
    /// VXL geometry, or shared GLB attributes + indices counted once per mesh.
    /// Excludes decoded images, parser peak and GPU allocations.
    pub geometry_bytes: usize,
    pub dependencies: Vec<Dependency3d>,
    pub warnings: Vec<Message>,
}

/// One VXL/HVA pair retained by the production Rules asset binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundVoxelPart3d {
    pub vxl: String,
    /// None means explicitly rigid: never discover a same-name HVA.
    /// Some requires this exact HVA; a missing or invalid file is an error.
    pub hva: Option<String>,
}

/// Exact production parts, including intentional absence of optional parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundVoxels3d {
    pub main: BoundVoxelPart3d,
    pub auxiliary: Option<BoundVoxelPart3d>,
    pub barrel: Option<BoundVoxelPart3d>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection3d {
    /// Raw-only same-name companion discovery; ignored by bound_voxels.
    pub attach_companions: bool,
    /// None preserves raw discovery. Some requires exactly these parts and
    /// their HVA bindings, overriding attach_companions and hva. The main VXL
    /// must match name (case-insensitive). This does not apply ART offsets.
    pub bound_voxels: Option<BoundVoxels3d>,
    pub name: String,
    pub palette: super::PaletteSelection,
    /// Raw only: None uses matching HVA if present, otherwise rigid.
    pub hva: Option<String>,
    /// None uses voxels.vpl. A missing VPL permits explicit unlit/studio inspection.
    pub vpl: Option<String>,
}

/// Caller-selected static aircraft matrix arm, not a running locomotor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AircraftRasterKind3d {
    Fly,
    Rocket,
}

/// Explicit native aircraft body/shadow inputs for a Rules-bound primary VXL.
/// Shadow draws frame zero independently of body animation, pitch and roll.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AircraftRaster3d {
    pub kind: AircraftRasterKind3d,
    pub primary_facing: u16,
    pub secondary_facing: u16,
    pub pitch_radians: f32,
    pub roll_radians: f32,
    pub shadow_slope: u8,
    pub shadow_index: i32,
    pub considered_aircraft: bool,
    pub no_shadow: bool,
    /// Draw the independent frame-zero shadow; metadata keeps the requested body frame.
    pub shadow_only: bool,
}

/// Fixed native CPU raster of the primary VXL only; no companion parts.
#[derive(Clone, Debug, PartialEq)]
pub struct RasterSelection3d {
    pub selection: Selection3d,
    /// None preserves the original raw-primary raster contract.
    pub aircraft: Option<AircraftRaster3d>,
    pub frame: usize,
    pub facing: u8,
    pub use_buffer: bool,
    /// Native house color HSV bytes, applied after the required VPL lookup.
    pub remap: Option<[u8; 3]>,
}

/// One fixed native aircraft raster. Offsets are the full native crop, not an
/// alpha-tight bounding box. RGBA is owned; no catalog, indices or GPU resource
/// is retained. Shadow pixels are black with the native stencil alpha mask.
pub struct AircraftRasterPage3d {
    pub image: super::PreviewImage,
    pub metadata: super::PreviewMetadata,
    pub canvas: [u32; 2],
}

/// Atomic body + independent frame-zero shadow from the same parsed resources.
/// Empty/disabled/unsupported shadows are a transparent 1x1 page, with their
/// reason in metadata. Both metadata indices retain the requested body frame.
pub struct AircraftRasterPages3d {
    pub body: AircraftRasterPage3d,
    pub shadow: AircraftRasterPage3d,
}

/// Synchronously render both static Rules-bound aircraft pages without catalog
/// discovery or a worker thread. Requires `aircraft` and `bound_voxels`;
/// `aircraft.shadow_only` is ignored. Source revisions use the same validation
/// as the resource browser; an empty revision means no caller revision check.
///
/// `max_pixels` bounds the SUM of both output pages; `max_dimension` applies to
/// each page. `max_cached_bytes` jointly bounds controlled source/parser/native
/// scratch and both retained pages, excluding the existing resource-view and
/// archive-manager infrastructure. Catalog limits are unused (no discovery).
/// Cancellation is checked around native calls; native calls cannot be stopped
/// internally. Errors/cancellation return no partial pages and keep no cache.
pub fn load_aircraft_raster_pages(
    source: &super::PreviewSource,
    request: &RasterSelection3d,
    limits: super::PreviewLimits,
    cancelled: &dyn Fn() -> bool,
) -> anyhow::Result<AircraftRasterPages3d> {
    super::backend::Backend::load_aircraft_raster_pages(source, request, limits, cancelled)
}
