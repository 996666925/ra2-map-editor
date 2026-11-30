//! Asset loading and object image regressions by resource type.
use super::*;
use crate::test_support::Fixture;

// Tiny uncompressed frames with independent crops on a shared 4x4 canvas.
fn write_shp_frames(fixture: &Fixture, name: &str, frames: &[([u16; 2], [u8; 2])]) {
    let mut shp = Vec::new();
    for value in [0u16, 4, 4, frames.len() as u16] {
        shp.extend(value.to_le_bytes());
    }
    for (index, (at, _)) in frames.iter().enumerate() {
        for value in [at[0], at[1], 2, 1] {
            shp.extend(value.to_le_bytes());
        }
        shp.extend([0; 12]);
        shp.extend((8 + frames.len() as u32 * 24 + index as u32 * 2).to_le_bytes());
    }
    for (_, pixels) in frames {
        shp.extend(pixels);
    }
    std::fs::write(fixture.0.join(name), shp).unwrap();
}

// Two voxel columns in an asymmetric box, with valid native span tables.
fn write_gun_voxel(fixture: &Fixture, name: &str) {
    let mut bytes = b"Voxel Animation\0".to_vec();
    for value in [1u32, 1, 1, 26] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 770]); // Embedded palette page; theater palette is used.
    bytes.extend([0; 28]); // One section header.
    for value in [0u32, 5, 4, 9] {
        // Start/end offsets relative to span data.
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0, 1, 1, 0, 1, 0, 1, 1, 0, 1]);
    for value in [0u32, 8, 16] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(1.0f32.to_le_bytes());
    for value in [1.0f32, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.] {
        bytes.extend(value.to_le_bytes());
    }
    for value in [0.0f32, 0., 0., 12., 4., 8.] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([2, 1, 1, 4]);
    std::fs::write(fixture.0.join(name), bytes).unwrap();
}

mod buildings;
mod infantry;
mod loading;
mod pictures;
mod voxels;
