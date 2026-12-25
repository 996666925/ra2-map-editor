//! Thumbnail browsing and selection. Opening or searching never edits the draft.
use super::*;
use art_preview::Images;
use ra2_map_assets::{mission_resources::MissionResources, ui_art::ArtPreview};

const TILE_HEIGHT: f32 = 154.;

/// Integer physical-pixel enlargement keeps pixel art even at fractional DPI.
fn preview_rect(bounds: egui::Rect, size: [usize; 2], pixels_per_point: f32) -> egui::Rect {
    let size = egui::vec2(size[0] as f32, size[1] as f32);
    let fit = (bounds.width() / size.x)
        .min(bounds.height() / size.y)
        .min(2.);
    let physical_scale = fit * pixels_per_point;
    let scale = if physical_scale >= 1. {
        physical_scale.floor() / pixels_per_point
    } else {
        fit
    };
    let target = size * scale;
    let min = (bounds.center() - target * 0.5) * pixels_per_point;
    let min = egui::pos2(min.x.round(), min.y.round()) / pixels_per_point;
    egui::Rect::from_min_size(min, target)
}

fn paint_preview(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    name: &str,
    images: Images<'_>,
) -> Option<[usize; 2]> {
    let painter = ui.painter_at(rect);
    let step = 10.;
    for y in 0..(rect.height() / step).ceil() as usize {
        for x in 0..(rect.width() / step).ceil() as usize {
            let cell = egui::Rect::from_min_size(
                rect.min + egui::vec2(x as f32 * step, y as f32 * step),
                egui::vec2(step, step),
            )
            .intersect(rect);
            painter.rect_filled(
                cell,
                0.,
                if (x + y) % 2 == 0 {
                    egui::Color32::from_rgb(35, 41, 49)
                } else {
                    egui::Color32::from_rgb(29, 35, 42)
                },
            );
        }
    }
    match images
        .request(ui.ctx(), name)
        .unwrap_or(ArtPreview::Unavailable)
    {
        ArtPreview::Ready(image) => {
            let texture = images.texture(ui.ctx(), name, &image.image);
            let target = preview_rect(rect, image.image.resolution(), ui.ctx().pixels_per_point());
            painter.image(
                texture.id(),
                target,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                egui::Color32::WHITE,
            );
            let response = ui.interact(
                rect,
                ui.scope_id().with(("art-preview", name)),
                egui::Sense::hover(),
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::accesskit::Role::Image,
                    ui.is_enabled(),
                    format!("{} {name}", tr!(layout.image_preview)),
                )
            });
            Some(image.original_size)
        }
        ArtPreview::Pending => {
            // The decoder requests repaint on completion. Avoid animating the
            // entire grid for every pending asset.
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tr!(layout.loading),
                egui::FontId::proportional(11.),
                crate::ui_theme::MUTED,
            );
            None
        }
        ArtPreview::Unavailable => {
            placeholder::paint(&painter, rect);
            ui.interact(
                rect,
                ui.scope_id().with(("art-placeholder", name)),
                egui::Sense::hover(),
            )
            .widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::accesskit::Role::Image,
                    ui.is_enabled(),
                    format!("{} {name}", tr!(layout.image_placeholder)),
                )
            });
            None
        }
    }
}

fn tile(
    ui: &mut egui::Ui,
    name: &str,
    source: &str,
    selected: bool,
    width: f32,
    images: Images<'_>,
) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, TILE_HEIGHT), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Button,
            ui.is_enabled(),
            format!("{} {name}", tr!(layout.select_image)),
        )
    });
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let color = if selected {
        crate::ui_theme::ACCENT
    } else if response.hovered() {
        crate::ui_theme::MUTED
    } else {
        crate::ui_theme::BORDER
    };
    ui.painter().rect(
        rect,
        6.,
        crate::ui_theme::SURFACE,
        egui::Stroke::new(if selected { 2. } else { 1. }, color),
        egui::StrokeKind::Inside,
    );
    let art = egui::Rect::from_min_max(
        rect.min + egui::vec2(7., 7.),
        egui::pos2(rect.right() - 7., rect.top() + 110.),
    );
    let size = paint_preview(ui, art, name, images);
    let text = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 8., rect.top() + 115.),
        rect.max - egui::vec2(8., 4.),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(text)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            ui.add(
                egui::Label::new(
                    egui::RichText::new(if name.eq_ignore_ascii_case(DEFAULT_ART) {
                        tr!(layout.default_image)
                    } else {
                        name
                    })
                    .size(12.),
                )
                .truncate(),
            );
            let kind = name.rsplit('.').next().unwrap_or("").to_ascii_uppercase();
            let metadata = size.map_or(kind.clone(), |[w, h]| format!("{kind}  ·  {w} × {h}"));
            ui.label(
                egui::RichText::new(metadata)
                    .size(11.)
                    .color(crate::ui_theme::MUTED),
            );
        },
    );
    let clicked = response.clicked();
    response.on_hover_ui(|ui| {
        ui.set_max_width(280.);
        ui.label(egui::RichText::new(name).strong());
        let (rect, _) = ui.allocate_exact_size(egui::vec2(264., 192.), egui::Sense::hover());
        paint_preview(ui, rect, name, images);
        ui.add(
            egui::Label::new(
                egui::RichText::new(source)
                    .small()
                    .color(crate::ui_theme::MUTED),
            )
            .wrap(),
        );
    });
    clicked
}

fn asset_card(
    ui: &mut egui::Ui,
    images: Images<'_>,
    current: &str,
    picture: bool,
) -> egui::Response {
    use crate::ui_theme::{ACCENT, BORDER, MUTED, SURFACE, TEXT};
    let height = if picture { 156. } else { 56. };
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(0.), height),
        egui::Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Button,
            ui.is_enabled(),
            tr!(layout.image_asset),
        )
    });
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let border = if response.hovered() || response.has_focus() {
        ACCENT
    } else {
        BORDER
    };
    ui.painter().rect(
        rect,
        6.,
        SURFACE,
        egui::Stroke::new(1., border),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink(6.);
    let thumb = if picture {
        egui::Rect::from_min_max(inner.min, inner.right_bottom() - egui::vec2(0., 40.))
    } else {
        egui::Rect::from_min_size(inner.min, egui::vec2(52., 44.))
    };
    let size = if current.is_empty() {
        panel::icon(ui.painter(), thumb.center(), "Image");
        None
    } else {
        paint_preview(ui, thumb, current, images)
    };
    let title = if current.is_empty() {
        tr!(layout.choose_image)
    } else if current.eq_ignore_ascii_case(DEFAULT_ART) {
        tr!(layout.default_image)
    } else {
        current
    };
    let status = match size {
        Some([w, h]) => {
            let format = current
                .rsplit_once('.')
                .map_or("", |(_, ext)| ext)
                .to_ascii_uppercase();
            format!("{format}  ·  {w} × {h}")
        }
        None if current.is_empty() => tr!(layout.unassigned_image).into(),
        None if matches!(images.request(ui.ctx(), current), Some(ArtPreview::Pending)) => {
            tr!(layout.loading).into()
        }
        None => tr!(layout.preview_unavailable).into(),
    };
    let start = if picture {
        thumb.left_bottom() + egui::vec2(3., 5.)
    } else {
        thumb.right_top() + egui::vec2(8., 4.)
    };
    let action = if picture {
        tr!(layout.replace_image)
    } else {
        "▾"
    };
    let font = egui::FontId::proportional(12.);
    let action_size = ui
        .painter()
        .layout_no_wrap(action.to_owned(), font.clone(), ACCENT)
        .size();
    let text = egui::Rect::from_min_max(start, inner.max - egui::vec2(action_size.x + 12., 0.));
    panel::clipped_text(ui.painter(), text, title, 13., TEXT);
    panel::clipped_text(
        ui.painter(),
        text.translate(egui::vec2(0., 18.)),
        status,
        11.,
        MUTED,
    );
    ui.painter().text(
        egui::pos2(inner.right() - 5., start.y + 16.),
        egui::Align2::RIGHT_CENTER,
        action,
        font,
        ACCENT,
    );
    response.on_hover_ui(|ui| {
        ui.set_width(230.);
        ui.strong(if current.is_empty() {
            tr!(layout.choose_image)
        } else {
            tr!(layout.replace_image)
        });
        if !current.is_empty() {
            ui.add(egui::Label::new(current).wrap());
            let (rect, _) = ui.allocate_exact_size(egui::vec2(230., 150.), egui::Sense::hover());
            paint_preview(ui, rect, current, images);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(tr!(layout.native_image_hint))
                        .small()
                        .color(MUTED),
                )
                .wrap(),
            );
        }
    })
}

pub(super) fn show(
    ui: &mut egui::Ui,
    part: &mut Part,
    resources: Option<&MissionResources>,
) -> bool {
    let choices: &[(String, String)] = resources
        .and_then(|resources| resources.choices.get("UiArt"))
        .map_or(&[], Vec::as_slice);
    let images = Images::new(ui.ctx(), resources);
    let id = ui.make_persistent_id((
        "map-interface-art-picker",
        part.source_name.as_deref().unwrap_or(&part.name),
    ));
    let current = field(part, "Art").unwrap_or("").trim();
    let picture = field(part, "Type").is_some_and(|s| s.eq_ignore_ascii_case("Image"));
    let response = asset_card(ui, images, current, picture);
    let mut open = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(id))
        .unwrap_or(false)
        || response.clicked();
    let mut picked = None;
    if !open && current.to_ascii_lowercase().ends_with(".shp") {
        art_preview::palette_switch(ui);
    }
    let manual_id = id.with("manual");
    let mut manual = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(manual_id))
        .unwrap_or(false);
    let focus_id = id.with("focus-manual");
    let mut focus_manual = ui
        .ctx()
        .data_mut(|data| data.remove_temp::<bool>(focus_id))
        .unwrap_or(false);
    let browser_was_open = open;
    if open {
        let ctx = ui.ctx().clone();
        let bounds = ctx.content_rect();
        let width = (bounds.width() - 64.).clamp(240., 760.);
        let height = (bounds.height() - 96.).clamp(220., 520.);
        let modal_id = id.with("browser");
        let previous = ctx
            .memory(|memory| memory.area_rect(modal_id))
            .map(|rect| rect.size());
        let mut close = false;
        let modal = egui::Modal::new(modal_id)
            .frame(egui::Frame::popup(ui.style()).inner_margin(16))
            .show(&ctx, |ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(tr!(layout.select_image))
                            .strong()
                            .size(17.),
                    );
                    crate::ui_theme::right_to_left(ui, |ui| {
                        if ui
                            .add_sized([32., 32.], egui::Button::new("×"))
                            .accessible_name(tr!(layout.close_asset_browser))
                            .clicked()
                        {
                            close = true;
                        }
                    });
                });
                let search_id = id.with("search");
                let mut query = ctx
                    .data(|data| data.get_temp::<String>(search_id))
                    .unwrap_or_default();
                let search = ui
                    .add_sized(
                        [ui.available_width(), 32.],
                        egui::TextEdit::singleline(&mut query)
                            .hint_text(tr!(layout.search_file_name_source))
                            .align(egui::Align2::LEFT_CENTER),
                    )
                    .accessible_name(tr!(layout.search_image_assets));
                if response.clicked() {
                    search.request_focus();
                }
                ctx.data_mut(|data| data.insert_temp(search_id, query.clone()));
                let query = query.trim().to_lowercase();
                let builtin = (DEFAULT_ART.to_owned(), tr!(layout.default_image).to_owned());
                let matches: Vec<_> = std::iter::once(&builtin)
                    .chain(
                        choices
                            .iter()
                            .filter(|(name, _)| !name.eq_ignore_ascii_case(DEFAULT_ART)),
                    )
                    .filter(|(name, source)| {
                        query.is_empty()
                            || name.to_lowercase().contains(&query)
                            || source.to_lowercase().contains(&query)
                    })
                    .collect();
                art_preview::palette_switch(ui);
                let images = Images::new(&ctx, resources);
                ui.add_space(6.);
                let columns = ((width + 10.) / 150.).floor().max(1.) as usize;
                let tile_width = (width - 10. * (columns - 1) as f32 - 12.) / columns as f32;
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt(id.with("grid"))
                    .max_height((height - 154.).max(100.))
                    .auto_shrink([false, false]);
                if search.changed() {
                    scroll = scroll.vertical_scroll_offset(0.);
                }
                ui.spacing_mut().item_spacing.y = 10.;
                scroll.show_rows(
                    ui,
                    TILE_HEIGHT,
                    matches.len().div_ceil(columns),
                    |ui, rows| {
                        ui.spacing_mut().item_spacing = egui::vec2(10., 10.);
                        for row in rows {
                            ui.horizontal(|ui| {
                                for &(name, source) in
                                    matches.iter().skip(row * columns).take(columns)
                                {
                                    if ui
                                        .push_id(name, |ui| {
                                            tile(
                                                ui,
                                                name,
                                                source,
                                                current.eq_ignore_ascii_case(name),
                                                tile_width,
                                                images,
                                            )
                                        })
                                        .inner
                                    {
                                        picked = Some(Some(name.clone()));
                                    }
                                }
                            });
                        }
                        if matches.is_empty() {
                            ui.label(tr!(layout.no_matching_image_assets));
                        }
                    },
                );
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if art_import::button(ui, part) {
                        close = true;
                    }
                    if ui
                        .add_sized([96., 32.], egui::Button::new(tr!(layout.enter_manually)))
                        .clicked()
                    {
                        manual = true;
                        focus_manual = true;
                        close = true;
                    }
                    if !picture
                        && ui
                            .add_enabled(
                                !current.is_empty(),
                                egui::Button::new(tr!(layout.clear_image))
                                    .min_size(egui::vec2(88., 32.)),
                            )
                            .clicked()
                    {
                        picked = Some(None);
                    }
                });
            });
        if previous != Some(modal.response.rect.size()) {
            ctx.request_repaint();
        }
        if modal.should_close() || close || picked.is_some() {
            open = false;
        }
    }
    ui.ctx().data_mut(|data| data.insert_temp(id, open));
    let mut changed = false;
    if let Some(picked) = picked {
        manual = false;
        response.request_focus();
        match picked {
            Some(name) if !current.eq_ignore_ascii_case(&name) => {
                changed = part.set_art_reference(Some(&name)).is_ok();
            }
            None => {
                changed = part.set_art_reference(None).is_ok();
            }
            _ => {}
        }
    }
    if manual {
        let mut value = field(part, "Art").unwrap_or("").to_owned();
        let input = ui
            .add_sized(
                [ui.available_width(), 32.],
                egui::TextEdit::singleline(&mut value)
                    .id(id.with("manual-input"))
                    .desired_width(0.)
                    .hint_text("PNG / WebP / SHP / PCX")
                    .align(egui::Align2::LEFT_CENTER),
            )
            .accessible_name(tr!(layout.image_file_name));
        if focus_manual {
            if browser_was_open {
                ui.ctx().data_mut(|data| data.insert_temp(focus_id, true));
                ui.ctx().request_repaint();
            } else {
                input.request_focus();
            }
        }
        if input.changed() {
            *field_mut_or_insert(part, "Art", "") = value;
            changed = true;
        }
    }
    ui.ctx()
        .data_mut(|data| data.insert_temp(manual_id, manual));
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_use_integer_physical_pixels_and_fit_without_stretching() {
        for dpi in [1., 1.25, 1.5, 2.] {
            for (bounds, size) in [
                (egui::vec2(126., 103.), [60, 48]),
                (egui::vec2(126., 89.), [60, 48]),
                (egui::vec2(42., 42.), [192, 96]),
                (egui::vec2(264., 192.), [60, 48]),
            ] {
                let bounds = egui::Rect::from_min_size(egui::pos2(7.3, 12.7), bounds);
                let target = preview_rect(bounds, size, dpi);
                assert!(target.width() <= bounds.width() + 0.01);
                assert!(target.height() <= bounds.height() + 0.01);
                assert!(
                    (target.width() / target.height() - size[0] as f32 / size[1] as f32).abs()
                        < 0.001
                );
                let physical_scale = target.width() * dpi / size[0] as f32;
                if physical_scale >= 1. {
                    assert!((physical_scale - physical_scale.round()).abs() < 0.001);
                }
                assert!((target.center().x - bounds.center().x).abs() <= 0.5 / dpi + 0.001);
                assert!((target.center().y - bounds.center().y).abs() <= 0.5 / dpi + 0.001);
            }
        }
    }
}
