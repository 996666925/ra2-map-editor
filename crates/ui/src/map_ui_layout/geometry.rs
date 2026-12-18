//! Logical game-pixel operations over exact, explicitly sized component boxes.
use super::*;
use anyhow::{Result, ensure};

fn screen_size(screen: [u32; 2]) -> Result<egui::Vec2> {
    ensure!(
        (320..=7680).contains(&screen[0]) && (200..=4320).contains(&screen[1]),
        "Screen must be 320..7680 by 200..4320 logical pixels"
    );
    Ok(egui::vec2(screen[0] as f32, screen[1] as f32))
}

fn snap_step(grid: Option<u8>) -> Result<Option<f32>> {
    ensure!(
        grid.is_none_or(|step| matches!(step, 4 | 8 | 16)),
        "Grid step must be 4, 8 or 16"
    );
    Ok(grid.map(f32::from))
}

impl Draft {
    pub fn geometry_size(&self, name: &str) -> Result<[i32; 2]> {
        let size = renderer::explicit_size(&self.parts[self.component_index(name)?])?;
        Ok([size.x as i32, size.y as i32])
    }
    pub fn geometry_rect(&self, name: &str, screen: [u32; 2]) -> Result<[i32; 4]> {
        let rect = renderer::exact_component_rect(
            self,
            self.component_index(name)?,
            screen_size(screen)?,
        )?;
        Ok([
            rect.min.x as i32,
            rect.min.y as i32,
            rect.width() as i32,
            rect.height() as i32,
        ])
    }
    pub fn drag_component(&mut self, name: &str, delta: [i32; 2], grid: Option<u8>) -> Result<()> {
        ensure!(
            delta.iter().all(|v| (-8192..=8192).contains(v)),
            "Drag delta exceeds 8192"
        );
        let index = self.component_index(name)?;
        renderer::semantic_drag(
            &mut self.parts[index],
            egui::vec2(delta[0] as f32, delta[1] as f32),
            snap_step(grid)?,
        )
    }
    pub fn resize_component(
        &mut self,
        name: &str,
        screen: [u32; 2],
        edge: [i8; 2],
        delta: [i32; 2],
        grid: Option<u8>,
    ) -> Result<()> {
        ensure!(
            edge != [0, 0] && edge.iter().all(|v| (-1..=1).contains(v)),
            "Unknown resize handle"
        );
        ensure!(
            delta.iter().all(|v| (-8192..=8192).contains(v)),
            "Resize delta exceeds 8192"
        );
        let index = self.component_index(name)?;
        let screen = screen_size(screen)?;
        let rect = renderer::exact_component_rect(self, index, screen)?;
        renderer::semantic_resize(
            &mut self.parts[index],
            screen,
            rect,
            edge,
            egui::vec2(delta[0] as f32, delta[1] as f32),
            snap_step(grid)?,
        )
    }
    pub fn reanchor_component(&mut self, name: &str, screen: [u32; 2], anchor: &str) -> Result<()> {
        ensure!(
            [
                "TopLeft",
                "Top",
                "TopRight",
                "Left",
                "Middle",
                "Right",
                "BottomLeft",
                "Bottom",
                "BottomRight"
            ]
            .iter()
            .any(|a| a.eq_ignore_ascii_case(anchor)),
            "Unknown anchor"
        );
        let index = self.component_index(name)?;
        let part = &mut self.parts[index];
        let screen = screen_size(screen)?;
        renderer::exact_rect(part, screen)?;
        let size = renderer::explicit_size(part)?;
        let same = field(part, "Hold")
            .unwrap_or("TopLeft")
            .eq_ignore_ascii_case(anchor);
        ensure!(
            same || renderer::change_anchor(part, anchor, size, screen),
            "Anchor change would exceed geometry bounds"
        );
        Ok(())
    }
    /// Align selected roots to their combined bounding box or distribute equal gaps.
    /// Selection order is retained as a tie-breaker for coincident components.
    pub fn arrange_components(
        &mut self,
        names: &[String],
        screen: [u32; 2],
        axis: usize,
        alignment: Option<i8>,
    ) -> Result<()> {
        ensure!(
            axis < 2 && alignment.is_none_or(|v| (-1..=1).contains(&v)),
            "Unknown arrangement axis/alignment"
        );
        let minimum = if alignment.is_some() { 2 } else { 3 };
        ensure!(
            (minimum..=128).contains(&names.len()),
            "Select 2..128 roots for alignment or 3..128 for distribution"
        );
        let mut seen = HashSet::new();
        let mut boxes = Vec::new();
        for name in names {
            let index = self.component_index(name)?;
            ensure!(seen.insert(index), "Repeated selected component");
            ensure!(
                self.parts[index].parent.is_none(),
                "Arrange root components; flow layout owns child positions"
            );
            let rect = self.geometry_rect(name, screen)?;
            boxes.push((index, rect[axis] as f32, rect[axis + 2] as f32));
        }
        let lo = boxes.iter().map(|b| b.1).fold(f32::INFINITY, f32::min);
        let hi = boxes
            .iter()
            .map(|b| b.1 + b.2)
            .fold(f32::NEG_INFINITY, f32::max);
        let mut next = self.clone();
        if let Some(along) = alignment {
            for (index, pos, size) in boxes {
                let target = match along {
                    -1 => lo,
                    0 => (lo + hi - size) / 2.,
                    _ => hi - size,
                };
                let mut delta = [0, 0];
                delta[axis] = (target.round() - pos) as i32;
                next.drag_component(&self.parts[index].name, delta, None)?;
            }
        } else {
            boxes.sort_by(|a, b| a.1.total_cmp(&b.1));
            let last = boxes.last().unwrap();
            let distance = last.1 + last.2 - boxes[0].1;
            let total: f32 = boxes.iter().map(|b| b.2).sum();
            ensure!(
                distance >= total,
                "Components do not fit between endpoints without overlap; move endpoints apart first"
            );
            let gap = (distance - total) / (boxes.len() - 1) as f32;
            let mut target = boxes[0].1;
            for (slot, (index, pos, _)) in boxes.iter().enumerate().take(boxes.len() - 1).skip(1) {
                // Add the preceding size without accumulating rounded positions.
                target += boxes[slot - 1].2 + gap;
                let mut delta = [0, 0];
                delta[axis] = (target.round() - pos) as i32;
                next.drag_component(&self.parts[*index].name, delta, None)?;
            }
        }
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn root(draft: &mut Draft, name: &str, x: i32, width: i32, anchor: &str) {
        draft.create_component(name, "Bar", None).unwrap();
        draft
            .patch_component(
                name,
                &[
                    ("X".into(), Some(x.to_string())),
                    ("Y".into(), Some("0005".into())),
                    ("Width".into(), Some(width.to_string())),
                    ("Height".into(), Some("51".into())),
                    ("Hold".into(), Some(anchor.into())),
                ],
            )
            .unwrap();
    }
    #[test]
    fn drag_resize_reanchor_share_gui_rounding_and_preserve_unmoved_fields() {
        let mut draft = Draft::default();
        root(&mut draft, "A", 25, 101, "BottomRight");
        draft.drag_component("A", [10, 0], Some(8)).unwrap();
        let p = &draft.parts[draft.component_index("A").unwrap()];
        assert_eq!(field(p, "X"), Some("16"));
        assert_eq!(field(p, "Y"), Some("0005"));
        let before = draft.geometry_rect("A", [801, 601]).unwrap();
        for anchor in [
            "TopLeft",
            "Top",
            "TopRight",
            "Left",
            "Middle",
            "Right",
            "BottomLeft",
            "Bottom",
            "BottomRight",
        ] {
            draft.reanchor_component("A", [801, 601], anchor).unwrap();
            assert_eq!(
                draft.geometry_rect("A", [801, 601]).unwrap(),
                before,
                "{anchor}"
            );
        }
        draft
            .resize_component("A", [801, 601], [1, 0], [13, 0], Some(8))
            .unwrap();
        let after = draft.geometry_rect("A", [801, 601]).unwrap();
        assert_eq!(after[0], before[0]);
        assert_eq!(after[1], before[1]);
        assert_eq!(after[3], before[3]);
        assert_eq!((after[0] + after[2]) % 8, 0);
        draft.validate().unwrap();
    }
    #[test]
    fn arrangement_resolves_anchors_and_variable_sizes_and_rejects_atomically() {
        let mut draft = Draft::default();
        root(&mut draft, "A", 10, 20, "TopLeft");
        root(&mut draft, "B", 730, 30, "TopRight");
        root(&mut draft, "C", 170, 40, "TopLeft");
        let names = vec!["C".into(), "B".into(), "A".into()];
        draft
            .arrange_components(&names, [800, 600], 0, None)
            .unwrap();
        assert_eq!(draft.geometry_rect("B", [800, 600]).unwrap()[0], 85);
        draft
            .arrange_components(&names, [800, 600], 1, Some(1))
            .unwrap();
        assert!(
            names
                .iter()
                .all(|n| draft.geometry_rect(n, [800, 600]).unwrap()[1] == 5)
        );
        let before = draft.clone();
        assert!(
            draft
                .arrange_components(&["A".into(), "a".into()], [800, 600], 0, Some(-1))
                .is_err()
        );
        assert_eq!(draft, before);
        assert!(draft.drag_component("A", [8192, 0], None).is_err());
        assert_eq!(draft, before);
        draft.create_component("Natural", "Text", None).unwrap();
        assert!(draft.geometry_rect("Natural", [800, 600]).is_err());
        let before = draft.clone();
        assert!(
            draft
                .arrange_components(&["A".into(), "Natural".into()], [800, 600], 0, Some(-1))
                .is_err()
        );
        assert_eq!(draft, before);
    }
    #[test]
    fn flow_child_resizes_without_position_or_anchor_changes() {
        let mut draft = Draft::default();
        root(&mut draft, "Panel", 10, 200, "TopLeft");
        draft
            .patch_component("Panel", &[("Type".into(), Some("Row".into()))])
            .unwrap();
        draft
            .create_component("Child", "Bar", Some("Panel"))
            .unwrap();
        draft
            .patch_component(
                "Child",
                &[
                    ("Width".into(), Some("20".into())),
                    ("Height".into(), Some("12".into())),
                    ("X".into(), Some("+0007".into())),
                    ("Hold".into(), Some("BottomRight".into())),
                ],
            )
            .unwrap();
        let before = draft.clone();
        assert!(
            draft
                .resize_component("Child", [800, 600], [-1, 0], [10, 0], None)
                .is_err()
        );
        assert!(draft.drag_component("Child", [1, 0], None).is_err());
        assert!(
            draft
                .reanchor_component("Child", [800, 600], "Middle")
                .is_err()
        );
        assert_eq!(draft, before);
        draft
            .resize_component("Child", [800, 600], [1, 1], [13, 4], Some(8))
            .unwrap();
        assert_eq!(draft.geometry_size("Child").unwrap(), [30, 19]);
        assert_eq!(
            draft.geometry_rect("Child", [800, 600]).unwrap(),
            [10, 5, 30, 19]
        );
        let p = &draft.parts[draft.component_index("Child").unwrap()];
        assert_eq!(field(p, "X"), Some("+0007"));
        assert_eq!(field(p, "Hold"), Some("BottomRight"));
    }
}
