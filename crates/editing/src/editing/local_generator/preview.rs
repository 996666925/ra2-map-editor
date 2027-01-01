//! Paint cached map assets independently of the active brush and pointer.
use super::*;
use crate::camera::MapCamera;
use egui::{Painter, Rect, pos2, vec2};
use ra2_map_assets::assets::DecodedImage;
use ra2_map_scene::visual::{object_anchor, overlay_art, sprite_position};
use vera20k_core::map::{terrain::iso_to_screen, theater::TileKey};

impl Editor {
    pub(in crate::editing) fn draw_local_generator(
        &mut self,
        painter: &Painter,
        scene: &MapScene,
        rect: Rect,
        camera: &MapCamera,
    ) {
        if self.flat_view {
            return;
        }
        let Some(doc) = self.session.document.as_ref() else {
            return;
        };
        let Some(plan) =
            self.local_generator
                .current(doc, scene, &self.gesture.region.cells, self.auto_walls)
        else {
            return;
        };
        let world = camera.world_rect(rect);
        let target = |origin: egui::Pos2, w: u32, h: u32| {
            Rect::from_min_size(
                rect.min + (origin - world.min) * camera.zoom,
                vec2(w as f32, h as f32) * camera.zoom,
            )
        };
        let uv = Rect::from_min_max(egui::Pos2::ZERO, pos2(1., 1.));
        let tint = Color32::from_white_alpha(225);
        for (&at, value) in &plan.ground {
            let Some(&tile_id) = scene.palette.raw_ids.get(&value.tile) else {
                continue;
            };
            let key = TileKey {
                tile_id,
                sub_tile: value.sub,
                variant: 0,
            };
            let Some(image) = scene.palette.images.get(&key) else {
                continue;
            };
            let (x, y) = iso_to_screen(at[0], at[1], value.level);
            let origin = pos2(
                x + image.info.offset[0] as f32,
                y + image.info.offset[1] as f32,
            );
            let bounds = target(origin, image.info.width, image.info.height);
            if bounds.intersects(rect)
                && let Some(texture) =
                    terrain_ui::subtile_texture(&mut self.ui_state, painter.ctx(), scene, key)
            {
                painter.image(texture.id(), bounds, uv, tint);
            }
        }

        let mut sprite = |image: &Arc<DecodedImage>, anchor| {
            let bounds = target(
                sprite_position(anchor, image),
                image.info.width,
                image.info.height,
            );
            if bounds.intersects(rect) {
                let texture = editing_ui::map_sprite_texture(
                    &mut self.ui_state.map_sprites,
                    painter.ctx(),
                    image,
                );
                painter.image(texture, bounds, uv, tint);
            }
        };
        let ground = |at| {
            plan.ground
                .get(&at)
                .copied()
                .unwrap_or_else(|| terrain_tools::value(doc, scene, at))
        };
        let object = |record: &Record| {
            let at = record.cell()?;
            let appearance =
                scene.object_sprite_for_record_terrain(record, ground(at), NO_OVERLAY_ID)?;
            let z =
                terrain_tools::preview_object_world_z(scene, at, false, ground, |_| NO_OVERLAY_ID);
            Some((
                appearance.image_at(0, at),
                object_anchor(record, appearance, z),
            ))
        };
        let overlay = |&(at, id, data): &(Cell, u16, u8)| {
            let (image, bias, _) = overlay_art(scene, id, data, at)?;
            let center = object_markers::cell_center(at, ground(at).level);
            Some((image, [center.x, center.y + bias]))
        };
        let layers = plan
            .smudges()
            .iter()
            .filter_map(object)
            .chain(plan.overlays.iter().filter_map(overlay))
            .chain(plan.objects().iter().filter_map(object));
        for (image, anchor) in layers {
            sprite(image, anchor);
        }
    }
}
