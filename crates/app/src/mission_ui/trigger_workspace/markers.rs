//! Standalone marker controls; add `mod markers;` in the parent when wiring.
//!
//! `show` only emits a command with a selection snapshot; it does not mutate the
//! document or store colours in session state. The parent settles pending forms,
//! calls `command.apply(doc)`, then calls `Editor::commit(scene, ...)` exactly once
//! when the returned count is nonzero. Surface errors without committing. Both
//! the list and graph can use `mission::markers::colors(doc)` and `color32`.

use crate::i18n::{self, tr};
use eframe::egui;
use ra2_map_document::{
    document::MapDocument,
    mission::markers::{self, MarkerColor},
};
use std::collections::BTreeSet;

/// An owned, immutable-at-emission selection snapshot; no hidden current ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub triggers: Vec<String>,
    pub color: Option<MarkerColor>,
}

impl Command {
    /// Stage one atomic document operation. History ownership stays with caller.
    pub fn apply(&self, doc: &mut MapDocument) -> anyhow::Result<usize> {
        markers::set_colors(doc, &self.triggers, self.color)
    }

    /// Source key; translate at presentation time, not in map metadata.
    pub fn history_label(&self) -> &'static str {
        if self.color.is_some() {
            "设置触发器颜色标记"
        } else {
            "清除触发器颜色标记"
        }
    }
}

/// Canonical RGB for list accents, graph nodes, and the picker swatches.
pub fn color32(color: MarkerColor) -> egui::Color32 {
    let [r, g, b] = color.rgb();
    egui::Color32::from_rgb(r, g, b)
}

/// Chinese source keys, including imported WAE colours outside the small picker.
pub fn color_label(color: MarkerColor) -> &'static str {
    match color {
        MarkerColor::Teal => "青色",
        MarkerColor::Green => "绿色",
        MarkerColor::DarkGreen => "深绿色",
        MarkerColor::LimeGreen => "亮绿色",
        MarkerColor::Yellow => "黄色",
        MarkerColor::Orange => "橙色",
        MarkerColor::Red => "红色",
        MarkerColor::BloodRed => "暗红色",
        MarkerColor::Pink => "粉红色",
        MarkerColor::Cherry => "浅粉色",
        MarkerColor::Purple => "紫色",
        MarkerColor::SkyBlue => "天蓝色",
        MarkerColor::Blue => "蓝色",
        MarkerColor::Brown => "棕色",
        MarkerColor::Metalic => "金属灰",
    }
}

/// Stateless, wrapping controls for a single ID or an organizer multi-selection.
/// All actionable hit targets are at least 32 by 32 logical pixels. Colour is
/// also named in text, so meaning never depends on distinguishing swatches alone.
/// Empty/stale selections disable the entire operation, avoiding partial batches.
pub fn show(ui: &mut egui::Ui, doc: &MapDocument, selected: &BTreeSet<String>) -> Option<Command> {
    let mut request = None;
    let current: BTreeSet<_> = selected.iter().map(|id| markers::color(doc, id)).collect();
    let stale = selected
        .iter()
        .any(|id| doc.ini_value("Triggers", id).is_none());
    let enabled = !selected.is_empty() && !stale;
    let uniform = if current.len() == 1 {
        current.first().copied()
    } else {
        None
    };
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = ui.spacing().interact_size.y.max(32.0);
        ui.label(tr!("触发器颜色标记"));
        ui.label(tr!("已选择 {count} 个触发器", count = selected.len()));
        if current.len() > 1 {
            ui.label(tr!("当前颜色：混合"));
        } else if let Some(Some(color)) = uniform {
            ui.label(tr!(
                "当前颜色：{color}",
                color = i18n::text(color_label(color))
            ));
        } else {
            ui.label(tr!("当前颜色：无标记"));
        }
        if stale {
            ui.label(tr!("所选触发器已不存在，请刷新选择。"));
        }
        ui.horizontal_wrapped(|ui| {
            for color in MarkerColor::PICKER {
                let response = ui.add_enabled(
                    enabled,
                    egui::Button::new(i18n::text(color_label(color)))
                        .min_size(egui::vec2(112.0, 32.0))
                        .selected(uniform == Some(Some(color))),
                );
                let swatch = egui::Rect::from_min_size(
                    response.rect.min + egui::vec2(8.0, (response.rect.height() - 12.0) / 2.0),
                    egui::vec2(12.0, 12.0),
                );
                ui.painter().rect_filled(swatch, 2.0, color32(color));
                if response.clicked() {
                    request = Some(Command {
                        triggers: selected.iter().cloned().collect(),
                        color: Some(color),
                    });
                }
            }
            if ui
                .add_enabled(
                    enabled,
                    egui::Button::new(tr!("清除颜色标记"))
                        .min_size(egui::vec2(112.0, 32.0))
                        .selected(uniform == Some(None)),
                )
                .clicked()
            {
                request = Some(Command {
                    triggers: selected.iter().cloned().collect(),
                    color: None,
                });
            }
        });
        ui.small(tr!("颜色仅供编辑器识别，不改变触发器的游戏行为。"));
    });
    request
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};

    struct State {
        doc: MapDocument,
        selected: BTreeSet<String>,
        command: Option<Command>,
    }
    fn harness(ids: &[&str]) -> egui_kittest::Harness<'static, State> {
        let mut doc = ra2_map_document::test_support::document();
        for id in ["A", "B"] {
            doc.set_ini(
                "Triggers",
                id,
                Some(b"Neutral,<none>,Name,0,1,1,1,0".to_vec()),
            )
            .unwrap();
        }
        doc.commit("fixture");
        egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size(egui::vec2(320.0, 700.0))
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, state: &mut State| {
                    if let Some(command) = show(ui, &state.doc, &state.selected) {
                        state.command = Some(command);
                    }
                },
                State {
                    doc,
                    selected: ids.iter().map(|s| (*s).to_owned()).collect(),
                    command: None,
                },
            )
    }

    #[test]
    fn clicks_emit_batch_without_editing_document_and_caller_can_commit() {
        let _language = i18n::enter(i18n::Language::Chinese);
        let mut h = harness(&["A", "B"]);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "红色")
            .click();
        h.run();
        assert_eq!(markers::color(&h.state().doc, "A"), None);
        let command = h.state().command.clone().unwrap();
        assert_eq!(command.triggers, ["A", "B"]);
        assert_eq!(command.color, Some(MarkerColor::Red));
        assert_eq!(command.apply(&mut h.state_mut().doc).unwrap(), 2);
        h.state_mut().doc.commit(command.history_label());
        assert_eq!(markers::color(&h.state().doc, "B"), Some(MarkerColor::Red));
        h.get_by_role_and_label(egui::accesskit::Role::Button, "清除颜色标记")
            .click();
        h.run();
        let command = h.state().command.clone().unwrap();
        assert_eq!(command.color, None);
        assert_eq!(command.apply(&mut h.state_mut().doc).unwrap(), 2);
        h.state_mut().doc.commit(command.history_label());
        assert!(h.state_mut().doc.undo());
        assert_eq!(markers::colors(&h.state().doc).len(), 2);
    }

    #[test]
    fn controls_are_named_and_at_least_32px_in_narrow_layout() {
        let _language = i18n::enter(i18n::Language::Chinese);
        let h = harness(&["A"]);
        for label in MarkerColor::PICKER
            .into_iter()
            .map(color_label)
            .chain(["清除颜色标记"])
        {
            let rect = h
                .get_by_role_and_label(egui::accesskit::Role::Button, label)
                .rect();
            assert!(
                rect.width() >= 32.0 && rect.height() >= 32.0,
                "{label}: {rect:?}"
            );
            assert!(
                rect.left() >= 0.0 && rect.right() <= 320.0,
                "{label}: {rect:?}"
            );
        }
    }

    #[test]
    fn empty_and_stale_selections_disable_mutating_controls() {
        let _language = i18n::enter(i18n::Language::Chinese);
        for ids in [&[][..], &["A", "missing"][..]] {
            let h = harness(ids);
            for label in ["红色", "清除颜色标记"] {
                assert!(
                    h.get_by_role_and_label(egui::accesskit::Role::Button, label)
                        .accesskit_node()
                        .is_disabled()
                );
            }
            assert!(h.state().command.is_none());
        }
    }

    #[test]
    fn command_keeps_selection_snapshot_and_rejects_deleted_target() {
        let mut h = harness(&["A", "B"]);
        let command = Command {
            triggers: vec!["A".into(), "B".into()],
            color: Some(MarkerColor::SkyBlue),
        };
        h.state_mut().selected.clear();
        h.state_mut().doc.set_ini("Triggers", "B", None).unwrap();
        assert!(command.apply(&mut h.state_mut().doc).is_err());
        assert_eq!(markers::color(&h.state().doc, "A"), None);
    }

    #[test]
    fn imported_colours_keep_exact_rgb_and_have_text_labels() {
        for color in MarkerColor::ALL {
            assert!(!color_label(color).is_empty());
            assert_eq!(color32(color).to_array()[..3], color.rgb());
        }
    }
}
