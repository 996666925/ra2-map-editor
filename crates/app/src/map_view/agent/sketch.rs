//! Stage local resources privately, validate them through the real theater loader,
//! then publish all terrain changes in a single editor history entry.
use super::*;
use ra2_map_assets::{
    assets::Install,
    map_resources::{MapResources, ResourcePath},
};
use ra2_map_document::document::{
    Cell, MapDocument, Target as DocTarget, TerrainValue, Value as DocValue,
};
use ra2_map_editing::editing::SketchGround;
use std::collections::{BTreeMap, BTreeSet};
use vera20k_core::map::theater::TileKey;
mod blend;
mod cliff;
#[cfg(test)]
mod tests;
mod tile;
use blend::{Cover, Variant};

#[derive(serde::Deserialize)]
struct Material {
    region_id: String,
    source: PathBuf,
    cliff_source: Option<PathBuf>,
    land_type: Option<String>,
    repeat: Option<u16>,
}
impl Material {
    fn terrain(&self, water: bool) -> Result<u8> {
        ensure!(
            (1..=8).contains(&self.repeat.unwrap_or(2)),
            "Invalid texture period"
        );
        let terrain = match self.land_type.as_deref() {
            None if water => 9,
            None | Some("clear") => 0,
            Some("rock") => 7,
            Some("water") => 9,
            Some("beach") => 10,
            Some("road") => 11,
            Some("rough") => 14,
            _ => anyhow::bail!("Invalid land_type"),
        };
        ensure!(
            (terrain == 9) == water,
            "land_type conflicts with sketch surface for {}. Omit land_type to inherit the sketch setting",
            self.region_id
        );
        Ok(terrain)
    }
}

pub(super) struct Job {
    call: Call,
    generation: u64,
    directory: PathBuf,
    map: PathBuf,
    original: Option<MapResources>,
    receiver: mpsc::Receiver<Result<Prepared>>,
}
struct Prepared {
    resources: Option<(tempfile::TempDir, MapResources)>,
    edits: BTreeMap<Cell, TerrainValue>,
    overlays: BTreeMap<Cell, (u16, u8)>,
    report: Value,
}
fn ready(view: &mut MapView, expected: &str) -> Result<()> {
    ensure!(
        !view.loading
            && !view.sprite_library_pending
            && !view.editor.gesture_active()
            && !view.editor.refresh
            && !view.editor.saving
            && !view.editing_blocked()
            && view.editor.check_property_draft(),
        "Finish the active edit or wait for map loading"
    );
    let scene = view.scene.as_ref().context("Open an editable map first")?;
    ensure!(
        view.editor.sketch_revision(scene).as_deref() == Some(expected),
        "Sketch, map or assets changed. Read query_map(kind='sketch') again"
    );
    Ok(())
}
impl AgentUi {
    pub(super) fn apply_sketch(
        &mut self,
        call: &Call,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        ensure!(
            self.sketch_job.is_none(),
            "A terrain import is already running"
        );
        let expected = call.arguments["sketch_id"]
            .as_str()
            .context("Missing sketch_id")?;
        ready(view, expected)?;
        let map = view
            .editor
            .target()
            .filter(|p| p.is_file())
            .context("Save the map to a local file before applying generated materials")?
            .clone();
        let original = MapResources::read(&map)?;
        let scene = view.scene.as_ref().context("Open a map")?.clone();
        let ground = view.editor.sketch_ground(&scene, expected)?;
        let materials: Vec<Material> = serde_json::from_value(call.arguments["materials"].clone())?;
        let provided: BTreeSet<_> = materials.iter().map(|m| &m.region_id).collect();
        ensure!(
            provided.len() == materials.len() && provided == ground.regions.values().collect(),
            "Supply exactly one material per visible Ground region"
        );
        let doc = view.editor.document().context("Missing document")?.fork();
        let directory = view.directory.clone();
        let (sender, receiver) = mpsc::channel();
        let wake = ctx.clone();
        let path = map.clone();
        let resources = original.clone();
        std::thread::Builder::new()
            .name("sketch-materials".into())
            .spawn(move || {
                let _ = sender.send(prepare(
                    &directory, &path, resources, &scene, &doc, ground, materials,
                ));
                wake.request_repaint();
            })?;
        self.sketch_job = Some(Job {
            call: call.clone(),
            generation: view.generation,
            directory: view.directory.clone(),
            map,
            original,
            receiver,
        });
        Ok(json!({"status":"preparing","request_id":call.arguments["request_id"]}))
    }
    pub(super) fn poll_sketch(&mut self, view: &mut MapView, ctx: &egui::Context) {
        let Some(job) = &self.sketch_job else { return };
        let received = match job.receiver.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(40));
                return;
            }
            Err(_) => Err(anyhow::anyhow!("Terrain importer stopped")),
        };
        let job = self.sketch_job.take().unwrap();
        let result = received
            .and_then(|prepared| {
                ensure!(self.enabled, "MCP disabled during import");
                job.commit(view, prepared)
            })
            .unwrap_or_else(|err| failure("sketch_rejected", format!("{err:#}")));
        self.record_result(&job.call, result);
    }
}

impl Job {
    fn commit(&self, view: &mut MapView, prepared: Prepared) -> Result<Value> {
        ready(
            view,
            self.call.arguments["sketch_id"]
                .as_str()
                .context("Missing sketch ID")?,
        )?;
        ensure!(
            self.generation == view.generation
                && self.directory == view.directory
                && view.editor.target() == Some(&self.map)
                && MapResources::read(&self.map)? == self.original,
            "Map or resource settings changed during terrain import"
        );
        let scene = view.scene.as_ref().context("Map closed")?;
        let Prepared {
            resources,
            edits,
            overlays,
            mut report,
        } = prepared;
        view.editor
            .edit_document(scene, tr!(terrain.sketch_mode), |doc| {
                for (at, v) in edits {
                    doc.set(DocTarget::Terrain(at), Some(DocValue::Terrain(v)))?;
                }
                for (at, (id, frame)) in overlays {
                    doc.set(DocTarget::Overlay(at), Some(DocValue::Overlay(id, frame)))?;
                }
                if let Some((_, assets)) = &resources {
                    assets.write(&self.map)?;
                }
                Ok(())
            })?;
        if let Some((root, _)) = resources {
            report["resource_directory"] = json!(root.keep());
            report["resource_sidecar"] = json!(MapResources::sidecar(&self.map));
            view.loader.invalidate_map_resources();
            view.map_resources_refresh = true;
        }
        report["undo_token"] = json!(
            view.editor
                .document()
                .and_then(|doc| doc.history_token(false))
        );
        view.editor.sketch.active = false;
        presentation::set_mode(&mut view.editor, scene, &mut view.center, false, false);
        view.editor.require_structural_refresh();
        view.editor.refresh = true;
        Ok(report)
    }
}

fn prepare(
    directory: &Path,
    map: &Path,
    original: Option<MapResources>,
    scene: &MapScene,
    doc: &MapDocument,
    ground: SketchGround,
    materials: Vec<Material>,
) -> Result<Prepared> {
    if ground.regions.is_empty() {
        return Prepared {
            resources: None,
            edits: BTreeMap::new(),
            overlays: BTreeMap::new(),
            report: json!({
                "status":"applied","ground_cells":0,"transition_cells":0,"blend_cells":0,
                "shore_cells":0,"slope_cells":0,"new_tiles":0,"new_cliff_tiles":0,"map_saved":false
            }),
        }
        .finish(doc, scene, &ground);
    }
    let surface = ground.solve(doc, scene)?;
    let walls = ground.cliff_materials(scene, &surface)?;
    let mut faces = BTreeMap::new();
    let mut textures = Vec::new();
    let mut by_region = BTreeMap::new();
    for m in &materials {
        let id = m.region_id.as_str();
        let terrain = m.terrain(ground.water_regions.contains(id))?;
        let pixels = tile::texture(&m.source, m.repeat.unwrap_or(2))
            .with_context(|| format!("Invalid texture for {id}"))?;
        if walls.contains_key(id) {
            let path = m.cliff_source.as_deref().with_context(|| format!(
                "Missing cliff_source for {id}. Generate a separate seamless front-facing cliff PNG and resubmit all materials"
            ))?;
            ensure!(
                path != m.source,
                "Provide a separate cliff_source for {id}, distinct from the ground source"
            );
            let face = tile::texture(path, m.repeat.unwrap_or(2))
                .with_context(|| format!("Invalid cliff_source for {id}"))?;
            faces.insert(id, (textures.len(), face));
        }
        by_region.insert(id, Cover::Paint(u16::try_from(textures.len())?));
        textures.push(blend::Texture { pixels, terrain });
    }
    let mut edits = BTreeMap::new();
    let mut slopes = 0;
    for (&at, cell) in &surface {
        edits.insert(at, cell.terrain);
        if cell.slope != 0 {
            slopes += 1;
        }
    }
    // Use the solved terrain for margins, including any ramps just outside the draft.
    let mut margin = BTreeMap::new();
    let mut cover = |at| {
        if surface.get(&at).is_some_and(|v| v.cliff) {
            return None;
        }
        if let Some(id) = ground.regions.get(&at) {
            return Some(by_region[id.as_str()]);
        }
        doc.check_cell(at).ok()?;
        let v = edits
            .get(&at)
            .copied()
            .unwrap_or_else(|| ra2_map_scene::terrain_tools::value(doc, scene, at));
        *margin
            .entry((v.tile, v.sub))
            .or_insert_with(|| blend::surrounding(scene, v))
    };
    let mut wall_groups = BTreeMap::new();
    for (region, pieces) in walls {
        let grouped = cliff::group(
            scene,
            &edits,
            &textures,
            pieces,
            by_region[region],
            |at, wall, level| {
                let material = cover(at)?;
                let v = edits
                    .get(&at)
                    .copied()
                    .unwrap_or_else(|| ra2_map_scene::terrain_tools::value(doc, scene, at));
                if ra2_map_scene::flatten_tools::is_cliff(scene, v) {
                    return None;
                }
                let slope = surface
                    .get(&at)
                    .map(|cell| cell.slope)
                    .or_else(|| ra2_map_scene::flatten_tools::source_slope(scene, v))?;
                // A slope one level below can still meet the cliff, but only
                // its corners on the shared edge count towards that contact.
                let reaches = ra2_map_scene::flatten_tools::RAMPS[usize::from(slope)]
                    .iter()
                    .zip([[0, 0], [1, 0], [1, 1], [0, 1]])
                    .any(|(&rise, corner)| {
                        v.level.checked_add(rise) == Some(level)
                            && (0..2)
                                .all(|i| (wall[i]..=wall[i] + 1).contains(&(at[i] + corner[i])))
                    });
                reaches.then_some(material)
            },
        );
        wall_groups.insert(region, grouped);
    }
    let cliff_count: usize = wall_groups.values().map(BTreeMap::len).sum();
    let groups = blend::group(&ground, &surface, &textures, cover, cliff_count)?;
    let count = groups.count + cliff_count;
    let grouped = groups.variants;
    let theater = &scene.source.header.theater;
    let def = vera20k_core::rules::theater::theater_def(theater).context("Unsupported theater")?;
    let mut base = Install::open_with_resources(directory, original.clone(), &|| false)?;
    base.activate_theater(theater)?;
    ensure!(
        base.revision.id() == scene.revision.id(),
        "Resources have changed. Refresh map resources and read the sketch again"
    );
    ensure!(
        scene.palette.bundled_ice_sets.is_none(),
        "Bundled ice requires a dedicated theater before extending the tile registry"
    );
    let mut resources = original.unwrap_or_default();
    let root = tempfile::Builder::new()
        .prefix("sketch-")
        .tempdir_in(map.parent().context("Missing map directory")?)?;
    let prefix = identity("sk").replace('-', "");
    let prefix = &prefix[..14];
    let ini_name = format!("{prefix}.ini");
    let key = theater.to_ascii_lowercase();
    let mut ini = if let Some((old_key, name)) = resources
        .ini
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&key))
        .map(|(k, n)| (k.clone(), n.clone()))
    {
        resources.ini.remove(&old_key);
        base.manager
            .get_ref(&name)
            .context("Could not read existing theater override")?
            .to_vec()
    } else {
        resources.incremental_ini.insert(key.clone());
        Vec::new()
    };
    resources.ini.insert(key, ini_name.clone());
    resources
        .high_priority
        .insert(0, ResourcePath::map(root.path().to_path_buf()));
    let first = base.theater.lookup.len();
    let ordinal = base.theater.lookup.bounds().len();
    let palette = base.theater.iso_palette.to_rgba_bytes();
    let mut ids = Vec::new();
    let cliff_ordinal = ordinal + grouped.len();
    for (i, (region, variants)) in grouped.into_iter().enumerate() {
        let stem = format!("{prefix}r{i}t");
        ini.extend(format!("\r\n[TileSet{:04}]\r\nSetName=Sketch {region}\r\nFileName={stem}\r\nPictureFileName={stem}\r\nTilesInSet={}\r\nMorphable=yes\r\n",ordinal+i,variants.len()).as_bytes());
        for (n, (variant, cells)) in variants.into_iter().enumerate() {
            let name = format!("{stem}{:02}", n + 1);
            tile::write(
                root.path(),
                &name,
                def.extension,
                &palette,
                &textures,
                variant,
            )?;
            ids.push((name, variant, cells));
        }
    }
    let mut wall_ids = Vec::new();
    for (i, (region, variants)) in wall_groups.into_iter().enumerate() {
        let stem = format!("{prefix}c{i}t");
        let sources = variants
            .keys()
            .map(|(source, _)| source.to_string())
            .collect::<Vec<_>>()
            .join(",");
        ini.extend(format!("\r\n[TileSet{:04}]\r\nSetName=Sketch Cliffs {region}\r\nFileName={stem}\r\nPictureFileName={stem}\r\nTilesInSet={}\r\nMorphable=no\r\nSketchCliffSources={sources}\r\n",cliff_ordinal+i,variants.len()).as_bytes());
        let (index, face) = &faces[region];
        for (n, ((source, foot), cells)) in variants.into_iter().enumerate() {
            let name = format!("{stem}{:02}", n + 1);
            let file = base
                .theater
                .lookup
                .filename(i32::from(source))
                .context("Missing native cliff file")?;
            let geometry = base
                .manager
                .get_ref(file)
                .context("Missing native cliff geometry")?;
            let orientation = ra2_map_scene::coastal_cliffs::piece(scene, source)
                .context("Unsupported cliff orientation")?;
            let (tmp, picture) = cliff::encode(
                geometry,
                &palette,
                &textures[*index].pixels,
                face,
                orientation,
                &foot,
                &textures,
            )
            .with_context(|| format!("Cannot generate cliff {file} for {region}"))?;
            std::fs::write(root.path().join(format!("{name}.{}", def.extension)), tmp)?;
            std::fs::write(root.path().join(format!("{name}.png")), picture)?;
            wall_ids.push((name, source, cells));
        }
    }
    std::fs::write(root.path().join(ini_name), ini)?;
    let mut next =
        base.reconfigure_map_resources_reusing_base_revision(Some(resources.clone()), &|| false)?;
    next.activate_theater(theater)?;
    let lookup = &next.theater.lookup;
    ensure!(
        lookup.len() == first + count
            && (0..first as i32).all(|i| base.theater.lookup.filename(i) == lookup.filename(i))
            && scene
                .catalog
                .raw_tiles
                .iter()
                .all(|(id, raw)| next.catalog.raw_tiles.get(id) == Some(raw)),
        "Extending the theater would change existing tile IDs"
    );
    let palette = next.terrain_palette();
    for (index, (name, variant, cells)) in ids.into_iter().enumerate() {
        let id = u16::try_from(first + index)?;
        let raw = *next
            .catalog
            .raw_tiles
            .get(&id)
            .context("Generated tile cannot be stored")?;
        let meta = palette
            .templates
            .get(&(id, 0))
            .and_then(|t| t.cells.first())
            .and_then(|v| *v)
            .with_context(|| format!("Missing generated tile {name}"))?;
        ensure!(
            lookup.filename(i32::from(id)) == Some(format!("{name}.{}", def.extension).as_str())
                && palette.raw_ids.get(&raw) == Some(&id)
                && palette
                    .images
                    .get(&TileKey {
                        tile_id: id,
                        sub_tile: 0,
                        variant: 0
                    })
                    .is_some_and(|image| image.indices.is_empty())
                && meta.slope == variant.slope
                && meta.terrain == variant.terrain,
            "Generated tile failed verification: {name}"
        );
        for at in cells {
            let v = edits.get_mut(&at).unwrap();
            v.tile = raw;
            v.sub = 0;
        }
    }
    for (index, (name, source, cells)) in wall_ids.into_iter().enumerate() {
        let id = u16::try_from(first + groups.count + index)?;
        let raw = *next
            .catalog
            .raw_tiles
            .get(&id)
            .context("Generated cliff cannot be stored")?;
        ensure!(
            lookup.filename(i32::from(id)) == Some(format!("{name}.{}", def.extension).as_str())
                && palette.raw_ids.get(&raw) == Some(&id)
                && palette.sketch_cliffs.get(&id) == Some(&source)
                && palette.templates[&(source, 0)]
                    .cells
                    .iter()
                    .enumerate()
                    .all(|(sub, cell)| {
                        let key = TileKey {
                            tile_id: id,
                            sub_tile: sub as u8,
                            variant: 0,
                        };
                        cell.is_none()
                            || palette
                                .images
                                .get(&key)
                                .is_some_and(|img| img.indices.is_empty())
                                && palette.depths.get(&key)
                                    == palette.depths.get(&TileKey {
                                        tile_id: source,
                                        ..key
                                    })
                    }),
            "Generated cliff failed geometry or picture verification: {name}"
        );
        for at in cells {
            edits.get_mut(&at).context("Missing cliff cell")?.tile = raw;
        }
    }
    let mut staged = scene.clone();
    staged.palette = palette;
    staged.catalog = next.catalog.clone();
    let report = json!({
        "status":"applied","ground_cells":ground.regions.len(),
        "transition_cells":edits.len()-ground.regions.len(),
        "blend_cells":groups.blended,"shore_cells":groups.shore,
        "slope_cells":slopes,
        "new_tiles":count,"new_cliff_tiles":cliff_count,"map_saved":false
    });
    Prepared {
        resources: Some((root, resources)),
        edits,
        overlays: BTreeMap::new(),
        report,
    }
    .finish(doc, &staged, &ground)
}

impl Prepared {
    fn finish(
        mut self,
        doc: &MapDocument,
        scene: &MapScene,
        ground: &SketchGround,
    ) -> Result<Self> {
        let mut heads = 0;
        let mut spans = BTreeSet::new();
        if !ground.bridges.is_empty() {
            // Bridge landing checks must see the newly registered TMP land types,
            // the final terrain heights and every previously accepted span.
            let mut scratch = doc.fork();
            for (&at, &v) in &self.edits {
                scratch.set(DocTarget::Terrain(at), Some(DocValue::Terrain(v)))?;
            }
            let mut blocked = BTreeSet::new();
            for r in scene
                .included_records()
                .filter(|r| r.section != "Waypoints")
            {
                blocked.extend(ra2_map_scene::placement::footprint(scene, r)?);
            }
            for &(start, end, kind) in &ground.bridges {
                let (plan, footprint) = ra2_map_scene::bridge_tools::plan_with_footprint(
                    &scratch, scene, start, end, kind,
                )
                .with_context(|| format!("Bridge {kind:?} {start:?} -> {end:?}"))?;
                for at in footprint {
                    ensure!(
                        blocked.insert(at),
                        "Bridge {start:?} -> {end:?} overlaps another span or included object at {at:?}"
                    );
                    spans.insert(at);
                    let old = doc.overlay(at);
                    ensure!(
                        old.0 == vera20k_core::rules::overlay_types::NO_OVERLAY_ID
                            || plan.overlays.get(&at) == Some(&old),
                        "Existing overlay at {at:?} conflicts with bridge {start:?} -> {end:?}"
                    );
                }
                plan.apply(&mut scratch)?;
                heads += plan.edits.len();
                self.edits.extend(plan.edits);
                self.overlays.extend(plan.overlays);
            }
        }
        let waypoints = ground.check_mission(doc, scene, |at| {
            self.edits.contains_key(at) || spans.contains(at)
        })?;
        ensure!(
            self.resources.is_some()
                || self
                    .overlays
                    .iter()
                    .any(|(&at, &overlay)| doc.overlay(at) != overlay)
                || self
                    .edits
                    .iter()
                    .any(|(&at, &value)| doc.terrain(at) != Some(value)),
            "The requested bridges are already present. No changes were made"
        );
        // Outside the painted ground the solver only creates dry ramps. Bridge
        // footprints include the banks, heads and the full width of the deck.
        let mut preserved: Vec<_> = waypoints
            .into_iter()
            .map(|(at, index)| {
                let bridge_area = spans.contains(&at);
                let water = !bridge_area
                    && self
                        .edits
                        .get(&at)
                        .is_some_and(|&v| !ra2_map_scene::flatten_tools::is_cliff(scene, v))
                    && ground
                        .regions
                        .get(&at)
                        .is_some_and(|id| ground.water_regions.contains(id));
                json!({"cell":at,"index":index,"water":water,"bridge_area":bridge_area})
            })
            .collect();
        // A high bridge may replace part of a wall with a bridgehead.
        self.report["cliff_cells"] = json!(
            self.edits
                .values()
                .filter(|&&v| ra2_map_scene::flatten_tools::is_cliff(scene, v))
                .count()
        );
        self.report["waypoint_count"] = json!(preserved.len());
        self.report["waypoints_on_water"] =
            json!(preserved.iter().filter(|r| r["water"] == true).count());
        preserved.sort_by_key(|r| r["water"] != true);
        preserved.truncate(128);
        self.report["preserved_waypoints"] = json!(preserved);
        self.report["bridges"] = json!(ground.bridges.len());
        self.report["bridge_terrain_cells"] = json!(heads);
        self.report["bridge_overlay_cells"] = json!(self.overlays.len());
        Ok(self)
    }
}
