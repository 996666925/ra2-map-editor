//! Terrain palette symbols use a 16 point grid at any display scale.
use super::{TerrainMode, egui, theme};

pub(super) fn symbol(mode: TerrainMode, selected: bool) -> egui::Atom<'static> {
    use TerrainMode::*;
    egui::Atom::paint(egui::Vec2::splat(16.), move |ui, args| {
        let painter = ui.painter().with_clip_rect(args.rect);
        let color = if selected {
            egui::Color32::WHITE
        } else {
            match mode {
                Water | WaterOutline | WaterPolyline | IceFill | LandFill | ShoreRepair
                | CoastalCliff => theme::BLUE,
                Road | RoadPolyline | RoadCut | Bridge => theme::WARNING,
                Subtile | Fill | Template => theme::MINT,
                _ => theme::ACCENT,
            }
        };
        let at = |x: i8, y: i8| args.rect.min + egui::vec2(x.into(), y.into());
        let path = |points: &[(i8, i8)]| {
            painter.add(egui::Shape::line(
                points.iter().map(|&(x, y)| at(x, y)).collect(),
                egui::Stroke::new(1.3, color),
            ));
        };
        let diamond = |y| path(&[(1, y), (8, y - 3), (15, y), (8, y + 3), (1, y)]);
        let wave = |y| path(&[(1, y), (4, y - 1), (8, y + 1), (12, y - 1), (15, y)]);
        let cut = || path(&[(2, 14), (14, 2)]);
        match mode {
            Subtile => {
                path(&[(5, 9), (12, 1), (15, 4), (7, 11)]);
                path(&[
                    (5, 9),
                    (3, 10),
                    (2, 13),
                    (1, 14),
                    (5, 14),
                    (7, 12),
                    (7, 11),
                    (5, 9),
                ]);
            }
            Fill => {
                path(&[(2, 8), (8, 2), (14, 8), (2, 8), (7, 13), (12, 8)]);
                path(&[(4, 1), (8, 5)]);
                painter.circle_filled(at(14, 12), 1.5, color);
            }
            Template => {
                diamond(8);
                path(&[(1, 8), (1, 12), (8, 15), (15, 12), (15, 8)]);
                path(&[(8, 11), (8, 15)]);
            }
            Raise | Lower => {
                let (tip, tail) = if mode == Raise { (1, 9) } else { (9, 1) };
                path(&[(8, tip), (8, tail)]);
                path(&[(4, 5), (8, tip), (12, 5)]);
                diamond(12);
            }
            Flatten => {
                path(&[(1, 7), (15, 7)]);
                path(&[(5, 2), (8, 5), (11, 2)]);
                path(&[(5, 13), (8, 10), (11, 13)]);
            }
            HeightFill | Plateau | PlateauCut => {
                diamond(5);
                path(&[(1, 5), (1, 11), (8, 14), (15, 11), (15, 5)]);
                match mode {
                    HeightFill => path(&[(1, 8), (8, 11), (15, 8)]),
                    PlateauCut => cut(),
                    _ => path(&[(8, 8), (8, 14)]),
                }
            }
            RampEntrance => {
                path(&[(1, 13), (14, 3), (14, 13), (1, 13)]);
                path(&[(2, 8), (10, 2)]);
            }
            CliffHeightRepair | CliffRepair | CliffOutline | CliffPolyline | CoastalCliff => {
                path(&[(1, 5), (6, 2), (10, 6), (15, 3)]);
                for (x, y) in [(1, 5), (6, 2), (10, 6), (15, 3)] {
                    path(&[(x, y), (x, y + 4)]);
                }
                match mode {
                    CliffOutline => path(&[(1, 9), (1, 12), (8, 15), (15, 12), (15, 7)]),
                    CliffRepair => path(&[(5, 11), (8, 14), (13, 9)]),
                    CliffHeightRepair => path(&[(2, 13), (14, 13)]),
                    CoastalCliff => wave(13),
                    _ => {}
                }
            }
            Water | WaterOutline | WaterPolyline | LandFill | ShoreRepair => {
                wave(9);
                wave(13);
                match mode {
                    Water => path(&[(2, 6), (2, 2), (14, 2), (14, 6)]),
                    WaterOutline => path(&[(1, 6), (8, 1), (15, 6)]),
                    LandFill => path(&[(1, 5), (15, 5)]),
                    ShoreRepair => path(&[(5, 3), (8, 6), (13, 1)]),
                    _ => wave(4),
                }
            }
            IceFill => {
                for (x, y) in [(8, 1), (2, 5), (2, 11)] {
                    path(&[(x, y), (16 - x, 16 - y)]);
                }
            }
            Road | RoadCut => {
                path(&[(2, 14), (5, 2)]);
                path(&[(11, 2), (14, 14)]);
                if mode == RoadCut {
                    cut();
                } else {
                    path(&[(8, 3), (8, 6)]);
                    path(&[(8, 10), (8, 13)]);
                }
            }
            RoadPolyline => {
                path(&[(2, 14), (2, 6), (9, 6), (9, 1)]);
                path(&[(7, 14), (7, 11), (14, 11), (14, 1)]);
            }
            Bridge => {
                path(&[(1, 7), (15, 7)]);
                for x in [3, 13] {
                    path(&[(x, 3), (x, 12)]);
                }
                wave(14);
            }
        }
    })
}
