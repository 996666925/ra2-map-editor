//! Actual GUI tool preferences and typed, atomic parameter publication.
use super::*;
use ra2_map_mcp::contracts::{EditorFillStyle, EditorTerrainMode, TemplateHeight, ToolParameters};

impl Editor {
    pub fn bridge_kind_identity(
        kind: ra2_map_scene::bridge_tools::BridgeKind,
    ) -> ra2_map_mcp::contracts::BridgeKind {
        use ra2_map_mcp::contracts::BridgeKind as Id;
        match kind {
            ra2_map_scene::bridge_tools::BridgeKind::HighConcrete => Id::HighConcrete,
            ra2_map_scene::bridge_tools::BridgeKind::HighWood => Id::HighWood,
            ra2_map_scene::bridge_tools::BridgeKind::LowWood => Id::LowWood,
            ra2_map_scene::bridge_tools::BridgeKind::LowConcrete => Id::LowConcrete,
        }
    }
    pub fn terrain_configuration(&self) -> ra2_map_mcp::contracts::TerrainConfiguration {
        use ra2_map_mcp::contracts as c;
        c::TerrainConfiguration {
            road_style: match self.road_style {
                ra2_map_scene::road_tools::RoadStyle::Paved => c::RoadStyle::Paved,
                ra2_map_scene::road_tools::RoadStyle::Dirt => c::RoadStyle::Dirt,
            },
            bridge_kind: match self.bridge_kind {
                ra2_map_scene::bridge_tools::BridgeKind::HighConcrete => {
                    c::BridgeKind::HighConcrete
                }
                ra2_map_scene::bridge_tools::BridgeKind::HighWood => c::BridgeKind::HighWood,
                ra2_map_scene::bridge_tools::BridgeKind::LowWood => c::BridgeKind::LowWood,
                ra2_map_scene::bridge_tools::BridgeKind::LowConcrete => c::BridgeKind::LowConcrete,
            },
            bridge_repair_huts: self.bridge_repair_huts,
            cliff_high_side: if self.cliff_high_left {
                c::TerrainSide::Left
            } else {
                c::TerrainSide::Right
            },
            cliff_repair_base: self.cliff_repair_base,
            cliff_brush_width: self.cliff_brush_width,
            shore_brush_width: self.shore_brush_width,
            plateau_cut_method: match self.plateau_cut_method {
                cliff_edit::PlateauCutMethod::Rectangle => c::PlateauCutMethod::Rectangle,
                cliff_edit::PlateauCutMethod::TwoPoint => c::PlateauCutMethod::TwoPoint,
            },
            cut_side: match self.cliff_cut.side {
                ra2_map_scene::cliff_authoring::CutSide::Left => c::TerrainSide::Left,
                ra2_map_scene::cliff_authoring::CutSide::Right => c::TerrainSide::Right,
            },
            cut_height: self
                .cliff_cut
                .target
                .map_or(c::CutHeight::Auto, |level| c::CutHeight::Fixed { level }),
        }
    }
    pub fn supported_road_styles(scene: &MapScene) -> Vec<ra2_map_mcp::contracts::RoadStyle> {
        ra2_map_scene::road_tools::supported_styles(scene)
            .map(|style| match style {
                ra2_map_scene::road_tools::RoadStyle::Paved => {
                    ra2_map_mcp::contracts::RoadStyle::Paved
                }
                ra2_map_scene::road_tools::RoadStyle::Dirt => {
                    ra2_map_mcp::contracts::RoadStyle::Dirt
                }
            })
            .collect()
    }
    pub fn normalize_road_style(
        scene: &MapScene,
        configuration: &mut ra2_map_mcp::contracts::TerrainConfiguration,
    ) {
        let supported = Self::supported_road_styles(scene);
        if !supported.contains(&configuration.road_style)
            && let Some(first) = supported.first()
        {
            configuration.road_style = *first;
        }
    }
    pub fn validate_terrain_configuration(
        configuration: &ra2_map_mcp::contracts::TerrainConfiguration,
        scene: &MapScene,
        require_road: bool,
    ) -> Result<()> {
        ensure!(
            configuration.cliff_repair_base <= 123,
            "Cliff repair base must be 0..123"
        );
        ensure!(
            [
                configuration.cliff_brush_width,
                configuration.shore_brush_width
            ]
            .into_iter()
            .all(|n| (1..=50).contains(&n)),
            "Repair brush widths must be 1..50"
        );
        ensure!(
            !matches!(configuration.cut_height,ra2_map_mcp::contracts::CutHeight::Fixed{level} if level>126),
            "Cut height must be 0..126"
        );
        ensure!(
            !require_road || Self::supported_road_styles(scene).contains(&configuration.road_style),
            "Road style unavailable in current resources; read state.supported_road_styles"
        );
        Ok(())
    }
    pub fn publish_terrain_configuration(
        &mut self,
        c: &ra2_map_mcp::contracts::TerrainConfiguration,
    ) {
        use ra2_map_mcp::contracts as a;
        if self.terrain_configuration() == *c {
            return;
        }
        self.road_style = match c.road_style {
            a::RoadStyle::Paved => ra2_map_scene::road_tools::RoadStyle::Paved,
            a::RoadStyle::Dirt => ra2_map_scene::road_tools::RoadStyle::Dirt,
        };
        self.bridge_kind = match c.bridge_kind {
            a::BridgeKind::HighConcrete => ra2_map_scene::bridge_tools::BridgeKind::HighConcrete,
            a::BridgeKind::HighWood => ra2_map_scene::bridge_tools::BridgeKind::HighWood,
            a::BridgeKind::LowWood => ra2_map_scene::bridge_tools::BridgeKind::LowWood,
            a::BridgeKind::LowConcrete => ra2_map_scene::bridge_tools::BridgeKind::LowConcrete,
        };
        self.bridge_repair_huts = c.bridge_repair_huts;
        self.cliff_high_left = c.cliff_high_side == a::TerrainSide::Left;
        self.cliff_repair_base = c.cliff_repair_base;
        self.cliff_brush_width = c.cliff_brush_width;
        self.shore_brush_width = c.shore_brush_width;
        self.plateau_cut_method = match c.plateau_cut_method {
            a::PlateauCutMethod::Rectangle => cliff_edit::PlateauCutMethod::Rectangle,
            a::PlateauCutMethod::TwoPoint => cliff_edit::PlateauCutMethod::TwoPoint,
        };
        self.cliff_cut.side = match c.cut_side {
            a::TerrainSide::Left => ra2_map_scene::cliff_authoring::CutSide::Left,
            a::TerrainSide::Right => ra2_map_scene::cliff_authoring::CutSide::Right,
        };
        self.cliff_cut.target = match c.cut_height {
            a::CutHeight::Auto => None,
            a::CutHeight::Fixed { level } => Some(level),
        };
        self.gesture.plateau.invalidate_preview();
    }
    pub fn validate_object_material(scene: &MapScene, section: &str, type_id: &str) -> Result<()> {
        ensure!(
            matches!(
                section,
                "Structures" | "Units" | "Infantry" | "Aircraft" | "Terrain" | "Smudge"
            ),
            tr!(
                editing.unsupported_object_category_placement,
                section = section
            )
        );
        ensure!(
            scene
                .catalog
                .object_types
                .get(section)
                .is_some_and(|ids| ids.iter().any(|id| id == type_id)),
            tr!(editing.object_asset_not_found_id, id = type_id)
        );
        ensure!(
            scene.sprites.object_is_ready(section, type_id),
            tr!(editing.object_asset_not_ready_id, id = type_id)
        );
        Ok(())
    }
    pub fn select_object_material(
        &mut self,
        scene: &MapScene,
        section: &str,
        type_id: &str,
    ) -> Result<()> {
        Self::validate_object_material(scene, section, type_id)?;
        self.validate_tool_activation(
            Tool::Place,
            self.selected,
            self.agent_selection().is_empty(),
        )?;
        self.section = section.into();
        self.type_id = type_id.into();
        self.tool = Tool::Place;
        Ok(())
    }
    pub fn resolve_overlay_material(scene: &MapScene, type_id: &str) -> Result<u16> {
        let index = scene
            .catalog
            .overlays
            .iter()
            .position(|id| id == type_id)
            .with_context(|| tr!(editing.overlay_asset_not_found_id, id = type_id))?;
        ensure!(
            index < usize::from(u16::MAX),
            tr!(
                editing.overlay_index_outside_writable_range_index,
                index = index
            )
        );
        ensure!(
            scene.sprites.complete
                || scene
                    .sprites
                    .overlay_frames
                    .contains_key(&(type_id.into(), 0)),
            tr!(editing.overlay_asset_not_ready_id, id = type_id)
        );
        Ok(index as u16)
    }
    pub fn select_overlay_material(&mut self, scene: &MapScene, type_id: &str) -> Result<()> {
        let index = Self::resolve_overlay_material(scene, type_id)?;
        self.validate_tool_activation(
            Tool::Overlay,
            self.selected,
            self.agent_selection().is_empty(),
        )?;
        self.overlay_id = index;
        self.overlay_frame = 0;
        self.tool = Tool::Overlay;
        Ok(())
    }
    pub fn resolve_terrain_material(
        scene: &MapScene,
        tile_id: u16,
        variant: u8,
        subtile: u8,
        subtiles: bool,
        mode: TerrainMode,
    ) -> Result<usize> {
        let index = scene
            .brushes
            .iter()
            .position(|b| {
                b.key.tile_id == tile_id && b.key.variant == variant && b.key.sub_tile == subtile
            })
            .with_context(|| {
                tr!(
                    editing.terrain_asset_not_found_tile_tile,
                    tile = tile_id,
                    variant = variant,
                    subtile = subtile
                )
            })?;
        let brush = &scene.brushes[index];
        ensure!(
            scene.palette.images.contains_key(&brush.key),
            tr!(editing.terrain_image_not_ready_tile_tile, tile = tile_id)
        );
        if !subtiles && mode != TerrainMode::Fill {
            ensure!(
                scene
                    .palette
                    .templates
                    .get(&(tile_id, variant))
                    .and_then(|t| t.cells.get(usize::from(subtile)))
                    .is_some_and(Option::is_some),
                tr!(editing.choose_valid_subtile_anchor_whole_template)
            );
        }
        if mode == TerrainMode::Fill {
            ra2_map_scene::fill_tools::material(scene, brush)?;
        }
        Ok(index)
    }
    pub fn placement_houses(&self, scene: &MapScene) -> Vec<String> {
        self.houses(scene)
    }
    pub fn fill_material_index(scene: &MapScene, current: usize) -> Result<usize> {
        if scene
            .brushes
            .get(current)
            .is_some_and(|b| ra2_map_scene::fill_tools::material(scene, b).is_ok())
        {
            return Ok(current);
        }
        scene
            .brushes
            .iter()
            .position(|b| ra2_map_scene::fill_tools::material(scene, b).is_ok())
            .context("No prepared Fill material is available")
    }
    pub(super) fn select_prepared_terrain_material(
        &mut self,
        scene: &MapScene,
        index: usize,
        subtiles: bool,
    ) -> Result<()> {
        let key = scene
            .brushes
            .get(index)
            .context(tr!(editing.selected_terrain_asset_missing))?
            .key;
        let mode = if self.tool == Tool::Terrain && self.terrain_mode == TerrainMode::Fill {
            TerrainMode::Fill
        } else if subtiles {
            TerrainMode::Subtile
        } else {
            TerrainMode::Template
        };
        Self::resolve_terrain_material(
            scene,
            key.tile_id,
            key.variant,
            key.sub_tile,
            subtiles,
            mode,
        )?;
        self.validate_tool_activation(
            Tool::Terrain,
            self.selected,
            self.agent_selection().is_empty(),
        )?;
        self.select_terrain_material(index, subtiles);
        self.ui_state.terrain_subtiles = subtiles;
        Ok(())
    }
    pub fn terrain_subtiles(&self) -> bool {
        self.ui_state.terrain_subtiles
    }
    pub fn publish_materials(
        &mut self,
        section: String,
        type_id: String,
        owner: String,
        overlay_id: u16,
        brush: usize,
        subtiles: bool,
    ) {
        self.section = section;
        self.type_id = type_id;
        self.owner = owner;
        self.overlay_id = overlay_id;
        self.brush = brush;
        self.ui_state.terrain_subtiles = subtiles;
    }
    pub fn terrain_mode_id(&self) -> EditorTerrainMode {
        Self::terrain_mode_identity(self.terrain_mode)
    }
    pub fn terrain_mode_identity(mode: TerrainMode) -> EditorTerrainMode {
        use EditorTerrainMode as Id;
        macro_rules! modes { ($($name:ident),*) => { match mode { $(TerrainMode::$name=>Id::$name),* } }; }
        modes!(
            Subtile,
            Template,
            Fill,
            Raise,
            Lower,
            Flatten,
            HeightFill,
            CliffHeightRepair,
            CliffRepair,
            Plateau,
            CliffOutline,
            CliffPolyline,
            PlateauCut,
            RampEntrance,
            Bridge,
            Water,
            WaterOutline,
            WaterPolyline,
            IceFill,
            LandFill,
            ShoreRepair,
            Road,
            RoadPolyline,
            RoadCut,
            CoastalCliff
        )
    }
    pub fn terrain_mode_from_id(mode: EditorTerrainMode) -> TerrainMode {
        use EditorTerrainMode as Id;
        macro_rules! modes { ($($name:ident),*) => { match mode { $(Id::$name=>TerrainMode::$name),* } }; }
        modes!(
            Subtile,
            Template,
            Fill,
            Raise,
            Lower,
            Flatten,
            HeightFill,
            CliffHeightRepair,
            CliffRepair,
            Plateau,
            CliffOutline,
            CliffPolyline,
            PlateauCut,
            RampEntrance,
            Bridge,
            Water,
            WaterOutline,
            WaterPolyline,
            IceFill,
            LandFill,
            ShoreRepair,
            Road,
            RoadPolyline,
            RoadCut,
            CoastalCliff
        )
    }
    /// All fields are populated, including inactive preferences; no GUI state is inferred.
    pub fn tool_parameters(&self) -> ToolParameters {
        ToolParameters {
            brush_size: Some(self.radius),
            erase_brush_size: Some(self.erase_brush_size),
            fill_brush_size: Some(self.fill_brush_size),
            fill_style: Some(match self.fill_style {
                fill_edit::FillStyle::Rectangle => EditorFillStyle::Rectangle,
                fill_edit::FillStyle::Brush => EditorFillStyle::Brush,
            }),
            erase_layers: Some(ra2_map_mcp::spatial::EraseLayers {
                overlays: self.erase_layers.overlays,
                terrain: self.erase_layers.terrain,
                height: self.erase_layers.height,
                objects: self.erase_layers.objects,
            }),
            auto_lat: Some(self.auto_lat),
            auto_walls: Some(self.auto_walls),
            allow_overlap: Some(self.allow_overlap),
            infantry_subcell: Some(self.infantry_subcell),
            overlay_frame: Some(self.overlay_frame),
            waypoint: Some(self.waypoint),
            ice_fill_growth: Some(self.ice_fill_growth),
            ice_soften_shore: Some(self.ice_soften_shore),
            smooth_heights: Some(self.smooth_heights),
            height_absolute: Some(self.height_absolute),
            height_vertices: Some(self.height_vertices),
            height_step: Some(self.height_step),
            height_target: Some(self.height_target),
            flatten_level: Some(self.flatten_level),
            flatten_fixed: Some(self.flatten_fixed),
            template_height: Some(
                self.template_level
                    .map_or(TemplateHeight::FollowGround, |level| {
                        TemplateHeight::Fixed { level }
                    }),
            ),
        }
    }
    pub fn patch_tool_parameters(parameters: &mut ToolParameters, patch: &ToolParameters) {
        macro_rules! patch { ($($name:ident),*) => { $(if patch.$name.is_some() { parameters.$name=patch.$name; })* }; }
        patch!(
            brush_size,
            erase_brush_size,
            fill_brush_size,
            fill_style,
            erase_layers,
            auto_lat,
            auto_walls,
            allow_overlap,
            infantry_subcell,
            overlay_frame,
            waypoint,
            ice_fill_growth,
            ice_soften_shore,
            smooth_heights,
            height_absolute,
            height_vertices,
            height_step,
            height_target,
            flatten_level,
            flatten_fixed,
            template_height
        );
    }
    /// Same effective frame range as the Ore/Gems/Overlay GUI slider.
    pub fn tool_overlay_frame_max(&self, scene: &MapScene, tool: Tool) -> u8 {
        Self::overlay_frame_max(scene, tool, self.overlay_id)
    }
    pub fn overlay_frame_max(scene: &MapScene, tool: Tool, overlay_id: u16) -> u8 {
        if matches!(tool, Tool::Ore | Tool::Gems) {
            return 11;
        }
        if tool != Tool::Overlay {
            return u8::MAX;
        }
        scene
            .catalog
            .overlays
            .get(overlay_id as usize)
            .and_then(|id| scene.sprites.get("Overlay", id))
            .and_then(|sprite| sprite.image.as_ref())
            .map_or(256, |image| image.info.count)
            .clamp(1, 256)
            .saturating_sub(1) as u8
    }
    pub fn validate_tool_parameters(
        &self,
        parameters: &ToolParameters,
        tool: Tool,
        mode: TerrainMode,
        scene: &MapScene,
        overlay_id: u16,
    ) -> Result<()> {
        let p = parameters;
        for size in [p.brush_size, p.erase_brush_size, p.fill_brush_size] {
            ensure!(
                size.is_some_and(|size| (1..=MAX_BRUSH_SIZE).contains(&size)),
                "Brush sizes must be 1..50"
            );
        }
        ensure!(
            p.infantry_subcell.is_some_and(|value| value <= 4),
            "Infantry subcell must be 0..4"
        );
        ensure!(
            p.waypoint.is_some_and(|value| value <= 18277),
            "Waypoint must be 0..18277"
        );
        ensure!(
            p.overlay_frame
                .is_some_and(|frame| frame <= Self::overlay_frame_max(scene, tool, overlay_id)),
            "Overlay frame exceeds the current tool/material range"
        );
        ensure!(
            p.height_step
                .is_some_and(|value| (1..=127).contains(&value)),
            "Height step must be 1..127"
        );
        ensure!(
            p.height_target.is_some_and(|value| value <= 127)
                && p.flatten_level.is_some_and(|value| value <= 127),
            "Height target must be 0..127"
        );
        ensure!(
            p.template_height
                .is_some_and(|height| !matches!(height,TemplateHeight::Fixed {level} if level>127)),
            "Template height must be 0..127"
        );
        ensure!(
            p.fill_style.is_some()
                && p.erase_layers.is_some()
                && p.auto_lat.is_some()
                && p.auto_walls.is_some()
                && p.allow_overlap.is_some()
                && p.overlay_frame.is_some()
                && p.ice_fill_growth.is_some()
                && p.ice_soften_shore.is_some()
                && p.smooth_heights.is_some()
                && p.height_absolute.is_some()
                && p.height_vertices.is_some()
                && p.flatten_fixed.is_some(),
            "Tool parameter snapshot is incomplete"
        );
        ensure!(
            mode != TerrainMode::IceFill || scene.palette.bundled_ice_sets.is_some(),
            "Ice fill requires the actual bundled ice resources"
        );
        if tool == Tool::Terrain && p.smooth_heights == Some(true) {
            if matches!(mode, TerrainMode::Raise | TerrainMode::Lower)
                && p.height_absolute == Some(true)
            {
                ensure!(
                    p.height_target.unwrap() <= 12,
                    "Smooth terrain height target must be 0..12"
                );
            }
            if mode == TerrainMode::Flatten && p.flatten_fixed == Some(true) {
                ensure!(
                    p.flatten_level.unwrap() <= 12,
                    "Smooth fixed flatten height must be 0..12"
                );
            }
        }
        Ok(())
    }
    pub fn height_picking(&self) -> bool {
        self.gesture.picking_height
    }
    /// Publish the result of sequential GUI mode/height preference planning.
    pub fn set_height_picking(&mut self, picking: bool) {
        self.gesture.picking_height = picking;
    }
    /// Publish a complete prevalidated preference snapshot. Does not activate tools or edit maps.
    pub fn publish_tool_parameters(&mut self, p: &ToolParameters) {
        self.radius = p.brush_size.unwrap();
        self.erase_brush_size = p.erase_brush_size.unwrap();
        self.fill_brush_size = p.fill_brush_size.unwrap();
        self.fill_style = match p.fill_style.unwrap() {
            EditorFillStyle::Rectangle => fill_edit::FillStyle::Rectangle,
            EditorFillStyle::Brush => fill_edit::FillStyle::Brush,
        };
        let layers = p.erase_layers.unwrap();
        self.erase_layers = EraseLayers {
            overlays: layers.overlays,
            terrain: layers.terrain,
            height: layers.height,
            objects: layers.objects,
        };
        macro_rules! publish { ($($name:ident),*) => { $(self.$name=p.$name.unwrap();)* }; }
        publish!(
            auto_lat,
            auto_walls,
            allow_overlap,
            infantry_subcell,
            overlay_frame,
            waypoint,
            ice_fill_growth,
            ice_soften_shore,
            smooth_heights,
            height_absolute,
            height_vertices,
            height_step,
            height_target
        );
        if self.flatten_level != p.flatten_level.unwrap()
            || self.flatten_fixed && p.flatten_fixed == Some(false)
        {
            self.gesture.picking_height = false;
        }
        self.flatten_level = p.flatten_level.unwrap();
        self.flatten_fixed = p.flatten_fixed.unwrap();
        self.template_level = match p.template_height.unwrap() {
            TemplateHeight::FollowGround => None,
            TemplateHeight::Fixed { level } => Some(level),
        };
    }
}
