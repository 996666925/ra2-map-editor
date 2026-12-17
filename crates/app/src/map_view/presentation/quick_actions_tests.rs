use super::*;
use ra2_map_mcp::contracts::{
    EditorTerrainMode, MapPickSource, MapViewOperation as Op, SelectionAction, SelectionSection,
};

fn fixture() -> (MapView, std::path::PathBuf) {
    let (mut view, root) = crate::test_support::map_view();
    let mut scene = crate::test_support::terrain_scene();
    let catalog = std::sync::Arc::make_mut(&mut scene.catalog);
    catalog
        .object_types
        .insert("Units".into(), vec!["U1".into(), "U2".into()]);
    catalog
        .object_types
        .insert("Structures".into(), vec!["B1".into()]);
    std::sync::Arc::make_mut(&mut scene.sprites).complete = true;
    view.editor.attach(&scene);
    view.editor
        .edit_document(&scene, "quick action fixture", |document| {
            document.add_record("Units", [20, 20], "Special", "U1")?;
            document.add_record("Units", [21, 20], "Neutral", "U2")?;
            document.add_record("Structures", [22, 20], "Neutral", "B1")?;
            document.add_record("Units", [22, 20], "Neutral", "U1")?;
            Ok(())
        })
        .unwrap();
    view.editor.refresh = false;
    view.scene = Some(scene);
    (view, root)
}

fn filter(
    action: SelectionAction,
    rectangle: Option<[[u16; 2]; 2]>,
    section: SelectionSection,
    owner: Option<&str>,
) -> Op {
    Op::SelectionFilter {
        action,
        rectangle,
        section: Some(section),
        type_id: None,
        owner: owner.map(str::to_owned),
    }
}

#[test]
fn selection_filter_uses_sequential_selection_and_rolls_back_invalid_batches() {
    let (mut view, root) = fixture();
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let undo = view.editor.document().unwrap().history_token(false);
    let revision = view.editor.document().unwrap().edit_revision();
    let dirty = view.editor.dirty();
    view.agent_view_edit(&[
        Op::SelectionRect {
            action: SelectionAction::Replace,
            min: [20, 20],
            max: [22, 21],
        },
        filter(
            SelectionAction::Replace,
            None,
            SelectionSection::Units,
            Some("Special"),
        ),
    ])
    .unwrap();
    assert_eq!(
        view.editor.agent_selection(),
        std::collections::BTreeSet::from([[20, 20]])
    );
    view.agent_view_edit(&[filter(
        SelectionAction::Add,
        Some([[20, 20], [22, 21]]),
        SelectionSection::Structures,
        None,
    )])
    .unwrap();
    assert_eq!(
        view.editor.agent_selection(),
        std::collections::BTreeSet::from([[20, 20], [22, 20]])
    );
    view.agent_view_edit(&[filter(
        SelectionAction::Subtract,
        None,
        SelectionSection::Structures,
        None,
    )])
    .unwrap();
    assert_eq!(
        view.editor.agent_selection(),
        std::collections::BTreeSet::from([[20, 20]])
    );
    let state = view.agent_view_state();
    assert!(
        view.agent_view_edit(&[
            filter(
                SelectionAction::Replace,
                Some([[20, 20], [22, 21]]),
                SelectionSection::Structures,
                None
            ),
            Op::CameraFocusCell {
                cell: [65535, 65535],
                zoom: None
            },
        ])
        .is_err()
    );
    assert_eq!(view.agent_view_state(), state);
    view.agent_view_edit(&[Op::SelectionFilter {
        action: SelectionAction::Replace,
        rectangle: None,
        section: Some(SelectionSection::Units),
        type_id: Some("MISSING".into()),
        owner: None,
    }])
    .unwrap();
    assert!(view.editor.agent_selection().is_empty());
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    assert_eq!(view.editor.document().unwrap().history_token(false), undo);
    assert_eq!(view.editor.document().unwrap().edit_revision(), revision);
    assert_eq!(view.editor.dirty(), dirty);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn pick_returns_real_object_and_gui_terrain_material_without_document_changes() {
    let (mut view, root) = fixture();
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let undo = view.editor.document().unwrap().history_token(false);
    let revision = view.editor.document().unwrap().edit_revision();
    let dirty = view.editor.dirty();
    view.agent_view_edit(&[Op::Pick {
        cell: [20, 20],
        source: MapPickSource::Auto,
    }])
    .unwrap();
    let state = view.agent_view_state();
    assert_eq!(state["tool_id"], "place");
    assert_eq!(
        state["materials"]["object"],
        json!({"section":"Units","type_id":"U1"})
    );
    assert_eq!(state["materials"]["owner"], "Special");
    for operation in [
        Op::Pick {
            cell: [22, 20],
            source: MapPickSource::Auto,
        },
        Op::Pick {
            cell: [24, 24],
            source: MapPickSource::Object,
        },
        Op::Pick {
            cell: [65535, 65535],
            source: MapPickSource::Terrain,
        },
    ] {
        assert!(view.agent_view_edit(&[operation]).is_err());
        assert_eq!(view.agent_view_state(), state);
    }
    view.agent_view_edit(&[
        Op::TerrainMode {
            mode: EditorTerrainMode::Fill,
        },
        Op::Pick {
            cell: [22, 20],
            source: MapPickSource::Terrain,
        },
    ])
    .unwrap();
    let terrain = view.editor.document().unwrap().terrain([22, 20]).unwrap();
    let scene = view.scene.as_ref().unwrap();
    let tile = scene.palette.raw_ids[&terrain.tile];
    let brush = scene
        .brushes
        .iter()
        .find(|brush| brush.key.tile_id == tile && brush.key.sub_tile == terrain.sub)
        .unwrap();
    let state = view.agent_view_state();
    assert_eq!(state["tool_id"], "terrain");
    assert_eq!(state["terrain_mode"], "subtile");
    assert_eq!(state["materials"]["subtiles"], true);
    assert_eq!(
        state["materials"]["terrain"],
        json!({"tile_id":brush.key.tile_id,"variant":brush.key.variant,"subtile":brush.key.sub_tile})
    );
    assert!(
        view.agent_view_edit(&[
            Op::Pick {
                cell: [20, 20],
                source: MapPickSource::Object
            },
            Op::CameraFocusCell {
                cell: [65535, 65535],
                zoom: None
            },
        ])
        .is_err()
    );
    assert_eq!(view.agent_view_state(), state);
    view.agent_view_edit(&[Op::Mode {
        mode: MapViewMode::Flat,
    }])
    .unwrap();
    let state = view.agent_view_state();
    assert!(
        view.agent_view_edit(&[Op::Pick {
            cell: [20, 20],
            source: MapPickSource::Object
        }])
        .is_err()
    );
    assert_eq!(view.agent_view_state(), state);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    assert_eq!(view.editor.document().unwrap().history_token(false), undo);
    assert_eq!(view.editor.document().unwrap().edit_revision(), revision);
    assert_eq!(view.editor.dirty(), dirty);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
