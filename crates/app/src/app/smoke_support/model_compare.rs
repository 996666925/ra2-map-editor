//! P4 native evidence for a map's published GLB raster and the ART Game viewport.
use super::*;
use ra2_map_assets::preview::model3d::{ModelPart, ModelScene3d};
use ra2_map_assets::{
    map_resources::ResourcePath, preview::PreviewSource, resource_view::ResourceView,
};
use ra2_map_document::{
    document::{MapDocument, Target, Value as DocumentValue},
    source::SourceMap,
};
use ra2_map_render::asset_preview3d::{Readback3d, ReadbackImage3d};
use ra2_map_scene::visual::ViewOptions;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use vera20k_core::{
    assets::{
        model_file::{AlphaMode, transform_point},
        picture_file::encode_frames,
    },
    rules::{color_scheme, ini_parser::IniFile},
};

const MODEL: &str = "art-drone.glb";
const ART_SECTION: &str = "EditorSmokeArtDrone";
const MODEL_SIZE: i32 = 256;
const PLACE_TYPE: &str = "MTNK";
const CELL: [u16; 2] = [20, 18];
const MAX_MODEL_BYTES: u64 = 4 * 1024 * 1024;

pub(super) struct ModelCompareSmoke {
    directory: PathBuf,
    map_path: PathBuf,
    source: PreviewSource,
    logical_model: PathBuf,
    materialized_model: PathBuf,
    fixture: Value,
    placed: Option<Value>,
    configured_game: bool,
    calibrated: Option<CalibratedCapture>,
}

impl ModelCompareSmoke {
    pub(super) fn new(root: &Path, art_source: &PreviewSource) -> Result<Self> {
        let directory = root.join("p4-model-compare");
        std::fs::create_dir(&directory)?;
        let directory = directory.canonicalize()?;
        ensure!(
            !directory.starts_with(art_source.directory.canonicalize()?),
            "P4 comparison fixture must be outside the game directory"
        );
        let mut source = art_source.clone();
        let resources = source
            .resources
            .as_mut()
            .context("ART resource config missing")?;
        let art_overlay = &resources
            .high_priority
            .first()
            .context("ART overlay missing")?
            .path;
        let fixture = serde_json::from_slice(&std::fs::read(
            art_overlay
                .parent()
                .context("ART fixture parent missing")?
                .join("fixture.json"),
        )?)?;
        let overlay = directory.join("overlay");
        std::fs::create_dir(&overlay)?;
        let logical_model = overlay.join(MODEL);
        ensure!(
            std::fs::metadata(art_overlay.join(MODEL))?.len() <= MAX_MODEL_BYTES,
            "P4 comparison derived GLB exceeds fixture byte limit"
        );
        std::fs::copy(art_overlay.join(MODEL), &logical_model)?;
        // Authored half-width red mask provides remapped and plain pixels
        // on the same real drone geometry without replacing its base image.
        let row = [
            [255, 0, 0, 255],
            [255, 0, 0, 255],
            [0, 0, 0, 255],
            [0, 0, 0, 255],
        ]
        .concat();
        let mask = encode_frames(4, 4, &[row.repeat(4)])?;
        std::fs::write(overlay.join("art-drone.mask.png"), mask)?;
        for name in ["art.ini", "artmd.ini"] {
            let mut art = std::fs::read(art_overlay.join(name))?;
            art.extend_from_slice(b"\nVoxel=yes\n");
            std::fs::write(overlay.join(name), art)?;
        }
        resources.high_priority[0] = ResourcePath::map(overlay);
        source.revision.clear();
        let map_path = directory.join("model-compare.map");
        std::fs::write(&map_path, fixture_map()?)?;
        resources.write(&map_path)?;
        let materialized_model =
            ResourceView::open(&source.directory, source.resources.as_ref(), &|| false)?
                .materialize("TEMPERATE", &|| false)?
                .join(MODEL)
                .canonicalize()?;
        Ok(Self {
            directory,
            map_path,
            source,
            logical_model: logical_model.canonicalize()?,
            materialized_model,
            fixture,
            placed: None,
            configured_game: false,
            calibrated: None,
        })
    }
}

fn fixture_map() -> Result<Vec<u8>> {
    let options = crate::new_map::NewMapOptions {
        title: "P4 authored static GLB comparison".into(),
        author: "ra2-map-editor smoke".into(),
        theater: "TEMPERATE".into(),
        width: 20,
        height: 20,
        ..Default::default()
    };
    let (source, _) = SourceMap::parse(
        "model-compare.map".into(),
        "editor-authored P4 comparison".into(),
        options.bytes()?,
    )?;
    let baseline = source.edit_base.map_err(anyhow::Error::msg)?;
    let mut document = MapDocument::new(baseline.clone());
    // Use an admitted stock vehicle with a map-local Image override. ART is
    // mounted separately and leaves the derived model's bytes intact.
    for (section, key, value) in [
        (PLACE_TYPE, "Image", ART_SECTION),
        (PLACE_TYPE, "Turret", "no"),
        ("Houses", "0", "SmokeHouse"),
        ("SmokeHouse", "Country", "Americans"),
        ("SmokeHouse", "Color", "DarkBlue"),
    ] {
        let target = baseline
            .raw
            .lines
            .iter()
            .position(|line| line.section == section && line.key.as_deref() == Some(key))
            .map_or_else(
                || Target::IniNew(section.into(), key.into()),
                Target::IniLine,
            );
        document.set(target, Some(DocumentValue::Ini(value.as_bytes().to_vec())))?;
    }
    document.add_record("Units", CELL, "SmokeHouse", PLACE_TYPE)?;
    document.commit("Author P4 smoke map");
    document.snapshot().bytes()
}

fn winner(actual: &str, logical: &Path, materialized: &Path) -> Result<PathBuf> {
    let actual = Path::new(
        actual
            .strip_prefix("loose:")
            .context("Expected loose model winner")?,
    )
    .canonicalize()?;
    ensure!(
        (actual.as_path() == logical || actual.as_path() == materialized)
            && std::fs::metadata(&actual)?.len() <= MAX_MODEL_BYTES
            && std::fs::metadata(logical)?.len() <= MAX_MODEL_BYTES
            && std::fs::read(&actual)? == std::fs::read(logical)?,
        "Model winner {actual:?} differs from the derived fixture {logical:?}"
    );
    Ok(actual)
}

impl EditorApp {
    pub(super) fn smoke_begin_model_compare(&mut self, stage: u8, _root: &Path) -> Result<()> {
        let smoke = self
            .smoke
            .preview_glb
            .as_ref()
            .context("P4 comparison is disabled")?;
        let state = smoke
            .model_compare
            .as_ref()
            .context("P4 comparison fixture missing")?;
        match stage {
            90 => {
                self.smoke.smoke_source = None;
                self.map.open(
                    state.source.directory.clone(),
                    state.map_path.to_string_lossy().into_owned(),
                );
            }
            91 => {
                let source = self
                    .map
                    .asset_preview_source()
                    .context("Published map source missing")?;
                self.browser.smoke_glb_mount(source, MODEL, true)?;
            }
            92 => {
                let base = smoke
                    .base_source
                    .clone()
                    .context("P4 comparison base mount missing")?;
                self.smoke.smoke_source = Some(base.clone());
                self.browser.smoke_glb_mount(base, "gi.shp", true)?;
            }
            _ => anyhow::bail!("Unknown P4 comparison stage {stage}"),
        }
        self.smoke.browser_capture = stage;
        self.smoke.browser_capture_started = Instant::now();
        self.smoke.screenshot_requested = false;
        Ok(())
    }

    pub(super) fn smoke_model_compare_probe(
        &mut self,
        ctx: &egui::Context,
    ) -> Result<Option<Value>> {
        let smoke = self
            .smoke
            .preview_glb
            .as_mut()
            .context("P4 comparison is disabled")?;
        let state = smoke
            .model_compare
            .as_mut()
            .context("P4 comparison fixture missing")?;
        if self.smoke.browser_capture == 92 {
            let drain =
                self.browser
                    .smoke_soak_observe(ctx, &mut smoke.scenes, &mut smoke.images)?;
            if drain["final_restored_and_drained"] != true {
                return Ok(None);
            }
            let mut probe = self
                .browser
                .smoke_probe()?
                .context("Restored GI probe missing")?;
            ensure!(
                probe["name"]
                    .as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case("gi.shp")),
                "GI restore failed"
            );
            probe["release"] = drain;
            return Ok(Some(probe));
        }
        if self.map.loading {
            return Ok(None);
        }
        if let Some(error) = &self.map.error {
            anyhow::bail!("P4 comparison map failed: {error}");
        }
        let Some(scene) = &self.map.scene else {
            return Ok(None);
        };
        if Path::new(&scene.source.name) != state.map_path {
            return Ok(None);
        }
        let source = self
            .map
            .asset_preview_source()
            .context("P4 map has no published source")?;
        match self.smoke.browser_capture {
            90 => {
                if !self.browser.smoke_objects_follow(&source)? {
                    return Ok(None);
                }
                let art = &scene.catalog.art;
                let rules = scene.catalog.rules.section_or_empty(PLACE_TYPE);
                let rules_image = rules.read_name("Image", 256).unwrap_or(PLACE_TYPE);
                let image = art.resolve_effective_image_id(PLACE_TYPE, rules_image);
                let (section, declaration) = art
                    .resolve_declared_model(PLACE_TYPE, &image)
                    .context("Published map is missing its GLB declaration")?;
                ensure!(
                    section.eq_ignore_ascii_case(ART_SECTION)
                        && declaration.file == MODEL
                        && declaration.size == MODEL_SIZE,
                    "Unexpected placed Model= or ModelSize"
                );
                let baseline = scene
                    .source
                    .edit_base
                    .as_ref()
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let (&owner, record) = baseline
                    .records
                    .iter()
                    .find(|(owner, record)| {
                        record.section == "Units"
                            && record.cell() == Some(CELL)
                            && record.type_id() == PLACE_TYPE
                            && scene.visual.owners.contains_key(*owner)
                    })
                    .context("Published GLB unit owner missing")?;
                let key = &record.key;
                let facing: u8 = std::str::from_utf8(&record.value)?
                    .split(',')
                    .nth(5)
                    .context("Missing unit facing")?
                    .parse()?;
                ensure!(facing == 0, "P4 comparison requires zero heading");
                let sprite = scene
                    .object_sprite("Units", PLACE_TYPE, CELL, false)
                    .context("Published unit sprite missing")?;
                ensure!(
                    sprite.voxel_turret.is_none() && sprite.shp_turret.is_none(),
                    "Published unit must draw its single Body facing raster"
                );
                let frame = sprite.image(facing);
                ensure!(
                    frame.info.name == MODEL && frame.info.index == 0 && frame.info.count == 32,
                    "Published unit did not select the production GLB facing raster"
                );
                let physical = winner(
                    &frame.info.source,
                    &state.logical_model,
                    &state.materialized_model,
                )?;
                let isolated = scene.visual.object_preview_controlled(owner, &|| false)?;
                let [draw] = isolated.draws() else {
                    anyhow::bail!("Calibration requires one published object draw pass");
                };
                let origin = isolated.bounds().min;
                let placed_crop = [
                    (draw.position[0] - origin.x - 0.5).ceil().max(0.) as u32,
                    (draw.position[1] - origin.y - 0.5).ceil().max(0.) as u32,
                ];
                let raster = isolated.render_controlled(
                    ViewOptions {
                        lighting: false,
                        remap: false,
                        ..Default::default()
                    },
                    &|| false,
                )?;
                let recolored = isolated.render_controlled(
                    ViewOptions {
                        lighting: false,
                        remap: true,
                        ..Default::default()
                    },
                    &|| false,
                )?;
                ensure!(raster.size == recolored.size, "Remap changed map crop");
                image::save_buffer(
                    state.directory.join("placed-remapped-raster.png"),
                    &recolored.rgba,
                    recolored.size[0],
                    recolored.size[1],
                    image::ColorType::Rgba8,
                )?;
                let map_ini = IniFile::from_bytes(scene.source.bytes())?;
                let rules = &scene.catalog.rules;
                let schemes = color_scheme::parse_color_schemes(rules);
                let house = ra2_map_scene::visual::resolve_house_color(
                    &map_ini,
                    rules,
                    &schemes,
                    "SmokeHouse",
                )
                .and_then(|index| schemes.get(index))
                .context("P4 placed unit did not resolve its owner ramp")?;
                let marked = frame
                    .indices
                    .iter()
                    .filter(|&&index| (16..32).contains(&index))
                    .count();
                ensure!(
                    marked >= 32 && marked < frame.indices.len(),
                    "P4 mask lacked remap coverage"
                );
                let [width, height] = raster.size;
                let changed = raster
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|&&p| p != [11, 15, 20, 255])
                    .count();
                let alpha_support = frame
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[3] > 0)
                    .count();
                ensure!(
                    changed >= 8 && alpha_support >= 8,
                    "Published GLB raster lacks visible geometry"
                );
                image::save_buffer(
                    state.directory.join("placed-raster.png"),
                    &raster.rgba,
                    width,
                    height,
                    image::ColorType::Rgba8,
                )?;
                image::save_buffer(
                    state.directory.join("placed-facing-raster.png"),
                    &frame.rgba,
                    frame.info.width,
                    frame.info.height,
                    image::ColorType::Rgba8,
                )?;
                Ok(Some(json!({
                    "map":state.map_path,"revision":source.revision,"theater":source.theater,
                    "section":"Units","type":PLACE_TYPE,"cell":CELL,"owner":owner,"record_key":key,
                    "model":frame.info.name,"source":frame.info.source,"physical_winner":physical,
                    "art_section":ART_SECTION,"model_size":declaration.size,
                    "pose":"body_rest","heading_degrees":0,"facing_u8":facing,"facing_slot":frame.info.index,"facing_count":frame.info.count,
                    "projection":"native map GLB software raster",
                    "placed_raster":"placed-raster.png","raster_size":raster.size,"draw_passes":isolated.draws().len(),
                    "nonbackground_pixels":changed,"facing_raster":"placed-facing-raster.png",
                    "facing_offset":frame.info.offset,"facing_size":[frame.info.width,frame.info.height],
                    "placed_crop_origin":placed_crop,"facing_alpha_pixels":alpha_support,
                    "remap":false,"scene_tint":false,
                    "house":{"name":house.name,"hsv":house.hsv,"marked_pixels":marked}
                })))
            }
            91 => {
                let placed = state
                    .placed
                    .as_ref()
                    .context("P4 placed raster evidence missing")?;
                ensure!(
                    placed["revision"] == source.revision,
                    "Published map revision changed between captures"
                );
                let Some(mut probe) = self.browser.smoke_model_compare_game(
                    &source,
                    MODEL,
                    ART_SECTION,
                    MODEL_SIZE,
                    &mut state.configured_game,
                )?
                else {
                    return Ok(None);
                };
                let physical = winner(
                    probe["source"].as_str().context("Game source missing")?,
                    &state.logical_model,
                    &state.materialized_model,
                )?;
                for key in [
                    "revision",
                    "theater",
                    "model",
                    "model_size",
                    "pose",
                    "heading_degrees",
                ] {
                    ensure!(
                        placed[key] == probe[key],
                        "Placed and Game disagree on {key}"
                    );
                }
                probe["physical_winner"] = json!(physical);
                probe["physical_path_shared"] =
                    (placed["physical_winner"] == probe["physical_winner"]).into();
                probe["same_winner_bytes"] = true.into();
                if state.calibrated.is_none() {
                    state.calibrated = Some(CalibratedCapture::new(
                        self.browser.smoke_model_compare_model()?,
                        placed,
                    )?);
                }
                let capture = state
                    .calibrated
                    .as_mut()
                    .context("P4 calibrated capture missing")?;
                let Some(aligned) = capture.poll(&self.browser, &self.gpu, &state.directory)?
                else {
                    return Ok(None);
                };
                probe["calibrated"] = aligned;
                probe["lifecycle"] =
                    self.browser
                        .smoke_soak_observe(ctx, &mut smoke.scenes, &mut smoke.images)?;
                Ok(Some(probe))
            }
            stage => anyhow::bail!("Unknown P4 comparison stage {stage}"),
        }
    }

    pub(super) fn smoke_model_compare_capture(
        &mut self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        mut probe: Value,
        root: &Path,
    ) -> Result<()> {
        let stage = self.smoke.browser_capture;
        let smoke = self
            .smoke
            .preview_glb
            .as_mut()
            .context("P4 comparison is disabled")?;
        let state = smoke
            .model_compare
            .as_mut()
            .context("P4 comparison fixture missing")?;
        let report_path = state.directory.join("model-compare-report.json");
        let mut report = if stage == 90 {
            state.placed = Some(probe.clone());
            json!({"passed":false,"fixture":state.fixture,"logical_model_winner":state.logical_model,
                "materialized_model_winner":state.materialized_model,
                "map_fixture_art":"Derived drone ART plus Voxel=yes and a map-local MTNK Image override",
                "captures":{}})
        } else {
            serde_json::from_slice(&std::fs::read(&report_path)?)?
        };
        if stage == 91 {
            let evidence = self
                .browser
                .smoke_glb_window(ctx, image, stage, &state.directory)?;
            ensure!(
                probe["calibrated"]["passed"] == true,
                "Aligned readback evidence missing"
            );
            report["comparison"] = probe["calibrated"].clone();
            probe["gpu_window"] = evidence;
        }
        let [width, height] = image.resolution();
        let bytes: Vec<_> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
        let window = format!("p4-stage-{stage}-window.png");
        image::save_buffer(
            state.directory.join(&window),
            &bytes,
            width as u32,
            height as u32,
            image::ColorType::Rgba8,
        )?;
        probe["window"] = window.into();
        let label = match stage {
            90 => "placed_raster",
            91 => "game_viewport",
            92 => "restored_gi",
            _ => anyhow::bail!("Unknown P4 comparison stage {stage}"),
        };
        report["captures"][label] = probe;
        report["passed"] = (stage == 92).into();
        std::fs::write(&report_path, serde_json::to_vec_pretty(&report)?)?;
        let overall_path = root.join("report.json");
        let mut overall: Value = serde_json::from_slice(&std::fs::read(&overall_path)?)?;
        let continue_objects = smoke.include_objects;
        overall["native_model_compare_smoke"] =
            json!({"passed":stage==92,"completed_stages":stage-89,"report":report_path});
        overall["passed"] = (stage == 92 && !continue_objects).into();
        std::fs::write(overall_path, serde_json::to_vec_pretty(&overall)?)?;
        if stage < 92 {
            self.smoke_begin_model_compare(stage + 1, root)?;
        } else {
            smoke.model_compare = None;
            if continue_objects {
                self.smoke_begin_objects(67)?;
            } else {
                self.finish_smoke(ctx, Ok(()));
            }
        }
        ctx.request_repaint();
        Ok(())
    }
}

const MAP_CLEAR: image::Rgba<u8> = image::Rgba([11, 15, 20, 255]);

struct CalibratedCapture {
    size: [u32; 2],
    offset: [i32; 2],
    placed_crop: [u32; 2],
    depth_range: [f32; 2],
    depth_cut: f32,
    front_depths: Vec<f32>,
    ticket: Option<Readback3d>,
    full: Option<ReadbackImage3d>,
    near: Option<ReadbackImage3d>,
    house_hsv: [u8; 3],
    result: Option<Value>,
}

impl CalibratedCapture {
    fn new(model: &ModelScene3d, placed: &Value) -> Result<Self> {
        let size: [u32; 2] = serde_json::from_value(placed["facing_size"].clone())?;
        let offset: [i32; 2] = serde_json::from_value(placed["facing_offset"].clone())?;
        let placed_crop = serde_json::from_value(placed["placed_crop_origin"].clone())?;
        let house_hsv = serde_json::from_value(placed["house"]["hsv"].clone())?;
        ensure!(
            size.iter().all(|&side| (1..=256).contains(&side)),
            "P4 calibrated crop exceeds 256 pixels per axis"
        );
        let game = model
            .game
            .as_ref()
            .context("Calibration requires ART Game geometry")?;
        let scale = game.gltf_to_voxels[1];
        let [width, height] = size;
        let mut front_depths = vec![f32::NEG_INFINITY; (width * height) as usize];
        let mut extrema = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
        let mut sample_budget = 2_000_000usize;
        for (index, instance) in game
            .instances
            .iter()
            .enumerate()
            .filter(|(_, item)| item.part == ModelPart::Body)
        {
            let pose = model.game_instance_pose(index, None)?;
            let primitive = &model.model.meshes[instance.mesh].primitives[instance.primitive];
            ensure!(
                primitive.indices.len() <= 60_000 && primitive.positions.len() <= 60_000,
                "P4 CPU depth oracle exceeds fixture geometry budget"
            );
            ensure!(
                primitive
                    .material
                    .is_none_or(|i| model.model.materials[i].alpha_mode == AlphaMode::Opaque),
                "P4 depth oracle requires an opaque Body fixture"
            );
            for tri in primitive.indices.as_chunks::<3>().0 {
                let projected = tri.map(|vertex| {
                    let [x, y, z] =
                        transform_point(&pose.raw_world, primitive.positions[vertex as usize]);
                    ra2_map_assets::map_sprites::model_facing_rows(0)
                        .map(|r| r[0] * (z * scale) + r[1] * (x * scale) + r[2] * (y * scale))
                });
                for point in projected {
                    ensure!(
                        point.iter().all(|value| value.is_finite()),
                        "Nonfinite calibrated vertex"
                    );
                    for (axis, value) in point.into_iter().enumerate() {
                        extrema[0][axis] = extrema[0][axis].min(value);
                        extrema[1][axis] = extrema[1][axis].max(value);
                    }
                }
                raster_front_depth(
                    projected,
                    offset,
                    size,
                    &mut front_depths,
                    &mut sample_budget,
                )?;
            }
        }
        ensure!(
            (0..2).all(|axis| {
                extrema[0][axis].floor() as i32 == offset[axis]
                    && extrema[1][axis].ceil() as i32 == offset[axis] + size[axis] as i32
            }),
            "Game Body projected extents disagree with production map crop: {extrema:?}, {offset:?}, {size:?}"
        );
        let mut visible: Vec<_> = front_depths
            .iter()
            .copied()
            .filter(|z| z.is_finite())
            .collect();
        ensure!(visible.len() >= 64, "Insufficient CPU depth samples");
        visible.sort_unstable_by(f32::total_cmp);
        let depth_cut = visible[visible.len() / 2];
        let depth_range = [extrema[0][2] - 1., extrema[1][2] + 1.];
        ensure!(
            depth_range[0] < depth_cut && depth_cut < depth_range[1],
            "Degenerate calibration depth range"
        );
        Ok(Self {
            size,
            offset,
            placed_crop,
            depth_range,
            depth_cut,
            front_depths,
            ticket: None,
            full: None,
            near: None,
            house_hsv,
            result: None,
        })
    }

    fn projection(&self, z_min: f32) -> [[f32; 4]; 4] {
        // Map raster pixel coordinates become WebGPU clip coordinates. W=1
        // everywhere, and native larger depth maps to smaller GPU depth.
        let x_scale = 2. / self.size[0] as f32;
        let y_scale = -2. / self.size[1] as f32;
        let z_max = self.depth_range[1];
        let inv_depth = (z_max - z_min).recip();
        let rows = ra2_map_assets::map_sprites::model_facing_rows(0);
        std::array::from_fn(|col| {
            if col == 3 {
                [
                    -1. - self.offset[0] as f32 * x_scale,
                    1. - self.offset[1] as f32 * y_scale,
                    z_max * inv_depth,
                    1.,
                ]
            } else {
                [
                    rows[0][col] * x_scale,
                    rows[1][col] * y_scale,
                    -rows[2][col] * inv_depth,
                    0.,
                ]
            }
        })
    }

    fn poll(
        &mut self,
        browser: &crate::asset_preview::Browser,
        gpu: &egui_wgpu::RenderState,
        directory: &Path,
    ) -> Result<Option<Value>> {
        if let Some(evidence) = &self.result {
            return Ok(Some(evidence.clone()));
        }
        if let Some(ticket) = &self.ticket {
            let Some(image) = ticket.try_take(&gpu.device).map_err(anyhow::Error::msg)? else {
                return Ok(None);
            };
            ensure!(
                image.size == self.size,
                "GPU changed calibrated raster dimensions"
            );
            self.ticket = None;
            if let Some(near) = self.near.take() {
                let full = self.full.take().context("P4 full Game capture missing")?;
                let evidence = self.compare(directory, full, near, image)?;
                self.result = Some(evidence.clone());
                return Ok(Some(evidence));
            }
            if self.full.is_none() {
                self.full = Some(image);
            } else {
                self.near = Some(image);
            }
        }
        let (z_min, remap) = if self.near.is_some() {
            (self.depth_range[0], Some(self.house_hsv))
        } else if self.full.is_some() {
            (self.depth_cut, None)
        } else {
            (self.depth_range[0], None)
        };
        self.ticket = Some(browser.smoke_model_compare_readback(
            gpu,
            self.size,
            self.projection(z_min),
            remap,
        )?);
        Ok(None)
    }
}

fn raster_front_depth(
    [a, b, c]: [[f32; 3]; 3],
    offset: [i32; 2],
    [width, height]: [u32; 2],
    nearest: &mut [f32],
    budget: &mut usize,
) -> Result<()> {
    let edge = |u: [f32; 3], v: [f32; 3], p: [f32; 3]| {
        (v[0] - u[0]) * (p[1] - u[1]) - (v[1] - u[1]) * (p[0] - u[0])
    };
    let area = edge(a, b, c);
    if area.abs() < f32::EPSILON {
        return Ok(());
    }
    let bounds = |axis: usize, side: u32| {
        let shift = offset[axis] as f32;
        let lo = (a[axis].min(b[axis]).min(c[axis]).floor() - shift).clamp(0., side as f32) as u32;
        let hi = (a[axis].max(b[axis]).max(c[axis]).ceil() - shift).clamp(0., side as f32) as u32;
        lo..hi
    };
    let xs = bounds(0, width);
    let ys = bounds(1, height);
    *budget = budget
        .checked_sub(xs.len() * ys.len())
        .context("P4 CPU depth sample budget exhausted")?;
    for y in ys {
        for x in xs.clone() {
            let p = [
                x as f32 + offset[0] as f32 + 0.5,
                y as f32 + offset[1] as f32 + 0.5,
                0.,
            ];
            let u = edge(b, c, p) / area;
            let v = edge(c, a, p) / area;
            let w = 1. - u - v;
            if u >= 0. && v >= 0. && w >= 0. {
                let pixel = &mut nearest[(y * width + x) as usize];
                *pixel = pixel.max(u * a[2] + v * b[2] + w * c[2]);
            }
        }
    }
    Ok(())
}

impl CalibratedCapture {
    fn compare(
        &self,
        directory: &Path,
        full: ReadbackImage3d,
        sliced: ReadbackImage3d,
        remapped: ReadbackImage3d,
    ) -> Result<Value> {
        let [width, height] = self.size;
        let decode = |readback: ReadbackImage3d| {
            image::RgbaImage::from_raw(width, height, readback.rgba)
                .context("Invalid calibrated GPU RGBA readback")
        };
        let game = decode(full)?;
        let game_near = decode(sliced)?;
        let game_remapped = decode(remapped)?;
        let map_facing = image::open(directory.join("placed-facing-raster.png"))?.to_rgba8();
        let placed = image::open(directory.join("placed-raster.png"))?.to_rgba8();
        let [left, top] = self.placed_crop;
        ensure!(
            map_facing.dimensions() == (width, height)
                && placed.width().saturating_sub(left) >= width
                && placed.height().saturating_sub(top) >= height,
            "Invalid placed native crop dimensions"
        );
        let placed = image::imageops::crop_imm(&placed, left, top, width, height).to_image();
        let placed_remapped = image::open(directory.join("placed-remapped-raster.png"))?.to_rgba8();
        ensure!(
            placed_remapped.width().saturating_sub(left) >= width
                && placed_remapped.height().saturating_sub(top) >= height,
            "Invalid placed remap crop"
        );
        let placed_remapped =
            image::imageops::crop_imm(&placed_remapped, left, top, width, height).to_image();
        let mut remap_samples = 0usize;
        let mut remap_changed = 0usize;
        let mut remap_unchanged = 0usize;
        let mut remap_difference = 0u64;
        let mut remap_within_eight = 0usize;
        let mut map_vs_gpu = MaskOverlap::default();
        let mut cpu_vs_map = MaskOverlap::default();
        let mut depth_overlap = MaskOverlap::default();
        let mut foreground_mae = 0u64;
        let mut max_foreground_difference = 0u8;
        let mut foreground_within_eight = 0usize;
        let mut placed_alpha_disagreements = 0usize;
        let mut near_color_samples = 0usize;
        let mut near_color_agreement = 0usize;
        let mut near_outside_full = 0usize;
        let mut mask_diff = image::RgbaImage::new(width, height);
        let mut expected_near = image::RgbaImage::new(width, height);
        for (i, (x, y, map_pixel)) in map_facing.enumerate_pixels().enumerate() {
            let map = map_pixel[3] >= 128;
            let placed_pixel = placed.get_pixel(x, y);
            let gpu_pixel = game.get_pixel(x, y);
            let gpu_near_pixel = game_near.get_pixel(x, y);
            let gpu = gpu_pixel[3] >= 128;
            let gpu_near = gpu_near_pixel[3] >= 128;
            let cpu = self.front_depths[i].is_finite();
            let cpu_near = self.front_depths[i] >= self.depth_cut;
            ensure!(
                matches!(map_pixel[3], 0 | 255),
                "Calibration fixture contains partial alpha"
            );
            map_vs_gpu.add(map, gpu);
            cpu_vs_map.add(cpu, map);
            depth_overlap.add(cpu_near, gpu_near);
            near_outside_full += usize::from(gpu_near && !gpu);
            if map != (*placed_pixel != MAP_CLEAR) {
                placed_alpha_disagreements += 1;
            }
            if map && gpu {
                let differences = [0, 1, 2].map(|ch| placed_pixel[ch].abs_diff(gpu_pixel[ch]));
                foreground_mae += differences.into_iter().map(u64::from).sum::<u64>();
                let pixel_delta = differences[0].max(differences[1]).max(differences[2]);
                max_foreground_difference = max_foreground_difference.max(pixel_delta);
                foreground_within_eight += usize::from(pixel_delta <= 8);
            }
            ensure!(
                game_remapped.get_pixel(x, y)[3] == gpu_pixel[3],
                "Remap changed Game alpha"
            );
            if map && gpu {
                let map_color = placed_remapped.get_pixel(x, y);
                let game_color = game_remapped.get_pixel(x, y);
                let map_changed = map_color != placed_pixel;
                let game_changed = game_color != gpu_pixel;
                remap_samples += 1;
                remap_changed += usize::from(map_changed && game_changed);
                remap_unchanged += usize::from(!map_changed && !game_changed);
                let delta = [0, 1, 2].map(|i| map_color[i].abs_diff(game_color[i]));
                remap_difference += delta.into_iter().map(u64::from).sum::<u64>();
                remap_within_eight += usize::from(delta.into_iter().max().unwrap_or(0) <= 8);
            }
            // Skip the clipping boundary and triangle edge fill disagreements.
            // A surviving front fragment must keep its color after the depth
            // cutoff removes geometry behind it, with a small rounding margin.
            if gpu && gpu_near && self.front_depths[i] > self.depth_cut + 0.25 {
                near_color_samples += 1;
                if (0..3).all(|ch| gpu_pixel[ch].abs_diff(gpu_near_pixel[ch]) <= 4) {
                    near_color_agreement += 1;
                }
            }
            let diff = match (map, gpu) {
                (true, true) => [220, 220, 220, 255],
                (true, false) => [255, 64, 64, 255],
                (false, true) => [64, 160, 255, 255],
                (false, false) => MAP_CLEAR.0,
            };
            mask_diff.put_pixel(x, y, image::Rgba(diff));
            if cpu_near {
                expected_near.put_pixel(x, y, image::Rgba([255; 4]));
            }
        }
        game.save(directory.join("game-calibrated.png"))?;
        game_near.save(directory.join("game-calibrated-near.png"))?;
        game_remapped.save(directory.join("game-calibrated-remapped.png"))?;
        expected_near.save(directory.join("cpu-expected-near-alpha.png"))?;
        mask_diff.save(directory.join("aligned-alpha-diff.png"))?;
        let game_opaque = image::RgbaImage::from_fn(width, height, |x, y| {
            let src = *game.get_pixel(x, y);
            if src[3] == 0 { MAP_CLEAR } else { src }
        });
        let mut pair = image::RgbaImage::from_pixel(width * 2 + 2, height, MAP_CLEAR);
        image::imageops::replace(&mut pair, &placed, 0, 0);
        image::imageops::replace(&mut pair, &game_opaque, i64::from(width + 2), 0);
        image::DynamicImage::ImageRgba8(pair)
            .resize_exact(
                (width * 2 + 2) * 3,
                height * 3,
                image::imageops::FilterType::Nearest,
            )
            .save(directory.join("placed-vs-game.png"))?;

        let silhouettes_match = map_vs_gpu.intersection >= 64
            && map_vs_gpu.iou() >= 0.95
            && cpu_vs_map.iou() >= 0.98
            && placed_alpha_disagreements == 0;
        let foreground_removed = map_vs_gpu.right.saturating_sub(depth_overlap.right);
        let depth_matches = depth_overlap.intersection >= 32
            && depth_overlap.iou() >= 0.95
            && foreground_removed >= 32
            && near_outside_full <= 4
            && near_color_samples >= 32
            && near_color_agreement * 10 >= near_color_samples * 9;
        let foreground_mae = foreground_mae as f64 / (map_vs_gpu.intersection.max(1) * 3) as f64;
        // Permit small sampler and triangle edge differences without hiding
        // a material or lighting regression in a few strong outliers.
        let colors_match =
            foreground_mae <= 3. && foreground_within_eight * 100 >= map_vs_gpu.intersection * 98;
        let remap_mae = remap_difference as f64 / (remap_samples.max(1) * 3) as f64;
        let remap_matches = remap_changed >= 32
            && remap_unchanged >= 32
            && remap_mae <= 4.
            && remap_within_eight * 100 >= remap_samples * 97;
        let evidence = json!({
            "passed": silhouettes_match && depth_matches && colors_match && remap_matches,
            "image": "placed-vs-game.png", "display_integer_scale": 3,
            "left": "published placed raster", "right": "calibrated offscreen ART Game RGBA",
            "fixed_pixel_projection": true, "remap": false, "scene_tint": false,
            "native_size": self.size, "native_crop_origin": self.offset, "placed_crop_origin":self.placed_crop,
            "screen_and_depth_rows": ra2_map_assets::map_sprites::model_facing_rows(0), "view_projection_column_major": self.projection(self.depth_range[0]),
            "game_alpha": "game-calibrated.png", "alpha_diff": "aligned-alpha-diff.png",
            "alpha_diff_legend": {"gray":"common foreground","red":"placed only","blue":"Game only"},
            "alpha_threshold":128, "facing_vs_game":map_vs_gpu.report(), "cpu_geometry_vs_facing":cpu_vs_map.report(),
            "facing_vs_placed_disagreements":placed_alpha_disagreements,
            "foreground_rgb_mae":foreground_mae,
            "foreground_within_eight":foreground_within_eight,
            "foreground_color_gate":{"max_mae":3., "min_pixels_within_eight_percent":98},
            "foreground_max_rgb_delta":max_foreground_difference,
            "rgb_scope":"Common foreground sRGB bytes from the placed map and ART Game preview.",
            "remap_check": {
                "house_hsv": self.house_hsv, "common_pixels": remap_samples,
                "changed_on_both": remap_changed, "unchanged_on_both": remap_unchanged,
                "foreground_rgb_mae": remap_mae, "within_eight": remap_within_eight,
                "placed": "placed-remapped-raster.png", "game": "game-calibrated-remapped.png"
            },
            "depth": {
                "native_greater_is_nearer":true, "full_native_range":self.depth_range,
                "near_native_cut":self.depth_cut, "native_depth_readback":false,
                "view_projection_column_major":self.projection(self.depth_cut),
                "observed_rgba":"game-calibrated-near.png", "expected_alpha":"cpu-expected-near-alpha.png",
                "oracle":"Maximum barycentric native depth per pixel of opaque Body rest triangles. The GPU far plane removes fragments below the cut.",
                "near_alpha_overlap":depth_overlap.report(), "gpu_foreground_removed":foreground_removed, "near_outside_full":near_outside_full,
                "stable_foreground_rgb_samples":near_color_samples, "stable_foreground_rgb_within_four":near_color_agreement
            }
        });
        std::fs::write(
            directory.join("calibrated-comparison.json"),
            serde_json::to_vec_pretty(&evidence)?,
        )?;
        ensure!(
            silhouettes_match,
            "P4 aligned silhouettes disagree: map/GPU {}, oracle/map {}, placed mismatch {placed_alpha_disagreements}",
            map_vs_gpu.iou(),
            cpu_vs_map.iou()
        );
        ensure!(
            depth_matches,
            "P4 aligned depth cutoff disagrees: IoU {}, full {}, near {}, near outside full {near_outside_full}, near RGB {near_color_agreement}/{near_color_samples}",
            depth_overlap.iou(),
            map_vs_gpu.right,
            depth_overlap.right
        );
        ensure!(
            colors_match,
            "P4 aligned material colors disagree: mean RGB difference {foreground_mae:.2}, within eight {foreground_within_eight}/{}",
            map_vs_gpu.intersection,
        );
        ensure!(
            remap_matches,
            "P4 aligned house colors disagree: mean RGB difference {remap_mae:.2}, within eight {remap_within_eight}/{remap_samples}, changed {remap_changed}, unchanged {remap_unchanged}"
        );
        Ok(evidence)
    }
}

#[derive(Default)]
struct MaskOverlap {
    left: usize,
    right: usize,
    intersection: usize,
}

impl MaskOverlap {
    fn add(&mut self, left: bool, right: bool) {
        self.left += usize::from(left);
        self.right += usize::from(right);
        self.intersection += usize::from(left && right);
    }

    fn iou(&self) -> f64 {
        let union = self.left + self.right - self.intersection;
        self.intersection as f64 / union.max(1) as f64
    }

    fn report(&self) -> Value {
        json!({"left_pixels":self.left,"right_pixels":self.right,"intersection":self.intersection,
            "left_only":self.left-self.intersection,"right_only":self.right-self.intersection,
            "iou":self.iou()})
    }
}
