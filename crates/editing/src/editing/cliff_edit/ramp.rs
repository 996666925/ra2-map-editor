//! Ramp gestures. The endpoint settings are frozen at mouse-down,
//! while Shift can temporarily enable steep slopes during a drag.
use super::*;
use ra2_map_mcp::contracts::{RampConfiguration, RampMethod};

impl Gesture {
    pub(super) fn ramp_options(&self) -> Option<RampOptions> {
        self.ramp.map(|options| RampOptions {
            steep: options.steep || self.shift,
            ..options
        })
    }
}

impl Editor {
    pub(crate) fn fit_ramp(
        [start, end]: [Cell; 2],
        mirror: Option<&dyn Fn(Cell) -> Result<Cell>>,
        fit: impl Fn(Cell, Cell) -> Result<PlateauPlan>,
    ) -> Result<PlateauPlan> {
        let mut plan = fit(start, end)?;
        let Some(mirror) = mirror else {
            return Ok(plan);
        };
        let reflected = [mirror(start)?, mirror(end)?];
        if reflected == [start, end] {
            return Ok(plan);
        }
        // Fit both profiles before committing either. Mirroring individual
        // slope TMPs would leave the ramp facing the original direction.
        let other = fit(reflected[0], reflected[1]).context(tr!(terrain.ramp_mirror_failed))?;
        if other.edits != plan.edits {
            anyhow::ensure!(
                !other.edits.keys().any(|at| plan.edits.contains_key(at)),
                tr!(terrain.ramp_mirror_overlap)
            );
            plan.edits.extend(other.edits);
            plan.interior.extend(other.interior);
            plan.cliffs.extend(other.cliffs);
        }
        Ok(plan)
    }

    pub(in crate::editing) fn two_point_ramp_selected(&self) -> bool {
        self.terrain_mode == TerrainMode::RampEntrance && self.ramp.method == RampMethod::TwoPoint
    }

    /// Returns true when the two-point controls replace cliff-base selection.
    pub(super) fn ramp_controls(
        &self,
        ui: &mut egui::Ui,
        scene: &MapScene,
        ramp: &mut RampConfiguration,
    ) -> bool {
        ui.add_enabled_ui(!self.gesture_active(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut ramp.method, RampMethod::Cliff, tr!(terrain.ramp_cliff));
                ui.selectable_value(
                    &mut ramp.method,
                    RampMethod::TwoPoint,
                    tr!(terrain.ramp_two_point),
                );
            });
            if ramp.method == RampMethod::TwoPoint {
                ui.add(
                    egui::Slider::new(&mut ramp.width, 1..=MAX_BRUSH_SIZE)
                        .text(tr!(terrain.ramp_width)),
                );
                let base = (scene.source.header.level as u8).min(cliff_tools::MAX_CLIFF_LEVEL);
                let other_level = |level: u8| {
                    if level <= cliff_tools::MAX_CLIFF_BASE {
                        level + 4
                    } else {
                        level - 4
                    }
                };
                let start = other_level(ramp.end_level.unwrap_or(base));
                endpoint(
                    ui,
                    tr!(terrain.ramp_fix_start),
                    &mut ramp.start_level,
                    start,
                );
                let end = other_level(ramp.start_level.unwrap_or(base));
                endpoint(ui, tr!(terrain.ramp_fix_end), &mut ramp.end_level, end);
                crate::ui_theme::check(ui, &mut ramp.steep, tr!(terrain.ramp_steep));
            }
        });
        if ramp.method == RampMethod::Cliff {
            return false;
        }
        ui.small(tr!(terrain.ramp_drag_help));
        ui.small(tr!(terrain.ramp_smoothing_help));
        true
    }
}

fn endpoint(ui: &mut egui::Ui, label: &str, level: &mut Option<u8>, initial: u8) {
    ui.horizontal_wrapped(|ui| {
        let mut fixed = level.is_some();
        if crate::ui_theme::check(ui, &mut fixed, label).changed() {
            *level = fixed.then_some(initial);
        }
        if let Some(level) = level {
            ui.add(egui::DragValue::new(level).range(0..=cliff_tools::MAX_CLIFF_LEVEL));
        } else {
            ui.weak(tr!(terrain.ramp_sample));
        }
    });
}
