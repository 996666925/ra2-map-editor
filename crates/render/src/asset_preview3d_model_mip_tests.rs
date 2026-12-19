//! Mip arithmetic + actual WGSL tests. GPU entry points are explicitly ignored;
//! the parent runs them in the unified validation, not during a native soak.
use super::{tests::*, *};

#[test]
fn model_mip_exact_chain_budget_including_thin_and_npot() {
    for (w, h, levels, bytes) in [
        (1, 1, 1, 4),
        (2, 1, 2, 12),
        (3, 1, 2, 16),
        (7, 1, 3, 44),
        (3, 5, 3, 72),
        (1024, 1024, 11, 5_592_404),
        (4096, 1, 13, 32_764),
        (1, 4096, 13, 32_764),
        (4096, 2, 13, 49_148),
        (4096, 4096, 13, 89_478_484),
    ] {
        assert_eq!(mip_chain(w, h).unwrap(), MipChain { levels, bytes });
        assert_eq!(mip_chain(h, w).unwrap(), MipChain { levels, bytes });
    }
    assert!(mip_chain(0, 1).is_err());
    assert!(mip_chain(1, 0).is_err());
    assert!(mip_chain(u32::MAX, u32::MAX).is_err());
    assert!(mip_chain(1 << 31, (1 << 31) - 1).is_err());
    assert!(checked_add(u64::MAX, 4).is_err());
    assert!(checked_mip_passes(usize::MAX, 2).is_err());
    assert!(checked_mip_passes(0, 0).is_err());
    assert_eq!(
        checked_mip_passes(MAX_MIP_PASSES - 12, 13).unwrap(),
        MAX_MIP_PASSES
    );
    assert!(checked_mip_passes(MAX_MIP_PASSES - 11, 13).is_err());
}

fn image(w: u32, h: u32, rgba: Vec<u8>) -> ModelImage {
    ModelImage {
        width: w,
        height: h,
        rgba,
    }
}
fn model_with_image(image: ModelImage, shared_data: bool) -> ModelScene3d {
    let mut source = scene();
    let model = Arc::make_mut(&mut source.model);
    model.images[0] = image;
    if shared_data {
        model.materials[0].normal_texture = Some(TextureRef { image: 0 });
        model.materials[0].emissive_texture = Some(TextureRef { image: 0 });
    }
    source
}
fn sidecar_image(image: Arc<ModelImage>) -> ModelTexture3d {
    ModelTexture3d {
        name: "mip fixture.png".into(),
        source: "decoded worker fixture".into(),
        image,
    }
}

#[test]
fn model_mip_plan_charges_shared_color_data_chains_once() {
    let mut source = model_with_image(image(3, 5, vec![255; 60]), true);
    let limits = wgpu::Limits::default();
    let p = plan(&source, &limits).unwrap();
    assert_eq!(p.budget.texture_bytes, 12 + 72 * 2);
    assert_eq!(p.budget.mip_passes, 4);
    assert_eq!(p.budget.textures, FALLBACK_TEXTURES + 2);
    assert_eq!(p.material_textures[1].base, p.material_textures[1].emissive);
    assert_ne!(p.material_textures[1].base, p.material_textures[1].normal);
    // Repeated node/primitive instances never duplicate mip resources/jobs.
    source.instances.truncate(1);
    assert_eq!(
        plan(&source, &limits).unwrap().budget.texture_bytes,
        p.budget.texture_bytes
    );
    let decoded = Arc::new(image(7, 1, vec![255; 28]));
    source.sidecars.base_color = Some(sidecar_image(decoded.clone()));
    source.sidecars.normals = Some(sidecar_image(decoded.clone()));
    source.sidecars.mask = Some(sidecar_image(decoded));
    let p = plan(&source, &limits).unwrap();
    // Sidecar color + sidecar data + embedded emissive, not one per material.
    assert_eq!(p.budget.texture_bytes, 12 + 44 * 2 + 72);
    assert_eq!(p.budget.mip_passes, 6);
    assert_eq!(p.budget.textures, FALLBACK_TEXTURES + 3);
    assert_eq!(p.material_textures[0].mask, p.material_textures[1].normal);
    assert_eq!(p.material_textures[0].base, p.material_textures[1].base);
    assert_eq!(
        p.budget.bytes,
        p.budget.geometry_bytes
            + p.budget.material_bytes
            + p.budget.texture_bytes
            + p.budget.frame_bytes * MAX_PREPARED_DRAWS as u64
    );
    assert_eq!(plan(&scene(), &limits).unwrap().budget.mip_passes, 0);
}

#[test]
fn model_mip_preflight_rejects_full_chain_not_just_base_bytes() {
    let source = model_with_image(image(4096, 1, vec![255; 4096 * 4]), false);
    let limits = wgpu::Limits::default();
    let chain = mip_chain(4096, 1).unwrap();
    let mut images = BTreeMap::new();
    let mut bytes = MAX_BYTES - chain.bytes;
    plan_material_textures(
        &source,
        Some(&source.model.materials[0]),
        &limits,
        &mut images,
        &mut bytes,
    )
    .unwrap();
    assert_eq!(bytes, MAX_BYTES);
    let mut images = BTreeMap::new();
    let mut bytes = MAX_BYTES - chain.bytes + 1;
    assert!(
        plan_material_textures(
            &source,
            Some(&source.model.materials[0]),
            &limits,
            &mut images,
            &mut bytes
        )
        .is_err()
    );
    assert!(images.is_empty()); // Rejection occurs before resource insertion/upload.
    let mut lower = limits.clone();
    lower.max_texture_dimension_2d = 4095;
    assert!(ModelPipeline::preflight(&source, &lower).is_err());
    lower = limits.clone();
    lower.max_color_attachments = 0;
    assert!(ModelPipeline::check_support(&lower).is_err());
    lower = limits;
    lower.max_color_attachment_bytes_per_sample = 7;
    assert!(ModelPipeline::check_support(&lower).is_err());
}

#[test]
fn model_mip_descriptor_cap_is_independent_of_small_payload() {
    let mut source = scene();
    let model = Arc::make_mut(&mut source.model);
    let primitive = model.meshes[0].primitives[0].clone();
    let material = model.materials[0].clone();
    model.meshes[0].primitives.clear();
    model.materials.clear();
    model.images.clear();
    let instance = source.instances[0].clone();
    source.instances.clear();
    for i in 0..820 {
        let mut p = primitive.clone();
        p.material = Some(i);
        model.meshes[0].primitives.push(p);
        let mut m = material.clone();
        m.base_color_texture = Some(TextureRef { image: i });
        model.materials.push(m);
        model.images.push(image(1024, 1, vec![255; 4096]));
        let mut instance = instance.clone();
        instance.primitive = i;
        source.instances.push(instance);
    }
    let limits = wgpu::Limits::default();
    let error = ModelPipeline::preflight(&source, &limits).unwrap_err();
    assert!(error.to_string().contains("mip descriptor/pass"), "{error}");
    source.instances.pop(); // 819 resources * ten mip passes fits under 8192.
    let budget = ModelPipeline::preflight(&source, &limits).unwrap();
    assert_eq!(budget.mip_passes, 8190);
    assert_eq!(budget.textures, 819 + FALLBACK_TEXTURES);
    assert_eq!(
        budget.texture_bytes,
        12 + 819 * mip_chain(1024, 1).unwrap().bytes
    );
    assert!(budget.bytes < MAX_BYTES / 8);
}

fn decode(byte: u8, srgb: bool) -> f64 {
    let v = f64::from(byte) / 255.0;
    if !srgb {
        v
    } else if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}
fn encode(v: f64, srgb: bool) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let v = if !srgb {
        v
    } else if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (v * 255.0).round() as u8
}
/// Independent high-precision reference of the locked core algorithm. Each
/// level is quantized before being fed to the next; never average float chains.
fn reference_mips(mut w: u32, mut h: u32, rgba: &[u8], srgb: bool) -> Vec<Vec<u8>> {
    let mut chain = vec![rgba.to_vec()];
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = vec![0; (nw * nh * 4) as usize];
        let previous = chain.last().unwrap();
        for y in 0..nh {
            for x in 0..nw {
                let mut sum = [0.0; 3];
                let mut alpha = 0.0;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let at = (((2 * y + dy).min(h - 1) * w + (2 * x + dx).min(w - 1)) * 4) as usize;
                    let a = f64::from(previous[at + 3]);
                    for c in 0..3 {
                        let v = if srgb {
                            decode(previous[at + c], true)
                        } else {
                            f64::from(previous[at + c])
                        };
                        sum[c] += v * a;
                    }
                    alpha += a;
                }
                let at = ((y * nw + x) * 4) as usize;
                if alpha > 0.0 {
                    for c in 0..3 {
                        next[at + c] = if srgb {
                            encode(sum[c] / alpha, true)
                        } else {
                            (sum[c] / alpha).round() as u8
                        };
                    }
                }
                next[at + 3] = (alpha / 4.0).round() as u8;
            }
        }
        chain.push(next);
        (w, h) = (nw, nh);
    }
    chain
}

#[test]
fn model_mip_reference_linear_alpha_weight_data_and_odd_tail_contract() {
    let black_white = [0, 0, 0, 255, 255, 255, 255, 255];
    assert_eq!(
        reference_mips(2, 1, &black_white, true)[1],
        [188, 188, 188, 255]
    );
    assert_eq!(
        reference_mips(2, 1, &black_white, false)[1],
        [128, 128, 128, 255]
    );
    let alpha = [255, 0, 0, 0, 0, 128, 255, 255];
    for srgb in [true, false] {
        assert_eq!(reference_mips(2, 1, &alpha, srgb)[1], [0, 128, 255, 128]);
        assert_eq!(
            reference_mips(2, 1, &[255, 0, 0, 0, 0, 255, 0, 0], srgb)[1],
            [0; 4]
        );
        assert_eq!(
            reference_mips(
                3,
                1,
                &[0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255],
                srgb
            )[1],
            [0, 0, 0, 255]
        );
        assert_eq!(reference_mips(1, 2, &alpha, srgb)[1], [0, 128, 255, 128]);
    }
    // No normal renormalization, including alpha-zero normals. Data half-up
    // quantization is visible again when the quantized mip is reduced.
    let data = [255, 0, 128, 1, 0, 255, 128, 2, 128, 128, 255, 0, 0, 0, 0, 0];
    let chain = reference_mips(4, 1, &data, false);
    assert_eq!(chain[1], [85, 170, 128, 2, 0, 0, 0, 0]);
    assert_eq!(chain[2], [85, 170, 128, 1]);
}

struct ReadMip {
    buffer: wgpu::Buffer,
    w: u32,
    h: u32,
    row: u32,
}
fn copy_chain(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    texture: &wgpu::Texture,
) -> Vec<ReadMip> {
    (0..texture.mip_level_count())
        .map(|level| {
            let w = (texture.width() >> level).max(1);
            let h = (texture.height() >> level).max(1);
            let row = (w * 4).div_ceil(256) * 256;
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("GLB every mip padded-row readback"),
                size: u64::from(row) * u64::from(h),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: level,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            ReadMip { buffer, w, h, row }
        })
        .collect()
}
fn finish_mips(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    commands: Vec<wgpu::CommandBuffer>,
    reads: &[ReadMip],
) -> Vec<Vec<u8>> {
    let submission = queue.submit(commands);
    let receivers: Vec<_> = reads
        .iter()
        .map(|read| {
            let (send, receive) = std::sync::mpsc::sync_channel(1);
            read.buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    send.send(result).unwrap();
                });
            receive
        })
        .collect();
    device
        .poll(wgpu::PollType::Wait {
            submission_index: submission,
            timeout: Some(std::time::Duration::from_secs(30)),
        })
        .unwrap();
    reads
        .iter()
        .zip(receivers)
        .map(|(read, receive)| {
            receive
                .recv_timeout(std::time::Duration::from_secs(1))
                .unwrap()
                .unwrap();
            let view = read
                .buffer
                .slice(..)
                .get_mapped_range()
                .expect("mapped mip readback");
            let mut rgba = Vec::with_capacity((read.w * read.h * 4) as usize);
            for y in 0..read.h as usize {
                rgba.extend_from_slice(
                    &view[y * read.row as usize..y * read.row as usize + read.w as usize * 4],
                );
            }
            drop(view);
            read.buffer.unmap();
            rgba
        })
        .collect()
}
fn assert_chain(actual: &[Vec<u8>], expected: &[Vec<u8>], srgb: bool) {
    assert_eq!(actual.len(), expected.len());
    for (level, (a, e)) in actual.iter().zip(expected).enumerate() {
        assert_eq!(a.len(), e.len());
        for (byte, (&a, &e)) in a.iter().zip(e).enumerate() {
            let tolerance = if level != 0 && byte % 4 != 3 && srgb {
                2
            } else {
                0
            };
            assert!(
                a.abs_diff(e) <= tolerance,
                "mip {level} byte {byte}: {a} != {e} (sRGB={srgb})"
            );
        }
    }
}

#[test]
#[ignore = "requires GPU adapter; actual mip WGSL, all levels, retry/completion, resource release"]
fn gpu_model_mip_color_data_chains_and_encoder_retry() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline = ModelPipeline::new(&device).unwrap();
    let mut fixtures = vec![
        image(2, 1, vec![0, 0, 0, 255, 255, 255, 255, 255]),
        image(2, 1, vec![255, 0, 0, 0, 0, 128, 255, 255]),
        image(3, 1, vec![0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255]),
        image(
            4,
            1,
            vec![255, 0, 128, 1, 0, 255, 128, 2, 128, 128, 255, 0, 0, 0, 0, 0],
        ),
        image(4, 4, [128, 128, 255, 0].repeat(16)),
    ];
    for (w, h) in [
        (1, 1),
        (3, 5),
        (7, 1),
        (1, 7),
        (16, 4),
        (1, 4096),
        (4096, 1),
    ] {
        let rgba = (0..w * h)
            .flat_map(|i| {
                [
                    ((i * 71 + 32) % 256) as u8,
                    ((i * 19 + 80) % 256) as u8,
                    ((i * 13 + 17) % 256) as u8,
                    [0, 1, 2, 80, 255][i as usize % 5],
                ]
            })
            .collect();
        fixtures.push(image(w, h, rgba));
    }
    for fixture in fixtures {
        let source = model_with_image(fixture, true);
        let expected_color = reference_mips(
            source.model.images[0].width,
            source.model.images[0].height,
            &source.model.images[0].rgba,
            true,
        );
        let expected_data = reference_mips(
            source.model.images[0].width,
            source.model.images[0].height,
            &source.model.images[0].rgba,
            false,
        );
        let gpu = pipeline.upload(&device, &queue, Arc::new(source)).unwrap();
        assert_eq!(gpu._textures.len(), FALLBACK_TEXTURES + 2);
        assert_eq!(gpu.bytes, gpu.budget.bytes);
        let count = gpu.budget.mip_passes;
        let mut dropped = device.create_command_encoder(&Default::default());
        assert_eq!(pipeline.encode_mips(&mut dropped, &gpu), count);
        drop(dropped);
        // An unrelated queue completion must NOT claim the discarded generation.
        let unrelated = queue.submit([]);
        device
            .poll(wgpu::PollType::Wait {
                submission_index: unrelated,
                timeout: Some(std::time::Duration::from_secs(30)),
            })
            .unwrap();
        assert_eq!(gpu.mips_ready.load(Ordering::Acquire), count == 0);
        let mut first = device.create_command_encoder(&Default::default());
        let mut second = device.create_command_encoder(&Default::default());
        assert_eq!(pipeline.encode_mips(&mut first, &gpu), count);
        assert_eq!(pipeline.encode_mips(&mut second, &gpu), count);
        let color = &gpu._textures[FALLBACK_TEXTURES]._texture;
        let data = &gpu._textures[FALLBACK_TEXTURES + 1]._texture;
        let color_reads = copy_chain(&device, &mut second, color);
        let data_reads = copy_chain(&device, &mut second, data);
        let split = color_reads.len();
        let reads: Vec<_> = color_reads.into_iter().chain(data_reads).collect();
        let actual = finish_mips(
            &device,
            &queue,
            vec![first.finish(), second.finish()],
            &reads,
        );
        assert_chain(&actual[..split], &expected_color, true);
        assert_chain(&actual[split..], &expected_data, false);
        assert!(gpu.mips_ready.load(Ordering::Acquire));
        let mut done = device.create_command_encoder(&Default::default());
        assert_eq!(pipeline.encode_mips(&mut done, &gpu), 0);
    }
    // Sidecar color/data aliasing covers base + normals + mask (embedded
    // emissive is the third chain). Default and explicit materials share jobs.
    let mut source = model_with_image(image(2, 1, vec![0, 0, 0, 255, 255, 255, 255, 255]), true);
    let decoded = Arc::new(image(1, 7, [128, 64, 255, 80].repeat(7)));
    source.sidecars.base_color = Some(sidecar_image(decoded.clone()));
    source.sidecars.normals = Some(sidecar_image(decoded.clone()));
    source.sidecars.mask = Some(sidecar_image(decoded.clone()));
    let p = plan(&source, &device.limits()).unwrap();
    let slots = p.material_textures[1];
    assert_eq!(slots.mask, slots.normal);
    let gpu = pipeline.upload(&device, &queue, Arc::new(source)).unwrap();
    let weak_scene = Arc::downgrade(&gpu.source);
    let weak_ready = Arc::downgrade(&gpu.mips_ready);
    let mut encoder = device.create_command_encoder(&Default::default());
    assert_eq!(pipeline.encode_mips(&mut encoder, &gpu), 5);
    let mut reads = copy_chain(&device, &mut encoder, &gpu._textures[slots.base]._texture);
    let split = reads.len();
    reads.extend(copy_chain(
        &device,
        &mut encoder,
        &gpu._textures[slots.mask]._texture,
    ));
    drop(gpu);
    assert!(weak_scene.upgrade().is_none()); // Callback never captures CPU scene.
    assert!(weak_ready.upgrade().is_some()); // Only completion flag retained.
    let actual = finish_mips(&device, &queue, vec![encoder.finish()], &reads);
    assert_chain(
        &actual[..split],
        &reference_mips(1, 7, &decoded.rgba, true),
        true,
    );
    assert_chain(
        &actual[split..],
        &reference_mips(1, 7, &decoded.rgba, false),
        false,
    );
    assert!(weak_ready.upgrade().is_none());
    let error = gpu_wait(validation.pop());
    assert!(error.is_none(), "GLB mip validation error: {error:?}");
}

#[test]
#[ignore = "requires GPU adapter; actual material minification and fractional trilinear LOD"]
fn gpu_model_mip_material_trilinear_minification() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline = ModelPipeline::new(&device).unwrap();
    // An 8x8 checker has black texel zero; all generated mips are linear 0.5.
    // At capture pixel (32,32), UV lands on black's center. dU/dPixel=slope/32,
    // so rho=8*slope/32 and lod=log2(slope/4). This distinguishes trilinear
    // from nearest-mip, plain bilinear, and gamma-space mip reduction.
    for (slope, lod) in [
        (4.0f32, 0.0f64),
        (4.0 * 2.0f32.sqrt(), 0.5),
        (8.0, 1.0),
        (32.0, 3.0),
    ] {
        let rgba = (0..64)
            .flat_map(|i| {
                let v = if (i % 8 + i / 8) % 2 == 0 { 0 } else { 255 };
                [v, v, v, 255]
            })
            .collect();
        let mut source = model_with_image(image(8, 8, rgba), false);
        source.instances.truncate(1);
        let model = Arc::make_mut(&mut source.model);
        let p = &mut model.meshes[0].primitives[0];
        p.uvs = Some(
            p.positions
                .iter()
                .map(|p| [slope * (p[2] - 1.0 / 64.0) + 1.0 / 16.0, 1.0 / 16.0])
                .collect(),
        );
        let gpu = pipeline.upload(&device, &queue, Arc::new(source)).unwrap();
        let mut encoder = device.create_command_encoder(&Default::default());
        let capture = encode_capture(
            &device,
            &mut encoder,
            &pipeline,
            &gpu,
            &frame(),
            wgpu::Color::TRANSPARENT,
        );
        let captures = finish_captures(&device, &queue, encoder, vec![capture]);
        let actual = center(&captures[0]);
        let expected = encode(decode(188, true) * lod.min(1.0), true);
        for &v in &actual[..3] {
            assert!(
                v.abs_diff(expected) <= 3,
                "trilinear LOD {lod}: {actual:?}, expected {expected}"
            );
        }
        assert_eq!(actual[3], 255);
        assert_eq!(&captures[0][..4], &[0; 4]);
    }
    let error = gpu_wait(validation.pop());
    assert!(
        error.is_none(),
        "GLB mip sampling validation error: {error:?}"
    );
}

/// Regression for the DX12 127-versus-128 failure. Float sums can be exact
/// integers while their quotient is still permitted to approach a tie from
/// below. A round/floor epsilon would bias near-ties, so use integer rationals.
#[test]
fn model_mip_data_half_up_uses_exact_integer_rational() {
    let just_below_half = f32::from_bits(127.5f32.to_bits() - 1);
    assert_eq!((just_below_half + 0.5).floor() as u32, 127);
    let (n, a) = (130_050u32, 1020u32);
    assert_eq!((2 * n + a) / (2 * a), 128);
    // Independent quotient/remainder oracle, below/at/above each rounding
    // boundary, for every possible nonzero four-texel alpha sum.
    for a in 1..=1020u32 {
        for byte in 0..=255u32 {
            let boundary = byte * a + a / 2;
            for n in [boundary.saturating_sub(1), boundary, boundary + 1] {
                if n > 255 * a {
                    continue;
                }
                let expected = n / a + u32::from(2 * (n % a) >= a);
                assert_eq!((2 * n + a) / (2 * a), expected, "N={n}, A={a}");
                assert!(2 * n + a <= 521_220);
            }
        }
        assert_eq!((a + 2) / 4, a / 4 + u32::from(a % 4 >= 2));
    }
}

#[test]
#[ignore = "requires GPU adapter; exact UNORM data half-up ties and all alpha sums on real WGSL"]
fn gpu_model_mip_data_integer_rounding_boundaries() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline = ModelPipeline::new(&device).unwrap();
    // Every pair (byte 0..254, alpha 1..255) forms a 2x2 tile whose RGB
    // means land exactly on half-byte boundaries. Includes the original
    // black/white fixture's 127.5 tie at alpha_sum=1020, in all channels.
    let (w, h) = (510u32, 510u32);
    let mut ties = vec![0u8; (w * h * 4) as usize];
    for alpha_index in 0..255u32 {
        for byte in 0..255u32 {
            for dy in 0..2u32 {
                for dx in 0..2u32 {
                    let at = (((alpha_index * 2 + dy) * w + byte * 2 + dx) * 4) as usize;
                    ties[at..at + 4].copy_from_slice(&[
                        (byte + dx) as u8,
                        (255 - byte - dx) as u8,
                        (127 + dy) as u8,
                        (alpha_index + 1) as u8,
                    ]);
                }
            }
        }
    }
    // Also test every total alpha 0..1020, including odd denominators and
    // near-half weighted fractions. Alpha-zero colored samples must not leak.
    let mut all_sums = vec![0u8; 2042 * 2 * 4];
    for sum in 0..=1020u32 {
        for dy in 0..2u32 {
            for dx in 0..2u32 {
                let i = dy * 2 + dx;
                let at = ((dy * 2042 + sum * 2 + dx) * 4) as usize;
                all_sums[at..at + 4].copy_from_slice(&[
                    (127 + dx) as u8,
                    if dy == 0 { 255 } else { 0 },
                    [0, 255, 127, 128][i as usize],
                    sum.saturating_sub(i * 255).min(255) as u8,
                ]);
            }
        }
    }
    for fixture in [image(w, h, ties), image(2042, 2, all_sums)] {
        let expected = reference_mips(fixture.width, fixture.height, &fixture.rgba, false);
        let source = model_with_image(fixture, true);
        let gpu = pipeline.upload(&device, &queue, Arc::new(source)).unwrap();
        let mut encoder = device.create_command_encoder(&Default::default());
        assert_eq!(
            pipeline.encode_mips(&mut encoder, &gpu),
            gpu.budget.mip_passes
        );
        let reads = copy_chain(
            &device,
            &mut encoder,
            &gpu._textures[FALLBACK_TEXTURES + 1]._texture,
        );
        let actual = finish_mips(&device, &queue, vec![encoder.finish()], &reads);
        // No tolerance: data and alpha must be EXACT at every stored mip.
        assert_chain(&actual, &expected, false);
    }
    let error = gpu_wait(validation.pop());
    assert!(
        error.is_none(),
        "GLB integer mip rounding validation error: {error:?}"
    );
}
