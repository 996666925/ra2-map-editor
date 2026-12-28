//! The selected row belongs to a specific span even where two projections overlap.
use super::*;
use crate::i18n::tr;
use ra2_map_document::bridge_layers::{Condition, Layers, Span};

#[derive(Default)]
pub(super) struct Selection {
    document: Option<(u64, u64)>,
    id: u32,
    row: u16,
    layers: Option<Result<Layers, String>>,
    huts: BTreeSet<Cell>,
}

enum Action {
    State(Condition),
    Bind(Cell, bool),
    Unbind(Cell),
    Remove,
}

impl Selection {
    pub(super) fn row(&self, doc: &MapDocument) -> Option<(Span, u16)> {
        if self.document != Some((doc.id, doc.edit_revision())) {
            return None;
        }
        let span = *self.layers.as_ref()?.as_ref().ok()?.spans.get(&self.id)?;
        Some((span, self.row.min(span.last())))
    }

    fn options(
        &mut self,
        ui: &mut egui::Ui,
        doc: &MapDocument,
        scene: &MapScene,
    ) -> Option<Action> {
        let revision = (doc.id, doc.edit_revision());
        if self.document != Some(revision) {
            let next = Layers::read(doc).map_err(|e| format!("{e:#}"));
            if self.document.is_none_or(|(id, _)| id != doc.id) {
                self.row = 0;
                self.id = 0;
            } else if let (Some(Ok(old)), Ok(new)) = (&self.layers, &next)
                && let Some(&added) = new.spans.keys().find(|&id| !old.spans.contains_key(id))
            {
                // Editing immediately after a drag should target the bridge just built.
                self.row = 0;
                self.id = added;
            }
            self.document = Some(revision);
            self.layers = Some(next);
            self.huts = doc
                .record_iter()
                .filter_map(|(_, r)| {
                    if r.section != "Structures" {
                        return None;
                    }
                    let name = r.type_id();
                    (name.eq_ignore_ascii_case("CABHUT")
                        || scene
                            .catalog
                            .rules
                            .section_or_empty(&name)
                            .read_bool("BridgeRepairHut", false))
                    .then(|| r.cell())
                    .flatten()
                })
                .collect();
        }
        let layers = match self.layers.as_ref()? {
            Ok(layers) => layers,
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
                return None;
            }
        };
        if !layers.spans.contains_key(&self.id) {
            self.id = *layers.spans.keys().next()?;
            self.row = 0;
        }
        let label = |id: u32| {
            let span = layers.spans[&id];
            let material = if span.wood {
                tr!(landscape.elevated_wooden_bridge)
            } else {
                tr!(landscape.elevated_concrete_bridge)
            };
            tr!(
                landscape.layer_label,
                id = id,
                level = span.level,
                material = material
            )
        };
        ui.separator();
        ui.strong(tr!(landscape.layer_tools));
        egui::ComboBox::from_id_salt("layered-bridge")
            .selected_text(label(self.id))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for &id in layers.spans.keys() {
                    if ui.selectable_value(&mut self.id, id, label(id)).changed() {
                        self.row = 0;
                    }
                }
            });
        let span = layers.spans[&self.id];
        self.row = self.row.min(span.last());
        ui.horizontal(|ui| {
            ui.label(tr!(landscape.layer_section));
            ui.add(egui::DragValue::new(&mut self.row).range(0..=span.last()));
            let [x, y] = span.anchor(self.row);
            ui.monospace(format!("({x}, {y})"));
        });
        let current = layers.condition(self.id, self.row);
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            for (state, name) in [
                (Condition::Intact, tr!(landscape.layer_ok)),
                (Condition::Damaged, tr!(landscape.layer_damage)),
                (Condition::Missing, tr!(landscape.layer_broken)),
            ] {
                if ui.selectable_label(state == current, name).clicked() && state != current {
                    action = Some(Action::State(state));
                }
            }
        });
        ui.label(tr!(landscape.layer_huts));
        for (far, caption) in [
            (false, tr!(landscape.layer_start)),
            (true, tr!(landscape.layer_end)),
        ] {
            let [x, y] = span.bank(far);
            ui.horizontal(|ui| {
                ui.label(format!("{caption} ({x}, {y})"));
                ui.menu_button(tr!(landscape.layer_bind), |ui| {
                    let mut any = false;
                    for &at in &self.huts {
                        if layers.huts.contains_key(&at) || !span.near_bank(far, at) {
                            continue;
                        }
                        any = true;
                        if ui.button(format!("{}, {}", at[0], at[1])).clicked() {
                            action = Some(Action::Bind(at, far));
                            ui.close();
                        }
                    }
                    if !any {
                        ui.small(tr!(landscape.layer_hut_conflict));
                    }
                });
            });
            for (&at, _) in layers
                .huts
                .iter()
                .filter(|(_, b)| b.id == self.id && b.far == far)
            {
                ui.horizontal_wrapped(|ui| {
                    ui.monospace(format!("  ({}, {})", at[0], at[1]));
                    if !self.huts.contains(&at) {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            tr!(landscape.layer_missing_hut),
                        );
                    }
                    if ui.small_button(tr!(landscape.layer_unbind)).clicked() {
                        action = Some(Action::Unbind(at));
                    }
                });
            }
        }
        if ui
            .button(tr!(landscape.layer_delete))
            .on_hover_text(tr!(landscape.layer_delete_help))
            .clicked()
        {
            action = Some(Action::Remove);
        }
        action
    }
}

impl Editor {
    pub(super) fn bridge_layer_options(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        crate::ui_theme::check(ui, &mut self.bridge_layers, tr!(landscape.layer_mode));
        if !self.bridge_layers || self.gesture_active() {
            return;
        }
        let Some(doc) = self.session.document.as_mut() else {
            return;
        };
        let selection = &mut self.ui_state.layer_selection;
        let Some(action) = selection.options(ui, doc, scene) else {
            return;
        };
        let Some(Ok(layers)) = &selection.layers else {
            return;
        };
        let id = selection.id;
        let result = doc.atomic(|doc| match action {
            Action::State(state) => layers.set_condition(doc, id, selection.row, state),
            Action::Bind(at, far) => layers.bind(doc, at, id, far),
            Action::Unbind(at) => layers.unbind(doc, at),
            Action::Remove => layers.remove(doc, id),
        });
        match result {
            Ok(()) => self.commit(scene, crate::i18n::source!(landscape.layer_history)),
            Err(e) => self.status = format!("{e:#}"),
        }
    }
}
