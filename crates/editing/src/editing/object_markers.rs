//! Document-space geometry is cached on edit. Project and pick before painting
//! so that hover feedback, selection, dragging and mission picking agree.
use super::*;
use crate::camera::MapCamera;
pub use badge::{MarkerBadge, MarkerIcon};
use egui::{Painter, Pos2, Rect, Vec2, vec2};
pub use layout::MarkerLabels;
use paint::Badge;
pub(super) use paint::INK;

mod badge;
mod layout;
mod paint;

pub(super) fn cell_center(at: Cell, level: u8) -> Pos2 {
    let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], level);
    egui::pos2(x + 30., y + 15.)
}

pub(super) fn waypoint_preview(
    painter: &Painter,
    labels: &mut MarkerLabels,
    at: Pos2,
    number: &str,
    start: bool,
    color: Color32,
) {
    waypoint_group_preview(painter, labels, at, &[(number, start)], color);
}

pub(super) fn waypoint_group_preview(
    painter: &Painter,
    labels: &mut MarkerLabels,
    at: Pos2,
    group: &[(&str, bool)],
    color: Color32,
) {
    if group.is_empty() || !labels.viewport.contains(at) {
        return;
    }
    let mut badges: Vec<_> = group
        .iter()
        .map(|&(number, start)| Badge::measure(painter, number, start))
        .collect();
    labels.reserve(Rect::from_center_size(at, Vec2::splat(10.)));
    let bounds = Badge::layout(&mut badges, labels, at, true);
    if let Some(rect) = bounds {
        labels.leader(painter, at, rect.clamp(at), color);
    }
    paint::anchor(painter, at, color, true);
    if let Some(rect) = bounds {
        let grouped = badges.len() > 1;
        if grouped {
            paint::group(painter, rect, &badges, color);
        }
        for badge in badges {
            badge.paint(painter, color, !grouped, grouped);
        }
    }
}

pub(super) fn preview_handle(painter: &Painter, at: Pos2, zoom: f32, color: Color32) {
    let rect = Rect::from_center_size(at, Vec2::splat((10. * zoom).clamp(6., 10.)));
    painter.rect_filled(rect.expand(1.), 2., paint::INK);
    painter.rect_filled(rect, 1., color);
}

pub(super) fn preview_tag(
    painter: &Painter,
    labels: &mut MarkerLabels,
    at: Pos2,
    sprite: Option<Rect>,
    subject: MarkerIcon,
    number: Option<&str>,
    tag: &str,
) {
    if !labels.viewport.contains(at) {
        return;
    }
    let anchor = Rect::from_center_size(at, Vec2::splat(12.));
    labels.reserve(anchor);
    let badge = MarkerBadge::place(painter, labels, anchor, sprite, number, tag, false);
    MarkerBadge::tag_pin(painter, labels, at, badge.as_ref(), true);
    if let Some(badge) = badge {
        badge.paint_tag(painter, subject, false);
    }
}

pub struct Marker {
    pub id: u64,
    pub cell: Cell,
    pub origin: egui::Pos2,
    /// Counts before this record, split by object/waypoint visibility.
    pub slots: [usize; 2],
    pub waypoint: bool,
    pub player_start: bool,
    occupants: [usize; 2],
    pub label: String,
    pub image: Option<Arc<ra2_map_assets::assets::DecodedImage>>,
    pub image_rect: Option<egui::Rect>,
}
#[derive(Default)]
pub(crate) struct MarkerCache {
    pub markers: Vec<Marker>,
    pub(super) player_slots: ra2_map_document::player_starts::PlayerSlots,
    /// (Number, marker index) in numeric order for the palette and placement tool.
    waypoints: Vec<(u32, usize)>,
    pub owners: HashMap<u64, u64>,
}
impl MarkerCache {
    pub(super) fn waypoint_count(&self) -> usize {
        self.waypoints.len()
    }

    pub(super) fn waypoint_at_row(&self, row: usize) -> &Marker {
        &self.markers[self.waypoints[row].1]
    }

    pub(super) fn waypoint(&self, number: u32) -> Option<&Marker> {
        let index = self
            .waypoints
            .binary_search_by_key(&number, |&(n, _)| n)
            .ok()?;
        Some(self.waypoint_at_row(index))
    }

    // MaxPlayers alone can turn existing mission waypoints into player starts.
    // Include both existing lines and newly authored fields on commit and undo.
    pub(super) fn affected_by(doc: &MapDocument, target: &Target) -> bool {
        match target {
            Target::Record(_) | Target::Terrain(_) | Target::Overlay(_) => true,
            Target::IniLine(index) => doc.base.raw.lines.get(*index).is_some_and(|line| {
                line.section == "Basic" && line.key.as_deref() == Some("MaxPlayers")
            }),
            Target::IniNew(section, key) => section == "Basic" && key == "MaxPlayers",
        }
    }

    pub fn new(
        scene: &MapScene,
        doc: Option<&MapDocument>,
        records: &BTreeMap<u64, Record>,
    ) -> Self {
        let Some(doc) = doc else {
            return Self::default();
        };
        let player_slots = ra2_map_document::player_starts::PlayerSlots::read(doc);
        let starts = player_slots.including([]);
        #[derive(Default)]
        struct Stack {
            occupants: [usize; 2],
            next: [usize; 2],
            has_start: bool,
        }
        let mut stacks = HashMap::<Cell, Stack>::new();
        let mut sorted: Vec<_> = records
            .iter()
            .filter_map(|(&id, r)| {
                let at = r.cell()?;
                let stack = stacks.entry(at).or_default();
                let waypoint = r.section == "Waypoints";
                stack.occupants[usize::from(waypoint)] += 1;
                let number = if waypoint { waypoint_number(r) } else { 0 };
                let start = waypoint && u8::try_from(number).is_ok_and(|n| starts.contains(&n));
                stack.has_start |= start;
                Some((id, r, at, number, start))
            })
            .collect();
        // Preserve object draw order. Keep each cell's waypoint numbers together,
        // with player starts taking first choice of available label space.
        sorted.sort_by_key(|(_, r, at, number, _)| {
            let depth = u32::from(at[0]) + u32::from(at[1]);
            match r.section.as_str() {
                "Smudge" => (0, depth, 0, 0),
                "Waypoints" => (
                    if stacks[at].has_start { 2 } else { 3 },
                    depth,
                    at[0],
                    *number,
                ),
                _ => (1, depth, 0, 0),
            }
        });
        let mut waypoints = Vec::new();
        let markers: Vec<_> = sorted
            .into_iter()
            .enumerate()
            .map(|(index, (id, record, at, number, player_start))| {
                let ground = terrain_tools::value(doc, scene, at);
                let origin = cell_center(at, ground.level);
                let waypoint = record.section == "Waypoints";
                if waypoint {
                    waypoints.push((number, index));
                }
                let stack = stacks.get_mut(&at).unwrap();
                let slots = stack.next;
                stack.next[usize::from(waypoint)] += 1;
                let label = record.type_id();
                let appearance = if waypoint {
                    None
                } else {
                    scene.object_sprite_for_record(record)
                };
                let image = appearance.map(|a| {
                    let facing = record
                        .fields()
                        .get(if record.section == "Infantry" { 7 } else { 5 })
                        .and_then(|s| s.parse::<u8>().ok())
                        .unwrap_or(0);
                    a.image_at(facing, at).clone()
                });
                let image_rect = appearance.zip(image.as_ref()).map(|(appearance, image)| {
                    let z = terrain_tools::preview_object_world_z(
                        scene,
                        at,
                        ra2_map_scene::visual::object_on_bridge(record),
                        |at| terrain_tools::value(doc, scene, at),
                        |at| doc.overlay(at).0,
                    );
                    let point = ra2_map_scene::visual::object_anchor(record, appearance, z);
                    let position = ra2_map_scene::visual::sprite_position(point, image);
                    egui::Rect::from_min_size(
                        position,
                        egui::vec2(image.info.width as f32, image.info.height as f32),
                    )
                });
                let label = if waypoint {
                    label
                } else {
                    scene.catalog.object_label(&label).into_owned()
                };
                Marker {
                    id,
                    cell: at,
                    origin,
                    slots,
                    waypoint,
                    player_start,
                    occupants: stack.occupants,
                    label,
                    image,
                    image_rect,
                }
            })
            .collect();
        waypoints.sort_unstable();
        let identities: HashMap<_, _> = records
            .iter()
            .map(|(&id, r)| ((r.section.as_str(), r.key.as_str()), id))
            .collect();
        let owners = scene
            .visual
            .owners
            .iter()
            .filter_map(|(&id, (section, key))| {
                identities
                    .get(&(section.as_str(), key.as_str()))
                    .map(|&current| (id, current))
            })
            .collect();
        Self {
            markers,
            player_slots,
            waypoints,
            owners,
        }
    }
}

// Imported maps can contain noncanonical keys. Keep those visible verbatim,
// but don't mistake them for a player start or a placement-tool number.
fn waypoint_number(record: &Record) -> u32 {
    let key = &record.key;
    if key.starts_with('+') || (key.len() > 1 && key.starts_with('0')) {
        return u32::MAX;
    }
    key.parse().unwrap_or(u32::MAX)
}

impl Marker {
    // Overlapping objects get individual handles in a row below their shared
    // cell. A lone sprite can be picked directly and needs no idle decoration.
    fn handle(&self, origin: Pos2, waypoints_visible: bool) -> Option<Pos2> {
        let [objects, waypoints] = self.occupants;
        if objects > 1 || (waypoints_visible && waypoints > 0) {
            let slot = self.slots[0] as f32 - (objects as f32 - 1.) * 0.5;
            Some(origin + vec2(slot * 14., 14.))
        } else {
            self.image.is_none().then_some(origin)
        }
    }
}

#[derive(Default)]
struct Pick {
    id: Option<u64>,
    distance_sq: f32,
}

impl Pick {
    fn consider(&mut self, id: u64, distance_sq: f32, radius: f32, selected: Option<u64>) {
        if distance_sq <= radius * radius
            && (self.id.is_none()
                || distance_sq < self.distance_sq
                || (distance_sq == self.distance_sq && selected == Some(id)))
        {
            self.id = Some(id);
            self.distance_sq = distance_sq;
        }
    }
}

/// One anchor and connector per cell. Each number still has its own hit area.
struct Pin<'a> {
    group: &'a [Marker],
    origin: Pos2,
    badges: std::ops::Range<usize>,
    selected: Option<u64>,
    bounds: Option<Rect>,
}

impl Pin<'_> {
    fn anchor_id(&self) -> u64 {
        self.selected.unwrap_or(self.group[0].id)
    }

    fn contains(&self, hit: Option<u64>) -> bool {
        hit.is_some_and(|id| self.group.iter().any(|m| m.id == id))
    }

    fn color(&self) -> Color32 {
        paint::waypoint_color(self.group[0].player_start, self.selected.is_some())
    }

    fn paint(&self, painter: &Painter, badges: &[Badge], hit: Option<u64>) {
        let focused = self.selected.is_some() || hit.is_some();
        let color = self.color();
        paint::anchor(painter, self.origin, color, focused);
        let Some(rect) = self.bounds else { return };
        let items = &badges[self.badges.clone()];
        let grouped = items.len() > 1;
        if grouped {
            paint::group(painter, rect, items, color);
        }
        for (marker, badge) in self.group.iter().zip(items) {
            let selected = self.selected == Some(marker.id);
            let color = paint::waypoint_color(marker.player_start, selected);
            badge.paint(painter, color, selected || hit == Some(marker.id), grouped);
        }
    }
}

impl Editor {
    pub fn markers(
        &self,
        painter: &Painter,
        scene: &MapScene,
        rect: Rect,
        camera: &MapCamera,
        pointer: Option<Pos2>,
    ) -> Option<u64> {
        self.draw_markers(
            painter,
            scene,
            &mut MarkerLabels::new(rect),
            camera,
            pointer,
        )
    }

    pub fn draw_markers(
        &self,
        painter: &Painter,
        scene: &MapScene,
        labels: &mut MarkerLabels,
        camera: &MapCamera,
        pointer: Option<Pos2>,
    ) -> Option<u64> {
        let doc = self.document()?;
        let rect = labels.viewport;
        let world = camera.world_rect(rect);
        let zoom = camera.zoom;
        let project = |point: Pos2| rect.min + (point - world.min) * zoom;
        let generator = self.local_generator_cells(scene);
        let cleared = self.local_generator_cleared(scene);
        let generator_preview = generator.is_some();
        for &at in generator.unwrap_or(&self.gesture.feedback) {
            let removes = cleared.is_some_and(|cells| cells.contains(&at));
            let center = project(cell_center(at, terrain_tools::value(doc, scene, at).level));
            if rect.expand(50.).contains(center) {
                let points = [[0., -15.], [30., 0.], [0., 15.], [-30., 0.]]
                    .map(|[x, y]| center + vec2(x, y) * zoom);
                painter.add(egui::Shape::convex_polygon(
                    points.to_vec(),
                    if removes {
                        Color32::from_rgba_unmultiplied(255, 140, 30, 95)
                    } else if generator_preview {
                        Color32::from_rgba_unmultiplied(30, 210, 255, 18)
                    } else {
                        Color32::from_rgba_unmultiplied(70, 220, 180, 55)
                    },
                    egui::Stroke::new(
                        1.,
                        if removes {
                            Color32::from_rgb(255, 160, 50)
                        } else if generator_preview {
                            Color32::from_rgb(90, 235, 255)
                        } else {
                            Color32::LIGHT_GREEN
                        },
                    ),
                ));
            }
        }

        let pointer = pointer.filter(|p| rect.contains(*p));
        let [_, objects, waypoints] = self.layers;
        let mut pins = Vec::new();
        let mut badges = Vec::new();
        let mut object_handles = Vec::new();
        let mut anchors = Pick::default();
        let mut handles = Pick::default();
        let mut nearby = Pick::default();
        let cache = &self.marker_cache;
        let (sprites, numbers) = cache
            .markers
            .split_at(cache.markers.len() - cache.waypoints.len());
        if waypoints {
            for group in numbers.chunk_by(|a, b| a.cell == b.cell) {
                let first = &group[0];
                let origin = project(first.origin);
                if !rect.contains(origin) {
                    continue;
                }
                labels.reserve(Rect::from_center_size(origin, Vec2::splat(10.)));
                let start = badges.len();
                badges.extend(
                    group
                        .iter()
                        .map(|m| Badge::measure(painter, &self.records[&m.id].key, m.player_start)),
                );
                let selected = self.selected.filter(|id| group.iter().any(|m| m.id == *id));
                let pin = Pin {
                    group,
                    origin,
                    badges: start..badges.len(),
                    selected,
                    bounds: None,
                };
                if let Some(p) = pointer {
                    anchors.consider(pin.anchor_id(), p.distance_sq(origin), 7., self.selected);
                }
                pins.push(pin);
            }
        }
        if objects {
            for marker in sprites {
                let origin = project(marker.origin);
                if let Some(handle) = marker.handle(origin, waypoints)
                    && (rect.contains(origin) || rect.expand(6.).contains(handle))
                {
                    object_handles.push((marker.id, origin, handle));
                }
                if let Some(p) = pointer {
                    nearby.consider(
                        marker.id,
                        p.distance_sq(origin),
                        (13. * zoom).clamp(5., 13.),
                        self.selected,
                    );
                }
            }
        }

        // All fixed anchors are now known. Keep the resolved handle positions
        // for picking and the focus frame around objects without a sprite.
        for (id, origin, handle) in &mut object_handles {
            *handle = labels.place_handle(*origin, *handle);
            if let Some(p) = pointer {
                handles.consider(*id, p.distance_sq(*handle), 7., self.selected);
            }
        }

        // Use the same measured rectangles for hit testing and rendering.
        // Keep placement stable as the pointer moves from a pin to its number.
        let mut number_hit = None;
        for pin in &mut pins {
            let required = pin.selected.is_some() || anchors.id == Some(pin.anchor_id());
            pin.bounds = Badge::layout(
                &mut badges[pin.badges.clone()],
                labels,
                pin.origin,
                required,
            );
            // If the group cannot fit, keep the active number accessible even
            // when the full grid would cover the anchor or exceed the canvas.
            if pin.bounds.is_none() && required && pin.group.len() > 1 {
                let index = pin
                    .group
                    .iter()
                    .position(|m| Some(m.id) == pin.selected)
                    .unwrap_or(0);
                let start = pin.badges.start + index;
                pin.badges = start..start + 1;
                pin.group = &pin.group[index..=index];
                pin.bounds =
                    Badge::layout(&mut badges[pin.badges.clone()], labels, pin.origin, true);
            }
            if let Some(rect) = pin.bounds
                && let Some(p) = pointer.filter(|p| rect.contains(*p))
                && let Some(index) = badges[pin.badges.clone()]
                    .iter()
                    .position(|b| b.rect.contains(p))
            {
                number_hit = Some(pin.group[index].id);
            }
        }
        let hit = number_hit
            .or(anchors.id)
            .or(handles.id)
            .or_else(|| {
                // The scene's depth/alpha sample resolves overlapping sprites,
                // including bridge offsets, infantry subcells and occlusion.
                let p = pointer.filter(|_| objects)?;
                let owner = scene
                    .visual
                    .sample(camera.world_point(rect, p), self.view_options())
                    .1?;
                self.marker_cache.owners.get(&owner).copied()
            })
            .or(nearby.id);

        for &(id, origin, handle) in &object_handles {
            paint::object_handle(
                painter,
                origin,
                handle,
                zoom,
                hit == Some(id),
                self.selected == Some(id),
            );
        }
        // Draw the active connector last so it can be followed through dense clusters.
        let mut active = None;
        for (index, pin) in pins.iter().enumerate() {
            if pin.contains(hit) {
                active = Some(index);
            } else if let Some(rect) = pin.bounds {
                labels.leader(painter, pin.origin, rect.clamp(pin.origin), pin.color());
            }
        }
        if let Some(index) = active
            && let Some(rect) = pins[index].bounds
        {
            let origin = pins[index].origin;
            labels.leader(painter, origin, rect.clamp(origin), Color32::WHITE);
        }
        if objects && (hit.is_some() || self.selected.is_some()) {
            for marker in sprites
                .iter()
                .filter(|m| Some(m.id) == hit || Some(m.id) == self.selected)
            {
                let bounds = if let Some(r) = marker.image_rect {
                    Rect::from_min_size(project(r.min), r.size() * zoom)
                } else if let Some((_, _, handle)) =
                    object_handles.iter().find(|(id, _, _)| *id == marker.id)
                {
                    Rect::from_center_size(*handle, Vec2::splat(10.))
                } else {
                    continue;
                };
                if bounds.intersects(rect) {
                    let category = editing_ui::category(Some(&self.records[&marker.id].section));
                    paint::object_focus(
                        painter,
                        labels,
                        bounds,
                        category,
                        &marker.label,
                        self.selected == Some(marker.id),
                    );
                }
            }
        }
        // Neighboring diamonds can overlap at low zoom. Keep the focused
        // one and its label above the rest without sorting every frame.
        for (index, pin) in pins.iter().enumerate() {
            if Some(index) != active {
                pin.paint(painter, &badges, None);
            }
        }
        if let Some(index) = active {
            pins[index].paint(painter, &badges, hit);
        }
        hit
    }
}
