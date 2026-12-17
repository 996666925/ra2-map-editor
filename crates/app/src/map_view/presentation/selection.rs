//! Cell geometry for view selections; Presentation handles publication.
use anyhow::{Result, ensure};
use ra2_map_document::document::Cell;
use ra2_map_mcp::contracts::SelectionNeighborhood;
use std::collections::BTreeSet;

const MAX_CELLS: usize = 65536;

pub(super) fn filter(
    document: &ra2_map_document::document::MapDocument,
    current: &BTreeSet<Cell>,
    rectangle: Option<[[u16; 2]; 2]>,
    section: Option<ra2_map_mcp::contracts::SelectionSection>,
    type_id: Option<&str>,
    owner: Option<&str>,
) -> Result<BTreeSet<Cell>> {
    ensure!(
        [type_id, owner]
            .into_iter()
            .flatten()
            .all(|value| !value.is_empty() && value.len() <= 64),
        "Selection type and owner filters need 1..64 UTF8 bytes"
    );
    let range = if let Some([min, max]) = rectangle {
        ensure!(
            min[0] <= max[0] && min[1] <= max[1],
            "Selection rectangle min must not exceed max"
        );
        let area = (u64::from(max[0]) - u64::from(min[0]) + 1)
            * (u64::from(max[1]) - u64::from(min[1]) + 1);
        ensure!(
            area <= MAX_CELLS as u64,
            "Selection filter rectangle exceeds 65536 cells"
        );
        (min[0]..=max[0])
            .flat_map(|x| (min[1]..=max[1]).map(move |y| [x, y]))
            .filter(|&cell| document.contains_cell(cell))
            .collect()
    } else {
        ensure!(
            !current.is_empty(),
            "Select region cells or provide a rectangle before filtering"
        );
        ensure!(
            current.len() <= MAX_CELLS,
            "Selection filter exceeds 65536 cells"
        );
        current.clone()
    };
    Ok(document
        .record_iter()
        .filter_map(|(_, record)| {
            let at = record.cell()?;
            // Region copy uses the record anchor, rather than the full foundation or sprite bounds.
            (range.contains(&at)
                && section.is_none_or(|section| record.section == section.name())
                && type_id.is_none_or(|type_id| record.type_id() == type_id)
                && owner.is_none_or(|owner| {
                    matches!(
                        record.section.as_str(),
                        "Structures" | "Units" | "Infantry" | "Aircraft"
                    ) && record.fields().first().is_some_and(|value| value == owner)
                })
                && !ra2_map_document::startup_garrison::owns_waypoint(document, record))
            .then_some(at)
        })
        .collect())
}

pub(super) fn polygon(
    vertices: &[Cell],
    contains: impl Fn(Cell) -> bool,
) -> Result<BTreeSet<Cell>> {
    ensure!(
        (3..=256).contains(&vertices.len()),
        "Selection polygon needs 3..256 vertices"
    );
    let min = [0, 1].map(|axis| vertices.iter().map(|at| at[axis]).min().unwrap());
    let max = [0, 1].map(|axis| vertices.iter().map(|at| at[axis]).max().unwrap());
    let area = (u64::from(max[0] - min[0]) + 1) * (u64::from(max[1] - min[1]) + 1);
    ensure!(
        area <= MAX_CELLS as u64,
        "Selection polygon bounding area exceeds 65536 cells"
    );
    Ok(ra2_map_scene::cliff_tools::enclose(vertices)?
        .into_iter()
        .filter(|&cell| contains(cell))
        .collect())
}

pub(super) fn expand(
    current: &BTreeSet<Cell>,
    steps: u8,
    neighborhood: SelectionNeighborhood,
    contains: impl Fn(Cell) -> bool,
) -> Result<BTreeSet<Cell>> {
    ensure!(
        (1..=32).contains(&steps),
        "Selection expansion needs 1..32 steps"
    );
    ensure!(!current.is_empty(), "Select region cells before expanding");
    ensure!(current.len() <= MAX_CELLS, "Selection exceeds 65536 cells");
    let mut result = current.clone();
    let mut frontier = current.clone();
    for _ in 0..steps {
        let mut next = BTreeSet::new();
        for &[x, y] in &frontier {
            for dx in -1i32..=1 {
                for dy in -1i32..=1 {
                    if dx == 0 && dy == 0
                        || neighborhood == SelectionNeighborhood::Edge && dx != 0 && dy != 0
                    {
                        continue;
                    }
                    let (Ok(x), Ok(y)) = (
                        u16::try_from(i32::from(x) + dx),
                        u16::try_from(i32::from(y) + dy),
                    ) else {
                        continue;
                    };
                    let cell = [x, y];
                    if !result.contains(&cell) && contains(cell) {
                        ensure!(
                            result.len() < MAX_CELLS,
                            "Expanded selection exceeds 65536 cells"
                        );
                        result.insert(cell);
                        next.insert(cell);
                    }
                }
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use SelectionNeighborhood::*;

    #[test]
    fn selection_contract_schema_exposes_only_bounded_explicit_operations() {
        let arguments = |operation| {
            serde_json::json!({
                "context_id":"view", "request_id":"selection", "operations":[operation]
            })
        };
        for operation in [
            serde_json::json!({"op":"selection_polygon","action":"replace","vertices":[[18,18],[22,18],[18,22]]}),
            serde_json::json!({"op":"selection_expand","steps":1,"neighborhood":"edge"}),
            serde_json::json!({"op":"selection_expand","steps":32,"neighborhood":"edge_and_corner"}),
            serde_json::json!({"op":"selection_filter","action":"replace","section":"Units","type_id":"TANK","owner":"Neutral"}),
            serde_json::json!({"op":"selection_filter","action":"add","rectangle":[[18,18],[22,22]],"section":"Waypoints"}),
            serde_json::json!({"op":"pick","cell":[20,20]}),
            serde_json::json!({"op":"pick","cell":[20,20],"source":"terrain"}),
        ] {
            assert!(
                ra2_map_mcp::tools::validate("editor_map_view_edit", &arguments(operation)).is_ok()
            );
        }
        for operation in [
            serde_json::json!({"op":"selection_polygon","action":"replace","vertices":[[18,18],[22,18]]}),
            serde_json::json!({"op":"selection_polygon","action":"replace","vertices":vec![[0,0];257]}),
            serde_json::json!({"op":"selection_expand","steps":0,"neighborhood":"edge"}),
            serde_json::json!({"op":"selection_expand","steps":33,"neighborhood":"edge"}),
            serde_json::json!({"op":"selection_expand","steps":1,"neighborhood":"diagonal"}),
            serde_json::json!({"op":"selection_expand","steps":1,"neighborhood":"edge","scope_id":"frozen"}),
            serde_json::json!({"op":"selection_filter","action":"replace","section":"Unknown"}),
            serde_json::json!({"op":"selection_filter","action":"replace","owner":""}),
            serde_json::json!({"op":"selection_filter","action":"replace","rectangle":[[20,20]]}),
            serde_json::json!({"op":"pick","cell":[20,20],"source":"screenshot"}),
            serde_json::json!({"op":"pick","cell":[20,20],"write":true}),
        ] {
            assert!(
                ra2_map_mcp::tools::validate("editor_map_view_edit", &arguments(operation))
                    .is_err()
            );
        }
    }

    #[test]
    fn selection_filter_combines_fields_and_uses_actual_object_anchors() {
        use ra2_map_mcp::contracts::SelectionSection::*;
        let (mut editor, _, root) = crate::test_support::editor();
        let scene = crate::test_support::terrain_scene();
        editor.attach(&scene);
        editor
            .edit_document(&scene, "filter fixture", |document| {
                document.add_record("Units", [20, 20], "Neutral", "TANK")?;
                document.add_record("Units", [21, 20], "Special", "TANK")?;
                document.add_record("Units", [22, 20], "Neutral", "OTHER")?;
                document.add_record("Structures", [20, 21], "Neutral", "TANK")?;
                document.add_record("Terrain", [23, 20], "Neutral", "TREE")?;
                document.waypoint(77, [24, 20])?;
                Ok(())
            })
            .unwrap();
        let document = editor.document().unwrap();
        let before = document.snapshot().bytes().unwrap();
        let current: BTreeSet<_> = (20..=24)
            .flat_map(|x| (20..=21).map(move |y| [x, y]))
            .collect();
        assert_eq!(
            filter(
                document,
                &current,
                None,
                Some(Units),
                Some("TANK"),
                Some("Neutral")
            )
            .unwrap(),
            BTreeSet::from([[20, 20]])
        );
        assert_eq!(
            filter(
                document,
                &current,
                Some([[20, 20], [21, 21]]),
                Some(Units),
                None,
                Some("Special")
            )
            .unwrap(),
            BTreeSet::from([[21, 20]])
        );
        assert_eq!(
            filter(document, &current, None, Some(Terrain), None, None).unwrap(),
            BTreeSet::from([[23, 20]])
        );
        assert!(
            filter(
                document,
                &current,
                None,
                Some(Terrain),
                None,
                Some("Neutral")
            )
            .unwrap()
            .is_empty()
        );
        assert_eq!(
            filter(
                document,
                &current,
                None,
                Some(Waypoints),
                Some("WP 77"),
                None
            )
            .unwrap(),
            BTreeSet::from([[24, 20]])
        );
        assert!(
            filter(document, &current, None, Some(Units), Some("MISSING"), None)
                .unwrap()
                .is_empty()
        );
        for rectangle in [Some([[21, 21], [20, 20]]), Some([[0, 0], [65535, 65535]])] {
            assert!(filter(document, &current, rectangle, None, None, None).is_err());
        }
        assert!(filter(document, &BTreeSet::new(), None, None, None, None).is_err());
        assert_eq!(document.snapshot().bytes().unwrap(), before);
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn polygon_fills_rasterized_outline_and_clips_actual_cells() {
        let triangle = [[10, 10], [14, 10], [10, 14]];
        let cells = polygon(&triangle, |_| true).unwrap();
        assert!(cells.contains(&[11, 11]));
        assert!(cells.contains(&[12, 12]));
        assert!(!cells.contains(&[14, 14]));
        assert_eq!(
            cells,
            ra2_map_scene::cliff_tools::enclose(&triangle).unwrap()
        );
        let clipped = polygon(&triangle, |[x, y]| x >= 11 && y >= 11).unwrap();
        assert_eq!(
            clipped,
            cells
                .into_iter()
                .filter(|[x, y]| *x >= 11 && *y >= 11)
                .collect()
        );
        assert!(polygon(&[[0, 0], [1, 1], [2, 2]], |_| true).is_err());
        assert!(polygon(&[[0, 0], [256, 0], [256, 256]], |_| true).is_err());
        assert!(polygon(&[[0, 0]; 257], |_| true).is_err());
    }

    #[test]
    fn expansion_respects_neighborhood_steps_grid_limits_and_terrain_gaps() {
        let center = BTreeSet::from([[2, 2]]);
        let edge = expand(&center, 1, Edge, |_| true).unwrap();
        assert_eq!(
            edge,
            BTreeSet::from([[1, 2], [2, 1], [2, 2], [2, 3], [3, 2]])
        );
        assert_eq!(expand(&center, 2, Edge, |_| true).unwrap().len(), 13);
        assert_eq!(
            expand(&center, 1, EdgeAndCorner, |_| true).unwrap().len(),
            9
        );
        for corner in [[0, 0], [u16::MAX, u16::MAX]] {
            assert_eq!(
                expand(&BTreeSet::from([corner]), 1, EdgeAndCorner, |_| true)
                    .unwrap()
                    .len(),
                4
            );
        }
        assert_eq!(
            expand(&BTreeSet::from([[0, 0]]), 3, Edge, |[x, y]| x != 1
                && y == 0)
            .unwrap(),
            BTreeSet::from([[0, 0]])
        );
        assert!(expand(&center, 0, Edge, |_| true).is_err());
        assert!(expand(&center, 33, Edge, |_| true).is_err());
        assert!(expand(&BTreeSet::new(), 1, Edge, |_| true).is_err());
    }

    #[test]
    fn expansion_budget_failure_preserves_input() {
        let current: BTreeSet<_> = (1..=256)
            .flat_map(|x| (1..=256).map(move |y| [x, y]))
            .collect();
        let before = current.clone();
        assert!(expand(&current, 1, Edge, |_| true).is_err());
        assert_eq!(current, before);
    }
}
