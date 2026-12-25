//! Thumbnail browsing and selection. Opening or searching never edits the draft.
use super::*;
use ra2_map_assets::{
    mission_resources::MissionResources,
    ui_art::{ArtPreview, UiArtPreviews},
};
use std::collections::VecDeque;

#[derive(Clone, Default)]
struct Textures {
    revision: u64,
    entries: VecDeque<(String, egui::TextureHandle)>,
}

pub(super) fn texture(
    ctx: &egui::Context,
    previews: &UiArtPreviews,
    name: &str,
    image: &egui::ColorImage,
) -> egui::TextureHandle {
    let id = egui::Id::unique("map-interface-image-thumbnails");
    let cached = ctx.data_mut(|data| {
        let cache = data.get_temp_mut_or_default::<Textures>(id);
        if cache.revision != previews.id() {
            cache.entries.clear();
            cache.revision = previews.id();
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
        format!("ui-art-{}-{name}", previews.id()),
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

fn paint_preview(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    name: &str,
    previews: Option<&UiArtPreviews>,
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
    match previews.map_or(ArtPreview::Unavailable, |previews| {
        previews.request(name, ui.ctx())
    }) {
        ArtPreview::Ready(image) => {
            let texture = texture(ui.ctx(), previews.unwrap(), name, &image.image);
            let size = image.image.resolution();
            let factor = (rect.width() / size[0] as f32)
                .min(rect.height() / size[1] as f32)
                .min(2.);
            let target = egui::Rect::from_center_size(
                rect.center(),
                egui::vec2(size[0] as f32, size[1] as f32) * factor,
            );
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
            ui.put(
                egui::Rect::from_center_size(rect.center(), egui::vec2(24., 24.)),
                egui::Spinner::new(),
            );
            None
        }
        ArtPreview::Unavailable => {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tr!(layout.preview_unavailable),
                egui::FontId::proportional(12.),
                crate::ui_theme::MUTED,
            );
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
    previews: Option<&UiArtPreviews>,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 140.), egui::Sense::click());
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
        egui::pos2(rect.right() - 7., rect.top() + 96.),
    );
    let size = paint_preview(ui, art, name, previews);
    let text = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 8., rect.top() + 101.),
        rect.max - egui::vec2(8., 4.),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(text)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            ui.add(egui::Label::new(egui::RichText::new(name).size(12.)).truncate());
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
        paint_preview(ui, rect, name, previews);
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

pub(super) fn show(
    ui: &mut egui::Ui,
    part: &mut Part,
    resources: Option<&MissionResources>,
) -> bool {
    let choices: &[(String, String)] = resources
        .and_then(|resources| resources.choices.get("UiArt"))
        .map_or(&[], Vec::as_slice);
    let previews = resources.map(|resources| &resources.ui_art);
    let id = ui.make_persistent_id((
        "map-interface-art-picker",
        part.source_name.as_deref().unwrap_or(&part.name),
    ));
    let current = field(part, "Art").unwrap_or("");
    let response = ui
        .add_sized([ui.available_width().max(0.), 54.], egui::Button::new(""))
        .accessible_name(tr!(layout.image_asset))
        .on_hover_text(if current.is_empty() {
            tr!(layout.choose_image)
        } else {
            current
        });
    let thumb =
        egui::Rect::from_min_size(response.rect.min + egui::vec2(6., 6.), egui::vec2(42., 42.));
    if current.is_empty() {
        ui.painter()
            .rect_filled(thumb, 3., crate::ui_theme::BACKGROUND);
        panel::icon(ui.painter(), thumb.center(), "Image");
    } else {
        paint_preview(ui, thumb, current, previews);
    }
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(thumb.right() + 8., response.rect.top() + 9.),
        egui::pos2(response.rect.right() - 22., response.rect.bottom() - 6.),
    );
    panel::clipped_text(
        ui.painter(),
        text_rect,
        tr!(layout.image_asset),
        11.,
        crate::ui_theme::MUTED,
    );
    panel::clipped_text(
        ui.painter(),
        text_rect.translate(egui::vec2(0., 17.)),
        if current.is_empty() {
            tr!(layout.choose_image)
        } else {
            current
        },
        13.,
        crate::ui_theme::TEXT,
    );
    ui.painter().text(
        egui::pos2(response.rect.right() - 12., response.rect.center().y),
        egui::Align2::CENTER_CENTER,
        "▾",
        egui::FontId::proportional(12.),
        crate::ui_theme::MUTED,
    );
    let response = response.on_hover_ui(|ui| {
        if !current.is_empty() {
            ui.set_width(220.);
            ui.label(current);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(220., 140.), egui::Sense::hover());
            paint_preview(ui, rect, current, previews);
        }
    });
    let mut open = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(id))
        .unwrap_or(false)
        || response.clicked();
    let mut picked = None;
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
                            .hint_text(tr!(layout.search_file_name_source)),
                    )
                    .accessible_name(tr!(layout.search_image_assets));
                if response.clicked() {
                    search.request_focus();
                }
                ctx.data_mut(|data| data.insert_temp(search_id, query.clone()));
                let query = query.to_lowercase();
                let matches: Vec<_> = choices
                    .iter()
                    .filter(|(name, source)| {
                        name.to_lowercase().contains(&query)
                            || source.to_lowercase().contains(&query)
                    })
                    .collect();
                ui.add_space(6.);
                let columns = ((width + 10.) / 150.).floor().max(1.) as usize;
                let tile_width = (width - 10. * (columns - 1) as f32 - 12.) / columns as f32;
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt(id.with("grid"))
                    .max_height((height - 124.).max(100.))
                    .auto_shrink([false, false]);
                if search.changed() {
                    scroll = scroll.vertical_scroll_offset(0.);
                }
                ui.spacing_mut().item_spacing.y = 10.;
                scroll.show_rows(ui, 140., matches.len().div_ceil(columns), |ui, rows| {
                    ui.spacing_mut().item_spacing = egui::vec2(10., 10.);
                    for row in rows {
                        ui.horizontal(|ui| {
                            for &(name, source) in matches.iter().skip(row * columns).take(columns)
                            {
                                if ui
                                    .push_id(name, |ui| {
                                        tile(
                                            ui,
                                            name,
                                            source,
                                            current.eq_ignore_ascii_case(name),
                                            tile_width,
                                            previews,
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
                        ui.label(if choices.is_empty() {
                            tr!(layout.no_image_assets_available)
                        } else {
                            tr!(layout.no_matching_image_assets)
                        });
                    }
                });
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
                    if ui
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
                    .hint_text("SHP / PCX"),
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
