//! Terrain textures, cell outlines and bridge overlays in canvas paint order.
use super::*;
use editing_ui::EditorUi;
use ra2_map_assets::assets::DecodedImage;
use vera20k_core::map::{terrain::iso_to_screen, theater::TileKey};

impl View<'_> {
    pub(super) fn terrain(
        &self,
        draft: &Draft<'_>,
        plan: &Arc<PlateauPlan>,
        order: &mut PreviewDrawOrder,
        ui: &mut EditorUi,
        replaces_terrain: bool,
    ) {
        let tiles = !replaces_terrain && !self.flat && !self.framework;
        let subtiles = tiles
            && (matches!(
                draft.gesture.mode,
                TerrainMode::HeightFill | TerrainMode::CliffHeightRepair
            ) || plan
                .cliffs
                .iter()
                .any(|stamp| !stamp.fits(self.doc, self.scene)));

        if self.framework && !replaces_terrain {
            let view = crate::framework_view::View {
                rect: self.rect,
                camera: self.camera,
                flat: self.flat,
            };
            for &(at, value) in order.edits(plan) {
                ui.framework_textures.draw(
                    self.painter,
                    self.scene,
                    view,
                    at,
                    value,
                    Color32::from_white_alpha(210),
                );
            }
        } else if subtiles {
            self.subtiles(ui, order.edits(plan));
        } else if tiles {
            self.ground(ui, order.edits(plan), plan);
        }
        for (&at, value) in &plan.edits {
            self.outline(at, value.level, draft.plan_color());
        }
        if tiles && !subtiles {
            let mut stamps: Vec<_> = plan.cliffs.iter().collect();
            stamps.sort_by_key(|s| (u32::from(s.origin[0]) + u32::from(s.origin[1]), s.origin[0]));
            for stamp in stamps {
                self.template(ui, stamp.tile, stamp.origin, stamp.base);
            }
        }
    }

    fn subtiles(&self, ui: &mut EditorUi, edits: &[(Cell, TerrainValue)]) {
        let palette = &self.scene.palette;
        for &(at, value) in edits {
            let Some(&tile_id) = palette.raw_ids.get(&value.tile) else {
                continue;
            };
            let key = TileKey {
                tile_id,
                sub_tile: value.sub,
                variant: 0,
            };
            let Some(image) = palette.images.get(&key) else {
                continue;
            };
            let (x, y) = iso_to_screen(at[0], at[1], value.level);
            if let Some(target) = self.image_rect([x, y], image)
                && let Some(texture) =
                    terrain_ui::subtile_texture(ui, self.painter.ctx(), self.scene, key)
            {
                self.image(texture.id(), target, Color32::from_white_alpha(180));
            }
        }
    }

    fn ground(&self, ui: &mut EditorUi, edits: &[(Cell, TerrainValue)], plan: &PlateauPlan) {
        // Include filled water and restored ground. Cliff stamps go above the outlines.
        let stamped: BTreeSet<_> = plan.cliffs.iter().map(|s| (s.tile, s.origin)).collect();
        let palette = &self.scene.palette;
        for &(at, value) in edits {
            let Some(&tile) = palette.raw_ids.get(&value.tile) else {
                continue;
            };
            if let Some(template) = palette.templates.get(&(tile, 0))
                && template.width == 1
                && template.height == 1
                && !stamped.contains(&(tile, at))
            {
                self.template(ui, tile, at, value.level);
            }
        }
    }

    fn template(&self, ui: &mut EditorUi, tile: u16, at: Cell, base: u8) {
        let Some(image) = self.scene.palette.previews.get(&(tile, 0)) else {
            return;
        };
        // Whole templates use their own origin. Individual subtiles use iso_to_screen.
        let [x, y] = at.map(f32::from);
        let origin = [(x - y) * 30., (x + y - f32::from(base)) * 15.];
        let key = TileKey {
            tile_id: tile,
            sub_tile: 0,
            variant: 0,
        };
        if let Some(target) = self.image_rect(origin, image)
            && let Some(texture) =
                terrain_ui::template_texture(ui, self.painter.ctx(), self.scene, key)
        {
            self.image(texture.id(), target, Color32::from_white_alpha(180));
        }
    }

    fn image_rect(&self, origin: [f32; 2], image: &DecodedImage) -> Option<Rect> {
        let position = ra2_map_scene::visual::sprite_position(origin, image);
        let size = egui::vec2(image.info.width as f32, image.info.height as f32);
        let target = Rect::from_min_size(self.project(position), size * self.camera.zoom);
        target.intersects(self.rect).then_some(target)
    }

    fn image(&self, texture: egui::TextureId, target: Rect, tint: Color32) {
        self.painter.image(
            texture,
            target,
            Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
            tint,
        );
    }

    fn planned_level(&self, plan: &PlateauPlan, cell: Cell) -> u8 {
        plan.edits
            .get(&cell)
            .map_or_else(|| self.level(cell), |value| value.level)
    }

    pub(super) fn overlays(
        &self,
        draft: &Draft<'_>,
        plan: &PlateauPlan,
        preview: Option<&Preview>,
        ui: &mut EditorUi,
    ) {
        let mut overlays: Vec<_> = plan.overlays.iter().collect();
        overlays.sort_by_key(|(at, _)| (u32::from(at[0]) + u32::from(at[1]), at[0]));
        let tint = if draft.error.is_some() {
            Color32::from_rgba_unmultiplied(255, 160, 160, 180)
        } else {
            Color32::from_white_alpha(180)
        };
        for (&at, &(id, frame)) in overlays {
            let high = vera20k_core::rules::overlay_types::is_high_bridge_index(id);
            let level = if high || draft.error.is_some() {
                preview
                    .and_then(|p| p.bridge_levels.get(&at).copied())
                    .unwrap_or(plan.base)
            } else {
                self.planned_level(plan, at)
            };
            let lift = vera20k_core::util::lepton::BRIDGE_DECK_HEIGHT_LEVELS as u8;
            self.outline(at, level + if high { lift } else { 0 }, draft.plan_color());
            if self.flat {
                continue;
            }
            let Some(name) = self.scene.catalog.overlays.get(usize::from(id)) else {
                continue;
            };
            let Some(image) = self
                .scene
                .sprites
                .overlay_frames
                .get(&(name.clone(), frame))
            else {
                continue;
            };
            let (x, y) = iso_to_screen(at[0], at[1], level);
            let bias = if high {
                if frame >= 9 { -31. } else { -16. }
            } else {
                0.
            };
            if let Some(target) = self.image_rect([x + 30., y + 15. + bias], image) {
                let texture =
                    editing_ui::map_sprite_texture(&mut ui.map_sprites, self.painter.ctx(), image);
                self.image(texture, target, tint);
            }
        }
    }

    pub(super) fn repair_huts(
        &self,
        plan: &PlateauPlan,
        huts: &[Record],
        labels: &mut MarkerLabels,
    ) {
        // Reserve both bridgeheads (and their mirrors) before placing captions.
        let mut anchors = Vec::new();
        for at in huts.iter().filter_map(Record::cell) {
            let center = self.center(at, self.planned_level(plan, at));
            if self.rect.contains(center) {
                let anchor = Rect::from_center_size(center, egui::Vec2::splat(12.));
                labels.reserve(anchor);
                anchors.push(anchor);
            }
        }
        for anchor in anchors {
            let center = anchor.center();
            if let Some(bounds) = labels.place(anchor, egui::vec2(32., 22.), false) {
                labels.leader(self.painter, center, bounds.center(), VALID);
                MarkerLabels::caption(
                    self.painter,
                    bounds,
                    egui::Align2::CENTER_CENTER,
                    tr!(terrain.r),
                    VALID,
                );
            }
            object_markers::preview_handle(self.painter, center, 1., VALID);
        }
    }
}
