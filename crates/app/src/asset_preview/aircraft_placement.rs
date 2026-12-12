//! A real published map record supplies position/facing/terrain. Height and
//! bridge state remain explicit static test inputs, never a simulated World.
use super::*;
use ra2_map_voxel::aircraft_shadow::{
    AircraftShadowContext, static_aircraft_shadow, static_aircraft_surface,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AircraftPlacement {
    pub owner: u64,
    pub height: i32,
    pub on_bridge: bool,
}

#[derive(Clone, Debug)]
pub(super) struct PlacementSample {
    pub xyz: [i32; 3],
    pub facing: u16,
    pub slope: u8,
    pub relative_anchor: [f32; 2],
    pub shadow_anchor: Option<[f32; 2]>,
    pub body_anchor: [f32; 2],
    pub bridge_available: bool,
    pub ground_z: i32,
    pub deck_z: Option<i32>,
    pub surface_z: i32,
    pub shadow_z: Option<i32>,
    pub terrain_slope: u8,
}

impl Browser {
    pub(super) fn clear_aircraft_placement(&mut self) {
        if self
            .aircraft_view
            .as_mut()
            .is_some_and(|view| view.placement.take().is_some())
        {
            if let Some(view) = &mut self.view3d {
                view.reset_model_fit();
            }
            self.notice = Some(tr!("地图快照已更新；已解除飞机位置绑定。").into());
        }
    }

    /// Only Game mode applies this context; Studio/raw views remain inspectable
    /// when a static map link has invalid data.
    pub(super) fn active_aircraft_placement_error(&self) -> Option<String> {
        if !view3d::aircraft_game_active(self.view3d.as_ref()) {
            return None;
        }
        self.aircraft_placement_sample()?
            .err()
            .map(|error| format!("{error:#}"))
    }

    pub(super) fn aircraft_placement_sample(&self) -> Option<Result<PlacementSample>> {
        let view = self.aircraft_view.as_ref()?;
        let selection = view.placement?;
        Some((|| {
            ensure!(
                (0..=8192).contains(&selection.height),
                "Aircraft test height is outside 0..8192 leptons"
            );
            let (terrain, record) = self
                .aircraft_map_record(selection.owner)
                .context("Aircraft map record is no longer published")?;
            ensure!(
                record.section == "Aircraft" && record.type_id().eq_ignore_ascii_case(&view.id),
                "Aircraft map record does not match the selected Rules identity"
            );
            let at = record.cell().context("Aircraft map record has no cell")?;
            let cell = terrain
                .cell(at[0], at[1])
                .context("Aircraft map cell is outside the resolved terrain")?;
            let bridge_available = cell.bridge_facts.raw_flags & 0x100 != 0;
            ensure!(
                !selection.on_bridge || bridge_available,
                "Selected aircraft map cell has no bridge"
            );
            let xy = [i32::from(at[0]) * 256 + 128, i32::from(at[1]) * 256 + 128];
            let ground_z = static_aircraft_surface(terrain, xy, false)
                .context("Aircraft map surface cannot be resolved")?;
            let deck_z = if bridge_available {
                Some(
                    static_aircraft_surface(terrain, xy, true)
                        .context("Aircraft map bridge surface cannot be resolved")?,
                )
            } else {
                None
            };
            let surface = if selection.on_bridge {
                deck_z.context("Missing bridge surface")?
            } else {
                ground_z
            };
            let xyz = [
                xy[0],
                xy[1],
                surface
                    .checked_add(selection.height)
                    .context("Aircraft height overflow")?,
            ];
            let fields = record.fields();
            let facing = fields
                .get(5)
                .and_then(|s| s.parse::<u8>().ok())
                .context("Aircraft map facing is invalid")?;
            let facing = u16::from(facing) * 256;
            let appearance = self
                .current_objects()
                .and_then(|objects| objects.catalog.aircraft_appearance(&view.id))
                .context("Aircraft Rules source is no longer published")?;
            let shadow = static_aircraft_shadow(
                terrain,
                AircraftShadowContext {
                    xyz,
                    on_bridge: selection.on_bridge,
                    locomotor: appearance.locomotor,
                    is_dropship: appearance.is_dropship,
                    primary_facing: facing,
                    secondary_facing: facing,
                },
            );
            let body_anchor =
                vera20k_core::util::lepton::absolute_leptons_to_screen(xyz[0], xyz[1], xyz[2]);
            let body_anchor = [body_anchor.0, body_anchor.1];
            Ok(PlacementSample {
                xyz,
                facing,
                slope: shadow.map_or(0, |shadow| shadow.slope),
                relative_anchor: shadow.map_or([0.; 2], |shadow| {
                    [
                        shadow.anchor[0] - body_anchor[0],
                        shadow.anchor[1] - body_anchor[1],
                    ]
                }),
                shadow_anchor: shadow.map(|shadow| shadow.anchor),
                body_anchor,
                bridge_available,
                ground_z,
                deck_z,
                surface_z: surface,
                shadow_z: shadow.map(|pose| pose.world_z),
                terrain_slope: cell.slope_type,
            })
        })())
    }

    pub(super) fn aircraft_placement_inspector(&mut self, ui: &mut egui::Ui) {
        let Some(id) = self.aircraft_view.as_ref().map(|view| view.id.clone()) else {
            return;
        };
        let options = self.aircraft_map_records(&id);
        if options.is_empty()
            && self
                .aircraft_view
                .as_ref()
                .is_none_or(|view| view.placement.is_none())
        {
            return;
        }
        // Keep the disabled facing control truthful even with this section closed.
        if let Some(Ok(sample)) = self.aircraft_placement_sample()
            && let Some(view) = &mut self.aircraft_view
        {
            view.pose.primary_facing = sample.facing;
            view.pose.secondary_facing = sample.facing;
        }
        let mut changed = false;
        egui::CollapsingHeader::new(tr!("地图位置（静态检视）"))
            .default_open(true)
            .show(ui, |ui| {
                ui.small(tr!(
                    "位置和朝向来自已发布地图；高度和桥面标志是测试输入，不是实时游戏状态。"
                ));
                let view = self.aircraft_view.as_mut().expect("checked aircraft view");
                let mut selected = view.placement.map(|p| p.owner);
                let previous = selected;
                let label = ui.label(tr!("地图飞机记录"));
                egui::ComboBox::from_id_salt("aircraft-map-placement")
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(
                        selected
                            .and_then(|id| {
                                options
                                    .iter()
                                    .find(|(owner, _)| *owner == id)
                                    .map(|(_, label)| label.as_str())
                            })
                            .unwrap_or(tr!("不绑定地图位置")),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut selected, None, tr!("不绑定地图位置"));
                        for (owner, label) in &options {
                            ui.selectable_value(&mut selected, Some(*owner), label);
                        }
                    })
                    .response
                    .labelled_by(label.id);
                if selected != previous {
                    view.placement = selected.map(|owner| AircraftPlacement {
                        owner,
                        height: 0,
                        on_bridge: false,
                    });
                    changed = true;
                }
                if let Some(placement) = &mut view.placement {
                    ui.horizontal_wrapped(|ui| {
                        let label = ui.label(tr!("离地高度（leptons）"));
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut placement.height)
                                    .range(0..=8192)
                                    .speed(16),
                            )
                            .labelled_by(label.id)
                            .changed();
                    });
                }
                if let Some(result) = self.aircraft_placement_sample() {
                    match result {
                        Ok(sample) => {
                            if let Some(view) = &mut self.aircraft_view {
                                view.pose.primary_facing = sample.facing;
                                view.pose.secondary_facing = sample.facing;
                            }
                            if let Some(placement) = self
                                .aircraft_view
                                .as_mut()
                                .and_then(|view| view.placement.as_mut())
                            {
                                changed |= ui
                                    .add_enabled(
                                        sample.bridge_available,
                                        egui::Checkbox::new(
                                            &mut placement.on_bridge,
                                            tr!("桥面标志（测试输入）"),
                                        ),
                                    )
                                    .changed();
                            }
                            ui.small(tr!("高度参考表面 Z={surface} · 地面 Z={ground}",
                                surface = sample.surface_z, ground = sample.ground_z));
                            if let Some(deck) = sample.deck_z {
                                ui.small(tr!("桥面 Z={deck}；桥面标志选择机身高度基准，阴影接收位置仍由引擎判定。", deck = deck));
                            }
                            if let Some(shadow) = sample.shadow_z {
                                ui.small(tr!("阴影参考 Z={shadow} · 地形坡面={terrain} · 阴影坡面={slope}",
                                    shadow = shadow, terrain = sample.terrain_slope, slope = sample.slope));
                            }
                            if sample.shadow_anchor.is_none() {
                                ui.small(tr!("此移动方式没有飞机地面阴影；仅应用地图朝向。"));
                            }
                            if self.native3d.enabled {
                                ui.small(tr!("地图朝向已锁定；本页分别显示机身或阴影，锚点仅用于诊断。"));
                            } else {
                                ui.small(tr!("地图朝向已锁定；机身保持画布原点，高度用于机身与地面阴影的相对位置。"));
                            }
                            ui.small(format!(
                                "XYZ={:?} · slope={} · body={:?} · shadow={:?}",
                                sample.xyz, sample.slope, sample.body_anchor, sample.shadow_anchor
                            ));
                        }
                        Err(error) => {
                            // Invalid bridge input must remain recoverable without
                            // discarding the selected record and test height.
                            if let Some(placement) = self
                                .aircraft_view
                                .as_mut()
                                .and_then(|v| v.placement.as_mut())
                                && placement.on_bridge
                            {
                                changed |= ui
                                    .checkbox(&mut placement.on_bridge, tr!("桥面标志（测试输入）"))
                                    .changed();
                            }
                            ui.colored_label(egui::Color32::LIGHT_RED, format!("{error:#}"));
                        }
                    }
                }
            });
        if changed && let Some(view) = &mut self.view3d {
            view.reset_model_fit();
        }
    }
}

#[cfg(test)]
#[path = "aircraft_placement_tests.rs"]
pub(crate) mod tests;
