use super::*;
use crate::editing::Tool;
use crate::i18n::tr;
use crate::new_map::{MAX_MAP_DIMENSION, MAX_MAP_SPAN, MAX_PLAYERS, MIN_MAP_DIMENSION};
use crate::ui_theme::{self as theme, Icon};
use egui::RichText;
use ra2_map_document::document::{Snapshot, Target, Value};
#[derive(Default)]
pub(super) struct Workbench {
    pub(super) management: map_management::MapManagement,
    pub(super) flat_view: crate::flat_view::FlatView,
    pub(super) size_guide: crate::map_boundary::SizeGuide,
    pub(super) task_overlay: crate::mission_overlay::MissionOverlay,
    pub(super) map_settings: crate::map_settings_ui::MapSettingsUi,
    pub(super) settings: bool,
    resource_map: String,
    resource_map_loaded: String,
    resource_config: ra2_map_assets::map_resources::MapResources,
    resource_config_saved: ra2_map_assets::map_resources::MapResources,
    resource_error: String,
    pub(super) playtest: bool,
    pub(super) mission: crate::mission_ui::MissionUi,
    pub(super) wasm_mission: crate::wasm_mission_ui::WasmMissionUi,
    pub(super) new_map: bool,
    pub(super) random_map: bool,
    pub(super) random_dialog: random_map_ui::RandomDialog,
    pub(super) random_options: ra2_map_document::random_map::RandomMapOptions,
    pub(super) help: bool,
    pub(super) canvas_drag: navigation::CanvasDrag,
    pub(super) pan_region: Option<(egui::Rect, egui::LayerId)>,
    pub(super) pan_motion: Option<pan_capture::PanMotion>,
    pub(super) drag_level: u8,
    new_options: crate::new_map::NewMapOptions,
    overview: Option<egui::TextureHandle>,
    pub(super) overview_bounds: Option<egui::Rect>,
    overview_revision: Option<u64>,
    overview_snapshot: Option<Snapshot>,
    pub(super) canvas_extent: Option<egui::Vec2>,
    pub(super) canvas_rect: Option<egui::Rect>,
    pub(super) overview_rect: Option<egui::Rect>,
}

impl Workbench {
    pub(super) fn overview_scene_changed(&mut self, previous: Option<&MapScene>, next: &MapScene) {
        if previous.is_none_or(|previous| !ra2_map_scene::radar::shares_terrain(previous, next)) {
            self.overview = None;
            self.overview_bounds = None;
            self.overview_revision = None;
            self.overview_snapshot = None;
        }
    }

    fn update_overview(
        &mut self,
        ctx: &egui::Context,
        scene: &MapScene,
        editor: &crate::editing::Editor,
    ) -> Result<()> {
        if self.overview_revision == Some(editor.visual_revision()) {
            return Ok(());
        }
        let snapshot = editor.document().map(|doc| doc.snapshot());
        let reuse = self
            .overview_snapshot
            .as_ref()
            .zip(snapshot.as_ref())
            .is_some_and(|(previous, next)| same_overview_inputs(previous, next));
        if !reuse {
            let radar = ra2_map_scene::radar::render(scene, editor.document())?;
            self.overview_bounds = Some(radar.bounds);
            self.overview =
                Some(ctx.load_texture("map-navigator", radar.image, egui::TextureOptions::NEAREST));
        }
        self.overview_revision = Some(editor.visual_revision());
        self.overview_snapshot = snapshot;
        Ok(())
    }
}

fn same_overview_inputs(previous: &Snapshot, next: &Snapshot) -> bool {
    fn ignored(snapshot: &Snapshot, target: &Target, id: u64) -> bool {
        let original = snapshot.base.records.get(&id);
        let record = match snapshot.changes.get(target) {
            Some(Some(Value::Record(record))) => Some(record),
            Some(None) => None,
            Some(Some(_)) => return false,
            None => original,
        };
        record.is_none_or(|record| {
            matches!(
                record.section.as_str(),
                "Units" | "Infantry" | "Aircraft" | "Structures" | "Smudge"
            ) && original.map_or_else(
                || !record.key.is_empty() && record.key.bytes().all(|byte| byte.is_ascii_digit()),
                |original| original.section == record.section && original.key == record.key,
            )
        })
    }

    previous.document_id == next.document_id
        && next
            .changed_targets_since(previous)
            .is_some_and(|mut targets| {
                targets.all(|target| {
                    matches!(target, Target::Record(id)
                    if ignored(previous, target, *id) && ignored(next, target, *id))
                })
            })
}

pub(super) fn suggested_map_file_name(title: &str) -> String {
    let mut name = title
        .trim()
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
            {
                '_'
            } else {
                character
            }
        })
        .collect::<String>();
    while name.ends_with([' ', '.']) {
        name.pop();
    }
    if name.is_empty() {
        name.push_str("New Map");
    }
    let device_name = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if matches!(device_name.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || device_name
            .strip_prefix("COM")
            .or_else(|| device_name.strip_prefix("LPT"))
            .is_some_and(|number| {
                matches!(number, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            })
    {
        name.insert(0, '_');
    }
    format!("{name}.yrm")
}

fn navigator_point(bounds: egui::Rect, rect: egui::Rect, pointer: egui::Pos2) -> egui::Pos2 {
    let t = (pointer - rect.min) / rect.size();
    bounds.min + bounds.size() * t.clamp(egui::Vec2::ZERO, egui::Vec2::splat(1.))
}

impl MapView {
    /// Run after all widgets so this frame's last text or number update is
    /// included in the snapshot. Dialogs with independent files keep ownership.
    pub(crate) fn finish_save(&mut self, ctx: &egui::Context) {
        let requested = self.editor.take_save_request();
        if self.workbench.management.open
            || self.pending.is_some()
            || self.loading
            || self.editor.structural_refresh_pending()
            || self.workbench.new_map
            || self.workbench.random_map
            || self.workbench.settings
            || self.workbench.help
            || self.workbench.playtest
            || self.workbench.mission.campaign.open
        {
            return;
        }
        let Some(as_new) = requested.or_else(|| crate::form_edit::take_save_shortcut(ctx)) else {
            return;
        };
        let Some(scene) = &self.scene else { return };
        self.workbench
            .map_settings
            .finish_for_save(ctx, &mut self.editor, scene);
        self.editor.finish_property_for_save(ctx, scene);
        self.workbench
            .mission
            .finish_for_save(ctx, &mut self.editor, scene);
        if self.workbench.map_settings.allow_leave()
            && self.workbench.mission.allow_leave()
            && self.editor.check_property_draft()
        {
            self.editor.save(as_new);
        }
    }
    pub(super) fn editing_blocked(&self) -> bool {
        self.workbench.mission.open || self.editing_blocked_except_mission()
    }
    pub(super) fn editing_blocked_except_mission(&self) -> bool {
        self.resource_committing
            || self.workbench.management.open
            || self.pending.is_some()
            || self.workbench.new_map
            || self.workbench.random_map
            || self.workbench.settings
            || self.workbench.playtest
            || self.workbench.help
            || self.workbench.wasm_mission.open
            || self.workbench.mission.campaign.open
            || self.workbench.map_settings.open
            || self.editor.structural_refresh_pending()
    }
    #[cfg(feature = "smoke-test")]
    pub(super) fn overview_texture_id(&self) -> Option<egui::TextureId> {
        self.workbench.overview.as_ref().map(|texture| texture.id())
    }
    pub fn show_project_settings(&mut self) {
        if self.resource_committing {
            return;
        }
        self.workbench.resource_map = self.name.clone();
        self.workbench.resource_map_loaded.clear();
        self.workbench.resource_config = Default::default();
        self.workbench.resource_config_saved = Default::default();
        self.workbench.resource_error.clear();
        self.workbench.settings = true;
    }
    pub fn show_new_map(&mut self) {
        if self.pending.is_none() {
            self.workbench.random_map = false;
            self.workbench.new_map = true;
        }
    }
    pub fn toolbar(&mut self, ui: &mut egui::Ui, directory: &str) {
        if self.pending.is_none()
            && !self.workbench.new_map
            && !self.workbench.random_map
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F1))
        {
            self.workbench.help = !self.workbench.help;
        }
        if !ui.ctx().text_edit_focused()
            && !self.editing_blocked()
            && !crate::form_edit::popup_open(ui.ctx())
        {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::N)) {
                self.show_new_map();
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O)) {
                self.pick_map(directory);
            }
            if self.editor.document().is_some()
                && !self.editor.gesture_active()
                && self.editor.tool != Tool::Terrain
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F5))
            {
                self.workbench.playtest = true;
            }
        }
        ui.menu_button(tr!(common.file), |ui| {
            if ui.button(tr!(map.new_map_ctrl_n)).clicked() {
                self.show_new_map();
                ui.close();
            }
            if ui.button(tr!(common.new_random_map)).clicked() {
                self.show_random_map();
                ui.close();
            }
            if ui.button(tr!(map.open_map)).clicked() {
                self.pick_map(directory);
                ui.close();
            }
            for (label, import) in [
                (tr!(common.multiple_maps), false),
                (tr!(map.import_maps_into_current_map), true),
            ] {
                if ui
                    .add_enabled(
                        self.editor.document().is_some()
                            && !self.loading
                            && !self.editor.gesture_active()
                            && !self.editing_blocked(),
                        egui::Button::new(label),
                    )
                    .clicked()
                {
                    self.open_map_management(ui.ctx(), import);
                    ui.close();
                }
            }
            if ui
                .add_enabled(
                    self.editor.document().is_some()
                        && !self.editor.saving
                        && !self.editor.gesture_active()
                        && !self.workbench.mission.has_draft()
                        && !self.workbench.map_settings.open,
                    egui::Button::new(tr!(map.save_ctrl_shift_s)),
                )
                .clicked()
            {
                self.editor.request_save(true);
                ui.close();
            }
            if ui
                .add_enabled(
                    self.can_publish_map(),
                    egui::Button::new(tr!(map.publish_map)),
                )
                .on_hover_text(Self::publish_hint())
                .clicked()
            {
                self.editor.publish_map();
                ui.close();
            }
            if ui
                .add_enabled(
                    self.editor.reload_input().is_some(),
                    egui::Button::new(tr!(map.reload_map)),
                )
                .clicked()
            {
                if let Some(input) = self.editor.reload_input() {
                    self.open_input(self.preview_directory.clone(), input);
                }
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(
                    self.editor.document().is_some()
                        && !self.loading
                        && !self.editor.exporting
                        && !self.editor.gesture_active()
                        && !self.workbench.mission.has_draft()
                        && !self.workbench.map_settings.open,
                    egui::Button::new(tr!(map.export_hd_map_preview_png)),
                )
                .on_hover_text(tr!(map.generate_hd_preview_vera20k_executable))
                .clicked()
            {
                self.editor.export_hd_preview_png();
                ui.close();
            }
            if ui
                .add_enabled(
                    self.scene.is_some() && !self.editor.exporting && !self.loading,
                    egui::Button::new(tr!(map.export_embedded_preview_png)),
                )
                .on_hover_text(tr!(map.exports_loaded_map_embedded_preview))
                .clicked()
            {
                if let Some((_, bytes)) = self.editor.loaded_source() {
                    self.editor.export_preview_png(&bytes);
                }
                ui.close();
            }
            if ui
                .add_enabled(
                    self.scene.is_some(),
                    egui::Button::new(tr!(map.export_original_map_source)),
                )
                .on_hover_text(tr!(map.does_not_include_unsaved_changes))
                .clicked()
            {
                self.export_original();
                ui.close();
            }
        });
        ui.menu_button(tr!(common.settings), |ui| {
            crate::i18n::language_menu(ui);
            ui.separator();
            for (label, tab) in [
                (tr!(map.map_information), 3),
                (
                    tr!(settings.loadout),
                    crate::map_information_ui::loadout::TAB,
                ),
                (tr!(map.map_size_lighting), 0),
                (tr!(map.crate_settings), 2),
                (tr!(map.production_restrictions), 4),
                (tr!(map.room_defaults), 5),
                (tr!(map.locked_room_options), 6),
            ] {
                if ui
                    .add_enabled(
                        self.editor.document().is_some()
                            && !self.loading
                            && !self.editor.gesture_active()
                            && !self.workbench.mission.has_draft()
                            && !self.workbench.map_settings.open,
                        egui::Button::new(label),
                    )
                    .clicked()
                {
                    if self.editor.check_property_draft() {
                        self.workbench.mission.open = false;
                        self.workbench.wasm_mission.open = false;
                        self.workbench.mission.campaign.open = false;
                        self.workbench.map_settings.tab = tab;
                        self.workbench.map_settings.open = true;
                    }
                    ui.close();
                }
            }
            if ui.button(tr!(map.game_assets_map_source)).clicked() {
                self.show_project_settings();
                ui.close();
            }
            if ui.button(tr!(common.playtest_settings)).clicked() {
                self.workbench.playtest = true;
                ui.close();
            }
        });
        if ui
            .add_enabled(
                self.editor.document().is_some()
                    && !self.editor.gesture_active()
                    && !self.workbench.map_settings.open,
                egui::Button::new(tr!(common.mission_editor)),
            )
            .clicked()
        {
            self.workbench.mission.open = true;
            self.workbench.wasm_mission.open = false;
        }
        if ui
            .add_enabled(
                !self.editor.gesture_active()
                    && !self.workbench.mission.has_draft()
                    && !self.workbench.map_settings.open,
                egui::Button::new(tr!(common.extension_system)),
            )
            .clicked()
            && self.editor.check_property_draft()
        {
            self.workbench.mission.open = false;
            self.workbench.mission.campaign.open = false;
            self.workbench.wasm_mission.open = true;
        }
        if !self.editor.recoveries.is_empty()
            && ui
                .button(tr!(map.recover, arg0 = self.editor.recoveries.len()))
                .on_hover_text(tr!(map.recoverable_map_snapshot_found))
                .clicked()
        {
            self.show_project_settings();
        }
        if ui
            .button(tr!(common.help))
            .on_hover_text(tr!(map.instructions_shortcuts_f1))
            .clicked()
        {
            self.workbench.help = true;
        }
    }

    fn can_publish_map(&self) -> bool {
        self.editor.document().is_some()
            && !self.loading
            && !self.editor.saving
            && !self.editor.exporting
            && !self.editor.gesture_active()
            && !self.workbench.mission.has_draft()
            && !self.editing_blocked_except_mission()
    }

    fn publish_hint() -> &'static str {
        tr!(map.package_current_map_additional_assets_zip)
    }

    pub fn action_bar(&mut self, ui: &mut egui::Ui, directory: &str) {
        theme::toolbar_style(ui);
        let toolbar_button_height = 26.;
        ui.spacing_mut().interact_size.y = toolbar_button_height;
        ui.horizontal(|ui| {
            if theme::button_with_height(ui, Icon::Folder, "", 28., toolbar_button_height, false)
                .on_hover_text(tr!(map.open_map_file_ctrl_o))
                .clicked()
            {
                self.pick_map(directory);
            }
            if let Some(scene) = &self.scene {
                ui.add_enabled_ui(
                    !self.workbench.mission.has_draft() && !self.workbench.map_settings.open,
                    |ui| {
                        self.editor
                            .document_actions(ui, scene, toolbar_button_height)
                    },
                )
                .response
                .on_disabled_hover_text(tr!(map.finish_cancel_mission_input_first));
            } else {
                ui.add_enabled_ui(false, |ui| {
                    theme::button_with_height(
                        ui,
                        Icon::Save,
                        "",
                        28.,
                        toolbar_button_height,
                        false,
                    );
                });
            }
            ui.separator();
            let play_width = theme::icon_button_width(ui, tr!(common.playtest), 62.);
            let publish_width = theme::icon_button_width(ui, tr!(common.publish_map), 88.);
            let actions_width = play_width + publish_width + ui.spacing().item_spacing.x;
            ui.add_enabled_ui(!self.editing_blocked(), |ui| {
                ui.set_max_width((ui.available_width() - actions_width).max(0.));
                self.editor.quick_tools(ui, toolbar_button_height)
            });
            theme::right_to_left(ui, |ui| {
                if ui
                    .add_enabled_ui(self.can_publish_map(), |ui| {
                        theme::button_with_height(
                            ui,
                            Icon::Publish,
                            tr!(common.publish_map),
                            publish_width,
                            toolbar_button_height,
                            false,
                        )
                    })
                    .inner
                    .on_hover_text(Self::publish_hint())
                    .clicked()
                {
                    self.editor.publish_map();
                }
                if ui
                    .add_enabled_ui(
                        self.editor.document().is_some() && !self.editor.gesture_active(),
                        |ui| {
                            theme::button_with_height(
                                ui,
                                Icon::Play,
                                tr!(common.playtest),
                                play_width,
                                toolbar_button_height,
                                false,
                            )
                        },
                    )
                    .inner
                    .on_hover_text(tr!(map.configure_ai_game_speed_launch_current))
                    .on_disabled_hover_text(tr!(map.open_map_finish_current_stroke_first))
                    .clicked()
                {
                    self.workbench.playtest = true;
                }
            });
        });
    }

    pub fn document_name(&self, ui: &mut egui::Ui) {
        let target_name = self.editor.target().map(|p| p.display().to_string());
        let name = target_name
            .as_deref()
            .or_else(|| self.scene.as_ref().map(|scene| scene.source.name.as_str()))
            .unwrap_or(tr!(common.no_map_open));
        let filename = Path::new(name)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let caption = if self.editor.dirty() {
            format!("*{filename}")
        } else {
            filename.into_owned()
        };
        ui.add(egui::Label::new(RichText::new(caption).size(12.).color(theme::MUTED)).truncate())
            .on_hover_text(name);
    }

    pub fn toolbox(&mut self, ui: &mut egui::Ui) {
        if self.workbench.management.open {
            egui::ScrollArea::vertical()
                .id_salt("map-layer-workspace")
                .show(ui, |ui| self.workbench.management.panel(ui));
            return;
        }
        if self.editing_blocked() {
            ui.disable();
        }
        egui::ScrollArea::vertical()
            .id_salt((
                "tool-workspace-scroll",
                std::mem::discriminant(&self.editor.tool),
                self.editor.terrain_mode.name(),
            ))
            .show(ui, |ui| self.editor.toolbox(ui, self.scene.as_ref()));
    }
    pub(crate) fn terrain_materials_available(&self) -> bool {
        self.scene.is_some()
            && self.editor.terrain_library_active()
            && !self.workbench.management.open
    }

    pub(crate) fn terrain_materials(&mut self, ui: &mut egui::Ui) {
        let enabled = !self.editing_blocked() && !self.editor.gesture_active();
        if let Some(scene) = self.scene.as_ref() {
            self.editor
                .terrain_library_with_header(ui, scene, enabled, |_| {});
        }
    }

    pub(crate) fn workspace_locked(&self) -> bool {
        self.editor.gesture_active() || self.editor.object_properties_dirty()
    }

    #[cfg(test)]
    pub(crate) fn workspace_has_canvas(&self) -> bool {
        self.workbench.canvas_rect.is_some()
    }

    pub(crate) fn clear_workspace_rects(&mut self) {
        self.workbench.canvas_rect = None;
        self.workbench.pan_region = None;
        // The navigator precedes the canvas in the default layout and needs
        // the previous frame's precise extent, not the whole window size.
        self.workbench.overview_rect = None;
    }

    pub(crate) fn finish_workspace_frame(&mut self) {
        if self.workbench.canvas_rect.is_none() {
            self.workbench.canvas_extent = None;
            if self.editor.gesture_active()
                && let Some(scene) = &self.scene
            {
                self.editor.cancel_active(scene);
            }
            self.workbench.canvas_drag = Default::default();
            self.hover = None;
        }
    }

    pub(crate) fn layout_workspace_active(&self) -> bool {
        self.workbench.map_settings.layout_workspace_active()
    }
    pub(crate) fn layout_toolbar(&mut self, ui: &mut egui::Ui) {
        // Drop pending imports on both refresh success and failure.
        if !self.loading && !self.editor.refresh {
            crate::map_ui_layout::art_import::finish_refresh(ui.ctx());
        }
        self.workbench
            .map_settings
            .show_layout_toolbar(ui, &self.editor);
    }
    pub(crate) fn layout_workspace(&mut self, ui: &mut egui::Ui) {
        let Some(scene) = self.scene.as_ref() else {
            return;
        };
        let ctx = ui.ctx().clone();
        if self
            .workbench
            .map_settings
            .show_layout_workspace(ui, &ctx, &mut self.editor, scene)
        {
            self.workbench.playtest = true;
        }
        if let Some(folder) = self.workbench.map_settings.take_layout_art_resources() {
            // Preserve unsaved resource-setting edits while reflecting the new
            // map-local folder that the import worker already saved to disk.
            if self
                .editor
                .target()
                .is_some_and(|map| std::path::Path::new(&self.workbench.resource_map_loaded) == map)
            {
                for config in [
                    &mut self.workbench.resource_config,
                    &mut self.workbench.resource_config_saved,
                ] {
                    ra2_map_io::ui_image_import::attach_folder(config, &folder);
                }
            }
            self.loader.invalidate_map_resources();
            self.map_resources_refresh = true;
            self.editor.require_structural_refresh();
            self.editor.refresh = true;
        }
    }

    pub(crate) fn layout_components(&mut self, ui: &mut egui::Ui) {
        self.workbench.map_settings.show_layout_components(
            ui,
            self.scene
                .as_ref()
                .map(|scene| scene.mission_resources.as_ref()),
        );
    }
    pub(crate) fn layout_properties(&mut self, ui: &mut egui::Ui) {
        self.workbench.map_settings.show_layout_properties(
            ui,
            self.scene
                .as_ref()
                .map(|scene| scene.mission_resources.as_ref()),
        );
    }
    pub fn inspector(&mut self, ui: &mut egui::Ui) {
        if self.workbench.management.open {
            theme::section(ui, tr!(common.multiple_maps), "");
            ui.label(tr!(map.select_map_left_drag_whole_main));
            return;
        }
        if self.workbench.map_settings.open || self.editor.structural_refresh_pending() {
            ui.disable();
        }
        self.overview(ui);
        let Some(scene) = &self.scene else {
            theme::section(ui, tr!(common.inspector), "");
            ui.add_space(16.);
            ui.label(RichText::new(tr!(map.nothing_selected)).color(theme::MUTED));
            ui.small(tr!(map.open_map_navigate_inspect_cells_edit));
            return;
        };
        theme::section(ui, tr!(map.selection), "");
        if self.editor.selected.is_some() {
            self.editor.selection_properties(ui, scene);
        } else if let Some(cell) = self.selected.and_then(|i| scene.cells.get(i)) {
            let value = self
                .editor
                .document()
                .map(|doc| ra2_map_scene::terrain_tools::value(doc, scene, [cell.rx, cell.ry]));
            theme::field(
                ui,
                tr!(map.cell_coordinates),
                format!("{}, {}", cell.rx, cell.ry),
            );
            theme::field(
                ui,
                tr!(map.terrain_subtile),
                value.map_or_else(
                    || format!("{} : {}", cell.tile_id, cell.sub_tile),
                    |v| {
                        format!(
                            "{} : {}",
                            scene
                                .palette
                                .raw_ids
                                .get(&v.tile)
                                .copied()
                                .map_or(v.tile, i32::from),
                            v.sub
                        )
                    },
                ),
            );
            theme::field(
                ui,
                tr!(common.height),
                value.map_or(cell.z, |v| v.level) as i8,
            );
            theme::badge(
                ui,
                if scene.is_playable(cell) {
                    tr!(map.inside_playable_area)
                } else {
                    tr!(map.border_fill_area)
                },
                theme::BLUE,
            );
        } else {
            ui.label(
                RichText::new(tr!(map.select_cell_object_canvas))
                    .color(theme::MUTED)
                    .size(12.),
            );
        }
        ui.separator();
        theme::section(ui, tr!(map.visible_layers), "");
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 1.;
            ui.spacing_mut().interact_size.y = 23.;
            theme::layer_visibility(ui, &mut self.editor.map_boundaries, tr!(map.map_boundaries))
                .on_hover_text(tr!(map.red_full_map_bounds_size_blue));
            if self.editor.framework {
                ui.small(tr!(map.framework_2d_terrain_views_mutually));
            }
            if self.editor.flat_view {
                theme::layer_visibility(
                    ui,
                    &mut self.workbench.flat_view.heights,
                    tr!(map.value_2d_height_numbers),
                );
                theme::layer_visibility(
                    ui,
                    &mut self.workbench.flat_view.templates,
                    tr!(map.value_2d_template_boundaries_ids),
                );
                ui.small(tr!(map.gold_lines_height_changes_blue_lines));
            } else {
                for (index, label) in [
                    (0, tr!(map.ore_overlays)),
                    (1, tr!(map.object_previews_markers)),
                    (2, tr!(map.waypoints_player_starts)),
                ] {
                    theme::layer_visibility(ui, &mut self.editor.layers[index], label);
                }
                theme::layer_visibility(
                    ui,
                    &mut self.editor.task_labels,
                    tr!(map.mission_tags_cell_triggers),
                );
                theme::layer_visibility(
                    ui,
                    &mut self.editor.base_nodes_visible,
                    tr!(map.base_nodes_build_order),
                );
            }
            theme::layer_visibility(ui, &mut self.editor.tunnels_visible, tr!(map.tunnel_paths));
            if !self.editor.flat_view {
                ui.separator();
                ui.checkbox(&mut self.editor.remap, tr!(map.house_colors));
                ui.checkbox(&mut self.editor.lighting, tr!(map.base_map_lighting));
            }
        });
        ui.separator();
        egui::CollapsingHeader::new(tr!(common.map_information))
            .id_salt("workbench-map-information")
            .default_open(true)
            .show(ui, |ui| {
                let header = &scene.source.header;
                theme::field(ui, tr!(common.theater), theater_label(&header.theater));
                theme::field(
                    ui,
                    tr!(map.map_size),
                    format!("{} × {}", header.width, header.height),
                );
                theme::field(
                    ui,
                    tr!(map.playable_size),
                    format!("{} × {}", header.local_width, header.local_height),
                );
                theme::field(ui, tr!(map.terrain_cells), scene.cells.len());
                ui.add(
                    egui::Label::new(
                        RichText::new(&scene.source.title)
                            .size(11.)
                            .color(theme::MUTED),
                    )
                    .wrap(),
                );
            });
        let issues: Vec<_> = scene
            .diagnostics
            .iter()
            .filter(|d| d.code != "EDITOR_PREVIEW")
            .collect();
        egui::CollapsingHeader::new(tr!(map.map_diagnostics, arg0 = issues.len()))
            .id_salt("workbench-map-diagnostics")
            .show(ui, |ui| {
                if issues.is_empty() {
                    ui.label(
                        RichText::new(tr!(map.no_asset_map_format_errors_found))
                            .size(11.)
                            .color(theme::GREEN),
                    );
                }
                for diagnostic in issues {
                    if ui
                        .small_button(format!(
                            "{}{}",
                            diagnostic.code,
                            diagnostic
                                .cell
                                .map(|c| format!("  {}, {}", c[0], c[1]))
                                .unwrap_or_default()
                        ))
                        .clicked()
                        && let Some(at) = diagnostic.cell
                        && let Some((index, c)) = scene
                            .cells
                            .iter()
                            .enumerate()
                            .find(|(_, c)| [c.rx, c.ry] == at)
                    {
                        self.selected = Some(index);
                        self.center = egui::pos2(c.screen_x + 30., c.screen_y + 15.);
                        self.zoom = 1. / ui.ctx().pixels_per_point();
                        self.fit = false;
                    }
                    ui.small(&diagnostic.message);
                }
                ui.add_space(6.);
                ui.small(tr!(map.static_scenes_use_shared_pixel_depth));
            });
    }
    fn overview(&mut self, ui: &mut egui::Ui) {
        let Some(scene) = &self.scene else { return };
        theme::section(ui, tr!(common.navigator), "");
        if let Err(error) = self
            .workbench
            .update_overview(ui.ctx(), scene, &self.editor)
        {
            ui.small(error.to_string());
            return;
        }
        let bounds = self.workbench.overview_bounds.unwrap_or(scene.bounds);
        let width = ui.available_width();
        let (frame, _) = ui.allocate_exact_size(
            egui::vec2(
                width,
                (width * 112. / 192.).min(if ui.ctx().content_rect().height() < 700. {
                    105.
                } else {
                    145.
                }),
            ),
            egui::Sense::hover(),
        );
        // Letterbox rectangular maps instead of stretching their geography.
        let scale = (frame.width() / bounds.width()).min(frame.height() / bounds.height());
        let rect = egui::Rect::from_center_size(frame.center(), bounds.size() * scale);
        self.workbench.overview_rect = Some(rect);
        let response = ui.interact(
            rect,
            ui.scope_id().with("map-navigator"),
            egui::Sense::click_and_drag(),
        );
        ui.painter().rect_filled(frame, 0, theme::BACKGROUND);
        if (response.clicked() || response.dragged())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let position = navigator_point(bounds, rect, pointer);
            self.center = if self.editor.flat_view {
                position
            } else {
                ra2_map_scene::radar::canvas_position(scene, self.editor.document(), position)
            };
            self.fit = false;
        }
        let p = ui.painter().with_clip_rect(rect);
        p.image(
            self.workbench.overview.as_ref().unwrap().id(),
            rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            egui::Color32::WHITE,
        );
        let project = |pos: egui::Pos2| {
            rect.min
                + egui::vec2(
                    (pos.x - bounds.left()) / bounds.width() * rect.width(),
                    (pos.y - bounds.top()) / bounds.height() * rect.height(),
                )
        };
        let screen = ui.ctx().content_rect();
        // The precise canvas extent is retained from its last layout pass.
        let extent = self.workbench.canvas_extent.unwrap_or(screen.size());
        let radar_center = if self.editor.flat_view {
            self.center
        } else {
            ra2_map_scene::radar::radar_position(scene, self.center)
        };
        let world = egui::Rect::from_center_size(radar_center, extent / self.zoom);
        let visible = egui::Rect::from_min_max(project(world.min), project(world.max))
            .intersect(rect.shrink(1.));
        if visible.is_positive() {
            p.rect_filled(visible, 0, theme::ACCENT.gamma_multiply(0.10));
            p.rect_stroke(
                visible,
                0,
                egui::Stroke::new(1., theme::ACCENT),
                egui::StrokeKind::Inside,
            );
        }
        response.on_hover_text(tr!(map.click_drag_navigate_map));
        ui.separator();
    }
    pub fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().interact_size.y = 20.;
        ui.horizontal(|ui| {
            let (color, text) = if self.loading {
                (theme::ACCENT, self.stage_label())
            } else if self.editor.saving {
                (theme::ACCENT, tr!(map.saving))
            } else if self.error.is_some() {
                (egui::Color32::LIGHT_RED, tr!(common.loading_failed))
            } else if self.workbench.mission.has_draft() {
                (theme::WARNING, tr!(map.finish_mission_input))
            } else if self.workbench.map_settings.dirty() {
                (theme::WARNING, tr!(map.unapplied_map_settings))
            } else if self.editor.object_properties_dirty() {
                (theme::WARNING, tr!(map.finish_property_input))
            } else if self.editor.dirty() {
                (theme::WARNING, tr!(map.unsaved_changes))
            } else if self.scene.is_some() {
                (theme::MUTED, tr!(common.saved))
            } else {
                (theme::MUTED, tr!(map.ready))
            };

            ui.label(RichText::new(text).size(11.).color(color));
            if let Some(cell) = self.hover.and_then(|i| self.scene.as_ref()?.cells.get(i)) {
                ui.separator();
                ui.monospace(format!(
                    "X {:03}   Y {:03}   Z {}",
                    cell.rx, cell.ry, cell.z as i8
                ));
            }
            ui.separator();
            if self.scene.is_some() {
                ui.label(
                    RichText::new(format!(
                        "{} {}",
                        self.editor.tool.name(),
                        self.editor.tool.shortcut()
                    ))
                    .size(11.)
                    .color(theme::BLUE),
                )
                .on_hover_text(self.editor.tool.hint());
            }
            if ui
                .small_button("F1")
                .on_hover_text(tr!(common.controls_help))
                .clicked()
            {
                self.workbench.help = true;
            }
            let status = self
                .error
                .as_deref()
                .unwrap_or(if !self.editor.status.is_empty() {
                    &self.editor.status
                } else {
                    &self.status
                });
            let message = if status.is_empty() {
                if self.scene.is_none() {
                    return;
                }
                self.editor.tool.hint()
            } else {
                status
            };
            ui.add(
                egui::Label::new(RichText::new(message).size(11.).color(theme::MUTED)).truncate(),
            )
            .on_hover_text(message);
        });
    }
    pub(super) fn pick_map(&mut self, directory: &str) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(tr!(common.yr_map), &["map", "mpr", "yrm", "mmx", "yro"])
            .pick_file()
        {
            self.open(PathBuf::from(directory.trim()), path.display().to_string());
        }
    }
    fn export_original(&mut self) {
        if let Some((_, bytes)) = self.editor.loaded_source()
            && let Some(path) = rfd::FileDialog::new()
                .set_file_name("map-original.map")
                .save_file()
        {
            self.status = match ra2_map_io::prepared_export::PreparedExport::prepare(
                &bytes,
                ra2_map_io::prepared_export::ExportKind::LoadedOriginal,
                path.clone(),
                false,
            )
            .and_then(|prepared| prepared.apply())
            {
                Ok(_) => tr!(map.original_source_exported, arg0 = path.display()),
                Err(e) => tr!(common.export_failed, error = format!("{:#}", e)),
            };
        }
    }
    fn map_resource_settings(&mut self, ui: &mut egui::Ui, directory: &str) {
        use ra2_map_assets::map_resources::MapResources;

        let workbench = &mut self.workbench;
        ui.add(
            egui::TextEdit::singleline(&mut workbench.resource_map)
                .desired_width(f32::INFINITY)
                .hint_text(tr!(map.example_xmp03t4_map_local_file_path)),
        );
        let mut browse_map = false;
        let mut load_map = false;
        ui.horizontal(|ui| {
            browse_map = ui.button(tr!(map.browse_maps)).clicked();
            load_map = ui
                .add_enabled(
                    !workbench.resource_map.trim().is_empty() && !directory.trim().is_empty(),
                    theme::primary(tr!(map.load_map)),
                )
                .clicked();
        });
        if browse_map
            && let Some(path) = rfd::FileDialog::new()
                .add_filter(tr!(common.yr_map), &["map", "mpr", "yrm", "mmx", "yro"])
                .pick_file()
        {
            workbench.resource_map = path.display().to_string();
        }
        let name = workbench.resource_map.trim().to_owned();
        let map = std::path::Path::new(&name);
        let local_map = map.is_file();
        let mut refresh = false;
        if workbench.resource_map_loaded != name {
            workbench.resource_map_loaded = name.clone();
            workbench.resource_config = Default::default();
            workbench.resource_config_saved = Default::default();
            workbench.resource_error.clear();
            if local_map {
                match MapResources::read(map) {
                    Ok(Some(resources)) => workbench.resource_config = resources,
                    Ok(None) => {}
                    Err(error) => workbench.resource_error = format!("{error:#}"),
                }
                workbench.resource_config_saved = workbench.resource_config.clone();
            }
        }
        theme::section(ui, tr!(map.additional_map_assets), "");
        if local_map {
            if let Err(error) = crate::resource_settings::show(
                ui,
                &mut workbench.resource_config,
                &mut workbench.resource_error,
            ) {
                workbench.resource_error = format!("{error:#}");
            }
            ui.horizontal_wrapped(|ui| {
                let dirty = workbench.resource_config != workbench.resource_config_saved;
                if ui.button(tr!(map.save_resources_refresh)).clicked() {
                    let result = ra2_map_io::prepared_resources::PreparedResourceConfig::prepare(
                        map,
                        std::path::Path::new(directory.trim()),
                        workbench.resource_config.clone(),
                    )
                    .and_then(|prepared| prepared.apply())
                    .map(|_| ());
                    match result {
                        Ok(()) => {
                            workbench.resource_error.clear();
                            workbench.resource_config_saved = workbench.resource_config.clone();
                            self.status = tr!(map.map_asset_path_saved).into();
                            refresh = map == std::path::Path::new(&self.name);
                        }
                        Err(error) => workbench.resource_error = format!("{error:#}"),
                    }
                }
                if dirty {
                    ui.strong(tr!(map.asset_changes_not_saved));
                }
            });
            if !workbench.resource_error.is_empty() {
                ui.label(&workbench.resource_error);
            }
        } else {
            ui.small(tr!(map.additional_assets_stored_assets_json_file));
        }
        if refresh {
            let directory = PathBuf::from(directory.trim());
            if self.editor.document().is_some() {
                self.refresh_map_resources(directory);
            } else if !directory.as_os_str().is_empty() {
                self.open(directory, name.clone());
            }
        }
        if load_map {
            self.open(PathBuf::from(directory.trim()), name);
        }
    }
    pub fn settings_windows(
        &mut self,
        ctx: &egui::Context,
        directory: &mut String,
        _frame: &eframe::Frame,
    ) {
        self.settings_dialogs(ctx, directory);
    }
    pub(super) fn settings_dialogs(&mut self, ctx: &egui::Context, directory: &mut String) {
        self.random_map_window(ctx, directory);
        if let Some(scene) = &self.scene {
            self.editor.finish_property_edit(ctx, scene);
            let scene_pending = self.loading || self.editor.refresh || self.error.is_some();
            self.workbench
                .map_settings
                .show(ctx, &mut self.editor, scene, scene_pending);
        }
        if self.pending.is_none()
            && !self.workbench.new_map
            && !self.workbench.random_map
            && !crate::form_edit::popup_open(ctx)
            && (self.workbench.help
                || self.workbench.playtest
                || self.workbench.settings
                || self.workbench.wasm_mission.open
                || self.workbench.mission.open && !self.workbench.mission.picking())
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            if self.workbench.help {
                self.workbench.help = false;
            } else if self.workbench.playtest {
                self.workbench.playtest = false;
            } else if self.workbench.settings {
                self.workbench.settings = false;
            } else if self.workbench.wasm_mission.open {
                self.workbench.wasm_mission.open = false;
            } else {
                self.workbench.mission.open = false;
            }
        }
        if self.workbench.help {
            theme::window(
                ctx,
                tr!(map.instructions_shortcuts),
                "interaction-help",
                egui::vec2(570., 540.),
            )
            .open(&mut self.workbench.help)
            .vscroll(true)
            .show(ctx, |ui| {
                crate::help::show(ui);
            });
        }
        if self.workbench.new_map {
            let mut create = false;
            let mut cancel = false;
            let modal = theme::modal(ctx, "new-map", |ui| {
                ui.set_width(440.0_f32.min(ctx.content_rect().width() - 64.));
                ui.set_max_height((ctx.content_rect().height() - 64.).max(120.));
                ui.heading(tr!(map.new_map));
                ui.separator();
                let mut valid = false;
                egui::ScrollArea::vertical()
                    .id_salt("new-map-form")
                    .max_height((ctx.content_rect().height() - 185.).max(120.))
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
                        ui.label(tr!(common.map_name));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.workbench.new_options.title)
                                .desired_width(f32::INFINITY),
                        )
                        .accessible_name(tr!(common.map_name));
                        let options = &mut self.workbench.new_options;
                        ui.label(tr!(common.author_optional));
                        ui.add(
                            egui::TextEdit::singleline(&mut options.author)
                                .desired_width(f32::INFINITY),
                        )
                        .accessible_name(tr!(common.author));
                        egui::Grid::new("new-map-fields")
                            .num_columns(2)
                            .spacing([20., 8.])
                            .show(ui, |ui| {
                                ui.label(tr!(map.theater));
                                egui::ComboBox::from_id_salt("new-map-theater")
                                    .width(210.)
                                    .selected_text(
                                        crate::new_map::THEATERS
                                            .iter()
                                            .find(|(id, _)| *id == options.theater)
                                            .map_or(options.theater.clone(), |(id, label)| {
                                                format!("{} / {id}", crate::i18n::text(label))
                                            }),
                                    )
                                    .show_ui(ui, |ui| {
                                        for (id, label) in crate::new_map::THEATERS {
                                            ui.selectable_value(
                                                &mut options.theater,
                                                id.into(),
                                                format!("{} / {id}", crate::i18n::text(label)),
                                            );
                                        }
                                    });
                                ui.end_row();
                                ui.label(tr!(map.map_width));
                                crate::form_edit::number(
                                    ui,
                                    egui::DragValue::new(&mut options.width)
                                        .range(MIN_MAP_DIMENSION..=MAX_MAP_DIMENSION)
                                        .suffix(tr!(map.cells)),
                                    tr!(map.map_width),
                                );
                                ui.end_row();
                                ui.label(tr!(map.map_height));
                                crate::form_edit::number(
                                    ui,
                                    egui::DragValue::new(&mut options.height)
                                        .range(MIN_MAP_DIMENSION..=MAX_MAP_DIMENSION)
                                        .suffix(tr!(map.cells)),
                                    tr!(map.map_height),
                                );
                                ui.end_row();
                                ui.label(tr!(map.initial_ground_height));
                                crate::form_edit::number(
                                    ui,
                                    egui::DragValue::new(&mut options.level)
                                        .range(0..=127)
                                        .suffix(tr!(map.levels)),
                                    tr!(map.initial_ground_height),
                                );
                                ui.end_row();
                                ui.label(tr!(common.player_starts));
                                crate::form_edit::number(
                                    ui,
                                    egui::DragValue::new(&mut options.players)
                                        .range(2..=MAX_PLAYERS)
                                        .suffix(tr!(map.players)),
                                    tr!(common.player_starts),
                                );
                                ui.end_row();
                            });
                        ui.small(tr!(
                            map.width_height_max_map_span_e,
                            max_map_span = MAX_MAP_SPAN,
                            arg0 = MAX_MAP_SPAN / 2,
                            arg1 = MAX_MAP_SPAN / 2,
                            max_map_dimension = MAX_MAP_DIMENSION,
                            min_map_dimension = MIN_MAP_DIMENSION
                        ));
                        theme::field(
                            ui,
                            tr!(map.playable_area),
                            tr!(
                                map.cell_dimensions,
                                arg0 = options.width.saturating_sub(4),
                                arg1 = options.height.saturating_sub(10)
                            ),
                        );
                        ui.small(tr!(map.dimensions_include_borders_starts_no));
                        let result = options.validate();
                        valid = result.is_ok() && !directory.trim().is_empty();
                        if let Err(e) = result {
                            ui.colored_label(theme::WARNING, e.to_string());
                        }
                        if directory.trim().is_empty() {
                            ui.colored_label(
                                theme::WARNING,
                                tr!(map.choose_game_asset_directory_first),
                            );
                        }
                    });
                ui.separator();
                theme::right_to_left(ui, |ui| {
                    create = ui
                        .add_enabled(valid, theme::primary(tr!(map.create_map)))
                        .clicked();
                    cancel = ui.button(tr!(common.cancel)).clicked();
                });
            });
            if create {
                let options = self.workbench.new_options.clone();
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter(tr!(common.yr_map), &["yrm", "map"])
                    .set_file_name(suggested_map_file_name(&options.title))
                    .save_file()
                {
                    self.workbench.new_map = false;
                    self.create_at(PathBuf::from(directory.trim()), options, path);
                }
            } else if cancel || modal.should_close() {
                self.workbench.new_map = false;
            }
        }
        if self.workbench.settings {
            let mut open = true;
            theme::window(
                ctx,
                tr!(map.assets_map_source),
                "project-settings",
                egui::vec2(820., 660.),
            )
            .open(&mut open)
            .min_size(egui::vec2(640., 420.).min(
                (ctx.content_rect().size() - egui::vec2(50., 78.)).max(egui::vec2(240., 160.)),
            ))
            .vscroll(true)
            .show(ctx, |ui| {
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
                if ui
                    .add_enabled(
                        !self.name.trim().is_empty() && !directory.trim().is_empty(),
                        egui::Button::new(tr!(map.apply_reload)),
                    )
                    .clicked()
                {
                    self.open(PathBuf::from(directory.trim()), self.name.clone());
                }
                egui::CollapsingHeader::new(tr!(map.game_resource_maintenance))
                    .id_salt("game-resource-maintenance")
                    .show(ui, |ui| {
                        if let Some(scene) = &self.scene {
                            ui.label(tr!(map.data_schema_version, arg0 = scene.revision.schema));
                            ui.label(tr!(
                                map.asset_version_files,
                                arg0 = scene.revision.resources,
                                arg1 = scene.revision.files
                            ));
                        }
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(
                                    !self.loading && self.editor.document().is_some(),
                                    egui::Button::new(tr!(map.refresh_assets_keep_map)),
                                )
                                .clicked()
                            {
                                self.refresh_resources(PathBuf::from(directory.trim()));
                            }
                            if ui.button(tr!(map.load_mod_profile)).clicked()
                                && let Some(path) = rfd::FileDialog::new()
                                    .add_filter(tr!(map.mod_profile), &["json"])
                                    .pick_file()
                            {
                                match ra2_map_assets::profile::Profile::read(&path) {
                                    Ok(p) => {
                                        *directory = p.game_dir.display().to_string();
                                        self.apply_profile_preferences(&p);
                                        self.refresh_resources(p.game_dir);
                                    }
                                    Err(e) => self.status = format!("{e:#}"),
                                }
                            }
                        });
                        ui.small(tr!(map.refresh_rereads_archives_types_mission));
                    });
                ui.separator();
                theme::section(ui, tr!(map.map_path_archive_entry), "");
                self.map_resource_settings(ui, directory);
                if !self.editor.recoveries.is_empty() {
                    ui.separator();
                    theme::section(ui, tr!(map.recover_unsaved_map), "");
                    let mut restore = None;
                    let mut discard = None;
                    for (index, entry) in self.editor.recoveries.iter().enumerate() {
                        ui.add(egui::Label::new(&entry.meta.name).truncate())
                            .on_hover_text(&entry.meta.name);
                        ui.horizontal(|ui| {
                            if ui.button(tr!(common.reset)).clicked() {
                                restore = Some(entry.path.clone());
                            }
                            if ui.button(tr!(map.discard_snapshot)).clicked() {
                                discard = Some((index, entry.path.clone()));
                            }
                        });
                    }
                    if let Some(path) = restore.filter(|_| {
                        self.workbench.map_settings.allow_leave()
                            && self.workbench.mission.allow_leave()
                            && self.editor.check_property_draft()
                    }) {
                        if self.editor.dirty() || self.editor.saving {
                            self.pending = Some(Leave::Restore(path));
                            self.leave_after_save = false;
                        } else {
                            let _ = self.editor.io.send(crate::editor_io::Job::Restore(path));
                        }
                    }
                    if let Some((index, path)) = discard {
                        let _ = self.editor.io.send(crate::editor_io::Job::Discard(path));
                        self.editor.recoveries.remove(index);
                    }
                }
            });
            self.workbench.settings = open;
        }
        if self.workbench.playtest {
            theme::window(
                ctx,
                tr!(map.vera20k_playtest_settings),
                "playtest-settings",
                egui::vec2(520., 600.),
            )
            .open(&mut self.workbench.playtest)
            .resizable(true)
            .show(ctx, |ui| {
                let draft =
                    self.workbench.mission.has_draft() || self.workbench.map_settings.dirty();
                if draft {
                    ui.colored_label(
                        theme::WARNING,
                        tr!(map.finish_cancel_mission_input_apply_edits),
                    );
                }
                ui.add_enabled_ui(!draft, |ui| self.editor.playtest_controls(ui));
            });
        }
        self.workbench
            .wasm_mission
            .show(ctx, &mut self.editor, self.scene.as_ref());
        if let Some(scene) = &self.scene {
            let cell = self
                .selected
                .and_then(|i| scene.cells.get(i))
                .map(|c| [c.rx, c.ry]);
            if let Some(at) =
                self.workbench
                    .mission
                    .show(ctx, &mut self.editor, scene, cell, &self.directory)
            {
                let level = self
                    .editor
                    .document()
                    .and_then(|d| d.terrain(at))
                    .map_or(0, |v| v.level);
                let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], level);
                self.center = egui::pos2(x + 30., y + 15.);
                self.fit = false;
            }
        }
    }
}

#[cfg(test)]
mod tests;
