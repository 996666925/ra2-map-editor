//! Region interaction and overlays; document transforms and placement rules live below app.
use super::*;
use crate::i18n::tr;
use ra2_map_document::region::{self, Clipboard, RegionLayers};
use ra2_map_scene::placement;
use vera20k_core::map::cell_index::MAX_CELL_SIDE;

#[derive(Clone, Copy, Default, PartialEq)]
enum SelectionOp {
    #[default]
    Replace,
    Add,
    Subtract,
}
#[derive(Default)]
pub(super) struct RegionEdit {
    pub cells: BTreeSet<Cell>,
    pub(super) clipboard: Option<Clipboard>,
    pub layers: RegionLayers,
    custom: bool,
    op: SelectionOp,
    drag: Option<SelectionDrag>,
    input_op: Option<SelectionOp>,
    revision: u64,
    preview: Option<Preview>,
}
struct SelectionDrag {
    start: Cell,
    last: Cell,
    before: BTreeSet<Cell>,
    op: SelectionOp,
    custom: bool,
}

type PreviewGeometry = (
    Vec<(Cell, u8)>,
    Vec<PreviewRecord>,
    Vec<(Cell, crate::document::TerrainValue)>,
);
struct Preview {
    key: String,
    cells: Vec<(Cell, u8)>,
    records: Vec<PreviewRecord>,
    ground: Vec<(Cell, crate::document::TerrainValue)>,
    error: Option<String>,
}
struct PreviewRecord {
    record: Record,
    at: Cell,
    ground: crate::document::TerrainValue,
    overlay: u8,
    world_z: i32,
}

fn clear_tile(scene: &MapScene) -> i32 {
    scene
        .palette
        .tile_ids
        .and_then(|ids| u16::try_from(ids.clear).ok())
        .and_then(|id| scene.catalog.raw_tiles.get(&id))
        .copied()
        .unwrap_or(0)
}

impl RegionEdit {
    fn dimensions(&self) -> Option<[usize; 2]> {
        let mut cells = self.cells.iter();
        let &[x, y] = cells.next()?;
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (x, x, y, y);
        for &[x, y] in cells {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        Some([
            usize::from(max_x - min_x) + 1,
            usize::from(max_y - min_y) + 1,
        ])
    }

    pub(super) fn invalidate_preview(&mut self) {
        self.preview = None;
        self.revision += 1;
    }
    pub fn cancel(&mut self) {
        self.input_op = None;
        if let Some(drag) = self.drag.take() {
            self.cells = drag.before;
        }
        self.preview = None;
        self.revision += 1;
    }
}
#[derive(Clone, Copy)]
pub(super) enum Action {
    Copy,
    Cut,
    Paste,
    Move,
    Delete,
    Clone,
}
impl Editor {
    pub fn region_modifiers(&mut self, modifiers: egui::Modifiers) {
        self.region.input_op = if modifiers.alt {
            Some(SelectionOp::Subtract)
        } else if modifiers.shift {
            Some(SelectionOp::Add)
        } else {
            None
        };
    }
    pub(super) fn region_action(&mut self, scene: &MapScene, action: Action) {
        if !self.check_property_draft() {
            return;
        }
        if self.stroking {
            self.status = tr!("请先完成当前操作").into();
            return;
        }
        let result = (|| -> Result<()> {
            if matches!(action, Action::Clone) {
                ensure!(self.selected.is_some(), tr!("请先选择要克隆的对象"));
                self.activate_tool(Tool::Clone);
                return Ok(());
            }
            if matches!(action, Action::Paste) {
                ensure!(self.region.clipboard.is_some(), tr!("请先复制区域"));
                self.tool = Tool::Paste;
                return Ok(());
            }
            ensure!(!self.region.cells.is_empty(), tr!("请先框选区域"));
            if matches!(action, Action::Move) {
                self.tool = Tool::RegionMove;
                return Ok(());
            }
            let offset = self.symmetry_offset(scene);
            let doc = self.doc.as_mut().context(tr!("没有可编辑地图"))?;
            let clip = Clipboard::capture(
                doc,
                &self.region.cells,
                self.region
                    .layers
                    .visible(self.layers)
                    .with_cell_tags_visible(self.task_labels),
            )?;
            if matches!(action, Action::Copy | Action::Cut) {
                self.region.clipboard = Some(clip.clone());
            }
            if matches!(action, Action::Cut | Action::Delete) {
                self.pending_symmetry = Some((self.symmetry, offset, Tool::Erase));
                let clear = clear_tile(scene);
                let mut wall_cells = self.region.cells.clone();
                if self.auto_walls {
                    for (_, record) in clip
                        .records
                        .iter()
                        .filter(|(_, r)| r.section == "Structures")
                    {
                        wall_cells.extend(placement::footprint(scene, record)?);
                    }
                }
                doc.atomic(|doc| {
                    region::clear(doc, &clip, clear)?;
                    if clip.layers.terrain && self.auto_lat {
                        terrain_tools::recalculate(doc, scene, &self.region.cells)?;
                    }
                    if (clip.layers.overlays || clip.layers.includes("Structures"))
                        && self.auto_walls
                    {
                        terrain_tools::connect_walls(doc, scene, &wall_cells)?;
                    }
                    Ok(())
                })?;
                self.commit(
                    scene,
                    if matches!(action, Action::Cut) {
                        tr!("剪切区域")
                    } else {
                        tr!("删除区域")
                    },
                );
            }
            self.status = tr!(
                "{arg0} 格、{arg1} 个对象{arg2}",
                arg0 = clip.cells.len(),
                arg1 = clip.records.len(),
                arg2 = if matches!(action, Action::Copy | Action::Cut) {
                    tr!("已复制；Ctrl+V 后点击目标位置")
                } else {
                    tr!("已删除")
                }
            );
            Ok(())
        })();
        if let Err(e) = result {
            self.pending_symmetry = None;
            self.status = format!("{e:#}");
        }
        self.region.preview = None;
        self.region.revision += 1;
    }
    fn paste_region(&mut self, scene: &MapScene, at: Cell, moving: bool) -> Result<()> {
        let doc = self.doc.as_mut().context(tr!("没有可编辑地图"))?;
        let mut clip = if moving {
            Clipboard::capture(
                doc,
                &self.region.cells,
                self.region
                    .layers
                    .visible(self.layers)
                    .with_cell_tags_visible(self.task_labels),
            )?
        } else {
            self.region
                .clipboard
                .as_ref()
                .context(tr!("请先复制区域"))?
                .clone()
        };
        clip.layers.cell_tags &= self.task_labels;
        let plan = clip.plan(doc, at)?;
        let ignored = if moving {
            clip.records.iter().map(|(id, _)| *id).collect()
        } else {
            BTreeSet::new()
        };
        let records: Vec<_> = plan.records.iter().map(|(_, r)| r.clone()).collect();
        let ground = plan
            .cells
            .iter()
            .filter_map(|c| c.terrain.map(|v| (c.at, v)))
            .collect();
        placement::validate(doc, scene, &records, &ignored, self.allow_overlap, &ground)?;
        let clear = clear_tile(scene);
        let mut touched: BTreeSet<_> = plan.cells.iter().map(|c| c.at).collect();
        if moving {
            touched.extend(clip.cells.iter().map(|c| c.at));
        }
        if self.auto_walls {
            for (_, record) in clip
                .records
                .iter()
                .chain(&plan.records)
                .filter(|(_, r)| r.section == "Structures")
            {
                touched.extend(placement::footprint(scene, record)?);
            }
        }
        doc.atomic(|doc| {
            if moving {
                region::clear(doc, &clip, clear)?;
            }
            plan.apply(doc, !moving)?;
            if clip.layers.terrain && self.auto_lat {
                terrain_tools::recalculate(doc, scene, &touched)?;
            }
            if (clip.layers.overlays || clip.layers.includes("Structures")) && self.auto_walls {
                terrain_tools::connect_walls(doc, scene, &touched)?;
            }
            Ok(())
        })?;
        self.feedback = touched;
        if moving {
            self.region.cells = plan.cells.iter().map(|c| c.at).collect();
            self.tool = Tool::Region;
        }
        self.selected = None;
        self.commit(
            scene,
            if moving {
                tr!("移动区域")
            } else {
                tr!("粘贴区域")
            },
        );
        self.region.preview = None;
        self.region.revision += 1;
        self.status = tr!("区域操作完成，可整笔撤销").into();
        Ok(())
    }
    pub(super) fn region_pointer(
        &mut self,
        scene: &MapScene,
        at: Option<Cell>,
        press: bool,
        down: bool,
        release: bool,
    ) -> bool {
        if matches!(self.tool, Tool::Paste | Tool::RegionMove) && self.region.drag.is_none() {
            if press
                && let Some(at) = at
                && let Err(e) = self.paste_region(scene, at, self.tool == Tool::RegionMove)
            {
                self.status = tr!("未修改：{e}", e = format!("{:#}", e));
            }
            return true;
        }
        if self.tool != Tool::Region && self.region.drag.is_none() {
            return false;
        }
        if press && let Some(at) = at {
            self.select(None);
            let op = self.region.input_op.take().unwrap_or(self.region.op);
            self.region.drag = Some(SelectionDrag {
                start: at,
                last: at,
                before: self.region.cells.clone(),
                op,
                custom: self.region.custom,
            });
            if op == SelectionOp::Replace {
                self.region.cells.clear();
            }
            self.stroking = true;
        }
        if let Some(SelectionDrag {
            start,
            last,
            before,
            op,
            custom,
        }) = self.region.drag.as_mut()
            && let Some(at) = at
            && let Some(doc) = self.doc.as_ref()
            && (press || *last != at)
        {
            if !*custom {
                self.region.cells = if *op == SelectionOp::Replace {
                    BTreeSet::new()
                } else {
                    before.clone()
                };
            }
            let mut select = |cell| {
                if doc.contains_cell(cell) {
                    if *op == SelectionOp::Subtract {
                        self.region.cells.remove(&cell);
                    } else {
                        self.region.cells.insert(cell);
                    }
                }
            };
            if *custom {
                cell_line(*last, at).into_iter().for_each(select);
            } else {
                for x in start[0].min(at[0])..=start[0].max(at[0]) {
                    for y in start[1].min(at[1])..=start[1].max(at[1]) {
                        select([x, y]);
                    }
                }
            }
            *last = at;
            self.region.revision += 1;
        }
        if self.region.drag.is_some() && (release || !down) {
            self.region.drag = None;
            self.stroking = false;
            self.status = tr!(
                "已选 {arg0} 格；Ctrl+C 复制，Ctrl+X 剪切，Delete 删除所选层",
                arg0 = self.region.cells.len()
            );
        }
        true
    }
    pub(super) fn region_options(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        let count = self.region.cells.len();
        if let Some([length, width]) = self.region.dimensions() {
            ui.label(tr!(
                "选区：{count} 格（长 {length} × 宽 {width}）",
                count = count,
                length = length,
                width = width,
            ));
        } else {
            ui.label(tr!("选区：{arg0} 格", arg0 = count));
        }
        ui.horizontal_wrapped(|ui| {
            for (label, action) in [
                (tr!("复制"), Action::Copy),
                (tr!("剪切"), Action::Cut),
                (tr!("粘贴"), Action::Paste),
                (tr!("移动"), Action::Move),
                (tr!("删除"), Action::Delete),
            ] {
                let enabled = !self.stroking
                    && if matches!(action, Action::Paste) {
                        self.region.clipboard.is_some()
                    } else {
                        !self.region.cells.is_empty()
                    };
                if ui
                    .add_enabled(enabled, egui::Button::new(label))
                    .on_disabled_hover_text(tr!(
                        "先框选区域；粘贴需要已复制的区域。拖动中请先松开鼠标。"
                    ))
                    .clicked()
                {
                    self.region_action(scene, action);
                    if matches!(action, Action::Copy | Action::Cut) {
                        self.export_region_clipboard(ui.ctx());
                    }
                }
            }
        });
        if self.tool == Tool::Region {
            if scene.palette.supports_ice {
                ui.horizontal_wrapped(|ui| {
                    for (enabled, label) in [
                        (true, tr!("标记冰层生长")),
                        (false, tr!("清除冰层生长标记")),
                    ] {
                        if ui
                            .add_enabled(!self.stroking && count > 0, egui::Button::new(label))
                            .clicked()
                            && self.check_property_draft()
                            && let Some(doc) = &mut self.doc
                        {
                            match region::set_ice_growth(doc, &self.region.cells, enabled) {
                                Ok(()) => self.commit(scene, label),
                                Err(error) => self.status = error.to_string(),
                            }
                        }
                    }
                });
            }
            ui.small(tr!(
                "按住 Shift 添加选区，Alt 减选；松开后恢复下方选择方式。"
            ));
            ui.checkbox(&mut self.region.custom, tr!("自定义选区（拖动涂选）"));
            egui::ComboBox::from_id_salt("selection-op")
                .selected_text(match self.region.op {
                    SelectionOp::Replace => tr!("重新选择"),
                    SelectionOp::Add => tr!("添加选区"),
                    SelectionOp::Subtract => tr!("减去选区"),
                })
                .show_ui(ui, |ui| {
                    for (op, name) in [
                        (SelectionOp::Replace, tr!("重新选择")),
                        (SelectionOp::Add, tr!("添加选区")),
                        (SelectionOp::Subtract, tr!("减去选区")),
                    ] {
                        ui.selectable_value(&mut self.region.op, op, name);
                    }
                });
        }
        egui::CollapsingHeader::new(tr!("参与操作的数据层"))
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.region.layers.terrain, tr!("地形与高度"));
                    ui.add_enabled(
                        self.layers[0],
                        egui::Checkbox::new(&mut self.region.layers.overlays, tr!("覆盖物 / 资源")),
                    );
                });
                for (flags, names) in self.region.layers.objects.chunks_mut(2).zip([
                    [tr!("建筑"), tr!("车辆")],
                    [tr!("步兵"), tr!("飞机")],
                    [tr!("树木"), tr!("污迹")],
                ]) {
                    ui.horizontal(|ui| {
                        for (flag, name) in flags.iter_mut().zip(names) {
                            ui.add_enabled(self.layers[1], egui::Checkbox::new(flag, name));
                        }
                    });
                }
                ui.add_enabled(
                    self.task_labels,
                    egui::Checkbox::new(
                        &mut self.region.layers.cell_tags,
                        tr!("格子标签（共享标签引用）"),
                    ),
                );
                ui.small(tr!(
                    "标签层开启时，目的选区的格子标签会被剪贴板内容替换，包括空标签格。"
                ));
                ui.add_enabled(
                    self.layers[2],
                    egui::Checkbox::new(
                        &mut self.region.layers.waypoints,
                        tr!("航点（复制时生成新编号）"),
                    ),
                );
            });
        ui.small(tr!("隐藏图层不参与选区操作。对象按锚点归入选区。"));
        ui.checkbox(&mut self.allow_overlap, tr!("允许对象重叠"));
        if let Some(clip) = &self.region.clipboard {
            ui.small(tr!(
                "剪贴板：{arg0} 格 / {arg1} 个对象",
                arg0 = clip.cells.len(),
                arg1 = clip.records.len()
            ));
        }
        if let Some(error) = self.region.preview.as_ref().and_then(|p| p.error.as_ref()) {
            ui.colored_label(Color32::LIGHT_RED, error);
        }
        if matches!(self.tool, Tool::Paste | Tool::RegionMove) {
            ui.small(tr!("鼠标对齐选区的最小坐标角，点击放置；Esc 退出。"));
        }
    }
    fn make_preview(&self, scene: &MapScene, at: Cell) -> Result<PreviewGeometry> {
        let doc = self.doc.as_ref().context(tr!("没有地图"))?;
        if matches!(self.tool, Tool::Paste | Tool::RegionMove) {
            let mut clip = if self.tool == Tool::RegionMove {
                Clipboard::capture(
                    doc,
                    &self.region.cells,
                    self.region
                        .layers
                        .visible(self.layers)
                        .with_cell_tags_visible(self.task_labels),
                )?
            } else {
                self.region
                    .clipboard
                    .as_ref()
                    .context(tr!("请先复制区域"))?
                    .clone()
            };
            clip.layers.cell_tags &= self.task_labels;
            let plan = clip.plan(doc, at)?;
            let records: Vec<_> = plan.records.iter().map(|(_, r)| r.clone()).collect();
            let ground = plan
                .cells
                .iter()
                .filter_map(|c| c.terrain.map(|v| (c.at, v)))
                .collect();
            let ignored = if self.tool == Tool::RegionMove {
                clip.records.iter().map(|(id, _)| *id).collect()
            } else {
                BTreeSet::new()
            };
            placement::validate(doc, scene, &records, &ignored, self.allow_overlap, &ground)?;
            let mut cells: Vec<_> = plan
                .cells
                .iter()
                .map(|c| {
                    (
                        c.at,
                        c.terrain
                            .unwrap_or_else(|| terrain_tools::value(doc, scene, c.at))
                            .level,
                    )
                })
                .collect();
            for r in &records {
                for at in placement::footprint(scene, r)? {
                    cells.push((
                        at,
                        ground
                            .get(&at)
                            .copied()
                            .unwrap_or_else(|| terrain_tools::value(doc, scene, at))
                            .level,
                    ));
                }
            }
            let mut overlays = BTreeMap::new();
            let mut cleared_ground = BTreeMap::new();
            if self.tool == Tool::RegionMove {
                let clear = clear_tile(scene);
                cleared_ground.extend(clip.cells.iter().filter_map(|cell| {
                    cell.terrain.map(|v| {
                        (
                            cell.at,
                            crate::document::TerrainValue {
                                tile: clear,
                                sub: 0,
                                ..v
                            },
                        )
                    })
                }));
                overlays.extend(
                    clip.cells
                        .iter()
                        .filter(|cell| cell.overlay.is_some())
                        .map(|cell| (cell.at, 255)),
                );
            }
            overlays.extend(
                plan.cells
                    .iter()
                    .filter_map(|cell| cell.overlay.map(|(id, _)| (cell.at, id))),
            );
            let terrain_at = |at| {
                doc.check_cell(at).ok()?;
                Some(
                    ground
                        .get(&at)
                        .or_else(|| cleared_ground.get(&at))
                        .copied()
                        .unwrap_or_else(|| terrain_tools::value(doc, scene, at)),
                )
            };
            let overlay_at = |at| {
                overlays
                    .get(&at)
                    .copied()
                    .unwrap_or_else(|| doc.overlay(at).0)
            };
            let records = records
                .into_iter()
                .filter_map(|record| {
                    let at = record.cell()?;
                    let ground = terrain_at(at)?;
                    let world_z = terrain_tools::preview_region_object_world_z(
                        scene,
                        at,
                        ra2_map_scene::visual::object_on_bridge(&record),
                        terrain_at,
                        overlay_at,
                    );
                    Some(PreviewRecord {
                        record,
                        at,
                        ground,
                        overlay: overlay_at(at),
                        world_z,
                    })
                })
                .collect();
            return Ok((cells, records, ground.into_iter().collect()));
        }
        let (record, ignored) = if self.tool == Tool::Place {
            let value = if self.section == "Terrain" {
                self.type_id.clone()
            } else if self.section == "Smudge" {
                format!("{},{},{},0", self.type_id, at[0], at[1])
            } else if self.section == "Infantry" {
                format!(
                    "{},{},256,{},{},{},Guard,0,None,0,-1,0,1,1",
                    self.owner, self.type_id, at[0], at[1], self.infantry_subcell
                )
            } else {
                format!(
                    "{},{},256,{},{},0,Guard,None,0,-1,0,-1,1,1",
                    self.owner, self.type_id, at[0], at[1]
                )
            };
            (
                Record {
                    section: self.section.clone(),
                    key: (u32::from(at[1]) * 1000 + u32::from(at[0])).to_string(),
                    value: value.into_bytes(),
                    coordinate_radix: 1000,
                    derelict: false,
                },
                BTreeSet::new(),
            )
        } else {
            let id = self.selected.context(tr!("请先选择对象"))?;
            let record = self
                .records
                .get(&id)
                .context(tr!("对象已不存在"))?
                .moved(at)?;
            (
                record,
                if self.tool == Tool::Move {
                    BTreeSet::from([id])
                } else {
                    BTreeSet::new()
                },
            )
        };
        placement::validate(
            doc,
            scene,
            std::slice::from_ref(&record),
            &ignored,
            self.allow_overlap,
            &BTreeMap::new(),
        )?;
        let cells = placement::footprint(scene, &record)?
            .into_iter()
            .map(|at| (at, terrain_tools::value(doc, scene, at).level))
            .collect();
        let at = record.cell().context("object preview requires a cell")?;
        let terrain_at = |at| terrain_tools::value(doc, scene, at);
        let overlay_at = |at| doc.overlay(at).0;
        let world_z = terrain_tools::preview_object_world_z(
            scene,
            at,
            ra2_map_scene::visual::object_on_bridge(&record),
            terrain_at,
            overlay_at,
        );
        Ok((
            cells,
            vec![PreviewRecord {
                record,
                at,
                ground: terrain_at(at),
                overlay: overlay_at(at),
                world_z,
            }],
            Vec::new(),
        ))
    }
    pub fn region_preview(
        &mut self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
        at: Option<Cell>,
    ) {
        self.object_brush_preview(painter, rect, camera);
        if self.object_brush.active() {
            return;
        }
        let Some(doc) = self.doc.as_ref() else { return };
        let world = camera.world_rect(rect);
        let outline = |cell: Cell, level: u8, color: Color32| {
            let (x, y) = vera20k_core::map::terrain::iso_to_screen(cell[0], cell[1], level);
            let center = rect.min + (egui::pos2(x + 30., y + 15.) - world.min) * camera.zoom;
            if !rect.expand(50.).contains(center) {
                return;
            }
            let points = [[0., -15.], [30., 0.], [0., 15.], [-30., 0.]]
                .map(|[x, y]| center + egui::vec2(x, y) * camera.zoom);
            painter.add(egui::Shape::convex_polygon(
                points.to_vec(),
                color.gamma_multiply(0.12),
                egui::Stroke::new(1., color),
            ));
        };
        if matches!(self.tool, Tool::Region | Tool::RegionMove) {
            for &cell in &self.region.cells {
                outline(
                    cell,
                    terrain_tools::value(doc, scene, cell).level,
                    Color32::from_rgb(90, 190, 255),
                );
            }
        }
        if !matches!(
            self.tool,
            Tool::Paste | Tool::RegionMove | Tool::Place | Tool::Move | Tool::Clone
        ) {
            return;
        }
        let Some(at) = at else { return };
        let key = format!(
            "{}:{}:{at:?}:{:?}:{}:{}:{}:{}:{}:{}:{:?}:{:?}",
            doc.id,
            doc.state_id,
            self.tool,
            self.allow_overlap,
            self.infantry_subcell,
            self.region.revision,
            self.section,
            self.type_id,
            self.owner,
            self.selected,
            (self.layers, self.region.layers, self.task_labels)
        );
        if self.region.preview.as_ref().is_none_or(|p| p.key != key) {
            self.region.preview = Some(match self.make_preview(scene, at) {
                Ok((cells, records, ground)) => Preview {
                    key,
                    cells,
                    records,
                    ground,
                    error: None,
                },
                Err(e) => {
                    // Keep a red spatial outline even if one destination is invalid.
                    let cells = if matches!(self.tool, Tool::Paste | Tool::RegionMove) {
                        let clip = if self.tool == Tool::RegionMove {
                            Clipboard::capture(
                                doc,
                                &self.region.cells,
                                self.region
                                    .layers
                                    .visible(self.layers)
                                    .with_cell_tags_visible(self.task_labels),
                            )
                            .ok()
                        } else {
                            self.region.clipboard.clone()
                        };
                        clip.map(|clip| {
                            clip.cells
                                .iter()
                                .filter_map(|c| {
                                    let [x, y] = [0, 1].map(|axis| {
                                        i32::from(c.at[axis]) + i32::from(at[axis])
                                            - i32::from(clip.origin[axis])
                                    });
                                    ((0..i32::from(MAX_CELL_SIDE)).contains(&x)
                                        && (0..i32::from(MAX_CELL_SIDE)).contains(&y))
                                    .then_some((
                                        [x as u16, y as u16],
                                        c.terrain.map_or(0, |v| v.level),
                                    ))
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                    } else {
                        let (section, id) = if self.tool == Tool::Place {
                            (self.section.clone(), self.type_id.clone())
                        } else {
                            self.selected
                                .and_then(|id| self.records.get(&id))
                                .map(|r| (r.section.clone(), r.type_id()))
                                .unwrap_or_default()
                        };
                        placement::offsets(scene, &section, &id)
                            .into_iter()
                            .filter_map(|(dx, dy)| {
                                let x = i32::from(at[0]) + i32::from(dx);
                                let y = i32::from(at[1]) + i32::from(dy);
                                ((0..i32::from(MAX_CELL_SIDE)).contains(&x)
                                    && (0..i32::from(MAX_CELL_SIDE)).contains(&y))
                                .then_some((
                                    [x as u16, y as u16],
                                    terrain_tools::value(doc, scene, at).level,
                                ))
                            })
                            .collect()
                    };
                    Preview {
                        key,
                        cells,
                        records: Vec::new(),
                        ground: Vec::new(),
                        error: Some(e.to_string()),
                    }
                }
            });
        }
        let preview = self.region.preview.as_ref().unwrap();
        let color = if preview.error.is_some() {
            Color32::LIGHT_RED
        } else {
            Color32::from_rgb(90, 225, 170)
        };
        // Objects and waypoints share the same move guide and validated footprint.
        if self.tool == Tool::Move
            && let Some(record) = self.selected.and_then(|id| self.records.get(&id))
            && let Some(origin) = record.cell()
        {
            let project = |cell: Cell| {
                let level = terrain_tools::value(doc, scene, cell).level;
                let (x, y) = vera20k_core::map::terrain::iso_to_screen(cell[0], cell[1], level);
                rect.min + (egui::pos2(x + 30., y + 15.) - world.min) * camera.zoom
            };
            let target = project(at);
            painter.line_segment([project(origin), target], egui::Stroke::new(1.5, color));
            if record.section == "Waypoints" {
                painter.text(
                    target + egui::vec2(10., -18.),
                    egui::Align2::LEFT_BOTTOM,
                    record.type_id(),
                    egui::FontId::proportional(12.),
                    color,
                );
            }
        }
        if preview.error.is_none() && !preview.ground.is_empty() {
            let raw: HashMap<_, _> = scene
                .catalog
                .raw_tiles
                .iter()
                .map(|(&tile, &raw)| (raw, tile))
                .collect();
            for &(at, v) in &preview.ground {
                let Some(&tile_id) = raw.get(&v.tile) else {
                    continue;
                };
                let key = vera20k_core::map::theater::TileKey {
                    tile_id,
                    sub_tile: v.sub,
                    variant: 0,
                };
                let Some(image) = scene.palette.images.get(&key) else {
                    continue;
                };
                let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], v.level);
                let origin = rect.min
                    + (egui::pos2(
                        x + image.info.offset[0] as f32,
                        y + image.info.offset[1] as f32,
                    ) - world.min)
                        * camera.zoom;
                let target = egui::Rect::from_min_size(
                    origin,
                    egui::vec2(image.info.width as f32, image.info.height as f32) * camera.zoom,
                );
                if !target.intersects(rect) {
                    continue;
                }
                let texture = self
                    .ui_state
                    .textures
                    .entry((tile_id, v.sub, 0))
                    .or_insert_with(|| {
                        painter.ctx().load_texture(
                            format!("paste-terrain-{tile_id}-{}", v.sub),
                            egui::ColorImage::from_rgba_unmultiplied(
                                [image.info.width as usize, image.info.height as usize],
                                &image.rgba,
                            ),
                            egui::TextureOptions::NEAREST,
                        )
                    });
                painter.image(
                    texture.id(),
                    target,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    Color32::from_white_alpha(170),
                );
            }
        }
        for &(cell, level) in &preview.cells {
            outline(cell, level, color);
        }
        for ghost in &preview.records {
            let r = &ghost.record;
            let at = ghost.at;
            let Some(appearance) = scene.object_sprite_for_terrain(
                &r.section,
                &r.type_id(),
                ghost.ground,
                ghost.overlay,
                ra2_map_scene::visual::object_on_bridge(r),
            ) else {
                continue;
            };
            let facing = r
                .fields()
                .get(if r.section == "Infantry" { 7 } else { 5 })
                .and_then(|f| f.parse().ok())
                .unwrap_or(0);
            let image = appearance.image_at(facing, at);
            let point = ra2_map_scene::visual::object_anchor(r, appearance, ghost.world_z);
            let position = ra2_map_scene::visual::sprite_position(point, image);
            let target = egui::Rect::from_min_size(
                rect.min + (position - world.min) * camera.zoom,
                egui::vec2(image.info.width as f32, image.info.height as f32) * camera.zoom,
            );
            if target.intersects(rect) {
                let texture = editing_ui::map_sprite_texture(
                    &mut self.ui_state.map_sprites,
                    painter.ctx(),
                    image,
                );
                painter.image(
                    texture,
                    target,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    Color32::from_white_alpha(160),
                );
            }
        }
    }
}

const CLIPBOARD_PREFIX: &str = "RA2MAP_REGION_V1\n";
impl Editor {
    pub(super) fn export_region_clipboard(&mut self, ctx: &egui::Context) {
        if let Some(clip) = &self.region.clipboard {
            match serde_json::to_string(clip) {
                Ok(text) => ctx.copy_text(format!("{CLIPBOARD_PREFIX}{text}")),
                Err(e) => self.status = e.to_string(),
            }
        }
    }
    pub(super) fn import_region_clipboard(&mut self, text: &str) -> Result<()> {
        let json = text
            .strip_prefix(CLIPBOARD_PREFIX)
            .context(tr!("剪贴板不是地图区域，请先复制区域"))?;
        let clip: Clipboard = serde_json::from_str(json).context(tr!("区域剪贴板格式无效"))?;
        ensure!(
            !clip.cells.is_empty() && clip.cells.len() <= usize::from(MAX_CELL_SIDE).pow(2),
            tr!("剪贴板区域大小无效")
        );
        ensure!(
            clip.cells.iter().all(|c| c.at[0] < MAX_CELL_SIDE
                && c.at[1] < MAX_CELL_SIDE
                && c.terrain.is_none_or(|v| v.level <= 127)),
            tr!("剪贴板坐标或高度无效")
        );
        ensure!(
            clip.cells.iter().all(|c| c.cell_tag.as_ref().is_none_or(
                |v| v.len() <= 480 && !v.iter().any(|b| matches!(b, b'\r' | b'\n' | 0 | b';'))
            )),
            tr!("剪贴板格子标签无效")
        );
        ensure!(
            clip.records.iter().all(
                |(_, r)| region::OBJECT_SECTIONS.contains(&r.section.as_str())
                    || r.section == "Waypoints"
            ),
            tr!("剪贴板对象分类无效")
        );
        ensure!(
            self.doc
                .as_ref()
                .is_some_and(|doc| doc.resource_profile == clip.resource_profile),
            tr!("剪贴板来自不同 Mod 或旧版未知来源，请在当前资源中重新复制")
        );
        self.region.clipboard = Some(clip);
        self.region.preview = None;
        self.region.revision += 1;
        Ok(())
    }
}

mod smoke;
#[cfg(test)]
mod tests;
