use super::*;
use ra2_map_mcp::contracts::{
    MapViewOperation as ViewOp, RoadStyle, SymmetryConfiguration, SymmetryMode,
    TerrainPathConfiguration, TerrainPathDraftOperation as Op, TerrainPathMode, TerrainSide,
};

fn setup() -> (MapView, std::path::PathBuf) {
    let (mut view, root) = crate::test_support::map_view();
    let scene = crate::test_support::terrain_scene();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    (view, root)
}

fn configuration(mode: TerrainPathMode) -> TerrainPathConfiguration {
    TerrainPathConfiguration {
        mode,
        base: Some(4),
        high_side: TerrainSide::Left,
        road_style: RoadStyle::Paved,
        symmetry: SymmetryConfiguration {
            mode: SymmetryMode::Off,
            horizontal_offset: 0,
            vertical_offset: 0,
        },
    }
}

fn op(operation: Op) -> ViewOp {
    ViewOp::TerrainPath { operation }
}

fn draft(view: &MapView) -> Value {
    view.agent_view_state()["terrain_path"]["draft"].clone()
}

fn bytes(view: &MapView) -> Vec<u8> {
    view.editor.document().unwrap().snapshot().bytes().unwrap()
}

#[test]
fn all_terrain_paths_publish_complete_frozen_editable_gui_drafts_without_map_history() {
    for mode in [
        TerrainPathMode::CliffPolyline,
        TerrainPathMode::WaterPolyline,
        TerrainPathMode::RoadPolyline,
    ] {
        let (mut view, root) = setup();
        let initial = bytes(&view);
        let revision = view.editor.document().unwrap().edit_revision();
        let undo = view.editor.document().unwrap().history_token(false);
        let dirty = view.editor.dirty();
        let configuration = configuration(mode);
        let path = vec![[20, 20], [22, 20], [22, 22], [20, 22]];
        view.agent_view_edit(&[
            op(Op::New {
                start: path[0],
                configuration: configuration.clone(),
            }),
            op(Op::Path {
                points: path.clone(),
            }),
        ])
        .unwrap();
        let original = draft(&view);
        assert_eq!(original["path"], json!(path));
        assert_eq!(original["configuration"], json!(configuration));
        assert_eq!(original["resolved_base"], 4);
        assert!(original["id"].is_string());
        assert!(original["content_id"].is_string());
        assert!(original["change_id"].is_string());
        assert!(original["valid"].is_boolean());
        let state = view.agent_view_state();
        assert_eq!(state["available"], true);
        assert_eq!(state["terrain_path_edit_only"], true);
        assert_eq!(
            state["allowed_operations"],
            json!(["terrain_path", "cancel_interaction"])
        );
        assert_eq!(state["tool_id"], "terrain");

        view.agent_view_edit(&[op(Op::Append {
            points: vec![[19, 22]],
        })])
        .unwrap();
        assert_eq!(
            draft(&view)["path"],
            json!([[20, 20], [22, 20], [22, 22], [20, 22], [19, 22]])
        );
        view.agent_view_edit(&[op(Op::Truncate { keep: 3 })])
            .unwrap();
        assert_eq!(draft(&view)["path"], json!([[20, 20], [22, 20], [22, 22]]));
        view.agent_view_edit(&[op(Op::Path { points: path })])
            .unwrap();
        let restored = draft(&view);
        assert_eq!(restored["id"], original["id"]);
        assert_eq!(restored["path"], original["path"]);
        assert_ne!(restored["change_id"], original["change_id"]);
        assert_ne!(restored["content_id"], original["content_id"]);
        let mut changed = configuration.clone();
        changed.high_side = TerrainSide::Right;
        view.agent_view_edit(&[op(Op::Configuration {
            configuration: changed.clone(),
        })])
        .unwrap();
        assert_eq!(draft(&view)["configuration"], json!(changed));
        view.agent_view_edit(&[op(Op::Configuration { configuration })])
            .unwrap();
        assert_eq!(draft(&view)["configuration"], original["configuration"]);
        assert_eq!(draft(&view)["id"], original["id"]);
        assert_ne!(draft(&view)["change_id"], restored["change_id"]);

        assert_eq!(bytes(&view), initial);
        assert_eq!(view.editor.document().unwrap().edit_revision(), revision);
        assert_eq!(view.editor.document().unwrap().history_token(false), undo);
        assert_eq!(view.editor.dirty(), dirty);
        view.agent_view_edit(&[ViewOp::CancelInteraction]).unwrap();
        assert!(draft(&view).is_null());
        assert_eq!(bytes(&view), initial);
        assert_eq!(view.editor.document().unwrap().history_token(false), undo);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn sketch_stroke_blocks_path_edits_and_cancels_without_discarding_the_path() {
    let (mut view, root) = setup();
    view.agent_view_edit(&[op(Op::New {
        start: [20, 20],
        configuration: configuration(TerrainPathMode::RoadPolyline),
    })])
    .unwrap();
    view.editor.sketch.active = true;
    let before = view.agent_view_state();
    assert_eq!(before["terrain_path_edit_only"], true);
    view.editor
        .sketch_pointer(Some([21, 20]), true, true, false);
    let drawing = view.agent_view_state();
    assert_eq!(drawing["available"], false);
    assert_eq!(drawing["terrain_path_edit_only"], false);
    assert_eq!(drawing["interaction"]["gesture"], "sketch");
    let err = view
        .agent_view_edit(&[op(Op::Append {
            points: vec![[22, 20]],
        })])
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        format!("Map view unavailable: {}", drawing["unavailable_reason"])
    );
    view.agent_view_edit(&[ViewOp::CancelInteraction]).unwrap();
    assert_eq!(view.agent_view_state(), before);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn active_terrain_path_batches_roll_back_late_failures_and_reject_unrelated_operations() {
    let (mut view, root) = setup();
    view.agent_view_edit(&[
        op(Op::New {
            start: [20, 20],
            configuration: configuration(TerrainPathMode::RoadPolyline),
        }),
        op(Op::Path {
            points: vec![[20, 20], [22, 20]],
        }),
    ])
    .unwrap();
    let before = view.agent_view_state();
    let initial = bytes(&view);
    let mut different_mode = configuration(TerrainPathMode::CliffPolyline);
    different_mode.base = None;
    for operations in [
        vec![
            op(Op::Append {
                points: vec![[22, 22]],
            }),
            op(Op::Truncate { keep: 255 }),
        ],
        vec![
            op(Op::Path {
                points: vec![[20, 20]],
            }),
            op(Op::Append {
                points: vec![[u16::MAX, u16::MAX]],
            }),
        ],
        vec![op(Op::Path {
            points: vec![[20, 20]; 257],
        })],
        vec![op(Op::Configuration {
            configuration: different_mode,
        })],
        vec![op(Op::New {
            start: [21, 20],
            configuration: configuration(TerrainPathMode::RoadPolyline),
        })],
        vec![ViewOp::CameraPan {
            delta_world: [1., 1.],
        }],
        vec![
            op(Op::Append {
                points: vec![[22, 22]],
            }),
            ViewOp::CameraPan {
                delta_world: [1., 1.],
            },
        ],
    ] {
        assert!(view.agent_view_edit(&operations).is_err());
        assert_eq!(view.agent_view_state(), before);
        assert_eq!(bytes(&view), initial);
    }
    drop(view);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn terrain_path_state_returns_all_256_confirmed_vertices_without_hover_or_truncation() {
    let (mut view, root) = setup();
    let path = (0..256)
        .map(|i| [20 + (i % 4) as u16, 20 + ((i / 4) % 4) as u16])
        .collect::<Vec<_>>();
    view.agent_view_edit(&[
        op(Op::New {
            start: path[0],
            configuration: configuration(TerrainPathMode::CliffPolyline),
        }),
        op(Op::Path {
            points: path.clone(),
        }),
    ])
    .unwrap();
    let state = view.agent_view_state();
    assert_eq!(state["terrain_path"]["max_points"], 256);
    assert_eq!(state["terrain_path"]["draft"]["path"], json!(path));
    assert_eq!(
        state,
        view.agent_view_state(),
        "state queries must not alter confirmed paths or cache identity"
    );
    drop(view);
    let _ = std::fs::remove_dir_all(root);
}
