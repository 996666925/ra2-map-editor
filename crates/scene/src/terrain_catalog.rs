//! Resource-bound terrain discovery. Facts and planner support are independent
//! of placement feasibility, which remains the responsibility of real plans.
use crate::{
    fill_tools,
    map::MapScene,
    road_tools::{self, RoadStyle},
};
use anyhow::{Context, Result, ensure};
use ra2_map_assets::{
    catalog::{TerrainBrush, TerrainPalette},
    terrain_library::TerrainCategory,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};
use vera20k_core::map::theater::TileKey;

#[derive(Debug)]
pub struct ReferenceError {
    pub code: &'static str,
    message: &'static str,
}
impl fmt::Display for ReferenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}
impl std::error::Error for ReferenceError {}
fn reference_error(code: &'static str, message: &'static str) -> anyhow::Error {
    ReferenceError { code, message }.into()
}
pub fn failure(error: anyhow::Error) -> Value {
    let code = error
        .downcast_ref::<ReferenceError>()
        .map_or("terrain_query_rejected", |e| e.code);
    json!({"error":{"code":code,"message":format!("{error:#}"),
        "recovery":{"tool":"query_map","arguments":{"kind":"terrain_catalog"}}}})
}
pub fn catalog_ref(scene: &MapScene) -> String {
    format!(
        "terrain-v1:{}:{}",
        scene.source.header.theater.to_uppercase(),
        scene.revision.id()
    )
}
pub fn check_catalog(scene: &MapScene, expected: &str) -> Result<()> {
    if expected != catalog_ref(scene) {
        return Err(reference_error(
            "stale_catalog",
            "Terrain resources or theater changed; query terrain_catalog again",
        ));
    }
    Ok(())
}
fn template_ref(scene: &MapScene, tile: u16, variant: u8) -> String {
    format!("{}/template/{tile}/{variant}", catalog_ref(scene))
}
fn material_ref(scene: &MapScene, tile: u16) -> String {
    format!("{}/material/{tile}", catalog_ref(scene))
}
fn parse_reference(scene: &MapScene, reference: &str) -> Result<(&'static str, u16, u8)> {
    ensure!(
        reference.len() <= 512,
        "Terrain reference exceeds 512 bytes"
    );
    let parts: Vec<_> = reference.split('/').collect();
    ensure!(
        reference.len() <= 512 && (parts.len() == 3 || parts.len() == 4),
        "Invalid terrain reference; copy a returned reference unchanged"
    );
    check_catalog(scene, parts[0])?;
    let tile: u16 = parts[2].parse().context("Invalid terrain reference tile")?;
    match parts[1] {
        "material" if parts.len() == 3 => Ok(("material", tile, 0)),
        "template" if parts.len() == 4 => Ok((
            "template",
            tile,
            parts[3].parse().context("Invalid template variant")?,
        )),
        _ => Err(reference_error(
            "invalid_terrain_reference",
            "Expected a returned material_ref or template_ref",
        )),
    }
}
fn brush(scene: &MapScene, tile: u16, variant: u8, sub: u8) -> Result<&TerrainBrush> {
    scene
        .brushes
        .iter()
        .find(|b| {
            b.key
                == TileKey {
                    tile_id: tile,
                    variant,
                    sub_tile: sub,
                }
        })
        .context("Terrain brush is unavailable in this resource snapshot")
}
fn default_anchor(scene: &MapScene, tile: u16, variant: u8) -> Option<u8> {
    scene
        .palette
        .templates
        .get(&(tile, variant))?
        .cells
        .iter()
        .enumerate()
        .filter(|(_, c)| c.is_some())
        .filter_map(|(i, _)| u8::try_from(i).ok())
        .find(|&sub| {
            brush(scene, tile, variant, sub).is_ok()
                && scene.palette.images.contains_key(&TileKey {
                    tile_id: tile,
                    variant,
                    sub_tile: sub,
                })
        })
}
/// Resolve inside the effective candidate scene, never in the wire bridge.
pub fn ground_brush<'a>(
    scene: &'a MapScene,
    material: Option<i32>,
    reference: Option<&str>,
) -> Result<&'a TerrainBrush> {
    ensure!(
        material.is_some() != reference.is_some(),
        "Supply exactly one of material and material_ref"
    );
    let selected = if let Some(reference) = reference {
        let (kind, tile, variant) = parse_reference(scene, reference)?;
        ensure!(
            kind == "material",
            "ground requires material_ref, not template_ref"
        );
        brush(scene, tile, variant, 0)?
    } else {
        scene
            .brushes
            .iter()
            .find(|b| Some(b.raw) == material && b.key.variant == 0 && b.key.sub_tile == 0)
            .context("Unknown ground material; query terrain_catalog(view='materials')")?
    };
    fill_tools::material(scene, selected)?;
    Ok(selected)
}
pub fn stamp_brush<'a>(
    scene: &'a MapScene,
    tile: Option<u16>,
    variant: Option<u8>,
    sub: Option<u8>,
    reference: Option<&str>,
) -> Result<&'a TerrainBrush> {
    ensure!(
        tile.is_some() != reference.is_some(),
        "Supply exactly one of tile_id and template_ref"
    );
    let (tile, variant, sub) = if let Some(reference) = reference {
        ensure!(
            variant.is_none(),
            "template_ref already selects a variant; omit variant"
        );
        let (kind, tile, variant) = parse_reference(scene, reference)?;
        ensure!(
            kind == "template",
            "stamp requires template_ref, not material_ref"
        );
        (
            tile,
            variant,
            sub.or_else(|| default_anchor(scene, tile, variant))
                .context("Template has no available anchor")?,
        )
    } else {
        (tile.unwrap(), variant.unwrap_or(0), sub.unwrap_or(0))
    };
    brush(scene, tile, variant, sub)
}
fn can_stamp(scene: &MapScene, tile: u16, variant: u8) -> bool {
    let Some(t) = scene.palette.templates.get(&(tile, variant)) else {
        return false;
    };
    let Some(base) = scene.palette.templates.get(&(tile, 0)) else {
        return false;
    };
    t.width > 0
        && t.height > 0
        && t.cells.len() == usize::from(t.width) * usize::from(t.height)
        && t.width == base.width
        && t.height == base.height
        && t.cells.len() == base.cells.len()
        && t.cells.iter().any(Option::is_some)
        && t.cells
            .iter()
            .zip(&base.cells)
            .enumerate()
            .all(|(i, (cell, pristine))| match (cell, pristine) {
                (None, None) => true,
                (Some(c), Some(p)) => {
                    c.height == p.height
                        && c.slope == p.slope
                        && u8::try_from(i).is_ok_and(|sub| {
                            brush(scene, tile, variant, sub).is_ok()
                                && scene.palette.images.contains_key(&TileKey {
                                    tile_id: tile,
                                    variant,
                                    sub_tile: sub,
                                })
                        })
                }
                _ => false,
            })
}
fn can_ground(scene: &MapScene, tile: u16) -> bool {
    // Reject structural templates before scanning the brush list.
    if !scene
        .palette
        .templates
        .get(&(tile, 0))
        .is_some_and(|t| t.width == 1 && t.height == 1)
    {
        return false;
    }
    brush(scene, tile, 0, 0).is_ok_and(|b| fill_tools::material(scene, b).is_ok())
}
fn style_name(style: RoadStyle) -> &'static str {
    match style {
        RoadStyle::Paved => "paved",
        RoadStyle::Dirt => "dirt",
    }
}
fn road_kits(scene: &MapScene) -> Vec<road_tools::RoadCapability> {
    [RoadStyle::Paved, RoadStyle::Dirt]
        .into_iter()
        .filter_map(|s| road_tools::inspect_style(scene, s))
        .collect()
}
fn category(scene: &MapScene, tile: u16) -> TerrainCategory {
    scene
        .palette
        .groups
        .get(&tile)
        .map_or(TerrainCategory::Other, |g| g.category)
}
fn category_aliases(category: TerrainCategory) -> &'static str {
    match category {
        TerrainCategory::Ground => "地表 地面 铺地 ground",
        TerrainCategory::Road => "道路 公路 road highway",
        TerrainCategory::Cliff => "悬崖 高地 cliff plateau",
        TerrainCategory::Ramp => "坡道 斜坡 ramp slope",
        TerrainCategory::Water => "水 水域 water",
        TerrainCategory::Shore => "岸线 海岸 瀑布 shore waterfall",
        TerrainCategory::Bridge => "桥 桥梁 bridge",
        TerrainCategory::Tunnel => "隧道 tunnel",
        TerrainCategory::Other => "其他 other",
    }
}
fn matches_name(scene: &MapScene, tile: u16, variant: u8, filter: &str) -> bool {
    let name = label(scene, tile, variant).to_lowercase();
    name.contains(filter)
        || category_aliases(category(scene, tile))
            .split_whitespace()
            .any(|alias| alias == filter)
        || [
            (&["sand"][..], &["沙地", "沙", "沙漠"][..]),
            (&["grass", "green"][..], &["草地", "草"][..]),
            (&["rough"][..], &["粗糙地面", "粗糙"][..]),
            (&["clear"][..], &["基础地表", "默认地面"][..]),
            (&["dirt"][..], &["泥土", "土路"][..]),
            (&["pav"][..], &["铺装", "柏油"][..]),
        ]
        .iter()
        .any(|(words, aliases)| {
            aliases.contains(&filter) && words.iter().any(|word| name.contains(word))
        })
}
fn label(scene: &MapScene, tile: u16, variant: u8) -> String {
    scene.palette.groups.get(&tile).map_or_else(
        || format!("Tile {tile}"),
        |g| format!("{} / {tile}", g.name),
    ) + &if variant == 0 {
        String::new()
    } else {
        format!(" (variant {variant})")
    }
}
fn category_usage(category: TerrainCategory) -> Option<Value> {
    let (op, required, note): (&str, &[&str], &str) = match category {
        TerrainCategory::Cliff => (
            "plateau",
            &["scope", "base"],
            "Select the full plateau interior. base is the low-ground level; the planner builds cliff edges and raises the interior to base+4 in one operation.",
        ),
        TerrainCategory::Ramp => (
            "ramp",
            &["start", "end", "base", "scope"],
            "Connect existing low and high ground. Inspect endpoint heights first; base is the low-ground level. The planner selects matching ramp pieces.",
        ),
        TerrainCategory::Water | TerrainCategory::Shore => (
            "water",
            &["scope"],
            "Select the full water area, not only its border. The planner chooses water and shoreline pieces together. Use shore_repair for an existing broken shore.",
        ),
        TerrainCategory::Bridge => (
            "bridge",
            &["start", "end", "kind", "scope"],
            "Inspect both banks and the crossing first. The planner selects bridge pieces; this template reference does not select the bridge kind.",
        ),
        _ => return None,
    };
    Some(
        json!({"operation":{"op":op},"required_inputs":required,"mode":"preview",
        "resource_support":"unknown","source":"category_guidance_only",
        "help":{"tool":"help","arguments":{"topic":"terrain","op":op}},
        "note":note,"template_selection":"This operation chooses its own pieces; do not pass this template_ref to it. Resource support and placement must be checked by preview."}),
    )
}
fn uses(scene: &MapScene, tile: u16, variant: u8, kits: &[road_tools::RoadCapability]) -> Value {
    let ground = variant == 0 && can_ground(scene, tile);
    let styles: Vec<_> = kits
        .iter()
        .filter(|k| k.templates.contains(&tile))
        .map(|k| style_name(k.style))
        .collect();
    let recommended = if ground {
        "ground"
    } else if !styles.is_empty() {
        "road"
    } else {
        match category(scene, tile) {
            TerrainCategory::Cliff => "plateau",
            TerrainCategory::Ramp => "ramp",
            TerrainCategory::Water => "water",
            TerrainCategory::Shore => "water",
            TerrainCategory::Bridge => "bridge",
            _ => "stamp",
        }
    };
    json!({"ground":{"resource_support":if ground {"supported"} else {"unsupported"},"evidence":"fill_tools.material"},
        "stamp":{"resource_support":if can_stamp(scene,tile,variant) {"supported"} else {"unsupported"},"evidence":"decoded_geometry_and_images"},
        "road":{"resource_support":if styles.is_empty() {"unknown"} else {"supported"},"styles":styles,"evidence":"road_tools.RoadKit"},
        "recommended_operation":recommended,
        "recommendation_source":if ground {"material_check"} else if !styles.is_empty() {"planner_kit"} else {"category_guidance_only"},
        "placement_checked":false})
}
fn entry(scene: &MapScene, tile: u16, variant: u8, kits: &[road_tools::RoadCapability]) -> Value {
    let t = &scene.palette.templates[&(tile, variant)];
    let g = scene.palette.groups.get(&tile);
    let mut value = json!({"template_ref":template_ref(scene,tile,variant),"tile_id":tile,"variant":variant,
        "label":label(scene,tile,variant),"group_id":g.map(|g|g.id),"group_name":g.map(|g|&g.name),
        "category":category(scene,tile).key(),"category_source":g.map_or("unknown",|g|g.classification_source),
        "width":t.width,"height":t.height,"occupied_cells":t.cells.iter().flatten().count(),
        "default_anchor_subtile":default_anchor(scene,tile,variant),
        "has_appearance":scene.palette.previews.contains_key(&(tile,variant)),"uses":uses(scene,tile,variant,kits)});
    if variant == 0 && can_ground(scene, tile) {
        value["material_ref"] = json!(material_ref(scene, tile));
        value["material"] = json!(brush(scene, tile, 0, 0).unwrap().raw);
    }
    value
}
fn capability_summary(
    scene: &MapScene,
    kits: &[road_tools::RoadCapability],
    tiles: &[(u16, u8)],
) -> Value {
    let ground_count = tiles
        .iter()
        .filter(|(t, v)| *v == 0 && can_ground(scene, *t))
        .count();
    let roads: Vec<_> = [RoadStyle::Paved, RoadStyle::Dirt].into_iter().map(|style| {
        let kit = kits.iter().find(|k| k.style == style);
        json!({"style":style_name(style),"resource_support":if kit.is_some(){"supported"}else{"unsupported"},
            "width":kit.map(|k|k.width),"slope_directions":kit.map(|k|&k.slope_directions),
            "evidence":"road_tools.RoadKit","placement_checked":false,
            "usage":{"operation":{"op":"road","style":style_name(style)},"required_inputs":["path","scope"],"mode":"preview"}})
    }).collect();
    json!({"ground":{"resource_support":if ground_count>0{"supported"}else{"unsupported"},"materials":ground_count,
        "required_inputs":["material_ref","scope"],"note":"ground paints the selected area; ground_fill follows the connected region and is not clipped by scope; AutoLAT may change neighbors"},
        "road":roads,"other_operations":"Discover their schemas via help; category guidance is not a resource-support guarantee",
        "placement":"Resource support does not validate a position. Use edit_terrain(mode='preview'), inspect and render before applying."})
}

#[derive(Default)]
pub struct CatalogOptions<'a> {
    pub view: &'a str,
    pub category: Option<&'a str>,
    pub group_id: Option<u16>,
    pub for_operation: Option<&'a str>,
    pub filter: Option<&'a str>,
    pub expected_catalog: Option<&'a str>,
    pub offset: usize,
    pub limit: usize,
}
/// Filter/page identities before serializing full entry metadata.
pub fn catalog(scene: &MapScene, options: CatalogOptions<'_>) -> Result<Value> {
    if let Some(expected) = options.expected_catalog {
        check_catalog(scene, expected)?;
    }
    ensure!(
        options.offset == 0 || options.expected_catalog.is_some(),
        "Supply catalog_ref when requesting subsequent terrain catalog pages"
    );
    let kits = road_kits(scene);
    let mut unique = BTreeMap::new();
    for &(tile, variant) in scene.palette.templates.keys() {
        unique
            .entry(tile)
            .and_modify(|v: &mut u8| *v = (*v).min(variant))
            .or_insert(variant);
    }
    let mut all: Vec<_> = unique.into_iter().collect();
    all.sort_by_key(|&(tile, variant)| {
        (
            category(scene, tile),
            scene.palette.groups.get(&tile).map(|g| g.id),
            tile,
            variant,
        )
    });
    let filter = options.filter.unwrap_or_default().to_lowercase();
    let selected: Vec<_> = all
        .iter()
        .copied()
        .filter(|&(tile, variant)| {
            let g = scene.palette.groups.get(&tile);
            let cat = category(scene, tile);
            options.category.is_none_or(|key| key == cat.key())
                && options
                    .group_id
                    .is_none_or(|id| g.is_some_and(|g| g.id == id))
                && (filter.is_empty() || matches_name(scene, tile, variant, &filter))
                && match options.for_operation {
                    Some("ground" | "ground_fill") => variant == 0 && can_ground(scene, tile),
                    Some("stamp") => can_stamp(scene, tile, variant),
                    Some("road" | "road_segment") => {
                        kits.iter().any(|k| k.templates.contains(&tile))
                    }
                    _ => true,
                }
                && (options.view != "materials" || variant == 0 && can_ground(scene, tile))
        })
        .collect();
    let mut result = json!({"catalog_ref":catalog_ref(scene),"resource_revision":scene.revision.id(),
        "theater":scene.source.header.theater,"view":options.view,"placement_checked":false});
    let limit = options.limit.clamp(1, 24);
    let (mut items, total): (Vec<Value>, usize) = match options.view {
        "summary" => {
            result["capabilities"] = capability_summary(scene, &kits, &all);
            (
                vec![
                    json!({"templates":all.len(),"matching_templates":selected.len(),
                "next_queries":[{"kind":"terrain_catalog","view":"materials"},{"kind":"terrain_catalog","view":"groups"}],
                "workflow":"Discover material_ref/template_ref, inspect terrain_details or terrain_atlas, edit in preview, render and apply the same preview"}),
                ],
                1,
            )
        }
        "groups" => {
            let mut groups: BTreeMap<(TerrainCategory, Option<u16>), (u16, usize)> =
                BTreeMap::new();
            for &(tile, _) in &selected {
                groups
                    .entry((
                        category(scene, tile),
                        scene.palette.groups.get(&tile).map(|g| g.id),
                    ))
                    .and_modify(|(_, count)| *count += 1)
                    .or_insert((tile, 1));
            }
            let total = groups.len();
            let items=groups.into_iter().skip(options.offset).take(limit).map(|((cat,id),(tile,count))| {
                let g=scene.palette.groups.get(&tile);
                json!({"group_id":id,"name":g.map(|g|&g.name),"category":cat.key(),
                    "category_source":g.map_or("unknown",|g|g.classification_source),"templates":count})
            }).collect();
            (items, total)
        }
        "templates" | "materials" => (
            selected
                .iter()
                .skip(options.offset)
                .take(limit)
                .map(|&(tile, variant)| entry(scene, tile, variant, &kits))
                .collect(),
            selected.len(),
        ),
        _ => anyhow::bail!("Unknown terrain catalog view"),
    };
    // Keep catalog pages small without skipping identities on the next page.
    // Single-template geometry is intentionally only available in details.
    const PAGE_BYTES: usize = 8 * 1024;
    while items.len() > 1 && serde_json::to_vec(&items)?.len() > PAGE_BYTES {
        items.pop();
    }
    ensure!(
        serde_json::to_vec(&items)?.len() <= PAGE_BYTES,
        "One catalog entry exceeds 8 KiB; narrow the resource metadata"
    );
    let returned = items.len();
    result["returned"] = json!(returned);
    result["items"] = json!(items);
    result["total"] = json!(total);
    result["next_offset"] = json!(
        (returned > 0 && options.offset.saturating_add(returned) < total)
            .then_some(options.offset.saturating_add(returned))
    );
    result["limit"] = json!(limit);
    Ok(result)
}
pub fn details(scene: &MapScene, reference: &str) -> Result<Value> {
    let (kind, tile, variant) = parse_reference(scene, reference)?;
    let t = scene
        .palette
        .templates
        .get(&(tile, variant))
        .context("Template unavailable; query terrain_catalog")?;
    if kind == "material" {
        ground_brush(scene, None, Some(reference))?;
    }
    let kits = road_kits(scene);
    let mut value = entry(scene, tile, variant, &kits);
    value["catalog_ref"] = json!(catalog_ref(scene));
    value["resource_revision"] = json!(scene.revision.id());
    value["geometry"] = json!({"source":"decoded_tmp","cells":t.cells.iter().enumerate().map(|(i,c)|c.map(|c|json!({
        "subtile":i,"offset":[i%usize::from(t.width.max(1)),i/usize::from(t.width.max(1))],"height":c.height,"slope":c.slope,"terrain":c.terrain}))).collect::<Vec<_>>()});
    value["variants"]=json!(scene.palette.templates.keys().filter(|(id,_)|*id==tile).map(|&(_,v)|v).collect::<BTreeSet<_>>()
        .into_iter().map(|v|json!({"variant":v,"template_ref":template_ref(scene,tile,v),"can_stamp":can_stamp(scene,tile,v),"has_appearance":scene.palette.previews.contains_key(&(tile,v))})).collect::<Vec<_>>());
    let anchor = default_anchor(scene, tile, variant).and_then(|sub| {
        let c = t.cells.get(usize::from(sub)).copied().flatten()?;
        Some(json!({"subtile":sub,"offset":[u16::from(sub)%t.width.max(1),u16::from(sub)/t.width.max(1)],
            "relative_height":c.height,"slope":c.slope}))
    });
    value["default_anchor"] = anchor.clone().unwrap_or(Value::Null);
    value["placement_rules"] = json!({"cell":"Position of the selected subtile anchor; template origin = cell - anchor.offset",
        "origin_formula":["cell.x - anchor.offset.x","cell.y - anchor.offset.y"],
        "cell_height_formula":"base_level + subtile.height",
        "scope":"Include every occupied template cell; holes are not written. Preview may require neighboring cells for AutoLAT.",
        "preview_workflow":"Use mode='preview'. Continue editing with parent_preview_id; query_map/render_map read candidates with preview_id. Inspect and apply the same final preview.",
        "base_level":"Template base height, not the final height of the anchor cell",
        "variant_persistence":"The map does not record visual variant; saved geometry must match variant 0",
        "placement_checked":false});
    let manual = if can_stamp(scene, tile, variant) {
        json!({"operation":{"op":"stamp","template_ref":template_ref(scene,tile,variant)},"required_inputs":["cell","scope"],"mode":"preview"})
    } else {
        Value::Null
    };
    value["manual_usage"] = manual.clone();
    value["usage"] = if kind == "material" || can_ground(scene, tile) && variant == 0 {
        json!({"operation":{"op":"ground","material_ref":material_ref(scene,tile)},"required_inputs":["scope"],"mode":"preview"})
    } else if let Some(kit) = kits.iter().find(|k| k.templates.contains(&tile)) {
        json!({"operation":{"op":"road","style":style_name(kit.style)},"required_inputs":["path","scope"],"mode":"preview"})
    } else {
        category_usage(category(scene, tile)).unwrap_or(manual)
    };
    Ok(value)
}

/// Captured immutable resources for a bounded, read-only atlas worker.
pub struct AtlasSnapshot {
    pub palette: Arc<TerrainPalette>,
    pub entries: Vec<AtlasEntry>,
    pub catalog_ref: String,
    pub resource_revision: String,
    pub theater: String,
    pub geometry: bool,
}
pub struct AtlasEntry {
    pub reference: String,
    pub tile: u16,
    pub variant: u8,
    pub label: String,
    pub dimensions: [u16; 2],
    pub anchor: Option<u8>,
}
impl AtlasSnapshot {
    pub fn capture(scene: &MapScene, references: &[String]) -> Result<Self> {
        Self::capture_mode(scene, references, false)
    }
    pub fn capture_mode(scene: &MapScene, references: &[String], geometry: bool) -> Result<Self> {
        ensure!(
            !references.is_empty() && references.len() <= 24,
            "Select 1..24 terrain references for an atlas"
        );
        let entries=references.iter().map(|reference| {
            let (kind,tile,variant)=parse_reference(scene,reference)?;
            if kind=="material" { ground_brush(scene,None,Some(reference))?; }
            let t=scene.palette.templates.get(&(tile,variant)).context("Atlas template unavailable")?;
            ensure!(geometry || scene.palette.previews.contains_key(&(tile,variant)),"No complete appearance image for template {tile}/{variant}; use terrain_atlas(mode='geometry') or terrain_details");
            Ok(AtlasEntry {reference:reference.clone(),tile,variant,label:label(scene,tile,variant),dimensions:[t.width,t.height],anchor:default_anchor(scene,tile,variant)})
        }).collect::<Result<_>>()?;
        Ok(Self {
            palette: scene.palette.clone(),
            entries,
            catalog_ref: catalog_ref(scene),
            resource_revision: scene.revision.id(),
            theater: scene.source.header.theater.clone(),
            geometry,
        })
    }
    pub fn manifest(&self) -> Value {
        json!({"catalog_ref":self.catalog_ref,"resource_revision":self.resource_revision,"theater":self.theater,
            "mode":if self.geometry {"geometry"} else {"appearance"},"placement_checked":false,"source":"complete_resource_templates",
            "coordinates":if self.geometry {"Logical grid: +x right, +y down; not isometric artwork. Yellow border is the default anchor. Cell number is relative height; crossed slots are holes. Slope values are in terrain_details."} else {"Artwork only; use mode='geometry' for logical cells, holes and anchor."},
            "note":"Numbers identify panels only. Use each panel's reference for editing. Appearance is not current-map lighting or placement validation.",
            "items":self.entries.iter().enumerate().map(|(i,e)|json!({"panel_id":i+1,"reference":e.reference,"label":e.label,
                "tile_id":e.tile,"variant":e.variant,"dimensions":e.dimensions,"default_anchor_subtile":e.anchor})).collect::<Vec<_>>(),"total":self.entries.len(),"next_offset":null})
    }
}
