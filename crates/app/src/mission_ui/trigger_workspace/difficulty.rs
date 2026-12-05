//! Explicit, reviewed global-variable changes for new difficulty variants only.
use super::*;
use mission::difficulty::{
    self, Blocker, Dependencies, GlobalMapping, Instruction, Preview, Request,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct State {
    rows: Vec<Row>,
    preview: Option<Preview>,
    stamp: Option<Stamp>,
    confirmed: bool,
    error: String,
}
#[derive(Default)]
struct Row {
    source: String,
    target: String,
    declared: bool,
}
#[derive(PartialEq, Eq)]
struct Stamp {
    document: (u64, u64, u64),
    trigger: String,
    difficulty: usize,
    dependencies: bool,
    rows: Vec<(String, String, bool)>,
    catalog: BTreeMap<u32, String>,
}

fn catalog(scene: &MapScene) -> BTreeMap<u32, String> {
    scene.catalog.installation_global_names.clone()
}

pub(super) fn show(
    ui: &mut egui::Ui,
    doc: &MapDocument,
    scene: &MapScene,
    trigger: &str,
    dependencies: bool,
    difficulty: usize,
    state: &mut State,
) -> Option<Preview> {
    let names = catalog(scene);
    let mut apply = None;
    egui::CollapsingHeader::new(tr!("显式迁移难度全局变量"))
        .id_salt("difficulty-global-migration")
        .show(ui, |ui| {
            ui.small(tr!(
                "只修改新副本；不会按名称猜测难度变量，也不会改写共享的原始依赖。"
            ));
            ui.small(tr!(
                "编号范围为 0～49。候选名称来自规则目录，不是地图局部变量。"
            ));
            let mut remove = None;
            for (index, row) in state.rows.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    let mut edited = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr!("源全局变量"));
                        edited |= ui
                            .add(egui::TextEdit::singleline(&mut row.source).desired_width(60.))
                            .accessible_name(tr!("源全局变量 {index}", index = index + 1))
                            .changed();
                        ui.label("→");
                        ui.label(tr!("目标全局变量"));
                        edited |= ui
                            .add(egui::TextEdit::singleline(&mut row.target).desired_width(60.))
                            .accessible_name(tr!("目标全局变量 {index}", index = index + 1))
                            .changed();
                        if !names.is_empty() {
                            egui::ComboBox::from_id_salt("target-global")
                                .selected_text(tr!("规则目录"))
                                .show_ui(ui, |ui| {
                                    crate::mission_ui::picker_spacing(ui);
                                    for (id, name) in &names {
                                        edited |= ui
                                            .selectable_value(
                                                &mut row.target,
                                                id.to_string(),
                                                format!("{id} · {name}"),
                                            )
                                            .changed();
                                    }
                                });
                        }
                        if ui.button(tr!("移除此映射")).clicked() {
                            remove = Some(index);
                        }
                    });
                    if edited {
                        row.declared = false;
                    }
                    if row
                        .target
                        .trim()
                        .parse::<u32>()
                        .is_ok_and(|id| !names.contains_key(&id))
                    {
                        ui.checkbox(&mut row.declared, tr!("已核实此目标槽位在任务中的用途"));
                        ui.small(tr!(
                            "目标不在规则命名目录中，需自行核实；勾选仅声明用途，不会创建全局变量。"
                        ));
                    }
                });
            }
            if let Some(index) = remove {
                state.rows.remove(index);
            }
            if ui.button(tr!("添加变量映射")).clicked() {
                state.rows.push(Row::default());
            }
            let stamp = Stamp {
                document: (doc.id, doc.state_id, doc.edit_revision()),
                trigger: trigger.into(),
                difficulty,
                dependencies,
                rows: state
                    .rows
                    .iter()
                    .map(|r| (r.source.clone(), r.target.clone(), r.declared))
                    .collect(),
                catalog: names.clone(),
            };
            if state.stamp.as_ref() != Some(&stamp) {
                state.preview = None;
                state.confirmed = false;
                state.error.clear();
                state.stamp = Some(stamp);
            }
            if ui
                .add_enabled(
                    !state.rows.is_empty(),
                    egui::Button::new(tr!("预览变量迁移")),
                )
                .clicked()
            {
                let result =
                    (|| -> anyhow::Result<Preview> {
                        let mut global_catalog: BTreeSet<u32> = names.keys().copied().collect();
                        let mut mappings = Vec::new();
                        for row in &state.rows {
                            let source =
                                row.source.trim().parse::<u32>().map_err(|_| {
                                    anyhow::anyhow!(tr!("请填写有效的全局变量编号。"))
                                })?;
                            let target =
                                row.target.trim().parse::<u32>().map_err(|_| {
                                    anyhow::anyhow!(tr!("请填写有效的全局变量编号。"))
                                })?;
                            anyhow::ensure!(
                                target < 50 && source < 50,
                                tr!("全局变量编号须为 0～49。")
                            );
                            anyhow::ensure!(
                                names.contains_key(&target) || row.declared,
                                tr!("请先核实未命名目标槽位的用途。")
                            );
                            if row.declared {
                                global_catalog.insert(target);
                            }
                            mappings.push(GlobalMapping { source, target });
                        }
                        difficulty::preview(
                            doc,
                            &Request {
                                trigger: trigger.into(),
                                difficulty,
                                dependencies: if dependencies {
                                    Dependencies::Independent
                                } else {
                                    Dependencies::Shared
                                },
                                mappings,
                                global_catalog,
                            },
                        )
                    })();
                match result {
                    Ok(preview) => {
                        state.preview = Some(preview);
                        state.error.clear();
                    }
                    Err(error) => state.error = format!("{error:#}"),
                }
                state.confirmed = false;
            }
            if let Some(preview) = state.preview.as_ref() {
                ui.separator();
                ui.strong(tr!("难度迁移预览"));
                ui.label(tr!(
                    "将修改新副本中的 {count} 处全局变量引用。",
                    count = preview.changes().len()
                ));
                egui::ScrollArea::vertical()
                    .id_salt("difficulty-changes")
                    .max_height(180.)
                    .show(ui, |ui| {
                        for change in preview.changes() {
                            ui.label(format!(
                                "{} / {} / {} / {}: {} → {}",
                                change.location.definition.id,
                                change.location.section,
                                match &change.location.instruction {
                                    Instruction::Event { row } | Instruction::Action { row } =>
                                        tr!("第 {row} 条", row = row + 1),
                                    Instruction::Script { key } => tr!("脚本行 {key}", key = key),
                                },
                                tr!("CSV 第 {column} 列", column = change.location.parameter + 1),
                                change.source,
                                change.target
                            ));
                        }
                        for blocker in preview.blockers() {
                            match blocker {
                                Blocker::SharedReference(change) => {
                                    ui.colored_label(
                                        egui::Color32::YELLOW,
                                        tr!(
                                            "共享依赖 {id} 需要修改，请选择独立依赖。",
                                            id = change.location.definition.id
                                        ),
                                    );
                                }
                                Blocker::UnresolvedDependency(def) => {
                                    ui.colored_label(
                                        egui::Color32::YELLOW,
                                        tr!("无法检查依赖 {id}，不能安全迁移。", id = def.id),
                                    );
                                }
                            }
                        }
                        for opaque in preview.opaque_instructions() {
                            ui.colored_label(
                                egui::Color32::YELLOW,
                                format!(
                                    "{} / {}: {}",
                                    opaque.definition.id, opaque.key, opaque.reason
                                ),
                            );
                        }
                    });
                if !preview.opaque_instructions().is_empty() {
                    ui.small(tr!("不透明指令保持原文，不代表其中的未知引用已迁移。"));
                }
                if !preview.unused_mappings().is_empty() {
                    ui.small(tr!("部分映射没有匹配的已知引用，请核对源变量编号。"));
                }
                ui.checkbox(
                    &mut state.confirmed,
                    tr!("已核对以上修改，仅应用到新难度副本"),
                );
                if ui
                    .add_enabled(
                        state.confirmed && preview.can_apply(),
                        egui::Button::new(tr!("确认并创建迁移副本")),
                    )
                    .clicked()
                {
                    apply = Some(preview.clone());
                }
            }
            if !state.error.is_empty() {
                ui.colored_label(egui::Color32::LIGHT_RED, &state.error);
            }
        });
    apply
}
