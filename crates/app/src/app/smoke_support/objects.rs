//! Opt-in P5 acceptance using an authored map and real mounted game resources.
use crate::asset_preview::Browser;
use crate::assets::DecodedImage;
use crate::map_view::MapView;
use anyhow::{Context, Result, ensure};
use eframe::egui;
use ra2_map_assets::preview::PreviewSource;
use ra2_map_document::document::{MapDocument, Target, Value as DocumentValue};
use ra2_map_document::source::SourceMap;
use ra2_map_scene::map::MapScene;
use ra2_map_scene::visual::{ObjectPreviewImage, ViewOptions};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use vera20k_core::rules::{color_scheme, ini_parser::IniFile};

const SMOKE_HOUSE_COLOR: &str = "DarkBlue";
const POWER_PLANT: &str = "GAPOWR";
const HEALTHY_PLANT: [u16; 2] = [22, 18];
const DAMAGED_PLANT: [u16; 2] = [26, 18];
const FULL_HEALTH: i32 = 256;
const DAMAGED_HEALTH: i32 = 96;
const DAMAGE_MAX_SIDE: u32 = 256;

pub(crate) struct ObjectsSmoke {
    directory: PathBuf,
    fixture: PathBuf,
    provenance: Value,
    configured: u8,
    ready: Option<Arc<DecodedImage>>,
    ready_frame: Option<u64>,
    placed: Option<Arc<DecodedImage>>,
    images: Vec<Weak<DecodedImage>>,
    phase: usize,
    controls: Vec<Value>,
    damage: Option<(Value, Vec<usize>)>,
    blackout_phase: u8,
    scenes: Vec<Weak<ra2_map_assets::preview::scene3d::Scene3d>>,
    raw_images: Vec<Weak<DecodedImage>>,
}

impl ObjectsSmoke {
    pub(crate) fn new(root: &Path, base: PreviewSource, map: &mut MapView) -> Result<Self> {
        let directory = root.join("p5-objects");
        std::fs::create_dir(&directory)?;
        let directory = directory.canonicalize()?;
        ensure!(
            !directory.starts_with(base.directory.canonicalize()?),
            "P5 output must be outside the game directory"
        );
        let fixture = directory.join("objects-smoke.map");
        let (bytes, mut provenance) = fixture_bytes()?;
        std::fs::write(&fixture, &bytes)?;
        if let Some(resources) = &base.resources {
            resources.write(&fixture)?;
        }
        provenance["map_path"] = json!(fixture);
        provenance["map_bytes"] = bytes.len().into();
        provenance["game_directory"] = json!(base.directory);
        provenance["resource_configuration"] = json!(base.resources);
        provenance["source_policy"] = "Production map loader and published catalog/visual, using the base resource configuration before the derived ART overlay".into();
        std::fs::write(
            directory.join("fixture.json"),
            serde_json::to_vec_pretty(&provenance)?,
        )?;
        map.open(base.directory, fixture.to_string_lossy().into_owned());
        Ok(Self {
            directory,
            fixture,
            provenance,
            configured: 0,
            ready: None,
            ready_frame: None,
            placed: None,
            images: Vec::new(),
            phase: 0,
            controls: Vec::new(),
            damage: None,
            blackout_phase: 0,
            scenes: Vec::new(),
            raw_images: Vec::new(),
        })
    }

    pub(crate) fn probe(
        &mut self,
        ctx: &egui::Context,
        stage: u8,
        map: &MapView,
        browser: &mut Browser,
    ) -> Result<Option<Value>> {
        if map.loading {
            return Ok(None);
        }
        if let Some(error) = &map.error {
            anyhow::bail!("P5 fixture map failed: {error}");
        }
        let Some(scene) = &map.scene else {
            return Ok(None);
        };
        if Path::new(&scene.source.name) != self.fixture {
            return Ok(None);
        }
        let source = map
            .asset_preview_source()
            .context("P5 map has no published preview source")?;
        if !browser.smoke_objects_follow(&source)? {
            return Ok(None);
        }
        if self.configured != stage {
            if stage == 69 {
                let ini = IniFile::from_bytes(scene.source.bytes())?;
                let rules = &scene.catalog.rules;
                let schemes = color_scheme::parse_color_schemes(rules);
                let color = ra2_map_scene::visual::resolve_house_color(
                    &ini,
                    rules,
                    &schemes,
                    "SmokeHouse",
                )
                .and_then(|index| schemes.get(index))
                .with_context(|| {
                    format!(
                        "P5 fixture house color {SMOKE_HOUSE_COLOR} is absent from mounted [Colors]"
                    )
                })?;
                ensure!(
                    color.name.eq_ignore_ascii_case(SMOKE_HOUSE_COLOR),
                    "P5 fixture house resolved color {} instead of {SMOKE_HOUSE_COLOR}",
                    color.name
                );
                self.provenance["resolved_house_color"] =
                    json!({"name":color.name,"hsv":color.hsv});
            }
            let selection = browser.smoke_objects_configure(ctx, stage)?;
            if stage == 69 {
                self.provenance["placed_selection"] = selection;
            }
            self.configured = stage;
            return Ok(None);
        }
        let Some((mut probe, raster)) = browser.smoke_objects_snapshot(stage)? else {
            return Ok(None);
        };
        if stage < 71 {
            let weak = Arc::downgrade(&raster);
            if !self.images.iter().any(|old| old.ptr_eq(&weak)) {
                self.images.push(weak);
            }
        }
        match stage {
            67 => {
                self.ready_frame = probe["frame"].as_u64();
                self.ready = Some(raster.clone());
            }
            68 => {
                ensure!(
                    probe["frame"].as_u64() != self.ready_frame,
                    "GI Walk resolved the Ready physical frame"
                );
                if let Some(ready) = self.ready.take() {
                    let changed = ready.info.width != raster.info.width
                        || ready.info.height != raster.info.height
                        || ready.rgba != raster.rgba;
                    ensure!(changed, "GI Ready and Walk production pixels are identical");
                    self.provenance["infantry_action_pixels_changed"] = true.into();
                }
                probe["ready_to_walk_pixels_changed"] =
                    self.provenance["infantry_action_pixels_changed"].clone();
            }
            69 if self.blackout_phase == 1 => {
                let owner = probe["owner"].as_u64().context("Missing placed owner")?;
                ensure!(
                    probe["house_blackout"] == true,
                    "P5 blackout pose was not selected"
                );
                let published = scene.visual.object_preview_controlled(owner, &|| false)?;
                let dark = scene
                    .visual
                    .object_preview_house_blackout_controlled(owner, &|| false)?;
                let lit = published.render_controlled(ViewOptions::default(), &|| false)?;
                let dark_image = dark.render_controlled(ViewOptions::default(), &|| false)?;
                let baseline = self.placed.as_ref().context("Missing powered raster")?;
                ensure!(
                    lit.rgba == baseline.rgba,
                    "Blackout altered the published map"
                );
                ensure!(
                    dark_image.rgba == raster.rgba
                        && dark_image.size == [raster.info.width, raster.info.height],
                    "Blackout worker differs from the scene pose"
                );
                let offset = dark.bounds().min - published.bounds().min;
                let changed = damage_pixels(&dark_image, &lit, [offset.x as i32, offset.y as i32]);
                ensure!(
                    changed.len() >= 4,
                    "P5 blackout has no visible pixel effect"
                );
                probe["blackout_pixel_proof"] = json!({"aligned_changed_pixels":changed.len(),
                    "published_raster_unchanged":true,"exact_worker_rgba":true,
                    "dark_bounds":probe["bounds"].clone(),
                    "powered_origin":[published.bounds().left(),published.bounds().top()]});
            }
            69 => {
                ensure!(
                    probe["house_blackout"] == false,
                    "P5 powered pose was not selected"
                );
                if self.blackout_phase == 2 {
                    let baseline = self.placed.as_ref().context("Missing powered raster")?;
                    ensure!(
                        baseline.rgba == raster.rgba
                            && baseline.info.width == raster.info.width
                            && baseline.info.height == raster.info.height,
                        "P5 disabling blackout failed to restore the published raster"
                    );
                }
                self.placed = Some(raster.clone());
                if self.damage.is_none() {
                    self.damage = Some(building_damage_proof(
                        scene,
                        &probe,
                        &raster,
                        &self.directory,
                    )?);
                }
                let section = probe["section"]
                    .as_str()
                    .context("Placed section missing")?;
                let kind = probe["type"].as_str().context("Placed type missing")?;
                let cell: [u16; 2] = serde_json::from_value(probe["cell"].clone())?;
                let sprite = scene
                    .object_sprite(section, kind, cell, false)
                    .context("Placed sample has no retained source sprite")?;
                let info = &sprite.image(0).info;
                self.provenance["placed_real_sample"] = json!({"type":kind,"section":section,
                    "name":info.name,"source":info.source,"palette":info.palette,
                    "palette_source":info.palette_source,"frame":info.index,
                    "voxel_turret":sprite.voxel_turret.is_some(),"shp_turret":sprite.shp_turret.is_some(),
                    "shadow":sprite.shadow.is_some()});
            }
            70 if self.phase < 3 => {
                let baseline = self
                    .placed
                    .as_ref()
                    .context("Placed baseline pixels missing")?;
                let controls = [
                    ("lighting-off", false, true),
                    ("remap-off", true, false),
                    ("both-off", false, false),
                ];
                let (label, lighting, remap) = controls[self.phase];
                ensure!(
                    probe["lighting"] == lighting && probe["remap"] == remap,
                    "P5 {label} received unexpected production control flags"
                );
                let mut oracle = pixel_difference(baseline, &raster)?;
                ensure!(
                    oracle["changed_pixels"].as_u64().unwrap_or(0) > 0
                        && oracle["max_rgb_difference"].as_u64().unwrap_or(0) > 0,
                    "P5 {label} has no real production pixel effect"
                );
                let filename = format!("placed-{label}.png");
                image::save_buffer(
                    self.directory.join(&filename),
                    &raster.rgba,
                    raster.info.width,
                    raster.info.height,
                    image::ColorType::Rgba8,
                )?;
                oracle["control"] = label.into();
                oracle["production_raster"] = filename.into();
                oracle["lighting"] = probe["lighting"].clone();
                oracle["remap"] = probe["remap"].clone();
                self.controls.push(oracle);
                self.phase += 1;
                if let Some(&(_, lighting, remap)) = controls.get(self.phase) {
                    browser.smoke_objects_options(lighting, remap)?;
                    return Ok(None);
                }
                probe["independent_pixel_oracles"] = json!(self.controls);
            }
            70 => probe["independent_pixel_oracles"] = json!(self.controls),
            71 => {
                let released = browser.smoke_objects_released(ctx, &self.images);
                if released["released"] != true {
                    return Ok(None);
                }
                let drained =
                    browser.smoke_soak_observe(ctx, &mut self.scenes, &mut self.raw_images)?;
                if drained["final_restored_and_drained"] != true {
                    return Ok(None);
                }
                probe["object_release"] = released;
                probe["raw_restore"] = drained;
            }
            _ => {}
        }
        probe["fixture"] = self.provenance.clone();
        probe["published_map"] = json!({"name":scene.source.name,"origin":scene.source.origin,
            "revision":source.revision,"theater":source.theater});
        Ok(Some(probe))
    }

    pub(crate) fn capture(
        &mut self,
        ctx: &egui::Context,
        stage: u8,
        browser: &mut Browser,
        image: &egui::ColorImage,
        mut probe: Value,
        root: &Path,
    ) -> Result<bool> {
        let name = Browser::smoke_stage_name(stage);
        let screenshot = if stage == 69 && self.blackout_phase < 2 {
            if self.blackout_phase == 0 {
                "placed-powered-window.png".to_string()
            } else {
                "placed-house-blackout-window.png".to_string()
            }
        } else {
            format!("{name}-window.png")
        };
        let rgba: Vec<_> = image
            .pixels()
            .iter()
            .flat_map(|pixel| pixel.to_array())
            .collect();
        let [width, height] = image.resolution();
        image::save_buffer(
            self.directory.join(&screenshot),
            &rgba,
            width as u32,
            height as u32,
            image::ColorType::Rgba8,
        )?;
        probe["window_screenshot"] = screenshot.into();
        if stage == 69 && self.blackout_phase < 2 {
            let powered = self.blackout_phase == 0;
            let folder = if powered { "powered" } else { "house-blackout" };
            let directory = self.directory.join(folder);
            std::fs::create_dir(&directory)?;
            let window = browser.smoke_objects_window(ctx, image, stage, &directory, None)?;
            let window_name = probe["window_screenshot"].clone();
            self.provenance[folder] = json!({"window":window,"screenshot":window_name,
                "blackout":probe["blackout_pixel_proof"].clone()});
            browser.smoke_objects_blackout(powered)?;
            self.blackout_phase += 1;
            return Ok(false);
        }
        if stage == 69 {
            probe["house_blackout_cycle"] = json!({"powered":self.provenance["powered"],
                "blackout":self.provenance["house-blackout"],"restored_exact_rgba":true});
            let (proof, changed_pixels) =
                self.damage.take().context("P5 damage proof is missing")?;
            probe["gpu_window"] = browser.smoke_objects_window_with_damage(
                ctx,
                image,
                stage,
                &self.directory,
                None,
                &changed_pixels,
            )?;
            probe["building_damage"] = proof;
        } else {
            probe["gpu_window"] = browser.smoke_objects_window(
                ctx,
                image,
                stage,
                &self.directory,
                if stage == 70 {
                    self.placed.as_deref()
                } else {
                    None
                },
            )?;
        }
        if stage == 70 {
            self.placed = None;
        }
        let path = self.directory.join("objects-report.json");
        let mut report: Value = if stage == 67 {
            json!({"scope":"Real game resources on an editor-authored P5 map; native window samples of production worker pixels",
                "stage_range":[67,71],"captures":{}})
        } else {
            serde_json::from_slice(&std::fs::read(&path)?)?
        };
        report["captures"][name] = probe;
        if stage == 71 {
            for stage in 67..=71 {
                ensure!(
                    report["captures"][Browser::smoke_stage_name(stage)]["gpu_window"]["matches_production_rgba"]
                        == true,
                    "Missing P5 native window oracle for {stage}"
                );
            }
            ensure!(
                self.controls.len() == 3,
                "P5 independent controls are incomplete"
            );
            let damage = &report["captures"][Browser::smoke_stage_name(69)];
            ensure!(
                damage["building_damage"]["different_rgb_pixels"]
                    .as_u64()
                    .unwrap_or(0)
                    >= 4
                    && damage["gpu_window"]["window_health_pixel_samples"]
                        .as_u64()
                        .unwrap_or(0)
                        >= 4,
                "P5 building damage evidence is incomplete"
            );
        }
        report["fixture"] = self.provenance.clone();
        report["completed_stages"] = (stage - 66).into();
        report["passed"] = (stage == 71).into();
        std::fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
        let overall_path = root.join("report.json");
        let mut overall: Value = serde_json::from_slice(&std::fs::read(&overall_path)?)?;
        overall["native_objects_smoke"] =
            json!({"passed":stage==71,"completed_stages":stage-66,"report":path});
        overall["browser_smoke"]["completed_stages"] = stage.into();
        overall["passed"] = (stage == 71).into();
        std::fs::write(overall_path, serde_json::to_vec_pretty(&overall)?)?;
        Ok(true)
    }
}

fn fixture_bytes() -> Result<(Vec<u8>, Value)> {
    let options = crate::new_map::NewMapOptions {
        title: "P5 authored object acceptance fixture".into(),
        author: "ra2-map-editor smoke".into(),
        theater: "TEMPERATE".into(),
        width: 20,
        height: 20,
        ..Default::default()
    };
    let (source, _) = SourceMap::parse(
        "objects-smoke.map".into(),
        "editor-authored P5 smoke".into(),
        options.bytes()?,
    )?;
    let baseline = source.edit_base.map_err(anyhow::Error::msg)?;
    let mut document = MapDocument::new(baseline.clone());
    for (section, key, value) in [
        ("Lighting", "Ambient", "0.650000"),
        ("Lighting", "Red", "0.800000"),
        ("Lighting", "Green", "0.900000"),
        ("Lighting", "Blue", "0.700000"),
        ("Houses", "0", "SmokeHouse"),
        ("SmokeHouse", "Country", "Americans"),
        ("SmokeHouse", "Color", SMOKE_HOUSE_COLOR),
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
    let mut records = Vec::new();
    for (section, kind, cell) in [
        ("Infantry", "E1", [18, 18]),
        ("Units", "MTNK", [20, 18]),
        ("Structures", POWER_PLANT, HEALTHY_PLANT),
        ("Structures", POWER_PLANT, DAMAGED_PLANT),
    ] {
        let owner = document.add_record(section, cell, "SmokeHouse", kind)?;
        let mut record = json!({"section":section,"type":kind,"cell":cell,"document_owner":owner});
        if section == "Structures" {
            let health = if cell == DAMAGED_PLANT {
                DAMAGED_HEALTH
            } else {
                FULL_HEALTH
            };
            let authored = document
                .record(owner)
                .context("missing fixture building")?
                .patched(&[(2, health.to_string())])?;
            document.set(Target::Record(owner), Some(DocumentValue::Record(authored)))?;
            record["authored_health"] = health.into();
        }
        records.push(record);
    }
    document.commit("Author P5 smoke map");
    Ok((
        document.snapshot().bytes()?,
        json!({"authored_fixture":true,
        "origin":"Independent editor-generated 20x20 TEMPERATE map, not an original game map",
        "asset_policy":"E1 (GI), MTNK and GAPOWR resolve through the selected real game resource view; no synthetic sprite/model bytes",
        "size":[20,20],"records":records,"house":{"name":"SmokeHouse","country":"Americans","color":SMOKE_HOUSE_COLOR},
        "lighting":{"ambient":0.65,"red":0.8,"green":0.9,"blue":0.7}}),
    ))
}

fn building_damage_proof(
    scene: &MapScene,
    native_probe: &Value,
    native_raster: &DecodedImage,
    directory: &Path,
) -> Result<(Value, Vec<usize>)> {
    let baseline = scene
        .source
        .edit_base
        .as_ref()
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let appearance = scene
        .catalog
        .building_appearance(POWER_PLANT)
        .context("P5 retail GAPOWR has no building appearance rules")?;
    let mut samples = Vec::with_capacity(2);
    for (cell, authored_health, damaged, file) in [
        (
            HEALTHY_PLANT,
            FULL_HEALTH,
            false,
            "placed-gapowr-healthy.png",
        ),
        (
            DAMAGED_PLANT,
            DAMAGED_HEALTH,
            true,
            "placed-gapowr-damaged.png",
        ),
    ] {
        let (&owner, record) = baseline
            .records
            .iter()
            .find(|(_, record)| {
                record.section == "Structures"
                    && record.type_id() == POWER_PLANT
                    && record.cell() == Some(cell)
            })
            .context("P5 authored GAPOWR record is missing from the published map")?;
        let authored: i32 = record
            .fields()
            .get(2)
            .context("missing authored health")?
            .parse()?;
        ensure!(
            authored == authored_health,
            "P5 published GAPOWR health differs from the fixture"
        );
        let state = appearance.select(authored);
        let frame = i32::from(damaged);
        ensure!(
            state.damaged == damaged && state.body_frame == frame,
            "P5 GAPOWR selected unexpected health state {state:?}"
        );
        let sprite = scene
            .object_sprite_for_record(record)
            .context("P5 GAPOWR has no retained sprite")?;
        let info = &sprite.image(0).info;
        ensure!(
            info.name.eq_ignore_ascii_case("ggpowr.shp") && info.index == frame as usize,
            "P5 GAPOWR expected GGPOWR.SHP frame {frame}, got {} frame {}",
            info.name,
            info.index
        );
        let extracted = scene.visual.object_preview_controlled(owner, &|| false)?;
        let size = extracted.size();
        ensure!(
            size.into_iter().all(|side| side <= DAMAGE_MAX_SIDE),
            "P5 GAPOWR damage raster exceeds fixture budget: {size:?}"
        );
        ensure!(
            extracted.draws().len() >= 2,
            "P5 GAPOWR lost its published body or shadow"
        );
        let raster = extracted.render_controlled(ViewOptions::default(), &|| false)?;
        if !damaged {
            ensure!(
                native_probe["owner"].as_u64() == Some(owner)
                    && native_probe["lighting"] == true
                    && native_probe["remap"] == true
                    && raster.size == [native_raster.info.width, native_raster.info.height]
                    && raster.rgba == native_raster.rgba,
                "P5 damage gate expects stage 69 to display the healthy retail GAPOWR"
            );
        }
        image::save_buffer(
            directory.join(file),
            &raster.rgba,
            size[0],
            size[1],
            image::ColorType::Rgba8,
        )?;
        let local_origin = extracted.bounds().min - ra2_map_scene::radar::cell_position(cell);
        let metadata = json!({"owner":owner,"key":record.key,"cell":cell,"authored_health":authored,
            "hit_points":state.current_hp,"damaged":state.damaged,"body_frame":info.index,
            "sprite":info.name,"sprite_source":info.source,"draw_count":extracted.draws().len(),
            "raster_size":size,"local_origin":[local_origin.x,local_origin.y],"production_raster":file});
        samples.push((raster, local_origin, metadata));
    }
    let [
        (healthy, healthy_origin, healthy_report),
        (damaged, damaged_origin, damaged_report),
    ] = samples.as_slice()
    else {
        unreachable!("fixed two-record damage fixture");
    };
    ensure!(
        healthy_report["sprite_source"] == damaged_report["sprite_source"],
        "P5 GAPOWR health states resolved from different sources"
    );
    let offset = *healthy_origin - *damaged_origin;
    let changed = damage_pixels(healthy, damaged, [offset.x as i32, offset.y as i32]);
    ensure!(
        changed.len() >= 4,
        "P5 authored GAPOWR health has too few distinguishable raster texels"
    );
    Ok((
        json!({"type":POWER_PLANT,"healthy":healthy_report,"damaged":damaged_report,
            "different_rgb_pixels":changed.len(),"minimum_rgb_delta":7,
            "comparison":"Overlapping texels aligned to the object cell. Lighting and remap enabled for both states.",
            "native_state":"healthy"}),
        changed,
    ))
}

fn damage_pixels(
    healthy: &ObjectPreviewImage,
    damaged: &ObjectPreviewImage,
    offset: [i32; 2],
) -> Vec<usize> {
    let [width, _] = healthy.size.map(|side| side as usize);
    let [damaged_width, damaged_height] = damaged.size.map(|side| side as i32);
    let damaged_pixels = damaged.rgba.as_chunks::<4>().0;
    healthy
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(index, before)| {
            let x = (index % width) as i32 + offset[0];
            let y = (index / width) as i32 + offset[1];
            if !(0..damaged_width).contains(&x) || !(0..damaged_height).contains(&y) {
                return None;
            }
            let after = damaged_pixels[(y * damaged_width + x) as usize];
            // A delta of seven prevents matching both states at the native
            // window oracle's tolerance of three per channel.
            (before[3] == 255
                && after[3] == 255
                && (0..3).any(|channel| before[channel].abs_diff(after[channel]) > 6))
            .then_some(index)
        })
        .collect()
}

fn pixel_difference(baseline: &DecodedImage, current: &DecodedImage) -> Result<Value> {
    ensure!(
        baseline.info.name == current.info.name && baseline.info.source == current.info.source,
        "Placed controls changed the selected production resource"
    );
    ensure!(
        [baseline.info.width, baseline.info.height] == [current.info.width, current.info.height]
            && baseline.rgba.len() == current.rgba.len(),
        "Placed controls changed raster geometry"
    );
    let mut changed = 0usize;
    let mut maximum = 0u8;
    let mut examples = Vec::new();
    for (index, (before, after)) in baseline
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(current.rgba.as_chunks::<4>().0)
        .enumerate()
    {
        if before == after {
            continue;
        }
        changed += 1;
        for channel in 0..3 {
            maximum = maximum.max(before[channel].abs_diff(after[channel]));
        }
        if examples.len() < 16 {
            examples.push(json!({"pixel":index,"baseline":before,"control":after}));
        }
    }
    Ok(
        json!({"changed_pixels":changed,"max_rgb_difference":maximum,"examples":examples,
        "oracle":"Same published visual, owner and raster bounds; one production ViewOptions flag disabled per independent control"}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::AssetInfo;

    fn raster(rgba: Vec<u8>) -> DecodedImage {
        DecodedImage {
            info: AssetInfo {
                name: "MTNK".into(),
                source: "Units [0]".into(),
                palette: String::new(),
                palette_source: String::new(),
                index: 0,
                count: 1,
                offset: [0, 0],
                width: 2,
                height: 1,
            },
            indices: Vec::new(),
            rgba,
            model_remap_gain: None,
        }
    }

    #[test]
    fn p5_fixture_roundtrips_authored_records_house_and_nontrivial_lighting() {
        let (bytes, provenance) = fixture_bytes().unwrap();
        let (source, _) = SourceMap::parse("p5.map".into(), "test".into(), bytes).unwrap();
        let baseline = source.edit_base.unwrap();
        let document = MapDocument::new(baseline);
        for (section, kind) in [
            ("Infantry", "E1"),
            ("Units", "MTNK"),
            ("Structures", "GAPOWR"),
        ] {
            assert!(
                document
                    .record_iter()
                    .any(|(_, record)| record.section == section && record.type_id() == kind)
            );
        }
        assert_eq!(
            document.ini_value("Lighting", "Ambient").unwrap(),
            b"0.650000"
        );
        assert_eq!(
            document.ini_value("SmokeHouse", "Color").unwrap(),
            b"DarkBlue"
        );
        for (cell, health) in [
            (HEALTHY_PLANT, FULL_HEALTH),
            (DAMAGED_PLANT, DAMAGED_HEALTH),
        ] {
            let (_, record) = document
                .record_iter()
                .find(|(_, record)| {
                    record.section == "Structures"
                        && record.type_id() == POWER_PLANT
                        && record.cell() == Some(cell)
                })
                .unwrap();
            assert_eq!(record.fields()[2], health.to_string());
        }
        assert_eq!(provenance["house"]["color"], "DarkBlue");
        assert_eq!(provenance["authored_fixture"], true);
    }

    #[test]
    fn p5_damage_oracle_aligns_crop_and_rejects_rgb_within_native_tolerance() {
        let healthy = ObjectPreviewImage {
            size: [4, 1],
            rgba: vec![20, 0, 0, 255, 20, 0, 0, 255, 20, 0, 0, 255, 20, 0, 0, 255],
        };
        let damaged = ObjectPreviewImage {
            size: [3, 1],
            rgba: vec![26, 0, 0, 255, 27, 0, 0, 255, 90, 0, 0, 0],
        };
        assert_eq!(damage_pixels(&healthy, &damaged, [-1, 0]), vec![2]);
        assert!(damage_pixels(&healthy, &healthy, [0, 0]).is_empty());
    }

    #[test]
    fn p5_control_oracle_requires_same_resource_and_counts_real_rgb_changes() {
        let old = raster(vec![10, 20, 30, 255, 40, 50, 60, 255]);
        assert_eq!(pixel_difference(&old, &old).unwrap()["changed_pixels"], 0);
        let changed = raster(vec![10, 20, 30, 255, 40, 80, 60, 255]);
        let oracle = pixel_difference(&old, &changed).unwrap();
        assert_eq!(oracle["changed_pixels"], 1);
        assert_eq!(oracle["max_rgb_difference"], 30);
        let mut wrong = raster(changed.rgba);
        wrong.info.source = "Structures [0]".into();
        assert!(pixel_difference(&old, &wrong).is_err());
        let mut resized = raster(old.rgba.clone());
        resized.info.width = 1;
        assert!(pixel_difference(&old, &resized).is_err());
    }
}
