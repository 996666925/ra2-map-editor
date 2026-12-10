//! Computer-seat extensions are independent of the modules embedded in a map.
use super::*;

#[derive(Default)]
pub(super) struct BotCheck {
    worker: Option<mpsc::Receiver<(String, Result<()>)>>,
    checked_path: String,
    message: String,
}

impl BotCheck {
    pub(super) fn poll(&mut self, ctx: &egui::Context, path: &str) {
        if let Some(worker) = &self.worker {
            match worker.try_recv() {
                Ok((checked, result)) => {
                    self.worker = None;
                    if checked == path {
                        self.checked_path = checked;
                        self.message = match result {
                            Ok(()) => tr!("AI 模块校验通过；启动试玩时仍会重新校验文件。").into(),
                            Err(error) => format!("{error:#}"),
                        };
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.checked_path = path.into();
                    self.message = tr!("AI 模块校验线程意外结束。").into();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
            }
        }
        if self.checked_path != path {
            self.message.clear();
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
                    *path = file.display().to_string();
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
                    path.clear();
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
        let (send, receive) = mpsc::channel();
        self.worker = Some(receive);
        self.message.clear();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let bytes = wasm_mission::read_module(Path::new(&path))?;
                ra2_map_io::playtest::verify_bot(&bytes)
            })();
            let _ = send.send((path, result));
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests;
