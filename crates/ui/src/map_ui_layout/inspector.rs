//! Narrow, semantic property forms. Opening the inspector never inserts defaults.
use super::*;

fn kind_label(kind: &str) -> &str {
    match kind.to_ascii_lowercase().as_str() {
        "button" => tr!("按钮"),
        "text" => tr!("文本"),
        "image" => tr!("图片"),
        "bar" => tr!("状态条"),
        "list" => tr!("列表"),
        "row" => tr!("行容器"),
        "column" => tr!("列容器"),
        _ => kind,
    }
}

// match_layout::read_parts rejects Group/CameoGrid children, not Image/Bar/List.
fn is_leaf_kind(kind: &str) -> bool {
    matches!(
        kind.to_ascii_lowercase().as_str(),
        "button" | "text" | "image" | "bar" | "list"
    )
}
fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(8.0);
    ui.separator();
    ui.label(egui::RichText::new(title).strong());
}

fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .small()
            .color(crate::ui_theme::MUTED),
    );
}

fn entry(ui: &mut egui::Ui, value: &mut String, name: &str, hint: &str) -> egui::Response {
    ui.add_sized(
        [ui.available_width().max(0.0), 25.0],
        egui::TextEdit::singleline(value)
            .desired_width(0.0)
            .hint_text(hint),
    )
    .accessible_name(name)
}

fn text_field(ui: &mut egui::Ui, part: &mut Part, key: &str, label: &str, hint: &str) -> bool {
    caption(ui, label);
    let mut value = field(part, key).unwrap_or("").to_owned();
    if entry(ui, &mut value, label, hint).changed() {
        *field_mut_or_insert(part, key, "") = value;
        true
    } else {
        false
    }
}

fn number(
    ui: &mut egui::Ui,
    part: &mut Part,
    key: &str,
    label: &str,
    default: i32,
    range: std::ops::RangeInclusive<i32>,
) -> bool {
    ui.push_id(key, |ui| {
        caption(ui, label);
        let current = field(part, key)
            .and_then(|value| value.parse::<i32>().ok())
            .unwrap_or(default);
        let mut value = current;
        let response = ui
            .add_sized(
                [ui.available_width().max(0.0), 25.0],
                egui::DragValue::new(&mut value)
                    .speed(1.0)
                    .range(range)
                    .clamp_existing_to_range(false)
                    .min_size(egui::vec2(0.0, 25.0))
                    .clip_text(true),
            )
            .accessible_name(label);
        let mut reset = false;
        response.context_menu(|ui| {
            if ui
                .add_enabled(
                    field(part, key).is_some(),
                    egui::Button::new(tr!("恢复默认值")),
                )
                .clicked()
            {
                reset = true;
                ui.close();
            }
        });
        if reset {
            part.fields
                .retain(|(name, _)| !name.eq_ignore_ascii_case(key));
            true
        } else if response.changed() {
            *field_mut_or_insert(part, key, "") = value.to_string();
            true
        } else {
            false
        }
    })
    .inner
}

fn dimension(
    ui: &mut egui::Ui,
    part: &mut Part,
    key: &str,
    label: &str,
    natural: i32,
    automatic: bool,
) -> bool {
    ui.push_id(key, |ui| {
        let mut changed = false;
        let explicit = field(part, key).is_some();
        let mut fixed = explicit;
        ui.horizontal(|ui| {
            caption(ui, label);
            ui.checkbox(&mut fixed, tr!("固定"))
                .accessible_name(format!("{}{}", tr!("固定"), label))
                .on_hover_text(tr!("取消固定会删除尺寸覆盖，恢复默认或随内容计算。"));
        });
        if fixed != explicit {
            if fixed {
                *field_mut_or_insert(part, key, "") = natural.max(1).to_string();
            } else {
                part.fields
                    .retain(|(name, _)| !name.eq_ignore_ascii_case(key));
            }
            changed = true;
        }
        if fixed {
            let mut value = field(part, key)
                .and_then(|value| value.parse::<i32>().ok())
                .unwrap_or(natural.max(1));
            if ui
                .add_sized(
                    [ui.available_width().max(0.0), 25.0],
                    egui::DragValue::new(&mut value)
                        .range(1..=GEOMETRY_LIMIT)
                        .clamp_existing_to_range(false)
                        .speed(1.0)
                        .min_size(egui::vec2(0.0, 25.0))
                        .clip_text(true)
                        .suffix(" px"),
                )
                .accessible_name(label)
                .changed()
            {
                *field_mut_or_insert(part, key, "") = value.to_string();
                changed = true;
            }
        } else {
            let display = format!(
                "{} · {} px",
                if automatic {
                    tr!("自动（内容）")
                } else {
                    tr!("默认")
                },
                natural
            );
            ui.add(egui::Label::new(&display).truncate())
                .on_hover_text(display);
        }
        changed
    })
    .inner
}

pub(super) fn show(
    ui: &mut egui::Ui,
    draft: &mut Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
) -> bool {
    ui.label(egui::RichText::new(tr!("属性")).strong().size(15.0));
    let Some(index) = selected_part(ui.ctx()).filter(|&index| index < draft.parts.len()) else {
        ui.add_space(8.0);
        ui.add(egui::Label::new(tr!("选择左侧组件或画布中的组件。")).wrap());
        return false;
    };
    let mut changed = false;
    section(ui, tr!("组件标识"));
    {
        let part = &mut draft.parts[index];
        caption(ui, tr!("名称"));
        changed |= entry(
            ui,
            &mut part.name,
            tr!("组件名称"),
            tr!("英文、数字或下划线"),
        )
        .on_hover_text(tr!("INI 组件标识；名称必须唯一且不含空格。"))
        .changed();
        caption(ui, tr!("类型"));
        let kind = field(part, "Type").unwrap_or("Text").to_owned();
        let mut next_kind = kind.clone();
        egui::ComboBox::from_id_salt(("map-interface-inspector-type", index))
            .width(ui.available_width().max(0.0))
            .wrap_mode(egui::TextWrapMode::Truncate)
            .selected_text(kind_label(&kind))
            .show_ui(ui, |ui| {
                for candidate in ComponentKind::ALL {
                    let allowed = (part.parent.is_none() || is_leaf_kind(candidate.name()))
                        && (part.children.is_empty()
                            || matches!(candidate, ComponentKind::Row | ComponentKind::Column));
                    let response = ui.add_enabled(
                        allowed,
                        egui::Button::new(kind_label(candidate.name()))
                            .selected(candidate.name().eq_ignore_ascii_case(&kind)),
                    );
                    let response = if allowed {
                        response.on_hover_text(candidate.name())
                    } else {
                        response.on_hover_text(if part.children.is_empty() {
                            tr!("组内支持按钮、文本、图片、状态条和列表；容器不能嵌套。")
                        } else {
                            tr!("该容器有子组件，只能切换为行容器或列容器。")
                        })
                    };
                    if response.clicked() {
                        next_kind = candidate.name().to_owned();
                        ui.close();
                    }
                }
            })
            .response
            .accessible_name(tr!("组件类型"));
        if next_kind != kind {
            *field_mut_or_insert(part, "Type", "Text") = next_kind;
            changed = true;
        }
    }
    let reparent = parent_picker(ui, draft, index);
    // Ask the existing preview model for the natural size, without writing dimensions.
    let mut natural_draft = draft.clone();
    natural_draft.parts[index].fields.retain(|(key, _)| {
        !key.eq_ignore_ascii_case("Width") && !key.eq_ignore_ascii_case("Height")
    });
    let art = PreviewArt::read(ui.ctx(), draft, resources);
    let natural = art.size(&natural_draft, index, 0);
    let size = art.size(draft, index, 0);
    let part = &mut draft.parts[index];
    let kind = field(part, "Type").unwrap_or("Text").to_ascii_lowercase();
    let group = matches!(kind.as_str(), "row" | "column");
    let child = part.parent.is_some();
    section(ui, tr!("位置与尺寸"));
    if child {
        ui.add(
            egui::Label::new(
                egui::RichText::new(tr!("位置由父容器排列，屏幕锚点与偏移不生效。"))
                    .small()
                    .color(crate::ui_theme::MUTED),
            )
            .wrap(),
        );
    }
    ui.add_enabled_ui(!child, |ui| {
        changed |= anchors(ui, part, size);
        ui.columns(2, |columns| {
            changed |= number(
                &mut columns[0],
                part,
                "X",
                tr!("X 偏移"),
                0,
                -GEOMETRY_LIMIT..=GEOMETRY_LIMIT,
            );
            changed |= number(
                &mut columns[1],
                part,
                "Y",
                tr!("Y 偏移"),
                0,
                -GEOMETRY_LIMIT..=GEOMETRY_LIMIT,
            );
        });
    });
    if ui.available_width() >= 270.0 {
        ui.columns(2, |columns| {
            changed |= dimension(
                &mut columns[0],
                part,
                "Width",
                tr!("宽度"),
                natural.x.round() as i32,
                group,
            );
            changed |= dimension(
                &mut columns[1],
                part,
                "Height",
                tr!("高度"),
                natural.y.round() as i32,
                group,
            );
        });
    } else {
        changed |= dimension(
            ui,
            part,
            "Width",
            tr!("宽度"),
            natural.x.round() as i32,
            group,
        );
        changed |= dimension(
            ui,
            part,
            "Height",
            tr!("高度"),
            natural.y.round() as i32,
            group,
        );
    }

    match kind.as_str() {
        "button" => {
            section(ui, tr!("内容"));
            changed |= text_field(ui, part, "Label", tr!("按钮文字"), tr!("输入按钮文字"));
            changed |= art_picker::show(ui, part, resources);
            section(ui, tr!("交互"));
            changed |= text_field(ui, part, "Command", tr!("命令"), tr!("输入游戏支持的命令"));
        }
        "text" => {
            section(ui, tr!("内容"));
            changed |= text_field(ui, part, "Label", tr!("显示文字"), tr!("输入显示文字"));
            changed |= dynamic_value(ui, part, index);
        }
        "image" => {
            section(ui, tr!("内容"));
            changed |= art_picker::show(ui, part, resources);
        }
        "bar" => {
            section(ui, tr!("内容"));
            ui.add(egui::Label::new(tr!("状态条由脚本 Fill（0–100）更新。")).wrap());
        }
        "list" => {
            section(ui, tr!("内容"));
            ui.add(egui::Label::new(tr!("列表由脚本 Items 更新。")).wrap());
        }
        "row" | "column" => {
            section(ui, tr!("容器布局"));
            ui.add(
                egui::Label::new(if kind == "row" {
                    tr!("横向排列；固定宽度时自动换行。")
                } else {
                    tr!("纵向排列；固定高度时自动换列。")
                })
                .wrap(),
            );
            changed |= number(ui, part, "Gap", tr!("组件间距"), 0, 0..=GEOMETRY_LIMIT);
        }
        _ => {}
    }
    ui.add_space(8.0);
    changed |= advanced(ui, part, &kind, index);
    if let Some(parent) = reparent {
        let name = draft.parts[index].name.clone();
        if move_to_parent(draft, index, parent) {
            set_selected_part(
                ui.ctx(),
                draft.parts.iter().position(|part| part.name == name),
            );
            changed = true;
            ui.ctx().request_repaint();
        }
    }
    if let Err(error) = draft.validate() {
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(error.to_string())
                    .color(egui::Color32::from_rgb(235, 119, 119)),
            )
            .wrap(),
        );
    }
    changed
}

fn anchors(ui: &mut egui::Ui, part: &mut Part, size: egui::Vec2) -> bool {
    let anchors = [
        ("TopLeft", "↖", tr!("左上锚点")),
        ("Top", "↑", tr!("上方锚点")),
        ("TopRight", "↗", tr!("右上锚点")),
        ("Left", "←", tr!("左侧锚点")),
        ("Middle", "•", tr!("中心锚点")),
        ("Right", "→", tr!("右侧锚点")),
        ("BottomLeft", "↙", tr!("左下锚点")),
        ("Bottom", "↓", tr!("下方锚点")),
        ("BottomRight", "↘", tr!("右下锚点")),
    ];
    let current = field(part, "Hold").unwrap_or("TopLeft").to_owned();
    let mut hold = current.clone();
    let mut center = false;
    caption(ui, tr!("屏幕锚点"));
    ui.horizontal(|ui| {
        egui::Grid::new("map-interface-inspector-anchors")
            .spacing(egui::vec2(2.0, 2.0))
            .show(ui, |ui| {
                for (index, &(name, glyph, label)) in anchors.iter().enumerate() {
                    if ui
                        .add_sized(
                            [24.0, 23.0],
                            egui::Button::new(glyph).selected(current.eq_ignore_ascii_case(name)),
                        )
                        .accessible_name(label)
                        .on_hover_text(label)
                        .clicked()
                    {
                        hold = name.to_owned();
                    }
                    if index % 3 == 2 {
                        ui.end_row();
                    }
                }
            });
        ui.vertical(|ui| {
            let label = anchors
                .iter()
                .find(|(name, _, _)| name.eq_ignore_ascii_case(&current))
                .map_or(current.as_str(), |(_, _, label)| *label);
            ui.add(egui::Label::new(label).truncate())
                .on_hover_text(label);
            if ui
                .button(tr!("居中"))
                .accessible_name(tr!("组件屏幕居中"))
                .on_hover_text(tr!("锚定屏幕中心，并将 X、Y 偏移归零。"))
                .clicked()
            {
                center = true;
            }
        });
    });
    if center {
        let original = part.clone();
        *field_mut_or_insert(part, "Hold", "TopLeft") = "Middle".into();
        for key in ["X", "Y"] {
            if field(part, key).is_some_and(|value| value != "0") {
                *field_mut_or_insert(part, key, "0") = "0".into();
            }
        }
        *part != original
    } else {
        renderer::change_anchor(part, &hold, size, canvas::screen_size(ui.ctx()))
    }
}

fn dynamic_value(ui: &mut egui::Ui, part: &mut Part, index: usize) -> bool {
    caption(ui, tr!("动态值"));
    let current = field(part, "Value").unwrap_or("").to_owned();
    let options = [
        ("", tr!("无")),
        ("Credits", tr!("资金")),
        ("Power", tr!("电力")),
        ("Drain", tr!("耗电")),
        ("Name", tr!("玩家名称")),
        ("Time", tr!("时间")),
        ("Kills", tr!("击杀数")),
        ("Losses", tr!("损失数")),
    ];
    let display = options
        .iter()
        .find(|(value, _)| value.eq_ignore_ascii_case(&current))
        .map_or(current.as_str(), |(_, label)| *label);
    let mut value = current.clone();
    egui::ComboBox::from_id_salt(("map-interface-inspector-value", index))
        .width(ui.available_width().max(0.0))
        .wrap_mode(egui::TextWrapMode::Truncate)
        .selected_text(display)
        .show_ui(ui, |ui| {
            for (key, label) in options {
                ui.selectable_value(&mut value, key.to_owned(), label)
                    .on_hover_text(key);
            }
        })
        .response
        .accessible_name(tr!("动态值"));
    if value == current {
        return false;
    }
    if value.is_empty() {
        part.fields
            .retain(|(key, _)| !key.eq_ignore_ascii_case("Value"));
    } else {
        *field_mut_or_insert(part, "Value", "") = value;
    }
    true
}

fn parent_picker(ui: &mut egui::Ui, draft: &Draft, index: usize) -> Option<Option<usize>> {
    caption(ui, tr!("父容器"));
    let current = draft.parts[index]
        .parent
        .as_deref()
        .and_then(|name| find_part_index(draft, name));
    let mut picked = current;
    let display = current.map_or(tr!("界面（顶层）"), |index| {
        draft.parts[index].name.as_str()
    });
    egui::ComboBox::from_id_salt(("map-interface-inspector-parent", index))
        .width(ui.available_width().max(0.0))
        .wrap_mode(egui::TextWrapMode::Truncate)
        .selected_text(display)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut picked, None, tr!("界面（顶层）"));
            for (parent, part) in draft.parts.iter().enumerate() {
                if can_move_to_parent(draft, index, Some(parent)) {
                    if ui
                        .add(
                            egui::Button::new(&part.name)
                                .selected(picked == Some(parent))
                                .truncate(),
                        )
                        .on_hover_text(format!(
                            "{} · {}",
                            part.name,
                            kind_label(field(part, "Type").unwrap_or(""))
                        ))
                        .clicked()
                    {
                        picked = Some(parent);
                        ui.close();
                    }
                }
            }
        })
        .response
        .accessible_name(tr!("父容器"));
    (picked != current).then_some(picked)
}

pub(super) fn can_move_to_parent(draft: &Draft, index: usize, parent: Option<usize>) -> bool {
    let Some(part) = draft.parts.get(index) else {
        return false;
    };
    let Some(parent) = parent else {
        return true;
    };
    let Some(container) = draft.parts.get(parent) else {
        return false;
    };
    if index == parent
        || !part.children.is_empty()
        || !field(part, "Type").is_some_and(is_leaf_kind)
        || !field(container, "Type").is_some_and(|kind| {
            kind.eq_ignore_ascii_case("Row") || kind.eq_ignore_ascii_case("Column")
        })
    {
        return false;
    }
    let mut cursor = Some(parent);
    let mut seen = HashSet::new();
    while let Some(ancestor) = cursor {
        if ancestor == index || !seen.insert(ancestor) {
            return false;
        }
        cursor = draft.parts[ancestor]
            .parent
            .as_deref()
            .and_then(|name| find_part_index(draft, name));
    }
    true
}

fn move_to_parent(draft: &mut Draft, index: usize, parent: Option<usize>) -> bool {
    if !can_move_to_parent(draft, index, parent) {
        return false;
    }
    let part = &draft.parts[index];
    let previous = part
        .parent
        .as_deref()
        .and_then(|name| find_part_index(draft, name));
    if previous == parent {
        return false;
    }
    let name = part.name.clone();
    let source = part.source_name.clone();
    let reference = source.clone().unwrap_or_else(|| name.clone());
    let new_parent = parent.map(|index| {
        draft.parts[index]
            .source_name
            .clone()
            .unwrap_or_else(|| draft.parts[index].name.clone())
    });
    let matches = |candidate: &String| {
        candidate.eq_ignore_ascii_case(&name)
            || source
                .as_deref()
                .is_some_and(|source| candidate.eq_ignore_ascii_case(source))
    };
    if let Some(previous) = previous {
        draft.parts[previous]
            .children
            .retain(|candidate| !matches(candidate));
    }
    draft.roots.retain(|candidate| !matches(candidate));
    if let Some(parent) = parent {
        draft.parts[parent].children.push(reference);
    } else {
        draft.roots.push(reference);
    }
    draft.parts[index].parent = new_parent;
    reorder_parts(draft);
    true
}

fn managed_field(key: &str, kind: &str) -> bool {
    ["Type", "X", "Y", "Width", "Height", "Hold", "Parts"]
        .iter()
        .any(|known| key.eq_ignore_ascii_case(known))
        || (matches!(kind, "button" | "text") && key.eq_ignore_ascii_case("Label"))
        || (matches!(kind, "button" | "image") && key.eq_ignore_ascii_case("Art"))
        || (kind == "text" && key.eq_ignore_ascii_case("Value"))
        || (kind == "button" && key.eq_ignore_ascii_case("Command"))
        || (matches!(kind, "row" | "column") && key.eq_ignore_ascii_case("Gap"))
}

fn reserved_key(key: &str) -> bool {
    [
        "Type", "X", "Y", "Width", "Height", "Hold", "Parts", "Label", "Art", "Value", "Command",
        "Gap",
    ]
    .iter()
    .any(|known| key.eq_ignore_ascii_case(known))
}

fn advanced(ui: &mut egui::Ui, part: &mut Part, kind: &str, index: usize) -> bool {
    let mut changed = false;
    egui::CollapsingHeader::new(tr!("高级 INI 字段"))
        .id_salt(("map-interface-inspector-advanced", index))
        .default_open(false)
        .show(ui, |ui| {
            let fields = part
                .fields
                .iter()
                .enumerate()
                .filter_map(|(index, (key, _))| (!managed_field(key, kind)).then_some(index))
                .collect::<Vec<_>>();
            let mut remove = None;
            for field_index in fields {
                ui.push_id(("map-interface-ini", index, field_index), |ui| {
                    let original = part.fields[field_index].0.clone();
                    let id = ui.make_persistent_id("key-buffer");
                    let mut key = ui
                        .ctx()
                        .data(|data| data.get_temp::<(String, String)>(id))
                        .filter(|(baseline, _)| *baseline == original)
                        .map_or_else(|| original.clone(), |(_, buffer)| buffer);
                    let mut response = None;
                    ui.horizontal(|ui| {
                        let width =
                            (ui.available_width() - 26.0 - ui.spacing().item_spacing.x).max(0.0);
                        response = Some(
                            ui.add_sized(
                                [width, 25.0],
                                egui::TextEdit::singleline(&mut key)
                                    .desired_width(0.0)
                                    .hint_text(tr!("字段名")),
                            )
                            .accessible_name(format!(
                                "{} {}",
                                tr!("INI 字段名"),
                                field_index + 1
                            )),
                        );
                        if ui
                            .add_sized([26.0, 25.0], egui::Button::new("×"))
                            .accessible_name(format!(
                                "{} {}",
                                tr!("删除 INI 字段"),
                                field_index + 1
                            ))
                            .on_hover_text(tr!("删除此 INI 字段"))
                            .clicked()
                        {
                            remove = Some(field_index);
                        }
                    });
                    let key_valid = !key.trim().is_empty()
                        && (!reserved_key(&key) || key.eq_ignore_ascii_case(&original))
                        && !part.fields.iter().enumerate().any(|(other, (name, _))| {
                            other != field_index && name.eq_ignore_ascii_case(key.trim())
                        })
                        && ra2_map_document::ini_edit::validate_target("VeraUI.Part", key.trim())
                            .is_ok();
                    if response.is_some_and(|response| response.changed()) {
                        let baseline = if key_valid {
                            part.fields[field_index].0 = key.trim().to_owned();
                            changed = true;
                            key.trim().to_owned()
                        } else {
                            original.clone()
                        };
                        ui.ctx()
                            .data_mut(|data| data.insert_temp(id, (baseline, key.clone())));
                    }
                    if !key_valid && !key.is_empty() {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(tr!("字段名无效、重复，或由上方表单管理。"))
                                    .small()
                                    .color(egui::Color32::from_rgb(235, 119, 119)),
                            )
                            .wrap(),
                        );
                    }
                    changed |= entry(
                        ui,
                        &mut part.fields[field_index].1,
                        &format!("{} {}", tr!("INI 字段值"), field_index + 1),
                        tr!("值"),
                    )
                    .changed();
                    ui.add_space(4.0);
                });
            }
            if let Some(index) = remove {
                part.fields.remove(index);
                changed = true;
            }
            if ui
                .button(tr!("添加字段"))
                .accessible_name(tr!("添加 INI 字段"))
                .clicked()
            {
                part.fields.push((String::new(), String::new()));
                changed = true;
            }
        });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passive_inspection_does_not_normalize_imported_out_of_range_geometry() {
        let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
        let original = Draft {
            roots: vec!["Imported".into()],
            parts: vec![Part {
                name: "Imported".into(),
                fields: [
                    ("Type", "Row"),
                    ("X", "200000"),
                    ("Y", "-200000"),
                    ("Width", "200000"),
                    ("Height", "200000"),
                    ("Gap", "200000"),
                ]
                .into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut harness = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
                set_selected_part(ctx, Some(0));
            })
            .with_accessibility_check(false)
            .with_size([360., 1400.])
            .build_ui_state(
                |ui, draft| {
                    show(ui, draft, None);
                },
                original.clone(),
            );
        harness.run();
        assert_eq!(
            harness.state(),
            &original,
            "merely selecting a component must not clamp or rewrite its source fields"
        );
    }
}
