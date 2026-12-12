//! Independent aircraft-only native-window smoke; no legacy numbered stages.
use super::*;
use serde_json::{Value, json};
use std::sync::Weak;

const AIRCRAFT_FRAMING_STAGES: [&str; 8] = [
    "catalog",
    "level",
    "tilt",
    "orthographic",
    "animation-first",
    "animation-other",
    "studio",
    "return-game",
];

const AIRCRAFT_PLACEMENT_STAGES: [&str; 4] = [
    "placement-ground",
    "placement-airborne",
    "placement-studio",
    "placement-return",
];

const AIRCRAFT_TERRAIN_STAGES: [&str; 10] = [
    "terrain-flat",
    "terrain-ramp",
    "terrain-ramp-high",
    "terrain-bridge-under",
    "terrain-bridge-below",
    "terrain-bridge-at",
    "terrain-bridge-above",
    "terrain-bridge-over",
    "terrain-bridge-airborne",
    "terrain-bridge-studio",
];

const AIRCRAFT_NATIVE_STAGES: [&str; 17] = [
    "fly-body",
    "fly-primary",
    "fly-secondary",
    "fly-tilt",
    "fly-frame-other",
    "fly-body-slope17",
    "fly-shadow",
    "fly-shadow-tilt",
    "fly-shadow-frame-other",
    "fly-shadow-slope17",
    "fly-raw",
    "fly-return",
    "rocket-body",
    "rocket-secondary",
    "rocket-primary",
    "rocket-pitch",
    "rocket-shadow",
];

const AIRCRAFT_LOW_BRIDGE_STAGES: [&str; 2] = ["terrain-low-ground", "terrain-low-airborne"];
const AIRCRAFT_BRIDGE_END_STAGES: [&str; 2] = ["terrain-end-negative", "terrain-end-positive"];

pub(super) struct AircraftSmoke {
    edge_context: u8,
    native_pose: bool,
    rocket_context: bool,
    framing: bool,
    placement: bool,
    terrain: bool,
    context: bool,
    glb_stage: usize,
    configured: bool,
    animation_camera: Option<Value>,
    phase: u8,
    since: Instant,
    selected: Value,
    probe: Option<Value>,
    report: Value,
    scenes: Vec<Weak<ra2_map_assets::preview::scene3d::Scene3d>>,
    images: Vec<Weak<DecodedImage>>,
    capture_pending: bool,
}

impl AircraftSmoke {
    pub(super) fn from_env(smoke: bool, map: bool) -> Result<Option<Self>> {
        let value = std::env::var("RA2_EDITOR_PREVIEW_AIRCRAFT_SMOKE").unwrap_or_default();
        if value.is_empty() || value == "0" {
            return Ok(None);
        }
        ensure!(
            matches!(
                value.as_str(),
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "10"
            ),
            "RA2_EDITOR_PREVIEW_AIRCRAFT_SMOKE must be 0 through 10"
        );
        ensure!(
            smoke && map,
            "Aircraft smoke requires --smoke-test and --map (or a published new-map launch)"
        );
        let native_pose = matches!(value.as_str(), "6" | "7" | "8" | "9" | "10");
        let rocket_context = value == "8";
        let context = matches!(value.as_str(), "5" | "7" | "8" | "9" | "10");
        let terrain = value == "4" || context;
        let framing = value != "1" && !native_pose;
        let placement = value == "3" || terrain;
        let edge_context = match value.as_str() {
            "9" => 1,
            "10" => 2,
            _ => 0,
        };
        Ok(Some(Self {
            edge_context,
            native_pose,
            rocket_context,
            framing,
            placement,
            terrain,
            context,
            glb_stage: 0,
            configured: false,
            animation_camera: None,
            phase: 0,
            since: Instant::now(),
            selected: Value::Null,
            probe: None,
            report: json!({"passed":false,"smoke":"aircraft-only","legacy_stages_run":0,
                "interaction_scope":"Programmatic production picker entry point; native GPU window captured; no OS input claim",
                "mode":value,
                "coverage":if edge_context != 0 {
                    "Rules-bound production VXL native body/shadow frozen map composition on real low bridges or both structural span ends; explicit neighbor/tube admission, exact production PNG/window samples. No live World or original-game parity."
                } else if rocket_context {
                    "Rules-bound Rocket VXL body inserted into frozen published map slots; real Rules NoShadow verified as an empty independent shadow page. Actual ramp/high-bridge placement, native depth, exact production PNG and native-window samples. No live World or original-game parity claim."
                } else if native_pose && context {
                    "Rules-bound production VXL body and frame-zero shadow inserted into frozen published map slots; real ramp/high-bridge placement, native depth, RGB565 shadow blend, exact PNG and native window samples. No live World or original-game parity claim."
                } else if native_pose {
                    "Published Catalog Fly/Rocket selected through the production Aircraft picker; static Rules-bound native CPU body/shadow pages displayed in the real eframe window. Facing ownership, manual angles, shadow slope gating, optional primary HVA frame, raw/Rules return and GI/cache cleanup. Window opaque texels compared to production RGBA; no frozen map composition, runtime flight or original-game screenshot parity claim."
                } else if context {
                    "Frozen native-projection map composition, actual published terrain and high bridges, native pixel depth and RGB565 shadow blend. Bounded GPU readback and exact PNG/window samples. Not geometric terrain, physical shadows, live World, or original-game pixel parity."
                } else if terrain {
                    "Actual published ramp and high bridge records, below/above deck threshold and on-bridge height reference, indexed body/shadow clipping. Static only; no terrain receiver rendering or live World."
                } else if placement {
                    "Published-map Aircraft record and terrain, explicit test height/bridge inputs, shared production shadow anchor, body+shadow clipping. No live World or runtime state claim."
                } else if framing {
                    "Required published NoShadow GLB AircraftType after VXL; bounded actual-vertex framing oracle, manual legal poses, projection, optional clip frames, Studio and Game return. No runtime parity or retail GLB claim."
                } else {
                    "Catalog AircraftTypes VXL/HVA bindings and optional existing Catalog GLB; raw geometry/ART inspection, no runtime flight/shadow parity"
                },
                "export_coverage":if context {"Each completed context is exported through the production PNG worker and compared byte-for-byte with its frozen pixels."} else {"Not exercised in this mode. Existing dedicated export GPU acceptance remains separate; no complex export-freeze claim."},
                "manual_window_review":"pending","stages":[],"skipped_stages":[]}),
            scenes: Vec::new(),
            images: Vec::new(),
            capture_pending: false,
        }))
    }

    fn glb_stages(&self) -> &'static [&'static str] {
        if self.terrain {
            &AIRCRAFT_TERRAIN_STAGES
        } else if self.placement {
            &AIRCRAFT_PLACEMENT_STAGES
        } else {
            &AIRCRAFT_FRAMING_STAGES
        }
    }

    fn checkpoint(&self, output: &std::path::Path) -> Result<()> {
        std::fs::create_dir_all(output)?;
        std::fs::write(
            output.join("aircraft-report.json"),
            serde_json::to_vec_pretty(&self.report)?,
        )?;
        Ok(())
    }
}

impl EditorApp {
    pub(super) fn smoke_aircraft(&mut self, ctx: &egui::Context) {
        // Own the state for this poll to avoid borrowing EditorApp through it.
        let Some(mut state) = self.smoke.preview_aircraft.take() else {
            return;
        };
        let result = self.poll_aircraft_smoke(ctx, &mut state);
        match result {
            Ok(true) => self.finish_smoke(ctx, Ok(())),
            Ok(false) => {
                self.smoke.preview_aircraft = Some(state);
                ctx.request_repaint_after(Duration::from_millis(25));
            }
            Err(error) => {
                state.report["error"] = format!("{error:#}").into();
                if let Some(output) = &self.smoke.smoke_output {
                    let _ = state.checkpoint(output);
                }
                self.finish_smoke(ctx, Err(error));
            }
        }
    }

    fn poll_native_aircraft_smoke(
        &mut self,
        ctx: &egui::Context,
        state: &mut AircraftSmoke,
        output: &std::path::Path,
    ) -> Result<bool> {
        if state.context {
            return self.poll_voxel_context_smoke(ctx, state, output);
        }
        let stage = AIRCRAFT_NATIVE_STAGES[state.glb_stage];
        if state.phase == 1 {
            state.selected = self
                .browser
                .smoke_native_aircraft_choose(stage.starts_with("rocket-"))?;
            state.phase = 6;
            state.since = Instant::now();
            state.checkpoint(output)?;
            return Ok(false);
        }
        ensure!(state.phase == 6, "Invalid native Aircraft phase");
        if !state.configured {
            match self
                .browser
                .smoke_native_aircraft_configure(ctx, &state.selected, stage)?
            {
                None => return Ok(false),
                Some(false) => {
                    state.report["skipped_stages"]
                        .as_array_mut()
                        .context("Invalid skipped native stages")?
                        .push(json!({"stage":stage,
                            "reason":"Selected published primary HVA has fewer than two frames; no multiframe claim"}));
                    state.glb_stage += 1;
                    state.since = Instant::now();
                    state.checkpoint(output)?;
                    return Ok(false);
                }
                Some(true) => {
                    state.configured = true;
                    state.since = Instant::now();
                    return Ok(false);
                }
            }
        }
        let Some(probe) = self
            .browser
            .smoke_native_aircraft_probe(ctx, &state.selected, stage)?
        else {
            return Ok(false);
        };
        self.browser
            .smoke_aircraft_observe(ctx, &mut state.scenes, &mut state.images)?;
        if state.probe.is_none() {
            state.probe = Some(probe);
            state.since = Instant::now();
            return Ok(false);
        }
        if !state.capture_pending {
            if state.since.elapsed() < Duration::from_millis(350) {
                return Ok(false);
            }
            state.probe = Some(probe);
            crate::screen_capture::request(ctx);
            state.capture_pending = true;
            return Ok(false);
        }
        let requested = state
            .probe
            .as_ref()
            .context("Missing native capture state")?;
        ensure!(
            requested["capture_state"] == probe["capture_state"],
            "Native Aircraft request/pixels/canvas changed while screenshot was pending"
        );
        let Some(image) = crate::screen_capture::take(ctx) else {
            return Ok(false);
        };
        // Recheck after consuming the callback, before accepting any evidence.
        let frozen = self
            .browser
            .smoke_native_aircraft_probe(ctx, &state.selected, stage)?
            .context("Native Aircraft stopped being ready during capture")?;
        ensure!(
            requested["capture_state"] == frozen["capture_state"],
            "Native Aircraft capture no longer matches the requested state"
        );
        let window = format!("{stage}-window.png");
        let rgba: Vec<_> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
        image::save_buffer(
            output.join(&window),
            &rgba,
            image.resolution()[0] as u32,
            image.resolution()[1] as u32,
            image::ColorType::Rgba8,
        )?;
        let proof = self
            .browser
            .smoke_native_aircraft_window(ctx, &image, output, stage)?;
        state.report["stages"]
            .as_array_mut()
            .context("Invalid native stages")?
            .push(json!({"stage":stage,"selection":state.selected,"probe":frozen,
                "gpu_window":proof,"window":window,"parameters_frozen":true,"manual_review":"pending"}));
        state.probe = None;
        state.configured = false;
        state.capture_pending = false;
        state.glb_stage += 1;
        if state.glb_stage == AIRCRAFT_NATIVE_STAGES.len() {
            state.report["native_vxl"] = json!({"status":"captured-published-fly-and-rocket",
                "pixel_reference":"Production native CPU raster, then eframe nearest texture presentation",
                "map_composition_exercised":false});
            self.browser.smoke_open("gi.shp", 0);
            state.phase = 5;
        } else if AIRCRAFT_NATIVE_STAGES[state.glb_stage] == "rocket-body" {
            state.phase = 1;
        }
        state.since = Instant::now();
        state.checkpoint(output)?;
        Ok(false)
    }

    fn poll_voxel_context_smoke(
        &mut self,
        ctx: &egui::Context,
        state: &mut AircraftSmoke,
        output: &std::path::Path,
    ) -> Result<bool> {
        // The studio row belongs to free-geometry acceptance, not native map composition.
        let stages: &[&str] = match state.edge_context {
            1 => &AIRCRAFT_LOW_BRIDGE_STAGES,
            2 => &AIRCRAFT_BRIDGE_END_STAGES,
            _ => &AIRCRAFT_TERRAIN_STAGES[..9],
        };
        let stage = stages[state.glb_stage];
        if state.phase == 1 {
            state.selected = self
                .browser
                .smoke_native_aircraft_choose(state.rocket_context)?;
            state.phase = 6;
            state.since = Instant::now();
            return Ok(false);
        }
        if !state.configured {
            if !self
                .browser
                .smoke_voxel_context_configure(ctx, &state.selected, stage)?
            {
                return Ok(false);
            }
            state.configured = true;
            state.phase = 7;
            state.since = Instant::now();
            return Ok(false);
        }
        if state.phase == 7 {
            if self.browser.smoke_probe()?.is_none() {
                return Ok(false);
            }
            self.browser.smoke_native_context_begin(ctx, stage)?;
            state.phase = 8;
            state.since = Instant::now();
            return Ok(false);
        }
        ensure!(state.phase == 8, "Invalid VXL map context phase");
        let Some(probe) =
            self.browser
                .smoke_native_context_probe(ctx, &state.selected, stage, output)?
        else {
            return Ok(false);
        };
        if !state.capture_pending {
            state.probe = Some(probe);
            crate::screen_capture::request(ctx);
            state.capture_pending = true;
            return Ok(false);
        }
        let requested = state
            .probe
            .as_ref()
            .context("Missing VXL context capture")?;
        ensure!(
            requested["framing"]["capture_state"] == probe["framing"]["capture_state"],
            "VXL context changed during window capture"
        );
        let Some(image) = crate::screen_capture::take(ctx) else {
            return Ok(false);
        };
        let window = format!("{stage}-window.png");
        let rgba: Vec<_> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
        image::save_buffer(
            output.join(&window),
            &rgba,
            image.resolution()[0] as u32,
            image.resolution()[1] as u32,
            image::ColorType::Rgba8,
        )?;
        let proof = self
            .browser
            .smoke_native_context_window(ctx, &image, output, stage)?;
        state.report["stages"].as_array_mut().context("Invalid context report")?.push(json!({"stage":stage,"selection":state.selected,"probe":probe,"gpu_window":proof,"window":window,"manual_review":"pending"}));
        self.browser
            .smoke_aircraft_observe(ctx, &mut state.scenes, &mut state.images)?;
        state.probe = None;
        state.capture_pending = false;
        state.configured = false;
        state.glb_stage += 1;
        if state.glb_stage == stages.len() {
            state.report["native_vxl"] = json!({"status":"captured-published-vxl-map-context","map_composition_exercised":true});
            self.browser.smoke_open("gi.shp", 0);
            state.phase = 5;
        }
        state.since = Instant::now();
        state.checkpoint(output)?;
        Ok(false)
    }

    fn poll_aircraft_smoke(
        &mut self,
        ctx: &egui::Context,
        state: &mut AircraftSmoke,
    ) -> Result<bool> {
        ensure!(
            state.since.elapsed() < Duration::from_secs(90),
            "Aircraft stage {} timed out",
            state.phase
        );
        let output = self
            .smoke
            .smoke_output
            .clone()
            .context("Aircraft smoke has no output")?;
        if let Some(error) = &self.map.error {
            anyhow::bail!("Aircraft map publication failed: {error}");
        }
        if self.map.loading {
            return Ok(false);
        }
        let Some(source) = self.map.asset_preview_source() else {
            return Ok(false);
        };
        let Some(scene) = self.map.scene.as_ref() else {
            return Ok(false);
        };
        if state.phase == 0 {
            state.report["published_source"] = json!({"directory":source.directory,"theater":source.theater,
                "revision":source.revision,"resources":source.resources,"map":scene.source.name,
                "fixture_policy":"Source is the launched published map; test makes no Catalog or resource overlay. Authored GLBs must be labelled by caller."});
            let gpu = self.gpu.adapter.get_info();
            state.report["gpu"] = json!({"name":gpu.name,"backend":format!("{:?}",gpu.backend),"device_owner":"eframe","additional_device_created":false});
            state.checkpoint(&output)?;
            self.show_map = false;
            // Enable the actual Browser panel without advancing legacy smoke.
            self.smoke.browser_capture = 1;
            state.phase = 1;
            state.since = Instant::now();
            return Ok(false);
        }
        if !self.browser.smoke_objects_follow(&source)? {
            return Ok(false);
        }
        if state.native_pose && state.phase != 5 {
            return self.poll_native_aircraft_smoke(ctx, state, &output);
        }
        match state.phase {
            1 => {
                state.selected = self
                    .browser
                    .smoke_aircraft_choose(false)?
                    .context("No published VXL aircraft")?;
                state.phase = 2;
                state.since = Instant::now();
            }
            2 | 4 => {
                let framing_stage = if state.framing && state.phase == 4 {
                    state.glb_stages()[state.glb_stage]
                } else {
                    "legacy"
                };
                if !state.configured {
                    match self
                        .browser
                        .smoke_aircraft_configure(&state.selected, framing_stage)?
                    {
                        None => return Ok(false),
                        Some(false) => {
                            state.report["skipped_stages"].as_array_mut()
                                .context("Invalid skipped stages")?.push(json!({
                                    "stage":framing_stage,"reason":"No visible non-shadow ART part with a clip and at least two frames"
                                }));
                            state.glb_stage += 1;
                            state.since = Instant::now();
                            state.checkpoint(&output)?;
                            return Ok(false);
                        }
                        Some(true) => {
                            if state.context && framing_stage != "legacy" {
                                self.browser
                                    .smoke_native_context_begin(ctx, framing_stage)?;
                            }
                            state.configured = true;
                            state.since = Instant::now();
                            // Render at least once before inspecting the new configuration.
                            return Ok(false);
                        }
                    }
                }
                let probe = if framing_stage == "legacy" {
                    self.browser.smoke_aircraft_probe(&state.selected)?
                } else if state.context && !framing_stage.ends_with("studio") {
                    self.browser.smoke_native_context_probe(
                        ctx,
                        &state.selected,
                        framing_stage,
                        &output,
                    )?
                } else {
                    self.browser
                        .smoke_aircraft_framing_probe(&state.selected, framing_stage)?
                };
                let Some(probe) = probe else {
                    return Ok(false);
                };
                self.browser
                    .smoke_aircraft_observe(ctx, &mut state.scenes, &mut state.images)?;
                if state.probe.is_none() {
                    // Configuration is one-shot; probes only observe. Give the
                    // native window time to draw before requesting its callback.
                    state.probe = Some(probe);
                    state.since = Instant::now();
                    return Ok(false);
                }
                if state.since.elapsed() < Duration::from_millis(350) {
                    return Ok(false);
                }
                if !state.capture_pending {
                    // Bind the requested native capture to its exact observed
                    // camera, near/far bounds, pose, frames and canvas rectangle.
                    state.probe = Some(probe);
                    crate::screen_capture::request(ctx);
                    state.capture_pending = true;
                    return Ok(false);
                }
                let Some(image) = crate::screen_capture::take(ctx) else {
                    return Ok(false);
                };
                let requested = state
                    .probe
                    .as_ref()
                    .context("Missing requested camera state")?;
                ensure!(
                    requested["framing"]["capture_state"] == probe["framing"]["capture_state"],
                    "Aircraft camera/pose/canvas changed while native capture was pending"
                );
                if framing_stage == "animation-first" {
                    state.animation_camera =
                        Some(probe["framing"]["capture_state"]["camera"].clone());
                } else if framing_stage == "animation-other" {
                    let first = state
                        .animation_camera
                        .as_ref()
                        .context("Missing first animation capture")?;
                    ensure!(
                        *first == probe["framing"]["capture_state"]["camera"],
                        "Aircraft camera or VP changed across animation frames"
                    );
                    state.report["animation_camera"] = json!({"stable":true,
                        "pose_changed":probe["framing"]["animation_pose_changed"],
                        "matrix_delta":probe["framing"]["animation_matrix_delta_from_frame_zero"],
                        "comparison":"Exact camera parameters and VP across frame zero and an interior ART clip frame; no camera reset between them. Pose change recorded independently, since loop endpoints can be identical."});
                }
                let name = if state.phase == 2 {
                    "aircraft-vxl".to_owned()
                } else if !state.framing || state.glb_stage == 0 {
                    "aircraft-glb".to_owned()
                } else {
                    format!("aircraft-glb-{framing_stage}")
                };
                let rgba: Vec<_> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
                image::save_buffer(
                    output.join(format!("{name}-window.png")),
                    &rgba,
                    image.resolution()[0] as u32,
                    image.resolution()[1] as u32,
                    image::ColorType::Rgba8,
                )?;
                let gpu = if state.context
                    && framing_stage != "legacy"
                    && !framing_stage.ends_with("studio")
                {
                    self.browser
                        .smoke_native_context_window(ctx, &image, &output, framing_stage)?
                } else {
                    self.browser
                        .smoke_aircraft_window(ctx, &image, &output, &name)?
                };
                let evidence = json!({"stage":framing_stage,"selection":state.selected,"probe":probe,"gpu_window":gpu,"window":format!("{name}-window.png"),"manual_review":"pending"});
                state.report["stages"]
                    .as_array_mut()
                    .context("Invalid aircraft report")?
                    .push(evidence);
                state.probe = None;
                state.capture_pending = false;
                state.configured = false;
                if state.phase == 2 {
                    let glb = if state.placement {
                        self.browser.smoke_aircraft_choose_placement()?
                    } else if state.framing {
                        self.browser.smoke_aircraft_choose_framing()?
                    } else {
                        self.browser.smoke_aircraft_choose(true)?
                    };
                    if let Some(glb) = glb {
                        state.selected = glb;
                        state.phase = 4;
                    } else {
                        ensure!(
                            !state.framing,
                            "Framing requires NoShadow GLB; placement requires shadow-enabled GLB with a real map record; no Catalog fixture is generated"
                        );
                        state.report["glb"] = json!({"status":"not-present","scope":"No eligible GLB AircraftType in this published Catalog; no generated replacement fixture"});
                        self.browser.smoke_open("gi.shp", 0);
                        state.phase = 5;
                    }
                } else if state.framing && state.glb_stage + 1 < state.glb_stages().len() {
                    state.glb_stage += 1;
                } else {
                    if state.framing && state.animation_camera.is_none() {
                        state.report["animation_camera"] = json!({"status":"not-applicable",
                            "reason":if state.placement { "Placement stages do not exercise animation stability" } else { "No visible ART clip with at least two frames; no stability claim" }});
                    }
                    state.report["glb"] = json!({"status":"captured-existing-catalog-model","retail_asserted":false,
                            "framing_checked":state.framing,"no_shadow_required":state.framing && !state.placement});
                    self.browser.smoke_open("gi.shp", 0);
                    state.phase = 5;
                }
                state.since = Instant::now();
                state.checkpoint(&output)?;
            }
            5 => {
                let cleanup = self.browser.smoke_aircraft_observe(
                    ctx,
                    &mut state.scenes,
                    &mut state.images,
                )?;
                if cleanup["final_restored_and_drained"] != true {
                    return Ok(false);
                }
                let Some(gi) = self.browser.smoke_probe()? else {
                    return Ok(false);
                };
                ensure!(
                    gi["name"]
                        .as_str()
                        .is_some_and(|n| n.eq_ignore_ascii_case("gi.shp")),
                    "Aircraft smoke failed to restore GI"
                );
                if !state.capture_pending {
                    crate::screen_capture::request(ctx);
                    state.capture_pending = true;
                    return Ok(false);
                }
                let Some(image) = crate::screen_capture::take(ctx) else {
                    return Ok(false);
                };
                let rgba: Vec<_> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
                image::save_buffer(
                    output.join("aircraft-restored-gi-window.png"),
                    &rgba,
                    image.resolution()[0] as u32,
                    image.resolution()[1] as u32,
                    image::ColorType::Rgba8,
                )?;
                state.report["restore"] = json!({"probe":gi,"cleanup":cleanup,"window":"aircraft-restored-gi-window.png"});
                state.report["passed"] = true.into();
                state.checkpoint(&output)?;
                return Ok(true);
            }
            phase => anyhow::bail!("Unknown aircraft smoke phase {phase}"),
        }
        Ok(false)
    }
}
