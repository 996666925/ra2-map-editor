//! Frozen native-projection map composition, distinct from the orbit viewport.
//! GPU triangle Z resolves each model page; native world Z resolves map pixels.
use super::*;
use super::{
    aircraft_placement::{AircraftPlacement, PlacementSample},
    context_worker::{Rendered, Service},
};
use ra2_map_assets::{
    assets::AssetInfo,
    catalog::Catalog,
    preview::{model3d::ModelAircraftPose3d, scene3d::Scene3d},
};
use ra2_map_document::document::{Baseline, MapDocument};
use ra2_map_render::asset_preview3d::{Frame3d, ReadbackImage3d, Renderer3d, Style3d};
use ra2_map_scene::visual::{ContextSprite, Draw, Surface, ViewOptions, VisualScene};
use ra2_map_voxel::{
    aircraft_shadow::{AircraftDepthContext, FootDepthCoefficients, static_aircraft_depth_terms},
    map::resolved_terrain::ResolvedTerrainGrid,
    native_z::{self, ZGradient},
};
use vera20k_core::rules::locomotor_type::LocomotorKind;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[path = "voxel_context.rs"]
mod voxel;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Key {
    Model(ModelKey),
    Voxel(Box<voxel::Key>),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ModelKey {
    visual: usize,
    baseline: usize,
    catalog: usize,
    model: usize,
    placement: AircraftPlacement,
    pose: ModelAircraftPose3d,
    shadows: bool,
    frames: Vec<Option<u32>>,
    visible: Vec<bool>,
    remap: Option<[u8; 3]>,
}

#[derive(Default)]
pub(super) struct NativeContext {
    pub(super) enabled: bool,
    service: Option<Service>,
    request: Option<u64>,
    key: Option<Key>,
    image: Option<ContextImage>,
    error: Option<String>,
}
struct ContextImage {
    image: Arc<DecodedImage>,
    texture: egui::TextureHandle,
    bounds: egui::Rect,
    draws: usize,
}
struct Input {
    key: ModelKey,
    scene: Arc<Scene3d>,
    visual: Arc<VisualScene>,
    terrain: Arc<ResolvedTerrainGrid>,
    baseline: Arc<Baseline>,
    catalog: Arc<Catalog>,
    type_id: String,
    sample: PlacementSample,
    renderer: Arc<Renderer3d>,
    gpu: eframe::egui_wgpu::RenderState,
}

impl Drop for Input {
    fn drop(&mut self) {
        // A cancelled job may enter prepare after the UI already cleared the
        // old source. Retire its caches again after its final GPU use; active
        // draw/submission leases remain valid. No UI join or GPU wait.
        self.renderer.clear();
    }
}

impl Browser {
    pub(crate) fn with_context_gpu(mut self, gpu: eframe::egui_wgpu::RenderState) -> Self {
        self.context_gpu = Some(gpu);
        self
    }

    #[cfg(any(test, feature = "smoke-test"))]
    pub(super) fn native_context_pixels(&self) -> Option<&Arc<DecodedImage>> {
        self.native_context.image.as_ref().map(|image| &image.image)
    }

    pub(super) fn clear_native_context(&mut self) {
        self.native_context.invalidate();
        self.native_context.enabled = false;
    }

    pub(super) fn native_context_key(&self) -> Option<Key> {
        if self.native3d.enabled {
            return voxel::key(self).map(|key| Key::Voxel(Box::new(key)));
        }
        let map = self.current_scene()?;
        map.terrain.as_ref()?;
        let objects = self.current_objects()?;
        let view = self.view3d.as_ref()?;
        let game = view.active_game()?;
        let placement = self.aircraft_view.as_ref()?.placement?;
        let (pose, shadows) = self.aircraft_frame_state();
        let pose = pose?;
        if !matches!(pose.locomotor, LocomotorKind::Fly | LocomotorKind::Rocket)
            || self.game_model_pending
            || self.request_id.is_some()
        {
            return None;
        }
        Some(Key::Model(ModelKey {
            visual: Arc::as_ptr(&map.visual) as usize,
            baseline: Arc::as_ptr(&map.baseline) as usize,
            catalog: Arc::as_ptr(&objects.catalog) as usize,
            model: Arc::as_ptr(&view.scene) as usize,
            placement,
            pose,
            shadows,
            frames: game.frames.clone(),
            visible: game.visible.clone(),
            remap: view.remap_enabled.then_some(view.remap),
        }))
    }

    pub(super) fn native_context_modes(&mut self, ui: &mut egui::Ui) {
        let key = self.native_context_key();
        if self.native_context.key.is_some() && self.native_context.key != key {
            self.native_context.invalidate();
        }
        if key.is_none() && !self.native_context.enabled {
            return;
        }
        let old = self.native_context.enabled;
        let mut enabled = old;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(
                &mut enabled,
                false,
                if self.native3d.enabled {
                    tr!("原生机身/阴影页")
                } else {
                    tr!("自由三维")
                },
            );
            ui.add_enabled_ui(key.is_some() || old, |ui| {
                ui.selectable_value(&mut enabled, true, tr!("地图遮挡快照"));
            });
        });
        if enabled != old {
            self.native_context.enabled = enabled;
            self.native_context.invalidate();
            self.playing = false;
            self.camera.reset_fit();
            if enabled && key.is_some() {
                self.start_native_context(ui.ctx());
            }
        }
    }

    pub(super) fn start_native_context(&mut self, ctx: &egui::Context) {
        self.native_context.invalidate();
        self.playing = false;
        let result = (|| -> Result<()> {
            let key = self
                .native_context_key()
                .context("Bind a published Aircraft map record in Game view first")?;
            let render: super::context_worker::Render = match key.clone() {
                Key::Voxel(voxel_key) => voxel::job(self, *voxel_key)?,
                Key::Model(model_key) => {
                    let map = self
                        .current_scene()
                        .context("Published map is unavailable")?;
                    let input = Input {
                        key: model_key,
                        scene: self
                            .view3d
                            .as_ref()
                            .context("Model is unavailable")?
                            .scene
                            .clone(),
                        visual: map.visual.clone(),
                        terrain: map
                            .terrain
                            .clone()
                            .context("Resolved terrain is unavailable")?,
                        baseline: map.baseline.clone(),
                        catalog: self
                            .current_objects()
                            .context("Published Rules are unavailable")?
                            .catalog
                            .clone(),
                        type_id: self
                            .aircraft_view
                            .as_ref()
                            .context("Aircraft identity is unavailable")?
                            .id
                            .clone(),
                        sample: self
                            .aircraft_placement_sample()
                            .context("Placement is unavailable")??,
                        renderer: self
                            .renderer3d
                            .clone()
                            .context("3D GPU renderer is unavailable")?,
                        gpu: self
                            .context_gpu
                            .clone()
                            .context("Native context GPU is unavailable")?,
                    };
                    Box::new(move |cancelled| render_context(input, cancelled))
                }
            };
            if self.native_context.service.is_none() {
                self.native_context.service = Some(Service::new(ctx.clone())?);
            }
            let id = self
                .native_context
                .service
                .as_ref()
                .expect("created")
                .request(render)?;
            self.native_context.request = Some(id);
            self.native_context.key = Some(key);
            Ok(())
        })();
        if let Err(error) = result {
            self.native_context.error = Some(format!("{error:#}"));
        }
    }

    pub(super) fn poll_native_context(&mut self, ctx: &egui::Context) {
        if self.native_context.key.is_some() && self.native_context.key != self.native_context_key()
        {
            self.native_context.invalidate();
            return;
        }
        let result = match &self.native_context.service {
            Some(service) => service.try_recv(),
            None => return,
        };
        let response = match result {
            Ok(Some(response)) => response,
            Ok(None) => return,
            Err(error) => {
                self.native_context.request = None;
                self.native_context.error = Some(format!("{error:#}"));
                self.native_context.service = None;
                return;
            }
        };
        if self.native_context.request != Some(response.id)
            || self.native_context.key != self.native_context_key()
        {
            return;
        }
        self.native_context.request = None;
        match response
            .result
            .and_then(|rendered| context_image(ctx, rendered))
        {
            Ok(image) => {
                self.native_context.image = Some(image);
                self.camera.reset_fit();
            }
            Err(error) => self.native_context.error = Some(format!("{error:#}")),
        }
    }

    pub(super) fn native_context_ui(&mut self, ui: &mut egui::Ui) {
        self.poll_native_context(ui.ctx());
        let valid = self.native_context_key().is_some();
        let mut generate = false;
        let mut cancel = false;
        let mut export = false;
        let mut panes = layout::preview_panes(ui, "native-context");
        if let Some(settings) = panes.settings.as_mut() {
            egui::ScrollArea::vertical().id_salt("native-context-inspector")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .auto_shrink([false, false]).show(settings, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                if self.native3d.enabled {
                    ui.small(tr!("固定游戏投影的 VXL 静态地图合成；机身使用当前 VPL 与阵营色，阴影使用独立原生遮罩，周边保留地图快照光照。"));
                } else {
                    ui.small(tr!("固定游戏投影的静态地图合成；使用原生深度处理地形、桥梁和对象遮挡。模型使用当前 Game 材质光照，周边保留地图快照光照。"));
                }
                ui.small(tr!("高度与桥面标志是测试输入；此视图不运行游戏世界，也不生成三维地形网格。修改模型姿态或地图后需要重新生成。"));
                let busy = self.native_context.request.is_some();
                let has_pixels = self.native_context.image.is_some();
                ui.horizontal_wrapped(|ui| {
                    generate = ui.add_enabled(valid && !busy, egui::Button::new(tr!("生成地图快照"))).clicked();
                    cancel = ui.add_enabled(busy, egui::Button::new(tr!("取消"))).clicked();
                    if ui.add_enabled(has_pixels, egui::Button::new(tr!("适应视图"))).clicked() { self.camera.reset_fit(); }
                    if ui.add_enabled(has_pixels, egui::Button::new("1:1")).clicked() { self.camera.one_to_one(ui.ctx().pixels_per_point()); }
                    export = ui.add_enabled(has_pixels && !self.exporter.busy(), egui::Button::new(tr!("导出 PNG…"))).clicked();
                });
                let status = if let Some(error) = &self.native_context.error {
                    error.as_str()
                } else if busy {
                    tr!("正在生成地图遮挡快照…")
                } else if !valid {
                    if self.native3d.enabled { tr!("请在 Rules 飞机姿态页绑定有效的地图飞机记录。") }
                    else { tr!("请在 Game 视图绑定有效的地图飞机记录。") }
                } else { "" };
                layout::status_line(ui, status);
                let metadata = self.native_context.image.as_ref().map(|image| format!("{} × {} px · {} {} · [{:.0}, {:.0}]",image.image.info.width,image.image.info.height,image.draws,tr!("绘制通道"),image.bounds.min.x,image.bounds.min.y)).unwrap_or_default();
                layout::status_line(ui, &metadata);
                ui.small(tr!("拖动平移 · 滚轮缩放 · 双击适应视图"));
                layout::status_line(ui, self.export_status.as_deref().unwrap_or(""));
            });
        }
        let ui = &mut panes.canvas;
        if cancel {
            self.native_context.invalidate();
        }
        if generate {
            self.start_native_context(ui.ctx());
        }
        if let Some(image) = &self.native_context.image {
            let texture = image.texture.clone();
            let pixels = image.image.clone();
            let size = [pixels.info.width, pixels.info.height];
            if export
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("PNG", &["png"])
                    .set_file_name("aircraft-map-context.png")
                    .save_file()
            {
                self.export_status = self
                    .exporter
                    .start(ui.ctx(), pixels, size, [0, 0], path)
                    .err()
                    .map(|error| format!("{error:#}"));
            }
            self.image_canvas(ui, &texture, size, size, [0, 0], false);
        } else {
            let size = ui.available_size().max(egui::Vec2::splat(1.));
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            self.canvas_rect = Some(rect);
            ui.painter().rect_filled(rect, 0., theme::SURFACE);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                if self.native_context.request.is_some() {
                    tr!("正在生成地图遮挡快照…")
                } else {
                    tr!("生成快照以检查地图遮挡。")
                },
                egui::FontId::proportional(14.),
                egui::Color32::GRAY,
            );
        }
        if self.native_context.request.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(20));
        }
    }
}
impl NativeContext {
    pub(super) fn invalidate(&mut self) {
        if let Some(service) = &self.service {
            service.cancel();
        }
        self.request = None;
        self.key = None;
        self.image = None;
        self.error = None;
    }
}

fn context_image(ctx: &egui::Context, rendered: Rendered) -> Result<ContextImage> {
    let [width, height] = rendered.image.size;
    let limit = ctx.input(|i| i.max_texture_side);
    ensure!(
        width > 0 && height > 0 && width as usize <= limit && height as usize <= limit,
        "Map context exceeds GPU texture limits"
    );
    ensure!(
        rendered.image.rgba.len() as u64 == u64::from(width) * u64::from(height) * 4,
        "Invalid map context pixels"
    );
    let texture = ctx.load_texture(
        "asset-preview-native-context",
        egui::ColorImage::from_rgba_unmultiplied(
            [width as usize, height as usize],
            &rendered.image.rgba,
        ),
        egui::TextureOptions::NEAREST,
    );
    Ok(ContextImage {
        texture,
        bounds: rendered.bounds,
        draws: rendered.draw_count,
        image: Arc::new(DecodedImage {
            model_remap_gain: None,
            info: AssetInfo {
                name: "Aircraft map context".into(),
                source: "Published native map snapshot".into(),
                palette: String::new(),
                palette_source: String::new(),
                index: 0,
                count: 1,
                offset: [0, 0],
                width,
                height,
            },
            indices: Vec::new(),
            rgba: rendered.image.rgba,
        }),
    })
}

/// Read back one native model page without painting it into the live UI.
fn capture(
    input: &Input,
    crop_size: [u32; 2],
    projection: [[f32; 4]; 4],
    pose: ModelAircraftPose3d,
    shadow: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<ReadbackImage3d> {
    ensure!(!cancelled(), "Map context cancelled");
    let frame = Frame3d {
        scene: input.scene.clone(),
        view_projection: projection,
        eye: [0.; 3],
        frame_index: 0,
        model_clip: None,
        model_seconds: 0.,
        model_shadows: shadow,
        model_game_frames: Some(input.key.frames.clone()),
        model_ground_pose: None,
        model_aircraft_pose: Some(pose),
        visible: if shadow {
            vec![false; input.key.visible.len()]
        } else {
            input.key.visible.clone()
        },
        turret_yaw: 0.,
        barrel_pitch: 0.,
        style: Style3d::Game,
        remap: input.key.remap,
        grid: false,
        axes: false,
        background: [0.; 4],
        size: crop_size,
        light_direction: [0.; 3],
        light_intensity: 0.,
        ambient: 0.,
    };
    let ticket = input
        .renderer
        .capture_offscreen(&input.gpu.device, &input.gpu.queue, &frame)
        .map_err(anyhow::Error::msg)?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        ensure!(!cancelled(), "Map context cancelled");
        if let Some(image) = ticket
            .try_take(&input.gpu.device)
            .map_err(anyhow::Error::msg)?
        {
            ensure!(
                image.size == crop_size,
                "Native model capture dimensions changed"
            );
            return Ok(image);
        }
        ensure!(
            Instant::now() < deadline,
            "Native model GPU capture timed out"
        );
        std::thread::sleep(Duration::from_millis(4));
    }
}

fn depth_adjust(input: &Input, z: i32) -> i32 {
    aircraft_depth_adjust(
        &input.catalog,
        &input.baseline,
        &input.terrain,
        &input.type_id,
        &input.sample,
        input.key.placement,
        z,
    )
}

fn aircraft_depth_adjust(
    catalog: &Catalog,
    baseline: &Arc<Baseline>,
    terrain: &ResolvedTerrainGrid,
    type_id: &str,
    sample: &PlacementSample,
    placement: AircraftPlacement,
    z: i32,
) -> i32 {
    let section = catalog.rules.section_or_empty(type_id);
    let coefficients = FootDepthCoefficients {
        cliff: section.read_int("ZFudgeCliff", 10),
        column: section.read_int("ZFudgeColumn", 5),
        tunnel: section.read_int("ZFudgeTunnel", 10),
        bridge: section.read_int("ZFudgeBridge", 0),
    };
    let document = MapDocument::new(baseline.clone());
    static_aircraft_depth_terms(
        terrain,
        AircraftDepthContext {
            xyz: [sample.xyz[0], sample.xyz[1], z],
            on_bridge: placement.on_bridge,
            facing: sample.facing,
        },
        coefficients,
        |coord, dummy| {
            let id = if dummy {
                terrain.shared_cell_dummy().overlay_fields().0
            } else if coord.iter().any(|&v| v < 0) {
                None
            } else {
                let (id, _) = document.overlay(coord.map(|v| v as u16));
                (id != NO_OVERLAY_ID).then_some(id)
            };
            id.map(|id| {
                catalog
                    .radar
                    .overlays
                    .flags(id)
                    .is_some_and(|f| f.is_a_rock)
            })
        },
    )
    .z_adjust
}

#[derive(Clone, Copy)]
struct SpriteLocation {
    position: [f32; 2],
    depth_top: f32,
    depth_height: i32,
}

fn sprite_location(
    crop: &ra2_map_assets::preview::model3d_native::ModelNativeCrop3d,
    anchor: [f32; 2],
) -> SpriteLocation {
    SpriteLocation {
        position: [
            anchor[0] + crop.rect[0] as f32,
            anchor[1] + crop.rect[1] as f32,
        ],
        depth_top: anchor[1] + crop.seed_rect[1] as f32,
        depth_height: crop.seed_rect[3],
    }
}

/// Store row depth in the same relative-row representation as published sprites.
/// This preserves native u16 seeding before the draw base is added and clamped.
fn context_sprite(
    image: ReadbackImage3d,
    location: SpriteLocation,
    world_xy: [i32; 2],
    adjustment: i32,
    owner: u64,
    shadow: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<ContextSprite> {
    let [width, height] = image.size;
    ensure!(
        width > 0
            && height > 0
            && width <= 4096
            && height <= 4096
            && u64::from(width) * u64::from(height) <= 4 * 1024 * 1024,
        "Native model sprite exceeds the context budget"
    );
    ensure!(
        image.rgba.len() as u64 == u64::from(width) * u64::from(height) * 4,
        "Invalid native model readback"
    );
    let position = location.position;
    ensure!(
        location.depth_top.is_finite()
            && location.depth_top.abs() < 1.0e7
            && location.depth_height > 0,
        "Invalid native depth seed rectangle"
    );
    ensure!(
        position.iter().all(|v| v.is_finite() && v.abs() < 1.0e7),
        "Invalid native sprite position"
    );
    let row = (world_xy[0] / 256 + world_xy[1] / 256) * 15;
    let top = location.depth_top.round() as i32 - row;
    let first_row = position[1].round() as i32 - location.depth_top.round() as i32;
    ensure!(
        first_row >= 0
            && first_row
                .checked_add(height as i32)
                .is_some_and(|end| end <= location.depth_height),
        "Native crop extends outside its depth seed rectangle"
    );
    let mut rgba = image.rgba;
    let mut depth = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height {
        ensure!(!cancelled(), "Map context cancelled");
        let z = native_z::sprite_row_z(
            ZGradient::Vertical,
            top,
            location.depth_height,
            adjustment,
            first_row + y as i32,
        )
        .clamp(0, 65535) as u16;
        depth.extend(std::iter::repeat_n(z, width as usize));
        if shadow {
            for pixel in rgba
                [y as usize * width as usize * 4..(y + 1) as usize * width as usize * 4]
                .as_chunks_mut::<4>()
                .0
            {
                let covered = pixel[3] > 0;
                pixel.copy_from_slice(&[0, 0, 0, if covered { 255 } else { 0 }]);
            }
        }
    }
    Ok(ContextSprite {
        draw: Draw {
            surface: 0,
            position: position.map(f32::round),
            base: -row,
            tint: [1.; 3],
            layer: 2,
            writes: false,
            owner: (!shadow).then_some(owner),
        },
        surface: Arc::new(Surface {
            size: [width, height],
            rgba,
            original: Vec::new(),
            framework: Vec::new(),
            unlit: Vec::new(),
            depth,
            blend: if shadow { 1 } else { 0 },
        }),
    })
}

fn render_context(input: Input, cancelled: &dyn Fn() -> bool) -> Result<Rendered> {
    use ra2_map_assets::preview::model3d_native::plan_aircraft_native_capture;
    ensure!(!cancelled(), "Map context cancelled");
    let model = input
        .scene
        .model
        .as_deref()
        .context("Native map capture needs GLB geometry")?;
    let plan = plan_aircraft_native_capture(
        model,
        input.key.pose,
        &input.key.frames,
        &input.key.visible,
        input.key.shadows,
        cancelled,
    )?;
    let mut bounds = egui::Rect::from_center_size(
        egui::pos2(input.sample.body_anchor[0], input.sample.body_anchor[1]),
        egui::vec2(640., 400.),
    );
    let anchored = |rect: [i32; 4], anchor: [f32; 2]| {
        egui::Rect::from_min_size(
            egui::pos2(
                (anchor[0] + rect[0] as f32).round(),
                (anchor[1] + rect[1] as f32).round(),
            ),
            egui::vec2(rect[2] as f32, rect[3] as f32),
        )
    };
    let body_rect = plan
        .body
        .as_ref()
        .map(|crop| anchored(crop.rect, input.sample.body_anchor));
    let shadow_rect = plan
        .shadow
        .as_ref()
        .map(|crop| {
            Ok::<_, anyhow::Error>(anchored(
                crop.rect,
                input
                    .sample
                    .shadow_anchor
                    .context("Native shadow anchor is unavailable")?,
            ))
        })
        .transpose()?;
    for rect in body_rect.into_iter().chain(shadow_rect) {
        bounds = bounds.union(rect.expand(80.));
    }
    bounds = egui::Rect::from_min_max(bounds.min.floor(), bounds.max.ceil());
    ensure!(
        bounds.width() <= 4096.
            && bounds.height() <= 4096.
            && bounds.width() * bounds.height() <= 4. * 1024. * 1024.,
        "Map context crop exceeds 4096 pixels per side or four megapixels; reduce the model size or test height"
    );
    // Extract and validate before allocating GPU captures. Snapshot pixels are
    // shared; no map publication is mutated or replaced by this workbench view.
    let snapshot =
        input
            .visual
            .aircraft_context_controlled(input.key.placement.owner, bounds, cancelled)?;
    let world_xy = [input.sample.xyz[0], input.sample.xyz[1]];
    let body = plan
        .body
        .as_ref()
        .zip(body_rect)
        .map(|(crop, _rect)| {
            ensure!(
                u64::from(crop.size[0]) * u64::from(crop.size[1]) <= 4 * 1024 * 1024,
                "Native body capture exceeds four megapixels"
            );
            let image = capture(
                &input,
                crop.size,
                crop.view_projection,
                plan.pose,
                false,
                cancelled,
            )?;
            context_sprite(
                image,
                sprite_location(crop, input.sample.body_anchor),
                world_xy,
                depth_adjust(&input, input.sample.xyz[2]),
                input.key.placement.owner,
                false,
                cancelled,
            )
        })
        .transpose()?;
    let shadow = plan
        .shadow
        .as_ref()
        .zip(shadow_rect)
        .map(|(crop, _rect)| {
            ensure!(
                u64::from(crop.size[0]) * u64::from(crop.size[1]) <= 4 * 1024 * 1024,
                "Native shadow capture exceeds four megapixels"
            );
            let image = capture(
                &input,
                crop.size,
                crop.view_projection,
                plan.pose,
                true,
                cancelled,
            )?;
            context_sprite(
                image,
                sprite_location(
                    crop,
                    input
                        .sample
                        .shadow_anchor
                        .context("Native shadow anchor is unavailable")?,
                ),
                world_xy,
                depth_adjust(
                    &input,
                    input
                        .sample
                        .shadow_z
                        .context("Native shadow Z is unavailable")?,
                ),
                input.key.placement.owner,
                true,
                cancelled,
            )
        })
        .transpose()?;
    ensure!(!cancelled(), "Map context cancelled");
    let draws = snapshot.commands().len();
    let image = snapshot.raster_controlled(body, shadow, ViewOptions::default(), cancelled)?;
    Ok(Rendered {
        image,
        bounds,
        draw_count: draws,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_sprite_retains_native_row_depth_and_converts_shadow_to_packed_mask() {
        let owner = 19;
        let image = ReadbackImage3d {
            size: [2, 2],
            rgba: vec![90, 80, 70, 128, 0, 0, 0, 0, 50, 60, 70, 255, 30, 40, 50, 1],
        };
        let body = context_sprite(
            image,
            SpriteLocation {
                position: [5., 595.],
                depth_top: 595.,
                depth_height: 2,
            },
            [20 * 256 + 128, 20 * 256 + 128],
            -30,
            owner,
            false,
            &|| false,
        )
        .unwrap();
        assert_eq!(body.draw.base, -600);
        assert_eq!(body.draw.owner, Some(owner));
        assert!(!body.draw.writes);
        assert_eq!(body.surface.blend, 0);
        assert_eq!(body.surface.rgba[3], 128);
        for y in 0..2 {
            let expected = native_z::sprite_row_z(ZGradient::Vertical, -5, 2, -30, y);
            assert_eq!(body.surface.depth[y as usize * 2], expected as u16);
        }
        let shadow = context_sprite(
            ReadbackImage3d {
                size: [2, 2],
                rgba: body.surface.rgba.clone(),
            },
            SpriteLocation {
                position: [5., 595.],
                depth_top: 595.,
                depth_height: 2,
            },
            [20 * 256 + 128, 20 * 256 + 128],
            -30,
            owner,
            true,
            &|| false,
        )
        .unwrap();
        assert_eq!(shadow.surface.blend, 1);
        assert_eq!(shadow.draw.owner, None);
        assert_eq!(
            shadow.surface.rgba,
            vec![0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 255]
        );
    }

    #[test]
    fn context_sprite_depth_keeps_native_padding_after_tight_gpu_crop() {
        let native = |top, height| {
            context_sprite(
                ReadbackImage3d {
                    size: [1, 2],
                    rgba: vec![255; 8],
                },
                SpriteLocation {
                    position: [5., 595.],
                    depth_top: top,
                    depth_height: height,
                },
                [20 * 256 + 128, 20 * 256 + 128],
                -30,
                19,
                false,
                &|| false,
            )
            .unwrap()
        };
        let tight = native(595., 2);
        let padded = native(593., 6);
        for y in 0..2 {
            let expected = native_z::sprite_row_z(ZGradient::Vertical, -7, 6, -30, y + 2)
                .clamp(0, 65535) as u16;
            assert_eq!(padded.surface.depth[y as usize], expected);
        }
        assert_ne!(
            tight.surface.depth, padded.surface.depth,
            "native bottom seeding depends on padding"
        );
    }

    #[test]
    fn context_sprite_rejects_malformed_over_budget_and_cancelled_readbacks() {
        let sprite = |image, cancel| {
            context_sprite(
                image,
                SpriteLocation {
                    position: [0.; 2],
                    depth_top: 0.,
                    depth_height: 2,
                },
                [0; 2],
                0,
                1,
                false,
                &move || cancel,
            )
        };
        assert!(
            sprite(
                ReadbackImage3d {
                    size: [2, 2],
                    rgba: vec![0; 4]
                },
                false
            )
            .is_err()
        );
        assert!(
            sprite(
                ReadbackImage3d {
                    size: [4097, 1],
                    rgba: Vec::new()
                },
                false
            )
            .is_err()
        );
        assert!(
            sprite(
                ReadbackImage3d {
                    size: [1, 1],
                    rgba: vec![0; 4]
                },
                true
            )
            .is_err()
        );
    }
}

#[cfg(test)]
#[path = "native_context_tests.rs"]
mod integration_tests;

#[path = "smoke_support/native_context_smoke.rs"]
#[cfg(feature = "smoke-test")]
mod smoke;
