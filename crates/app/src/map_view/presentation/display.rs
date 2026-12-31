//! Display state staged for a batch of map view operations.
use super::MapView;
use ra2_map_document::region::RegionLayers;
use ra2_map_mcp::contracts::MapDisplayOption;

// Field names are the keys of the agent's "display" object.
#[derive(serde::Serialize)]
pub(super) struct DisplayOptions {
    overlays: bool,
    objects: bool,
    waypoints: bool,
    task_labels: bool,
    base_nodes: bool,
    tunnels: bool,
    map_boundaries: bool,
    remap: bool,
    lighting: bool,
    flat_heights: bool,
    flat_templates: bool,
}

impl DisplayOptions {
    pub(super) fn read(view: &MapView) -> Self {
        let editor = &view.editor;
        let [overlays, objects, waypoints] = editor.layers;
        Self {
            overlays,
            objects,
            waypoints,
            task_labels: editor.task_labels,
            base_nodes: editor.base_nodes_visible,
            tunnels: editor.tunnels_visible,
            map_boundaries: editor.map_boundaries,
            remap: editor.remap,
            lighting: editor.lighting,
            flat_heights: view.workbench.flat_view.heights,
            flat_templates: view.workbench.flat_view.templates,
        }
    }

    pub(super) fn set(&mut self, option: MapDisplayOption, enabled: bool) {
        match option {
            MapDisplayOption::Overlays => self.overlays = enabled,
            MapDisplayOption::Objects => self.objects = enabled,
            MapDisplayOption::Waypoints => self.waypoints = enabled,
            MapDisplayOption::TaskLabels => self.task_labels = enabled,
            MapDisplayOption::BaseNodes => self.base_nodes = enabled,
            MapDisplayOption::Tunnels => self.tunnels = enabled,
            MapDisplayOption::MapBoundaries => self.map_boundaries = enabled,
            MapDisplayOption::Remap => self.remap = enabled,
            MapDisplayOption::Lighting => self.lighting = enabled,
            MapDisplayOption::FlatHeights => self.flat_heights = enabled,
            MapDisplayOption::FlatTemplates => self.flat_templates = enabled,
        }
    }

    fn layers(&self) -> [bool; 3] {
        [self.overlays, self.objects, self.waypoints]
    }

    pub(super) fn visible_layers(&self, layers: RegionLayers) -> RegionLayers {
        layers
            .visible(self.layers())
            .with_cell_tags_visible(self.task_labels)
    }

    pub(super) fn publish(self, view: &mut MapView) {
        let editor = &mut view.editor;
        editor.layers = self.layers();
        editor.task_labels = self.task_labels;
        editor.base_nodes_visible = self.base_nodes;
        editor.tunnels_visible = self.tunnels;
        editor.map_boundaries = self.map_boundaries;
        editor.remap = self.remap;
        editor.lighting = self.lighting;
        view.workbench.flat_view.heights = self.flat_heights;
        view.workbench.flat_view.templates = self.flat_templates;
    }
}
