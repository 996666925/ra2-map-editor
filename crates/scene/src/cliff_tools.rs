//! Local, atomic plateau authoring using the theater's standard CliffSet.
//! The orientation decision follows the game's higher-neighbor selector
//! (579620/579B70, documented by core's cliff_materialization owner). Unlike
//! generation, authoring requires complete templates and validates all writes.
use crate::{map::MapScene, terrain_tools::value};
use anyhow::{Context, Result, ensure};
use ra2_map_document::document::{Cell, MapDocument, Target, TerrainValue, Value, cell_line};
use ra2_map_i18n::tr;
use std::collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry};
use vera20k_core::map::cell_index::MAX_CELL_SIDE;
use vera20k_core::map::theater::TileKey;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

/// Native terrain projection and world heights interpret the level byte as i8.
pub const MAX_CLIFF_LEVEL: u8 = i8::MAX as u8;
pub const MAX_CLIFF_BASE: u8 = MAX_CLIFF_LEVEL - 4;
/// Far edge of the virtual grid used before clipping terrain gestures.
pub const MAX_DRAG_COORD: u16 = MAX_CELL_SIDE + 32;

#[derive(Clone, Debug)]
pub struct CliffStamp {
    pub tile: u16,
    pub origin: Cell,
    pub base: u8,
}
impl CliffStamp {
    pub fn fits(&self, doc: &MapDocument, scene: &MapScene) -> bool {
        let template = &scene.palette.templates[&(self.tile, 0)];
        let width = usize::from(template.width);
        template.cells.iter().enumerate().all(|(sub, cell)| {
            if cell.is_none() {
                return true;
            }
            let x = self.origin[0].checked_add((sub % width) as u16);
            let y = self.origin[1].checked_add((sub / width) as u16);
            x.zip(y).is_some_and(|(x, y)| doc.contains_cell([x, y]))
        })
    }
}

pub struct PlateauPlan {
    pub edits: BTreeMap<Cell, TerrainValue>,
    pub overlays: BTreeMap<Cell, (u16, u8)>,
    pub cliffs: Vec<CliffStamp>,
    pub interior: BTreeSet<Cell>,
    pub base: u8,
}
impl PlateauPlan {
    pub fn apply(&self, doc: &mut MapDocument) -> Result<Vec<Cell>> {
        for &at in self.edits.keys().chain(self.overlays.keys()) {
            doc.check_cell(at)?;
        }
        let mut changed = Vec::new();
        for (&at, &v) in &self.edits {
            if doc.terrain(at) != Some(v) {
                doc.set(Target::Terrain(at), Some(Value::Terrain(v)))?;
                changed.push(at);
            }
        }
        for (&at, &(id, frame)) in &self.overlays {
            if doc.overlay(at) != (id, frame) {
                doc.set(Target::Overlay(at), Some(Value::Overlay(id, frame)))?;
                changed.push(at);
            }
        }
        changed.sort_unstable();
        changed.dedup();
        Ok(changed)
    }
}

pub fn rectangle(a: Cell, b: Cell) -> BTreeSet<Cell> {
    (a[0].min(b[0])..=a[0].max(b[0]))
        .flat_map(|x| (a[1].min(b[1])..=a[1].max(b[1])).map(move |y| [x, y]))
        .collect()
}

/// Close the sampled outline, then flood the exterior with four neighbors.
/// Everything enclosed, including the outline itself, becomes high ground.
pub fn enclose(path: &[Cell]) -> Result<BTreeSet<Cell>> {
    ensure!(
        path.len() >= 3,
        tr!(landscape.drag_draw_outline_release_close_fill)
    );
    let min = [0, 1].map(|axis| path.iter().map(|p| p[axis]).min().unwrap());
    let max = [0, 1].map(|axis| path.iter().map(|p| p[axis]).max().unwrap());
    ensure!(
        max[0] > min[0] && max[1] > min[1],
        tr!(landscape.outline_enclose_least_2_2_cells)
    );
    ensure!(
        (0..2).all(|axis| max[axis] - min[axis] <= MAX_DRAG_COORD),
        tr!(landscape.plateau_cliff_edges_extend_beyond_grid)
    );
    // Use a local padded grid so the flood visits each exterior cell once.
    // The surrounding row and column remain reachable even at grid coordinate 0.
    const WALL: u8 = 1;
    const OUTSIDE: u8 = 2;
    let [cols, rows] = [0, 1].map(|axis| usize::from(max[axis] - min[axis]) + 3);
    let mut marks = vec![0; cols * rows];
    let index = |[x, y]: Cell| (usize::from(x - min[0]) + 1) * rows + usize::from(y - min[1]) + 1;
    for (&a, &b) in path
        .iter()
        .zip(path.iter().cycle().skip(1))
        .take(path.len())
    {
        for at in cell_line(a, b) {
            marks[index(at)] = WALL;
        }
    }
    let mut queue = VecDeque::from([0]);
    marks[0] = OUTSIDE;
    while let Some(i) = queue.pop_front() {
        let y = i % rows;
        for neighbor in [
            i.checked_sub(rows),
            (i + rows < marks.len()).then_some(i + rows),
            (y > 0).then(|| i - 1),
            (y + 1 < rows).then_some(i + 1),
        ]
        .into_iter()
        .flatten()
        {
            if marks[neighbor] == 0 {
                marks[neighbor] = OUTSIDE;
                queue.push_back(neighbor);
            }
        }
    }
    let mut has_interior = false;
    let enclosed = (min[0]..=max[0])
        .flat_map(|x| (min[1]..=max[1]).map(move |y| [x, y]))
        .filter(|&at| match marks[index(at)] {
            OUTSIDE => false,
            WALL => true,
            _ => {
                has_interior = true;
                true
            }
        })
        .collect();
    ensure!(
        has_interior,
        tr!(landscape.outline_no_interior_draw_larger_outline)
    );
    Ok(enclosed)
}

/// A gesture starts on the map. Its remaining vertices may lie on the
/// bounded virtual grid while the resulting writes are clipped to Size.
pub(crate) fn validate_polyline_coords(doc: &MapDocument, path: &[Cell]) -> Result<()> {
    if let Some(&start) = path.first() {
        doc.check_cell(start)?;
    }
    validate_virtual_coords(path)
}

pub(super) fn validate_virtual_coords(path: &[Cell]) -> Result<()> {
    ensure!(
        path.iter().flatten().all(|&v| v <= MAX_DRAG_COORD),
        tr!(document.coordinates_outside_map_grid)
    );
    Ok(())
}

pub(crate) fn validate_polyline_path(
    path: &[Cell],
    retraced: &str,
    intersecting: &str,
) -> Result<()> {
    let closed = path.first() == path.last();
    // Neighboring edges may meet only at their shared vertex. All other
    // contacts are ambiguous, including touches and retraced segments.
    let cross = |a: Cell, b: Cell, c: Cell| {
        (i64::from(b[0]) - i64::from(a[0])) * (i64::from(c[1]) - i64::from(a[1]))
            - (i64::from(b[1]) - i64::from(a[1])) * (i64::from(c[0]) - i64::from(a[0]))
    };
    for (i, ab) in path.windows(2).enumerate() {
        for (j, cd) in path.windows(2).enumerate().skip(i + 1) {
            if j == i + 1 || closed && i == 0 && j == path.len() - 2 {
                let (a, b, c) = if j == i + 1 {
                    (ab[0], ab[1], cd[1])
                } else {
                    (cd[0], cd[1], ab[1])
                };
                let dot = (i64::from(b[0]) - i64::from(a[0])) * (i64::from(c[0]) - i64::from(b[0]))
                    + (i64::from(b[1]) - i64::from(a[1])) * (i64::from(c[1]) - i64::from(b[1]));
                ensure!(cross(a, b, c) != 0 || dot >= 0, "{retraced}");
                continue;
            }
            let overlap = (0..2).all(|axis| {
                ab[0][axis].min(ab[1][axis]) <= cd[0][axis].max(cd[1][axis])
                    && cd[0][axis].min(cd[1][axis]) <= ab[0][axis].max(ab[1][axis])
            });
            let intersects = overlap
                && cross(ab[0], ab[1], cd[0]).signum() * cross(ab[0], ab[1], cd[1]).signum() <= 0
                && cross(cd[0], cd[1], ab[0]).signum() * cross(cd[0], cd[1], ab[1]).signum() <= 0;
            ensure!(!intersects, "{intersecting}");
        }
    }
    Ok(())
}

const DIRECTIONS: [(i32, i32, u8); 8] = [
    (0, -1, 0x80),
    (1, -1, 1),
    (1, 0, 2),
    (1, 1, 4),
    (0, 1, 8),
    (-1, 1, 0x10),
    (-1, 0, 0x20),
    (-1, -1, 0x40),
];
type Point = (i32, i32);

/// Bounded row-major working grid. The high bit records a stamped cell;
/// heights themselves never exceed MAX_CLIFF_LEVEL.
struct CliffGrid {
    lo: Point,
    hi: Point,
    width: usize,
    cells: Vec<u8>,
}

impl CliffGrid {
    const STAMPED: u8 = 0x80;

    fn new(lo: Point, hi: Point, level: u8) -> Self {
        let width = (hi.0 - lo.0 + 1) as usize;
        let rows = (hi.1 - lo.1 + 1) as usize;
        Self {
            lo,
            hi,
            width,
            cells: vec![level; width * rows],
        }
    }

    fn index(&self, (x, y): Point) -> Option<usize> {
        if x < self.lo.0 || x > self.hi.0 || y < self.lo.1 || y > self.hi.1 {
            return None;
        }
        Some((y - self.lo.1) as usize * self.width + (x - self.lo.0) as usize)
    }

    fn get(&self, p: Point) -> Option<u8> {
        self.index(p).map(|i| self.cells[i])
    }

    fn set(&mut self, p: Point, value: u8) {
        let index = self.index(p).expect("cliff cell must fit the padded grid");
        self.cells[index] = value;
    }

    fn facing(&self, p: Point) -> u8 {
        let target = self.get(p).map_or(0, |v| v & MAX_CLIFF_LEVEL) + 4;
        if target > MAX_CLIFF_LEVEL {
            return 0;
        }
        DIRECTIONS.iter().fold(0, |mask, &(dx, dy, bit)| {
            if self.get((p.0 + dx, p.1 + dy)) == Some(target) {
                mask | bit
            } else {
                mask
            }
        })
    }
}

/// Stable representatives of the game's equivalent piece triples. 1-based.
fn piece(m: u8, south: u8, east: u8, southeast: u8) -> Option<u16> {
    Some(if m & 0xA0 == 0xA0 {
        // Keep the complete corner here. Generation's narrow piece 34 can
        // share a low cell with both following faces; a document cell cannot
        // retain two templates. Piece 9 closes that corner without overlap.
        9
    } else if m & 0x82 == 0x82 {
        39
    } else if m & 0x0A == 0x0A {
        33
    } else if m & 0x28 == 0x28 {
        40
    } else if m & 2 != 0 {
        if m & 4 != 0 && m & 0x18 == 0 && south & 0x0A != 0x0A {
            35
        } else if m & 0x0C == 0 && southeast & 2 == 0 {
            1
        } else {
            38
        }
    } else if m & 0x20 != 0 {
        if m & 0x10 != 0 && m & 0x0C == 0 && south & 0x28 != 0x28 {
            15
        } else {
            18
        }
    } else if m & 8 != 0 {
        if m & 4 != 0 && m & 3 == 0 && east & 0x0A != 0x0A {
            23
        } else if m & 6 == 0 && southeast & 8 == 0 {
            21
        } else {
            26
        }
    } else if m & 0x80 != 0 {
        if m & 1 != 0 && m & 6 == 0 && east & 0x82 != 0x82 {
            5
        } else {
            8
        }
    } else if m & 1 != 0 {
        2
    } else if m & 4 != 0 {
        29
    } else if m & 0x10 != 0 {
        22
    } else if m & 0x40 != 0 {
        12
    } else {
        return None;
    })
}

pub fn plan(
    doc: &MapDocument,
    scene: &MapScene,
    interior: BTreeSet<Cell>,
    base: u8,
) -> Result<PlateauPlan> {
    let mut result = geometry(doc, scene, interior, base)?;
    crate::coastal_cliffs::adapt(doc, scene, &mut result)?;
    crate::cliff_variants::apply(doc, scene, &mut result);
    validate(doc, scene, &result.edits, base, false)?;
    Ok(result)
}

/// Materialize templates along the requested open edge, then crop to Size.
/// The high-side mask is virtual; surrounding ground is never written.
pub(crate) fn open_geometry(
    doc: &MapDocument,
    scene: &MapScene,
    interior: BTreeSet<Cell>,
    base: u8,
    edge: &BTreeSet<Cell>,
) -> Result<PlateauPlan> {
    geometry_impl(
        doc,
        scene,
        interior,
        base,
        Some(edge),
        GeometryKind::Clip,
        GeometryAnchors::default(),
    )
}

/// Compile a repair against fixed neighboring template anchors. Applying the
/// existing stamps during selection preserves their phase and corner stencil;
/// discarding overlapping generated stamps afterwards leaves visible seams.
pub(crate) fn repair_geometry(
    doc: &MapDocument,
    scene: &MapScene,
    interior: BTreeSet<Cell>,
    base: u8,
    edge: &BTreeSet<Cell>,
    fixed: &BTreeMap<Cell, u16>,
) -> Result<PlateauPlan> {
    geometry_impl(
        doc,
        scene,
        interior,
        base,
        Some(edge),
        GeometryKind::Clip,
        GeometryAnchors {
            fixed: Some(fixed),
            blocked: None,
        },
    )
}

/// Pure topology compiler, shared by new plateaus and existing-terrain edits.
pub(crate) fn geometry(
    doc: &MapDocument,
    scene: &MapScene,
    interior: BTreeSet<Cell>,
    base: u8,
) -> Result<PlateauPlan> {
    geometry_impl(
        doc,
        scene,
        interior,
        base,
        None,
        GeometryKind::Strict,
        GeometryAnchors::default(),
    )
}

/// Materialize the drag shape first, then crop its output to the map diamond.
pub(super) fn drag_geometry(
    doc: &MapDocument,
    scene: &MapScene,
    interior: BTreeSet<Cell>,
    base: u8,
) -> Result<PlateauPlan> {
    drag_geometry_blocked(doc, scene, interior, base, None)
}

pub(super) fn drag_geometry_blocked(
    doc: &MapDocument,
    scene: &MapScene,
    interior: BTreeSet<Cell>,
    base: u8,
    blocked: Option<&BTreeMap<Cell, u16>>,
) -> Result<PlateauPlan> {
    geometry_impl(
        doc,
        scene,
        interior,
        base,
        None,
        GeometryKind::Clip,
        GeometryAnchors {
            fixed: None,
            blocked,
        },
    )
}

pub(super) fn cut_geometry_blocked(
    doc: &MapDocument,
    scene: &MapScene,
    interior: BTreeSet<Cell>,
    base: u8,
    blocked: Option<&BTreeMap<Cell, u16>>,
) -> Result<PlateauPlan> {
    geometry_impl(
        doc,
        scene,
        interior,
        base,
        None,
        GeometryKind::Cut,
        GeometryAnchors {
            fixed: None,
            blocked,
        },
    )
}

/// Inward-facing cliffs with a lowered floor; ordinary exterior ground is
/// never included in the edits. `base` is the floor's low-ground level.
pub(crate) fn pit_geometry(
    doc: &MapDocument,
    scene: &MapScene,
    interior: BTreeSet<Cell>,
    base: u8,
) -> Result<PlateauPlan> {
    geometry_impl(
        doc,
        scene,
        interior,
        base,
        None,
        GeometryKind::ClipPit,
        GeometryAnchors::default(),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GeometryKind {
    Strict,
    Clip,
    Cut,
    ClipPit,
}

#[derive(Clone, Copy, Default)]
struct GeometryAnchors<'a> {
    fixed: Option<&'a BTreeMap<Cell, u16>>,
    blocked: Option<&'a BTreeMap<Cell, u16>>,
}

fn geometry_impl(
    doc: &MapDocument,
    scene: &MapScene,
    interior: BTreeSet<Cell>,
    base: u8,
    edge: Option<&BTreeSet<Cell>>,
    kind: GeometryKind,
    anchors: GeometryAnchors<'_>,
) -> Result<PlateauPlan> {
    let GeometryAnchors { fixed, blocked } = anchors;
    let low_inside = kind == GeometryKind::ClipPit;
    let cut = kind == GeometryKind::Cut;
    let clip = kind != GeometryKind::Strict;
    let in_map = |x, y| {
        let at = [u16::try_from(x).ok()?, u16::try_from(y).ok()?];
        doc.contains_cell(at).then_some(at)
    };
    ensure!(
        base <= MAX_CLIFF_BASE,
        tr!(
            landscape.cliffs_rise_four_levels_set_low,
            max = MAX_CLIFF_BASE
        )
    );
    ensure!(!interior.is_empty(), tr!(landscape.draw_plateau_area_first));
    let ids = scene
        .palette
        .tile_ids
        .with_context(|| tr!(landscape.no_terrain_configuration_theater))?;
    let cliff_base = ids
        .cliffs
        .cliff_set
        .with_context(|| tr!(landscape.missing_cliff_set_for_enclosure))?;
    let min = [
        interior.iter().map(|p| p[0]).min().unwrap(),
        interior.iter().map(|p| p[1]).min().unwrap(),
    ];
    let max = [
        interior.iter().map(|p| p[0]).max().unwrap(),
        interior.iter().map(|p| p[1]).max().unwrap(),
    ];
    ensure!(
        max[0] > min[0] && max[1] > min[1],
        tr!(landscape.plateau_cover_least_2_2_cells)
    );
    let mut lo = (i32::from(min[0]) - 3, i32::from(min[1]) - 3);
    let mut hi = (i32::from(max[0]) + 3, i32::from(max[1]) + 3);
    if edge.is_some() {
        lo = (lo.0.max(0), lo.1.max(0));
        hi = (
            hi.0.min(i32::from(MAX_DRAG_COORD) + 3),
            hi.1.min(i32::from(MAX_DRAG_COORD) + 3),
        );
    }
    ensure!(
        clip && hi.0 <= i32::from(MAX_DRAG_COORD) + 3 && hi.1 <= i32::from(MAX_DRAG_COORD) + 3
            || lo.0 >= 0
                && lo.1 >= 0
                && hi.0 < i32::from(MAX_CELL_SIDE)
                && hi.1 < i32::from(MAX_CELL_SIDE),
        tr!(landscape.plateau_cliff_edges_extend_beyond_grid)
    );
    let mut levels = CliffGrid::new(lo, hi, base + if low_inside { 4 } else { 0 });
    // Keep neighboring elevation tiers as fixed topological walls. Their
    // complete stamps interrupt this tier's contour and must not be treated
    // as ordinary low/high cells while closure is checked.
    if let Some(blocked) = blocked {
        for (&origin, &tile) in blocked {
            let template = &scene.palette.templates[&(tile, 0)];
            for (sub, metadata) in template.cells.iter().enumerate() {
                if metadata.is_none() {
                    continue;
                }
                let point = (
                    i32::from(origin[0]) + sub as i32 % i32::from(template.width),
                    i32::from(origin[1]) + sub as i32 / i32::from(template.width),
                );
                let Some(at) = u16::try_from(point.0)
                    .ok()
                    .zip(u16::try_from(point.1).ok())
                    .map(|(x, y)| [x, y])
                    .filter(|&at| doc.contains_cell(at))
                else {
                    continue;
                };
                if levels.index(point).is_some() {
                    levels.set(point, value(doc, scene, at).level | CliffGrid::STAMPED);
                }
            }
        }
    }
    for &[x, y] in &interior {
        levels.set(
            (i32::from(x), i32::from(y)),
            base + if low_inside { 0 } else { 4 },
        );
    }
    // Process in the same (x + y, x) order as the cliff selector without
    // allocating and sorting one coordinate per cell of the bounding box.
    let dense = (lo.0 + lo.1..=hi.0 + hi.1)
        .flat_map(|sum| (lo.0.max(sum - hi.1)..=hi.0.min(sum - lo.1)).map(move |x| (x, sum - x)));
    // A long narrow band can have a large bounding box. Every candidate
    // needs an unstamped high neighbor, and stamping cannot add one.
    let sparse = (clip && !low_inside && interior.len() * 16 < levels.cells.len()).then(|| {
        let mut candidates: Vec<_> = interior
            .iter()
            .flat_map(|&[x, y]| {
                DIRECTIONS
                    .iter()
                    .map(move |&(dx, dy, _)| (i32::from(x) - dx, i32::from(y) - dy))
            })
            .collect();
        candidates.sort_unstable_by_key(|&(x, y)| (x + y, x));
        candidates.dedup();
        candidates
    });
    let dense = sparse.is_none().then_some(dense);
    let coords = sparse
        .iter()
        .flatten()
        .copied()
        .chain(dense.into_iter().flatten());
    let mut reserved = BTreeMap::new();
    for stamps in [fixed, blocked].into_iter().flatten() {
        for (&origin, &tile) in stamps {
            let t = &scene.palette.templates[&(tile, 0)];
            for (sub, c) in t.cells.iter().enumerate() {
                if c.is_some() {
                    reserved.insert(
                        [
                            origin[0] + sub as u16 % t.width,
                            origin[1] + sub as u16 / t.width,
                        ],
                        origin,
                    );
                }
            }
        }
    }
    let mut stamped = BTreeMap::new();
    let mut cliffs = Vec::new();
    for (x, y) in coords {
        if x < 0 || y < 0 {
            continue;
        }
        if edge.is_some_and(|edge| !edge.contains(&[x as u16, y as u16])) {
            continue;
        }
        let fixed_tile = fixed
            .and_then(|fixed| fixed.get(&[x as u16, y as u16]))
            .copied();
        let state = levels.get((x, y)).unwrap();
        if fixed_tile.is_none() && state != base {
            continue;
        }
        let m = levels.facing((x, y));
        if fixed_tile.is_none() && m == 0 {
            continue;
        }
        let selected = fixed_tile
            .and_then(|tile| crate::coastal_cliffs::piece(scene, tile).map(|p| p.0 + 1))
            .or_else(|| {
                piece(
                    m,
                    levels.facing((x, y + 1)),
                    levels.facing((x + 1, y)),
                    levels.facing((x + 1, y + 1)),
                )
            });
        let Some(selected) = selected else {
            continue;
        };
        // Use the narrow member of each straight family. Larger 2-cell
        // variants can consume the following concave corner before its turn.
        let mut selected = match selected {
            5 => 8,
            15 => 18,
            23 => 26,
            35 => 38,
            n => n,
        };
        // On staircase edges the preceding face may already own a corner's
        // low cell. The stock single-cell corner completes that join without
        // replacing any part of the preceding complete template.
        if fixed_tile.is_none()
            && selected == 9
            && let Some(t) = scene.palette.templates.get(&(cliff_base + 8, 0))
            && t.cells.iter().enumerate().any(|(sub, s)| {
                s.is_some()
                    && stamped.contains_key(&[
                        (x + sub as i32 % i32::from(t.width)) as u16,
                        (y + sub as i32 / i32::from(t.width)) as u16,
                    ])
            })
        {
            selected = 34;
        }
        let tile = fixed_tile.unwrap_or(
            cliff_base
                .checked_add(selected - 1)
                .with_context(|| tr!(landscape.cliff_id_overflow))?,
        );
        ensure!(
            fixed_tile.is_some() || crate::coastal_cliffs::same_tileset(scene, cliff_base, tile),
            tr!(
                landscape.current_cliff_set_lacks_piece_selected,
                selected = selected
            )
        );
        let t = scene.palette.templates.get(&(tile, 0)).with_context(|| {
            tr!(
                landscape.missing_cliff_template_tile_piece_selected,
                tile = tile,
                selected = selected
            )
        })?;
        let raw = scene
            .catalog
            .raw_tiles
            .get(&tile)
            .copied()
            .with_context(|| tr!(landscape.cliff_template_no_matching_map_id))?;
        if fixed_tile.is_none()
            && t.cells.iter().enumerate().any(|(sub, c)| {
                c.is_some()
                    && reserved.contains_key(&[
                        x as u16 + sub as u16 % t.width,
                        y as u16 + sub as u16 / t.width,
                    ])
            })
        {
            continue;
        }
        let anchor = if fixed_tile.is_some() { base } else { state };
        let mut cells = Vec::new();
        for (sub, metadata) in t.cells.iter().enumerate() {
            let Some(metadata) = metadata else {
                continue;
            };
            ensure!(
                metadata.height == 0 || metadata.height == 4,
                tr!(landscape.cliff_template_lacks_standard_four_level)
            );
            let point = (
                x + sub as i32 % i32::from(t.width),
                y + sub as i32 / i32::from(t.width),
            );
            let level = anchor
                .checked_add(metadata.height)
                .filter(|v| *v <= MAX_CLIFF_LEVEL)
                .with_context(|| tr!(landscape.generated_cliff_exceeds_engine_positive))?;
            let at = if clip {
                let Some(at) = in_map(point.0, point.1) else {
                    // Outside subtiles affect neighboring faces but never become edits.
                    if levels.index(point).is_some() {
                        levels.set(point, level | CliffGrid::STAMPED);
                    }
                    continue;
                };
                at
            } else {
                let at = [point.0 as u16, point.1 as u16];
                doc.check_cell(at).with_context(|| {
                    tr!(landscape.cliff_reaches_map_edge_x_y, x = at[0], y = at[1])
                })?;
                at
            };
            ensure!(
                !stamped.contains_key(&at),
                tr!(
                    landscape.cliff_templates_overlap_x_y_widen,
                    x = at[0],
                    y = at[1]
                )
            );
            ensure!(
                scene.palette.images.contains_key(&TileKey {
                    tile_id: tile,
                    sub_tile: sub as u8,
                    variant: 0
                }),
                tr!(landscape.missing_cliff_subtile_assets)
            );
            cells.push((
                at,
                TerrainValue {
                    tile: raw,
                    sub: sub as u8,
                    level,
                    ..value(doc, scene, at)
                },
            ));
        }
        if clip && cells.is_empty() {
            continue;
        }
        ensure!(
            !cells.is_empty(),
            tr!(landscape.cliff_template_no_valid_subtiles)
        );
        for (at, v) in cells {
            let point = (i32::from(at[0]), i32::from(at[1]));
            ensure!(
                levels.index(point).is_some(),
                tr!(landscape.cliff_extends_beyond_outline)
            );
            levels.set(point, v.level | CliffGrid::STAMPED);
            stamped.insert(at, v);
        }
        cliffs.push(CliffStamp {
            tile,
            origin: [x as u16, y as u16],
            base: anchor,
        });
    }
    ensure!(
        clip || !cliffs.is_empty(),
        tr!(landscape.could_not_generate_cliff_boundary)
    );
    if edge.is_some() {
        return Ok(PlateauPlan {
            edits: stamped,
            overlays: BTreeMap::new(),
            cliffs,
            interior: BTreeSet::new(),
            base,
        });
    }
    for &at in &interior {
        if low_inside || clip && !doc.contains_cell(at) {
            continue;
        }
        ensure!(
            levels
                .get((i32::from(at[0]), i32::from(at[1])))
                .map(|state| state & MAX_CLIFF_LEVEL)
                == Some(base + 4),
            tr!(landscape.outline_too_narrow_continuous_plateau)
        );
    }
    // Check only unprotected height discontinuities. Equal heights and
    // stamped neighbors are valid without consulting the map boundary.
    let point_at = |index| {
        (
            lo.0 + (index % levels.width) as i32,
            lo.1 + (index / levels.width) as i32,
        )
    };
    for (i, &state) in levels.cells.iter().enumerate() {
        if state & CliffGrid::STAMPED != 0 {
            continue;
        }
        for next_index in [i + 1, i + levels.width] {
            if next_index == i + 1 && (i + 1) % levels.width == 0 {
                continue;
            }
            let Some(&next) = levels.cells.get(next_index) else {
                continue;
            };
            if next == state || next & CliffGrid::STAMPED != 0 {
                continue;
            }
            if clip {
                let (x, y) = point_at(i);
                let (nx, ny) = point_at(next_index);
                if in_map(x, y).is_none() || in_map(nx, ny).is_none() {
                    continue;
                }
            }
            anyhow::bail!(tr!(landscape.outline_cannot_closed_widen_narrow_sections));
        }
    }
    let interior = if low_inside {
        let floor: BTreeSet<_> = interior
            .into_iter()
            .filter(|&at| doc.contains_cell(at) && !stamped.contains_key(&at))
            .collect();
        ensure!(
            !floor.is_empty(),
            tr!(landscape.pit_contains_no_usable_flat_ground)
        );
        floor
    } else if clip {
        interior
            .into_iter()
            .filter(|&at| doc.contains_cell(at))
            .collect()
    } else {
        interior
    };
    let mut edits = stamped;
    for &at in &interior {
        let level = if low_inside { base } else { base + 4 };
        if let Entry::Vacant(entry) = edits.entry(at) {
            let old = value(doc, scene, at);
            // An island needs dry high ground inside its cliff walls.
            let next = if !low_inside && crate::shore_tools::flat_water(scene, old) {
                crate::cliff_authoring::clear(scene, old, level)?
            } else {
                TerrainValue { level, ..old }
            };
            if !cut || next != old {
                entry.insert(next);
            }
        }
    }

    Ok(PlateauPlan {
        edits,
        overlays: BTreeMap::new(),
        cliffs,
        interior,
        base,
    })
}

pub(crate) fn validate(
    doc: &MapDocument,
    scene: &MapScene,
    edits: &BTreeMap<Cell, TerrainValue>,
    base: u8,
    existing: bool,
) -> Result<()> {
    validate_impl(doc, scene, edits, base, existing, false)
}

/// A newly enclosed plateau flattens ordinary ground of differing elevations.
/// Special templates and occupied cells retain the usual protection.
pub(crate) fn validate_polyline(
    doc: &MapDocument,
    scene: &MapScene,
    edits: &BTreeMap<Cell, TerrainValue>,
    base: u8,
) -> Result<()> {
    validate_impl(doc, scene, edits, base, false, true)
}

fn validate_impl(
    doc: &MapDocument,
    scene: &MapScene,
    edits: &BTreeMap<Cell, TerrainValue>,
    base: u8,
    existing: bool,
    flatten: bool,
) -> Result<()> {
    ensure!(
        base <= MAX_CLIFF_BASE,
        tr!(landscape.low_ground_outside_valid_cliff_base)
    );
    let ids = scene
        .palette
        .tile_ids
        .with_context(|| tr!(landscape.no_terrain_configuration_theater))?;
    let mut checked_shore = BTreeSet::new();
    for (&at, v) in edits {
        doc.check_cell(at)?;
        let old = value(doc, scene, at);
        if existing && old == *v {
            continue;
        }
        let tile = scene.palette.raw_ids.get(&old.tile).copied();
        let geometry = tile
            .and_then(|tile| scene.palette.templates.get(&(tile, 0)))
            .and_then(|t| t.cells.get(usize::from(old.sub)))
            .and_then(|s| *s);
        let morphable = tile.is_some_and(|t| {
            scene.palette.morphable.contains(&t)
                || i32::from(t) == ids.clear
                || ids.ramp_base >= 0 && (ids.ramp_base..ids.ramp_base + 20).contains(&i32::from(t))
                || ids.ramp_smooth >= 0
                    && (ids.ramp_smooth..ids.ramp_smooth + 12).contains(&i32::from(t))
        });
        let cliff =
            existing && tile.is_some_and(|t| crate::coastal_cliffs::piece(scene, t).is_some());
        let water = crate::shore_tools::wet(scene, old) && {
            let new_tile = crate::shore_tools::id(scene, *v);
            let new_cliff =
                new_tile.is_some_and(|t| crate::coastal_cliffs::piece(scene, t).is_some());
            // Shore pieces keep the existing base-height cliff replacement rule.
            // Open water can also become dry high ground or a lowered pool floor.
            (old.level == base && new_cliff)
                || (crate::shore_tools::flat_water(scene, old)
                    && (new_cliff
                        || new_tile.is_some_and(|t| i32::from(t) == ids.clear)
                        || (v.tile, v.sub) == (old.tile, old.sub)))
        };
        ensure!(
            (if flatten {
                old.level <= MAX_CLIFF_LEVEL
            } else if existing {
                (base..=base + 4).contains(&old.level)
            } else {
                old.level == base
            }) && (morphable && geometry.is_some_and(|s| existing || s.slope == 0)
                || cliff
                || water),
            tr!(
                landscape.terrain_x_y_flat_editable_same,
                x = at[0],
                y = at[1]
            )
        );
        ensure!(
            doc.overlay(at).0 == NO_OVERLAY_ID,
            tr!(
                landscape.overlay_occupies_x_y_plateau_left,
                x = at[0],
                y = at[1]
            )
        );
        ensure!(
            v.level <= MAX_CLIFF_LEVEL,
            tr!(landscape.plateau_exceeds_engine_positive_height)
        );
        if let Some(tile) = tile.filter(|&t| crate::shore_tools::shore(scene, t))
            && old != *v
            && !checked_shore.contains(&at)
        {
            for (p, expected) in crate::shore_tools::existing_shore(doc, scene, at, tile, old)? {
                ensure!(
                    edits.get(&p).is_some_and(|&next| next != expected),
                    tr!(
                        landscape.split_shore_template_avoid_shore_x,
                        x = p[0],
                        y = p[1]
                    )
                );
                checked_shore.insert(p);
            }
        }
    }
    for record in doc
        .records()
        .values()
        .filter(|r| !matches!(r.section.as_str(), "Waypoints" | "Smudge"))
    {
        for at in crate::placement::footprint(scene, record)? {
            ensure!(
                !edits.contains_key(&at) || existing && edits[&at] == value(doc, scene, at),
                tr!(
                    landscape.object_building_occupies_x_y_plateau,
                    x = at[0],
                    y = at[1]
                )
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
