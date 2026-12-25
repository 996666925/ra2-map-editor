//! Built-in editor artwork, independent of the selected game's resources.
use super::*;

fn image() -> &'static egui::ColorImage {
    &ra2_map_assets::ui_art::default_image().image
}

pub(super) fn paint(painter: &egui::Painter, rect: egui::Rect) {
    if !rect.is_positive() || !painter.is_visible() || !painter.clip_rect().intersects(rect) {
        return;
    }
    let ctx = painter.ctx();
    let id = egui::Id::unique("map-ui-image-placeholder");
    let texture = ctx
        .data_mut(|data| data.get_temp::<egui::TextureHandle>(id))
        .unwrap_or_else(|| {
            let texture = ctx.load_texture(
                "map-ui-image-placeholder",
                image().clone(),
                egui::TextureOptions::LINEAR,
            );
            ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
            texture
        });
    let painter = painter.with_clip_rect(painter.clip_rect().intersect(rect));
    painter.rect_filled(rect, 0., egui::Color32::from_rgb(32, 38, 45));
    let factor = (rect.width() / 256.).min(rect.height() / 192.);
    let target = egui::Rect::from_center_size(rect.center(), egui::vec2(256., 192.) * factor);
    painter.image(
        texture.id(),
        target,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        egui::Color32::from_gray(90),
    );
    let center = rect.center();
    let radius = (rect.width().min(rect.height()) / 3.).min(10.);
    painter.circle_filled(center, radius, crate::ui_theme::SURFACE);
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        "!",
        egui::FontId::proportional(radius * 1.5),
        crate::ui_theme::ACCENT,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_placeholder_is_opaque_landscape_art() {
        assert_eq!(image().resolution(), [256, 192]);
        assert!(image().pixels().iter().all(|pixel| pixel.a() == 255));
        let colors: HashSet<_> = image().pixels().iter().collect();
        assert!(
            colors.len() > 100,
            "artwork must include antialiased detail"
        );
    }
}
