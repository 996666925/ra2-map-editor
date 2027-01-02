//! Half-cell texels in map coordinates. One level of elevation moves the
//! diamond by exactly one texel in each axis. Odd levels need no rounding.
use super::*;
use ra2_map_scene::navigation::Reason;
use std::collections::HashMap;

const SIDE: i32 = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shade {
    None,
    Outside,
    Blocked,
    Conditional,
    Unknown,
    Reached,
    Disconnected,
}

impl Shade {
    fn for_cell(reason: Reason, outcome: Option<Outcome>) -> Self {
        match reason {
            Reason::Open => match outcome {
                Some(Outcome::Indeterminate) => Self::Unknown,
                Some(Outcome::Disconnected) => Self::Disconnected,
                Some(Outcome::Reached) => Self::Reached,
                _ => Self::None,
            },
            Reason::Outside => Self::Outside,
            Reason::Unknown => Self::Unknown,
            Reason::Conditional => Self::Conditional,
            _ => Self::Blocked,
        }
    }

    fn color(self) -> Color32 {
        match self {
            Self::None => Color32::TRANSPARENT,
            Self::Outside => Color32::from_black_alpha(185),
            Self::Blocked => Color32::from_rgb(245, 77, 74),
            Self::Conditional => Color32::from_rgb(255, 187, 58),
            Self::Unknown => Color32::from_rgb(198, 128, 255),
            Self::Reached => Color32::from_rgb(47, 214, 187).gamma_multiply(0.68),
            Self::Disconnected => Color32::from_rgb(136, 151, 168),
        }
    }
}

/// Top tip of a texel in the world coordinate system.
fn tip([x, y]: [i32; 2]) -> Pos2 {
    pos2((x - y) as f32 * 15., (x + y) as f32 * 7.5 + 15.)
}

struct Page {
    image: egui::ColorImage,
    marks: Vec<([i32; 2], Shade)>,
}

fn stamp(pages: &mut HashMap<[i32; 2], Page>, origin: [i32; 2], shade: Shade) {
    // A diamond spans at most two pages per dimension, including when
    // elevation projects it past the NW edge of the original map grid.
    let [x, y] = origin;
    let first = origin.map(|v| v.div_euclid(SIDE));
    let last = origin.map(|v| (v + 1).div_euclid(SIDE));
    for py in first[1]..=last[1] {
        for px in first[0]..=last[0] {
            let key = [px, py];
            let page = if shade == Shade::None {
                let Some(page) = pages.get_mut(&key) else {
                    continue;
                };
                page
            } else {
                pages.entry(key).or_insert_with(|| Page {
                    image: egui::ColorImage::filled([SIDE as usize; 2], Color32::TRANSPARENT),
                    marks: Vec::new(),
                })
            };
            let u = x - px * SIDE;
            let v = y - py * SIDE;
            let color = shade.color();
            for j in v.max(0)..(v + 2).min(SIDE) {
                for i in u.max(0)..(u + 2).min(SIDE) {
                    page.image[(i as usize, j as usize)] = color;
                }
            }
            if key == first && !matches!(shade, Shade::None | Shade::Reached | Shade::Outside) {
                page.marks.push((origin, shade));
            }
        }
    }
}

pub(super) struct Tile {
    pub(super) bounds: Rect,
    corners: [Pos2; 4],
    texture: egui::TextureHandle,
    marks: Vec<(Pos2, Shade)>,
}

pub(super) fn build(
    ctx: &egui::Context,
    grid: &Grid,
    search: Option<&Search>,
    flat: bool,
    pick: Pick,
) -> Vec<Tile> {
    let mut pages = HashMap::new();
    // Grid iteration places the entire deck layer after the lower plane.
    // Even an open deck must erase the river's blocking tint underneath.
    for (at, node) in grid.iter() {
        if (pick == Pick::Ground && at.deck) || (pick == Pick::Deck && !at.deck) {
            continue;
        }
        let z = if flat { 0 } else { i32::from(node.height) };
        let origin = at.cell.map(|c| 2 * i32::from(c) - z);
        let outcome = search.map(|s| s.status(grid, at));
        stamp(&mut pages, origin, Shade::for_cell(node.reason, outcome));
    }
    pages
        .into_iter()
        .map(|([px, py], page)| {
            let [x, y] = [px * SIDE, py * SIDE];
            let corners = [[x, y], [x + SIDE, y], [x, y + SIDE], [x + SIDE, y + SIDE]].map(tip);
            let marks = page
                .marks
                .into_iter()
                .filter_map(|(uv, shade)| {
                    // A later cell or deck may have occluded this symbol.
                    let ij = uv.map(|n| n.rem_euclid(SIDE) as usize);
                    (page.image[(ij[0], ij[1])] == shade.color())
                        .then(|| (tip(uv) + vec2(0., 15.), shade))
                })
                .collect();
            Tile {
                bounds: Rect::from_points(&corners).expand(30.),
                corners,
                texture: ctx.load_texture(
                    "navigation-mask",
                    page.image,
                    egui::TextureOptions::NEAREST,
                ),
                marks,
            }
        })
        .collect()
}

impl Tile {
    pub(super) fn draw(
        &self,
        painter: &Painter,
        world: Rect,
        project: impl Fn(Pos2) -> Pos2,
        zoom: f32,
        opacity: f32,
    ) {
        if opacity <= 0. {
            return;
        }
        let color = Color32::WHITE.gamma_multiply(opacity);
        let mut mesh = egui::Mesh::with_texture(self.texture.id());
        for (pos, uv) in self
            .corners
            .into_iter()
            .zip([[0., 0.], [1., 0.], [0., 1.], [1., 1.]])
        {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: project(pos),
                uv: uv.into(),
                color,
            });
        }
        mesh.indices.extend([0, 1, 2, 2, 1, 3]);
        painter.add(Shape::mesh(mesh));
        if zoom < flat_view::CELL_LABEL_ZOOM {
            return;
        }
        let visible = world.expand(15.);
        let dark_marks = opacity > 0.7;
        let opacity = (opacity * 2.).min(1.);
        let mut symbols = egui::Mesh::default();
        let mut question = None;
        for &(at, shade) in &self.marks {
            if !visible.contains(at) {
                continue;
            }
            let p = project(at);
            let color = shade.color().gamma_multiply(opacity);
            let r = (zoom * 6.).min(12.);
            let index = symbols.vertices.len() as u32;
            let offsets = match shade {
                Shade::Blocked => [[-1., 0.34], [0.72, -0.56], [1., -0.34], [-0.72, 0.56]],
                Shade::Conditional => [[0., -0.9], [0.9, 0.65], [-0.9, 0.65], [0., -0.9]],
                Shade::Disconnected => [[0., -0.45], [0.45, 0.], [0., 0.45], [-0.45, 0.]],
                Shade::Unknown => {
                    let glyph = question.get_or_insert_with(|| {
                        painter.layout_no_wrap(
                            "?".to_owned(),
                            egui::FontId::proportional(14.),
                            Color32::WHITE.gamma_multiply(opacity),
                        )
                    });
                    painter.galley(p - glyph.size() * 0.5, glyph.clone(), color);
                    continue;
                }
                _ => continue,
            };
            for [x, y] in offsets {
                symbols.colored_vertex(
                    p + vec2(x, y) * r,
                    if dark_marks || shade == Shade::Disconnected {
                        INK.gamma_multiply(opacity)
                    } else {
                        color
                    },
                );
            }
            symbols
                .indices
                .extend([index, index + 1, index + 2, index + 2, index + 3, index]);
        }
        if !symbols.is_empty() {
            painter.add(Shape::mesh(symbols));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevated_texel_matches_iso_center_and_crosses_all_four_pages() {
        let at = Endpoint {
            cell: [64, 64],
            deck: true,
        };
        let origin = at.cell.map(|n| i32::from(n) * 2 - 1);
        assert_eq!(tip(origin) + vec2(0., 15.), center(at, 1, false));
        let mut pages = HashMap::new();
        stamp(&mut pages, origin, Shade::Blocked);
        assert_eq!(pages.len(), 4);
        assert_eq!(pages.values().map(|p| p.marks.len()).sum::<usize>(), 1);
        for page in pages.values() {
            assert_eq!(
                page.image
                    .pixels()
                    .iter()
                    .filter(|&&p| p == Shade::Blocked.color())
                    .count(),
                1
            );
        }
        stamp(&mut pages, origin, Shade::None);
        assert!(
            pages
                .values()
                .all(|p| p.image.pixels().iter().all(|&c| c == Color32::TRANSPARENT))
        );
    }

    #[test]
    fn blocked_unknown_and_isolated_remain_distinct() {
        assert_eq!(
            Shade::for_cell(Reason::Water, Some(Outcome::BlockedGoal)),
            Shade::Blocked
        );
        assert_eq!(
            Shade::for_cell(Reason::Open, Some(Outcome::Indeterminate)),
            Shade::Unknown
        );
        assert_eq!(
            Shade::for_cell(Reason::Open, Some(Outcome::Disconnected)),
            Shade::Disconnected
        );
        assert_eq!(
            Shade::for_cell(Reason::Open, Some(Outcome::BlockedStart)),
            Shade::None
        );
    }
}
