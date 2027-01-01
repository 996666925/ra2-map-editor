//! A read-only suggestion until the user explicitly imports the selected files.
use super::*;
use ra2_map_assets::{
    map_asset_discovery::{self, AssetKind, Discovery, SkipReason},
    map_resources::{AresMode, MapResources},
};
use ra2_map_io::map_asset_import::{self, ImportFile};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[cfg(test)]
mod tests;

enum Outcome {
    Scanned(Discovery),
    Imported(MapResources),
}

#[derive(Default)]
struct Choice {
    selected: bool,
    incremental: bool,
}

pub(super) struct NearbyAssets {
    map: PathBuf,
    game: PathBuf,
    document: u64,
    expected: Option<MapResources>,
    review: bool,
    discovery: Discovery,
    choices: Vec<Choice>,
    worker: Option<mpsc::Receiver<Result<Outcome>>>,
    cancelled: Arc<AtomicBool>,
    error: Option<String>,
}

impl Drop for NearbyAssets {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl NearbyAssets {
    fn start(
        &mut self,
        ctx: &egui::Context,
        task: impl FnOnce() -> Result<Outcome> + Send + 'static,
    ) -> bool {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let language = crate::i18n::selected_language();
        self.error = None;
        let result = std::thread::Builder::new()
            .name("map-folder-assets".into())
            .stack_size(vera20k_core::util::GAME_STACK_BYTES)
            .spawn(move || {
                let _language = crate::i18n::enter(language);
                let _ = tx.send(task());
                ctx.request_repaint();
            });
        if let Err(error) = result {
            self.error = Some(error.to_string());
            return false;
        }
        self.worker = Some(rx);
        true
    }

    fn selected(&self) -> Vec<ImportFile> {
        self.discovery
            .candidates
            .iter()
            .zip(&self.choices)
            .filter(|(_, choice)| choice.selected)
            .map(|(candidate, choice)| ImportFile {
                candidate: candidate.clone(),
                ini: match candidate.kind {
                    AssetKind::Ini(key) => Some((key.to_owned(), choice.incremental)),
                    _ => None,
                },
            })
            .collect()
    }

    fn import(&mut self, ctx: &egui::Context, snapshot: Snapshot) -> bool {
        let files = self.selected();
        if files.is_empty() || self.worker.is_some() {
            return false;
        }
        let map = self.map.clone();
        let game = self.game.clone();
        let expected = self.expected.clone();
        let ares = self.discovery.enables_ares.then_some(AresMode::Off);
        self.start(ctx, move || {
            map_asset_import::import(&map, &game, expected.as_ref(), &files, ares, &snapshot)
                .map(Outcome::Imported)
        })
    }

    fn still_current(&self, view: &MapView) -> bool {
        view.editor.target() == Some(&self.map)
            && view
                .editor
                .document()
                .is_some_and(|doc| doc.id == self.document)
            && view.directory == self.game
            && view.preview_resources == self.expected
    }
}

impl MapView {
    pub(in crate::map_view) fn discover_nearby(&mut self, ctx: &egui::Context, manual: bool) {
        let (Some(map), Some(doc)) = (self.editor.target(), self.editor.document()) else {
            return;
        };
        if self.resource_committing || (!manual && self.preview_resources.is_some()) {
            return;
        }
        let map = map.clone();
        let game = self.directory.clone();
        let resources = self.preview_resources.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut state = NearbyAssets {
            map: map.clone(),
            game: game.clone(),
            document: doc.id,
            expected: resources.clone(),
            review: manual,
            discovery: Discovery::default(),
            choices: Vec::new(),
            worker: None,
            cancelled: cancelled.clone(),
            error: None,
        };
        state.start(ctx, move || {
            map_asset_discovery::discover(&map, &game, resources.as_ref(), &|| {
                cancelled.load(Ordering::Relaxed)
            })
            .map(Outcome::Scanned)
        });
        self.workbench.nearby = Some(state);
    }

    pub(in crate::map_view) fn poll_nearby_assets(&mut self, ctx: &egui::Context) {
        let Some(state) = self.workbench.nearby.as_ref() else {
            return;
        };
        if !state.still_current(self) && !self.resource_committing {
            self.workbench.nearby = None;
            return;
        }
        let Some(rx) = &state.worker else { return };
        // Do not move the canvas under a brush when the scan finishes.
        if !state.review && self.editor.gesture_active() {
            return;
        }
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!(tr!(map.nearby_stopped))),
        };
        let committing = std::mem::take(&mut self.resource_committing);
        let mut state = self.workbench.nearby.take().unwrap();
        state.worker = None;
        match result {
            Ok(Outcome::Scanned(discovery)) => {
                if !state.review && !discovery.should_prompt() {
                    return;
                }
                state.choices = discovery
                    .candidates
                    .iter()
                    .map(|asset| Choice {
                        selected: asset.strong && asset.kind == AssetKind::Loose,
                        incremental: false,
                    })
                    .collect();
                state.discovery = discovery;
            }
            Ok(Outcome::Imported(config)) => {
                if state.still_current(self) {
                    let workbench = &mut self.workbench;
                    if Path::new(&workbench.resource_map_loaded) == state.map
                        && workbench.resource_config == workbench.resource_config_saved
                    {
                        workbench.resource_config = config.clone();
                        workbench.resource_config_saved = config;
                        workbench.resource_error.clear();
                    }
                    // The map may live inside the game tree. Recheck its base
                    // revision too. Keep the active document and undo history.
                    self.queue_resource_refresh(false);
                    self.editor.status = tr!(map.nearby_done).into();
                }
                return;
            }
            Err(error) => {
                if !state.review {
                    log::debug!("Map folder discovery skipped: {error:#}");
                    return;
                }
                state.error = Some(if committing {
                    tr!(map.nearby_failed, error = format!("{error:#}"))
                } else {
                    format!("{error:#}")
                });
            }
        }
        self.workbench.nearby = Some(state);
    }

    pub(super) fn nearby_dialog_open(&self) -> bool {
        self.workbench
            .nearby
            .as_ref()
            .is_some_and(|state| state.review)
    }

    pub(crate) fn nearby_assets_prompt(&mut self, ui: &mut egui::Ui) {
        let Some(state) = self.workbench.nearby.as_ref() else {
            return;
        };
        if state.review
            || state.worker.is_some()
            || !state.still_current(self)
            || !state.discovery.should_prompt()
        {
            return;
        }
        let enabled = !self.editing_blocked() && !self.loading && !self.editor.gesture_active();
        let mut dismiss = false;
        let mut review = false;
        egui::Panel::top("map-folder-suggestion")
            .frame(theme::action_frame())
            .show(ui, |ui| {
                if !enabled {
                    ui.disable();
                }
                ui.horizontal_wrapped(|ui| {
                    let icon = ui.allocate_space(egui::Vec2::splat(20.)).1;
                    theme::Glyph::Folder.paint(ui.painter(), icon.center(), theme::ACCENT);
                    ui.label(tr!(map.nearby_prompt, count = state.choices.len()));
                    if ui.button(tr!(map.nearby_review)).clicked() {
                        review = true;
                    }
                    dismiss = ui.small_button(tr!(map.nearby_ignore)).clicked();
                });
            });
        if review {
            self.workbench.nearby.as_mut().unwrap().review = true;
        } else if dismiss {
            self.workbench.nearby = None;
        }
    }

    pub(super) fn nearby_dialog(&mut self, ctx: &egui::Context) {
        let ready = self
            .workbench
            .nearby
            .as_ref()
            .is_some_and(|state| state.still_current(self))
            && !self.loading
            && !self.editor.saving
            && !self.editor.launching
            && !self.editor.exporting
            && !self.editor.refresh
            && !self.editor.gesture_active()
            && !self.editor.structural_refresh_pending()
            && !self.editor.object_properties_dirty()
            && self.pending.is_none()
            && !self.workbench.management.open
            && !self.workbench.mission.has_draft()
            && !self.workbench.map_settings.dirty()
            && (!self.workbench.settings
                || self.workbench.resource_config == self.workbench.resource_config_saved);
        let state = self.workbench.nearby.as_mut().unwrap();
        let mut close = false;
        let mut import = false;
        let modal = theme::modal(ctx, "map-folder-assets", |ui| {
            ui.set_width((ctx.content_rect().width() - 64.).clamp(240., 620.));
            if self.resource_committing {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr!(map.nearby_busy));
                });
                return;
            }
            close = theme::modal_header(
                ui,
                theme::Glyph::Folder,
                tr!(map.nearby_title),
                tr!(common.close),
            );
            ui.add(egui::Label::new(state.map.display().to_string()).truncate())
                .on_hover_text(state.map.display().to_string());
            if state.worker.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr!(map.nearby_scanning));
                });
                return;
            }

            egui::ScrollArea::vertical()
                .id_salt("map-folder-details")
                .max_height((ctx.content_rect().height() - 210.).max(96.))
                .show(ui, |ui| {
                    state.review_files(ui);
                    if let Some(error) = &state.error {
                        ui.colored_label(theme::ERROR, error);
                    }
                    if !ready {
                        ui.colored_label(theme::WARNING, tr!(map.nearby_locked));
                    }
                });
            theme::dialog_footer(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let count = state.choices.iter().filter(|c| c.selected).count();
                    let bytes = state
                        .discovery
                        .candidates
                        .iter()
                        .zip(&state.choices)
                        .filter(|(_, c)| c.selected)
                        .fold(0u64, |sum, (asset, _)| sum.saturating_add(asset.size));
                    ui.label(tr!(
                        map.nearby_selection,
                        count = count,
                        size = file_size(bytes)
                    ));
                    theme::right_to_left(ui, |ui| {
                        import = ui
                            .add_enabled(ready && count > 0, theme::primary(tr!(map.nearby_start)))
                            .clicked();
                        close |= ui.button(tr!(common.cancel)).clicked();
                    });
                });
            });
        });
        if self.resource_committing {
            return;
        }
        if close || modal.should_close() {
            self.workbench.nearby = None;
        } else if import && let Some(doc) = self.editor.document() {
            self.resource_committing = state.import(ctx, doc.snapshot());
        }
    }
}

fn file_size(bytes: u64) -> String {
    let mut size = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB"] {
        if size < 1024. {
            return if unit == "B" {
                format!("{bytes} B")
            } else {
                format!("{size:.1} {unit}")
            };
        }
        size /= 1024.;
    }
    format!("{size:.1} TiB")
}

impl NearbyAssets {
    fn review_files(&mut self, ui: &mut egui::Ui) {
        if let Some(reason) = self.discovery.skipped {
            ui.label(match reason {
                SkipReason::Game => tr!(map.nearby_skipped_game),
                SkipReason::Mod => tr!(map.nearby_skipped_mod),
                SkipReason::Linked => tr!(map.nearby_skipped_link),
                SkipReason::AlreadyMounted => tr!(map.nearby_skipped_mounted),
            });
            return;
        }
        if self.discovery.truncated {
            ui.colored_label(theme::WARNING, tr!(map.nearby_truncated));
        }
        if self.choices.is_empty() {
            if self.error.is_none() && !self.discovery.truncated {
                ui.label(tr!(map.nearby_empty));
            }
            return;
        }
        let name = self.map.file_name().unwrap_or_default().to_string_lossy();
        ui.label(tr!(
            map.nearby_copy,
            folder = format!("{name}.assets/local/")
        ));
        ui.label(tr!(map.nearby_publish));
        if self.discovery.enables_ares {
            ui.colored_label(theme::WARNING, tr!(map.nearby_ares));
        }
        let candidates = &self.discovery.candidates;
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr!(map.nearby_select)).clicked() {
                for (asset, choice) in candidates.iter().zip(&mut self.choices) {
                    choice.selected |= asset.strong && asset.kind == AssetKind::Loose;
                }
            }
            if ui.button(tr!(map.nearby_none)).clicked() {
                for choice in &mut self.choices {
                    choice.selected = false;
                }
            }
        });
        let height = (ui.ctx().content_rect().height() * 0.42).clamp(120., 420.);
        egui::ScrollArea::vertical()
            .id_salt(("map-folder-list", self.document))
            .max_height(height)
            .show_rows(ui, 28., candidates.len(), |ui, rows| {
                for index in rows {
                    let asset = &candidates[index];
                    let choice = &mut self.choices[index];
                    let name = asset.path.file_name().unwrap_or_default().to_string_lossy();
                    ui.horizontal(|ui| {
                        ui.set_height(28.);
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                        let width = (ui.available_width() - 210.).max(70.);
                        ui.add_sized(
                            [width, 26.],
                            egui::Checkbox::new(&mut choice.selected, name.as_ref()),
                        )
                        .on_hover_text(asset.path.display().to_string());
                        theme::right_to_left(ui, |ui| {
                            ui.small(file_size(asset.size));
                            match asset.kind {
                                AssetKind::Mix => {
                                    ui.label(tr!(map.nearby_mix));
                                }
                                AssetKind::Loose => {
                                    ui.label(tr!(map.nearby_file));
                                }
                                AssetKind::Ini(_) => {
                                    ui.add_enabled_ui(choice.selected, |ui| {
                                        egui::ComboBox::from_id_salt(("ini-import", index))
                                            .width(100.)
                                            .selected_text(if choice.incremental {
                                                tr!(map.nearby_merge)
                                            } else {
                                                tr!(map.nearby_replace)
                                            })
                                            .show_ui(ui, |ui| {
                                                ui.selectable_value(
                                                    &mut choice.incremental,
                                                    false,
                                                    tr!(map.nearby_replace),
                                                );
                                                ui.selectable_value(
                                                    &mut choice.incremental,
                                                    true,
                                                    tr!(map.nearby_merge),
                                                );
                                            })
                                            .response
                                            .accessible_name(format!(
                                                "{name} · {} / {}",
                                                tr!(map.nearby_replace),
                                                tr!(map.nearby_merge)
                                            ));
                                    });
                                }
                            }
                        });
                    });
                }
            });
        if let Some(config) = &self.expected {
            for (asset, choice) in candidates.iter().zip(&self.choices) {
                if choice.selected
                    && let AssetKind::Ini(key) = asset.kind
                    && let Some((_, file)) =
                        config.ini.iter().find(|(k, _)| k.eq_ignore_ascii_case(key))
                {
                    ui.colored_label(
                        theme::WARNING,
                        tr!(map.nearby_ini_change, key = key, file = file),
                    );
                }
            }
        }
    }
}
