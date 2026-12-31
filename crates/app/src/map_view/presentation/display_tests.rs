use super::*;
use ra2_map_mcp::contracts::{MapDisplayOption, MapViewOperation::*, SelectionAction};

fn setup() -> (MapView, std::path::PathBuf) {
    let (mut view, root) = crate::test_support::map_view();
    let scene = crate::test_support::terrain_scene();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    (view, root)
}

// Check the actual GUI fields independently of the agent's snapshot and serialization.
fn gui_display(view: &MapView) -> Value {
    let editor = &view.editor;
    let [overlays, objects, waypoints] = editor.layers;
    json!({
        "overlays": overlays,
        "objects": objects,
        "waypoints": waypoints,
        "task_labels": editor.task_labels,
        "base_nodes": editor.base_nodes_visible,
        "tunnels": editor.tunnels_visible,
        "map_boundaries": editor.map_boundaries,
        "remap": editor.remap,
        "lighting": editor.lighting,
        "flat_heights": view.workbench.flat_view.heights,
        "flat_templates": view.workbench.flat_view.templates,
    })
}

#[test]
fn each_display_option_updates_only_its_gui_field_and_state_key() {
    let (mut view, root) = setup();
    let initial = gui_display(&view);
    assert_eq!(view.agent_view_state()["display"], initial);
    for (key, value) in initial.as_object().unwrap() {
        let option = serde_json::from_value(json!(key)).unwrap();
        let original = value.as_bool().unwrap();
        for enabled in [!original, original] {
            view.agent_view_edit(&[Display { option, enabled }])
                .unwrap();
            let mut expected = initial.clone();
            expected[key] = json!(enabled);
            assert_eq!(gui_display(&view), expected, "{key}");
            assert_eq!(view.agent_view_state()["display"], expected, "{key}");
        }
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn clipboard_uses_layer_visibility_at_the_copy_step() {
    let (mut view, root) = setup();
    let mut configuration = view.editor.region_configuration();
    configuration.layers.waypoints = true;
    let initial = gui_display(&view);
    view.agent_view_edit(&[
        RegionOptions { configuration },
        SelectionCells {
            action: SelectionAction::Replace,
            cells: vec![[20, 20]],
        },
        Display {
            option: MapDisplayOption::Objects,
            enabled: false,
        },
        Display {
            option: MapDisplayOption::TaskLabels,
            enabled: false,
        },
        ClipboardCopy,
        Display {
            option: MapDisplayOption::Objects,
            enabled: true,
        },
        Display {
            option: MapDisplayOption::TaskLabels,
            enabled: true,
        },
    ])
    .unwrap();
    let layers = view.editor.region_clipboard().unwrap().layers;
    assert!(layers.overlays && layers.waypoints);
    assert_eq!(layers.objects, [false; 6]);
    assert!(!layers.cell_tags);
    assert_eq!(gui_display(&view), initial);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
