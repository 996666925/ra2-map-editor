use super::super::analysis::Layer;
use super::{Canvas, Editor, Tool, Workbench, presentation};
use crate::{i18n::tr, ui_theme as theme};
use eframe::egui;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Isometric,
    Framework,
    Flat,
    Sketch,
}

impl Mode {
    fn current(editor: &Editor, workbench: &Workbench) -> Self {
        if editor.sketch.active && !workbench.management.open && !workbench.mission.open {
            Self::Sketch
        } else if editor.framework {
            Self::Framework
        } else if editor.flat_view {
            Self::Flat
        } else {
            Self::Isometric
        }
    }

    fn toggle(&mut self, target: Self) {
        *self = if *self == target {
            Self::Isometric
        } else {
            target
        };
    }

    pub(super) fn shortcuts(&mut self, ctx: &egui::Context) {
        ctx.input_mut(|input| {
            if input.consume_key(egui::Modifiers::COMMAND, egui::Key::F) {
                self.toggle(Self::Framework);
            }
            if input.consume_key(egui::Modifiers::NONE, egui::Key::F2) {
                self.toggle(Self::Flat);
            }
        });
    }

    pub(super) fn apply(self, ctx: &egui::Context, canvas: &mut Canvas<'_>) {
        if self == Self::Flat && !canvas.flat_supported() {
            canvas.editor.activate_tool(Tool::Terrain);
        }
        let editor = &mut *canvas.editor;
        let sketch = self == Self::Sketch;
        if editor.flat_view != (self == Self::Flat || sketch) {
            // A held pointer now projects onto a different cell.
            canvas.workbench.analysis.cancel_drag();
        }
        if sketch != editor.sketch.active {
            editor.sketch.active = sketch;
            editor.sketch.cancel();
            ctx.request_repaint();
        }
        // Sketch shares the flat projection but keeps the underlying edit tool.
        presentation::set_mode(
            editor,
            canvas.scene,
            canvas.center,
            self == Self::Flat || sketch,
            self == Self::Framework,
        );
    }
}

enum OpenWorkspace {
    Management,
    Layout,
}

impl Canvas<'_> {
    pub(super) fn controls(
        &mut self,
        ui: &mut egui::Ui,
        name: &str,
        status: &mut String,
    ) -> Option<Mode> {
        if self.editing && !self.analysis_shortcuts(ui.ctx()) {
            self.editor.shortcuts(ui.ctx(), self.scene);
        }
        let current = Mode::current(self.editor, self.workbench);
        let mut mode = current;
        match self.toolbar(ui, &mut mode) {
            Some(OpenWorkspace::Management) => {
                if let Some(doc) = self.editor.document()
                    && let Err(error) = self.workbench.management.prepare(doc, name.to_owned())
                {
                    *status = format!("{error:#}");
                }
            }
            Some(OpenWorkspace::Layout) => {
                if self.editor.check_property_draft()
                    && let Some(doc) = self.editor.document()
                {
                    self.workbench.map_settings.enter_layout_workspace(doc);
                }
            }
            None => {}
        }
        if self.scene.images.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(tr!(workspace.no_terrain_preview_available_check));
            });
            return None;
        }
        // Measurement can temporarily use flat view with an isometric tool.
        // Both the toolbar and F9 can end it before we apply the projection.
        let leave_flat = current == Mode::Flat && mode == Mode::Flat && !self.flat_supported();
        if leave_flat || (self.workbench.management.presenting_layers() && mode != Mode::Sketch) {
            mode = Mode::Isometric;
        }
        Some(mode)
    }

    fn flat_supported(&self) -> bool {
        (self.editor.tool.available_in_flat() || self.workbench.analysis.picking)
            && self.workbench.allows_flat_view()
    }

    fn analysis_enabled(&self) -> bool {
        self.editing
            && self.loading_stage.is_none()
            && !self.editor.gesture_active()
            && !self.editor.object_properties_dirty()
            && self.editor.document().is_some()
            && !self.editor.sketch.active
            && self.workbench.allows_flat_view()
    }

    fn analysis_shortcuts(&mut self, ctx: &egui::Context) -> bool {
        use crate::editing::interaction::{TERRAIN_KEYS, TOOL_KEYS};
        use egui::{Key, Modifiers};
        if ctx.text_edit_focused() || crate::form_edit::popup_open(ctx) {
            return self.workbench.analysis.picking;
        }
        let enabled = self.analysis_enabled();
        let a = &mut self.workbench.analysis;
        if enabled && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F8)) {
            a.toggle_layer();
            ctx.request_repaint();
            return true;
        }
        if enabled && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F9)) {
            a.toggle_measure();
            ctx.request_repaint();
            return true;
        }
        if !a.picking {
            return false;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            a.back();
            ctx.request_repaint();
            return true;
        }
        if ctx.input(|i| {
            i.modifiers.is_none()
                && (TOOL_KEYS.iter().any(|(k, _, _)| i.key_pressed(*k))
                    || TERRAIN_KEYS.iter().any(|(k, _, _)| i.key_pressed(*k))
                    || self.editor.tool == Tool::Terrain && i.key_pressed(Key::F5))
        }) {
            a.keep();
            return false;
        }
        let (undo, redo) = ctx.input(|i| {
            (
                i.modifiers.command && !i.modifiers.shift && i.key_pressed(Key::Z),
                i.modifiers.command
                    && (i.key_pressed(Key::Y) || i.modifiers.shift && i.key_pressed(Key::Z)),
            )
        });
        if undo || redo {
            self.editor.history(redo, self.scene);
        }
        true
    }

    fn analysis_buttons(&mut self, ui: &mut egui::Ui, mode: Mode) {
        ui.separator();
        ui.add_enabled_ui(self.analysis_enabled() && mode != Mode::Sketch, |ui| {
            let a = &mut self.workbench.analysis;
            if ui
                .selectable_label(a.layer != Layer::Off, tr!(analysis.passability))
                .on_hover_text(tr!(analysis.mask_hint))
                .clicked()
            {
                a.toggle_layer();
                ui.ctx().request_repaint();
            }
            if ui
                .selectable_label(a.measuring(), tr!(analysis.measure))
                .on_hover_text(format!("F9 · {}", a.measure_action()))
                .clicked()
            {
                a.toggle_measure();
                ui.ctx().request_repaint();
            }
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, mode: &mut Mode) -> Option<OpenWorkspace> {
        let mut action = None;
        egui::Frame::new()
            .fill(theme::PANEL)
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(ui, |ui| {
                theme::toolbar_style(ui);
                let toolbar_width = ui.available_width();
                // Keep the horizontal scrollbar below the mode buttons when
                // docking leaves only a narrow strip for the canvas.
                ui.spacing_mut().scroll.floating = false;
                ui.spacing_mut().scroll.bar_width = 6.;
                egui::ScrollArea::horizontal()
                    .id_salt("map-canvas-header-scroll")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_width(toolbar_width);
                        ui.horizontal(|ui| {
                            if self.workbench.management.open {
                                self.workbench.management.toolbar(ui);
                            } else {
                                action = self.mode_buttons(ui, mode);
                                self.analysis_buttons(ui, *mode);
                            }
                            self.map_title(ui);
                            self.zoom_controls(ui);
                        });
                    });
            });
        action
    }

    fn mode_buttons(&self, ui: &mut egui::Ui, mode: &mut Mode) -> Option<OpenWorkspace> {
        let editor = &*self.editor;
        let enabled = self.editing && !editor.gesture_active();
        let ready = self.loading_stage.is_none();
        let mut action = None;
        if ui
            .add_enabled(
                enabled && ready && *mode != Mode::Sketch,
                theme::tab(tr!(common.multiple_maps), false),
            )
            .clicked()
        {
            action = Some(OpenWorkspace::Management);
        }
        ui.separator();
        ui.add_enabled_ui(enabled, |ui| {
            if ui
                .selectable_label(*mode == Mode::Framework, tr!(workspace.framework))
                .on_hover_text(tr!(workspace.ctrl_f_framework_view_simplifies_cliffs))
                .clicked()
            {
                mode.toggle(Mode::Framework);
            }
            if ui
                .selectable_label(*mode == Mode::Flat, tr!(workspace.value_2d_terrain))
                .on_hover_text(tr!(workspace.f2_flatten_terrain_align_cliffs_disables))
                .clicked()
            {
                mode.toggle(Mode::Flat);
            }
            if ui
                .add_enabled(
                    ready && editor.document().is_some() && !editor.object_properties_dirty(),
                    theme::tab(tr!(terrain.sketch_mode), *mode == Mode::Sketch),
                )
                .on_hover_text(tr!(terrain.sketch_hint))
                .clicked()
            {
                mode.toggle(Mode::Sketch);
            }
            if ui
                .add_enabled(
                    ready && *mode != Mode::Sketch,
                    theme::tab(tr!(workspace.map_interface), false),
                )
                .on_hover_text(tr!(workspace.edit_map_game_interface_components))
                .clicked()
            {
                action = Some(OpenWorkspace::Layout);
            }
        });
        action
    }

    fn map_title(&self, ui: &mut egui::Ui) {
        if ui.available_width() > 240. {
            ui.add_sized(
                [ui.available_width() - 195., 20.],
                egui::Label::new(
                    egui::RichText::new(if self.scene.source.title.is_empty() {
                        tr!(workspace.map_view)
                    } else {
                        &self.scene.source.title
                    })
                    .size(12.)
                    .color(theme::MUTED),
                )
                .truncate(),
            );
        }
    }

    fn zoom_controls(&mut self, ui: &mut egui::Ui) {
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width().max(160.), ui.spacing().interact_size.y),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if ui.button(tr!(workspace.fit_map)).clicked() {
                    *self.fit = true;
                }
                if ui.button("1:1").clicked() {
                    *self.zoom = 1. / ui.ctx().pixels_per_point();
                    *self.fit = false;
                }
                ui.label(
                    egui::RichText::new(format!(
                        "{:.0}%",
                        *self.zoom * ui.ctx().pixels_per_point() * 100.
                    ))
                    .monospace()
                    .size(12.)
                    .color(theme::ACCENT),
                );
                if let Some(stage) = self.loading_stage
                    && !self.workbench.management.open
                {
                    ui.spinner().on_hover_text(stage);
                    if ui.available_width() > 180. {
                        ui.label(stage);
                    }
                }
            },
        );
    }
}
