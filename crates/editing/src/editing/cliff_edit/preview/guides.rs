//! Gesture outlines and handles stay on top of both valid and rejected previews.
use super::*;

impl View<'_> {
    pub(super) fn unplanned(&self, draft: &Draft<'_>, labels: &mut MarkerLabels) {
        let g = draft.gesture;
        let at = draft.at;
        match g.mode {
            TerrainMode::RampEntrance if g.ramp.is_some() => {}
            // The cut tools draw their own guide on the original terrain below.
            TerrainMode::PlateauCut => {}
            TerrainMode::Plateau
            | TerrainMode::CliffHeightRepair
            | TerrainMode::Water
            | TerrainMode::LandFill
            | TerrainMode::CoastalCliff => {
                for cell in cliff_tools::rectangle(g.start, at) {
                    self.outline(cell, g.base, draft.plan_color());
                }
            }
            TerrainMode::WaterPolyline
            | TerrainMode::RoadPolyline
            | TerrainMode::ShoreRepair
            | TerrainMode::CliffRepair => {}
            _ => {
                for (a, b) in g
                    .path
                    .iter()
                    .zip(g.path.iter().skip(1).chain(std::iter::once(&at)))
                {
                    for cell in cell_line(*a, *b) {
                        self.outline(cell, g.base, draft.plan_color());
                    }
                }
            }
        }
        let hint = draft.error.unwrap_or_else(|| {
            if g.mode == TerrainMode::RoadPolyline {
                tr!(terrain.click_drag_add_road_segments_enter)
            } else {
                tr!(terrain.cannot_generate_preview)
            }
        });
        labels.terrain_hint(self.painter, hint, draft.guide_color());
    }

    pub(super) fn guides(&self, draft: &Draft<'_>) {
        let g = draft.gesture;
        match g.mode {
            TerrainMode::RampEntrance => {
                if let Some(options) = g.ramp {
                    self.ramp(g, draft.at, options, draft.guide_color());
                }
            }
            TerrainMode::Road => self.road(g, draft.at, draft.plan_color()),
            TerrainMode::PlateauCut => match &g.cut {
                Some(cut) => self.cut_line(g, draft.at, cut, draft.cut.side, draft.guide_color()),
                None => self.cut_rectangle(g.start, draft.at),
            },
            mode if click_polyline(mode) => self.polyline(draft),
            _ => {}
        }
    }

    fn ramp(&self, g: &Gesture, at: Cell, options: RampOptions, guide_color: Color32) {
        let end_level = options.end_level.unwrap_or_else(|| self.level(at));
        let start = self.center(g.start, g.base);
        let end = self.center(at, end_level);
        let guide = Stroke::new(2., guide_color);
        self.painter
            .extend(Shape::dashed_line(&[start, end], guide, 6., 3.));
        for (cell, point) in [(g.start, start), (at, end)] {
            let surface = self.surface(cell);
            if surface != point {
                self.painter
                    .line_segment([surface, point], Stroke::new(1., guide_color));
                self.painter.circle_filled(surface, 2., guide_color);
            }
        }
        self.painter.circle_stroke(start, 5., guide);
        self.painter.circle_filled(end, 4., guide_color);
    }

    fn road(&self, g: &Gesture, at: Cell, color: Color32) {
        let end = if g.shift {
            road_tools::axis_endpoint(g.start, at)
        } else {
            at
        };
        self.painter.extend(Shape::dashed_line(
            &[self.surface(g.start), self.surface(end)],
            Stroke::new(1.5, color),
            6.,
            4.,
        ));
    }

    fn polyline(&self, draft: &Draft<'_>) {
        let g = draft.gesture;
        let Some(&last) = g.path.last() else { return };
        let water = g.mode == TerrainMode::WaterPolyline;
        let road = g.mode == TerrainMode::RoadPolyline;
        let at = if road {
            g.road_endpoint(draft.at)
        } else {
            draft.at
        };
        let position = |cell| {
            if water || road {
                self.surface(cell)
            } else {
                self.center(cell, g.base)
            }
        };
        let color = draft.plan_color();
        let fixed = Stroke::new(2., Color32::YELLOW);
        let close_water = water && g.path.len() >= 3;
        if close_water {
            self.painter.extend(Shape::dashed_line(
                &[position(last), position(g.start)],
                Stroke::new(2., color),
                6.,
                4.,
            ));
        }
        let next = g
            .path
            .iter()
            .copied()
            .skip(1)
            .chain((at != last).then_some(at));
        for (i, (&from, to)) in g.path.iter().zip(next).enumerate() {
            let a = position(from);
            let b = position(to);
            if i + 1 < g.path.len() {
                self.painter.line_segment([a, b], fixed);
            } else if !close_water || at != g.start {
                let guide = if road {
                    Stroke::new(2., draft.guide_color())
                } else {
                    fixed
                };
                self.painter
                    .extend(Shape::dashed_line(&[a, b], guide, 6., 4.));
            }
            if !water && !road && a.distance(b) > 12. {
                let d = (b - a).normalized();
                let normal = egui::vec2(d.y, -d.x) * if g.high_left { 1. } else { -1. };
                self.painter
                    .arrow(a + (b - a) * 0.5, normal * 18., Stroke::new(2., color));
            }
        }
        for (i, &vertex) in g.path.iter().enumerate() {
            self.painter
                .circle_stroke(position(vertex), if i == 0 { 6. } else { 3. }, fixed);
        }
    }

    fn cut_rectangle(&self, start: Cell, at: Cell) {
        // The cut result is projected at its new heights. Keep the drag
        // rectangle on the unchanged surface so its corners track the mouse.
        let [min_x, min_y] = [start[0].min(at[0]), start[1].min(at[1])];
        let [max_x, max_y] = [start[0].max(at[0]), start[1].max(at[1])];
        let stroke = Stroke::new(2., Color32::YELLOW);
        let edge = |cell, a: usize, b: usize| {
            if let Some((_, points)) = self.cell_points(cell, self.level(cell)) {
                self.painter.line_segment([points[a], points[b]], stroke);
            }
        };
        // Diamond vertices are ordered top, right, bottom, left.
        for x in min_x..=max_x {
            edge([x, min_y], 0, 1);
            edge([x, max_y], 2, 3);
        }
        for y in min_y..=max_y {
            edge([min_x, y], 3, 0);
            edge([max_x, y], 1, 2);
        }
        for cell in [start, at] {
            let center = self.surface(cell);
            self.painter.circle_filled(center, 3., stroke.color);
        }
    }

    fn cut_line(
        &self,
        g: &Gesture,
        at: Cell,
        draft: &CutDraft,
        side: CutSide,
        guide_color: Color32,
    ) {
        let level = draft.base().map_or(g.base, |base| base + 4);
        let start = self.center(g.start, level);
        let end = self.center(at, level);
        let guide = Stroke::new(1.25, guide_color);
        let projection = Stroke::new(1., guide_color.gamma_multiply(0.55));
        for (cell, point) in [(g.start, start), (at, end)] {
            let surface = self.surface(cell);
            self.painter.circle_filled(surface, 3., guide_color);
            if surface != point {
                self.painter
                    .extend(Shape::dashed_line(&[surface, point], projection, 3., 3.));
            }
        }
        let direction = end - start;
        let length = direction.length();
        if length > 0. {
            self.painter.line_segment([start, end], guide);
            let along = direction / length;
            let right = egui::vec2(-along.y, along.x);
            let cut_normal = if side == CutSide::Left { -right } else { right };
            let midpoint = start.lerp(end, 0.5);
            let tick = cut_normal * (length / 3.).min(6.);
            let offsets: &[f32] = if length >= 24. { &[-9., 0., 9.] } else { &[0.] };
            for &offset in offsets {
                let mark = midpoint + along * offset;
                self.painter.line_segment([mark, mark + tick], guide);
            }
        }
    }
}
