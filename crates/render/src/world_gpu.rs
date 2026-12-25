//! Static terrain/SHP/VXL scene pages; all primitives test the same Z attachment.
use crate::visibility::VisibilityIndex;
use anyhow::{Result, ensure};
use ra2_map_i18n::tr;
use ra2_map_scene::visual::{TerrainPreview, ViewOptions, VisualScene};
use std::sync::atomic::{AtomicU64, Ordering};
use wgpu::util::DeviceExt;

#[derive(Clone, Copy, PartialEq)]
struct FrameKey {
    rect: egui::Rect,
    flags: [u32; 4],
    transparent: bool,
    preview: Option<u64>,
}
#[derive(Clone, Copy, Default, serde::Serialize)]
pub struct ViewportStats {
    pub total_instances: usize,
    /// Submitted instances, including the narrow margin retained while panning.
    pub visible_instances: usize,
    pub draw_calls: usize,
    pub scene_renders: usize,
    pub cache_hits: usize,
    pub visibility_reuses: usize,
}
#[derive(Default)]
pub(crate) struct WorldCache {
    key: Option<FrameKey>,
    selection: Option<DrawList>,
    pub stats: ViewportStats,
}
struct DrawList {
    coverage: egui::Rect,
    visible: Vec<u32>,
    commands: Vec<Command>,
    preview_count: usize,
}
impl WorldCache {
    pub(crate) fn opaque_view(&self) -> Option<egui::Rect> {
        self.key
            .filter(|key| !key.transparent && key.preview.is_none())
            .map(|key| key.rect)
    }

    pub fn invalidate(&mut self) {
        self.key = None;
        self.selection = None;
    }

    fn dense_move(&self, key: FrameKey) -> bool {
        // Native-scale views typically submit only 1–2k tiles. For those a
        // fresh tight query costs less than processing a border on the GPU.
        const MIN_INSTANCES: usize = 4096;
        self.stats.visible_instances >= MIN_INSTANCES
            && self.key.is_some_and(|last| {
                key.preview.is_none()
                    && last.preview.is_none()
                    && last.flags == key.flags
                    && last.transparent == key.transparent
            })
    }
}
#[derive(Clone, Copy)]
struct Batch {
    page: usize,
    pipeline: usize,
    layer: u32,
}
struct Command {
    batch: Batch,
    range: std::ops::Range<u32>,
    preview: bool,
}

fn append_command(commands: &mut Vec<Command>, batch: Batch, index: u32, preview: bool) {
    if let Some(last) = commands.last_mut()
        && last.preview == preview
        && last.batch.page == batch.page
        && last.batch.pipeline == batch.pipeline
        && batch.layer < 256
        && last.batch.layer < 256
    {
        last.range.end = index + 1;
    } else {
        commands.push(Command {
            batch,
            range: index..index + 1,
            preview,
        });
    }
}

fn visible_commands(ids: &[u32], batches: &[Batch]) -> Vec<Command> {
    let mut commands = Vec::new();
    for (index, &id) in ids.iter().enumerate() {
        append_command(&mut commands, batches[id as usize], index as u32, false);
    }
    commands
}

fn preview_commands(
    visible: &[u32],
    batches: &[Batch],
    preview_visible: &[u32],
    preview_batches: &[Batch],
    preview_order: &[u32],
) -> Vec<Command> {
    let mut commands = Vec::new();
    let mut base = visible.iter().copied().enumerate().peekable();
    for (index, &id) in preview_visible.iter().enumerate() {
        while let Some(&(base_index, base_id)) = base.peek() {
            if base_id >= preview_order[id as usize] {
                break;
            }
            append_command(
                &mut commands,
                batches[base_id as usize],
                base_index as u32,
                false,
            );
            base.next();
        }
        append_command(
            &mut commands,
            preview_batches[id as usize],
            index as u32,
            true,
        );
    }
    for (index, id) in base {
        append_command(&mut commands, batches[id as usize], index as u32, false);
    }
    commands
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    position: [f32; 2],
    size: [f32; 2],
    atlas: [u32; 2],
    base: i32,
    layer: u32,
    /// RGB tint, or [lift, base intensity, mode] when layer bit 31 requests lamp sampling.
    /// W marks surfaces with a framework material to filter.
    tint: [f32; 4],
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct View {
    origin: [f32; 2],
    extent: [f32; 2],
    flags: [u32; 4],
}
#[derive(Clone)]
struct Page {
    color: wgpu::Texture,
    original: wgpu::Texture,
    framework: wgpu::Texture,
    unlit: wgpu::Texture,
    depth: wgpu::Texture,
}
impl Instance {
    fn new(scene: &VisualScene, draw: &ra2_map_scene::visual::Draw, atlas: [u32; 2]) -> Self {
        let s = &scene.surfaces[draw.surface];
        use ra2_map_scene::visual::LampMode;
        let (projected, [r, g, b]) = match (&scene.lamps, draw.light_level) {
            (Some(lamps), Some((level, mode))) => {
                let projection = match mode {
                    LampMode::Cell => 0.,
                    LampMode::TerrainDepth => 1.,
                    LampMode::Scheme => 2.,
                };
                (
                    1 << 31,
                    [f32::from(level) * 15., lamps.intensity(level), projection],
                )
            }
            _ => (0, draw.tint),
        };
        Self {
            position: draw.position,
            size: s.size.map(|n| n as f32),
            atlas,
            base: draw.base,
            layer: projected | draw.layer | (u32::from(s.blend) << 8),
            tint: [r, g, b, if s.framework.is_empty() { 0. } else { 1. }],
        }
    }
}

fn scene_instances(
    scene: &VisualScene,
    placements: &[(usize, [u32; 2])],
) -> (Vec<Instance>, Vec<Batch>) {
    let mut instances = Vec::with_capacity(scene.draws.len());
    let mut batches = Vec::with_capacity(scene.draws.len());
    for d in &scene.draws {
        let (page, atlas) = placements[d.surface];
        instances.push(Instance::new(scene, d, atlas));
        batches.push(Batch {
            page,
            pipeline: if d.layer == 0 {
                0
            } else if d.writes {
                1
            } else {
                2
            },
            layer: d.layer | (u32::from(scene.surfaces[d.surface].blend) << 8),
        });
    }
    (instances, batches)
}

fn visibility_index(instances: &[Instance]) -> VisibilityIndex {
    VisibilityIndex::new(
        instances
            .iter()
            .map(|i| egui::Rect::from_min_size(i.position.into(), i.size.into())),
    )
}

/// A packed draw needs the preceding color under its entire footprint.
/// Round outwards so a partially covered edge pixel is never omitted.
fn packed_region(
    instance: &Instance,
    rect: egui::Rect,
    size: [u32; 2],
) -> Option<(wgpu::Origin3d, wgpu::Extent3d)> {
    let pixels = egui::vec2(size[0] as f32, size[1] as f32);
    let project = |p: egui::Pos2| (p - rect.min) / rect.size() * pixels;
    let position = egui::Pos2::from(instance.position);
    let min = project(position).floor().max(egui::Vec2::ZERO);
    let max = project(position + egui::Vec2::from(instance.size)).ceil();
    let (x, y) = (min.x as u32, min.y as u32);
    let right = (max.x as u32).min(size[0]);
    let bottom = (max.y as u32).min(size[1]);
    if right <= x || bottom <= y {
        return None;
    }
    Some((
        wgpu::Origin3d { x, y, z: 0 },
        wgpu::Extent3d {
            width: right - x,
            height: bottom - y,
            depth_or_array_layers: 1,
        },
    ))
}

#[derive(Clone)]
struct LampTexture {
    source: Option<std::sync::Arc<ra2_map_scene::visual::Lamps>>,
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
}

impl LampTexture {
    fn upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &VisualScene,
        old: Option<&Self>,
    ) -> Self {
        if let Some(old) = old
            && match (&old.source, &scene.lamps) {
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        {
            return old.clone();
        }
        let mut pixels = Vec::new();
        let mut params = [0f32; 4];
        let [width, height] = if let Some(lamps) = &scene.lamps {
            let [w, h] = lamps.grid.tex_size();
            lamps.grid.pack_rect_f16([0, 0, w - 1, h - 1], &mut pixels);
            params[..3].copy_from_slice(&lamps.rgb);
            params[3] = lamps.grid.texels_per_lepton();
            [w, h]
        } else {
            pixels.resize(4, 0);
            [1, 1]
        };
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("Building lights"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            bytemuck::cast_slice(&pixels),
        );
        Self {
            source: scene.lamps.clone(),
            view: texture.create_view(&Default::default()),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            params: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Scenario light"),
                contents: bytemuck::bytes_of(&params),
                usage: wgpu::BufferUsages::UNIFORM,
            }),
        }
    }
}

pub(crate) struct WorldGpu {
    lamps: LampTexture,
    placements: Vec<(usize, [u32; 2])>,
    surfaces: Vec<std::sync::Arc<ra2_map_scene::visual::Surface>>,
    cpu_instances: Vec<Instance>,
    pub uploaded_bytes: usize,
    pub incremental: bool,
    pipelines: std::sync::Arc<[wgpu::RenderPipeline; 3]>,
    pages: Vec<Page>,
    instances: wgpu::Buffer,
    batches: Vec<Batch>,
    visibility: VisibilityIndex,
}
/// GPU resources for one provisional terrain plan and viewport target.
pub struct TerrainPreviewGpu {
    id: u64,
    world: WorldGpu,
    order: Vec<u32>,
    replaced: Vec<u32>,
    visible: wgpu::Buffer,
    bindings: Vec<wgpu::BindGroup>,
}

pub(crate) enum TerrainLayer<'a> {
    Opaque(Option<&'a TerrainPreviewGpu>),
    Transparent,
}

impl TerrainPreviewGpu {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pipelines: std::sync::Arc<[wgpu::RenderPipeline; 3]>,
        target: &super::terrain_gpu::Target,
        preview: TerrainPreview,
        base: &WorldGpu,
    ) -> Result<Self> {
        static ID: AtomicU64 = AtomicU64::new(1);
        let world = WorldGpu::new_with_width(
            device,
            queue,
            &preview.visual,
            pipelines,
            512,
            Some(&base.lamps),
        )?;
        let visible = world.visible_buffer(device);
        let bindings = world.bindings(device, &target.uniform, &visible, &target.destination);
        Ok(Self {
            id: ID.fetch_add(1, Ordering::Relaxed),
            world,
            order: preview.order,
            replaced: preview.replaced,
            visible,
            bindings,
        })
    }
}

impl WorldGpu {
    pub(crate) fn bounds(&self) -> Option<egui::Rect> {
        self.visibility.bounds()
    }

    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &VisualScene,
        pipelines: std::sync::Arc<[wgpu::RenderPipeline; 3]>,
    ) -> Result<Self> {
        Self::new_with_width(device, queue, scene, pipelines, 2048, None)
    }

    fn new_with_width(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &VisualScene,
        pipelines: std::sync::Arc<[wgpu::RenderPipeline; 3]>,
        minimum_width: u32,
        lamps: Option<&LampTexture>,
    ) -> Result<Self> {
        let limit = device.limits().max_texture_dimension_2d.min(8192);
        let widest = scene
            .surfaces
            .iter()
            .map(|surface| surface.size[0])
            .max()
            .unwrap_or(1);
        // Align image origins so level 1 never shares a texel with a neighbor.
        let width = widest.max(minimum_width).next_multiple_of(2).min(limit);
        let mut placements = Vec::new();
        let (mut x, mut y, mut row, mut page) = (0, 0, 0, 0usize);
        let mut heights = Vec::new();
        for s in &scene.surfaces {
            let [w, h] = s.size;
            ensure!(
                w <= width && h <= limit,
                tr!(render.object_image_exceeds_gpu_atlas_size)
            );
            if x + w > width {
                x = 0;
                y += row;
                row = 0;
            }
            if y + h > limit {
                heights.push((y + row).max(2));
                page += 1;
                x = 0;
                y = 0;
                row = 0;
            }
            ensure!(page < 32, tr!(render.static_scene_exceeds_32_page_atlas));
            placements.push((page, [x, y]));
            x += w.next_multiple_of(2);
            row = row.max(h.next_multiple_of(2));
        }
        heights.push((y + row).max(2));
        let mut pages = Vec::new();
        for (p, &height) in heights.iter().enumerate() {
            let mut rgba = vec![0; (width * height * 4) as usize];
            let mut color_mip = vec![0; (width * height) as usize];
            let mut original_mip = color_mip.clone();
            let mut original = rgba.clone();
            let mut framework = rgba.clone();
            let mut unlit = vec![0; (width * height) as usize];
            let mut depth = vec![0u16; (width * height) as usize];
            for (s, &(page, pos)) in scene.surfaces.iter().zip(&placements) {
                if page != p {
                    continue;
                }
                let w = s.size[0] as usize;
                let mip = s.color_mip(&s.rgba);
                let raw_mip = (!s.original.is_empty() && s.original != s.rgba)
                    .then(|| s.color_mip(&s.original));
                let raw = raw_mip.as_ref().unwrap_or(&mip);
                let stride = w.div_ceil(2) * 4;
                for y in 0..s.size[1].div_ceil(2) as usize {
                    let dst = ((pos[1] as usize / 2 + y) * (width as usize / 2)
                        + pos[0] as usize / 2)
                        * 4;
                    let src = y * stride;
                    color_mip[dst..dst + stride].copy_from_slice(&mip[src..src + stride]);
                    original_mip[dst..dst + stride].copy_from_slice(&raw[src..src + stride]);
                }
                for y in 0..s.size[1] as usize {
                    let dst = (pos[1] as usize + y) * width as usize + pos[0] as usize;
                    let src = y * w;
                    rgba[dst * 4..(dst + w) * 4].copy_from_slice(&s.rgba[src * 4..(src + w) * 4]);
                    let raw = if s.original.is_empty() {
                        &s.rgba
                    } else {
                        &s.original
                    };
                    original[dst * 4..(dst + w) * 4].copy_from_slice(&raw[src * 4..(src + w) * 4]);
                    let schematic = if s.framework.is_empty() {
                        &s.rgba
                    } else {
                        &s.framework
                    };
                    framework[dst * 4..(dst + w) * 4]
                        .copy_from_slice(&schematic[src * 4..(src + w) * 4]);
                    // R8Unorm encodes ramp filler as 1/4 and unlit pixels as 1.
                    if !s.mip_mask.is_empty() {
                        for (out, &index) in unlit[dst..dst + w]
                            .iter_mut()
                            .zip(&s.mip_mask[src..src + w])
                        {
                            if index == 0 {
                                *out = 64;
                            }
                        }
                    }
                    if !s.unlit.is_empty() {
                        for (out, &flag) in
                            unlit[dst..dst + w].iter_mut().zip(&s.unlit[src..src + w])
                        {
                            if flag != 0 {
                                *out = 255;
                            }
                        }
                    }
                    depth[dst..dst + w].copy_from_slice(&s.depth[src..src + w]);
                }
            }
            let texture = |format, bytes: &[u8], bpp, mip: Option<&[u8]>| {
                let tex = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("Static scene atlas"),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: if mip.is_some() { 2 } else { 1 },
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                queue.write_texture(
                    tex.as_image_copy(),
                    bytes,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * bpp),
                        rows_per_image: Some(height),
                    },
                    tex.size(),
                );
                if let Some(mip) = mip {
                    let mut dst = tex.as_image_copy();
                    dst.mip_level = 1;
                    queue.write_texture(
                        dst,
                        mip,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(width / 2 * bpp),
                            rows_per_image: Some(height / 2),
                        },
                        wgpu::Extent3d {
                            width: width / 2,
                            height: height / 2,
                            depth_or_array_layers: 1,
                        },
                    );
                }
                tex
            };
            pages.push(Page {
                color: texture(wgpu::TextureFormat::Rgba8Unorm, &rgba, 4, Some(&color_mip)),
                original: texture(
                    wgpu::TextureFormat::Rgba8Unorm,
                    &original,
                    4,
                    Some(&original_mip),
                ),
                framework: texture(wgpu::TextureFormat::Rgba8Unorm, &framework, 4, None),
                unlit: texture(wgpu::TextureFormat::R8Unorm, &unlit, 1, None),
                depth: texture(
                    wgpu::TextureFormat::R16Uint,
                    bytemuck::cast_slice(&depth),
                    2,
                    None,
                ),
            });
        }
        let (instances, batches) = scene_instances(scene, &placements);
        let visibility = visibility_index(&instances);
        let gpu_instances = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Static scene instances"),
            contents: if instances.is_empty() {
                &[0; 48]
            } else {
                bytemuck::cast_slice(&instances)
            },
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
        });
        Ok(Self {
            uploaded_bytes: scene.draws.len() * 48,
            incremental: false,
            lamps: LampTexture::upload(device, queue, scene, lamps),
            cpu_instances: instances,
            placements,
            surfaces: scene.surfaces.clone(),
            pipelines,
            pages,
            instances: gpu_instances,
            batches,
            visibility,
        })
    }
    /// Share atlas textures, but give each published scene its own instances.
    /// Unchanged chunks are copied on the GPU; only dirty chunks are uploaded.
    pub fn updated(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &VisualScene,
    ) -> Option<Self> {
        if scene.surfaces.len() < self.surfaces.len()
            || !scene
                .surfaces
                .iter()
                .zip(&self.surfaces)
                .all(|(a, b)| std::sync::Arc::ptr_eq(a, b))
        {
            return None;
        }
        let mut pages = self.pages.clone();
        let mut placements = self.placements.clone();
        if scene.surfaces.len() > self.surfaces.len() {
            // Append immutable pages for new cliff/object materials. Published
            // scenes keep their original textures and atlas coordinates.
            let mut additions = VisualScene::default();
            additions
                .surfaces
                .extend_from_slice(&scene.surfaces[self.surfaces.len()..]);
            let extra = Self::new(device, queue, &additions, self.pipelines.clone()).ok()?;
            if pages.len() + extra.pages.len() > 32 {
                return None; // The full path compacts all retained surfaces.
            }
            let offset = pages.len();
            placements.extend(
                extra
                    .placements
                    .iter()
                    .map(|&(page, pos)| (page + offset, pos)),
            );
            pages.extend(extra.pages);
        }
        let (next, batches) = scene_instances(scene, &placements);
        let stride = std::mem::size_of::<Instance>();
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Replacement scene instances"),
            size: (next.len().max(1) * stride) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut uploaded_bytes = 0;
        for (chunk, data) in next.chunks(256).enumerate() {
            let start = chunk * 256;
            let offset = (start * stride) as u64;
            let bytes = bytemuck::cast_slice::<_, u8>(data);
            if self
                .cpu_instances
                .get(start..start + data.len())
                .is_some_and(|old| bytemuck::cast_slice::<_, u8>(old) == bytes)
            {
                encoder.copy_buffer_to_buffer(
                    &self.instances,
                    offset,
                    &instances,
                    offset,
                    bytes.len() as u64,
                );
            } else {
                queue.write_buffer(&instances, offset, bytes);
                uploaded_bytes += bytes.len();
            }
        }
        // Copies and writes touch disjoint chunks, so both can be submitted
        // together without overwriting a dirty upload or the previous scene.
        queue.submit([encoder.finish()]);
        Some(Self {
            visibility: visibility_index(&next),
            cpu_instances: next,
            lamps: LampTexture::upload(device, queue, scene, Some(&self.lamps)),
            uploaded_bytes,
            incremental: true,
            pipelines: self.pipelines.clone(),
            pages,
            placements,
            surfaces: scene.surfaces.clone(),
            instances,
            batches,
        })
    }
    pub fn visible_buffer(&self, device: &wgpu::Device) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Viewport visible instance IDs"),
            size: self.batches.len().max(1) as u64 * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }
    pub fn bindings(
        &self,
        device: &wgpu::Device,
        uniform: &wgpu::Buffer,
        visible: &wgpu::Buffer,
        destination: &wgpu::Texture,
    ) -> Vec<wgpu::BindGroup> {
        if self.pages.is_empty() {
            return Vec::new();
        }
        let destination_view = destination.create_view(&Default::default());
        self.pages
            .iter()
            .map(|p| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &self.pipelines[0].get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: uniform.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(
                                &p.color.create_view(&Default::default()),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(
                                &p.original.create_view(&Default::default()),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(
                                &p.depth.create_view(&Default::default()),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: self.instances.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: visible.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: wgpu::BindingResource::TextureView(
                                &p.framework.create_view(&Default::default()),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 7,
                            resource: wgpu::BindingResource::TextureView(&destination_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 9,
                            resource: wgpu::BindingResource::TextureView(&self.lamps.view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 10,
                            resource: wgpu::BindingResource::Sampler(&self.lamps.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 11,
                            resource: self.lamps.params.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 8,
                            resource: wgpu::BindingResource::TextureView(
                                &p.unlit.create_view(&Default::default()),
                            ),
                        },
                    ],
                })
            })
            .collect()
    }
    pub fn render(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        queue: &wgpu::Queue,
        target: &super::terrain_gpu::Target,
        rect: egui::Rect,
        options: ViewOptions,
    ) {
        self.render_layer(
            encoder,
            queue,
            target,
            rect,
            options,
            TerrainLayer::Opaque(None),
        );
    }

    pub fn render_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        queue: &wgpu::Queue,
        target: &super::terrain_gpu::Target,
        rect: egui::Rect,
        options: ViewOptions,
        layer: TerrainLayer<'_>,
    ) {
        let (transparent, preview) = match layer {
            TerrainLayer::Opaque(preview) => (false, preview),
            TerrainLayer::Transparent => (true, None),
        };
        let key = FrameKey {
            rect,
            transparent,
            preview: preview.map(|p| p.id),
            flags: [
                options.overlays as u32,
                options.objects as u32,
                options.lighting as u32,
                options.remap as u32 | ((options.framework as u32) << 1),
            ],
        };
        // Target resources are bound to one immutable scene. A resize or scene
        // replacement creates a fresh target, invalidating this cache as well.
        let mut cache = target.world_cache.lock().unwrap();
        if cache.key == Some(key) {
            cache.stats.cache_hits += 1;
            return;
        }
        let moving = cache.dense_move(key) && self.visibility.intersects(rect);
        // Extents can differ by a few ulps after panning. Keep a small
        // overscan only on pans, so zooming in still narrows the draw list.
        let pan = moving
            && cache
                .key
                .is_some_and(|last| (last.rect.size() - rect.size()).abs().max_elem() < 0.01);
        // Once the whole scene fits, wheel zoom only changes the projection.
        // Reuse the ordered instance buffer, never the previous frame's pixels.
        let reuse = moving
            && cache.selection.as_ref().is_some_and(|list| {
                (pan && list.coverage.contains_rect(rect))
                    || self.visibility.bounds().is_some_and(|bounds| {
                        rect.contains_rect(bounds) && list.coverage.contains_rect(bounds)
                    })
            });
        if reuse {
            cache.stats.visibility_reuses += 1;
        } else {
            let coverage = if pan {
                rect.expand2(rect.size() * 0.125)
            } else {
                rect
            };
            cache.selection = Some(self.prepare_draws(queue, target, coverage, options, preview));
        }
        queue.write_buffer(
            &target.uniform,
            0,
            bytemuck::bytes_of(&View {
                origin: rect.min.into(),
                extent: rect.size().into(),
                flags: key.flags,
            }),
        );
        let list = cache.selection.as_ref().unwrap();
        let draw_count = self.encode_draws(encoder, target, rect, transparent, preview, list);
        // Only packed commands are skipped and each contains one instance.
        let skipped = list.commands.len() - draw_count;
        let visible_count = list.visible.len() + list.preview_count - skipped;
        cache.key = Some(key);
        cache.stats.total_instances = self.batches.len();
        cache.stats.visible_instances = visible_count;
        cache.stats.draw_calls = draw_count;
        cache.stats.scene_renders += 1;
    }

    fn prepare_draws(
        &self,
        queue: &wgpu::Queue,
        target: &super::terrain_gpu::Target,
        rect: egui::Rect,
        options: ViewOptions,
        preview: Option<&TerrainPreviewGpu>,
    ) -> DrawList {
        let mut visible = self.visibility.visible(rect);
        visible.retain(|&id| match self.batches[id as usize].layer & 255 {
            0 => preview.is_none_or(|p| p.replaced.binary_search(&id).is_err()),
            1 => options.overlays,
            2 => options.objects,
            _ => true,
        });
        let (commands, preview_count) = if let Some(preview) = preview {
            let preview_visible = preview.world.visibility.visible(rect);
            if !preview_visible.is_empty() {
                queue.write_buffer(&preview.visible, 0, bytemuck::cast_slice(&preview_visible));
            }
            let commands = preview_commands(
                &visible,
                &self.batches,
                &preview_visible,
                &preview.world.batches,
                &preview.order,
            );
            (commands, preview_visible.len())
        } else {
            (visible_commands(&visible, &self.batches), 0)
        };
        if !visible.is_empty() {
            // Only compact IDs change when panning; art and instance data stay
            // resident. Keep painter order for shadows and non-writing bodies.
            queue.write_buffer(&target.world_visible, 0, bytemuck::cast_slice(&visible));
        }
        DrawList {
            coverage: rect,
            visible,
            commands,
            preview_count,
        }
    }

    fn encode_draws(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &super::terrain_gpu::Target,
        rect: egui::Rect,
        transparent: bool,
        preview: Option<&TerrainPreviewGpu>,
        list: &DrawList,
    ) -> usize {
        let DrawList {
            visible, commands, ..
        } = list;
        let mut cursor = 0;
        let mut first = true;
        let mut next_copy = None;
        let mut draw_count = 0;
        loop {
            let start = cursor;
            if let Some((origin, size)) = next_copy.take() {
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        origin,
                        ..target.color.as_image_copy()
                    },
                    wgpu::TexelCopyTextureInfo {
                        origin,
                        ..target.destination.as_image_copy()
                    },
                    size,
                );
                cursor += 1;
            }
            while cursor < commands.len() && commands[cursor].batch.layer < 256 {
                cursor += 1;
            }
            let end = cursor;
            // Look ahead before choosing the depth store op. The pan margin
            // can contain packed draws entirely outside the actual viewport.
            while let Some(command) = commands.get(cursor)
                && command.batch.layer >= 256
            {
                let instance = &self.cpu_instances[visible[command.range.start as usize] as usize];
                next_copy = packed_region(instance, rect, target.size);
                if next_copy.is_some() {
                    break;
                }
                cursor += 1;
            }
            // The first pass clears even when all draws are clipped, or the
            // very first visible draw needs to snapshot the background.
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Static scene shared depth pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.color_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: if first && transparent {
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                        } else if first {
                            wgpu::LoadOp::Clear(wgpu::Color {
                                r: 11. / 255.,
                                g: 15. / 255.,
                                b: 20. / 255.,
                                a: 1.,
                            })
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: if first {
                            wgpu::LoadOp::Clear(1.)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        // Packed alpha draws need their predecessors' depth,
                        // but the final composite only samples color.
                        store: if cursor == commands.len() {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            for command in &commands[start..end] {
                pass.set_pipeline(&self.pipelines[command.batch.pipeline]);
                let bindings = if command.preview {
                    &preview.unwrap().bindings
                } else {
                    &target.world_bind
                };
                pass.set_bind_group(0, &bindings[command.batch.page], &[]);
                pass.draw(0..6, command.range.clone());
            }
            draw_count += end - start;
            drop(pass);
            first = false;
            if cursor == commands.len() {
                break;
            }
        }
        draw_count
    }
}

pub(crate) fn pipelines(device: &wgpu::Device) -> std::sync::Arc<[wgpu::RenderPipeline; 3]> {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Static scene shared Z"),
        source: wgpu::ShaderSource::Wgsl(include_str!("world.wgsl").into()),
    });
    let pipeline = |write, compare, layout: Option<&wgpu::PipelineLayout>| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Static scene native Z"),
            layout,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(write),
                depth_compare: Some(compare),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            primitive: Default::default(),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        })
    };
    let buffer = |binding, ty, visibility| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let tex = |binding, sample_type| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Static scene layout"),
        entries: &[
            buffer(
                0,
                wgpu::BufferBindingType::Uniform,
                wgpu::ShaderStages::VERTEX_FRAGMENT,
            ),
            tex(1, wgpu::TextureSampleType::Float { filterable: false }),
            tex(2, wgpu::TextureSampleType::Float { filterable: false }),
            tex(3, wgpu::TextureSampleType::Uint),
            tex(6, wgpu::TextureSampleType::Float { filterable: false }),
            tex(7, wgpu::TextureSampleType::Float { filterable: false }),
            tex(8, wgpu::TextureSampleType::Float { filterable: false }),
            tex(9, wgpu::TextureSampleType::Float { filterable: true }),
            wgpu::BindGroupLayoutEntry {
                binding: 10,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            buffer(
                11,
                wgpu::BufferBindingType::Uniform,
                wgpu::ShaderStages::FRAGMENT,
            ),
            buffer(
                4,
                wgpu::BufferBindingType::Storage { read_only: true },
                wgpu::ShaderStages::VERTEX,
            ),
            buffer(
                5,
                wgpu::BufferBindingType::Storage { read_only: true },
                wgpu::ShaderStages::VERTEX,
            ),
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&group)],
        immediate_size: 0,
    });
    let terrain = pipeline(true, wgpu::CompareFunction::LessEqual, Some(&layout));
    let building = pipeline(true, wgpu::CompareFunction::Less, Some(&layout));
    let body = pipeline(false, wgpu::CompareFunction::Less, Some(&layout));

    std::sync::Arc::new([terrain, building, body])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packed_region_clips_the_pan_margin_but_keeps_partial_edge_pixels() {
        let rect = egui::Rect::from_min_max(egui::pos2(-20., -8.), egui::pos2(20., 8.));
        let region = |x, y| {
            let instance = Instance {
                position: [x, y],
                size: [2., 2.],
                ..bytemuck::Zeroable::zeroed()
            };
            packed_region(&instance, rect, [20, 8])
                .map(|(p, size)| [p.x, p.y, size.width, size.height])
        };
        for (x, y) in [(-22., 0.), (20., 0.), (0., -10.), (0., 8.)] {
            assert_eq!(region(x, y), None);
        }
        assert_eq!(region(-21., -9.), Some([0, 0, 1, 1]));
        assert_eq!(region(19., 7.), Some([19, 7, 1, 1]));
        assert_eq!(region(1., 1.), Some([10, 4, 2, 2]));
    }

    #[test]
    fn visible_batches_keep_order_across_pages_and_depth_modes() {
        let batches = [
            Batch {
                page: 0,
                pipeline: 0,
                layer: 0,
            },
            Batch {
                page: 1,
                pipeline: 0,
                layer: 0,
            },
            Batch {
                page: 0,
                pipeline: 0,
                layer: 0,
            },
            Batch {
                page: 0,
                pipeline: 2,
                layer: 1,
            },
            Batch {
                page: 0,
                pipeline: 1,
                layer: 2,
            },
            Batch {
                page: 1,
                pipeline: 2,
                layer: 2,
            },
            Batch {
                page: 0,
                pipeline: 2,
                layer: 2,
            },
        ];
        // An invisible page between two visible ground tiles must not prevent
        // batching, while shadows, depth writers and bodies must stay ordered.
        let commands = visible_commands(&[0, 2, 3, 4, 5, 6], &batches);
        let actual: Vec<_> = commands
            .iter()
            .map(|c| (c.batch.page, c.batch.pipeline, c.range.clone()))
            .collect();
        assert_eq!(
            actual,
            vec![
                (0, 0, 0..2),
                (0, 2, 2..3),
                (0, 1, 3..4),
                (1, 2, 4..5),
                (0, 2, 5..6)
            ]
        );
        assert!(visible_commands(&[], &batches).is_empty());
    }
}
