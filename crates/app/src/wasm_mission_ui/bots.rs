//! Computer-seat extensions are independent of the modules embedded in a map.
use super::*;

struct BotResult {
    path: String,
    generation: u64,
    digest: Option<String>,
    bytes: Option<usize>,
    result: Result<()>,
}

#[derive(Default)]
pub(super) struct BotCheck {
    worker: Option<mpsc::Receiver<BotResult>>,
    selected_path: String,
    generation: u64,
    status: &'static str,
    digest: Option<String>,
    bytes: Option<usize>,
    checked_path: String,
    message: String,
}

impl BotCheck {
    fn sync(&mut self, path: &str) {
        if self.selected_path != path {
            self.selected_path = path.into();
            self.generation = self.generation.wrapping_add(1);
            self.checked_path.clear();
            self.message.clear();
            self.digest = None;
            self.bytes = None;
            self.status = "unchecked";
        }
    }

    pub(super) fn select(&mut self, path: &mut String, next: String) {
        *path = next;
        self.sync(path);
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context, path: &str) {
        self.sync(path);
        if let Some(worker) = &self.worker {
            match worker.try_recv() {
                Ok(checked) => {
                    self.worker = None;
                    if checked.path == path && checked.generation == self.generation {
                        self.checked_path = checked.path;
                        self.digest = checked.digest;
                        self.bytes = checked.bytes;
                        self.status = if checked.result.is_ok() {
                            "valid"
                        } else {
                            "invalid"
                        };
                        self.message = match checked.result {
                            Ok(()) => tr!(scripting.ai_module_validated_file_checked_again).into(),
                            Err(error) => {
                                tr!(
                                    scripting.ai_module_validation_failed_error,
                                    error = format!("{error:#}")
                                )
                            }
                        };
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    if self.status == "pending" {
                        self.status = "invalid";
                        self.checked_path = path.into();
                        self.message =
                            tr!(scripting.bot_module_validation_stopped_unexpectedly).into();
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50))
                }
            }
        }
    }

    pub(super) fn controls(&mut self, ui: &mut egui::Ui, path: &mut String) {
        ui.push_id("playtest-ai-module", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.monospace(tr!(scripting.ai_extension));
                if !path.is_empty() {
                    let source = Path::new(path.as_str())
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    ui.add(egui::Label::new(source).truncate())
                        .on_hover_text(path.as_str());
                }
                if ui.button(tr!(scripting.import)).clicked()
                    && let Some(file) = rfd::FileDialog::new()
                        .add_filter("WebAssembly", &["wasm"])
                        .pick_file()
                {
                    self.select(path, file.display().to_string());
                }
                if ui
                    .add_enabled(
                        !path.is_empty() && self.worker.is_none(),
                        egui::Button::new(tr!(scripting.validate_ai_module)),
                    )
                    .clicked()
                {
                    self.begin(ui.ctx(), path.clone());
                }
                if !path.is_empty() && ui.button(tr!(common.remove)).clicked() {
                    self.select(path, String::new());
                }
                if self.worker.is_some() {
                    ui.spinner();
                    ui.label(tr!(scripting.validating_ai_module));
                }
            });
            ui.small(tr!(scripting.external_ai_playtests_not_embedded_map))
                .on_hover_text(tr!(scripting.all_ais_use_module_independent_instances))
                .on_hover_text(tr!(scripting.campaign_missions_skirmishes_without_ais));
            // An edit must not retain the previous file's successful validation badge.
            if self.checked_path == *path && !self.message.is_empty() {
                ui.add(egui::Label::new(&self.message).wrap());
            }
        });
    }

    fn begin(&mut self, ctx: &egui::Context, path: String) {
        self.sync(&path);
        self.generation = self.generation.wrapping_add(1);
        self.status = "pending";
        self.digest = None;
        self.bytes = None;
        let generation = self.generation;
        self.message.clear();
        self.worker = match ra2_map_ui::background::spawn(ctx, "editor-bot-validation", move || {
            let mut digest = None;
            let mut size = None;
            let result = (|| {
                let bytes = ra2_map_io::playtest::read_bot(Path::new(&path))?;
                digest = Some(vera20k_core::util::sha256::sha256_hex(&bytes));
                size = Some(bytes.len());
                ra2_map_io::playtest::verify_bot(&bytes)
            })();
            BotResult {
                path,
                generation,
                digest,
                bytes: size,
                result,
            }
        }) {
            Ok(receiver) => Some(receiver),
            Err(error) => {
                self.status = "invalid";
                self.checked_path = self.selected_path.clone();
                self.message = format!("{error:#}");
                None
            }
        };
    }
}

#[cfg(test)]
mod tests;
