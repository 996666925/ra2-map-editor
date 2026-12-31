//! Native-window acceptance of a derived drone GLB and mounted ART declaration.
use super::*;
use ra2_map_assets::{
    map_resources::ResourcePath,
    preview::model3d::{ModelGroundSlope3d, ModelPart},
};
use ra2_map_render::asset_preview3d::Style3d;
use ra2_map_scene::preview_camera::OrbitCamera;
use serde_json::{Value, json};
use std::{io::Read, path::Path};

pub(super) const REAL_DRONE: &str =
    "D:/Projects/cesium/digitalFarm/public/static/model/drone/drone1.glb";
const ART_MODEL: &str = "art-drone.glb";
const ART_SECTION: &str = "EditorSmokeArtDrone";
const ART_SIZE: i32 = 256;
const ART_FILES: [&str; 2] = ["artmd.ini", "art.ini"];
const NODE_RENAMES: [(&str, &str); 5] = [
    ("MainBody", "body"),
    ("Wing1", "turret7"),
    ("Wing2", "barrel7"),
    ("Wing3", "turret8"),
    ("Wing4", "barrel8"),
];
const ROTOR_FRAMES: [(ModelPart, u32); 4] = [
    (ModelPart::Turret(7), 3),
    (ModelPart::Barrel(7), 5),
    (ModelPart::Turret(8), 8),
    (ModelPart::Barrel(8), 13),
];
const MAX_GLB: usize = 4 * 1024 * 1024;
const MAX_JSON: usize = 64 * 1024;

fn derive_drone(glb: &[u8]) -> Result<Vec<u8>> {
    ensure!((20..=MAX_GLB).contains(&glb.len()), "ART sample GLB size");
    let word = |i: usize| u32::from_le_bytes(glb[i..i + 4].try_into().unwrap());
    ensure!(
        &glb[..4] == b"glTF" && word(4) == 2 && word(8) as usize == glb.len(),
        "ART sample GLB header"
    );
    let json_len = word(12) as usize;
    ensure!(
        (4..=MAX_JSON).contains(&json_len)
            && json_len.is_multiple_of(4)
            && word(16) == 0x4e4f_534a
            && 20 + json_len + 8 <= glb.len(),
        "ART sample GLB JSON chunk"
    );
    let bin = 20 + json_len;
    ensure!(
        word(bin) as usize == glb.len() - bin - 8 && word(bin + 4) == 0x004e_4942,
        "ART sample GLB BIN chunk"
    );
    let mut doc: Value = serde_json::from_slice(&glb[20..bin])?;
    let nodes = doc["nodes"]
        .as_array_mut()
        .context("ART sample has no nodes")?;
    ensure!(
        nodes.len() == NODE_RENAMES.len(),
        "ART sample node count changed"
    );
    for (original, derived) in NODE_RENAMES {
        let mut matching = nodes.iter_mut().filter(|n| n["name"] == original);
        matching.next().context("ART sample node name changed")?["name"] = derived.into();
        ensure!(matching.next().is_none(), "Duplicate ART sample node name");
    }
    let mut json = serde_json::to_vec(&doc)?;
    json.resize(json.len().next_multiple_of(4), b' ');
    let total = 20 + json.len() + glb.len() - bin;
    ensure!(
        json.len() <= MAX_JSON && total <= MAX_GLB,
        "Derived ART GLB size"
    );
    let mut derived = Vec::with_capacity(total);
    derived.extend_from_slice(&glb[..8]);
    derived.extend_from_slice(&(total as u32).to_le_bytes());
    derived.extend_from_slice(&(json.len() as u32).to_le_bytes());
    derived.extend_from_slice(&glb[16..20]);
    derived.extend_from_slice(&json);
    derived.extend_from_slice(&glb[bin..]);
    Ok(derived)
}

impl Browser {
    pub(crate) fn smoke_art_mount(
        mut base: PreviewSource,
        directory: &Path,
    ) -> Result<PreviewSource> {
        let directory = directory.canonicalize()?;
        let game = base.directory.canonicalize()?;
        ensure!(
            !directory.starts_with(&game),
            "ART evidence cannot be written inside the game directory"
        );
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let fixture = directory.join(format!("art-fixture-{nonce}-{}", std::process::id()));
        std::fs::create_dir(&fixture)?;
        let overlay = fixture.join("overlay");
        std::fs::create_dir(&overlay)?;
        let mut original = Vec::new();
        std::fs::File::open(REAL_DRONE)
            .context("Missing real drone GLB for ART fixture")?
            .take(MAX_GLB as u64 + 1)
            .read_to_end(&mut original)?;
        let derived = derive_drone(&original)?;
        std::fs::write(overlay.join(ART_MODEL), &derived)?;
        let art = format!(
            "; Derived smoke fixture, not retail ART\n[{ART_SECTION}]\nModel={ART_MODEL}\nModelSize={ART_SIZE}\nModelVoxels=12,10\nTurretOffset=24,8,4\n"
        );
        for name in ART_FILES {
            std::fs::write(overlay.join(name), &art)?;
        }
        base.resources
            .get_or_insert_with(Default::default)
            .high_priority
            .insert(0, ResourcePath::map(overlay.clone()));
        base.revision.clear();
        let physical_root = ra2_map_assets::resource_view::ResourceView::open(
            &base.directory,
            base.resources.as_ref(),
            &|| false,
        )?
        .materialize(&base.theater, &|| false)?
        .canonicalize()?;
        std::fs::write(
            fixture.join("fixture.json"),
            serde_json::to_vec_pretty(&json!({
                "origin": "derived fixture using real drone geometry and animation with authored ART",
                "retail_art": false, "original_glb": REAL_DRONE, "original_bytes": original.len(),
                "derived_bytes": derived.len(), "node_renames": NODE_RENAMES,
                "bin_chunk_byte_identical": true, "overlay": overlay, "materialized_root": physical_root,
                "art_files": ART_FILES, "art_section": ART_SECTION, "model": ART_MODEL,
                "model_size": ART_SIZE, "model_voxels": [12,10]
            }))?,
        )?;
        Ok(base)
    }

    /// Stage 62 is configured once Raw has published. Stages 63–65 are
    /// configured on entry, before polling for the next rendered viewport.
    pub(crate) fn smoke_art_configure(&mut self, stage: u8) -> Result<()> {
        self.pause();
        match stage {
            62 => {
                let view = self.view3d.as_mut().context("ART Raw viewport missing")?;
                view.grid = false;
                view.axes = false;
                view.remap_enabled = false;
                view.style = Style3d::Studio;
                view.camera = OrbitCamera::default();
                view.reset_model_fit();
            }
            63 => {
                ensure!(
                    self.selection.as_ref().is_some_and(|s| s.name == ART_MODEL),
                    "ART fixture selection lost"
                );
                self.options3d.art_section = ART_SECTION.into();
                self.request_game_model();
                ensure!(
                    self.game_model_pending() && self.request_id.is_some(),
                    "ART production request was not submitted: {:?}",
                    self.error
                );
            }
            64 => {
                let view = self.view3d.as_mut().context("ART Game viewport missing")?;
                let game = view
                    .scene
                    .model
                    .as_ref()
                    .and_then(|m| m.game.as_ref())
                    .context("ART Game layout missing")?;
                let state = view
                    .game
                    .as_mut()
                    .filter(|s| s.active)
                    .context("ART Game mode inactive")?;
                ensure!(
                    state.frames.len() == game.parts.len(),
                    "ART per-part frame count mismatch"
                );
                for (part, frame) in ROTOR_FRAMES {
                    let slot = game
                        .parts
                        .iter()
                        .position(|p| p.part == part && p.clip.is_some() && frame < p.frame_count)
                        .with_context(|| format!("ART {part:?} missing authored frame {frame}"))?;
                    state.frames[slot] = Some(frame);
                }
                state.ground_enabled = true;
                state.ground_pose.body_facing = 40;
                state.ground_pose.turret_facing = 72;
                state.ground_pose.barrel_pitch = 3;
                state.ground_pose.three_axis_offset = true;
                // Preserve the rest framing so camera changes cannot explain motion.
                view.auto_fit = false;
            }
            65 => {
                self.set_game_model_mode(false);
                let view = self
                    .view3d
                    .as_mut()
                    .context("ART restored Raw viewport missing")?;
                view.camera = OrbitCamera::default();
                view.reset_model_fit();
            }
            _ => anyhow::bail!("Unknown ART configure stage {stage}"),
        }
        Ok(())
    }

    pub(crate) fn smoke_art_probe(&mut self, stage: u8) -> Result<Option<Value>> {
        ensure!(
            (62..=65).contains(&stage),
            "Unknown ART probe stage {stage}"
        );
        if let Some(error) = &self.error {
            anyhow::bail!("ART request failed: {error}");
        }
        if let Some(error) = self
            .renderer3d
            .as_ref()
            .context("ART GPU renderer missing")?
            .last_error()
        {
            anyhow::bail!("ART GPU failed: {error}");
        }
        if self.request_id.is_some() || self.game_model_pending() {
            return Ok(None);
        }
        let Some(view) = self.view3d.as_mut() else {
            return Ok(None);
        };
        let Some(rect) = self.canvas_rect else {
            return Ok(None);
        };
        ensure!(
            self.displayed.is_none() && !self.native3d.enabled && !self.playing,
            "ART viewport retained stale pixels or playback"
        );
        let model = view
            .scene
            .model
            .as_ref()
            .context("ART request returned non-model scene")?;
        ensure!(
            model.name == ART_MODEL
                && model.model.nodes.len() == 5
                && !model.model.images.is_empty(),
            "ART fixture model, nodes or embedded image missing"
        );
        let active = matches!(stage, 63 | 64);
        ensure!(
            view.active_game().is_some() == active,
            "ART stage {stage} has wrong mode"
        );
        // The asynchronous ART response retains Raw style. Select Game after
        // publication and wait a repaint so the screenshot observes this style.
        if stage == 63 && view.style != Style3d::Game {
            view.style = Style3d::Game;
            view.game
                .as_mut()
                .context("ART Game pose missing")?
                .ground_enabled = true;
            return Ok(None);
        }
        if active {
            ensure!(view.style == Style3d::Game, "ART Game style was lost");
        } else {
            ensure!(
                view.style == Style3d::Studio
                    && view.model_clip.is_none()
                    && view.model_seconds == 0.
                    && view.frame == 0
                    && view.visible.iter().all(|v| *v),
                "ART Raw rest state changed"
            );
        }
        let overlay = &self
            .source
            .as_ref()
            .and_then(|s| s.resources.as_ref())
            .and_then(|r| r.high_priority.first())
            .context("ART overlay not mounted")?
            .path;
        let manifest: Value = serde_json::from_slice(&std::fs::read(
            overlay
                .parent()
                .context("ART fixture directory missing")?
                .join("fixture.json"),
        )?)?;
        let physical = Path::new(
            manifest["materialized_root"]
                .as_str()
                .context("ART materialized root missing")?,
        );
        let model_provenance = smoke_verify_materialized_loose(
            &model.source,
            &overlay.join(ART_MODEL),
            &physical.join(ART_MODEL),
        )?;
        let mut report = json!({"stage":stage, "name":model.name, "fixture":manifest,
            "model_provenance":model_provenance, "style":format!("{:?}",view.style),
            "game_active":active, "raw_instances":model.instances.len(), "rect_points":[rect.width(),rect.height()],
            "camera":{"target":view.camera.target,"eye":view.camera.position(),"distance":view.camera.distance},
            "raw_clip":view.model_clip, "raw_seconds":view.model_seconds, "warnings":model.warnings.iter().map(ToString::to_string).collect::<Vec<_>>()});
        if stage == 62 {
            ensure!(
                model.game.is_none(),
                "ART Raw baseline unexpectedly has declaration metadata"
            );
        } else if stage == 65 {
            ensure!(
                model.game.is_some() && view.game.as_ref().is_some_and(|s| !s.active),
                "ART Raw return dropped the inspected declaration"
            );
        }
        if let Some(state) = view.active_game() {
            let game = model.game.as_ref().context("ART Game metadata missing")?;
            ensure!(
                game.art_section.eq_ignore_ascii_case(ART_SECTION)
                    && game.declaration.file == ART_MODEL
                    && game.declaration.size == ART_SIZE
                    && game.declaration.voxels == Some([12, 10])
                    && game.tilt_half_sizes == [5.5, 6.0],
                "ART declaration values mismatch"
            );
            let art_name = ART_FILES
                .iter()
                .find(|name| name.eq_ignore_ascii_case(&game.art_root))
                .context("Unexpected mounted ART filename")?;
            let dep = view
                .scene
                .dependencies
                .iter()
                .find(|d| d.name.eq_ignore_ascii_case(art_name))
                .context("ART root dependency missing")?;
            report["art_provenance"] = smoke_verify_materialized_loose(
                &dep.source,
                &overlay.join(art_name),
                &physical.join(art_name),
            )?;
            ensure!(
                game.parts.len() == 5
                    && state.frames.len() == 5
                    && !game.instances.is_empty()
                    && state.visible.iter().all(|v| *v),
                "ART named-part layout mismatch"
            );
            let mut parts = Vec::with_capacity(game.parts.len());
            for (slot, part) in game.parts.iter().enumerate() {
                let frame = state.frames[slot];
                let rotor_frame = ROTOR_FRAMES
                    .iter()
                    .find(|(kind, _)| *kind == part.part)
                    .map(|(_, frame)| *frame);
                ensure!(
                    part.part == ModelPart::Body || rotor_frame.is_some(),
                    "Unexpected ART part {:?}",
                    part.part
                );
                ensure!(
                    frame == if stage == 64 { rotor_frame } else { None },
                    "Incorrect ART pose for {:?}",
                    part.part
                );
                let index = part
                    .instances
                    .clone()
                    .next()
                    .context("ART part has no geometry")?;
                let rest = model.game_instance_pose(index, None)?;
                let actual = model.game_instance_pose(index, frame)?;
                if frame.is_some() {
                    let sampled = actual
                        .pose
                        .context("ART animated pose has no core key time")?;
                    ensure!(
                        sampled.seconds > 0. && actual.local_to_voxel != rest.local_to_voxel,
                        "ART key did not change the model transform"
                    );
                }
                parts.push(json!({"part":format!("{:?}",part.part), "root_node":part.root_node,
                    "instance_count":part.instances.len(),"frame_count":part.frame_count,"frame":frame,
                    "key_seconds":actual.pose.map(|p|p.seconds), "local_to_voxel":actual.local_to_voxel}));
            }
            if stage == 64 {
                ensure!(
                    state.ground_enabled && game.turret_offset == [24, 8, 4],
                    "ART ground pose or authored offset unavailable: {:?}",
                    game.turret_offset
                );
                let pose = state.ground_pose;
                let matrices = pose.matrices(game.turret_offset, game.tilt_half_sizes)?;
                ensure!(
                    matrices.viewport[0] != matrices.viewport[1]
                        && matrices.viewport[1] != matrices.viewport[2]
                        && matrices.viewer_native[1] != matrices.viewer_native[2],
                    "Ground Body / turret / barrel did not receive separate draws"
                );
                report["ground_pose"] = json!({"body_facing":pose.body_facing,"turret_facing":pose.turret_facing,
                    "barrel_pitch_step":pose.barrel_pitch,"offset_leptons":game.turret_offset,
                    "slope":format!("{:?}",pose.slope),"tilt_half_sizes":game.tilt_half_sizes,
                    "viewport_matrices":matrices.viewport.map(|m|m.to_cols_array_2d()),
                    "native_viewers":matrices.viewer_native.map(|v|v.to_array())});
            }
            report["parts"] = parts.into();
            report["art_section"] = game.art_section.clone().into();
            report["model_size"] = game.declaration.size.into();
            report["gltf_to_voxels"] = json!(game.gltf_to_voxels);
            report["page_brightness"] = json!(game.page_brightness);
        }
        Ok(Some(report))
    }

    pub(crate) fn smoke_art_slope_sample(&mut self, step: u8) -> Result<()> {
        let state = self
            .view3d
            .as_mut()
            .and_then(|view| view.game.as_mut())
            .filter(|state| state.active && state.ground_enabled)
            .context("ART game unit pose unavailable for slope smoke")?;
        state.ground_pose.slope = match step {
            1..=3 => ModelGroundSlope3d::Transition {
                from: 1,
                to: 4,
                tick: step - 1,
            },
            4 => ModelGroundSlope3d::Stable(4),
            _ => anyhow::bail!("Unexpected ART slope sample {step}"),
        };
        Ok(())
    }

    pub(crate) fn smoke_art_slope_window(
        &self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        stage: u8,
        previous: &Path,
        directory: &Path,
    ) -> Result<Value> {
        let mut evidence = self.smoke_glb_window(ctx, image, stage, directory)?;
        let canvas = format!("{}-canvas.png", Self::smoke_stage_name(stage));
        let a = image::open(previous.join(&canvas))?.to_rgba8();
        let b = image::open(directory.join(&canvas))?.to_rgba8();
        ensure!(a.dimensions() == b.dimensions(), "Slope viewport resized");
        let (changed, mae) = smoke_glb_image_difference(&a, &b)?;
        ensure!(
            changed >= 8 && mae > 0.08,
            "ART slope sample did not change visible geometry or lighting"
        );
        evidence["comparison"] = json!({"against":"previous slope sample",
            "changed_foreground_pixels":changed,"foreground_rgb_mae":mae,
            "normalized_comparison_size":[256,256]});
        Ok(evidence)
    }

    pub(crate) fn smoke_art_window(
        &self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        stage: u8,
        directory: &Path,
    ) -> Result<Value> {
        ensure!(
            (62..=65).contains(&stage),
            "Unknown ART window stage {stage}"
        );
        let mut evidence = self.smoke_glb_window(ctx, image, stage, directory)?;
        if stage != 62 {
            let baseline = if stage == 64 { 63 } else { 62 };
            let load = |stage| -> Result<_> {
                Ok(image::open(
                    directory.join(format!("{}-canvas.png", Self::smoke_stage_name(stage))),
                )?
                .to_rgba8())
            };
            let old = load(baseline)?;
            let crop = load(stage)?;
            if stage == 64 {
                ensure!(
                    old.dimensions() == crop.dimensions(),
                    "ART pose comparison viewport resized"
                );
            }
            let (changed, mae) = smoke_glb_image_difference(&old, &crop)?;
            evidence["comparison"] = json!({"baseline_stage":baseline,"changed_foreground_pixels":changed,
                "foreground_rgb_mae":mae,"normalized_comparison_size":[256,256],"changed_rgb_tolerance":3});
            // Camera and style are fixed across 63–64. Node keyframes and the
            // ground mounts both change. The Raw round-trip
            // comparison is diagnostic, since panel reflow can resize the crop.
            if stage == 64 {
                ensure!(
                    changed >= 8 && mae > 0.08,
                    "ART GPU pose change absent: changed={changed}, MAE={mae}"
                );
                evidence["comparison"]["pixel_change_verified"] = true.into();
            }
        }
        Ok(evidence)
    }
}
