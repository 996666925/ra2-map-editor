//! Shared-device terrain/asset rendering and viewport camera math.
// Keep the established rendering API while sharing GPU-independent camera math.
pub use ra2_map_scene::camera;
pub mod gpu;
pub mod terrain_gpu;

mod visibility;
mod world_gpu;

pub mod asset_preview3d;
