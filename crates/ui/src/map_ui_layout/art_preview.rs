//! Shared image lookup and palette state for the outline, inspector, canvas and browser.
use super::*;
use ra2_map_assets::ui_art::{ArtPreview, UiArtPreviews, default_image};
use std::collections::VecDeque;

pub(super) const GAME_COLORS: &str = "map-interface-art-game-colors";

#[derive(Clone, Copy)]
pub(super) struct Images<'a> {
    previews: Option<&'a UiArtPreviews>,
    asset_colors: bool,
}

impl<'a> Images<'a> {
    pub fn new(
        ctx: &egui::Context,
        resources: Option<&'a ra2_map_assets::mission_resources::MissionResources>,
    ) -> Self {
        let asset_colors = ctx.data(|d| {
            !d.get_temp::<bool>(egui::Id::unique(canvas::PREVIEW_ONLY_ID))
                .unwrap_or(false)
                && !d
                    .get_temp::<bool>(egui::Id::unique(GAME_COLORS))
                    .unwrap_or(false)
        });
        Self {
            previews: resources.map(|r| &r.ui_art),
            asset_colors,
        }
    }

    pub fn request(self, ctx: &egui::Context, name: &str) -> Option<ArtPreview> {
        if name.eq_ignore_ascii_case(DEFAULT_ART) {
            return Some(ArtPreview::Ready(default_image().clone()));
        }
        let previews = self.previews?;
        let preview = if self.asset_colors {
            previews.request_asset(name, ctx)
        } else {
            previews.request(name, ctx)
        };
        Some(
            if matches!(preview, ArtPreview::Unavailable)
                && art_import::refreshing(ctx, previews.id(), name)
            {
                ArtPreview::Pending
            } else {
                preview
            },
        )
    }

    pub fn texture(
        self,
        ctx: &egui::Context,
        name: &str,
        image: &egui::ColorImage,
    ) -> egui::TextureHandle {
        let revision = self.previews.map_or(0, UiArtPreviews::id);
        if self.asset_colors && name.to_ascii_lowercase().ends_with(".shp") {
            texture(ctx, revision, &format!("asset/{name}"), image)
        } else {
            texture(ctx, revision, name, image)
        }
    }

    pub fn thumbnail(self, painter: &egui::Painter, center: egui::Pos2, part: &Part) -> bool {
        let Some(name) = field(part, "Art").map(str::trim).filter(|s| !s.is_empty()) else {
            return false;
        };
        let Some(ArtPreview::Ready(image)) = self.request(painter.ctx(), name) else {
            return false;
        };
        let size = image.original_size.map(|n| n as f32);
        let target = egui::Rect::from_center_size(
            center,
            egui::Vec2::from(size) * (20. / size[0].max(size[1])),
        );
        let texture = self.texture(painter.ctx(), name, &image.image);
        painter.image(
            texture.id(),
            target,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            egui::Color32::WHITE,
        );
        true
    }
}

pub(super) fn palette_switch(ui: &mut egui::Ui) {
    if ui
        .ctx()
        .data(|d| d.get_temp::<bool>(egui::Id::unique(canvas::PREVIEW_ONLY_ID)))
        .unwrap_or(false)
    {
        panel::badge(ui, tr!(layout.art_game_colors));
        return;
    }
    let id = egui::Id::unique(GAME_COLORS);
    let mut game = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        ui.selectable_value(&mut game, false, tr!(layout.art_asset_colors));
        ui.selectable_value(&mut game, true, tr!(layout.art_game_colors));
        ui.label(egui::RichText::new("ⓘ").color(crate::ui_theme::MUTED))
            .on_hover_text(tr!(layout.art_palette_hint));
    });
    ui.ctx().data_mut(|d| d.insert_temp(id, game));
}

#[derive(Clone, Default)]
struct Textures {
    revision: u64,
    entries: VecDeque<(String, egui::TextureHandle)>,
}

fn texture(
    ctx: &egui::Context,
    revision: u64,
    name: &str,
    image: &egui::ColorImage,
) -> egui::TextureHandle {
    let id = egui::Id::unique("map-interface-image-thumbnails");
    let cached = ctx.data_mut(|data| {
        let cache = data.get_temp_mut_or_default::<Textures>(id);
        if cache.revision != revision {
            cache.entries.clear();
            cache.revision = revision;
        }
        let index = cache
            .entries
            .iter()
            .position(|(key, _)| key.eq_ignore_ascii_case(name))?;
        let entry = cache.entries.remove(index)?;
        let texture = entry.1.clone();
        cache.entries.push_back(entry);
        Some(texture)
    });
    if let Some(texture) = cached {
        return texture;
    }
    let texture = ctx.load_texture(
        format!("ui-art-{revision}-{name}"),
        image.clone(),
        egui::TextureOptions::NEAREST,
    );
    ctx.data_mut(|data| {
        let cache = data.get_temp_mut_or_default::<Textures>(id);
        cache.entries.push_back((name.to_owned(), texture.clone()));
        while cache.entries.len() > 64 {
            cache.entries.pop_front();
        }
    });
    texture
}
