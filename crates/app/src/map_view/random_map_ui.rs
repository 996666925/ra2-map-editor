use super::*;
use crate::i18n::tr;
use crate::ui_theme as theme;
use ra2_map_document::random_map::{ENVIRONMENTS, LANDSCAPES, RandomMapOptions, SIZES};

const TIMES: [&str; 4] = [
    crate::i18n::source!(map.morning),
    crate::i18n::source!(map.afternoon),
    crate::i18n::source!(map.dusk),
    crate::i18n::source!(map.night),
];
const RESOURCE_LEVELS: [&str; 4] = [
    crate::i18n::source!(map.low),
    crate::i18n::source!(map.moderate),
    crate::i18n::source!(map.high),
    crate::i18n::source!(map.extreme),
];

fn choice(ui: &mut egui::Ui, label: &str, value: &mut i32, labels: &[&str]) {
    ui.label(crate::i18n::text(label));
    egui::ComboBox::from_id_salt(label)
        .width(215.)
        .selected_text(
            labels
                .get(*value as usize)
                .map(|label| crate::i18n::text(label))
                .unwrap_or(tr!(map.select_item)),
        )
        .show_ui(ui, |ui| {
            for (index, label) in labels.iter().enumerate() {
                ui.selectable_value(value, index as i32, crate::i18n::text(label));
            }
        });
    ui.end_row();
}

fn lighting_choice(ui: &mut egui::Ui, options: &mut RandomMapOptions) {
    ui.label(tr!(map.time_day));
    let default_label = tr!(map.default_lighting);
    let selected = if options.use_default_lighting {
        default_label
    } else {
        TIMES
            .get(options.terrain.time as usize)
            .map(|label| crate::i18n::text(label))
            .unwrap_or(default_label)
    };
    egui::ComboBox::from_id_salt("random-map-lighting-time")
        .width(215.)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            if ui
                .selectable_label(options.use_default_lighting, default_label)
                .clicked()
            {
                options.use_default_lighting = true;
            }
            for (index, label) in TIMES.into_iter().enumerate() {
                let time = index as i32;
                let selected = !options.use_default_lighting && options.terrain.time == time;
                if ui
                    .selectable_label(selected, crate::i18n::text(label))
                    .clicked()
                {
                    options.use_default_lighting = false;
                    options.terrain.time = time;
                }
            }
        });
    ui.end_row();
}

fn percentage(ui: &mut egui::Ui, label: &str, value: &mut i32, enabled: bool, hint: &str) {
    ui.label(label).on_hover_text(hint);
    ui.add_enabled(enabled, egui::Slider::new(value, 0..=100))
        .accessible_name(label)
        .on_hover_text(hint)
        .on_disabled_hover_text(hint);
    ui.end_row();
}

impl MapView {
    pub(super) fn show_random_map(&mut self) {
        if self.pending.is_none() {
            self.workbench.new_map = false;
            self.workbench.random_map = true;
        }
    }

    pub(super) fn random_map_window(&mut self, ctx: &egui::Context, directory: &mut String) {
        if !self.workbench.random_map {
            return;
        }
        let mut create = false;
        let mut cancel = false;
        let modal = theme::modal(ctx, "random-map", |ui| {
            ui.set_width(490.0_f32.min((ctx.content_rect().width() - 64.).max(240.)));
            // Area remembers its previous size; bound it again after a native resize.
            ui.set_max_height((ctx.content_rect().height() - 64.).max(120.));
            ui.heading(tr!(map.new_random_map));
            ui.label(tr!(map.generate_skirmish_map_natural_terrain_player));
            ui.separator();
            let mut valid = false;
            egui::ScrollArea::vertical()
                .id_salt("random-map-form")
                .max_height((ctx.content_rect().height() - 185.).clamp(120., 640.))
                .show(ui, |ui| {
                    ui.label(tr!(map.game_asset_directory));
                    if theme::path_entry(
                        ui,
                        directory,
                        tr!(map.directory_containing_ra2_mix_ra2md_mix),
                        tr!(common.browse),
                    ) && let Some(path) = rfd::FileDialog::new().pick_folder()
                    {
                        *directory = path.display().to_string();
                    }
                    let options = &mut self.workbench.random_options;
                    ui.label(tr!(common.map_name));
                    ui.add(
                        egui::TextEdit::singleline(&mut options.title).desired_width(f32::INFINITY),
                    );
                    egui::Grid::new("random-map-fields")
                        .num_columns(2)
                        .spacing([20., 8.])
                        .show(ui, |ui| {
                            let mut recommend = false;
                            let mut refresh_seed = false;
                            let t = &mut options.terrain;
                            choice(
                                ui,
                                crate::i18n::source!(map.theater),
                                &mut t.theater,
                                &ENVIRONMENTS,
                            );
                            choice(
                                ui,
                                crate::i18n::source!(map.terrain_style),
                                &mut t.map_type,
                                &LANDSCAPES,
                            );
                            ui.label("");
                            if ui
                                .button(tr!(map.apply_recommended_settings))
                                .on_hover_text(tr!(map.reset_water_amount_terrain_ruggedness))
                                .clicked()
                            {
                                recommend = true;
                            }
                            ui.end_row();
                            choice(
                                ui,
                                crate::i18n::source!(map.width_setting),
                                &mut t.width,
                                &SIZES,
                            );
                            choice(
                                ui,
                                crate::i18n::source!(map.height_setting),
                                &mut t.height,
                                &SIZES,
                            );
                            ui.label(tr!(common.player_starts));
                            crate::form_edit::number(
                                ui,
                                egui::DragValue::new(&mut t.num_players)
                                    .range(2..=i32::from(crate::new_map::MAX_PLAYERS))
                                    .suffix(tr!(map.players)),
                                tr!(common.player_starts),
                            );
                            ui.end_row();
                            percentage(
                                ui,
                                tr!(map.water_amount),
                                &mut t.water_amount,
                                t.map_type != 0,
                                tr!(map.generator_determines_land_sea_layout),
                            );
                            percentage(
                                ui,
                                tr!(map.ruggedness),
                                &mut t.ruggedness,
                                true,
                                tr!(map.controls_later_ground_undulations_values_0),
                            );
                            percentage(
                                ui,
                                tr!(map.region_connectivity),
                                &mut t.accessibility,
                                matches!(t.map_type, 3 | 4),
                                tr!(map.applies_inland_lakes_mountains_higher_values),
                            );
                            percentage(
                                ui,
                                tr!(map.tree_amount),
                                &mut t.vegetation,
                                true,
                                tr!(map.controls_ordinary_tree_generation_temperate),
                            );
                            percentage(
                                ui,
                                tr!(map.resource_field_spread),
                                &mut t.tiberium_layout,
                                options.ore,
                                tr!(map.higher_values_usually_produce_more_smaller),
                            );
                            percentage(
                                ui,
                                tr!(map.region_size),
                                &mut t.region_size,
                                matches!(t.map_type, 3 | 4),
                                tr!(map.applies_inland_lakes_mountains_lower_values),
                            );
                            ui.label(tr!(map.ore_fields));
                            ui.checkbox(&mut options.ore, tr!(map.generate_ore_resources));
                            ui.end_row();
                            ui.label(tr!(map.resource_abundance));
                            ui.add_enabled(
                                options.ore,
                                egui::Slider::new(&mut t.tiberium, 1..=100),
                            )
                            .accessible_name(tr!(map.resource_abundance));
                            ui.end_row();
                            choice(
                                ui,
                                crate::i18n::source!(map.resource_level),
                                &mut t.resources,
                                &RESOURCE_LEVELS,
                            );
                            ui.label(tr!(common.gems));
                            ui.add_enabled(
                                options.ore,
                                egui::Checkbox::new(
                                    &mut options.gems,
                                    tr!(map.keep_generated_gems),
                                ),
                            )
                            .on_hover_text(tr!(map.convert_generated_gems_ore_unchecked_terrain));
                            ui.end_row();
                            ui.label(tr!(map.neutral_tech_buildings));
                            ui.checkbox(
                                &mut options.tech_buildings,
                                tr!(map.place_randomly_using_game_rules_place),
                            )
                            .on_hover_text(tr!(map.archipelagos_attempt_placement_islands));
                            ui.end_row();
                            ui.label(tr!(map.towns));
                            ui.checkbox(&mut t.urban_enabled, tr!(map.generate_neutral_towns));
                            ui.end_row();
                            percentage(
                                ui,
                                tr!(map.town_size),
                                &mut t.urban_presence,
                                t.urban_enabled,
                                tr!(map.controls_number_size_neutral_towns_generates),
                            );
                            ui.label(tr!(map.random_seed));
                            ui.horizontal(|ui| {
                                crate::form_edit::number(
                                    ui,
                                    egui::DragValue::new(&mut t.seed).range(0..=65535),
                                    tr!(map.random_seed),
                                );
                                if ui.button(tr!(map.randomize)).clicked() {
                                    refresh_seed = true;
                                }
                            });
                            ui.end_row();
                            if recommend {
                                options.recommend_landscape();
                            }
                            if refresh_seed {
                                options.refresh_seed();
                            }
                        });
                    egui::CollapsingHeader::new(tr!(map.advanced_generation_settings))
                        .id_salt("random-map-advanced-settings")
                        .show(ui, |ui| {
                            egui::Grid::new("random-map-advanced")
                                .num_columns(2)
                                .spacing([20., 8.])
                                .show(ui, |ui| {
                                    lighting_choice(ui, options);
                                    let t = &mut options.terrain;
                                    ui.label(tr!(map.fair_starts));
                                    ui.checkbox(
                                        &mut t.fair_starts,
                                        tr!(map.balance_starting_room_nearby_ore),
                                    );
                                    ui.end_row();
                                    percentage(
                                        ui,
                                        tr!(map.tech_building_amount),
                                        &mut t.tech_building_amount,
                                        options.tech_buildings,
                                        tr!(map.use_default_random_count_0),
                                    );
                                    percentage(
                                        ui,
                                        tr!(map.derelict_military_buildings),
                                        &mut t.derelict_amount,
                                        true,
                                        tr!(map.place_neutral_unpowered_derelicts_use_0),
                                    );
                                    percentage(
                                        ui,
                                        tr!(map.building_damage),
                                        &mut t.damage_amount,
                                        true,
                                        tr!(map.increase_both_share_damaged_neutral),
                                    );
                                    percentage(
                                        ui,
                                        tr!(map.civilian_density),
                                        &mut t.civilian_amount,
                                        true,
                                        tr!(map.control_town_foot_traffic_neutral_civilians),
                                    );
                                    percentage(
                                        ui,
                                        tr!(map.animals),
                                        &mut t.animal_amount,
                                        true,
                                        tr!(map.place_neutral_animals_using_types_defined),
                                    );
                                    percentage(
                                        ui,
                                        tr!(map.neutral_defenders),
                                        &mut t.wild_amount,
                                        true,
                                        tr!(map.place_neutral_infantry_vehicles_open_areas),
                                    );
                                });
                        });
                    let (width, height) = options.dimensions();
                    theme::field(
                        ui,
                        tr!(map.actual_map_size),
                        tr!(
                            map.width_height_cells_including_borders,
                            width = width,
                            height = height
                        ),
                    );
                    ui.small(tr!(map.size_depends_settings_player_count_water));
                    ui.small(tr!(map.same_version_assets_settings_seed_reproduce));
                    let validation = options.validate();
                    valid = validation.is_ok() && !directory.trim().is_empty();
                    if let Err(error) = validation {
                        ui.colored_label(theme::ACCENT, error.to_string());
                    }
                    if directory.trim().is_empty() {
                        ui.colored_label(theme::ACCENT, tr!(map.choose_game_asset_directory_first));
                    }
                });
            ui.separator();
            theme::right_to_left(ui, |ui| {
                create = ui
                    .add_enabled(valid, theme::primary(tr!(map.generate_map)))
                    .clicked();
                cancel = ui.button(tr!(common.cancel)).clicked();
            });
        });
        if create {
            let options = self.workbench.random_options.clone();
            if let Some(path) = rfd::FileDialog::new()
                .add_filter(tr!(common.yr_map), &["yrm", "map"])
                .set_file_name(super::workbench::suggested_map_file_name(&options.title))
                .save_file()
            {
                self.workbench.random_map = false;
                self.create_map(
                    PathBuf::from(directory.trim()),
                    MapCreation::Random(options, self.current_map_resources()),
                    Some(path),
                );
            }
        } else if cancel || modal.should_close() {
            self.workbench.random_map = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_covers_dynamic_map_choices_and_preserves_custom_theaters() {
        let _language = crate::i18n::enter(crate::i18n::Language::English);
        for key in ENVIRONMENTS
            .into_iter()
            .chain(LANDSCAPES)
            .chain(SIZES)
            .chain(TIMES)
            .chain(RESOURCE_LEVELS)
        {
            assert_ne!(crate::i18n::text(key), key);
        }
        for (id, key) in crate::new_map::THEATERS {
            assert_ne!(theater_label(id), key);
        }
        assert_eq!(theater_label("TEMPERATE"), "Temperate");
        assert_eq!(theater_label("设置"), "设置");
    }
}
