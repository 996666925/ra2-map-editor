//! Object forms patch selected CSV columns and preserve every other byte.
use super::*;
use crate::i18n::tr;
use ra2_map_document::object_properties::{self, Kind};
use ra2_map_document::{startup_garrison, startup_owner};

impl Editor {
    pub fn check_property_draft(&mut self) -> bool {
        if !self.object_properties_dirty() {
            return true;
        }
        self.status = if self.property_error.is_empty() {
            tr!("请先完成属性输入；无效值需修正或取消本次输入。").into()
        } else {
            self.property_error.clone()
        };
        false
    }
    pub fn object_properties_dirty(&self) -> bool {
        let Some(r) = self.selected.and_then(|id| self.records.get(&id)) else {
            return false;
        };
        if r.section == "Waypoints" {
            return r.key.parse::<u32>().unwrap_or(0) != self.property_waypoint;
        }
        let f = r.fields();
        self.property_type != r.type_id()
            || self.property_derelict != r.derelict
            || self.doc.as_ref().is_some_and(|doc| {
                startup_owner::get(doc, r) != self.property_startup_owner
                    || startup_garrison::infantry(doc, r) != self.property_startup_garrison
            })
            || (!matches!(r.section.as_str(), "Terrain" | "Smudge")
                && (f.first() != Some(&self.property_owner)
                    || f.get(2).and_then(|n| n.parse().ok()).unwrap_or(256)
                        != self.property_health
                    || f.get(if r.section == "Infantry" { 7 } else { 5 })
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(0)
                        != self.property_facing
                    || self
                        .property_extra
                        .iter()
                        .any(|(index, v)| f.get(*index) != Some(v))))
    }
    pub fn select_from_canvas(&mut self, id: Option<u64>) -> bool {
        if self.selected != id && !self.check_property_draft() {
            return false;
        }
        if self.selected != id {
            self.select(id);
        }
        true
    }
    pub fn select(&mut self, id: Option<u64>) {
        self.selected = id;
        self.property_error.clear();
        self.property_completion = Default::default();
        self.property_extra.clear();
        self.property_startup_owner = None;
        self.property_startup_garrison = None;
        self.property_derelict = false;
        if let Some(r) = id.and_then(|id| self.records.get(&id)) {
            self.property_startup_owner =
                self.doc.as_ref().and_then(|doc| startup_owner::get(doc, r));
            self.property_startup_garrison = self
                .doc
                .as_ref()
                .and_then(|doc| startup_garrison::infantry(doc, r));
            self.property_derelict = r.derelict;
            let f = r.fields();
            self.property_owner = f.first().cloned().unwrap_or_default();
            self.property_type = r.type_id();
            self.property_waypoint = r.key.parse().unwrap_or(0);
            self.property_health = f.get(2).and_then(|f| f.parse().ok()).unwrap_or(256);
            self.property_facing = f
                .get(if r.section == "Infantry" { 7 } else { 5 })
                .and_then(|f| f.parse().ok())
                .unwrap_or(0);
            for field in object_properties::fields(&r.section) {
                if let Some(value) = f.get(field.index) {
                    self.property_extra.insert(field.index, value.clone());
                }
            }
        }
    }
    pub fn finish_property_edit(&mut self, ctx: &egui::Context, scene: &MapScene) {
        self.finish_property_edit_inner(ctx, scene, false);
    }
    pub fn finish_property_for_save(&mut self, ctx: &egui::Context, scene: &MapScene) {
        self.finish_property_edit_inner(ctx, scene, true);
    }
    fn finish_property_edit_inner(&mut self, ctx: &egui::Context, scene: &MapScene, save: bool) {
        if !self.stroking
            && self.object_properties_dirty()
            && (save
                || ctx.input(|i| i.viewport().close_requested())
                || self.property_completion.ready(ctx))
            && let Some((id, record)) = self
                .selected
                .and_then(|id| self.records.get(&id).cloned().map(|r| (id, r)))
        {
            match self.apply_object_properties(scene, &record, id) {
                Ok(()) => self.status = tr!("属性已自动生效，可撤销。").into(),
                Err(error) => {
                    self.property_error = tr!("尚未生效：{error}", error = format!("{error:#}"));
                    self.status = self.property_error.clone();
                }
            }
        }
        self.property_completion.observe(ctx);
    }
    pub(super) fn houses(&self, scene: &MapScene) -> Vec<String> {
        let mut houses = BTreeSet::from(["Neutral".to_owned(), "Special".to_owned()]);
        if let Some(doc) = &self.doc {
            houses.extend(ra2_map_document::mission::ids(
                doc,
                ra2_map_document::mission::Kind::House,
            ));
            for r in self.records.values().filter(|r| {
                matches!(
                    r.section.as_str(),
                    "Structures" | "Units" | "Infantry" | "Aircraft"
                )
            }) {
                if let Some(owner) = r.fields().first() {
                    houses.insert(owner.clone());
                }
            }
        }
        for name in scene
            .catalog
            .rules
            .section_or_empty("Countries")
            .registry_ids()
        {
            houses.insert(name.to_owned());
        }
        houses.into_iter().filter(|s| !s.is_empty()).collect()
    }
    pub(super) fn house_picker(ui: &mut egui::Ui, id: &str, value: &mut String, houses: &[String]) {
        egui::ComboBox::from_id_salt(id)
            .selected_text(value.as_str())
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for house in houses {
                    ui.selectable_value(value, house.clone(), house);
                }
            })
            .response
            .accessible_name(tr!("所属方"));
        let choices: Vec<_> = houses
            .iter()
            .map(|house| (house.clone(), house.clone()))
            .collect();
        crate::completion::reference(
            ui,
            ui.make_persistent_id((id, "text")),
            value,
            &choices,
            tr!("所属方 ID"),
            ui.available_width(),
        );
    }
    pub(super) fn apply_object_properties(
        &mut self,
        scene: &MapScene,
        r: &Record,
        id: u64,
    ) -> Result<()> {
        if r.section == "Waypoints" {
            self.doc
                .as_mut()
                .context(tr!("没有地图"))?
                .renumber_waypoint(id, self.property_waypoint)?;
            self.commit(scene, "修改航点编号");
            self.select(Some(id));
            // Clicking a marker arms move mode; completing a property edit
            // ends that preview so Ctrl+Z immediately undoes the renumbering.
            if self.tool == Tool::Move {
                self.cancel_active(scene);
            }
            return Ok(());
        }
        if self.property_type != r.type_id() {
            ensure!(
                scene
                    .catalog
                    .object_types
                    .get(&r.section)
                    .is_some_and(|types| types.contains(&self.property_type)),
                tr!("对象类型不在当前目录中")
            );
        }
        let old = r.fields();
        let mut edits = Vec::new();
        let type_index = if matches!(r.section.as_str(), "Terrain" | "Smudge") {
            0
        } else {
            1
        };
        if old.get(type_index) != Some(&self.property_type) {
            edits.push((type_index, self.property_type.clone()));
        }
        if !matches!(r.section.as_str(), "Terrain" | "Smudge" | "Waypoints") {
            ensure!(
                old.first() == Some(&self.property_owner)
                    || (!self.property_owner.is_empty()
                        && self
                            .property_owner
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_')),
                tr!("所属方必须是 ASCII ID")
            );
            for (index, value) in [
                (0, self.property_owner.clone()),
                (2, self.property_health.to_string()),
                (
                    if r.section == "Infantry" { 7 } else { 5 },
                    self.property_facing.to_string(),
                ),
            ] {
                if old.get(index).is_none_or(|v| *v != value) {
                    edits.push((index, value));
                }
            }
            for field in object_properties::fields(&r.section) {
                if let Some(value) = self.property_extra.get(&field.index)
                    && old.get(field.index) != Some(value)
                {
                    match field.kind {
                        Kind::Number(min, max) => {
                            let n = value.parse::<i32>().context(tr!("属性必须为整数"))?;
                            ensure!(
                                (min..=max).contains(&n),
                                "{}",
                                tr!("{arg0} 超出范围", arg0 = crate::i18n::text(field.name))
                            );
                        }
                        Kind::Flag => {
                            ensure!(
                                matches!(value.as_str(), "0" | "1"),
                                tr!("布尔标志须为 0 或 1")
                            )
                        }
                        Kind::Text => {
                            if field.index == 6 && r.section != "Structures" {
                                ensure!(value.eq_ignore_ascii_case("None") || vera20k_core::rules::mission_data::MissionType::from_map_name(value).is_some(),tr!("初始任务名称无效"));
                            }
                        }
                    }
                    edits.push((field.index, value.clone()));
                }
            }
        }
        let mut changed = r.patched(&edits)?;
        changed.derelict = r.section == "Structures" && self.property_derelict;
        let doc = self.doc.as_mut().context(tr!("没有地图"))?;
        let geometry_changed = edits.iter().any(|(index, _)| {
            *index == type_index
                || (r.section == "Infantry" && matches!(index, 5 | 11))
                || (r.section == "Units" && *index == 10)
        });
        if geometry_changed {
            ra2_map_scene::placement::validate(
                doc,
                scene,
                std::slice::from_ref(&changed),
                &BTreeSet::from([id]),
                self.allow_overlap,
                &BTreeMap::new(),
            )?;
        }
        let startup_changed = startup_owner::get(doc, r) != self.property_startup_owner;
        let garrison_changed = startup_garrison::infantry(doc, r) != self.property_startup_garrison
            || (self.property_startup_garrison.is_some() && r.type_id() != self.property_type);
        let garrison = if garrison_changed {
            self.property_startup_garrison
                .as_deref()
                .map(|infantry| -> Result<_> {
                    let count = garrison_capacity(scene, &self.property_type)
                        .context(tr!("这类建筑没有可用的驻军容量"))?;
                    ensure!(
                        can_garrison(scene, infantry),
                        tr!("请选择具有驻军能力的步兵")
                    );
                    Ok((infantry, count))
                })
                .transpose()?
        } else {
            None
        };
        let mut wall_cells = BTreeSet::new();
        if self.auto_walls && r.section == "Structures" {
            wall_cells.extend(ra2_map_scene::placement::footprint(scene, r)?);
            wall_cells.extend(ra2_map_scene::placement::footprint(scene, &changed)?);
        }
        doc.atomic(|doc| {
            if garrison_changed && garrison.is_none() {
                startup_garrison::set(doc, id, None)?;
            }
            doc.set(Target::Record(id), Some(Value::Record(changed)))?;
            if startup_changed {
                startup_owner::set(doc, id, self.property_startup_owner)?;
            }
            if garrison_changed && garrison.is_some() {
                startup_garrison::set(doc, id, garrison)?;
            }
            if !wall_cells.is_empty() {
                terrain_tools::connect_walls(doc, scene, &wall_cells)?;
            }
            Ok(())
        })?;
        self.commit(scene, "修改对象属性");
        self.select(Some(id));
        Ok(())
    }
    fn garrison_properties(&mut self, ui: &mut egui::Ui, scene: &MapScene, record: &Record) {
        let Some(doc) = &self.doc else { return };
        if startup_garrison::has_legacy_script(doc, record)
            && ui
                .add_enabled(
                    !self.object_properties_dirty(),
                    egui::Button::new(tr!("更新驻军脚本")),
                )
                .clicked()
        {
            let result = startup_garrison::update_legacy_script(self.doc.as_mut().unwrap(), record);
            match result {
                Ok(true) => self.commit(scene, tr!("更新驻军脚本")),
                Ok(false) => {}
                Err(error) => self.property_error = format!("{error:#}"),
            }
        }
        let count = garrison_capacity(scene, &self.property_type);
        if count.is_none() && self.property_startup_garrison.is_none() {
            return;
        }
        let mut enabled = self.property_startup_garrison.is_some();
        let candidates = scene.catalog.object_types.get("Infantry");
        let default = candidates.and_then(|types| {
            ["E1", "E2"]
                .into_iter()
                .find(|id| can_garrison(scene, id))
                .or_else(|| {
                    types
                        .iter()
                        .map(String::as_str)
                        .find(|id| can_garrison(scene, id))
                })
        });
        let can_enable = count.is_some()
            && default.is_some()
            && self.property_startup_owner.is_none_or(|slot| slot < 8);
        if ui
            .add_enabled(
                enabled || can_enable,
                egui::Checkbox::new(&mut enabled, tr!("开局派兵驻满")),
            )
            .changed()
        {
            self.property_startup_garrison = if enabled {
                default.map(str::to_owned)
            } else {
                None
            };
        }
        if let Some(infantry) = &mut self.property_startup_garrison {
            let label = |id: &str| {
                if crate::i18n::selected_language() == crate::i18n::Language::Chinese {
                    let name = scene.catalog.object_name_zh(id);
                    if name != id {
                        return format!("{name} · {id}");
                    }
                }
                scene.catalog.object_label(id).into_owned()
            };
            egui::ComboBox::from_id_salt("startup-garrison-infantry")
                .selected_text(label(infantry))
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for id in candidates
                        .into_iter()
                        .flatten()
                        .filter(|id| can_garrison(scene, id))
                    {
                        ui.selectable_value(infantry, id.clone(), label(id));
                    }
                })
                .response
                .accessible_name(tr!("驻军步兵"));
            if let Some(count) = count {
                ui.small(tr!(
                    "开局派出 {count} 名步兵，按原版规则进入附近可驻军建筑。",
                    count = count
                ));
            }
        }
    }

    pub fn selection_properties(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        let Some(r) = self.selected.and_then(|id| self.records.get(&id).cloned()) else {
            return;
        };
        let type_id = r.type_id();
        crate::ui_theme::field(
            ui,
            tr!("对象类型"),
            if r.section == "Waypoints" {
                std::borrow::Cow::Borrowed(type_id.as_str())
            } else {
                scene.catalog.object_label(&type_id)
            },
        );
        crate::ui_theme::field(ui, tr!("记录编号"), &r.key);
        if let Some(at) = r.cell() {
            crate::ui_theme::field(ui, tr!("坐标"), format!("{}, {}", at[0], at[1]));
        }
        ui.small(tr!(
            "修改自动生效；文本按回车或移开焦点，数值拖动松手后生效。Ctrl+Z 撤销。"
        ));
        if r.section == "Waypoints" {
            crate::form_edit::number(
                ui,
                egui::DragValue::new(&mut self.property_waypoint)
                    .range(0..=ra2_map_document::mission::schema::MAX_WAYPOINT_INDEX)
                    .prefix(tr!("航点编号  ")),
                tr!("航点编号"),
            );
            ui.small(tr!("仅修改航点编号；请同步检查出生点和任务中的航点引用。"));
        } else {
            ui.label(tr!("类型"));
            let types: Vec<_> = scene
                .catalog
                .object_types
                .get(&r.section)
                .into_iter()
                .flatten()
                .map(|id| (id.clone(), scene.catalog.object_label(id).into_owned()))
                .collect();
            crate::completion::reference(
                ui,
                ui.make_persistent_id("object-type"),
                &mut self.property_type,
                &types,
                tr!("对象类型 ID"),
                ui.available_width(),
            );
            ui.small(scene.catalog.object_name(&self.property_type));
            if !matches!(r.section.as_str(), "Terrain" | "Smudge") {
                let houses = self.houses(scene);
                ui.label(tr!("所属方"));
                ui.add_enabled_ui(self.property_startup_owner.is_none(), |ui| {
                    Self::house_picker(ui, "object-owner", &mut self.property_owner, &houses);
                });
                if let Some(doc) = &self.doc {
                    ui.label(tr!("开局交给"));
                    ui.add_enabled_ui(startup_owner::available(doc, &r), |ui| {
                        egui::ComboBox::from_id_salt("object-startup-owner")
                            .selected_text(self.property_startup_owner.map_or_else(
                                || tr!("保持所属方").into(),
                                |slot| tr!("航点 {slot} 的玩家", slot = slot),
                            ))
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.property_startup_owner,
                                    None,
                                    tr!("保持所属方"),
                                );
                                for slot in ra2_map_document::player_starts::from_document(doc) {
                                    ui.selectable_value(
                                        &mut self.property_startup_owner,
                                        Some(slot),
                                        tr!("航点 {slot} 的玩家", slot = slot),
                                    );
                                }
                            })
                            .response
                            .accessible_name(tr!("开局交给"));
                    });
                    if startup_owner::available(doc, &r) {
                        ui.small(tr!("开局由中立方转交给该起点的玩家或电脑；无人使用时保持中立。支持航点 0～119；扩展起点需配置地图出生点数量。"));
                    } else {
                        ui.small(tr!("对象已有关联标签，请通过任务触发器设置开局归属。"));
                    }
                }
                if r.section == "Structures" && self.property_type == type_id {
                    self.garrison_properties(ui, scene, &r);
                    ui.checkbox(&mut self.property_derelict, tr!("VERA 废弃建筑"))
                        .on_hover_text(tr!("保留随机地图废弃建筑身份，使占领后的兵营按 VERA 规则恢复生产；此标记不改变所属方或初始生命。"));
                }
                ui.add(egui::Slider::new(&mut self.property_health, 0..=256).text(tr!("生命")));
                ui.add(egui::Slider::new(&mut self.property_facing, 0..=255).text(tr!("朝向")));
                egui::CollapsingHeader::new(tr!("分类属性"))
                    .default_open(true)
                    .show(ui, |ui| {
                        for field in object_properties::fields(&r.section) {
                            if Some(field.index) == startup_owner::tag_column(&r.section)
                                && self
                                    .doc
                                    .as_ref()
                                    .is_some_and(|doc| startup_owner::get(doc, &r).is_some())
                            {
                                ui.label(tr!("关联标签：由开局归属自动管理"));
                                continue;
                            }
                            let Some(value) = self.property_extra.get_mut(&field.index) else {
                                continue;
                            };
                            match field.kind {
                                Kind::Flag => {
                                    let mut enabled = value.parse::<i32>().is_ok_and(|n| n != 0);
                                    if ui
                                        .checkbox(&mut enabled, crate::i18n::text(field.name))
                                        .changed()
                                    {
                                        *value = if enabled { "1" } else { "0" }.into();
                                    }
                                }
                                Kind::Number(min, max) => {
                                    let mut n = value.parse::<i32>().unwrap_or(min);
                                    if crate::form_edit::number(
                                        ui,
                                        egui::DragValue::new(&mut n)
                                            .range(min..=max)
                                            .prefix(format!("{}  ", crate::i18n::text(field.name))),
                                        crate::i18n::text(field.name),
                                    )
                                    .changed()
                                    {
                                        *value = n.to_string();
                                    }
                                }
                                Kind::Text => {
                                    ui.label(crate::i18n::text(field.name));
                                    ui.text_edit_singleline(value)
                                        .accessible_name(crate::i18n::text(field.name));
                                }
                            }
                        }
                    });
            }
            ui.checkbox(&mut self.allow_overlap, tr!("允许对象重叠"));
        }
        self.finish_property_edit(ui.ctx(), scene);
        if !self.property_error.is_empty() {
            ui.colored_label(crate::ui_theme::ACCENT, &self.property_error);
        }
        if r.section != "Waypoints"
            && ui
                .add_enabled(
                    !self.object_properties_dirty(),
                    egui::Button::new(tr!("克隆对象  Ctrl+D")),
                )
                .on_disabled_hover_text(tr!("请先完成或取消当前属性输入。"))
                .clicked()
        {
            self.tool = Tool::Clone;
        }
        if ui.button(tr!("删除选中对象 / 航点")).clicked() {
            self.delete(scene);
        }
    }
}

fn garrison_capacity(scene: &MapScene, id: &str) -> Option<u16> {
    let rules = scene.catalog.rules.section(id)?;
    let count = rules.read_int("MaxNumberOccupants", 0);
    (rules.read_bool("CanBeOccupied", false)
        && (1..=i32::from(startup_garrison::MAX_COUNT)).contains(&count))
    .then_some(count as u16)
}

fn can_garrison(scene: &MapScene, id: &str) -> bool {
    scene
        .catalog
        .object_types
        .get("Infantry")
        .is_some_and(|types| types.iter().any(|kind| kind == id))
        && scene
            .catalog
            .rules
            .section_or_empty(id)
            .read_bool("Occupier", false)
}
