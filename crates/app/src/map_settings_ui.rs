//! Map information, geometry planning, automatic lighting/crate edits and read-only previews.
use crate::i18n::tr;
use crate::map_information_ui::loadout;
use crate::{editing::Editor, map::MapScene};
use eframe::egui;
use ra2_map_document::{
    document::{MapDocument, Snapshot},
    lighting::{COMPONENTS, Draft, Profile},
    map_settings::{self, Footprints, Options, Plan},
    new_map::{MAX_MAP_DIMENSION, MAX_MAP_SPAN, MIN_MAP_DIMENSION},
    production_settings::{self, Restriction, Restrictions},
};
use std::time::{Duration, Instant};

#[cfg(test)]
mod layout_workspace_tests;

#[derive(Clone, Copy)]
enum LayoutCommand {
    Save(bool),
    Playtest,
    Undo,
    Redo,
    Leave,
}

#[derive(Default)]
pub(crate) struct MapSettingsUi {
    pub open: bool,
    pub tab: u8,
    identity: Option<(u64, u64)>,
    options: Option<Options>,
    room_options: Option<crate::room_options_ui::Draft>,
    original_room_options: Option<crate::room_options_ui::Draft>,
    original: Option<Options>,
    light: Option<Draft>,
    original_light: Option<Draft>,
    crates: Option<ra2_map_document::crate_settings::Draft>,
    original_crates: Option<ra2_map_document::crate_settings::Draft>,
    info: Option<ra2_map_document::map_information::Draft>,
    original_info: Option<ra2_map_document::map_information::Draft>,
    ui_layout: Option<crate::map_ui_layout::Draft>,
    original_ui_layout: Option<crate::map_ui_layout::Draft>,
    layout_command: Option<LayoutCommand>,
    layout_confirm_leave: bool,
    layout_edit_focus: Option<egui::Id>,
    layout_geometry_active: bool,
    layout_art_import: Option<crate::map_ui_layout::art_import::Pending>,
    layout_art_resources: Option<std::path::PathBuf>,
    production: Restrictions,
    original_production: Restrictions,
    name: Option<String>,
    original_name: Option<String>,
    author: String,
    original_author: String,
    players: u8,
    original_players: u8,
    pub profile: Profile,
    preview: bool,
    due: Option<Instant>,
    blocked: Vec<map_settings::Affected>,
    worker: Option<std::sync::mpsc::Receiver<anyhow::Result<Plan>>>,
    message: String,
    completion: crate::form_edit::EditCompletion,
    finish_close: Option<egui::Id>,
    light_editing: bool,
    crates_editing: bool,
    info_editing: bool,
    loadout: loadout::Panel,
}
impl MapSettingsUi {
    #[cfg(any(test, feature = "smoke-test"))]
    pub(crate) fn smoke_preview(&mut self, doc: &MapDocument, profile: Profile) {
        self.load(doc);
        self.open = true;
        self.tab = 1;
        self.profile = profile;
        self.preview = true;
        let light = self.light.as_mut().unwrap();
        light.values.insert("IonAmbient".into(), "0.45".into());
        light
            .values
            .insert("DominatorAmbient".into(), "0.25".into());
        light.values.insert("IonBlue".into(), "0.7".into());
        light.values.insert("DominatorRed".into(), "0.6".into());
    }
    pub(crate) fn apply_lighting(&self, doc: &mut MapDocument) -> anyhow::Result<()> {
        self.light.as_ref().unwrap().apply(doc)
    }
    pub fn dirty(&self) -> bool {
        self.room_options != self.original_room_options
            || self.options != self.original
            || self.light != self.original_light
            || self.crates != self.original_crates
            || self.info != self.original_info
            || self.ui_layout != self.original_ui_layout
            || self.production != self.original_production
            || self.name != self.original_name
            || self.author != self.original_author
            || self.players != self.original_players
    }
    pub fn allow_leave(&mut self) -> bool {
        if self.layout_art_import.is_some() {
            self.message = tr!(common.importing_image).into();
            return false;
        }
        if self.dirty() {
            self.open = true;
            self.message = tr!(settings.finish_edits_map_settings_close_window).into();
            false
        } else {
            true
        }
    }
    fn load(&mut self, doc: &MapDocument) {
        if self.identity.is_none_or(|(id, _)| id != doc.id) {
            self.loadout = Default::default();
        }
        self.identity = Some((doc.id, doc.state_id));
        self.options = Some(Options::from_document(doc));
        self.room_options = Some(crate::room_options_ui::Draft::read(doc));
        self.original_room_options = self.room_options.clone();
        self.original = self.options.clone();
        self.light = Some(Draft::read(doc));
        self.original_light = self.light.clone();
        self.crates = Some(ra2_map_document::crate_settings::Draft::read(doc));
        self.original_crates = self.crates.clone();
        self.info = Some(ra2_map_document::map_information::Draft::read(doc));
        self.original_info = self.info.clone();
        self.ui_layout = Some(crate::map_ui_layout::Draft::read(doc));
        self.original_ui_layout = self.ui_layout.clone();
        self.layout_command = None;
        self.layout_confirm_leave = false;
        self.layout_edit_focus = None;
        self.layout_geometry_active = false;
        self.production = production_settings::read(doc);
        self.original_production = self.production.clone();
        self.name = Some(doc.ini_text("Basic", "Name"));
        self.original_name = self.name.clone();
        self.author = doc.ini_text("Basic", "Author");
        self.original_author = self.author.clone();
        self.players = ra2_map_document::player_starts::from_document(doc)
            .len()
            .clamp(2, 30) as u8;
        self.original_players = self.players;
        self.blocked.clear();
        self.worker = None;
        self.completion = Default::default();
        self.finish_close = None;
        self.light_editing = false;
        self.crates_editing = false;
        self.info_editing = false;
    }
    pub(crate) fn finish_edits(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) {
        self.finish_edits_inner(ctx, editor, scene, false);
    }
    pub(crate) fn finish_for_save(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) {
        self.finish_edits_inner(ctx, editor, scene, true);
    }
    fn finish_edits_inner(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
        force: bool,
    ) {
        if self.layout_workspace_active() {
            if force && self.layout_art_import.is_none() {
                self.sync_ui_layout(editor, scene);
            }
            return;
        }
        if self.light_editing
            && self.tab == 1
            && self.light != self.original_light
            && self.options == self.original
            && self.crates == self.original_crates
            && self.info == self.original_info
            && self.author == self.original_author
            && self.name == self.original_name
            && self.players == self.original_players
            && !editor.gesture_active()
            && (force
                || ctx.input(|i| i.viewport().close_requested())
                || self.completion.ready(ctx))
        {
            let identity = self.identity;
            let result = editor.edit_document(
                scene,
                crate::i18n::source!(object_preview.map_lighting),
                |doc| {
                    anyhow::ensure!(
                        identity == Some((doc.id, doc.state_id)),
                        tr!(settings.document_changed_close_map_settings_edit)
                    );
                    self.apply_lighting(doc)
                },
            );
            match result {
                Ok(()) => {
                    self.identity = editor.document().map(|doc| (doc.id, doc.state_id));
                    self.original_light = self.light.clone();
                    self.light_editing = false;
                    self.message = tr!(settings.lighting_applied_automatically_undone).into();
                }
                Err(error) => {
                    self.message = tr!(common.not_applied_error, error = format!("{:#}", error))
                }
            }
        }
        if self.crates_editing
            && self.tab == 2
            && self.crates != self.original_crates
            && self.options == self.original
            && self.light == self.original_light
            && self.info == self.original_info
            && self.author == self.original_author
            && self.name == self.original_name
            && self.players == self.original_players
            && !editor.gesture_active()
            && (force
                || ctx.input(|i| i.viewport().close_requested())
                || self.completion.ready(ctx))
        {
            let identity = self.identity;
            let result = editor.edit_document(
                scene,
                crate::i18n::source!(settings.crate_settings),
                |doc| {
                    anyhow::ensure!(
                        identity == Some((doc.id, doc.state_id)),
                        tr!(settings.document_changed_close_map_settings_edit)
                    );
                    self.crates.as_ref().unwrap().apply(doc)
                },
            );
            match result {
                Ok(()) => {
                    self.identity = editor.document().map(|doc| (doc.id, doc.state_id));
                    // Read back normalized values and removed overrides.
                    self.crates = editor
                        .document()
                        .map(ra2_map_document::crate_settings::Draft::read);
                    self.original_crates = self.crates.clone();
                    self.crates_editing = false;
                    self.message = tr!(settings.crate_settings_applied_automatically_undone).into();
                }
                Err(error) => {
                    self.message = tr!(common.not_applied_error, error = format!("{:#}", error))
                }
            }
        }
        if self.info_editing
            && matches!(self.tab, 3 | loadout::TAB)
            && (self.name != self.original_name
                || self.players != self.original_players
                || self.author != self.original_author
                || self.info != self.original_info)
            && self.options == self.original
            && self.light == self.original_light
            && self.crates == self.original_crates
            && !editor.gesture_active()
            && (force
                || ctx.input(|i| i.viewport().close_requested())
                || self.completion.ready(ctx))
        {
            let identity = self.identity;
            let result = editor.edit_document(
                scene,
                if self.tab == loadout::TAB {
                    crate::i18n::source!(settings.loadout)
                } else {
                    crate::i18n::source!(settings.change_map_information)
                },
                |doc| {
                    anyhow::ensure!(
                        identity == Some((doc.id, doc.state_id)),
                        tr!(settings.document_changed_close_map_settings_edit)
                    );
                    doc.atomic(|doc| {
                        if self.name != self.original_name {
                            map_settings::rename(doc, self.name.as_deref().unwrap())?;
                        }
                        if self.author != self.original_author {
                            map_settings::set_author(doc, &self.author)?;
                        }
                        if self.players != self.original_players {
                            ra2_map_document::player_starts::set_count(doc, self.players)?;
                        }
                        self.info.as_ref().unwrap().apply(doc)?;
                        Ok(())
                    })
                },
            );
            match result {
                Ok(()) => {
                    let doc = editor.document().unwrap();
                    self.identity = Some((doc.id, doc.state_id));
                    self.name = Some(doc.ini_text("Basic", "Name"));
                    self.original_name = self.name.clone();
                    self.author = doc.ini_text("Basic", "Author");
                    self.original_author = self.author.clone();
                    self.original_players = self.players;
                    self.info = Some(ra2_map_document::map_information::Draft::read(doc));
                    self.original_info = self.info.clone();
                    self.info_editing = false;
                    self.message = if self.tab == loadout::TAB {
                        tr!(settings.loadout_applied)
                    } else {
                        tr!(settings.map_information_applied_automatically_undone)
                    }
                    .into();
                }
                Err(error) => {
                    self.message = tr!(common.not_applied_error, error = format!("{:#}", error))
                }
            }
        }
        self.completion.observe(ctx);
    }
    pub fn preview_snapshot(&self, doc: &MapDocument) -> anyhow::Result<(Snapshot, Profile)> {
        if self.open
            && self.tab == 1
            && self.preview
            && let Some(light) = &self.light
        {
            Ok((light.snapshot(doc)?, self.profile))
        } else {
            Ok((doc.snapshot(), Profile::Normal))
        }
    }
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
        scene_pending: bool,
    ) {
        // Map-owned UI is edited in the main workspace, not in this settings
        // dialog. `show_layout_workspace` is rendered by the central panel.
        if !self.open || self.tab == 7 {
            return;
        }
        let Some(doc) = editor.document() else {
            return;
        };
        if self.identity.is_none_or(|(id, _)| id != doc.id)
            || (self.identity != Some((doc.id, doc.state_id)) && !self.dirty())
        {
            self.load(doc);
        }
        let state_before = doc.state_id;
        let finish_close = self.finish_close.take();
        if let Some(field) = finish_close {
            ctx.memory_mut(|memory| memory.surrender_focus(field));
        } else {
            self.finish_edits(ctx, editor, scene);
        }
        let doc = editor.document().unwrap();
        let scene_pending = scene_pending || doc.state_id != state_before;
        let light_before = self.light.clone();
        let crates_before = self.crates.clone();
        let name_before = self.name.clone();
        let author_before = self.author.clone();
        let players_before = self.players;
        let info_before = self.info.clone();
        let mut requested_tab = self.tab;
        let mut open = true;
        let mut apply_map = false;
        let mut apply_production = false;
        let mut apply_room_options = false;
        let mut changed = false;
        let mut undo = false;
        let mut redo = false;
        // Keep the dense crate and room forms reachable without a second
        // scroll just to reach their apply/reset controls, while still
        // trimming the oversized remembered 690px window on desktop.
        let preferred_height = match self.tab {
            0 => 460.,
            1 | 2 => 540.,
            3 => 540.,
            4 | 5 | 6 | loadout::TAB => 600.,
            _ => 520.,
        };
        let settings_height = (ctx.content_rect().height() - 64.)
            .min(preferred_height)
            .max(420.);
        let window = crate::ui_theme::window(
            ctx,
            tr!(settings.map_settings),
            "map-properties",
            egui::vec2(920., settings_height),
        )
        .max_height(settings_height)
        .open(&mut open)
        .show(ctx, |ui| {
            let pages = [
                (3, tr!(common.map_information)),
                (loadout::TAB, tr!(settings.loadout_tab)),
                (0, tr!(settings.size_playable_area)),
                (1, tr!(settings.lighting)),
                (2, tr!(settings.crate_settings)),
                (4, tr!(settings.production_restrictions)),
                (5, tr!(settings.room_defaults)),
                (6, tr!(settings.locked_room_options)),
            ];
            let enabled = !self.dirty() && finish_close.is_none();
            if ui.available_width() >= 810. && ui.available_height() > 300. {
                egui::Panel::left("map-settings-categories")
                    .exact_size(158.)
                    .resizable(false)
                    .frame(
                        egui::Frame::new()
                            .fill(crate::ui_theme::TAB_BAR)
                            .outer_margin(egui::Margin {
                                right: 8,
                                ..Default::default()
                            }),
                    )
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.;
                        ui.spacing_mut().button_padding.x = 10.;
                        ui.add_enabled_ui(enabled, |ui| {
                            for (tab, label) in pages {
                                let mut button =
                                    crate::ui_theme::catalog_row(label, requested_tab == tab);
                                if requested_tab == tab {
                                    button = button.fill(crate::ui_theme::NAV_SELECTED);
                                }
                                if ui
                                    .add_sized([ui.available_width(), 26.], button)
                                    .on_hover_text(label)
                                    .clicked()
                                {
                                    requested_tab = tab;
                                }
                            }
                        });
                    });
            } else {
                ui.horizontal_wrapped(|ui| {
                    for (tab, label) in pages {
                        if ui
                            .add_enabled(
                                enabled,
                                crate::ui_theme::workspace_tab(label, requested_tab == tab),
                            )
                            .clicked()
                        {
                            requested_tab = tab;
                        }
                    }
                });
            }
            // Always allocate the same child ID before drawing fields. Showing
            // the dirty notice must not change the ID of the focused TextEdit.
            ui.scope(|ui| {
                if self.dirty() {
                    crate::ui_theme::badge(
                        ui,
                        match self.tab {
                            1 => tr!(settings.finish_lighting_input),
                            2 => tr!(settings.finish_crate_settings_input),
                            3 | loadout::TAB => tr!(settings.finish_map_information_input),
                            4 => tr!(settings.unapplied_production_restrictions),
                            5 | 6 => tr!(settings.unapplied_room_option_changes),
                            _ => tr!(settings.unapplied_size_changes),
                        },
                        crate::ui_theme::WARNING,
                    );
                }
            });
            ui.add_space(2.0);
            // Finish the focused field while its page is still visible.
            if requested_tab != self.tab
                && ctx.text_edit_focused()
                && let Some(field) = ctx.memory(|memory| memory.focused())
                && ctx
                    .read_response(field)
                    .is_some_and(|response| response.layer_id == ui.layer_id())
            {
                ctx.memory_mut(|memory| memory.surrender_focus(field));
            }
            egui::ScrollArea::vertical()
                .id_salt((
                    "map-settings-page",
                    self.tab,
                    (self.tab == loadout::TAB).then(|| self.loadout.page_id()),
                ))
                .max_height(
                    (ui.available_height() - if self.tab == loadout::TAB { 68. } else { 100. })
                        .max(140.),
                )
                .show(ui, |ui| {
                    if self.tab <= 4 {
                        let (title, description, badge) = match self.tab {
                            0 => (
                                tr!(settings.size_playable_area),
                                tr!(
                                    settings.current_size_width_height_max_map,
                                    arg0 = doc.base.header.width,
                                    arg1 = doc.base.header.height,
                                    max_map_span = MAX_MAP_SPAN
                                ),
                                None,
                            ),
                            1 => (
                                tr!(settings.lighting),
                                tr!(settings.lighting_applies_automatically_after_input).to_owned(),
                                Some((tr!(settings.applied_automatically), crate::ui_theme::GREEN)),
                            ),
                            2 => (
                                tr!(settings.crate_settings),
                                tr!(settings.controls_crate_counts_respawning_map_applies)
                                    .to_owned(),
                                Some((tr!(settings.applied_automatically), crate::ui_theme::GREEN)),
                            ),
                            3 => (
                                tr!(common.map_information),
                                tr!(settings.edits_apply_input_finishes_use_default).to_owned(),
                                Some((tr!(settings.applied_automatically), crate::ui_theme::GREEN)),
                            ),
                            _ => (
                                tr!(settings.production_restrictions),
                                tr!(settings.air_units_include_aircraft_flying_infantry).to_owned(),
                                None,
                            ),
                        };
                        crate::ui_theme::page_header(ui, title, &description, badge);
                        ui.add_space(10.0);
                    }
                    if self.tab == 0 {
                        let options = self.options.as_mut().unwrap();
                        crate::ui_theme::section_frame().show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            crate::ui_theme::section(ui, tr!(settings.map_geometry), "");
                            ui.add_space(8.0);
                            ui.add_enabled_ui(self.worker.is_none(), |ui| {
                                egui::Grid::new("map-dimensions")
                                    .num_columns(2)
                                    .spacing([18.0, 10.0])
                                    .show(ui, |ui| {
                                        let previous_size = [options.width, options.height];
                                        let mut margins =
                                            local_margins(previous_size, options.local);
                                        for (name, value) in [
                                            (tr!(settings.new_width), &mut options.width),
                                            (tr!(settings.new_height), &mut options.height),
                                        ] {
                                            ui.label(name);
                                            changed |= crate::form_edit::number(
                                                ui,
                                                egui::DragValue::new(value)
                                                    .range(MIN_MAP_DIMENSION..=MAX_MAP_DIMENSION),
                                                name,
                                            )
                                            .changed();
                                            ui.end_row();
                                        }
                                        ui.label(tr!(settings.move_original_map)).on_hover_text(
                                            tr!(settings.move_projected_map_cells_negative_values),
                                        );
                                        ui.horizontal(|ui| {
                                            let limit = i32::from(MAX_MAP_SPAN);
                                            let names = [
                                                tr!(settings.move_original_map_right),
                                                tr!(settings.move_original_map_down),
                                            ];
                                            for (value, name) in
                                                options.offset.iter_mut().zip(names)
                                            {
                                                changed |= crate::form_edit::number(
                                                    ui,
                                                    egui::DragValue::new(value)
                                                        .range(-limit..=limit),
                                                    name,
                                                )
                                                .changed();
                                            }
                                            let hint =
                                                tr!(settings
                                                    .offsets_cells_negative_values_move_left);
                                            ui.add_sized(
                                                [
                                                    ui.available_width(),
                                                    ui.spacing().interact_size.y,
                                                ],
                                                egui::Label::new(
                                                    egui::RichText::new(hint)
                                                        .small()
                                                        .color(crate::ui_theme::MUTED),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(hint);
                                        });
                                        ui.end_row();
                                        ui.label(tr!(settings.clear_terrain_height_expanded_area));
                                        changed |= crate::form_edit::number(
                                            ui,
                                            egui::DragValue::new(&mut options.fill_level)
                                                .range(0..=127),
                                            tr!(settings.clear_terrain_height_expanded_area),
                                        )
                                        .changed();
                                        ui.end_row();
                                        let map_size = [options.width, options.height];
                                        ui.label(tr!(settings.playable_area_left_top_right_bottom))
                                            .on_hover_text(tr!(
                                                settings.distance_each_edge_map_playable_area
                                            ));
                                        let mut local_changed = false;
                                        ui.horizontal_wrapped(|ui| {
                                            let names = [
                                                tr!(settings.playable_area_left),
                                                tr!(settings.playable_area_top),
                                                tr!(settings.playable_area_right),
                                                tr!(settings.playable_area_bottom),
                                            ];
                                            for (value, name) in margins.iter_mut().zip(names) {
                                                local_changed |= crate::form_edit::number(
                                                    ui,
                                                    egui::DragValue::new(value)
                                                        .range(0..=MAX_MAP_DIMENSION)
                                                        .clamp_existing_to_range(false),
                                                    name,
                                                )
                                                .changed();
                                            }
                                        });
                                        if local_changed || map_size != previous_size {
                                            options.local = local_from_margins(map_size, margins);
                                            changed = true;
                                        }
                                        ui.end_row();
                                    });
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .button(tr!(settings.expand_playable_area_valid_margins))
                                        .clicked()
                                    {
                                        options.local = [
                                            2,
                                            4,
                                            i32::from(options.width) - 4,
                                            i32::from(options.height) - 10,
                                        ];
                                        changed = true;
                                    }
                                    if ui.button(tr!(settings.center_original_map)).clicked() {
                                        options.offset = [
                                            (i32::from(options.width)
                                                - doc.base.header.width as i32)
                                                / 2,
                                            (i32::from(options.height)
                                                - doc.base.header.height as i32)
                                                / 2,
                                        ];
                                        changed = true;
                                    }
                                });
                                changed |= crate::ui_theme::check(
                                    ui,
                                    &mut options.delete_outside,
                                    tr!(settings.delete_removable_out_bounds_content_applying),
                                )
                                .changed();
                            });
                            ui.add_space(8.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(tr!(
                                        settings.clipping_removes_out_bounds_objects_overlays
                                    ))
                                    .small()
                                    .color(crate::ui_theme::MUTED),
                                )
                                .wrap(),
                            );
                            if let Err(error) = options.validate() {
                                ui.add_space(6.0);
                                ui.colored_label(crate::ui_theme::ERROR, error.to_string());
                            }
                        });
                        if !changed && !self.blocked.is_empty() {
                            ui.add_space(10.0);
                            crate::ui_theme::section_frame().show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                crate::ui_theme::section(
                                    ui,
                                    tr!(settings.migration_check),
                                    &tr!(settings.count_items, count = self.blocked.len()),
                                );
                                ui.add_space(8.0);
                                ui.label(tr!(
                                    settings.out_bounds_items_preventing_application,
                                    count = self.blocked.len()
                                ));
                                for affected in self.blocked.iter().take(100) {
                                    let (color, hint) = if affected.blocking {
                                        (crate::ui_theme::ERROR, tr!(settings.adjust_first))
                                    } else {
                                        (
                                            crate::ui_theme::WARNING,
                                            tr!(settings.enable_deletion_apply),
                                        )
                                    };
                                    ui.colored_label(
                                        color,
                                        format!(
                                            "{} {:?} · {}",
                                            affected.display_source(),
                                            affected.cell,
                                            hint
                                        ),
                                    );
                                }
                            });
                        }
                    } else if self.tab == 1 {
                        crate::ui_theme::section_frame().show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            crate::ui_theme::section(ui, tr!(settings.lighting_profile), "");
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                for p in Profile::ALL {
                                    if ui
                                        .add(crate::ui_theme::tab(
                                            crate::i18n::text(p.label()),
                                            self.profile == p,
                                        ))
                                        .clicked()
                                    {
                                        self.profile = p;
                                        changed = true;
                                    }
                                }
                                changed |= crate::ui_theme::check(
                                    ui,
                                    &mut self.preview,
                                    tr!(settings.live_preview_canvas),
                                )
                                .changed();
                            });
                        });
                        ui.add_space(10.0);
                        crate::ui_theme::section_frame().show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            crate::ui_theme::section(
                                ui,
                                tr!(settings.lighting_parameters),
                                crate::i18n::text(self.profile.label()),
                            );
                            ui.add_space(8.0);
                            let light = self.light.as_mut().unwrap();
                            egui::Grid::new("lighting-components")
                                .num_columns(2)
                                .spacing([18.0, 10.0])
                                .show(ui, |ui| {
                                    for component in COMPONENTS {
                                        let key = format!("{}{component}", self.profile.prefix());
                                        let label = crate::labels::field(&key);
                                        ui.label(label).on_hover_text(&key);
                                        changed |= ui
                                            .text_edit_singleline(
                                                light.values.get_mut(&key).unwrap(),
                                            )
                                            .accessible_name(label)
                                            .changed();
                                        ui.end_row();
                                    }
                                    for key in
                                        ["DominatorAmbientChangeRate", "NukeAmbientChangeRate"]
                                    {
                                        let label = crate::labels::field(key);
                                        ui.label(label).on_hover_text(key);
                                        changed |= ui
                                            .text_edit_singleline(
                                                light.values.get_mut(key).unwrap(),
                                            )
                                            .accessible_name(label)
                                            .changed();
                                        ui.end_row();
                                    }
                                });
                            ui.add_space(10.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(tr!(
                                        settings.ambient_rgb_values_use_1_steps
                                    ))
                                    .small()
                                    .color(crate::ui_theme::MUTED),
                                )
                                .wrap(),
                            );
                            if let Ok(p) = light.effective(doc, self.profile) {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(tr!(
                                            settings.quantized_ambient_rgb_ground_per_level,
                                            arg0 = p.units.ambient_percent,
                                            arg1 = format!(
                                                "{:?}",
                                                [
                                                    p.units.red_percent,
                                                    p.units.green_percent,
                                                    p.units.blue_percent
                                                ]
                                            ),
                                            arg2 = p.units.ground_units,
                                            arg3 = p.units.level_units
                                        ))
                                        .small()
                                        .color(crate::ui_theme::BLUE),
                                    )
                                    .wrap(),
                                );
                            }
                            if let Err(e) = light.validate() {
                                ui.colored_label(crate::ui_theme::ERROR, e.to_string());
                            }
                            ui.add_space(8.0);
                            crate::ui_theme::right_to_left(ui, |ui| {
                                if ui
                                    .button(tr!(settings.selected_profile_uses_engine_defaults))
                                    .clicked()
                                {
                                    for c in COMPONENTS {
                                        light.values.insert(
                                            format!("{}{c}", self.profile.prefix()),
                                            String::new(),
                                        );
                                    }
                                    changed = true;
                                }
                            });
                        });
                    } else if self.tab == loadout::TAB {
                        self.loadout.show(
                            ui,
                            self.info.as_mut().unwrap(),
                            self.original_info.as_ref().unwrap(),
                            doc,
                            scene,
                        );
                    } else if self.tab == 3 {
                        crate::map_information_ui::show(
                            ui,
                            self.info.as_mut().unwrap(),
                            self.original_info.as_ref().unwrap(),
                            doc,
                            scene,
                            crate::map_information_ui::IdentityFields {
                                name: self.name.as_mut().unwrap(),
                                author: &mut self.author,
                                players: &mut self.players,
                            },
                        );
                    } else if self.tab == 5 || self.tab == 6 {
                        changed |= crate::room_options_ui::show(
                            ui,
                            self.room_options.as_mut().unwrap(),
                            self.tab == 6,
                        );
                    } else if self.tab == 4 {
                        production_fields(
                            ui,
                            &mut self.production,
                            &self.original_production,
                            doc,
                            scene.catalog.production_inventory.as_deref(),
                            editor.gesture_active() || scene_pending,
                        );
                    } else {
                        crate_fields(ui, self.crates.as_mut().unwrap());
                    }
                });
            crate::ui_theme::dialog_footer(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    undo = ui
                        .add_enabled(!self.dirty(), egui::Button::new(tr!(common.undo)))
                        .clicked();
                    redo = ui
                        .add_enabled(!self.dirty(), egui::Button::new(tr!(settings.redo)))
                        .clicked();
                    if matches!(self.tab, 0 | 4 | 5 | 6) {
                        crate::ui_theme::right_to_left(ui, |ui| match self.tab {
                            0 => {
                                apply_map = ui
                                    .add_enabled(
                                        self.worker.is_none(),
                                        crate::ui_theme::primary(tr!(settings.apply_map_settings)),
                                    )
                                    .clicked();
                                if self.worker.is_some() {
                                    ui.spinner();
                                }
                            }
                            4 => {
                                let inventory = scene.catalog.production_inventory.as_deref();
                                let available = inventory.is_some_and(|types| !types.is_empty());
                                let blocked = editor.gesture_active() || scene_pending;
                                let outdated = !blocked
                                    && self.production == self.original_production
                                    && inventory.is_some_and(|types| {
                                        production_settings::needs_apply(
                                            doc,
                                            &self.production,
                                            types,
                                        )
                                    });
                                let enabled = !blocked
                                    && (self.production != self.original_production || outdated)
                                    && (available || self.production.is_empty());
                                let button = if enabled {
                                    crate::ui_theme::primary(tr!(
                                        settings.apply_production_restrictions
                                    ))
                                } else {
                                    egui::Button::new(tr!(settings.apply_production_restrictions))
                                        .min_size(egui::vec2(90.0, 30.0))
                                };
                                apply_production = ui.add_enabled(enabled, button).clicked();
                            }
                            _ => {
                                apply_room_options = ui
                                    .add(crate::ui_theme::primary(tr!(settings.apply_room_options)))
                                    .clicked();
                            }
                        });
                    }
                });
            });
            ui.label(&self.message);
        });
        if changed {
            if self.tab == 0 && self.worker.is_none() {
                self.blocked.clear();
                self.message.clear();
            }
            if self.tab == 1 {
                self.due = Some(Instant::now());
            }
        }
        if undo || redo {
            editor.history(redo, scene);
            self.load(editor.document().unwrap());
        }
        if self.light != light_before {
            self.light_editing = true;
        }
        if self.crates != crates_before {
            self.crates_editing = true;
        }
        if self.tab == loadout::TAB && self.info != info_before && self.info == self.original_info {
            self.info_editing = false;
            self.message.clear();
        } else if self.name != name_before
            || self.players != players_before
            || self.author != author_before
            || self.info != info_before
        {
            self.info_editing = true;
        }
        if apply_room_options && self.room_options != self.original_room_options {
            let identity = self.identity;
            let options = self.room_options.as_ref().unwrap().clone();
            match editor.edit_document(scene, crate::i18n::source!(settings.room_options), |doc| {
                anyhow::ensure!(
                    identity == Some((doc.id, doc.state_id)),
                    tr!(settings.document_changed_close_map_settings_edit)
                );
                options.apply(doc)
            }) {
                Ok(()) => {
                    self.load(editor.document().unwrap());
                    self.message = tr!(settings.room_options_applied).into();
                }
                Err(error) => {
                    self.message = tr!(common.not_applied_error, error = format!("{error:#}"))
                }
            }
        }
        if apply_production {
            self.apply_production(editor, scene);
        }
        // An accessibility click can close the window without blurring the field.
        // Draw the numeric editor once more after surrendering focus so it can publish its value.
        if !open
            && finish_close.is_none()
            && matches!(self.tab, 3 | loadout::TAB)
            && ctx.text_edit_focused()
            && let Some(field) = ctx.memory(|memory| memory.focused())
            && let Some(window) = window
            && ctx
                .read_response(field)
                .is_some_and(|response| response.layer_id == window.response.layer_id)
        {
            self.finish_close = Some(field);
            ctx.request_repaint();
            return;
        }
        let closing = !open || finish_close.is_some();
        let switching_tabs = requested_tab != self.tab;
        self.finish_edits_inner(ctx, editor, scene, closing || switching_tabs);
        if closing {
            self.load(editor.document().unwrap());
            self.message.clear();
            self.open = false;
            self.due = None;
            editor.refresh = true;
            return;
        }
        if apply_map && self.options != self.original {
            self.start_apply(ctx, editor.document().unwrap(), scene);
        } else {
            self.poll_apply(ctx, editor, scene);
        }
        if switching_tabs && !self.dirty() {
            if self.tab == 1 || requested_tab == 1 {
                self.due = Some(Instant::now());
            }
            self.tab = requested_tab;
            if self.tab == 0 && self.worker.is_none() {
                self.blocked.clear();
                self.message.clear();
            }
            ctx.request_repaint();
        }
        if let Some(start) = self.due {
            if start.elapsed() >= Duration::from_millis(250) {
                if self.preview_snapshot(editor.document().unwrap()).is_ok() {
                    editor.refresh = true;
                }
                self.due = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }

    pub(crate) fn agent_view_draft(&self, doc: &MapDocument) -> crate::map_ui_layout::Draft {
        if self.identity == Some((doc.id, doc.state_id)) {
            self.ui_layout
                .clone()
                .unwrap_or_else(|| crate::map_ui_layout::Draft::read(doc))
        } else {
            crate::map_ui_layout::Draft::read(doc)
        }
    }
    pub(crate) fn agent_view_blocked(&self) -> bool {
        self.dirty()
            || self.layout_geometry_active
            || self.layout_confirm_leave
            || self.layout_art_import.is_some()
            || self.layout_command.is_some()
            || self.worker.is_some()
    }
    pub(crate) fn layout_workspace_active(&self) -> bool {
        self.open && self.tab == 7
    }

    pub(crate) fn enter_layout_workspace(&mut self, doc: &MapDocument) {
        if !self.open || self.tab != 7 || self.ui_layout.is_none() {
            self.load(doc);
        }
        self.open = true;
        self.tab = 7;
        self.message.clear();
    }

    pub(crate) fn leave_layout_workspace(&mut self) {
        self.ui_layout = self.original_ui_layout.clone();
        self.layout_command = None;
        self.layout_confirm_leave = false;
        self.layout_edit_focus = None;
        self.layout_geometry_active = false;
        self.open = false;
        self.message.clear();
    }

    pub(crate) fn show_layout_components(
        &mut self,
        ui: &mut egui::Ui,
        resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
    ) {
        if !self.layout_workspace_active() {
            return;
        }
        if self.ui_layout.as_mut().is_some_and(|draft| {
            crate::map_ui_layout::show_components_with_resources(ui, draft, resources)
        }) {
            self.message.clear();
        }
    }

    pub(crate) fn show_layout_properties(
        &mut self,
        ui: &mut egui::Ui,
        resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
    ) {
        if !self.layout_workspace_active() {
            return;
        }
        if self
            .ui_layout
            .as_mut()
            .is_some_and(|draft| crate::map_ui_layout::show_properties(ui, draft, resources))
        {
            if self.layout_edit_focus.is_none() && ui.ctx().text_edit_focused() {
                self.layout_edit_focus = ui.ctx().memory(|memory| memory.focused());
            }
            self.message.clear();
        }
    }

    /// Workspace-wide actions are drawn before the side panels, so the artboard
    /// retains its space and the controls never compete with inspector widths.
    pub(crate) fn show_layout_toolbar(&mut self, ui: &mut egui::Ui, editor: &Editor) {
        if !self.layout_workspace_active() {
            return;
        }
        let Some(doc) = editor.document() else {
            return;
        };
        if self.identity.is_none_or(|(id, _)| id != doc.id)
            || (self.identity != Some((doc.id, doc.state_id)) && !self.dirty())
        {
            self.load(doc);
        }
        crate::map_ui_layout::art_import::publish(
            ui.ctx(),
            doc.id,
            editor.target().map(|path| path.as_path()),
            self.layout_art_import.is_some(),
        );
        crate::map_ui_layout::begin_session(ui.ctx(), doc.id);
        crate::map_ui_layout::reconcile_selection(ui.ctx(), self.ui_layout.as_ref().unwrap());
        let import_busy = self.layout_art_import.is_some();
        if import_busy {
            ui.disable();
        }
        let dirty = self.ui_layout != self.original_ui_layout;
        let error = self
            .ui_layout
            .as_ref()
            .and_then(|draft| draft.validate().err())
            .map(|error| format!("{error:#}"));
        let mut command = None;
        crate::ui_theme::toolbar_style(ui);
        ui.spacing_mut().interact_size.y = 26.;
        ui.horizontal(|ui| {
            if ui.button(tr!(settings.return_map)).clicked() {
                command = Some(LayoutCommand::Leave);
            }
            ui.separator();
            ui.label(
                egui::RichText::new(tr!(settings.interface_editor))
                    .size(13.)
                    .strong(),
            );
            ui.add_space(4.);
            let (status, color) = if error.is_some() {
                (
                    tr!(settings.check_properties),
                    egui::Color32::from_rgb(235, 145, 113),
                )
            } else if dirty {
                (tr!(settings.editing), crate::ui_theme::ACCENT)
            } else if doc.dirty() {
                (tr!(settings.unsaved), crate::ui_theme::ACCENT)
            } else {
                (tr!(common.saved), crate::ui_theme::MUTED)
            };
            let status = ui.label(egui::RichText::new(status).size(11.).color(color));
            if let Some(error) = error.as_ref() {
                status.on_hover_text(error);
            } else if !self.message.is_empty() {
                status.on_hover_text(&self.message);
            }
            ui.separator();
            let actions = crate::ui_theme::icon_button_width(ui, tr!(common.playtest), 62.) + 112.;
            let space = ui.available_width() - actions;
            if crate::map_ui_layout::view::Configuration::read(ui.ctx()).preview_only {
                ui.weak(tr!(layout.exit_preview));
            } else if space > 82. {
                ui.scope(|ui| {
                    ui.set_max_width(space);
                    if crate::map_ui_layout::insertion_tools(ui, self.ui_layout.as_mut().unwrap()) {
                        self.message.clear();
                    }
                });
            }
            crate::ui_theme::right_to_left(ui, |ui| {
                if ui
                    .add_enabled_ui(error.is_none() && !editor.gesture_active(), |ui| {
                        crate::ui_theme::button_with_height(
                            ui,
                            crate::ui_theme::Icon::Play,
                            tr!(common.playtest),
                            62.,
                            26.,
                            false,
                        )
                    })
                    .inner
                    .on_hover_text(tr!(common.playtest_settings))
                    .clicked()
                {
                    command = Some(LayoutCommand::Playtest);
                }
                if ui
                    .add_enabled_ui(error.is_none() && !editor.gesture_active(), |ui| {
                        crate::ui_theme::button_with_height(
                            ui,
                            crate::ui_theme::Icon::Save,
                            "",
                            28.,
                            26.,
                            false,
                        )
                    })
                    .inner
                    .accessible_name(tr!(settings.save_map))
                    .on_hover_text(tr!(settings.save_map_ctrl_s))
                    .clicked()
                {
                    command = Some(LayoutCommand::Save(false));
                }
                if ui
                    .add_enabled_ui(!dirty && doc.redo_name().is_some(), |ui| {
                        crate::ui_theme::button_with_height(
                            ui,
                            crate::ui_theme::Icon::Redo,
                            "",
                            28.,
                            26.,
                            false,
                        )
                    })
                    .inner
                    .accessible_name(tr!(common.redo))
                    .on_hover_text(tr!(settings.redo_ctrl_y))
                    .clicked()
                {
                    command = Some(LayoutCommand::Redo);
                }
                if ui
                    .add_enabled_ui(dirty || doc.undo_name().is_some(), |ui| {
                        crate::ui_theme::button_with_height(
                            ui,
                            crate::ui_theme::Icon::Undo,
                            "",
                            28.,
                            26.,
                            false,
                        )
                    })
                    .inner
                    .accessible_name(tr!(common.undo))
                    .on_hover_text(tr!(settings.undo_ctrl_z))
                    .clicked()
                {
                    command = Some(LayoutCommand::Undo);
                }
            });
        });
        // Detailed validation belongs in the property inspector. Keep the
        // workspace toolbar single-line, including while a draft is invalid.
        if command.is_none()
            && !import_busy
            && !self.layout_confirm_leave
            && let Some(as_new) = crate::form_edit::take_save_shortcut(ui.ctx())
        {
            command = Some(LayoutCommand::Save(as_new));
        }
        if let Some(command) = command {
            // Inspector inputs still need this frame's final Text/IME events.
            self.layout_command = Some(command);
        }
    }

    /// The canvas and inspector mutate one draft; commands run after those edits
    /// have published, preserving one history transaction for each user action.
    /// Returns whether the shared playtest setup should open for the current map.
    pub(crate) fn show_layout_workspace(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) -> bool {
        if !self.layout_workspace_active() {
            return false;
        }
        let Some(doc) = editor.document() else {
            return false;
        };
        if self.identity.is_none_or(|(id, _)| id != doc.id)
            || (self.identity != Some((doc.id, doc.state_id)) && !self.dirty())
        {
            self.load(doc);
        }
        self.poll_layout_art_import(ctx, editor, scene);
        let import_busy = self.layout_art_import.is_some();
        let keyboard = !import_busy
            && !ctx.text_edit_focused()
            && !ctx.input(|input| input.pointer.any_down())
            && !self.layout_confirm_leave
            && !crate::form_edit::popup_open(ctx);
        if keyboard && !crate::map_ui_layout::modal_open(ctx) && self.layout_command.is_none() {
            // consume_key permits extra Shift, so match the specific shortcut first.
            if ctx.input_mut(|input| {
                input.consume_key(
                    egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                    egui::Key::Z,
                ) || input.consume_key(egui::Modifiers::COMMAND, egui::Key::Y)
            }) {
                self.layout_command = Some(LayoutCommand::Redo);
            } else if ctx
                .input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Z))
            {
                self.layout_command = Some(LayoutCommand::Undo);
            } else if ctx
                .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                let mut view = crate::map_ui_layout::view::Configuration::read(ctx);
                if view.preview_only {
                    view.set_preview(ctx, false);
                    view.publish(ctx).expect("existing canvas configuration");
                } else {
                    self.layout_command = Some(LayoutCommand::Leave);
                }
            }
        }
        // Complete a field before the canvas begins another gesture. Do not
        // flush a geometry release here: its final pointer delta paints below.
        let field_finished = self.layout_edit_focus.is_some_and(|focused| {
            ctx.memory(|memory| memory.focused()) != Some(focused)
                || ctx.read_response(focused).is_some_and(|response| {
                    ctx.input(|input| {
                        input.pointer.any_pressed()
                            && input
                                .pointer
                                .interact_pos()
                                .is_some_and(|pos| !response.rect.contains(pos))
                    })
                })
        });
        if field_finished
            && !import_busy
            && self.layout_command.is_none()
            && !self.layout_geometry_active
            && !crate::form_edit::popup_open(ctx)
        {
            if let Some(focused) = self.layout_edit_focus {
                ctx.memory_mut(|memory| memory.surrender_focus(focused));
            }
            self.sync_ui_layout(editor, scene);
            self.layout_edit_focus = None;
        }
        let gesture_active = crate::map_ui_layout::show_preview(
            ui,
            self.ui_layout.as_mut().unwrap(),
            Some(&scene.mission_resources),
        );
        self.layout_geometry_active = gesture_active;
        let mut playtest = false;
        // A file chooser may enqueue an import after the toolbar was drawn.
        // Do not execute a queued Save As/leave/undo against that in-flight job.
        let command = self.layout_command.take().filter(|_| !import_busy);
        if let Some(command) = command {
            if let Some(focused) = ctx.memory(|memory| memory.focused()) {
                ctx.memory_mut(|memory| memory.surrender_focus(focused));
            }
            match command {
                LayoutCommand::Save(as_new) => {
                    if self.sync_ui_layout(editor, scene) {
                        editor.request_save(as_new);
                    }
                }
                LayoutCommand::Playtest => {
                    playtest = self.sync_ui_layout(editor, scene);
                }
                LayoutCommand::Redo => {
                    // A new edit invalidates redo. Never commit a draft merely
                    // to attempt a redo whose stack that commit would erase.
                    if self.ui_layout == self.original_ui_layout {
                        let previous = self.ui_layout.clone().unwrap();
                        editor.history(true, scene);
                        self.load(editor.document().unwrap());
                        crate::map_ui_layout::restore_selection(
                            ctx,
                            &previous,
                            self.ui_layout.as_ref().unwrap(),
                        );
                    }
                }
                LayoutCommand::Undo => {
                    if self.sync_ui_layout(editor, scene) {
                        let previous = self.ui_layout.clone().unwrap();
                        editor.history(false, scene);
                        self.load(editor.document().unwrap());
                        crate::map_ui_layout::restore_selection(
                            ctx,
                            &previous,
                            self.ui_layout.as_ref().unwrap(),
                        );
                    } else {
                        // Invalid, unfinished input has not reached map history.
                        self.ui_layout = self.original_ui_layout.clone();
                        self.message.clear();
                    }
                }
                LayoutCommand::Leave => {
                    if self.sync_ui_layout(editor, scene) {
                        self.leave_layout_workspace();
                    } else {
                        self.layout_confirm_leave = true;
                    }
                }
            }
            ctx.request_repaint();
        } else if !import_busy
            && !self.layout_confirm_leave
            && !gesture_active
            && !ctx.input(|input| input.pointer.any_down())
            && !ctx.text_edit_focused()
            && !crate::form_edit::popup_open(ctx)
        {
            self.sync_ui_layout(editor, scene);
        }
        if self.layout_confirm_leave {
            let mut discard = false;
            let mut cancel = false;
            crate::ui_theme::modal(ctx, "map-interface-confirm-leave", |ui| {
                ui.set_width(350.0_f32.min(ctx.content_rect().width() - 60.));
                ui.heading(tr!(settings.complete_component_properties));
                ui.add_space(6.);
                ui.label(&self.message);
                ui.add_space(12.);
                ui.horizontal(|ui| {
                    discard = ui.button(tr!(settings.discard_unfinished_input)).clicked();
                    cancel = ui.button(tr!(settings.keep_editing)).clicked();
                });
            });
            cancel |=
                ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            if discard {
                self.leave_layout_workspace();
            } else if cancel {
                self.layout_confirm_leave = false;
            }
        }
        crate::map_ui_layout::art_import::feedback(ctx, import_busy);
        playtest
    }

    pub(crate) fn take_layout_art_resources(&mut self) -> Option<std::path::PathBuf> {
        self.layout_art_resources.take()
    }

    fn poll_layout_art_import(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) {
        use crate::map_ui_layout::art_import;
        if let Some(request) = art_import::take_request(ctx)
            && self.layout_art_import.is_none()
            && editor
                .document()
                .is_some_and(|doc| doc.id == request.document)
            && editor.target() == Some(&request.map)
        {
            let reserved = scene
                .mission_resources
                .choices
                .get("UiArt")
                .into_iter()
                .flatten()
                .map(|(name, _)| name.clone())
                .collect();
            match art_import::Pending::start(request, reserved, ctx.clone()) {
                Ok(job) => self.layout_art_import = Some(job),
                Err(error) => art_import::error(ctx, format!("{error:#}")),
            }
        }
        let Some(result) = self.layout_art_import.as_ref().and_then(|job| job.poll()) else {
            return;
        };
        let job = self.layout_art_import.take().unwrap();
        // A worker finishing after a document switch or Save As must never
        // replace an unrelated component's Art or its resource identity.
        if !editor
            .document()
            .is_some_and(|doc| doc.id == job.request.document)
            || editor.target() != Some(&job.request.map)
        {
            return;
        }
        match result {
            Ok(image) => {
                self.layout_art_resources = Some(image.folder);
                art_import::awaiting_refresh(ctx, scene.mission_resources.ui_art.id(), &image.name);
                if art_import::apply(self.ui_layout.as_mut().unwrap(), &job.request, &image.name) {
                    self.sync_ui_layout(editor, scene);
                }
                let message = tr!(settings.imported_name, name = image.name);
                editor.status = message.clone();
                self.message = message;
            }
            Err(error) => art_import::error(ctx, format!("{error:#}")),
        }
    }

    /// Publish one completed edit to the same history as all other map edits.
    /// Pointer gestures and focused fields stay in the live draft until done.
    fn sync_ui_layout(&mut self, editor: &mut Editor, scene: &MapScene) -> bool {
        if self.ui_layout == self.original_ui_layout {
            return true;
        }
        let identity = self.identity;
        let layout = self.ui_layout.as_ref().unwrap().clone();
        let original = self.original_ui_layout.as_ref().unwrap().clone();
        match editor.edit_document(
            scene,
            crate::i18n::source!(settings.map_interface_layout),
            |doc| {
                anyhow::ensure!(
                    identity == Some((doc.id, doc.state_id)),
                    tr!(settings.document_changed_close_map_settings_edit)
                );
                layout.apply(&original, doc)
            },
        ) {
            Ok(()) => {
                // Re-read source names after renames; the next edit must address
                // the section that now exists, not its pre-rename name.
                self.load(editor.document().unwrap());
                true
            }
            Err(error) => {
                self.message = format!("{error:#}");
                false
            }
        }
    }

    fn apply_production(&mut self, editor: &mut Editor, scene: &MapScene) {
        let identity = self.identity;
        let production = self.production.clone();
        let inventory = scene.catalog.production_inventory.clone();
        match editor.edit_document(
            scene,
            crate::i18n::source!(settings.production_restrictions),
            |doc| {
                anyhow::ensure!(
                    identity == Some((doc.id, doc.state_id)),
                    tr!(settings.document_changed_close_map_settings_edit)
                );
                production_settings::apply(doc, &production, inventory.as_deref())
            },
        ) {
            Ok(count) => {
                self.load(editor.document().unwrap());
                self.message = tr!(
                    settings.production_restrictions_applied_count_types,
                    count = count
                );
            }
            Err(error) => {
                self.message = tr!(common.not_applied_error, error = format!("{error:#}"));
            }
        }
    }

    fn start_apply(&mut self, ctx: &egui::Context, doc: &MapDocument, scene: &MapScene) {
        let footprints = footprints(scene, doc);
        let mut scratch = doc.fork();
        scratch.id = doc.id;
        scratch.state_id = doc.state_id;
        let options = self.options.clone().unwrap();
        self.blocked.clear();
        self.message = tr!(settings.checking_migration_background).into();
        self.worker = match ra2_map_ui::background::spawn(ctx, "map-settings", move || {
            map_settings::plan(&scratch, options, &footprints)
        }) {
            Ok(receiver) => Some(receiver),
            Err(error) => {
                self.message = format!("{error:#}");
                None
            }
        };
    }

    fn poll_apply(&mut self, ctx: &egui::Context, editor: &mut Editor, _scene: &MapScene) {
        let Some(worker) = &self.worker else {
            return;
        };
        let result = match worker.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.worker = None;
                self.message = tr!(settings.migration_check_worker_ended_unexpectedly).into();
                ctx.request_repaint();
                return;
            }
        };
        self.worker = None;
        ctx.request_repaint();
        match result {
            Ok(plan) if Some(&plan.options) != self.options.as_ref() => {
                self.message = tr!(settings.settings_changed_apply_again).into();
            }
            Ok(plan) if !plan.can_apply() => {
                self.blocked = plan
                    .summary
                    .affected
                    .into_iter()
                    .filter(|item| item.blocking || !plan.options.delete_outside)
                    .collect();
                self.message.clear();
            }
            Ok(plan) => match editor
                .replace_document_state(|doc| plan.apply(doc).map(|changed| (changed, ())))
            {
                Ok((did_change, ())) => {
                    self.load(editor.document().unwrap());
                    self.message = if did_change {
                        tr!(settings.map_settings_applied).into()
                    } else {
                        String::new()
                    };
                }
                Err(error) => self.message = format!("{error:#}"),
            },
            Err(error) => self.message = format!("{error:#}"),
        }
    }
}
fn crate_fields(ui: &mut egui::Ui, draft: &mut ra2_map_document::crate_settings::Draft) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(tr!(settings.leave_blank_inherit_game_mod_rules))
                .color(crate::ui_theme::MUTED),
        )
        .wrap(),
    );
    ui.add_space(8.);
    crate::ui_theme::section_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        crate::ui_theme::section(
            ui,
            tr!(common.random_crates),
            &tr!(
                settings.count_items,
                count = ra2_map_document::crate_settings::FIELDS.len()
            ),
        );
        ui.add_space(8.);
        egui::Grid::new("crate-settings")
            .num_columns(2)
            .spacing([18., 10.])
            .show(ui, |ui| {
                for field in &ra2_map_document::crate_settings::FIELDS {
                    ui.label(crate::i18n::text(field.label))
                        .on_hover_text(format!(
                            "[CrateRules] {}\n{}",
                            field.key,
                            crate::i18n::text(field.hint)
                        ));
                    ui.add(
                        egui::TextEdit::singleline(draft.values.get_mut(field.key).unwrap())
                            .desired_width(180.)
                            .hint_text(tr!(settings.inherit_game_mod)),
                    )
                    .accessible_name(crate::i18n::text(field.label))
                    .on_hover_text(crate::i18n::text(field.hint));
                    ui.end_row();
                }
            });
        ui.add_space(12.);
        ui.add(
            egui::Label::new(
                egui::RichText::new(tr!(settings.fixed_starting_count_set_minimum_maximum))
                    .color(crate::ui_theme::MUTED),
            )
            .wrap(),
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(tr!(settings.initial_count_follows_human_player_count))
                    .small()
                    .color(crate::ui_theme::MUTED),
            )
            .wrap(),
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(tr!(settings.also_enable_random_crates_skirmish))
                    .small()
                    .color(crate::ui_theme::MUTED),
            )
            .wrap(),
        );
        if let Err(error) = draft.validate() {
            ui.add_space(6.);
            ui.colored_label(crate::ui_theme::ERROR, error.to_string());
        }
        ui.add_space(8.);
        crate::ui_theme::right_to_left(ui, |ui| {
            if ui
                .button(tr!(settings.inherit_all_game_mod_rules))
                .clicked()
            {
                for value in draft.values.values_mut() {
                    value.clear();
                }
            }
        });
    });
}

fn production_fields(
    ui: &mut egui::Ui,
    selected: &mut Restrictions,
    original: &Restrictions,
    doc: &ra2_map_document::document::MapDocument,
    inventory: Option<&production_settings::Inventory>,
    blocked: bool,
) {
    let available = inventory.is_some_and(|types| !types.is_empty());
    crate::ui_theme::section_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        crate::ui_theme::section(
            ui,
            tr!(settings.restriction_types),
            &tr!(settings.count_items, count = selected.len()),
        );
        ui.add_space(8.);
        for restriction in Restriction::ALL {
            let mut enabled = selected.contains(&restriction);
            let mut row_changed = false;
            egui::Frame::new()
                .fill(crate::ui_theme::BACKGROUND)
                .stroke(ui.visuals().window_stroke)
                .corner_radius(6)
                .inner_margin(10.)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        row_changed = ui
                            .add_enabled(
                                available || enabled,
                                egui::Checkbox::new(
                                    &mut enabled,
                                    egui::RichText::new(crate::i18n::text(restriction.label()))
                                        .strong(),
                                ),
                            )
                            .changed();
                        if let Some(types) = inventory {
                            let count = types
                                .values()
                                .filter(|groups| groups.contains(&restriction))
                                .count();
                            crate::ui_theme::badge(
                                ui,
                                &tr!(settings.count_types, count = count),
                                crate::ui_theme::MUTED,
                            );
                        }
                    });
                });
            ui.add_space(6.);
            if row_changed {
                if enabled {
                    selected.insert(restriction);
                } else {
                    selected.remove(&restriction);
                }
            }
        }
        if !available {
            ui.small(tr!(settings.current_game_resources_no_available));
        }
        let outdated = !blocked
            && selected == original
            && inventory
                .is_some_and(|types| production_settings::needs_apply(doc, selected, types));
        if outdated {
            ui.colored_label(
                crate::ui_theme::WARNING,
                tr!(settings.map_rules_differ_current_production_list),
            );
        }
    });
}

pub(crate) fn footprints(scene: &MapScene, doc: &MapDocument) -> Footprints {
    doc.records()
        .values()
        .filter(|r| r.section == "Structures")
        .map(|r| {
            (
                r.type_id(),
                ra2_map_scene::placement::offsets(scene, &r.section, &r.type_id()),
            )
        })
        .collect()
}
fn local_margins([map_width, map_height]: [u16; 2], local: [i32; 4]) -> [i64; 4] {
    let [left, top, width, height] = local.map(i64::from);
    [
        left,
        top,
        i64::from(map_width) - left - width,
        i64::from(map_height) - top - height,
    ]
}

fn local_from_margins(
    [map_width, map_height]: [u16; 2],
    [left, top, right, bottom]: [i64; 4],
) -> [i32; 4] {
    [
        left,
        top,
        i64::from(map_width) - left - right,
        i64::from(map_height) - top - bottom,
    ]
    .map(|value| value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

#[cfg(test)]
mod tests;
