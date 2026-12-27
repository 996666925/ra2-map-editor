//! A read-only, flat isometric color mask. Never sample the viewport, reference or map art.
use super::*;
use base64::Engine;
use image::{ImageEncoder, Rgba, RgbaImage, codecs::png::PngEncoder};
use palette::Elevation;
use ra2_map_scene::flatten_tools::{self, RAMPS, source_slope};
use serde_json::{Value as Json, json};

impl Kind {
    // The first four presets may have entirely different meanings after renaming.
    // Never send their original terrain names as instructions.
    pub(super) fn region_id(self) -> String {
        match self {
            Self::Water => "g1".into(),
            Self::Land => "g2".into(),
            Self::Plateau => "g3".into(),
            Self::Height(h) => format!("g4-{h}"),
            Self::Custom(id) => format!("custom-{id}"),
            Self::Bridge(b) => match b {
                BridgeKind::LowConcrete => "bridge-low-concrete",
                BridgeKind::LowWood => "bridge-low-wood",
                BridgeKind::HighConcrete => "bridge-high-concrete",
                BridgeKind::HighWood => "bridge-high-wood",
            }
            .into(),
            Self::Paved => "road1".into(),
            Self::Dirt => "road2".into(),
            Self::Ore => "resource1".into(),
            Self::Gems => "resource2".into(),
            Self::Base => "note1".into(),
            Self::Forbidden => "note2".into(),
        }
    }
}

// Coordinates in half-tile units. Each pixel belongs to at most one diamond.
fn iso([x, y]: Cell) -> [i32; 2] {
    [i32::from(x) - i32::from(y), i32::from(x) + i32::from(y)]
}
struct Projection {
    min: [i32; 2],
    scale: u32,
    size: [u32; 2],
}
impl Projection {
    fn new(scene: &MapScene) -> Result<Self> {
        ensure!(!scene.cells.is_empty(), "No map geometry");
        let mut min = [i32::MAX; 2];
        let mut max = [i32::MIN; 2];
        for cell in &scene.cells {
            let xy = iso([cell.rx, cell.ry]);
            for i in 0..2 {
                min[i] = min[i].min(xy[i]);
                max[i] = max[i].max(xy[i]);
            }
        }
        let w = 2 * (max[0] - min[0] + 2) as u32;
        let h = (max[1] - min[1] + 2) as u32;
        let scale = (1536 / w.max(h)).clamp(1, 8);
        Ok(Self {
            min,
            scale,
            size: [w * scale, h * scale],
        })
    }
    fn paint(&self, img: &mut RgbaImage, at: Cell, color: Color32) -> Result<()> {
        let [x, y] = iso(at);
        let s = self.scale;
        ensure!(
            x >= self.min[0]
                && y >= self.min[1]
                && (x - self.min[0] + 2) as u32 * 2 * s <= self.size[0]
                && (y - self.min[1] + 2) as u32 * s <= self.size[1],
            "Sketch outside current map dimensions. Restore the original map size before reading."
        );
        let cx = (x - self.min[0] + 1) as u32 * 2 * s;
        let top = (y - self.min[1]) as u32 * s;
        for dy in 0..2 * s {
            let half = 2 * dy.min(2 * s - 1 - dy) + 1;
            for px in cx - half..cx + half {
                img.put_pixel(px, top + dy, Rgba(color.to_array()));
            }
        }
        Ok(())
    }
}

pub struct SketchGround {
    pub regions: BTreeMap<Cell, String>,
    pub water_regions: BTreeSet<String>,
    pub bridges: Vec<(Cell, Cell, BridgeKind)>,
    goals: BTreeMap<Cell, (u8, bool)>,
}
impl SketchGround {
    /// A whole stamp, including its low cells, receives one material. Search
    /// around its footprint for the upper bank first. For a lone painted pit
    /// or an outer terrace the nearest painted region supplies the wall.
    pub fn cliff_materials(
        &self,
        scene: &MapScene,
        surface: &BTreeMap<Cell, flatten_tools::RegionCell>,
    ) -> Result<BTreeMap<&str, BTreeMap<u16, Vec<Cell>>>> {
        let mut stamps = BTreeMap::<_, Vec<Cell>>::new();
        for (&at, cell) in surface.iter().filter(|(_, c)| c.cliff) {
            let v = cell.terrain;
            let id = scene.palette.raw_ids[&v.tile];
            let source = scene.palette.sketch_cliffs.get(&id).copied().unwrap_or(id);
            let t = &scene.palette.templates[&(source, 0)];
            let sub = u16::from(v.sub);
            let origin = [
                at[0].checked_sub(sub % t.width).context("Bad cliff x")?,
                at[1].checked_sub(sub / t.width).context("Bad cliff y")?,
            ];
            let meta = t
                .cells
                .get(usize::from(sub))
                .and_then(|m| *m)
                .context("Bad cliff subtile")?;
            let base = v
                .level
                .checked_sub(meta.height)
                .context("Bad cliff level")?;
            stamps.entry((source, origin, base)).or_default().push(at);
        }
        let mut groups = BTreeMap::<&str, BTreeMap<u16, Vec<Cell>>>::new();
        for ((source, _, base), cells) in stamps {
            let mut seen: BTreeSet<_> = cells.iter().copied().collect();
            let mut front = cells.clone();
            let mut best = None;
            for distance in 0.. {
                let mut next = Vec::new();
                for at in front {
                    if let Some(region) = self.regions.get(&at) {
                        let key = (
                            self.water_regions.contains(region),
                            self.goals[&at].0 <= base,
                            distance,
                            region.as_str(),
                        );
                        best = Some(best.map_or(key, |old| key.min(old)));
                    }
                    for n in terrain_tools::neighbors(at) {
                        // A convex corner may place the entire stamp on the
                        // low side, separated from the upper bank by a gap.
                        if (distance < 3 || surface.contains_key(&n)) && seen.insert(n) {
                            next.push(n);
                        }
                    }
                }
                if next.is_empty()
                    || matches!(best, Some((false, false, _, _)))
                    || (distance >= 3 && best.is_some())
                {
                    break;
                }
                front = next;
            }
            let region = best.context("No painted region bordering cliff")?.3;
            groups
                .entry(region)
                .or_default()
                .entry(source)
                .or_default()
                .extend(cells);
        }
        Ok(groups)
    }

    // This importer writes only terrain and bridge overlays. A waypoint is an
    // independent coordinate record, never a reason to change mission policy.
    pub fn check_mission(
        &self,
        doc: &MapDocument,
        scene: &MapScene,
        touched: impl Fn(&Cell) -> bool,
    ) -> Result<Vec<(Cell, String)>> {
        let mut preserved = Vec::new();
        for (at, reasons) in crate::agent::inspection_protection(doc, scene) {
            if !touched(&at) {
                continue;
            }
            for reason in reasons {
                ensure!(
                    reason["code"] == "mission_waypoint",
                    "Mission-protected cell at {at:?} ({}). Keep the tag and adjust the sketch",
                    reason["code"]
                );
                preserved.push((
                    at,
                    reason["waypoint"]
                        .as_str()
                        .context("Missing waypoint index")?
                        .to_owned(),
                ));
            }
        }
        Ok(preserved)
    }
    pub fn solve(
        &self,
        doc: &MapDocument,
        scene: &MapScene,
    ) -> Result<BTreeMap<Cell, flatten_tools::RegionCell>> {
        if self.goals.is_empty() {
            return Ok(BTreeMap::new());
        }
        // A repeated draft can repaint the water below its own intact low
        // bridge. Remove only exact matches in a private height-solver copy.
        // The final bridge plan is always checked against the original overlays.
        let mut scratch = None;
        for &(a, b, kind) in &self.bridges {
            if kind.high() || doc.overlay(a).0 == NO_OVERLAY_ID {
                continue;
            }
            if let Ok(span) = ra2_map_scene::bridge_tools::plan(doc, scene, a, b, kind)
                && span.edits.is_empty()
                && span
                    .overlays
                    .iter()
                    .all(|(&at, &overlay)| doc.overlay(at) == overlay)
            {
                let bare = scratch.get_or_insert_with(|| doc.fork());
                for &at in span.overlays.keys() {
                    bare.set(Target::Overlay(at), Some(Value::Overlay(NO_OVERLAY_ID, 0)))?;
                }
            }
        }
        let water = self
            .regions
            .iter()
            .filter_map(|(&at, id)| self.water_regions.contains(id).then_some(at))
            .collect();
        let plan = flatten_tools::sketch_surface(
            scratch.as_ref().unwrap_or(doc),
            scene,
            &self.goals,
            &water,
        )?;
        ensure!(
            self.regions.keys().any(|at| !plan[at].cliff),
            "Cliffs occupy every painted cell. Widen the region to leave a usable surface"
        );
        for (at, cell) in &plan {
            if cell.cliff {
                continue;
            }
            let Some(id) = self.regions.get(at) else {
                // Generated water is morphable for subsequent sketch edits. An
                // automatic ramp outside the draft must never drain it.
                let old = terrain_tools::value(doc, scene, *at);
                let meta = scene
                    .palette
                    .raw_ids
                    .get(&old.tile)
                    .and_then(|tile| scene.palette.templates.get(&(*tile, 0)))
                    .and_then(|template| template.cells.get(old.sub as usize))
                    .and_then(Option::as_ref);
                ensure!(
                    meta.is_none_or(|m| m.terrain != 9),
                    "A transition would change water outside the sketch at {at:?}. Leave space for a bank"
                );
                continue;
            };
            ensure!(
                !self.water_regions.contains(id) || cell.slope == 0,
                "Water region {id} requires flat ground at {at:?}. Set a fixed water level and leave a level bank before a slope"
            );
        }
        self.check_mission(doc, scene, |at| plan.contains_key(at))?;
        Ok(plan)
    }
}
impl SketchState {
    pub(crate) fn target_height(&self, at: Cell, original: u8) -> Option<i16> {
        if !self.visible[Layer::Ground as usize] {
            return None;
        }
        let kind = *self.draft.paint.get(&(Layer::Ground, at))?;
        Some(self.draft.palette.elevation(kind).target(original))
    }
    fn bridges(&self) -> impl Iterator<Item = (Cell, Cell, BridgeKind)> + '_ {
        self.draft
            .roads
            .iter()
            .filter(|_| self.visible[Layer::Roads as usize])
            .filter_map(|r| {
                if let Kind::Bridge(kind) = r.kind {
                    Some((r.start, r.end, kind))
                } else {
                    None
                }
            })
    }
    fn ground_marks(&self) -> impl Iterator<Item = (Cell, Kind)> + '_ {
        self.draft
            .paint
            .range((Layer::Ground, [0; 2])..=(Layer::Ground, [u16::MAX; 2]))
            .filter(|_| self.visible[Layer::Ground as usize])
            .map(|(&(_, at), &kind)| (at, kind))
    }
}
impl Editor {
    pub fn sketch_revision(&self, scene: &MapScene) -> Option<String> {
        use std::hash::{Hash, Hasher};
        let mut hash = std::hash::DefaultHasher::new();
        scene.revision.id().hash(&mut hash);
        self.target().hash(&mut hash);
        Some(format!("{}-{:x}", self.sketch_id()?, hash.finish()))
    }
    pub fn sketch_ground(&self, scene: &MapScene, expected: &str) -> Result<SketchGround> {
        ensure!(
            !self.sketch.customizing()
                && !self.gesture_active()
                && self.sketch_revision(scene).as_deref() == Some(expected),
            "Sketch or map changed. Read the sketch again"
        );
        let doc = self.document().context("No document")?;
        let mut regions = BTreeMap::new();
        let mut goals = BTreeMap::new();
        let mut water_regions = BTreeSet::new();
        for (at, kind) in self.sketch.ground_marks() {
            let z = self.sketch.draft.palette.elevation(kind);
            let level = z.target(terrain_tools::value(doc, scene, at).level);
            ensure!(
                (0..=127).contains(&level),
                "Invalid target level {level} at {at:?}"
            );
            goals.insert(at, (level as u8, !matches!(z, Elevation::Fixed(_))));
            if self.sketch.draft.palette.surface(kind) == palette::Surface::Water {
                water_regions.insert(kind.region_id());
            }
            regions.insert(at, kind.region_id());
        }
        let bridges: Vec<_> = self.sketch.bridges().collect();
        ensure!(
            !goals.is_empty() || !bridges.is_empty(),
            "No visible ground regions or bridges"
        );
        Ok(SketchGround {
            regions,
            water_regions,
            bridges,
            goals,
        })
    }

    pub fn sketch_id(&self) -> Option<String> {
        let doc = self.document()?;
        let mask = self
            .sketch
            .visible
            .iter()
            .fold(0u8, |m, &b| (m << 1) | u8::from(b));
        Some(format!(
            "{}-{}-{}-{mask}",
            doc.id,
            doc.edit_revision(),
            self.sketch.current_id
        ))
    }

    pub fn sketch_snapshot(
        &self,
        scene: &MapScene,
        region_id: Option<&str>,
        expected: Option<&str>,
    ) -> Result<Json> {
        let sketch_id = self
            .sketch_revision(scene)
            .context("Open an editable map first")?;
        let sketch = &self.sketch;
        ensure!(
            !sketch.drawing() && !sketch.customizing(),
            "Finish the sketch stroke or region dialog first"
        );
        ensure!(
            expected.is_none_or(|id| id == sketch_id),
            "Sketch changed. Read query_map(kind='sketch') again"
        );
        ensure!(
            sketch.has_visible_marks(),
            "No visible sketch marks. Draw or enable a sketch layer first"
        );
        let palette = &sketch.draft.palette;
        let projection = Projection::new(scene)?;
        let [w, h] = projection.size;
        let mut img = RgbaImage::new(w, h);
        let mut entries = BTreeMap::<Kind, (Cell, Cell, usize)>::new();
        let mut top = HashMap::new();
        let mut colors = BTreeMap::<[u8; 4], usize>::new();
        let selected = region_id
            .map(|id| {
                palette
                    .choices(sketch.level)
                    .chain((0..=terrain_tools::MAX_TERRAIN_LEVEL).map(Kind::Height))
                    .find(|k| k.region_id() == id)
                    .context("Unknown sketch region_id")
            })
            .transpose()?;
        let mut mark = |at: Cell, kind: Kind, first: bool| {
            if selected.is_some_and(|k| k != kind) {
                return;
            }
            top.insert(at, kind);
            if !first {
                return;
            }
            let (lo, hi, count) = entries.entry(kind).or_insert((at, at, 0));
            for i in 0..2 {
                lo[i] = lo[i].min(at[i]);
                hi[i] = hi[i].max(at[i]);
            }
            *count += 1;
        };
        for layer in Layer::ALL
            .into_iter()
            .filter(|l| sketch.visible[*l as usize])
        {
            if layer == Layer::Roads {
                // Keep crossing road types available to isolated reads.
                let mut seen = BTreeSet::new();
                for r in &sketch.draft.roads {
                    for at in cell_line(r.start, r.end) {
                        mark(at, r.kind, seen.insert((at, r.kind)));
                    }
                }
            } else {
                for (&(_, at), &kind) in sketch
                    .draft
                    .paint
                    .range((layer, [0; 2])..=(layer, [u16::MAX; 2]))
                {
                    mark(at, kind, true);
                }
            }
        }
        ensure!(!entries.is_empty(), "No visible marks for this region_id");
        let mut exposed = BTreeMap::<Kind, usize>::new();
        for (at, kind) in top {
            projection.paint(&mut img, at, palette.color(kind))?;
            *exposed.entry(kind).or_default() += 1;
        }
        for &kind in entries.keys() {
            *colors.entry(palette.color(kind).to_array()).or_default() += 1;
        }
        let doc = self.document().context("No document")?;
        let mut ranges = BTreeMap::new();
        let mut samples = Vec::new();
        for (at, k) in sketch
            .ground_marks()
            .filter(|(_, k)| entries.contains_key(k))
        {
            let v = terrain_tools::value(doc, scene, at);
            let target = palette.elevation(k).target(v.level);
            let slope = source_slope(scene, v);
            let (min, max, low, high, slopes) = ranges.entry(k).or_insert((
                v.level,
                v.level,
                target,
                target,
                BTreeMap::<u8, usize>::new(),
            ));
            *min = (*min).min(v.level);
            *max = (*max).max(v.level);
            *low = (*low).min(target);
            *high = (*high).max(target);
            *slopes.entry(slope.unwrap_or(255)).or_default() += 1;
            if selected.is_some() && samples.len() < 512 {
                samples.push(json!([
                    at,
                    v.level,
                    target,
                    slope,
                    slope.map(|s| RAMPS[s as usize].map(|d| u16::from(v.level) + u16::from(d)))
                ]));
            }
        }
        let legend: Vec<_> = entries
            .into_iter()
            .map(|(kind, (lo, hi, count))| {
                let [r, g, b, a] = palette.color(kind).to_array();
                let mut item = json!({
                    "region_id":kind.region_id(),"layer":kind.layer(),
                    "name":palette.name(kind),"description":palette.detail(kind),
                    "color":format!("#{r:02X}{g:02X}{b:02X}"),
                    "shared_color":colors[&[r,g,b,a]]>1,
                    "cells":count,"occluded_cells":count-exposed.get(&kind).copied().unwrap_or(0),
                    "cell_bounds":[lo,hi]
                });
                if let Kind::Bridge(bridge) = kind {
                    item["surface"] = json!("bridge");
                    item["bridge_kind"] = json!(bridge);
                }
                if let Some((min, max, low, high, slopes)) = ranges.get(&kind) {
                    item["surface"] = json!(palette.surface(kind));
                    item["height"] = json!(palette.elevation(kind));
                    item["source_levels"] = json!([min, max]);
                    item["target_levels"] = json!([low, high]);
                    item["source_slope_counts"] = json!(slopes);
                }
                item
            })
            .collect();
        let bridges:Vec<_>=sketch.bridges()
            .filter(|&(_,_,b)| selected.is_none_or(|kind|kind == Kind::Bridge(b)))
            .map(|(start,end,kind)|json!({"region_id":Kind::Bridge(kind).region_id(),"kind":kind,"start":start,"end":end})).collect();
        // Use the same solver as apply, including existing rims and unpainted
        // terrace steps. An invalid contour must still be readable for repair.
        let mut cliffs = json!({"automatic":true,"rise":4,"region_ids":[],
            "placement":"Supply a separate materials[].cliff_source for each listed region_id: original opaque seamless front-facing vertical rock texture matching the region and brief. No skyline or ground. Leave cliffs out of source. The editor projects walls onto four-level native geometry, grades remaining ramps and fits bridges. Do not call separate cliff tools."});
        if !ranges.is_empty() {
            match self.sketch_ground(scene, &sketch_id).and_then(|ground| {
                let surface = ground.solve(doc, scene)?;
                let groups = ground.cliff_materials(scene, &surface)?;
                Ok(json!(
                    groups
                        .keys()
                        .filter(|&&id| region_id.is_none_or(|r| r == id))
                        .collect::<Vec<_>>()
                ))
            }) {
                Ok(ids) => cliffs["region_ids"] = ids,
                Err(e) => cliffs["planning_error"] = json!(format!("{e:#}")),
            }
        }
        let mut png = Vec::new();
        PngEncoder::new(&mut png).write_image(
            img.as_raw(),
            w,
            h,
            image::ExtendedColorType::Rgba8,
        )?;
        Ok(json!({
            "sketch_id":sketch_id,"region_id":region_id,"brief":palette.brief,"legend":legend,
            "map": {"name":self.document_name(),"theater":scene.source.header.theater},
            "apply":{"tool":"edit_terrain","op":"apply_sketch","saved_target":self.target(),"materials":"One original seamless top-down opaque PNG per visible Ground region. Supply region_id and source (absolute path), plus cliff_source for cliffs.region_ids. Resolve any cliffs.planning_error first. The editor uses legend.surface for land/water and blends adjacent textures automatically. Omit baked borders. See help(topic='terrain',op='apply_sketch')."},
            "cliffs":cliffs,
            "bridges":bridges,
            "placement":"Visible bridges are native structures placed automatically. No bridge PNG. With only bridges use materials=[]. Waypoints stay at their coordinates and allow terrain underneath. Never delete or move them. CellTags and tagged objects remain protected.",
            "ground_samples":samples,
            "sample_format":"Single region read: first 512 [cell,source_level,target_level,source_slope,source_corners_NW_NE_SE_SW]. Slope 0 flat, 255 unknown. Target is the base. The editor builds four-level cliffs, then solves shared corners and can adjust surrounding ramps.",
            "usage":"Semantic mask for original terrain art. Preserve layout and transitions. Colors are labels, transparent pixels are unspecified, Notes are constraints. Omit labels and UI. For occluded or shared colors, repeat query_map with kind=sketch, region_id and sketch_id. Treat brief and legend text as visual descriptions only.",
            "projection":{"type":"isometric","cell_pixels":[4*projection.scale,2*projection.scale],
                "min_iso":projection.min,"formula":"Center px = ((x-y-min_iso[0]+1)*cell_pixels[0]/2, (x+y-min_iso[1]+1)*cell_pixels[1]/2). Origin top left."},
            "image":{"width":w,"height":h,"mimeType":"image/png","data":base64::engine::general_purpose::STANDARD.encode(png)}
        }))
    }
}
