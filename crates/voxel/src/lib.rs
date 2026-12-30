//! Adapter for VERA20k's shared CPU/GPU voxel rasterizer.
//!
//! Use the pinned engine Git revision shared with the core dependency. Reuse
//! the engine renderer crate directly: no copied raster implementation,
//! engine modifications, game client, audio or simulation startup.
pub use vera20k_core::{assets, map, rules, sim, util};
pub use vera20k_render::render::overlay_atlas::{
    OverlayRadarColorSource, OverlayRadarColors, compute_overlay_radar_colors,
};
pub use vera20k_render::render::sprite_atlas::{
    building_anim_cell_drawer, building_anim_scheme_drawer,
};
use vera20k_render::render::{atlas_growth, foot_depth, native_surface_format, voxel_gpu};
pub use vera20k_render::render::{native_z, vxl_normals, vxl_raster};

/// Packed surface operations used by the engine's traditional map preview.
pub fn preview_pack(rgb: [u8; 3]) -> u16 {
    native_surface_format::RGB565.pack_rgb8(rgb)
}
pub fn preview_unpack(word: u16) -> [u8; 3] {
    native_surface_format::RGB565.unpack_rgb8(word)
}
pub fn preview_mix(first: u16, second: u16, amount: u32) -> u16 {
    native_surface_format::RGB565.mix_packed_rgb16(first, second, amount)
}

/// The palette-index blitter's packed RGB565 translucency stages.
/// `stage` is the native flags & 6: 2=25%, 4=50%, 6=75% transparent.
pub fn packed_blend(destination: [u8; 3], source: [u8; 3], stage: u8) -> [u8; 3] {
    let format = native_surface_format::RGB565;
    let d = format.pack_rgb8(destination);
    let s = format.pack_rgb8(source);
    let half = |a: u16, b: u16| ((a & 0xf7de) >> 1).wrapping_add((b & 0xf7de) >> 1);
    let word = match stage {
        1 => (d >> 1) & 0x7bef,
        2 => ((s >> 2) & 0x39e7) * 3 + ((d >> 2) & 0x39e7),
        4 => half(d, s),
        6 => ((s >> 2) & 0x39e7) + ((d >> 2) & 0x39e7) * 3,
        _ => s,
    };
    // The engine's active RGB565 presentation codebook.
    let rgb = format.unpack_rgb8(word);
    let rgba = native_surface_format::ACTIVE_RETAIL_RGB565_PRESENTATION
        .quantize_rgba8([rgb[0], rgb[1], rgb[2], 255]);
    [rgba[0], rgba[1], rgba[2]]
}

mod gpu;
pub use gpu::Renderer;

/// Static map adapter for the engine's FootClass depth and bridge split selectors.
#[allow(clippy::too_many_arguments)]
pub fn static_foot_depth(
    terrain: &map::resolved_terrain::ResolvedTerrainGrid,
    at: [u16; 2],
    high: bool,
    facing: u8,
    world_z: i32,
    bridge_base: i32,
    coefficients: [i32; 4],
    too_big: bool,
) -> (i32, bool) {
    use foot_depth::*;
    let context = FootDepthContext {
        cell: at.map(|n| n as i16),
        on_bridge: high,
        facing_u16: u16::from(facing) * 256,
        world_z_leptons: world_z,
        bridge_set_base: bridge_base,
        ..Default::default()
    };
    let lookup = |coord: [i16; 2]| {
        if let Some(index) = terrain.native_fixed_cell_index(coord[0], coord[1]) {
            let c = &terrain.cells()[index];
            DepthCell {
                coord: [c.rx as i16, c.ry as i16],
                level: c.level as i8,
                fixed_deck_z: sim::movement::ground_pose::corrected_deck_z(
                    terrain,
                    map::cell_index::NativeCellIdentity::Real(index),
                ),
                ramp: c.slope_type,
                flags: c.bridge_facts.raw_flags,
                iso_tile_index: c.final_tile_index,
                low_bridge: c.is_low_bridge_tube_cell(),
                overlay_rock: None,
                tmp_height: terrain.native_tmp_draw_height(c.final_tile_index, c.final_sub_tile),
                is_dummy: false,
            }
        } else {
            DepthCell {
                coord,
                is_dummy: true,
                ..Default::default()
            }
        }
    };
    (
        foot_z_adjust(
            context,
            FootDepthCoefficients {
                cliff: coefficients[0],
                column: coefficients[1],
                tunnel: coefficients[2],
                bridge: coefficients[3],
            },
            lookup,
        ) - 2,
        unit_composite_split(context, too_big, false, lookup),
    )
}

pub mod preview_geometry;

/// Building turret/barrel poses shared with the pinned engine renderer.
pub mod building_guns;

pub mod aircraft_shadow;
