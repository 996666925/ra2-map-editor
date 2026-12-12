//! CPU GLB facing raster tests through the mounted ART and sprite catalog.
use crate::{catalog::Catalog, sprites::SpritePalette, test_support::Fixture};
use serde_json::json;
use std::fs;
use vera20k_core::assets::{pal_file::Color, picture_file::encode_frames};

#[test]
fn placed_glb_uv0_samples_top_down_base_and_mask() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[VehicleTypes]\n0=UVTEST\n[UVTEST]\nStrength=100\nImage=UVTEST\n",
    )
    .unwrap();
    fs::write(
        fixture.0.join("artmd.ini"),
        b"[UVTEST]\nVoxel=yes\nModel=uvtest.glb\nModelSize=256\n",
    )
    .unwrap();
    let red = [255, 0, 0, 255];
    let blue = [0, 0, 255, 255];
    let green = [0, 255, 0, 255];
    fs::write(
        fixture.0.join("uvtest.glb"),
        textured_body(&row_png(red, blue)),
    )
    .unwrap();
    fs::write(fixture.0.join("uvtest.mask.png"), row_png(red, green)).unwrap();

    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    let sprites = SpritePalette::load(&install, &catalog);
    let frame = sprites.objects[&("Units".into(), "UVTEST".into())].image(0);
    assert_eq!(frame.info.name, "uvtest.glb");
    assert_eq!((frame.info.index, frame.info.count), (0, 32));

    let width = frame.info.width as usize;
    let gains = frame.model_remap_gain.as_ref().unwrap();
    let remapped = frame.remapped_rgba(&[Color::rgb(100, 50, 20); 16]);
    let mut samples = [0; 2];
    for (pixel, rgba) in frame.rgba.as_chunks::<4>().0.iter().enumerate() {
        if rgba[3] == 0 {
            continue;
        }
        // At heading zero, the triangles occupy disjoint horizontal halves.
        // Their constant UVs select the top-left and bottom-left texel centers.
        let side = usize::from(pixel % width >= width / 2);
        let (expected_rgba, expected_index) =
            [([230, 0, 0, 255], 16), ([0, 0, 255, 255], 240)][side];
        assert_eq!(*rgba, expected_rgba, "triangle {side}, pixel {pixel}");
        assert_eq!(
            frame.indices[pixel], expected_index,
            "triangle {side}, pixel {pixel}"
        );
        let gain = gains[pixel];
        if side == 0 {
            assert!((0.89..0.91).contains(&gain));
            assert_eq!(&remapped[pixel * 4..][..4], &[90, 45, 18, 255]);
        } else {
            assert_eq!(gain, 1.);
            assert_eq!(&remapped[pixel * 4..][..4], &expected_rgba);
        }
        samples[side] += 1;
    }
    assert!(samples.iter().all(|&count| count > 0), "{samples:?}");
}

fn row_png(top: [u8; 4], bottom: [u8; 4]) -> Vec<u8> {
    encode_frames(2, 2, &[[top, top, bottom, bottom].concat()]).unwrap()
}

fn textured_body(png: &[u8]) -> Vec<u8> {
    let positions: [f32; 18] = [
        0., 0., 0., 2., 0., 0., 0., 0., 2., // Top-row triangle.
        0., 0., 8., 2., 0., 8., 0., 0., 10., // Bottom-row triangle.
    ];
    let uvs = [
        0.25, 0.25, 0.25, 0.25, 0.25, 0.25, 0.25, 0.75, 0.25, 0.75, 0.25, 0.75,
    ];
    let position_bytes = std::mem::size_of_val(&positions);
    let uv_bytes = std::mem::size_of_val(&uvs);
    let png_offset = position_bytes + uv_bytes;
    let mut bin: Vec<u8> = positions
        .into_iter()
        .chain(uvs)
        .flat_map(f32::to_le_bytes)
        .collect();
    bin.extend_from_slice(png);
    let doc = json!({
        "asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{"name":"body","mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"TEXCOORD_0":1},"material":0}]}],
        "buffers":[{"byteLength":bin.len()}],
        "bufferViews":[
            {"buffer":0,"byteOffset":0,"byteLength":position_bytes},
            {"buffer":0,"byteOffset":position_bytes,"byteLength":uv_bytes},
            {"buffer":0,"byteOffset":png_offset,"byteLength":png.len()}
        ],
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":6,"type":"VEC3"},
            {"bufferView":1,"componentType":5126,"count":6,"type":"VEC2"}
        ],
        "images":[{"bufferView":2,"mimeType":"image/png"}],
        "textures":[{"source":0}],
        "materials":[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}]
    });
    let mut doc = serde_json::to_vec(&doc).unwrap();
    doc.resize(doc.len().next_multiple_of(4), b' ');
    bin.resize(bin.len().next_multiple_of(4), 0);
    let length = 28 + doc.len() + bin.len();
    let mut glb = Vec::with_capacity(length);
    for word in [0x46546c67, 2, length as u32, doc.len() as u32, 0x4e4f534a] {
        glb.extend(word.to_le_bytes());
    }
    glb.extend(doc);
    glb.extend((bin.len() as u32).to_le_bytes());
    glb.extend(0x004e4942u32.to_le_bytes());
    glb.extend(bin);
    glb
}
