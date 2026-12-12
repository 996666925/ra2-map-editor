//! Bounded comparison with VERA d95a671860ba95ed9e6230e244f99422022490cf.
//!
//! `vxl_raster::prepare_native_draw` -> `PreparedDraw::render_cpu(false)` is
//! intentional: `render_vxl` can silently fall back to the legacy projection
//! for a constructed voxel list, missing spans, or scale != 1. These fixtures
//! go through the real VXL parser with valid forward AND reverse span tables.
//!
//! This is NOT pixel parity or the independent fixed-raster UI acceptance gate.
//! Meshes cover entire grid cells; native 8.8 visibility writes sample points.
//! Compare only dense, opaque, unit-cell fixtures at native facing zero, with
//! no fit/recentering/image registration, AA, guides, remap or RGB565 blitting.
//! Interior PAL/VPL RGBA bytes must agree exactly. Silhouette/color-region
//! differences must lie in BOTH images' two-pixel Chebyshev boundary bands,
//! and each mask must retain >=90% IoU and >=64 interior pixels in each image.
//! A sparse, enlarged cell explicitly demonstrates where this contract stops.

use super::*;
use ra2_map_voxel::{
    assets::{hva_file::HvaFile, vpl_file::VplFile, vxl_file::VxlFile},
    preview_geometry::{self, GeometryLimits},
    vxl_raster::{self, VxlRenderParams},
};

const SIDE: usize = 160;
const EDGE: isize = 2;
const CLEAR: [u8; 4] = [0; 4];
type Pixels = Vec<[u8; 4]>;

fn word(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

/// Small, valid on-disk fixture, including duplicate run counts for backward Z.
/// Empty columns have -1 offsets; trailing gaps are explicit zero-count runs.
fn encoded_vxl(
    sizes: [u8; 3],
    bounds: [f32; 6],
    mode: u8,
    voxel: impl Fn([u8; 3]) -> Option<(u8, u8)>,
) -> VxlFile {
    let [nx, ny, nz] = sizes;
    let columns = usize::from(nx) * usize::from(ny);
    let mut starts = Vec::with_capacity(columns);
    let mut ends = Vec::with_capacity(columns);
    let mut spans = Vec::new();
    for y in 0..ny {
        for x in 0..nx {
            let column: Vec<_> = (0..nz).map(|z| voxel([x, y, z])).collect();
            if column.iter().all(Option::is_none) {
                starts.push(u32::MAX);
                ends.push(u32::MAX);
                continue;
            }
            starts.push(spans.len() as u32);
            let mut z = 0;
            while z < usize::from(nz) {
                let skip_start = z;
                while z < column.len() && column[z].is_none() {
                    z += 1;
                }
                let run_start = z;
                while z < column.len() && column[z].is_some() {
                    z += 1;
                }
                let count = (z - run_start) as u8;
                spans.extend_from_slice(&[(run_start - skip_start) as u8, count]);
                for cell in &column[run_start..z] {
                    let (color, normal) = cell.unwrap();
                    spans.extend_from_slice(&[color, normal]);
                }
                spans.push(count);
            }
            ends.push((spans.len() - 1) as u32);
        }
    }
    let table_bytes = columns * 4;
    let mut body = Vec::new();
    for offset in starts.into_iter().chain(ends) {
        word(&mut body, offset);
    }
    body.extend_from_slice(&spans);
    let mut bytes = b"Voxel Animation\0".to_vec();
    for value in [0, 1, 1, body.len() as u32] {
        word(&mut bytes, value);
    }
    let mut header = [0u8; 28];
    header[..4].copy_from_slice(b"body");
    bytes.extend_from_slice(&header);
    bytes.extend_from_slice(&body);
    for value in [0, table_bytes as u32, (2 * table_bytes) as u32] {
        word(&mut bytes, value);
    }
    bytes.extend_from_slice(&1.5f32.to_le_bytes()); // HVA translations use this.
    // Deliberately nonidentity: ordinary native and surface geometry ignore it.
    for value in [
        1.0f32, 0.0, 0.0, 19.0, 0.0, 1.0, 0.0, -11.0, 0.0, 0.0, 1.0, 7.0,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in bounds {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[nx, ny, nz, mode]);
    let vxl = VxlFile::from_bytes(&bytes).expect("valid encoded test VXL");
    assert!(vxl.limbs[0].native_spans.is_some());
    vxl
}

fn dense_vxl(mode: u8) -> VxlFile {
    // Two separated, asymmetric stepped solids. Both colour regions have a
    // substantial interior; asymmetric placement exposes swapped/mirrored axes.
    encoded_vxl(
        [60, 44, 24],
        [-30.0, -22.0, -12.0, 30.0, 22.0, 12.0],
        mode,
        |[x, y, z]| {
            let left = ((2..18).contains(&x) && (26..42).contains(&y) && (2..12).contains(&z))
                || ((2..10).contains(&x) && (26..34).contains(&y) && (12..22).contains(&z));
            let right = ((38..58).contains(&x) && (2..16).contains(&y) && (2..16).contains(&z))
                || ((50..58).contains(&x) && (8..16).contains(&y) && (16..24).contains(&z));
            if left {
                Some((40, 1))
            } else if right {
                Some((80, 4))
            } else {
                None
            }
        },
    )
}

fn animation() -> HvaFile {
    let identity = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let mut translated = identity;
    translated[3] = 3.0;
    translated[7] = -2.0;
    translated[11] = 1.5;
    HvaFile {
        frame_count: 2,
        section_count: 1,
        section_names: vec!["body".into()],
        transforms: vec![identity, translated],
    }
}

fn lighting() -> (VplFile, [[u8; 4]; 256]) {
    let mut bytes = Vec::new();
    for value in [16, 31, 32, 0] {
        word(&mut bytes, value);
    }
    bytes.resize(16 + 768, 0);
    for page in 0..32u8 {
        let mut table = std::array::from_fn::<_, 256, _>(|i| i as u8);
        table[40] = 32 + page;
        table[80] = 96 + page;
        bytes.extend_from_slice(&table);
    }
    let mut palette = [[0; 4]; 256];
    for page in 0..32u8 {
        palette[usize::from(32 + page)] = [160 + page * 2, 35 + page * 3, 61, 255];
        palette[usize::from(96 + page)] = [19, 76 + page * 2, 180 + page * 2, 255];
    }
    (VplFile::from_bytes(&bytes).unwrap(), palette)
}

fn mesh_scene(
    vxl: &VxlFile,
    hva: Option<&HvaFile>,
    vpl: &VplFile,
    palette: [[u8; 4]; 256],
) -> Arc<Scene3d> {
    let geometry = preview_geometry::build(vxl, GeometryLimits::default(), &|| false).unwrap();
    let frames = hva.map_or(1, |hva| hva.frame_count);
    let poses: Vec<_> = (0..frames)
        .map(|frame| preview_geometry::pose(vxl, hva, frame).unwrap())
        .collect();
    let mut source = scene();
    source.palette = palette;
    source.vpl = vpl.pages_slice().to_vec();
    source.frame_count = frames as usize;
    source.voxel_count = geometry.voxel_count;
    source.geometry_bytes = geometry.bytes;
    source.parts = geometry
        .limbs
        .into_iter()
        .enumerate()
        .map(|(index, mesh)| Part3d {
            role: PartRole3d::Body,
            name: mesh.name,
            vertices: mesh
                .vertices
                .into_iter()
                .map(|v| Vertex3d {
                    position: v.position,
                    normal: v.face_normal,
                    game_normal: v.game_normal,
                    color_index: v.color_index,
                    normal_index: v.normal_index,
                })
                .collect(),
            indices: mesh.indices,
            poses: poses.iter().map(|pose| pose[index]).collect(),
            bounds: mesh.bounds,
            animation_bounds: None,
            normals_mode: vxl.limbs[0].normals_mode,
        })
        .collect();
    Arc::new(source)
}

fn native_image(
    vxl: &VxlFile,
    hva: Option<&HvaFile>,
    frame: u32,
    vpl: &VplFile,
    palette: &[[u8; 4]; 256],
) -> Pixels {
    let params = VxlRenderParams {
        frame,
        ..Default::default()
    };
    assert_eq!(params.scale, 1.0);
    assert!(!params.use_buffer);
    let draw = vxl_raster::prepare_native_draw(vxl, hva, &params, Some(vpl), None)
        .expect("oracle MUST use the encoded native path, never the legacy fallback");
    assert!(vxl_raster::crop_fits(draw.rect));
    let sprite = draw.render_cpu(false).expect("native crop");
    assert!(sprite.hd.is_none());
    assert_eq!(
        sprite.palette_indices.len(),
        (sprite.width * sprite.height) as usize
    );
    let mut pixels = vec![CLEAR; SIDE * SIDE];
    // Preserve the engine's signed top-left offset, including center truncation.
    // No fitting, trimming, bounding-box alignment or best-fit pixel shift.
    for y in 0..sprite.height as usize {
        for x in 0..sprite.width as usize {
            let dx = SIDE as i32 / 2 + sprite.offset_x as i32 + x as i32;
            let dy = SIDE as i32 / 2 + sprite.offset_y as i32 + y as i32;
            assert!((0..SIDE as i32).contains(&dx) && (0..SIDE as i32).contains(&dy));
            let index = sprite.palette_indices[y * sprite.width as usize + x];
            if index != 0 {
                pixels[dy as usize * SIDE + dx as usize] = palette[usize::from(index)];
            }
        }
    }
    pixels
}

fn fixed_frame(source: Arc<Scene3d>, index: usize) -> Frame3d {
    let mut frame = fixture_frame(source);
    frame.size = [SIDE as u32; 2];
    frame.frame_index = index;
    // Native x right/y up; wgpu viewport flips clip Y. One model unit per
    // physical pixel, 0..1 depth with larger native camera Z nearer the eye.
    let camera = vxl_raster::body_draw_matrix(&VxlRenderParams::default());
    frame.view_projection = (Mat4::from_translation(Vec3::new(0.0, 0.0, 0.5))
        * Mat4::from_scale(Vec3::new(
            2.0 / SIDE as f32,
            2.0 / SIDE as f32,
            -1.0 / 256.0,
        ))
        * camera)
        .to_cols_array_2d();
    frame.eye = (camera.inverse().transform_vector3(Vec3::Z) * 128.0).to_array();
    frame
}

fn gpu_image(
    renderer: &Renderer3d,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    frame: &Frame3d,
) -> Pixels {
    let readback = ticket(renderer);
    let mut encoder = device.create_command_encoder(&Default::default());
    let (prepared, warning) = renderer
        .prepare(device, queue, &mut encoder, frame, Some(&readback.shared))
        .unwrap();
    assert!(warning.is_none(), "{warning:?}");
    queue.submit([encoder.finish()]);
    let image = await_capture(&readback, device);
    assert_eq!(image.size, [SIDE as u32; 2]);
    assert_eq!(image.rgba.len(), SIDE * SIDE * 4);
    drop(prepared);
    image.rgba.as_chunks::<4>().0.to_vec()
}

#[derive(Debug)]
struct MaskComparison {
    oracle: usize,
    preview: usize,
    intersection: usize,
    union: usize,
    oracle_core: usize,
    preview_core: usize,
    outside_edge_band: usize,
}
impl MaskComparison {
    fn matches(&self) -> bool {
        self.oracle_core >= 64
            && self.preview_core >= 64
            && self.intersection * 100 >= self.union * 90
            && self.outside_edge_band == 0
    }
}

fn boundary(mask: &[bool], x: usize, y: usize) -> bool {
    let value = mask[y * SIDE + x];
    (-EDGE..=EDGE).any(|dy| {
        (-EDGE..=EDGE).any(|dx| {
            let (px, py) = (x as isize + dx, y as isize + dy);
            let other = (0..SIDE as isize).contains(&px)
                && (0..SIDE as isize).contains(&py)
                && mask[py as usize * SIDE + px as usize];
            other != value
        })
    })
}

fn compare_masks(oracle: &[bool], preview: &[bool]) -> MaskComparison {
    assert_eq!(oracle.len(), SIDE * SIDE);
    assert_eq!(preview.len(), oracle.len());
    let mut stats = MaskComparison {
        oracle: 0,
        preview: 0,
        intersection: 0,
        union: 0,
        oracle_core: 0,
        preview_core: 0,
        outside_edge_band: 0,
    };
    for (i, (&a, &b)) in oracle.iter().zip(preview).enumerate() {
        stats.oracle += usize::from(a);
        stats.preview += usize::from(b);
        stats.intersection += usize::from(a && b);
        stats.union += usize::from(a || b);
        let (x, y) = (i % SIDE, i / SIDE);
        if a && !boundary(oracle, x, y) {
            stats.oracle_core += 1;
        }
        if b && !boundary(preview, x, y) {
            stats.preview_core += 1;
        }
        if a != b && !(boundary(oracle, x, y) && boundary(preview, x, y)) {
            stats.outside_edge_band += 1;
        }
    }
    stats
}

fn mask(pixels: &[[u8; 4]], color: Option<[u8; 4]>) -> Vec<bool> {
    pixels
        .iter()
        .map(|pixel| color.map_or(pixel[3] != 0, |color| *pixel == color))
        .collect()
}

fn expected_colors(mode: u8, palette: &[[u8; 4]; 256]) -> [[u8; 4]; 2] {
    // Pinned native facing-zero BlinnPhong pages, normal indices 1 and 4.
    let indices = if mode == 4 { [34, 98] } else { [32, 104] };
    indices.map(|i| palette[i])
}

fn assert_image_matches(
    oracle: &[[u8; 4]],
    preview: &[[u8; 4]],
    colors: [[u8; 4]; 2],
    label: &str,
) {
    for image in [oracle, preview] {
        assert_eq!(image.len(), SIDE * SIDE);
        assert!(
            image
                .iter()
                .all(|pixel| *pixel == CLEAR || colors.contains(pixel)),
            "{label}: unexpected PAL/VPL RGB, alpha, or background bytes"
        );
    }
    // Per-colour masks reject recolouring as well as holes, wrong normals,
    // shifted poses, lost components, mirroring, and incorrect overall scale.
    for color in [None, Some(colors[0]), Some(colors[1])] {
        let stats = compare_masks(&mask(oracle, color), &mask(preview, color));
        println!("{label}, color={color:?}, tolerance={EDGE}px: {stats:?}");
        assert!(
            stats.matches(),
            "{label}, color={color:?}, tolerance={EDGE}px: {stats:?}"
        );
    }
}

#[test]
fn native_raster_fixture_has_encoded_spans_nonzero_hva_and_pinned_vpl_colors() {
    let (vpl, palette) = lighting();
    let hva = animation();
    for mode in [2, 4] {
        let vxl = dense_vxl(mode);
        let first = native_image(&vxl, Some(&hva), 0, &vpl, &palette);
        let second = native_image(&vxl, Some(&hva), 1, &vpl, &palette);
        assert_ne!(first, second, "the native oracle must actually animate");
        for image in [&first, &second] {
            assert_image_matches(
                image,
                image,
                expected_colors(mode, &palette),
                "native fixture",
            );
        }
        let pose = preview_geometry::pose(&vxl, Some(&hva), 1).unwrap();
        assert_eq!(pose[0][3], [4.5, -3.0, 2.25, 1.0]);
    }
}

#[test]
fn native_raster_comparator_rejects_registration_holes_scale_and_color_swaps() {
    let oracle: Vec<bool> = (0..SIDE * SIDE)
        .map(|i| {
            let (x, y) = (i % SIDE, i / SIDE);
            ((20..66).contains(&x) && (25..65).contains(&y))
                || ((60..78).contains(&x) && (55..75).contains(&y))
        })
        .collect();
    let shift = |amount: usize| {
        (0..SIDE * SIDE)
            .map(|i| {
                let x = i % SIDE;
                x >= amount && oracle[i - amount]
            })
            .collect::<Vec<_>>()
    };
    assert!(
        compare_masks(&oracle, &shift(1)).matches(),
        "1px edge shift is allowed"
    );
    assert!(
        !compare_masks(&oracle, &shift(4)).matches(),
        "4px registration error"
    );
    let mirrored: Vec<_> = (0..SIDE * SIDE)
        .map(|i| oracle[i / SIDE * SIDE + SIDE - 1 - i % SIDE])
        .collect();
    assert!(!compare_masks(&oracle, &mirrored).matches());
    let mut hole = oracle.clone();
    for y in 40..44 {
        for x in 40..44 {
            hole[y * SIDE + x] = false;
        }
    }
    assert!(
        compare_masks(&oracle, &hole).outside_edge_band > 0,
        "interior holes are never edge tolerance"
    );
    let eroded: Vec<_> = (0..SIDE * SIDE)
        .map(|i| oracle[i] && !boundary(&oracle, i % SIDE, i / SIDE))
        .collect();
    let eroded_twice: Vec<_> = (0..SIDE * SIDE)
        .map(|i| eroded[i] && !boundary(&eroded, i % SIDE, i / SIDE))
        .collect();
    assert!(!compare_masks(&oracle, &eroded_twice).matches());
    let colors = [[201, 41, 73, 255], [19, 151, 233, 255]];
    let a: Pixels = oracle
        .iter()
        .map(|&on| if on { colors[0] } else { CLEAR })
        .collect();
    let b: Pixels = oracle
        .iter()
        .map(|&on| if on { colors[1] } else { CLEAR })
        .collect();
    assert!(compare_masks(&mask(&a, None), &mask(&b, None)).matches());
    assert!(!compare_masks(&mask(&a, Some(colors[0])), &mask(&b, Some(colors[0]))).matches());
}

#[test]
#[ignore = "requires a GPU adapter; dense native VXL silhouette/PAL/VPL oracle, 2px edges, >=90% IoU"]
fn gpu_fixed_game_view_matches_native_dense_vxl_silhouette_and_colors() {
    let (device, queue) = gpu_device();
    let renderer = Renderer3d::try_new(&device, wgpu::TextureFormat::Bgra8Unorm).unwrap();
    let (vpl, palette) = lighting();
    let hva = animation();
    for mode in [2, 4] {
        let vxl = dense_vxl(mode);
        let source = mesh_scene(&vxl, Some(&hva), &vpl, palette);
        for index in 0..2 {
            let oracle = native_image(&vxl, Some(&hva), index, &vpl, &palette);
            let preview = gpu_image(
                &renderer,
                &device,
                &queue,
                &fixed_frame(source.clone(), index as usize),
            );
            assert_image_matches(
                &oracle,
                &preview,
                expected_colors(mode, &palette),
                &format!("mode={mode}, HVA frame={index}"),
            );
        }
    }
}

fn enlarged_cell() -> VxlFile {
    encoded_vxl([1; 3], [-6.0, -4.0, -3.0, 6.0, 4.0, 3.0], 4, |_| {
        Some((40, 1))
    })
}

#[test]
fn native_enlarged_cell_proves_point_writes_are_not_surface_coverage() {
    let vxl = enlarged_cell();
    let (vpl, palette) = lighting();
    let oracle = native_image(&vxl, None, 0, &vpl, &palette);
    assert_eq!(mask(&oracle, None).into_iter().filter(|on| *on).count(), 1);
    let geometry = preview_geometry::build(&vxl, GeometryLimits::default(), &|| false).unwrap();
    assert_eq!(geometry.limbs[0].vertices.len(), 24);
    assert_eq!(geometry.limbs[0].indices.len(), 36);
    assert_eq!(
        geometry.limbs[0].bounds,
        Some(([-6.0, -4.0, -3.0], [6.0, 4.0, 3.0]))
    );
    // Native emits one point regardless of bounds extent; mesh emits a whole
    // cuboid. This disagreement is an algorithm limitation, not a fuzzy edge.
}

#[test]
#[ignore = "requires a GPU adapter; documents sparse/enlarged point-vs-surface limitation, not parity"]
fn gpu_native_enlarged_cell_difference_exceeds_allowed_edge_band() {
    let (device, queue) = gpu_device();
    let renderer = Renderer3d::try_new(&device, wgpu::TextureFormat::Bgra8Unorm).unwrap();
    let vxl = enlarged_cell();
    let (vpl, palette) = lighting();
    let oracle = native_image(&vxl, None, 0, &vpl, &palette);
    let source = mesh_scene(&vxl, None, &vpl, palette);
    let preview = gpu_image(&renderer, &device, &queue, &fixed_frame(source, 0));
    let stats = compare_masks(&mask(&oracle, None), &mask(&preview, None));
    println!("enlarged-cell point/surface counterexample: {stats:?}");
    assert_eq!(stats.oracle, 1);
    assert!(
        stats.preview >= 64,
        "surface coverage must actually render: {stats:?}"
    );
    assert!(
        stats.outside_edge_band > 0,
        "algorithm difference cannot be hidden as edge noise: {stats:?}"
    );
    assert!(!stats.matches());
    let expected = palette[34];
    assert!(
        preview
            .iter()
            .all(|pixel| *pixel == CLEAR || *pixel == expected)
    );
}
