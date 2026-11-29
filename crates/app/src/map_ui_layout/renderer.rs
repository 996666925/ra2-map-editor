//! Map-owned UI preview. Only geometry explicitly edited by the user is written.
//!
//! Layout follows the production engine's integer flow and anchor functions. This
//! interface has no game BitFont or CSF: text metrics are estimates and dynamic
//! values are labelled placeholders. Art uses the active resource previews and
//! their original canvas dimensions; missing image dimensions stay unknown.
//! Editor adornments never contribute to layout or get saved into the INI.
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
    /// Freeze the async results for this frame so layout and paint see the same
    /// intrinsic size. Textures share the picker's revision-aware bounded cache.
    pub(super) fn read(
        ctx: &egui::Context,
        draft: &Draft,
        resources: Option<&MissionResources>,
    ) -> Self {
        let mut out = Self::default();
        let Some(resources) = resources else {
            return out;
        };
        for part in &draft.parts {
            if !matches!(kind(part).to_ascii_lowercase().as_str(), "image" | "button") {
                continue;
            }
            let Some(name) = field(part, "Art").map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            out.entries
                .entry(name.to_ascii_lowercase())
                .or_insert_with(|| {
                    let preview = resources.ui_art.request(name, ctx);
                    let texture = match &preview {
                        ArtPreview::Ready(image) => Some(art_picker::texture(
                            ctx,
                            &resources.ui_art,
                            name,
                            &image.image,
                        )),
                        _ => None,
                    };
                    PreviewPicture { preview, texture }
                });
        }
        out
    }

    fn picture(&self, part: &Part) -> Option<&PreviewPicture> {
        self.entries
            .get(&field(part, "Art")?.trim().to_ascii_lowercase())
    }

    fn natural(&self, part: &Part) -> Option<egui::Vec2> {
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

    fn paint(&self, painter: &egui::Painter, part: &Part, rect: egui::Rect, scale: f32) -> bool {
        let Some(picture) = self.picture(part) else {
            return false;
        };
        let Some(texture) = &picture.texture else {
            return false;
        };
        let Some(size) = self.natural(part) else {
            return false;
        };
        // Like PartsHud: explicit Width/Height affect layout and hit testing,
        // not the picture's pixels. Draw at native size from the part's corner.
        painter.image(
            texture.id(),
            egui::Rect::from_min_size(rect.min, size * scale),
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

const PREVIEW_ONLY_ID: &str = "map-interface-preview-only";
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
const BLUE: egui::Color32 = egui::Color32::from_rgb(58, 146, 255);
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

fn snap_step(ctx: &egui::Context) -> Option<f32> {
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

fn tooltip(part: &Part, art: &PreviewArt) -> String {
    let mut text = format!("{} · {}", part.name, kind(part));
    if part.parent.is_some() {
        text.push('\n');
        text.push_str(tr!("流式定位：X / Y / Hold 不参与布局"));
    }
    if matches!(kind(part).to_ascii_lowercase().as_str(), "text" | "button") {
        text.push('\n');
        text.push_str(tr!("字体 / CSF / 动态值为示意，自然尺寸为估算"));
    }
    if let Some(name) = field(part, "Art") {
        text.push('\n');
        text.push_str(name);
        if art.natural(part).is_none() {
            text.push_str(" · ");
            text.push_str(match art.picture(part).map(|picture| &picture.preview) {
                Some(ArtPreview::Pending) => tr!("加载中…"),
                _ => tr!("无法预览"),
            });
        }
    }
    if field(part, "Color").is_some() || field(part, "LabelColor").is_some() {
        text.push('\n');
        text.push_str(tr!("Color / LabelColor 已保留；地图静态部件不读取这些字段"));
    }
    text
}

fn paint_leaf(
    painter: &egui::Painter,
    part: &Part,
    rect: egui::Rect,
    scale: f32,
    hovered: bool,
    pressed: bool,
    editing: bool,
    art: &PreviewArt,
) {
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
            let picture = art.paint(painter, part, rect, scale);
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
        "image" if art.paint(painter, part, rect, scale) => {}
        "image" | "list" if editing => {
            // Editor-only proxies: never use these dimensions in group flow.
            let proxy = rect;
            painter.rect_stroke(
                proxy,
                0.0,
                egui::Stroke::new(1.0, GUIDE),
                egui::StrokeKind::Inside,
            );
            let image = kind(part).eq_ignore_ascii_case("Image");
            if image {
                painter.line_segment(
                    [proxy.left_top(), proxy.right_bottom()],
                    egui::Stroke::new(1.0, GUIDE.gamma_multiply(0.5)),
                );
            }
            painter
                .with_clip_rect(painter.clip_rect().intersect(proxy))
                .text(
                    proxy.min + egui::vec2(3.0, 2.0),
                    egui::Align2::LEFT_TOP,
                    if image {
                        match art.picture(part).map(|picture| &picture.preview) {
                            Some(ArtPreview::Pending) => tr!("加载中…"),
                            _ => tr!("图片 · 未加载"),
                        }
                    } else {
                        tr!("列表 · 空")
                    },
                    egui::FontId::proportional(9.0),
                    GUIDE,
                );
        }
        _ => {}
    }
}

/// Retained canvas entry point. `forced_rect` is the group's final child rect;
/// it overrides the child's anchor/offsets, not its already-resolved own size.
#[allow(clippy::too_many_arguments)]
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

fn paint_group_grip(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    draft: &mut Draft,
    index: usize,
    part: &Part,
    bounds: egui::Rect,
    rect: egui::Rect,
    screen: egui::Rect,
    scale: f32,
    interacting: bool,
) {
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
    }
    if interacting
        && (response.dragged() || response.drag_stopped())
        && let Some(start) = ui.ctx().data(|d| d.get_temp::<Gesture>(start_id))
        && let Some(delta) = start.pointer_delta(&response)
    {
        move_from_start(
            &mut draft.parts[index],
            &start,
            delta / scale,
            snap_step(ui.ctx()),
        );
    }
    if response.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
        set_gesture_active(ui.ctx(), false);
        ui.ctx().data_mut(|d| d.remove::<Gesture>(start_id));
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
    response.on_hover_text(tr!("拖动容器"));
}

pub(super) fn paint_part(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    draft: &mut Draft,
    index: usize,
    forced_rect: Option<egui::Rect>,
    screen: egui::Rect,
    scale: f32,
    stack: &mut HashSet<String>,
    depth: usize,
    selected: &mut Option<usize>,
    art: &PreviewArt,
) {
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let Some(part) = draft.parts.get(index).cloned() else {
        return;
    };
    let identity = part.name.to_ascii_lowercase();
    if depth > 8 || !stack.insert(identity.clone()) {
        return;
    }
    let preview_only = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(egui::Id::unique(PREVIEW_ONLY_ID)))
        .unwrap_or(false);
    let editing = ui.is_enabled() && !preview_only;
    let interacting =
        editing && !ui.input(|i| i.key_down(egui::Key::Space) || i.pointer.middle_down());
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
    let hit = if proxy {
        let proxy_size = rect.size().max(egui::vec2(32.0, 24.0));
        if root {
            root_rect(&part, proxy_size / scale, screen, scale)
        } else {
            egui::Rect::from_min_size(rect.min, proxy_size)
        }
    } else {
        rect
    };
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
        egui::Id::unique(("map-interface-preview-part", index)),
        sense,
    );
    if interacting && (response.clicked() || response.drag_started()) {
        *selected = Some(index);
    }
    if interacting && root && response.drag_started() {
        set_gesture_active(ui.ctx(), true);
        let start = Gesture::for_pointer(&part, rect, screen, scale, &response);
        ui.ctx().data_mut(|d| d.insert_temp(drag_id, start));
    }
    if interacting
        && root
        && (response.dragged() || response.drag_stopped())
        && let Some(start) = ui.ctx().data(|d| d.get_temp::<Gesture>(drag_id))
        && let Some(delta) = start.pointer_delta(&response)
    {
        move_from_start(
            &mut draft.parts[index],
            &start,
            delta / scale,
            snap_step(ui.ctx()),
        );
        *selected = Some(index);
    }
    if response.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
        set_gesture_active(ui.ctx(), false);
        ui.ctx().data_mut(|d| d.remove::<Gesture>(drag_id));
    }
    if editing {
        response.clone().on_hover_text(tooltip(&part, art));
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
            paint_part(
                ui,
                painter,
                draft,
                child,
                Some(egui::Rect::from_min_size(
                    rect.min + local.min.to_vec2() * scale,
                    local.size() * scale,
                )),
                screen,
                scale,
                stack,
                depth + 1,
                selected,
                art,
            );
        }
    } else {
        paint_leaf(
            &clip,
            &part,
            if proxy && matches!(kind(&part).to_ascii_lowercase().as_str(), "image" | "list") {
                hit
            } else {
                rect
            },
            scale,
            response.hovered(),
            response.is_pointer_button_down_on(),
            editing,
            art,
        );
    }
    if editing && *selected == Some(index) {
        if root && is_group(&part) {
            // After child widgets for priority, before resize handles so those
            // remain usable if a small group's grip overlaps its border.
            paint_group_grip(
                ui,
                &clip,
                draft,
                index,
                &part,
                hit,
                rect,
                screen,
                scale,
                interacting,
            );
        }
        let bounds = hit;
        clip.rect_stroke(
            bounds,
            0.0,
            egui::Stroke::new(2.0, BLUE),
            egui::StrokeKind::Inside,
        );
        for (slot, edge) in HANDLES.into_iter().enumerate() {
            // Flow owns child position. Its left/top handles cannot move its
            // origin, so only right/bottom size handles are active.
            let active = interacting && (root || (edge[0] >= 0 && edge[1] >= 0));
            let center = handle_center(bounds, edge);
            let handle_rect = egui::Rect::from_center_size(center, egui::vec2(9.0, 9.0));
            let id = egui::Id::unique(("map-interface-preview-resize", index, slot));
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
            let color = if active { BLUE } else { GUIDE };
            clip.rect_filled(
                handle_rect.shrink(1.0),
                1.0,
                egui::Color32::from_rgb(20, 29, 39),
            );
            clip.rect_stroke(
                handle_rect.shrink(1.0),
                1.0,
                egui::Stroke::new(1.0, color),
                egui::StrokeKind::Inside,
            );
            if !root && !active {
                handle.on_hover_text(tr!("流式布局管理位置；使用右侧或底部手柄调整尺寸"));
            }
        }
    }
    stack.remove(&identity);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &str, typ: &str, fields: &[(&str, &str)]) -> Part {
        Part {
            name: name.into(),
            fields: std::iter::once(("Type".into(), typ.into()))
                .chain(fields.iter().map(|(k, v)| ((*k).into(), (*v).into())))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn unrepresentable_anchor_offsets_leave_both_axes_and_all_fields_untouched() {
        for (old, new, x, y) in [
            ("TopRight", "TopLeft", -FAR, 13),
            ("BottomLeft", "TopRight", 17, -FAR),
            ("TopLeft", "TopRight", -FAR, 0),
        ] {
            let mut original = part(
                "Card",
                "Button",
                &[
                    ("Hold", old),
                    ("Width", "160"),
                    ("Height", "64"),
                    ("Future", "keep"),
                ],
            );
            original
                .fields
                .extend([("X".into(), x.to_string()), ("Y".into(), y.to_string())]);
            let mut updated = original.clone();
            assert!(!change_anchor(
                &mut updated,
                new,
                egui::vec2(160., 64.),
                egui::vec2(1280., 720.)
            ));
            assert_eq!(
                updated, original,
                "{old} -> {new} partially modified an unrepresentable position"
            );
        }
    }

    #[test]
    fn anchor_conversion_after_drag_matches_integer_layout_at_all_scales_and_sizes() {
        let anchors = [
            "TopLeft",
            "Top",
            "TopRight",
            "Left",
            "Middle",
            "Right",
            "BottomLeft",
            "Bottom",
            "BottomRight",
        ];
        for screen_size in [
            egui::vec2(800., 600.),
            egui::vec2(1280., 720.),
            egui::vec2(1025., 769.),
        ] {
            for size_fields in [
                vec![],
                vec![("Width", "161"), ("Height", "65")],
                vec![("Width", "1500"), ("Height", "901")],
            ] {
                for old in anchors {
                    for new in anchors {
                        for scale in [0.65, 1., 2.5] {
                            let mut original = part("Card", "Button", &size_fields);
                            original.fields.extend([
                                ("Hold".into(), old.into()),
                                ("Label".into(), "测试".into()),
                                ("Future".into(), "keep".into()),
                            ]);
                            let draft = Draft {
                                parts: vec![original.clone()],
                                ..Default::default()
                            };
                            let size = preview_size(&draft, 0, 0);
                            let screen = egui::Rect::from_min_size(
                                egui::pos2(51., 73.),
                                screen_size * scale,
                            );
                            let rect = root_rect(&original, size, screen, scale);
                            let start = Gesture::new(&original, rect, screen, scale);
                            move_from_start(&mut original, &start, egui::vec2(37., -19.), None);
                            let before = root_rect(&original, size, screen, scale);
                            let mut updated = original.clone();
                            assert_eq!(
                                change_anchor(&mut updated, new, size, screen_size),
                                old != new
                            );
                            let after = root_rect(&updated, size, screen, scale);
                            assert!(
                                (before.min - after.min).length() < 0.01,
                                "{old} -> {new}, {screen_size:?}, {size:?}, {scale}"
                            );
                            for key in ["Width", "Height", "Label", "Future"] {
                                assert_eq!(field(&updated, key), field(&original, key));
                            }
                            let unchanged = updated.clone();
                            assert!(!change_anchor(&mut updated, new, size, screen_size));
                            assert_eq!(updated, unchanged);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn flow_uses_leaf_sizes_ignores_child_offsets_and_accepts_all_five_leaf_kinds() {
        let mut group = part("Row", "Row", &[("Width", "90"), ("Gap", "4")]);
        let mut parts = vec![group.clone()];
        for (i, typ) in ["Text", "Button", "Image", "Bar", "List"]
            .into_iter()
            .enumerate()
        {
            let name = format!("C{i}");
            group.children.push(name.clone());
            let mut child = part(
                &name,
                typ,
                &[
                    ("Width", "40"),
                    ("Height", "12"),
                    ("X", "999"),
                    ("Y", "-42"),
                    ("Hold", "BottomRight"),
                ],
            );
            child.parent = Some("Row".into());
            parts.push(child);
        }
        parts[0] = group;
        let draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["Row".into()],
            parts,
        };
        let before = draft.clone();
        let (children, whole) = preview_group_children(&draft, 0, 0);
        assert_eq!(children.len(), 5);
        assert_eq!(children[1].1.min, egui::pos2(44.0, 0.0));
        assert_eq!(children[2].1.min, egui::pos2(0.0, 16.0));
        assert_eq!(whole, egui::vec2(84.0, 44.0));
        assert_eq!(preview_size(&draft, 0, 0), egui::vec2(90.0, 44.0));
        assert_eq!(draft, before);
        let (places, extent) = preview_flow(&[egui::vec2(10.0, 20.0); 3], true, 3.0, Some(43.0));
        assert_eq!(places, [[0.0, 0.0], [0.0, 23.0], [13.0, 0.0]]);
        assert_eq!(extent, [23.0, 43.0]);
    }

    #[test]
    fn missing_art_empty_list_and_empty_group_do_not_invent_runtime_dimensions() {
        for typ in ["Image", "List", "Row", "Column"] {
            assert_eq!(preview_default_size(typ), egui::Vec2::ZERO);
            let draft = Draft {
                source_sections: Vec::new(),
                roots: vec!["A".into()],
                parts: vec![part("A", typ, &[])],
            };
            assert_eq!(preview_size(&draft, 0, 0), egui::Vec2::ZERO);
        }
        let p = part("B", "Bar", &[("Width", "0"), ("Height", "999999999")]);
        assert_eq!(number(&p, "Width", 1), Some(1));
        assert_eq!(number(&p, "Height", 1), Some(FAR));
        assert_eq!(
            number(&part("B", "Bar", &[("Width", "1.5")]), "Width", 1),
            None
        );
        assert_eq!(
            display_label(&part(
                "T",
                "Text",
                &[("Value", "Credits"), ("Label", "ignored")]
            )),
            "[Credits]"
        );
        assert_eq!(
            display_label(&part("B", "Button", &[("Command", "StopObject")])),
            "StopObject"
        );
    }

    #[test]
    fn all_anchors_use_integer_engine_placement_and_scale_once() {
        let screen = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(202.0, 162.0));
        for (name, x, y) in [
            ("TopLeft", 3.0, 4.0),
            ("Top", 43.0, 4.0),
            ("TopRight", 78.0, 4.0),
            ("Left", 3.0, 39.0),
            ("Middle", 43.0, 39.0),
            ("Right", 78.0, 39.0),
            ("BottomLeft", 3.0, 67.0),
            ("Bottom", 43.0, 67.0),
            ("BottomRight", 78.0, 67.0),
        ] {
            let p = part("A", "Text", &[("Hold", name), ("X", "3"), ("Y", "4")]);
            let rect = root_rect(&p, egui::vec2(20.0, 10.0), screen, 2.0);
            assert_eq!(rect.min, screen.min + egui::vec2(x, y) * 2.0, "{name}");
            assert_eq!(rect.size(), egui::vec2(40.0, 20.0));
        }
    }

    #[test]
    fn drag_and_resize_use_start_snapshot_preserve_fields_and_restore_implicit_geometry() {
        let original = part(
            "A",
            "Bar",
            &[
                ("Hold", "BottomRight"),
                ("X", "0010"),
                ("Color", "9,8,7"),
                ("FutureField", "keep"),
            ],
        );
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 400.0));
        let rect = root_rect(&original, egui::vec2(100.0, 8.0), screen, 1.0);
        let start = Gesture::new(&original, rect, screen, 1.0);
        let mut edited = original.clone();
        move_from_start(&mut edited, &start, egui::vec2(12.0, 0.0), None);
        move_from_start(&mut edited, &start, egui::vec2(20.0, 0.0), None);
        assert_eq!(field(&edited, "X"), Some("-10"));
        assert_eq!(field(&edited, "Y"), None);
        move_from_start(&mut edited, &start, egui::Vec2::ZERO, None);
        assert_eq!(edited, original);
        for edge in HANDLES {
            edited = original.clone();
            resize_from_start(&mut edited, &start, edge, egui::vec2(7.0, 5.0), None, true);
            let size = egui::vec2(
                number(&edited, "Width", 1).unwrap_or(100) as f32,
                number(&edited, "Height", 1).unwrap_or(8) as f32,
            );
            assert_eq!(
                root_rect(&edited, size, screen, 1.0),
                resize_rect(rect, edge, egui::vec2(7.0, 5.0), None)
            );
            assert_eq!(field(&edited, "FutureField"), Some("keep"));
            assert_eq!(field(&edited, "Color"), Some("9,8,7"));
            resize_from_start(&mut edited, &start, edge, egui::Vec2::ZERO, None, true);
            assert_eq!(edited, original);
        }
    }

    fn frame(
        ctx: &egui::Context,
        draft: &mut Draft,
        selected: &mut Option<usize>,
        events: Vec<egui::Event>,
        disabled: bool,
    ) -> usize {
        frame_scaled(ctx, draft, selected, events, disabled, 1.0)
    }

    fn frame_scaled(
        ctx: &egui::Context,
        draft: &mut Draft,
        selected: &mut Option<usize>,
        events: Vec<egui::Event>,
        disabled: bool,
        scale: f32,
    ) -> usize {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 480.0),
            )),
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |root| {
            egui::CentralPanel::default().show(root, |ui| {
                if disabled {
                    ui.disable();
                }
                let screen =
                    egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(500.0, 400.0));
                let painter = ui.painter().clone();
                paint_part(
                    ui,
                    &painter,
                    draft,
                    0,
                    None,
                    screen,
                    scale,
                    &mut HashSet::new(),
                    0,
                    selected,
                    &PreviewArt::default(),
                );
            });
        });
        let shape_count = output.shapes.len();
        output.drop_without_applying_deltas();
        shape_count
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn pointer_drag_and_resize_continue_across_frames_without_accumulation_or_rebound() {
        let ctx = egui::Context::default();
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
        let mut draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["A".into()],
            parts: vec![part(
                "A",
                "Button",
                &[
                    ("Label", "Go"),
                    ("Width", "100"),
                    ("Height", "40"),
                    ("FutureField", "keep"),
                ],
            )],
        };
        let mut selected = Some(0);
        frame(&ctx, &mut draft, &mut selected, vec![], false);
        let start = egui::pos2(70.0, 60.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(start), button(start, true)],
            false,
        );
        for dx in [12.0, 23.0, 23.0, 35.0] {
            frame(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(start + egui::vec2(dx, 0.0))],
                false,
            );
            assert_eq!(field(&draft.parts[0], "X"), Some(dx.to_string().as_str()));
            assert!(preview_gesture_active(&ctx));
        }
        let end = start + egui::vec2(35.0, 0.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![button(end, false)],
            false,
        );
        assert!(!preview_gesture_active(&ctx));
        // Let hit testing see the moved node before its bottom-right handle.
        frame(&ctx, &mut draft, &mut selected, vec![], false);
        let handle = egui::pos2(175.0, 80.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(handle), button(handle, true)],
            false,
        );
        for dx in [10.0, 21.0, 21.0] {
            frame(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(handle + egui::vec2(dx, 0.0))],
                false,
            );
            assert_eq!(
                field(&draft.parts[0], "Width"),
                Some((100.0 + dx).to_string().as_str())
            );
        }
        assert_eq!(field(&draft.parts[0], "Height"), Some("40"));
        assert_eq!(field(&draft.parts[0], "FutureField"), Some("keep"));
    }

    #[test]
    fn each_of_eight_handles_wins_hit_testing_after_click_selection() {
        for edge in HANDLES {
            let ctx = egui::Context::default();
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
            let mut draft = Draft {
                source_sections: Vec::new(),
                roots: vec!["A".into()],
                parts: vec![part(
                    "A",
                    "Button",
                    &[
                        ("X", "100"),
                        ("Y", "100"),
                        ("Width", "120"),
                        ("Height", "60"),
                        ("Label", "Go"),
                    ],
                )],
            };
            let mut selected = None;
            frame(&ctx, &mut draft, &mut selected, vec![], false);
            let body = egui::pos2(200.0, 170.0);
            frame(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(body), button(body, true)],
                false,
            );
            frame(
                &ctx,
                &mut draft,
                &mut selected,
                vec![button(body, false)],
                false,
            );
            assert_eq!(selected, Some(0), "click selection {edge:?}");
            frame(&ctx, &mut draft, &mut selected, vec![], false);
            let rect = egui::Rect::from_min_size(egui::pos2(140.0, 140.0), egui::vec2(120.0, 60.0));
            let handle = handle_center(rect, edge);
            let delta = egui::vec2(edge[0] as f32 * 12.0, edge[1] as f32 * 8.0);
            frame(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(handle), button(handle, true)],
                false,
            );
            frame(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(handle + delta)],
                false,
            );
            let width = number(&draft.parts[0], "Width", 1).unwrap() as f32;
            let height = number(&draft.parts[0], "Height", 1).unwrap() as f32;
            assert_eq!(
                width,
                120.0 + if edge[0] == 0 { 0.0 } else { 12.0 },
                "width {edge:?}"
            );
            assert_eq!(
                height,
                60.0 + if edge[1] == 0 { 0.0 } else { 8.0 },
                "height {edge:?}"
            );
            let screen =
                egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(500.0, 400.0));
            assert_eq!(
                root_rect(&draft.parts[0], egui::vec2(width, height), screen, 1.0),
                resize_rect(rect, edge, delta, None),
                "bounds {edge:?}"
            );
        }
    }

    #[test]
    fn child_drag_does_not_move_its_group_but_size_handles_change_own_dimensions() {
        let ctx = egui::Context::default();
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
        let mut group = part("Row", "Row", &[("Width", "150"), ("Height", "80")]);
        group.children.push("A".into());
        let mut child = part(
            "A",
            "Button",
            &[
                ("Width", "40"),
                ("Height", "20"),
                ("Label", "Go"),
                ("X", "999"),
                ("Y", "-42"),
                ("Hold", "BottomRight"),
                ("FutureField", "keep"),
            ],
        );
        child.parent = Some("Row".into());
        let mut draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["Row".into()],
            parts: vec![group, child],
        };
        let original = draft.clone();
        let mut selected = Some(1);
        frame(&ctx, &mut draft, &mut selected, vec![], false);
        let pos = egui::pos2(55.0, 50.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(pos), button(pos, true)],
            false,
        );
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(pos + egui::vec2(12.0, 0.0))],
            false,
        );
        assert_eq!(draft, original);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![button(pos + egui::vec2(12.0, 0.0), false)],
            false,
        );
        selected = Some(1);
        frame(&ctx, &mut draft, &mut selected, vec![], false);
        let handle = egui::pos2(80.0, 60.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(handle), button(handle, true)],
            false,
        );
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(handle + egui::vec2(15.0, 10.0))],
            false,
        );
        assert_eq!(field(&draft.parts[1], "Width"), Some("55"));
        assert_eq!(field(&draft.parts[1], "Height"), Some("30"));
        for key in ["X", "Y", "Hold", "FutureField"] {
            assert_eq!(field(&draft.parts[1], key), field(&original.parts[1], key));
        }
        assert_eq!(draft.parts[0], original.parts[0]);
        let end = handle + egui::vec2(22.0, 14.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(end), button(end, false)],
            false,
        );
        assert_eq!(field(&draft.parts[1], "Width"), Some("62"));
        assert_eq!(field(&draft.parts[1], "Height"), Some("34"));
        for key in ["X", "Y", "Hold", "FutureField"] {
            assert_eq!(field(&draft.parts[1], key), field(&original.parts[1], key));
        }
        assert_eq!(draft.parts[0], original.parts[0]);
        assert!(!preview_gesture_active(&ctx));
        let id =
            egui::Id::unique(("map-interface-preview-resize", 1_usize, 4_usize)).with("origin");
        assert!(ctx.data(|d| d.get_temp::<Gesture>(id)).is_none());
    }

    #[test]
    fn empty_bottom_right_image_can_be_selected_and_resized_without_loading_art() {
        let ctx = egui::Context::default();
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
        let mut draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["A".into()],
            parts: vec![part(
                "A",
                "Image",
                &[
                    ("Hold", "BottomRight"),
                    ("Art", "missing.shp"),
                    ("X", "30"),
                    ("Y", "30"),
                ],
            )],
        };
        let mut selected = None;
        frame(&ctx, &mut draft, &mut selected, vec![], false);
        // The proxy is 32x24 at [478,386] within the screen, anchored inward.
        let body = egui::pos2(491.0, 396.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(body), button(body, true)],
            false,
        );
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![button(body, false)],
            false,
        );
        assert_eq!(selected, Some(0));
        assert_eq!(field(&draft.parts[0], "Width"), None);
        frame(&ctx, &mut draft, &mut selected, vec![], false);
        let handle = egui::pos2(510.0, 410.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(handle), button(handle, true)],
            false,
        );
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(handle + egui::vec2(12.0, 8.0))],
            false,
        );
        assert_eq!(field(&draft.parts[0], "Width"), Some("44"));
        assert_eq!(field(&draft.parts[0], "Height"), Some("32"));
        assert_eq!(field(&draft.parts[0], "Art"), Some("missing.shp"));
    }

    #[test]
    fn passive_and_preview_only_frames_preserve_draft_and_hide_container_guides() {
        let mut group = part(
            "Row",
            "Row",
            &[
                ("Width", "90"),
                ("Height", "30"),
                ("FutureField", "untouched"),
            ],
        );
        group.source_name = Some("OldRow".into());
        let mut draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["Row".into()],
            parts: vec![group],
        };
        let original = draft.clone();
        let ctx = egui::Context::default();
        let mut selected = Some(0);
        let editing_shapes = frame(&ctx, &mut draft, &mut selected, vec![], false);
        assert_eq!(draft, original);
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_ONLY_ID), true));
        let pure_shapes = frame(&ctx, &mut draft, &mut selected, vec![], true);
        assert!(pure_shapes < editing_shapes);
        let p = egui::pos2(65.0, 50.0);
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(p), button(p, true)],
            true,
        );
        frame(
            &ctx,
            &mut draft,
            &mut selected,
            vec![egui::Event::PointerMoved(p + egui::vec2(40.0, 10.0))],
            true,
        );
        assert_eq!(draft, original);
    }

    #[test]
    fn root_drag_applies_release_frame_endpoint_before_clearing_snapshot() {
        let screen = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(500.0, 400.0));
        for scale in [0.75, 1.0, 1.5] {
            for anchor in ["TopLeft", "Middle", "BottomRight"] {
                let ctx = egui::Context::default();
                ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
                let mut draft = Draft {
                    source_sections: Vec::new(),
                    roots: vec!["A".into()],
                    parts: vec![part(
                        "A",
                        "Button",
                        &[
                            ("X", "100"),
                            ("Y", "100"),
                            ("Hold", anchor),
                            ("Width", "120"),
                            ("Height", "60"),
                            ("Label", "Go"),
                            ("FutureField", "keep"),
                        ],
                    )],
                };
                let original = draft.clone();
                let mut selected = Some(0);
                let bounds = root_rect(&draft.parts[0], egui::vec2(120.0, 60.0), screen, scale);
                let press = bounds.center();
                frame_scaled(&ctx, &mut draft, &mut selected, vec![], false, scale);
                frame_scaled(
                    &ctx,
                    &mut draft,
                    &mut selected,
                    vec![egui::Event::PointerMoved(press), button(press, true)],
                    false,
                    scale,
                );
                frame_scaled(
                    &ctx,
                    &mut draft,
                    &mut selected,
                    vec![egui::Event::PointerMoved(
                        press + egui::vec2(12.0, 8.0) * scale,
                    )],
                    false,
                    scale,
                );
                assert!(preview_gesture_active(&ctx), "{anchor} at {scale}");
                let delta = egui::vec2(27.0, 19.0) * scale;
                let end = press + delta;
                frame_scaled(
                    &ctx,
                    &mut draft,
                    &mut selected,
                    vec![egui::Event::PointerMoved(end), button(end, false)],
                    false,
                    scale,
                );
                assert_eq!(
                    root_rect(&draft.parts[0], egui::vec2(120.0, 60.0), screen, scale),
                    bounds.translate(delta),
                    "release endpoint {anchor} at {scale}"
                );
                for key in ["Hold", "Width", "Height", "Label", "FutureField"] {
                    assert_eq!(field(&draft.parts[0], key), field(&original.parts[0], key));
                }
                assert!(!preview_gesture_active(&ctx));
                let id = egui::Id::unique(("map-interface-preview-drag-start", 0_usize));
                assert!(ctx.data(|d| d.get_temp::<Gesture>(id)).is_none());
                let released = draft.clone();
                frame_scaled(&ctx, &mut draft, &mut selected, vec![], false, scale);
                assert_eq!(draft, released, "no replay after release");
            }
        }
    }

    #[test]
    fn all_eight_handles_apply_release_frame_endpoint_before_clearing_snapshot() {
        let screen = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(500.0, 400.0));
        for scale in [1.0, 1.5] {
            for (slot, edge) in HANDLES.into_iter().enumerate() {
                let ctx = egui::Context::default();
                ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
                let mut draft = Draft {
                    source_sections: Vec::new(),
                    roots: vec!["A".into()],
                    parts: vec![part(
                        "A",
                        "Button",
                        &[
                            ("X", "100"),
                            ("Y", "100"),
                            ("Width", "120"),
                            ("Height", "60"),
                            ("Label", "Go"),
                            ("FutureField", "keep"),
                        ],
                    )],
                };
                let mut selected = Some(0);
                let bounds = root_rect(&draft.parts[0], egui::vec2(120.0, 60.0), screen, scale);
                let press = handle_center(bounds, edge);
                frame_scaled(&ctx, &mut draft, &mut selected, vec![], false, scale);
                frame_scaled(
                    &ctx,
                    &mut draft,
                    &mut selected,
                    vec![egui::Event::PointerMoved(press), button(press, true)],
                    false,
                    scale,
                );
                let step = egui::vec2(edge[0] as f32 * 9.0, edge[1] as f32 * 7.0) * scale;
                frame_scaled(
                    &ctx,
                    &mut draft,
                    &mut selected,
                    vec![egui::Event::PointerMoved(press + step)],
                    false,
                    scale,
                );
                assert!(preview_gesture_active(&ctx), "handle {edge:?} at {scale}");
                let delta = egui::vec2(edge[0] as f32 * 23.0, edge[1] as f32 * 17.0);
                let end = press + delta * scale;
                frame_scaled(
                    &ctx,
                    &mut draft,
                    &mut selected,
                    vec![egui::Event::PointerMoved(end), button(end, false)],
                    false,
                    scale,
                );
                let size = egui::vec2(
                    120.0 + if edge[0] == 0 { 0.0 } else { 23.0 },
                    60.0 + if edge[1] == 0 { 0.0 } else { 17.0 },
                );
                let origin = egui::vec2(
                    100.0 + if edge[0] < 0 { -23.0 } else { 0.0 },
                    100.0 + if edge[1] < 0 { -17.0 } else { 0.0 },
                );
                assert_eq!(preview_size(&draft, 0, 0), size, "size {edge:?} at {scale}");
                assert_eq!(
                    root_rect(&draft.parts[0], size, screen, scale),
                    egui::Rect::from_min_size(screen.min + origin * scale, size * scale),
                    "release bounds {edge:?} at {scale}"
                );
                assert_eq!(field(&draft.parts[0], "FutureField"), Some("keep"));
                assert!(!preview_gesture_active(&ctx));
                let id = egui::Id::unique(("map-interface-preview-resize", 0_usize, slot))
                    .with("origin");
                assert!(ctx.data(|d| d.get_temp::<Gesture>(id)).is_none());
                let released = draft.clone();
                frame_scaled(&ctx, &mut draft, &mut selected, vec![], false, scale);
                assert_eq!(draft, released, "no replay after handle release");
            }
        }
    }

    fn filled_group(typ: &str, offset: i32) -> Draft {
        let offset = offset.to_string();
        let mut group = part(
            "Group",
            typ,
            &[
                ("X", &offset),
                ("Y", &offset),
                ("Width", "120"),
                ("Height", "60"),
                ("Gap", "0"),
                ("FutureField", "keep"),
            ],
        );
        group.source_name = Some("OriginalGroup".into());
        group.children = vec!["C0".into(), "C1".into()];
        let mut parts = vec![group];
        for name in ["C0", "C1"] {
            let (width, height) = if typ == "Row" {
                ("60", "60")
            } else {
                ("120", "30")
            };
            let mut child = part(
                name,
                "Button",
                &[
                    ("Width", width),
                    ("Height", height),
                    ("Label", name),
                    ("X", "999"),
                    ("Y", "-42"),
                    ("Hold", "BottomRight"),
                    ("FutureChildField", "untouched"),
                ],
            );
            child.parent = Some("Group".into());
            parts.push(child);
        }
        Draft {
            source_sections: Vec::new(),
            roots: vec!["Group".into()],
            parts,
        }
    }

    #[test]
    fn selected_filled_groups_have_priority_move_grip_and_release_endpoint() {
        let screen = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(500.0, 400.0));
        for typ in ["Row", "Column"] {
            // At zero the grip overlays a child; further down it sits above the
            // container. Both must drag without selecting/moving that child.
            for offset in [0, 80] {
                let ctx = egui::Context::default();
                ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), false));
                let mut draft = filled_group(typ, offset);
                let original = draft.clone();
                let mut selected = Some(0);
                let size = preview_size(&draft, 0, 0);
                let bounds = root_rect(&draft.parts[0], size, screen, 1.0);
                frame(&ctx, &mut draft, &mut selected, vec![], false);
                let id = egui::Id::unique(("map-interface-preview-group-grip", 0_usize));
                let grip = ctx
                    .read_response(id)
                    .expect("selected group move grip")
                    .rect;
                let press = grip.center();
                if offset == 0 {
                    assert!(
                        preview_group_children(&draft, 0, 0)
                            .0
                            .iter()
                            .any(|(_, rect)| {
                                rect.translate(bounds.min.to_vec2()).contains(press)
                            }),
                        "the grip must win a genuinely overlapping child"
                    );
                } else {
                    assert!(grip.bottom() < bounds.top(), "prefer outside title space");
                }
                frame(
                    &ctx,
                    &mut draft,
                    &mut selected,
                    vec![egui::Event::PointerMoved(press), button(press, true)],
                    false,
                );
                frame(
                    &ctx,
                    &mut draft,
                    &mut selected,
                    vec![egui::Event::PointerMoved(press + egui::vec2(11.0, 6.0))],
                    false,
                );
                assert_eq!(selected, Some(0), "grip must beat child hit testing");
                assert_eq!(
                    field(&draft.parts[0], "X"),
                    Some((offset + 11).to_string().as_str())
                );
                assert!(preview_gesture_active(&ctx));
                let end = press + egui::vec2(29.0, 19.0);
                frame(
                    &ctx,
                    &mut draft,
                    &mut selected,
                    vec![egui::Event::PointerMoved(end), button(end, false)],
                    false,
                );
                let mut expected = original;
                *field_mut_or_insert(&mut expected.parts[0], "X", "") = (offset + 29).to_string();
                *field_mut_or_insert(&mut expected.parts[0], "Y", "") = (offset + 19).to_string();
                assert_eq!(
                    draft, expected,
                    "only root position changes: {typ} at {offset}"
                );
                assert_eq!(
                    preview_size(&draft, 0, 0),
                    size,
                    "grip never affects runtime size"
                );
                assert!(!preview_gesture_active(&ctx));
                assert!(
                    ctx.data(|d| d.get_temp::<Gesture>(id.with("origin")))
                        .is_none()
                );
                frame(&ctx, &mut draft, &mut selected, vec![], false);
                assert_eq!(draft, expected, "no replay after grip release");
            }
        }
    }

    #[test]
    fn preview_only_hides_group_grip_and_preserves_filled_group_data() {
        for disabled in [false, true] {
            let ctx = egui::Context::default();
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique(PREVIEW_ONLY_ID), true));
            let mut draft = filled_group("Row", 0);
            let original = draft.clone();
            let mut selected = Some(0);
            frame(&ctx, &mut draft, &mut selected, vec![], disabled);
            let id = egui::Id::unique(("map-interface-preview-group-grip", 0_usize));
            assert!(
                ctx.read_response(id).is_none(),
                "no hidden interactive grip"
            );
            // The normal grip falls inside the filled child at this position.
            let press = egui::pos2(78.0, 57.0);
            frame(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(press), button(press, true)],
                disabled,
            );
            frame(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(press + egui::vec2(12.0, 8.0))],
                disabled,
            );
            let end = press + egui::vec2(29.0, 19.0);
            frame(
                &ctx,
                &mut draft,
                &mut selected,
                vec![egui::Event::PointerMoved(end), button(end, false)],
                disabled,
            );
            assert_eq!(draft, original);
            assert_eq!(selected, Some(0));
            assert!(!preview_gesture_active(&ctx));
            assert!(
                ctx.data(|d| d.get_temp::<Gesture>(id.with("origin")))
                    .is_none()
            );
        }
    }
    #[test]
    fn preview_geometry_obeys_the_runtime_8192_pixel_limit() {
        let p = part(
            "Large",
            "Bar",
            &[
                ("X", "9000"),
                ("Y", "-9000"),
                ("Width", "9000"),
                ("Height", "9000"),
            ],
        );
        assert_eq!(number(&p, "X", -FAR), Some(8192));
        assert_eq!(number(&p, "Y", -FAR), Some(-8192));
        assert_eq!(number(&p, "Width", 1), Some(8192));
        let rect = root_rect(
            &p,
            egui::vec2(8192., 8192.),
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920., 1080.)),
            1.,
        );
        assert_eq!(rect.min, egui::pos2(8192., -8192.));
        let mut edited = p.clone();
        write_geometry(&mut edited, &p, "Width", 20000., 100.);
        assert_eq!(
            field(&edited, "Width"),
            Some("9000"),
            "unchanged clamped values retain source spelling"
        );
        write_geometry(&mut edited, &p, "X", -20000., 0.);
        assert_eq!(field(&edited, "X"), Some("-8192"));
    }
}
