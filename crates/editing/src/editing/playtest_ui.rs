//! Play setup stays visible; optional economy/rules settings can be expanded.
use super::*;
use crate::i18n::tr;
use crate::ui_theme as theme;
use ra2_map_io::playtest::{PLAYER_COLOR_COUNT, PlayOptions};

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct PlaytestSettings {
    executable: String,
    options: PlayOptions,
}

pub(super) struct PlayDisplay {
    id: String,
    label: String,
    size: [u32; 2],
    primary: bool,
}

fn resolution_surface(options: &PlayOptions, displays: &[PlayDisplay]) -> [u32; 2] {
    let display = displays
        .iter()
        .find(|display| options.display.as_ref() == Some(&display.id))
        .or_else(|| displays.iter().find(|display| display.primary))
        .or_else(|| displays.first());
    display.map_or([800, 600], |display| display.size)
}

const COUNTRIES: [&str; 10] = [
    "美国",
    "韩国",
    "法国",
    "德国",
    "英国",
    "利比亚",
    "伊拉克",
    "古巴",
    "苏俄",
    "尤里",
];
// Display order differs from the persisted engine values: 8 is 90 TPS, 0 is unlimited.
pub const SPEEDS: [(&str, u8); 8] = [
    ("最慢", 6),
    ("更慢", 5),
    ("慢", 4),
    ("正常", 3),
    ("快", 2),
    ("更快", 1),
    ("90 TPS", vera20k_core::sim::game_options::GAME_SPEED_90_TPS),
    ("最快", 0),
];

/// Query current document records, including pending edits, for launch starts.
fn map_starts(doc: &MapDocument) -> Vec<u8> {
    ra2_map_io::playtest::contiguous_player_starts(ra2_map_document::player_starts::from_document(
        doc,
    ))
}

fn country(ui: &mut egui::Ui, id: &str, label: &str, value: &mut u8) {
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(id)
            .selected_text(crate::i18n::text(COUNTRIES[usize::from(*value).min(9)]))
            .show_ui(ui, |ui| {
                for (i, name) in COUNTRIES.iter().enumerate() {
                    ui.selectable_value(value, i as u8, crate::i18n::text(name));
                }
            });
    });
}

fn speed(ui: &mut egui::Ui, options: &mut PlayOptions) {
    let mut position = SPEEDS
        .iter()
        .position(|&(_, speed)| speed == options.speed)
        .unwrap_or(2);
    ui.horizontal(|ui| {
        ui.label(tr!("游戏速度"));
        if ui
            .add(
                egui::Slider::new(&mut position, 0..=7).custom_formatter(|n, _| {
                    crate::i18n::text(SPEEDS[(n as usize).min(7)].0).to_owned()
                }),
            )
            .changed()
        {
            options.speed = SPEEDS[position].1;
        }
    });
    ui.small(tr!("向右加快；最快档不限制游戏帧率。"));
}

fn display(ui: &mut egui::Ui, options: &mut PlayOptions, displays: &[PlayDisplay]) {
    if displays.len() <= 1 {
        return;
    }
    ui.horizontal(|ui| {
        let label = ui.label(tr!("显示器"));
        egui::ComboBox::from_id_salt("playtest-display")
            .selected_text(
                displays
                    .iter()
                    .find(|display| options.display.as_ref() == Some(&display.id))
                    .map_or(tr!("自动（跟随系统）"), |display| {
                        display.label.as_str()
                    }),
            )
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut options.display, None, tr!("自动（跟随系统）"));
                for display in displays {
                    ui.selectable_value(
                        &mut options.display,
                        Some(display.id.clone()),
                        &display.label,
                    );
                }
            })
            .response
            .labelled_by(label.id);
    });
}

fn resolution(ui: &mut egui::Ui, options: &mut PlayOptions, surface: [u32; 2]) {
    let [width, height] = surface;
    // Match the existing game's Zoom choices and its minimum 640x480 view.
    let largest = ((width * 100 / 640).min(height * 100 / 480) / 50 * 50).max(100);
    if options.zoom != 0 {
        options.zoom = options.zoom.clamp(100, largest);
    }
    let label_for = |zoom: u32| {
        let percent = if zoom == 0 {
            (width / 800).min(height / 600).max(1) * 100
        } else {
            zoom.clamp(100, largest)
        };
        let (width, height) = (width * 100 / percent, height * 100 / percent);
        if zoom == 0 {
            tr!("自动（{width} × {height}）", width = width, height = height)
        } else {
            format!("{width} × {height}")
        }
    };
    ui.horizontal(|ui| {
        let label = ui.label(tr!("游戏内分辨率"));
        egui::ComboBox::from_id_salt("playtest-resolution")
            .selected_text(label_for(options.zoom))
            .show_ui(ui, |ui| {
                for zoom in std::iter::once(0).chain((100..=largest).step_by(50)) {
                    ui.selectable_value(&mut options.zoom, zoom, label_for(zoom));
                }
            })
            .response
            .labelled_by(label.id)
            .on_hover_text(
                tr!("按所选显示器的实际像素列出档位。游戏会按实际绘制区域应用缩放，调整游戏窗口后渲染尺寸可能变化。"),
            );
    });
    ui.small(tr!("分辨率越高，画面越小，可见地图范围越大。"));
    ui.small(tr!(
        "按显示器 {width} × {height} 列出档位。",
        width = width,
        height = height
    ));
}

impl Editor {
    pub fn playtest_map_starts(&self) -> Vec<u8> {
        self.session
            .document
            .as_ref()
            .map(map_starts)
            .unwrap_or_default()
    }
    /// Complete settings baseline. Long paths are paginated only by the caller.
    pub fn playtest_control_state(&self) -> serde_json::Value {
        serde_json::json!({"executable":self.executable,"options":self.play_options,"displays":self.play_displays.iter().enumerate().map(|(index,display)|serde_json::json!({"index":index,"id":display.id,"label":display.label,"size":display.size,"primary":display.primary})).collect::<Vec<_>>(),"launch_state":if self.playtest_recovery_pending{"recovering"}else if self.playtest_recovery_error.is_some(){"unavailable"}else if self.launching{"preparing"}else if self.has_active_playtest(){"running"}else{"idle"}})
    }
    /// GUI and external commands publish through the same complete validation.
    /// Missing files and map-specific launch requirements remain launch checks.
    pub fn configure_playtest(
        &mut self,
        executable: String,
        options: PlayOptions,
    ) -> anyhow::Result<()> {
        use anyhow::ensure;
        ensure!(
            executable.chars().count() <= 4096 && !executable.chars().any(char::is_control),
            "Game path must contain at most 4096 printable characters"
        );
        ensure!(
            options.ai_bot == self.play_options.ai_bot,
            "Select or remove the Bot through the extension controls"
        );
        ensure!(
            options.zoom == 0
                || ((100..=10000).contains(&options.zoom) && options.zoom.is_multiple_of(50)),
            "Game zoom must be Auto or 100..10000 in steps of 50"
        );
        ensure!(
            options.display == self.play_options.display
                || options.display.is_none()
                || self
                    .play_displays
                    .iter()
                    .any(|display| Some(&display.id) == options.display.as_ref()),
            "Display is unavailable; read the current display list"
        );
        ensure!(
            options.mission_difficulty <= 2
                && options.side <= 9
                && options.color < PLAYER_COLOR_COUNT
                && options.start < ra2_map_io::playtest::MAX_PLAYTEST_PLAYERS
                && options.ai < ra2_map_io::playtest::MAX_PLAYTEST_PLAYERS
                && options.ai_side <= 9
                && options.difficulty <= 3
                && options.tech <= 10
                && options.credits <= i32::MAX as u32
                && vera20k_core::sim::game_options::is_selectable_game_speed(options.speed),
            "Playtest setting is outside the supported range"
        );
        self.executable = executable;
        self.play_options = options;
        Ok(())
    }
    pub fn restore_playtest_settings(&mut self, storage: &dyn eframe::Storage) {
        if let Some(settings) = eframe::get_value::<PlaytestSettings>(storage, "playtest-settings")
        {
            self.executable = settings.executable;
            self.play_options = settings.options;
        }
    }

    pub fn save_playtest_settings(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(
            storage,
            "playtest-settings",
            &PlaytestSettings {
                executable: self.executable.clone(),
                options: self.play_options.clone(),
            },
        );
    }

    pub fn refresh_play_displays(&mut self, frame: &eframe::Frame) {
        self.play_displays = frame
            .winit_window()
            .map(|window| {
                let primary = window.primary_monitor();
                window
                    .available_monitors()
                    .filter_map(|monitor| {
                        let id = monitor.name()?;
                        let size = monitor.size();
                        let suffix = if primary.as_ref() == Some(&monitor) {
                            tr!("（主显示器）")
                        } else {
                            ""
                        };
                        Some(PlayDisplay {
                            id,
                            label: format!("{} × {}{suffix}", size.width, size.height),
                            size: [size.width, size.height],
                            primary: primary.as_ref() == Some(&monitor),
                        })
                    })
                    .enumerate()
                    .map(|(index, mut display)| {
                        display.label = tr!(
                            "显示器 {arg0} · {arg1}",
                            arg0 = index + 1,
                            arg1 = display.label
                        );
                        display
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !self
            .play_displays
            .iter()
            .any(|display| self.play_options.display.as_ref() == Some(&display.id))
        {
            self.play_options.display = None;
        }
    }

    pub fn playtest_controls(&mut self, ui: &mut egui::Ui) {
        let previous_executable = self.executable.clone();
        let previous_options = self.play_options.clone();
        let starts = self
            .session
            .document
            .as_ref()
            .map(map_starts)
            .unwrap_or_default();
        let mut invalid = None;
        egui::ScrollArea::vertical()
            .id_salt("playtest-options")
            .auto_shrink([false, false])
            // Reserve the footer for validation, launch and status even when
            // several previous launches need attention.
            .min_scrolled_height(48.)
            .max_height((ui.available_height() - 104.).max(48.))
            .show(ui, |ui| {
                self.playtest_records_ui(ui);
                ui.label(tr!("配置本次试玩，使用当前地图（包含未保存的修改）。"));
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(
                        &mut self.play_options.mission,
                        false,
                        tr!("遭遇战 · 配置电脑"),
                    );
                    ui.selectable_value(&mut self.play_options.mission, true, tr!("单人任务"));
                });
                ui.separator();
                let o = &mut self.play_options;
                if o.mission {
                    ui.strong(tr!("任务难度"));
                    ui.horizontal_wrapped(|ui| {
                        for (i, label) in [tr!("简单"), tr!("普通"), tr!("困难")].iter().enumerate()
                        {
                            ui.selectable_value(&mut o.mission_difficulty, i as u8, *label);
                        }
                    });
                    ui.small(tr!(
                        "电脑阵营、部队和资金由地图任务定义；选择遭遇战可设置电脑对手。"
                    ));
                    if let Some(doc) = &self.session.document {
                        let player = doc.ini_text("Basic", "Player");
                        if !ra2_map_document::mission::ids(
                            doc,
                            ra2_map_document::mission::Kind::House,
                        )
                        .contains(&player)
                        {
                            invalid = Some(
                                tr!("单人任务需要在任务制作中设置有效的玩家所属方。").to_owned(),
                            );
                        }
                    }
                } else {
                    ui.strong(tr!("玩家与电脑"));
                    ui.checkbox(&mut o.observer, tr!("旁观 AI 对战"));
                    if o.observer {
                        ui.small(tr!("旁观者不占用地图起点；至少需要 2 个电脑。"));
                    }
                    let capacity = o.ai_capacity(starts.len());
                    ui.add_enabled_ui(!o.observer, |ui| {
                        country(ui, "playtest-player-country", tr!("玩家国家"), &mut o.side);
                        ui.horizontal(|ui| {
                            ui.label(tr!("玩家起点"));
                            egui::ComboBox::from_id_salt("playtest-start")
                                .selected_text(tr!("航点 {arg0}", arg0 = o.start))
                                .show_ui(ui, |ui| {
                                    for start in &starts {
                                        ui.selectable_value(
                                            &mut o.start,
                                            *start,
                                            tr!("航点 {start}", start = start),
                                        );
                                    }
                                });
                        });
                    });
                    ui.horizontal(|ui| {
                        let label = ui.label(tr!("电脑数量"));
                        egui::ComboBox::from_id_salt("playtest-ai-count")
                            .selected_text(if o.ai == 0 {
                                tr!("不添加电脑").into()
                            } else {
                                tr!("{arg0} 个电脑", arg0 = o.ai)
                            })
                            .show_ui(ui, |ui| {
                                if !o.observer {
                                    ui.selectable_value(&mut o.ai, 0, tr!("不添加电脑"));
                                }
                                for count in (if o.observer { 2 } else { 1 })..=capacity {
                                    ui.selectable_value(
                                        &mut o.ai,
                                        count,
                                        tr!("{count} 个电脑", count = count),
                                    );
                                }
                            })
                            .response
                            .labelled_by(label.id);
                    });
                    ui.add_enabled_ui(o.ai > 0, |ui| {
                        country(ui, "playtest-ai-country", tr!("电脑国家"), &mut o.ai_side);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(tr!("电脑难度"));
                            // Engine HouseHandicaps: 0 hard, 1 normal, 2 easy, 3 adaptive VERA AI.
                            for (value, label) in [
                                (2, tr!("简单")),
                                (1, tr!("普通")),
                                (0, tr!("困难")),
                                (3, "VERA AI"),
                            ] {
                                ui.selectable_value(&mut o.difficulty, value, label);
                            }
                        });
                    });
                    if o.ai_bot.is_empty() {
                        ui.small(tr!("AI 控制：原生 AI"));
                    } else {
                        ui.small(tr!("AI 控制：扩展系统中的 Wasm 模块"));
                        ui.small(tr!("在“扩展系统”的 AI 扩展行中选择、校验或移除模块。"));
                        if o.ai > 0 && !Path::new(&o.ai_bot).is_file() {
                            invalid = Some(tr!("AI Wasm 模块文件不存在。").into());
                        }
                    }
                    ui.small(tr!(
                        "地图可用玩家起点 {arg0} 个，最多添加 {capacity} 个电脑。",
                        arg0 = starts.len(),
                        capacity = capacity
                    ));
                    ui.small(tr!("电脑共用上述国家和难度。"));
                    if o.ai >= PLAYER_COLOR_COUNT {
                        ui.small(tr!("超过 8 人时循环使用现有 8 种玩家颜色。"));
                    }
                    if o.observer && o.ai < 2 {
                        invalid = Some(tr!("旁观 AI 对战至少需要 2 个电脑。").into());
                    } else if !o.observer && !starts.contains(&o.start) {
                        invalid = Some(
                            tr!("试玩起点需从航点 0 连续编号，请选择范围内的起点。").to_owned(),
                        );
                    } else if o.ai > capacity {
                        invalid = Some(tr!(
                            "当前地图最多容纳 {capacity} 个电脑，请减少电脑数量。",
                            capacity = capacity
                        ));
                    }
                }
                ui.separator();
                display(ui, o, &self.play_displays);
                ui.checkbox(&mut o.full_screen, tr!("全屏"));
                let surface = resolution_surface(o, &self.play_displays);
                resolution(ui, o, surface);
                speed(ui, o);
                if !o.mission {
                    egui::CollapsingHeader::new(tr!("资金、单位与对局规则")).show(ui, |ui| {
                        ui.add(
                            egui::DragValue::new(&mut o.credits)
                                .range(0..=1_000_000)
                                .prefix(tr!("初始资金  ")),
                        );
                        ui.add(egui::Slider::new(&mut o.units, 0..=50).text(tr!("初始单位")));
                        ui.add(egui::Slider::new(&mut o.tech, 0..=10).text(tr!("科技等级")));
                        ui.add_enabled(
                            !o.observer,
                            egui::Slider::new(&mut o.color, 0..=PLAYER_COLOR_COUNT - 1)
                                .text(tr!("玩家颜色")),
                        );
                        ui.add(egui::DragValue::new(&mut o.seed).prefix(tr!("随机种子  ")));
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut o.superweapons, tr!("超级武器"));
                            ui.checkbox(&mut o.crates, tr!("随机箱子"));
                            ui.checkbox(&mut o.short_game, tr!("快速游戏"));
                        });
                    });
                }
                ui.collapsing(tr!("游戏程序"), |ui| {
                    if theme::path_entry(
                        ui,
                        &mut self.executable,
                        tr!("vera20k.exe 的完整路径"),
                        tr!("选择…"),
                    ) && let Some(path) = rfd::FileDialog::new()
                        .add_filter("VERA20k", &["exe"])
                        .pick_file()
                    {
                        self.executable = path.display().to_string();
                    }
                });
            });
        if self.executable != previous_executable || self.play_options != previous_options {
            let executable = std::mem::replace(&mut self.executable, previous_executable);
            let options = std::mem::replace(&mut self.play_options, previous_options);
            if let Err(error) = self.configure_playtest(executable, options) {
                invalid = Some(error.to_string());
            }
        }
        if !Path::new(&self.executable).is_file() {
            invalid = Some(tr!("请在“游戏程序”中选择 vera20k.exe。").into());
        }
        if self.session.document.is_none() {
            invalid = Some(tr!("请先打开或新建可编辑地图。").into());
        }
        if let Some(message) = &invalid {
            ui.colored_label(theme::WARNING, message);
        }
        ui.separator();
        if ui
            .add_enabled(
                invalid.is_none() && self.can_start_playtest() && !self.gesture_active(),
                theme::primary(if self.launching {
                    tr!("正在准备试玩…")
                } else {
                    tr!("启动试玩")
                }),
            )
            .clicked()
        {
            self.play();
        }
        // The workbench also reports unrelated map edits and tool hints.
        if !self.playtest_status.is_empty() && self.status == self.playtest_status {
            ui.add(egui::Label::new(&self.status).truncate())
                .on_hover_text(&self.status);
        }
    }

    fn playtest_records_ui(&mut self, ui: &mut egui::Ui) {
        if self.playtest_recovery_pending {
            ui.label(tr!("正在检查上次试玩…"));
        }
        if let Some(error) = &self.playtest_recovery_error {
            ui.colored_label(theme::WARNING, error);
            if ui.button(tr!("重新检查试玩")).clicked() {
                self.playtest_recovery_retry = true;
            }
        }
        let unresolved: Vec<_> = self
            .playtest_recovery_notices
            .iter()
            .filter(|(_, status, _)| status == "uncertain")
            .map(|(saved, _, _)| (saved.client.clone(), saved.launch_id.clone()))
            .collect();
        for (client, launch_id) in unresolved {
            ui.horizontal_wrapped(|ui| {
                ui.label(tr!("上次试玩未保存进程信息"))
                    .on_hover_text(&launch_id);
                if ui
                    .push_id(&launch_id, |ui| ui.button(tr!("标记为已处理")))
                    .inner
                    .on_hover_text(tr!(
                        "确认已检查上次试玩后，保存处理结果。此操作只处理记录。"
                    ))
                    .clicked()
                    && let Err(error) = self.dismiss_uncertain_playtest(&client, &launch_id)
                {
                    self.set_playtest_status(error.to_string());
                }
            });
        }
        let record_errors: Vec<_> = self
            .playtest_tracking
            .iter()
            .filter_map(|(id, tracking)| tracking.error().map(|error| format!("{id}：{error}")))
            .collect();
        if !record_errors.is_empty() {
            ui.colored_label(theme::WARNING, tr!("试玩记录未保存"))
                .on_hover_text(record_errors.join("\n"));
            if ui.button(tr!("重试保存试玩记录")).clicked() {
                self.retry_playtest_records();
            }
        }
        let finished: Vec<_> = self
            .playtest_tracking
            .values()
            .filter(|tracking| {
                matches!(tracking.saved().phase.as_str(), "exited" | "failed")
                    && self
                        .playtest_record_status(&tracking.saved().launch_id)
                        .is_some_and(|(saved, _)| saved)
                    && !self.playtest_forget_status(&tracking.saved().launch_id).0
            })
            .map(|tracking| {
                (
                    tracking.saved().client.clone(),
                    tracking.saved().launch_id.clone(),
                )
            })
            .collect();
        if !finished.is_empty()
            && ui
                .button(tr!("清除已结束记录"))
                .on_hover_text(tr!("清除已结束的试玩记录，保留日志、输出文件和操作回执。"))
                .clicked()
        {
            for (client, launch_id) in finished {
                if let Err(error) = self.forget_playtest(&client, &launch_id) {
                    self.set_playtest_status(error.to_string());
                }
            }
        }
        if self.playtest_forgetting.values().any(Option::is_none) {
            ui.label(tr!("正在清理试玩记录…"));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(25));
        }
        for error in self.playtest_forgetting.values().flatten() {
            ui.colored_label(theme::WARNING, tr!("清理试玩记录失败"))
                .on_hover_text(error);
        }
        if self.playtest_tracking.len() >= 200 {
            ui.colored_label(theme::WARNING, tr!("试玩记录已满，请先清除已结束记录。"));
        }
        for runtime in self
            .playtest_observations()
            .into_iter()
            .filter(|runtime| runtime.phase == "running")
        {
            let folder = tr!("日志：{arg0}", arg0 = runtime.folder.display());
            let launch_id = runtime.launch_id;
            ui.add(egui::Label::new(&folder).truncate())
                .on_hover_text(&folder);
            if ui
                .push_id(&launch_id, |ui| ui.button(tr!("停止本次试玩")))
                .inner
                .clicked()
                && let Err(e) = self.stop_playtest(&launch_id)
            {
                self.set_playtest_status(e.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests;
