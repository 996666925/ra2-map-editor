//! Map-owned UI preview. Only geometry explicitly edited by the user is written.
//!
//! Layout follows the production engine's integer flow and anchor functions. This
//! interface has no game BitFont or CSF: text metrics are estimates and dynamic
//! values are labelled placeholders. Art uses its original dimensions for
//! automatic axes and fills the resolved component rectangle.
//! Editor adornments never contribute to layout or get saved into the INI.
use super::canvas::PREVIEW_ONLY_ID;
use super::*;
use ra2_map_assets::{mission_resources::MissionResources, ui_art::ArtPreview};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct PreviewArt {
    entries: HashMap<String, PreviewPicture>,
}

struct PreviewPicture {
    preview: ArtPreview,
    texture: Option<egui::TextureHandle>,
}

impl PreviewArt {
    pub(super) fn status(&self) -> (usize, usize) {
        (
            self.entries
                .values()
                .filter(|p| matches!(p.preview, ArtPreview::Pending))
                .count(),
            self.entries
                .values()
                .filter(|p| matches!(p.preview, ArtPreview::Unavailable))
                .count(),
        )
    }
    /// Freeze the async results for this frame so layout and paint see the same
    /// intrinsic size. Textures share the picker's revision-aware bounded cache.
    pub(super) fn read(
        ctx: &egui::Context,
        draft: &Draft,
        resources: Option<&MissionResources>,
    ) -> Self {
        let mut out = Self::default();
        let images = art_preview::Images::new(ctx, resources);
        for part in &draft.parts {
            if !matches!(kind(part).to_ascii_lowercase().as_str(), "image" | "button") {
                continue;
            }
            let Some(name) = field(part, "Art").map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            if let std::collections::hash_map::Entry::Vacant(entry) =
                out.entries.entry(name.to_ascii_lowercase())
                && let Some(preview) = images.request(ctx, name)
            {
                let texture = match &preview {
                    ArtPreview::Ready(image) => Some(images.texture(ctx, name, &image.image)),
                    _ => None,
                };
                entry.insert(PreviewPicture { preview, texture });
            }
        }
        out
    }

    fn picture(&self, part: &Part) -> Option<&PreviewPicture> {
        self.entries
            .get(&field(part, "Art")?.trim().to_ascii_lowercase())
    }

    fn natural(&self, part: &Part) -> Option<egui::Vec2> {
        // Insertion and snapping also measure before the first canvas frame.
        if field(part, "Art").is_some_and(|name| name.trim().eq_ignore_ascii_case(DEFAULT_ART)) {
            return Some(egui::Vec2::from(
                ra2_map_assets::ui_art::default_image()
                    .original_size
                    .map(|n| n as f32),
            ));
        }
        match &self.picture(part)?.preview {
            ArtPreview::Ready(image) => Some(egui::vec2(
                image.original_size[0] as f32,
                image.original_size[1] as f32,
            )),
            _ => None,
        }
    }

    pub(super) fn size(&self, draft: &Draft, index: usize, depth: usize) -> egui::Vec2 {
        preview_size_with_art(draft, index, depth, self)
    }

    pub(super) fn natural_size(&self, draft: &Draft, index: usize) -> egui::Vec2 {
        let mut natural = draft.clone();
        natural.parts[index].fields.retain(|(key, _)| {
            !key.eq_ignore_ascii_case("Width") && !key.eq_ignore_ascii_case("Height")
        });
        self.size(&natural, index, 0)
    }

    pub(super) fn art_status(&self, part: &Part) -> &'static str {
        if !matches!(kind(part).to_ascii_lowercase().as_str(), "image" | "button")
            || field(part, "Art").is_none_or(|name| name.trim().is_empty())
        {
            return "not_used";
        }
        match self.picture(part).map(|picture| &picture.preview) {
            Some(ArtPreview::Ready(_)) => "ready",
            Some(ArtPreview::Pending) => "pending",
            Some(ArtPreview::Unavailable) => "unavailable",
            None => "not_loaded",
        }
    }

    pub(super) fn component_rect(
        &self,
        draft: &Draft,
        index: usize,
        screen: egui::Vec2,
    ) -> anyhow::Result<egui::Rect> {
        let part = &draft.parts[index];
        let area = egui::Rect::from_min_size(egui::Pos2::ZERO, screen);
        if let Some(parent) = &part.parent {
            let parent = draft.component_index(parent)?;
            let origin = root_rect(&draft.parts[parent], self.size(draft, parent, 0), area, 1.).min;
            let rect = preview_group_children_with_art(draft, parent, 0, self)
                .0
                .into_iter()
                .find(|(child, _)| *child == index)
                .map(|(_, rect)| rect)
                .context("Component is not in its parent flow")?;
            Ok(rect.translate(origin.to_vec2()))
        } else {
            Ok(root_rect(part, self.size(draft, index, 0), area, 1.))
        }
    }

    fn paint(&self, painter: &egui::Painter, part: &Part, rect: egui::Rect) -> bool {
        let Some(picture) = self.picture(part) else {
            return false;
        };
        let Some(texture) = &picture.texture else {
            return false;
        };
        // Layout has already applied the anchor, per-axis overrides and zoom.
        painter.image(
            texture.id(),
            rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            egui::Color32::WHITE,
        );
        true
    }
}

// vera20k-core is GPU-free and does not export the client's ui module.
// Keep these small integer kernels aligned with ui/field_layout.rs:63-80,
// 111-132 and ui/added_parts.rs:141-168, without adding a game-client dependency.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Along {
    #[default]
    Start,
    Middle,
    End,
}

#[derive(Clone, Copy, Default)]
struct Hold {
    x: Along,
    y: Along,
}

impl Hold {
    fn named(word: &str) -> Option<Self> {
        use Along::{End, Middle, Start};
        [
            ("TopLeft", Start, Start),
            ("Top", Middle, Start),
            ("TopRight", End, Start),
            ("Left", Start, Middle),
            ("Middle", Middle, Middle),
            ("Right", End, Middle),
            ("BottomLeft", Start, End),
            ("Bottom", Middle, End),
            ("BottomRight", End, End),
        ]
        .into_iter()
        .find(|(name, _, _)| name.eq_ignore_ascii_case(word))
        .map(|(_, x, y)| Self { x, y })
    }
}

fn dynamic_value(value: &str) -> Option<&'static str> {
    [
        "Credits", "Power", "Drain", "Name", "Time", "Kills", "Losses",
    ]
    .into_iter()
    .find(|name| name.eq_ignore_ascii_case(value))
}

fn anchored_axis(along: Along, extent: i32, offset: i32, size: i32) -> i32 {
    match along {
        Along::Start => offset,
        Along::Middle => ((extent - size) / 2).saturating_add(offset),
        Along::End => extent.saturating_sub(size).saturating_sub(offset),
    }
}

/// Re-express the same logical rectangle relative to a different screen anchor.
/// Integer centering must match root_rect, including odd or oversized parts.
pub(super) fn change_anchor(
    part: &mut Part,
    name: &str,
    size: egui::Vec2,
    screen: egui::Vec2,
) -> bool {
    if field(part, "Hold")
        .unwrap_or("TopLeft")
        .eq_ignore_ascii_case(name)
    {
        return false;
    }
    let Some(next) = Hold::named(name) else {
        return false;
    };
    let previous = hold(part);
    let mut offsets = [0; 2];
    for (axis, key, old, new) in [(0, "X", previous.x, next.x), (1, "Y", previous.y, next.y)] {
        let extent = screen[axis].round() as i32;
        let size = (size[axis].round() as i32).max(1);
        let pos = anchored_axis(old, extent, number(part, key, -FAR).unwrap_or(0), size);
        let offset = match new {
            Along::Start => pos,
            Along::Middle => pos - (extent - size) / 2,
            Along::End => extent - size - pos,
        };
        // Changing anchors must never clamp a valid existing position. Check
        // both axes before writing, including when only the second overflows.
        if !(-FAR..=FAR).contains(&offset) {
            return false;
        }
        offsets[axis] = offset;
    }
    let original = part.clone();
    for (key, offset) in ["X", "Y"].into_iter().zip(offsets) {
        write_geometry(part, &original, key, offset as f32, 0.0);
    }
    *field_mut_or_insert(part, "Hold", "TopLeft") = name.into();
    true
}

const GESTURE_ACTIVE_ID: &str = "map-interface-preview-gesture-active";

/// Read after painting the canvas. True only while a geometry drag/resize is
/// active with the primary button held. The parent owns draft/map undo grouping.
pub(super) fn preview_gesture_active(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.pointer.primary_down())
        && ctx
            .data(|d| d.get_temp::<bool>(egui::Id::unique(GESTURE_ACTIVE_ID)))
            .unwrap_or(false)
}

fn set_gesture_active(ctx: &egui::Context, active: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(GESTURE_ACTIVE_ID), active));
}
const FAR: i32 = GEOMETRY_LIMIT;
const FONT_HEIGHT: f32 = 12.0;
const BLUE: egui::Color32 = crate::ui_theme::ACCENT;
const INK: egui::Color32 = egui::Color32::from_rgb(219, 210, 157);
const GUIDE: egui::Color32 = egui::Color32::from_rgb(90, 102, 113);

// match_layout::whole_number/number_in: invalid numbers use the parser's
// fallback; valid numbers are clamped, including zero and negative sizes.
fn number(part: &Part, key: &str, min: i32) -> Option<i32> {
    let text = field(part, key)?.trim();
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<i32>().ok().map(|n| n.clamp(min, FAR))
}

fn kind(part: &Part) -> &str {
    field(part, "Type").unwrap_or("").trim()
}

fn is_group(part: &Part) -> bool {
    matches!(kind(part).to_ascii_lowercase().as_str(), "row" | "column")
}

fn is_leaf(part: &Part) -> bool {
    matches!(
        kind(part).to_ascii_lowercase().as_str(),
        "text" | "button" | "image" | "bar" | "list"
    )
}

fn hold(part: &Part) -> Hold {
    field(part, "Hold")
        .and_then(|word| Hold::named(word.trim()))
        .unwrap_or_default()
}

fn display_label(part: &Part) -> String {
    if kind(part).eq_ignore_ascii_case("Text")
        && let Some(value) = field(part, "Value").and_then(|v| dynamic_value(v.trim()))
    {
        return format!("[{value}]");
    }
    field(part, "Label")
        .or_else(|| {
            kind(part)
                .eq_ignore_ascii_case("Button")
                .then(|| field(part, "Command"))
                .flatten()
        })
        .unwrap_or("")
        .trim()
        .to_owned()
}

/// Known intrinsic sizes only. Images and lists cannot invent content or size.
/// Text/button line height is an explicitly approximate authoring fallback.
pub(super) fn preview_default_size(kind: &str) -> egui::Vec2 {
    match kind.to_ascii_lowercase().as_str() {
        "bar" => egui::vec2(100.0, 8.0),
        "button" => egui::vec2(10.0, FONT_HEIGHT + 4.0),
        "text" => egui::vec2(0.0, FONT_HEIGHT),
        _ => egui::Vec2::ZERO,
    }
}

/// Natural text width is approximate until the caller supplies game font/CSF
/// resources. Explicit sizes, child flow and anchor placement use engine rules.
#[cfg(test)]
pub(super) fn preview_size(draft: &Draft, index: usize, depth: usize) -> egui::Vec2 {
    preview_size_with_art(draft, index, depth, &PreviewArt::default())
}

fn preview_size_with_art(
    draft: &Draft,
    index: usize,
    depth: usize,
    art: &PreviewArt,
) -> egui::Vec2 {
    let Some(part) = draft.parts.get(index) else {
        return egui::Vec2::ZERO;
    };
    let natural = if is_group(part) {
        if depth > 8 {
            egui::Vec2::ZERO
        } else {
            preview_group_children_with_art(draft, index, depth + 1, art).1
        }
    } else {
        let picture = matches!(kind(part).to_ascii_lowercase().as_str(), "image" | "button")
            .then(|| art.natural(part))
            .flatten();
        let mut size = picture.unwrap_or_else(|| preview_default_size(kind(part)));
        if picture.is_none()
            && matches!(kind(part).to_ascii_lowercase().as_str(), "text" | "button")
        {
            // No font/CSF provider exists in the retained preview signature.
            size.x += display_label(part)
                .chars()
                .map(|c| if c.is_ascii() { 6.0 } else { 12.0 })
                .sum::<f32>();
        }
        size
    };
    egui::vec2(
        number(part, "Width", 1).map_or(natural.x, |v| v as f32),
        number(part, "Height", 1).map_or(natural.y, |v| v as f32),
    )
}

/// A child has its own Width/Height, but X/Y/Hold never enter group flow.
/// The production parser rejects nested groups and CameoGrid here, and allows
/// Image/Bar/List as well as Text/Button (match_layout.rs read_added).
#[cfg(test)]
pub(super) fn preview_group_children(
    draft: &Draft,
    index: usize,
    depth: usize,
) -> (Vec<(usize, egui::Rect)>, egui::Vec2) {
    preview_group_children_with_art(draft, index, depth, &PreviewArt::default())
}

fn preview_group_children_with_art(
    draft: &Draft,
    index: usize,
    depth: usize,
    art: &PreviewArt,
) -> (Vec<(usize, egui::Rect)>, egui::Vec2) {
    let Some(group) = draft.parts.get(index).filter(|part| is_group(part)) else {
        return (Vec::new(), egui::Vec2::ZERO);
    };
    let mut seen = HashSet::new();
    let members: Vec<_> = group
        .children
        .iter()
        .filter_map(|name| {
            draft.parts.iter().position(|part| {
                part.name.eq_ignore_ascii_case(name)
                    || part
                        .source_name
                        .as_deref()
                        .is_some_and(|source| source.eq_ignore_ascii_case(name))
            })
        })
        .filter(|&member| member != index && is_leaf(&draft.parts[member]) && seen.insert(member))
        .collect();
    let sizes: Vec<_> = members.iter().map(|&i| art.size(draft, i, depth)).collect();
    let column = kind(group).eq_ignore_ascii_case("Column");
    let gap = number(group, "Gap", 0).unwrap_or(0) as f32;
    let wrap = number(group, if column { "Height" } else { "Width" }, 1).map(|v| v as f32);
    let (places, extent) = preview_flow(&sizes, column, gap, wrap);
    let children = members
        .into_iter()
        .zip(places)
        .zip(sizes)
        .map(|((member, [x, y]), size)| (member, egui::Rect::from_min_size(egui::pos2(x, y), size)))
        .collect();
    (children, egui::vec2(extent[0], extent[1]))
}

/// Production integer flow semantics, including exact-fit and zero-sized leaves.
pub(super) fn preview_flow(
    sizes: &[egui::Vec2],
    column: bool,
    gap: f32,
    wrap: Option<f32>,
) -> (Vec<[f32; 2]>, [f32; 2]) {
    let sizes: Vec<_> = sizes
        .iter()
        .map(|s| [s.x.round() as i32, s.y.round() as i32])
        .collect();
    // Exact production flow: ui/added_parts.rs:147-168. Do not replace with
    // egui flow: wrap uses strict >, and zero-size leaves still consume Gap.
    let (along, across) = if column { (1, 0) } else { (0, 1) };
    let gap = gap.round() as i32;
    let wrap = wrap.map(|v| v.round() as i32);
    let mut places = Vec::with_capacity(sizes.len());
    let (mut at, mut line_start, mut line_thick, mut longest) = (0i32, 0i32, 0i32, 0i32);
    for size in sizes {
        if wrap.is_some_and(|limit| at > 0 && at + size[along] > limit) {
            line_start += line_thick + gap;
            (at, line_thick) = (0, 0);
        }
        let mut place = [0; 2];
        place[along] = at;
        place[across] = line_start;
        places.push(place);
        longest = longest.max(at + size[along]);
        line_thick = line_thick.max(size[across]);
        at += size[along] + gap;
    }
    let mut extent = [0; 2];
    extent[along] = longest;
    extent[across] = line_start + line_thick;
    (
        places
            .into_iter()
            .map(|[x, y]| [x as f32, y as f32])
            .collect(),
        [extent[0] as f32, extent[1] as f32],
    )
}

fn root_rect(part: &Part, size: egui::Vec2, screen: egui::Rect, scale: f32) -> egui::Rect {
    let area = screen.size() / scale;
    // PartBox::in_area, with a known natural or explicit size (UiTree::layout
    // always supplies it): unlike a generic field box, omitted Width/Height do
    // not mean filling the rest of the screen.
    let anchor = hold(part);
    let w = (size.x.round() as i32).max(1);
    let h = (size.y.round() as i32).max(1);
    let x = anchored_axis(
        anchor.x,
        area.x.round() as i32,
        number(part, "X", -FAR).unwrap_or(0),
        w,
    );
    let y = anchored_axis(
        anchor.y,
        area.y.round() as i32,
        number(part, "Y", -FAR).unwrap_or(0),
        h,
    );
    egui::Rect::from_min_size(
        screen.min + egui::vec2(x as f32, y as f32) * scale,
        egui::vec2(w as f32, h as f32) * scale,
    )
}

#[derive(Clone)]
struct Gesture {
    original: Part,
    rect: egui::Rect,
    screen_size: egui::Vec2,
    pointer_origin: Option<egui::Pos2>,
}

#[derive(Clone)]
struct SelectionMove(Vec<(String, Part)>);

fn begin_selection_move(ctx: &egui::Context, draft: &Draft, id: egui::Id) {
    let selected = editing::indices(ctx, draft);
    if selected.len() > 1 {
        let parts = editing::top_level(draft, &selected)
            .iter()
            .map(|index| {
                (
                    editing::identity(&draft.parts[*index]),
                    draft.parts[*index].clone(),
                )
            })
            .collect();
        ctx.data_mut(|data| data.insert_temp(id.with("selection"), SelectionMove(parts)));
    }
}

fn move_selection(
    ctx: &egui::Context,
    draft: &mut Draft,
    id: egui::Id,
    mut delta: egui::Vec2,
) -> bool {
    let Some(start) = ctx.data(|data| data.get_temp::<SelectionMove>(id.with("selection"))) else {
        return false;
    };
    if let Some(step) = snap_step(ctx) {
        delta.x = (delta.x / step).round() * step;
        delta.y = (delta.y / step).round() * step;
    }
    let mut next = draft.clone();
    let result = (|| -> anyhow::Result<()> {
        anyhow::ensure!(
            start.0.iter().all(|(_, part)| part.parent.is_none()),
            "{}",
            tr!(layout.batch_flow_position)
        );
        for (identity, part) in start.0 {
            let Some(index) = next
                .parts
                .iter()
                .position(|part| editing::identity(part) == identity)
            else {
                continue;
            };
            next.parts[index] = part;
            semantic_drag(&mut next.parts[index], delta, None)?;
        }
        Ok(())
    })();
    if editing::report(ctx, result) {
        *draft = next;
    }
    true
}

impl Gesture {
    fn new(part: &Part, rect: egui::Rect, screen: egui::Rect, scale: f32) -> Self {
        Self {
            original: part.clone(),
            rect: egui::Rect::from_min_size(
                ((rect.min - screen.min) / scale).to_pos2(),
                rect.size() / scale,
            ),
            screen_size: screen.size() / scale,
            pointer_origin: None,
        }
    }

    fn for_pointer(
        part: &Part,
        rect: egui::Rect,
        screen: egui::Rect,
        scale: f32,
        response: &egui::Response,
    ) -> Self {
        let mut start = Self::new(part, rect, screen, scale);
        // Response positions and deltas use the same layer coordinates. Capture
        // the press origin while egui still retains it, before the release frame.
        start.pointer_origin = response
            .interact_pointer_pos()
            .zip(response.total_drag_delta())
            .map(|(pos, delta)| pos - delta);
        start
    }

    fn pointer_delta(&self, response: &egui::Response) -> Option<egui::Vec2> {
        if response.drag_stopped() {
            // egui clears DRAGGED and its press origin on release, so neither
            // dragged() nor total_drag_delta() can provide this frame's tail.
            response
                .interact_pointer_pos()
                .zip(self.pointer_origin)
                .map(|(pos, origin)| pos - origin)
        } else {
            response.total_drag_delta()
        }
    }
}

fn constrained_delta(ctx: &egui::Context, mut delta: egui::Vec2) -> egui::Vec2 {
    if ctx.input(|i| i.modifiers.shift) {
        if delta.x.abs() >= delta.y.abs() {
            delta.y = 0.;
        } else {
            delta.x = 0.;
        }
    }
    delta
}

fn snap_step(ctx: &egui::Context) -> Option<f32> {
    if ctx.input(|i| i.modifiers.alt) {
        return None;
    }
    let snap = ctx
        .data(|d| d.get_temp::<bool>(egui::Id::unique(PREVIEW_SNAP_ID)))
        .unwrap_or(true);
    snap.then(|| {
        match ctx
            .data(|d| d.get_temp::<usize>(egui::Id::unique(PREVIEW_GRID_STEP_ID)))
            .unwrap_or(1)
        {
            0 => 4.0,
            2.. => 16.0,
            _ => 8.0,
        }
    })
}

fn rounded(value: f32, snap: Option<f32>) -> f32 {
    snap.map_or_else(|| value.round(), |step| snap_to_grid(value, step))
}

// Restore the exact original spelling (or absence) if a gesture returns to its
// start. Other fields, their order, children and source identity are untouched.
fn write_geometry(part: &mut Part, original: &Part, key: &str, value: f32, fallback: f32) {
    let min = if matches!(key, "Width" | "Height") {
        1
    } else {
        -FAR
    };
    let value = (value.round() as i32).clamp(min, FAR);
    let before = number(original, key, min).unwrap_or(fallback.round() as i32);
    let text = if value == before {
        field(original, key).map(str::to_owned)
    } else {
        Some(value.to_string())
    };
    if let Some(text) = text {
        *field_mut_or_insert(part, key, "") = text;
    } else {
        part.fields
            .retain(|(name, _)| !name.eq_ignore_ascii_case(key));
    }
}

fn move_from_start(part: &mut Part, start: &Gesture, delta: egui::Vec2, snap: Option<f32>) {
    let hold = hold(&start.original);
    for (key, offset, delta) in [("X", hold.x, delta.x), ("Y", hold.y, delta.y)] {
        let before = number(&start.original, key, -FAR).unwrap_or(0) as f32;
        let direction = if offset == Along::End { -1.0 } else { 1.0 };
        // An unmoved axis must not get snapped, normalized or inserted.
        let value = if delta == 0.0 {
            before
        } else {
            rounded(before + delta * direction, snap)
        };
        write_geometry(part, &start.original, key, value, 0.0);
    }
}

const HANDLES: [[i8; 2]; 8] = [
    [-1, -1],
    [0, -1],
    [1, -1],
    [1, 0],
    [1, 1],
    [0, 1],
    [-1, 1],
    [-1, 0],
];

fn handle_center(rect: egui::Rect, edge: [i8; 2]) -> egui::Pos2 {
    let at = |lo: f32, hi: f32, side| match side {
        -1 => lo,
        1 => hi,
        _ => (lo + hi) * 0.5,
    };
    egui::pos2(
        at(rect.left(), rect.right(), edge[0]),
        at(rect.top(), rect.bottom(), edge[1]),
    )
}

fn resize_rect(
    start: egui::Rect,
    edge: [i8; 2],
    delta: egui::Vec2,
    snap: Option<f32>,
) -> egui::Rect {
    let mut out = start;
    for axis in 0..2 {
        if edge[axis] < 0 && delta[axis] != 0.0 {
            out.min[axis] = rounded(start.min[axis] + delta[axis], snap)
                .clamp(start.max[axis] - FAR as f32, start.max[axis] - 1.0);
        } else if edge[axis] > 0 && delta[axis] != 0.0 {
            out.max[axis] = rounded(start.max[axis] + delta[axis], snap)
                .clamp(start.min[axis] + 1.0, start.min[axis] + FAR as f32);
        }
    }
    out
}

fn resize_from_start(
    part: &mut Part,
    start: &Gesture,
    edge: [i8; 2],
    delta: egui::Vec2,
    snap: Option<f32>,
    root: bool,
) {
    let rect = resize_rect(start.rect, edge, delta, snap);
    let hold = hold(&start.original);
    for axis in 0..2 {
        if edge[axis] == 0 {
            continue;
        }
        let key = if axis == 0 { "Width" } else { "Height" };
        write_geometry(
            part,
            &start.original,
            key,
            rect.size()[axis],
            start.rect.size()[axis],
        );
        if root {
            let along = if axis == 0 { hold.x } else { hold.y };
            let extent = start.screen_size[axis].round() as i32;
            let size = rect.size()[axis].round() as i32;
            let pos = rect.min[axis].round() as i32;
            let offset = match along {
                Along::Start => pos,
                Along::Middle => pos - (extent - size) / 2,
                Along::End => extent - size - pos,
            };
            write_geometry(
                part,
                &start.original,
                if axis == 0 { "X" } else { "Y" },
                offset as f32,
                0.0,
            );
        }
    }
}

/// Semantic access to the same integer geometry kernels used by pointer gestures.
/// Exact Agent measurements never substitute the preview's font/art estimates.
pub(super) fn explicit_size(part: &Part) -> anyhow::Result<egui::Vec2> {
    let mut size = egui::Vec2::ZERO;
    for (axis, key) in ["Width", "Height"].into_iter().enumerate() {
        let value = field(part, key).and_then(|s| s.trim().parse::<i32>().ok());
        anyhow::ensure!(
            value.is_some_and(|v| (1..=FAR).contains(&v) && number(part, key, 1) == Some(v)),
            "{} requires explicit {key}=1..{FAR}; natural font/art measurements are unavailable",
            part.name
        );
        size[axis] = value.unwrap() as f32;
    }
    Ok(size)
}

pub(super) fn exact_rect(part: &Part, screen: egui::Vec2) -> anyhow::Result<egui::Rect> {
    anyhow::ensure!(
        part.parent.is_none(),
        "Flow layout owns child position; operate on its parent"
    );
    Ok(root_rect(
        part,
        explicit_size(part)?,
        egui::Rect::from_min_size(egui::Pos2::ZERO, screen),
        1.,
    ))
}

pub(super) fn exact_component_rect(
    draft: &Draft,
    index: usize,
    screen: egui::Vec2,
) -> anyhow::Result<egui::Rect> {
    let part = &draft.parts[index];
    if let Some(parent) = part.parent.as_deref() {
        let parent = draft.component_index(parent)?;
        let origin = exact_rect(&draft.parts[parent], screen)?.min;
        for child in &draft.parts[parent].children {
            explicit_size(&draft.parts[draft.component_index(child)?])?;
        }
        let local = preview_group_children_with_art(draft, parent, 0, &PreviewArt::default())
            .0
            .into_iter()
            .find(|(child, _)| *child == index)
            .map(|(_, rect)| rect)
            .context("Component is not in its parent flow")?;
        Ok(local.translate(origin.to_vec2()))
    } else {
        exact_rect(part, screen)
    }
}

pub(super) fn pick_size(size: egui::Vec2) -> egui::Vec2 {
    if size.x <= 1. || size.y <= 1. {
        size.max(egui::vec2(32., 24.))
    } else {
        size
    }
}

fn interaction_rect(
    part: &Part,
    rect: egui::Rect,
    screen: egui::Rect,
    scale: f32,
    editing: bool,
) -> egui::Rect {
    if (rect.width() <= 1. || rect.height() <= 1.) && editing {
        let proxy_size = pick_size(rect.size());
        if part.parent.is_none() {
            root_rect(part, proxy_size / scale, screen, scale)
        } else {
            egui::Rect::from_min_size(rect.min, proxy_size)
        }
    } else {
        rect
    }
}

pub(super) fn semantic_drag(
    part: &mut Part,
    delta: egui::Vec2,
    snap: Option<f32>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        part.parent.is_none(),
        "Move the parent container; child position belongs to flow layout"
    );
    let anchor = hold(part);
    for (key, along, delta) in [("X", anchor.x, delta.x), ("Y", anchor.y, delta.y)] {
        if delta != 0. {
            let value = number(part, key, -FAR).unwrap_or(0) as f32;
            let next = rounded(
                value + delta * if along == Along::End { -1. } else { 1. },
                snap,
            );
            anyhow::ensure!(
                (-FAR as f32..=FAR as f32).contains(&next),
                "Geometry offset exceeds {FAR}"
            );
        }
    }
    let start = Gesture::new(part, egui::Rect::ZERO, egui::Rect::ZERO, 1.);
    move_from_start(part, &start, delta, snap);
    Ok(())
}

pub(super) fn semantic_resize(
    part: &mut Part,
    screen: egui::Vec2,
    rect: egui::Rect,
    edge: [i8; 2],
    delta: egui::Vec2,
    snap: Option<f32>,
) -> anyhow::Result<()> {
    let root = part.parent.is_none();
    anyhow::ensure!(
        root || (edge[0] >= 0 && edge[1] >= 0),
        "Flow children only support right/bottom resize handles"
    );
    explicit_size(part)?;
    let area = egui::Rect::from_min_size(egui::Pos2::ZERO, screen);
    let rect = interaction_rect(part, rect, area, 1., true);
    let start = Gesture::new(part, rect, area, 1.);
    let next = resize_rect(rect, edge, delta, snap);
    if root {
        let anchor = hold(part);
        for (axis, along) in [(0, anchor.x), (1, anchor.y)] {
            if edge[axis] == 0 {
                continue;
            }
            let size = next.size()[axis] as i32;
            let pos = next.min[axis] as i32;
            let extent = screen[axis] as i32;
            let offset = match along {
                Along::Start => pos,
                Along::Middle => pos - (extent - size) / 2,
                Along::End => extent - size - pos,
            };
            anyhow::ensure!(
                (-FAR..=FAR).contains(&offset),
                "Resized geometry offset exceeds {FAR}"
            );
        }
    }
    resize_from_start(part, &start, edge, delta, snap, root);
    Ok(())
}

fn tooltip(part: &Part, art: &PreviewArt) -> String {
    let mut text = format!("{} · {}", part.name, kind(part));
    if part.parent.is_some() {
        text.push('\n');
        text.push_str(tr!(layout.flow_layout_x_y_hold_do));
    }
    if matches!(kind(part).to_ascii_lowercase().as_str(), "text" | "button") {
        text.push('\n');
        text.push_str(tr!(layout.font_csf_dynamic_values_illustrative_natural));
    }
    if let Some(name) = field(part, "Art") {
        text.push('\n');
        text.push_str(name);
        if art.natural(part).is_none() {
            text.push_str(" · ");
            text.push_str(match art.picture(part).map(|picture| &picture.preview) {
                Some(ArtPreview::Pending) => tr!(layout.loading),
                _ => tr!(layout.preview_unavailable),
            });
        }
    }
    if field(part, "Color").is_some() || field(part, "LabelColor").is_some() {
        text.push('\n');
        text.push_str(tr!(layout.color_label_color_preserved_static_map));
    }
    text
}

// A screen-space editor grip never contributes to the engine's group bounds.
// Prefer the space above the group; at the artboard top it deliberately overlays
// children instead, with its widget registered after theirs for hit priority.
fn group_grip_rect(bounds: egui::Rect, clip: egui::Rect, width: f32) -> egui::Rect {
    let size = egui::vec2(width.clamp(60.0, 180.0), 22.0).min(clip.size());
    let above = bounds.top() - size.y - 6.0;
    let top = if above >= clip.top() {
        above
    } else {
        bounds.top() + 6.0
    };
    let min = egui::pos2(
        (bounds.left() + 8.0).clamp(clip.left(), (clip.right() - size.x).max(clip.left())),
        top.clamp(clip.top(), (clip.bottom() - size.y).max(clip.top())),
    );
    egui::Rect::from_min_size(min, size)
}

/// Rendering inputs and selection shared by one root and its descendants.
pub(super) struct PreviewRenderer<'a> {
    painter: &'a egui::Painter,
    screen: egui::Rect,
    scale: f32,
    art: &'a PreviewArt,
    selected: &'a mut Option<usize>,
    stack: HashSet<String>,
}

pub(super) fn part_id(index: usize) -> egui::Id {
    egui::Id::unique(("map-interface-preview-part", index))
}

fn preview_interaction(ui: &egui::Ui) -> (bool, bool) {
    let preview_only = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(egui::Id::unique(PREVIEW_ONLY_ID)))
        .unwrap_or(false);
    let editing = ui.is_enabled() && !preview_only;
    let interacting =
        editing && !ui.input(|i| i.key_down(egui::Key::Space) || i.pointer.middle_down());
    (editing, interacting)
}

impl<'a> PreviewRenderer<'a> {
    pub(super) fn new(
        painter: &'a egui::Painter,
        screen: egui::Rect,
        scale: f32,
        art: &'a PreviewArt,
        selected: &'a mut Option<usize>,
    ) -> Self {
        Self {
            painter,
            screen,
            scale,
            art,
            selected,
            stack: HashSet::new(),
        }
    }

    fn paint_leaf(
        &self,
        painter: &egui::Painter,
        part: &Part,
        rect: egui::Rect,
        hovered: bool,
        pressed: bool,
        editing: bool,
    ) {
        let scale = self.scale;
        let art = self.art;
        let font = egui::FontId::monospace(10.0 * scale);
        match kind(part).to_ascii_lowercase().as_str() {
            "text" => {
                painter.rect_filled(rect.expand(scale), 0.0, egui::Color32::BLACK);
                painter.text(
                    rect.min,
                    egui::Align2::LEFT_TOP,
                    display_label(part),
                    font,
                    INK,
                );
            }
            "button" => {
                let picture = art.paint(painter, part, rect);
                if !picture {
                    let face = if pressed {
                        INK
                    } else if hovered {
                        egui::Color32::from_rgb(52, 49, 37)
                    } else {
                        egui::Color32::BLACK
                    };
                    painter.rect_filled(rect, 0.0, face);
                    painter.rect_stroke(
                        rect,
                        0.0,
                        egui::Stroke::new(scale, INK),
                        egui::StrokeKind::Inside,
                    );
                }
                painter.text(
                    rect.min + egui::vec2(5.0, 2.0) * scale,
                    egui::Align2::LEFT_TOP,
                    display_label(part),
                    font,
                    if pressed { egui::Color32::BLACK } else { INK },
                );
                if editing && !picture && field(part, "Art").is_some() {
                    painter.text(
                        rect.right_top(),
                        egui::Align2::RIGHT_TOP,
                        "Art?",
                        egui::FontId::monospace(8.0),
                        GUIDE,
                    );
                }
            }
            "bar" => {
                // Static Bar starts empty; a module may later set Fill.
                painter.rect_filled(rect, 0.0, egui::Color32::BLACK);
                painter.rect_stroke(
                    rect,
                    0.0,
                    egui::Stroke::new(scale, INK),
                    egui::StrokeKind::Inside,
                );
            }
            "image" if art.paint(painter, part, rect) => {}
            "image" if editing => {
                // This artwork is an editor guide and never supplies layout size
                // or an Art reference to the document or game preview.
                placeholder::paint(painter, rect);
                if matches!(
                    art.picture(part).map(|picture| &picture.preview),
                    Some(ArtPreview::Pending)
                ) {
                    painter
                        .with_clip_rect(painter.clip_rect().intersect(rect))
                        .text(
                            rect.min + egui::vec2(3., 2.),
                            egui::Align2::LEFT_TOP,
                            tr!(layout.loading),
                            egui::FontId::proportional(9.),
                            crate::ui_theme::MUTED,
                        );
                }
            }
            "list" if editing => {
                // Editor-only proxies: never use these dimensions in group flow.
                let proxy = rect;
                painter.rect_stroke(
                    proxy,
                    0.0,
                    egui::Stroke::new(1.0, GUIDE),
                    egui::StrokeKind::Inside,
                );
                painter
                    .with_clip_rect(painter.clip_rect().intersect(proxy))
                    .text(
                        proxy.min + egui::vec2(3.0, 2.0),
                        egui::Align2::LEFT_TOP,
                        tr!(layout.list_empty),
                        egui::FontId::proportional(9.0),
                        GUIDE,
                    );
            }
            _ => {}
        }
    }

    fn paint_group_grip(
        &self,
        ui: &mut egui::Ui,
        draft: &mut Draft,
        index: usize,
        part: &Part,
        bounds: egui::Rect,
        rect: egui::Rect,
    ) {
        let screen = self.screen;
        let scale = self.scale;
        let painter = self
            .painter
            .with_clip_rect(self.painter.clip_rect().intersect(screen));
        let (_, interacting) = preview_interaction(ui);
        let visible = screen
            .intersect(ui.clip_rect())
            .intersect(painter.clip_rect());
        if !visible.is_positive() {
            return;
        }
        let label: String = part.name.chars().take(24).collect();
        let galley = painter.layout_no_wrap(label, egui::FontId::proportional(11.0), INK);
        let grip_rect = group_grip_rect(bounds, visible, galley.size().x + 28.0);
        let id = egui::Id::unique(("map-interface-preview-group-grip", index));
        let response = ui.interact(
            grip_rect,
            id,
            if interacting {
                egui::Sense::click_and_drag()
            } else {
                egui::Sense::hover()
            },
        );
        let start_id = id.with("origin");
        if interacting && response.drag_started() {
            set_gesture_active(ui.ctx(), true);
            let start = Gesture::for_pointer(part, rect, screen, scale, &response);
            ui.ctx().data_mut(|d| d.insert_temp(start_id, start));
            begin_selection_move(ui.ctx(), draft, start_id);
        }
        if interacting
            && (response.dragged() || response.drag_stopped())
            && let Some(start) = ui.ctx().data(|d| d.get_temp::<Gesture>(start_id))
            && let Some(delta) = start.pointer_delta(&response)
        {
            let delta = constrained_delta(ui.ctx(), delta);
            if !move_selection(ui.ctx(), draft, start_id, delta / scale) {
                move_from_start(
                    &mut draft.parts[index],
                    &start,
                    delta / scale,
                    snap_step(ui.ctx()),
                );
            }
        }
        if response.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
            set_gesture_active(ui.ctx(), false);
            ui.ctx().data_mut(|d| d.remove::<Gesture>(start_id));
            ui.ctx()
                .data_mut(|d| d.remove::<SelectionMove>(start_id.with("selection")));
        }
        if interacting && (response.hovered() || response.dragged()) {
            ui.ctx().set_cursor_icon(if response.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        let ink = painter.with_clip_rect(visible);
        ink.rect_filled(grip_rect, 3.0, egui::Color32::from_rgb(25, 42, 63));
        ink.rect_stroke(
            grip_rect,
            3.0,
            egui::Stroke::new(1.0, BLUE),
            egui::StrokeKind::Inside,
        );
        for row in 0..3 {
            for column in 0..2 {
                ink.circle_filled(
                    grip_rect.min + egui::vec2(6.0 + column as f32 * 4.0, 7.0 + row as f32 * 4.0),
                    1.0,
                    BLUE,
                );
            }
        }
        ink.with_clip_rect(grip_rect.shrink(2.0)).galley(
            grip_rect.min + egui::vec2(18.0, (grip_rect.height() - galley.size().y) * 0.5),
            galley,
            INK,
        );
        if !ui.input(|i| i.pointer.any_down()) {
            response.on_hover_text(tr!(layout.drag_container));
        }
    }

    /// Retained canvas entry point. `forced_rect` is the group's final child rect;
    /// it overrides the child's anchor/offsets, not its already-resolved own size.
    pub(super) fn paint_part(
        &mut self,
        ui: &mut egui::Ui,
        draft: &mut Draft,
        index: usize,
        forced_rect: Option<egui::Rect>,
        depth: usize,
    ) {
        let painter = self.painter;
        let screen = self.screen;
        let scale = self.scale;
        let art = self.art;
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        let Some(part) = draft.parts.get(index).cloned() else {
            return;
        };
        let identity = part.name.to_ascii_lowercase();
        if depth > 8 || !self.stack.insert(identity.clone()) {
            return;
        }
        let (editing, interacting) = preview_interaction(ui);
        if !interacting || !ui.input(|i| i.pointer.primary_down()) {
            set_gesture_active(ui.ctx(), false);
        }
        let root = forced_rect.is_none() && part.parent.is_none();
        let size = art.size(draft, index, 0);
        let rect = forced_rect.unwrap_or_else(|| root_rect(&part, size, screen, scale));
        let clip = painter.with_clip_rect(painter.clip_rect().intersect(screen));
        // Empty nodes need a usable editor hit target and separated handles, but
        // that proxy must not affect runtime natural sizes or group flow. Keep a
        // root proxy on the same screen anchor so right/bottom nodes stay pickable.
        let proxy = (rect.width() <= 1.0 || rect.height() <= 1.0) && editing;
        let hit = interaction_rect(&part, rect, screen, scale, editing);
        let children = if is_group(&part) {
            preview_group_children_with_art(draft, index, depth + 1, art).0
        } else {
            Vec::new()
        };
        let over_child = ui.input(|i| i.pointer.interact_pos()).is_some_and(|pos| {
            children.iter().any(|(_, local)| {
                let r = egui::Rect::from_min_size(
                    rect.min + local.min.to_vec2() * scale,
                    local.size() * scale,
                );
                r.contains(pos)
            })
        });
        let drag_id = egui::Id::unique(("map-interface-preview-drag-start", index));
        let dragging = ui.ctx().data(|d| d.get_temp::<Gesture>(drag_id)).is_some();
        // A click-only child must not accidentally delegate dragging to its group.
        // Continue an existing group drag if it subsequently crosses a child.
        let sense = if interacting && root && (!over_child || dragging) {
            egui::Sense::click_and_drag()
        } else if interacting {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let response = ui.interact(
            hit.intersect(screen).intersect(ui.clip_rect()),
            part_id(index),
            sense,
        );
        if interacting
            && response.secondary_clicked()
            && !editing::indices(ui.ctx(), draft).contains(&index)
        {
            set_selected_part(ui.ctx(), Some(index));
            *self.selected = Some(index);
        }
        if interacting {
            response.context_menu(|ui| {
                if let Some(command) = editing::command_menu(ui, draft) {
                    ui.ctx().data_mut(|data| {
                        data.insert_temp(egui::Id::unique("map-interface-canvas-command"), command)
                    });
                }
            });
        }
        if interacting && response.clicked() {
            editing::click(ui.ctx(), draft, index, None);
            *self.selected = selected_part(ui.ctx());
        } else if interacting && response.drag_started() {
            if !editing::indices(ui.ctx(), draft).contains(&index) {
                editing::select(ui.ctx(), draft, &[index]);
            }
            *self.selected = selected_part(ui.ctx());
        }
        if interacting && root && response.drag_started() {
            set_gesture_active(ui.ctx(), true);
            let start = Gesture::for_pointer(&part, rect, screen, scale, &response);
            ui.ctx().data_mut(|d| d.insert_temp(drag_id, start));
            begin_selection_move(ui.ctx(), draft, drag_id);
        }
        if interacting
            && root
            && (response.dragged() || response.drag_stopped())
            && let Some(start) = ui.ctx().data(|d| d.get_temp::<Gesture>(drag_id))
            && let Some(delta) = start.pointer_delta(&response)
        {
            let delta = constrained_delta(ui.ctx(), delta);
            if !move_selection(ui.ctx(), draft, drag_id, delta / scale) {
                move_from_start(
                    &mut draft.parts[index],
                    &start,
                    delta / scale,
                    snap_step(ui.ctx()),
                );
            }
            *self.selected = selected_part(ui.ctx()).or(Some(index));
        }
        if response.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
            set_gesture_active(ui.ctx(), false);
            ui.ctx().data_mut(|d| d.remove::<Gesture>(drag_id));
            ui.ctx()
                .data_mut(|d| d.remove::<SelectionMove>(drag_id.with("selection")));
        }
        if editing {
            if response.hovered() && !ui.input(|i| i.pointer.any_down() || i.modifiers.alt) {
                response.clone().on_hover_text(tooltip(&part, art));
            }
            if root && interacting && (response.hovered() || response.dragged()) {
                ui.ctx().set_cursor_icon(if response.dragged() {
                    egui::CursorIcon::Grabbing
                } else {
                    egui::CursorIcon::Grab
                });
            }
        }
        if is_group(&part) {
            if editing {
                // Container outlines are editor guides; the engine paints nothing.
                clip.rect_stroke(
                    hit,
                    0.0,
                    egui::Stroke::new(1.0, GUIDE.gamma_multiply(0.6)),
                    egui::StrokeKind::Inside,
                );
            }
            for (child, local) in children {
                self.paint_part(
                    ui,
                    draft,
                    child,
                    Some(egui::Rect::from_min_size(
                        rect.min + local.min.to_vec2() * scale,
                        local.size() * scale,
                    )),
                    depth + 1,
                );
            }
        } else {
            self.paint_leaf(
                &clip,
                &part,
                if proxy
                    && (kind(&part).eq_ignore_ascii_case("list")
                        || (kind(&part).eq_ignore_ascii_case("image")
                            && art.natural(&part).is_none()))
                {
                    hit
                } else {
                    rect
                },
                response.hovered(),
                response.is_pointer_button_down_on() && !response.dragged(),
                editing,
            );
        }
        let selection = editing::indices(ui.ctx(), draft);
        if interacting
            && !selection.contains(&index)
            && !ui.input(|i| i.pointer.any_down())
            && (response.hovered()
                || ui.ctx().interaction_snapshot(|state| {
                    state.contains_pointer.contains(&hierarchy::row_id(&part))
                }))
        {
            clip.rect_stroke(
                hit,
                0.,
                egui::Stroke::new(1., BLUE),
                egui::StrokeKind::Outside,
            );
        }
        if editing && (*self.selected == Some(index) || selection.contains(&index)) {
            if root && is_group(&part) {
                // After child widgets for priority, before resize handles so those
                // remain usable if a small group's grip overlaps its border.
                self.paint_group_grip(ui, draft, index, &part, hit, rect);
            }
            let bounds = hit;
            clip.rect_stroke(
                bounds,
                0.0,
                egui::Stroke::new(1.5, BLUE),
                egui::StrokeKind::Inside,
            );
            if selection.len() > 1 {
                self.stack.remove(&identity);
                return;
            }
            for (slot, edge) in HANDLES.into_iter().enumerate() {
                // Flow owns child position. Its left/top handles cannot move its
                // origin, so only right/bottom size handles are active.
                let active = interacting && (root || (edge[0] >= 0 && edge[1] >= 0));
                let mut center = handle_center(bounds, edge);
                // Place the grips outside very short text without enlarging its logical size.
                for axis in 0..2 {
                    if bounds.size()[axis] < 18. {
                        let outside = center[axis] + 3. * edge[axis] as f32;
                        if screen.min[axis] <= outside && outside <= screen.max[axis] {
                            center[axis] = outside;
                        }
                    }
                }
                let handle_rect = egui::Rect::from_center_size(center, egui::vec2(9.0, 9.0));
                let id = egui::Id::unique(("map-interface-preview-resize", index, slot));
                // A hidden midpoint must not steal the drag target of a small label.
                // Keep a resize already in progress alive as it crosses the threshold.
                if edge.contains(&0)
                    && bounds.width().min(bounds.height()) < 28.
                    && ui
                        .ctx()
                        .data(|d| d.get_temp::<Gesture>(id.with("origin")))
                        .is_none()
                {
                    continue;
                }
                let handle = ui.interact(
                    handle_rect.intersect(screen).intersect(ui.clip_rect()),
                    id,
                    if active {
                        egui::Sense::drag()
                    } else {
                        egui::Sense::hover()
                    },
                );
                let start_id = id.with("origin");
                if active && handle.drag_started() {
                    set_gesture_active(ui.ctx(), true);
                    let start = Gesture::for_pointer(&part, bounds, screen, scale, &handle);
                    ui.ctx().data_mut(|d| d.insert_temp(start_id, start));
                }
                if active
                    && (handle.dragged() || handle.drag_stopped())
                    && let Some(start) = ui.ctx().data(|d| d.get_temp::<Gesture>(start_id))
                    && let Some(delta) = start.pointer_delta(&handle)
                {
                    resize_from_start(
                        &mut draft.parts[index],
                        &start,
                        edge,
                        delta / scale,
                        snap_step(ui.ctx()),
                        root,
                    );
                }
                if handle.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
                    set_gesture_active(ui.ctx(), false);
                    ui.ctx().data_mut(|d| d.remove::<Gesture>(start_id));
                }
                if active && (handle.hovered() || handle.dragged()) {
                    ui.ctx().set_cursor_icon(match edge {
                        [0, _] => egui::CursorIcon::ResizeVertical,
                        [_, 0] => egui::CursorIcon::ResizeHorizontal,
                        [-1, -1] | [1, 1] => egui::CursorIcon::ResizeNwSe,
                        _ => egui::CursorIcon::ResizeNeSw,
                    });
                }
                if !active {
                    if !root {
                        handle.on_hover_text(tr!(layout.flow_controls_position_use_right_bottom));
                    }
                    continue;
                }
                clip.rect_filled(
                    handle_rect.shrink(1.0),
                    1.0,
                    egui::Color32::from_rgb(20, 29, 39),
                );
                clip.rect_stroke(
                    handle_rect.shrink(1.0),
                    1.0,
                    egui::Stroke::new(1.0, BLUE),
                    egui::StrokeKind::Inside,
                );
            }
        }
        self.stack.remove(&identity);
    }
}

#[cfg(test)]
mod tests;
