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
                            Ok(()) => tr!("Bot 模块校验通过；启动试玩时会再次检查文件。").into(),
                            Err(error) => format!("{error:#}"),
                        };
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    if self.status == "pending" {
                        self.status = "invalid";
                        self.checked_path = path.into();
                        self.message = tr!("Bot 模块校验意外中断，请重试。").into();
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
                ui.monospace(tr!("AI 扩展"));
                if !path.is_empty() {
                    let source = Path::new(path.as_str())
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    ui.add(egui::Label::new(source).truncate())
                        .on_hover_text(path.as_str());
                }
                if ui.button(tr!("导入…")).clicked()
                    && let Some(file) = rfd::FileDialog::new()
                        .add_filter("WebAssembly", &["wasm"])
                        .pick_file()
                {
                    self.select(path, file.display().to_string());
                }
                if ui
                    .add_enabled(
                        !path.is_empty() && self.worker.is_none(),
                        egui::Button::new(tr!("校验 AI 模块")),
                    )
                    .clicked()
                {
                    self.begin(ui.ctx(), path.clone());
                }
                if !path.is_empty() && ui.button(tr!("移除")).clicked() {
                    self.select(path, String::new());
                }
                if self.worker.is_some() {
                    ui.spinner();
                    ui.label(tr!("正在校验 AI 模块…"));
                }
            });
            ui.small(tr!("外置 AI，仅用于试玩，不嵌入地图。"))
                .on_hover_text(tr!(
                    "所有电脑使用此模块，每个席位独立运行；模块仅用于本次试玩，不嵌入地图。"
                ))
                .on_hover_text(tr!("单人任务和无电脑的遭遇战忽略此设置。"));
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
        let (send, receive) = mpsc::channel();
        self.worker = Some(receive);
        self.message.clear();
        let ctx = ctx.clone();
        let task = std::thread::Builder::new()
            .name("editor-bot-validation".into())
            .spawn(move || {
                let mut digest = None;
                let mut size = None;
                let result = (|| {
                    let bytes = wasm_mission::read_module(Path::new(&path))?;
                    digest = Some(vera20k_core::util::sha256::sha256_hex(&bytes));
                    size = Some(bytes.len());
                    ra2_map_io::playtest::verify_bot(&bytes)
                })();
                let _ = send.send(BotResult {
                    path,
                    generation,
                    digest,
                    bytes: size,
                    result,
                });
                ctx.request_repaint();
            });
        if let Err(error) = task {
            self.worker = None;
            self.status = "invalid";
            self.checked_path = self.selected_path.clone();
            self.message = format!("Start Bot validation: {error}");
        }
    }
}

#[cfg(test)]
mod tests;
