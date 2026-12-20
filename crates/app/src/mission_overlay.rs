//! Authoring labels cached by document state and UI language, outside map bytes.
use crate::i18n::{self, tr};
use crate::{
    camera::MapCamera,
    editing::{Editor, MarkerBadge, MarkerIcon, MarkerLabels},
};
use eframe::egui::{self, Pos2, Rect, Vec2};
use ra2_map_document::mission::{self, Kind};

#[derive(Default)]
pub(crate) struct MissionOverlay {
    key: Option<(u64, u64, u64, i18n::Language)>,
    marks: Vec<Mark>,
}

pub(crate) struct Mark {
    origin: Pos2,
    sprite: Option<Rect>,
    subject: MarkerIcon,
    key: String,
    tag: String,
    pub description: String,
}

impl Mark {
    pub fn target(&self) -> (Kind, String) {
        if self.subject == MarkerIcon::Cell {
            (Kind::CellTag, self.key.clone())
        } else {
            (Kind::Tag, self.tag.clone())
        }
    }
}

struct VisibleMark<'a> {
    mark: &'a Mark,
    anchor: Rect,
    sprite: Option<Rect>,
    badge: Option<MarkerBadge>,
}

#[derive(Default)]
pub(crate) struct VisibleMarks<'a> {
    marks: Vec<VisibleMark<'a>>,
    show_labels: bool,
}

impl MissionOverlay {
    /// Reserve all visible trigger points before placing any waypoint numbers.
    pub fn prepare(
        &mut self,
        editor: &Editor,
        labels: &mut MarkerLabels,
        camera: &MapCamera,
    ) -> VisibleMarks<'_> {
        let Some(doc) = editor.document().filter(|_| editor.task_labels) else {
            return VisibleMarks::default();
        };
        // Sprite bounds can change when assets finish loading without a map edit.
        let key = (
            doc.id,
            doc.state_id,
            editor.visual_revision(),
            i18n::selected_language(),
        );
        if self.key != Some(key) {
            self.marks.clear();
            for (_, key, value) in doc.ini_entries("CellTags") {
                if let Some(at) = mission::cell_at(doc, &key) {
                    let level = doc.terrain(at).map_or(0, |t| t.level);
                    let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], level);
                    let tag = String::from_utf8_lossy(&value).into_owned();
                    self.marks.push(Mark {
                        origin: egui::pos2(x + 30., y + 15.),
                        sprite: None,
                        subject: MarkerIcon::Cell,
                        key,
                        description: tr!(workspace.cell_tag, arg0 = tag),
                        tag,
                    });
                }
            }
            for marker in editor.marker_geometry().iter().filter(|m| !m.waypoint) {
                let record = &editor.records()[&marker.id];
                if let Some((subject, tag)) = MarkerIcon::binding(record) {
                    self.marks.push(Mark {
                        origin: marker.origin,
                        sprite: marker.image_rect,
                        subject,
                        key: record.key.clone(),
                        description: tr!(
                            workspace.tag_tag,
                            arg0 = crate::labels::field(&record.section),
                            arg1 = record.key,
                            tag = tag
                        ),
                        tag,
                    });
                }
            }
            self.key = Some(key);
        }
        let rect = labels.viewport;
        let world = camera.world_rect(rect);
        let project = |p: Pos2| rect.min + (p - world.min) * camera.zoom;
        let mut marks = Vec::new();
        for mark in &self.marks {
            if mark.subject != MarkerIcon::Cell && !editor.layers[1] {
                continue;
            }
            let at = project(mark.origin);
            if !rect.contains(at) {
                continue;
            }
            let anchor = Rect::from_center_size(at, Vec2::splat(12.));
            labels.reserve(anchor);
            let sprite = mark.sprite.map(|sprite| {
                Rect::from_min_size(project(sprite.min), sprite.size() * camera.zoom)
            });
            marks.push(VisibleMark {
                mark,
                anchor,
                sprite,
                badge: None,
            });
        }
        VisibleMarks {
            marks,
            show_labels: camera.zoom >= 0.35,
        }
    }
}

impl<'a> VisibleMarks<'a> {
    pub fn draw(
        mut self,
        painter: &egui::Painter,
        labels: &mut MarkerLabels,
        pointer: Option<Pos2>,
    ) -> Option<&'a Mark> {
        let pointer = pointer.filter(|p| labels.viewport.contains(*p));
        let nearest = pointer.and_then(|p| {
            self.marks
                .iter()
                .enumerate()
                .map(|(i, m)| (i, p.distance_sq(m.anchor.center())))
                .filter(|&(_, d)| d < 8. * 8.)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        });
        let mut hit = nearest;
        for (i, m) in self.marks.iter_mut().enumerate() {
            if self.show_labels || nearest == Some(i) {
                m.badge = MarkerBadge::place(
                    painter,
                    labels,
                    m.anchor,
                    m.sprite,
                    (m.mark.subject != MarkerIcon::Cell).then_some(m.mark.key.as_str()),
                    &m.mark.tag,
                    nearest == Some(i),
                );
                if let Some(badge) = &m.badge
                    && pointer.is_some_and(|p| badge.rect.contains(p))
                {
                    hit = Some(i);
                }
            }
        }
        // Keep leaders behind all text, and the active badge on top.
        for (i, m) in self.marks.iter().enumerate() {
            MarkerBadge::tag_pin(
                painter,
                labels,
                m.anchor.center(),
                m.badge.as_ref(),
                hit == Some(i),
            );
        }
        for (i, m) in self.marks.iter().enumerate() {
            if hit != Some(i)
                && let Some(badge) = &m.badge
            {
                badge.paint_tag(painter, m.mark.subject, false);
            }
        }
        let active = &self.marks[hit?];
        if let Some(badge) = &active.badge {
            badge.paint_tag(painter, active.mark.subject, true);
        }
        Some(active.mark)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Cell, Target, Value};

    #[test]
    fn adjacent_buildings_keep_both_ends_of_shared_tag_badges_pickable() {
        let ctx = egui::Context::default();
        let viewport = Rect::from_min_size(egui::pos2(50., 40.), egui::vec2(440., 300.));
        let buildings = [("200", 290., 160.), ("201", 230., 190.)].map(|(key, x, y)| {
            let origin = egui::pos2(x, y);
            Mark {
                origin,
                sprite: Some(Rect::from_min_max(
                    origin - egui::vec2(34., 50.),
                    origin + egui::vec2(34., 18.),
                )),
                subject: MarkerIcon::Building,
                key: key.into(),
                tag: "01000013".into(),
                description: String::new(),
            }
        });
        let frame = |pointer| {
            let mut hit = None;
            let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
                let mut labels = MarkerLabels::new(viewport);
                let marks = buildings
                    .iter()
                    .map(|mark| {
                        let anchor = Rect::from_center_size(mark.origin, Vec2::splat(12.));
                        labels.reserve(anchor);
                        VisibleMark {
                            mark,
                            anchor,
                            sprite: mark.sprite,
                            badge: None,
                        }
                    })
                    .collect();
                hit = VisibleMarks {
                    marks,
                    show_labels: true,
                }
                .draw(ui.painter(), &mut labels, pointer)
                .map(|m| (m.key.clone(), m.target()));
            });
            let parts: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let egui::Shape::Text(t) = &shape.shape {
                        Some((
                            t.galley.text().to_owned(),
                            Rect::from_min_size(t.pos, t.galley.size()),
                        ))
                    } else {
                        None
                    }
                })
                .collect();
            (hit, parts)
        };
        let (_, parts) = frame(None);
        assert_eq!(parts.len(), 4);
        for (building, pair) in buildings.iter().zip(parts.as_chunks::<2>().0) {
            assert_eq!(pair[0].0, building.key);
            assert_eq!(pair[1].0, building.tag);
            for (_, rect) in pair {
                assert!(viewport.contains_rect(*rect));
                assert!(!building.sprite.unwrap().intersects(*rect));
                let (hit, hovered) = frame(Some(rect.center()));
                assert_eq!(
                    hit,
                    Some((building.key.clone(), (Kind::Tag, building.tag.clone())))
                );
                assert!(hovered.contains(&(building.tag.clone(), pair[1].1)));
            }
        }
    }

    #[test]
    fn hovering_a_unit_beneath_a_tag_keeps_the_badge_in_place_and_pickable() {
        let (mut editor, ctx, root) = crate::test_support::editor();
        let scene = crate::test_support::terrain_scene();
        editor.attach(&scene);
        let unit = editor
            .edit_document(&scene, "nearby unit and tag", |doc| {
                doc.set_ini("CellTags", "20020", Some(b"LONG_MISSION_TAG_01".to_vec()))?;
                doc.add_record("Units", [19, 21], "Neutral", "MISSING_UNIT")
            })
            .unwrap();
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(640., 480.));
        let camera = MapCamera {
            center: editor
                .marker_geometry()
                .iter()
                .find(|m| m.id == unit)
                .unwrap()
                .origin,
            zoom: 1.,
        };
        let mut overlay = MissionOverlay::default();
        let mut frame = |pointer, crowded: bool| {
            let mut hit = None;
            let mut task = None;
            let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
                let mut labels = MarkerLabels::new(rect);
                let painter = ui.painter();
                let tasks = overlay.prepare(&editor, &mut labels, &camera);
                labels.begin_guides(painter);
                hit = editor.draw_markers(painter, &scene, &mut labels, &camera, pointer);
                task = tasks.draw(painter, &mut labels, pointer).map(Mark::target);
                if crowded {
                    labels.reserve(rect);
                }
                labels.finish_guides(painter);
            });
            let text_rect = |needle: &str| {
                output.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().contains(needle) => {
                        Some(Rect::from_min_size(t.pos, t.galley.size()))
                    }
                    _ => None,
                })
            };
            (
                hit,
                task,
                text_rect("LONG_MISSION_TAG_01").unwrap(),
                text_rect("MISSING_UNIT"),
            )
        };
        let (_, _, idle, _) = frame(None, false);
        // The tag's lower edge is inside the 13-point object picking radius.
        let pointer = Some(rect.center() - egui::vec2(0., 11.));
        let (hit, task, hovered, name) = frame(pointer, false);
        assert_eq!(hit, Some(unit));
        assert_eq!(task, Some((Kind::CellTag, "20020".into())));
        assert_eq!(hovered, idle);
        assert!(!name.unwrap().intersects(hovered));
        let (_, _, crowded, name) = frame(pointer, true);
        assert_eq!(crowded, idle);
        assert!(name.is_none());
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn waypoint_badge_and_adjacent_cell_tag_keep_separate_hit_targets() {
        let (mut editor, ctx, root) = crate::test_support::editor();
        let scene = crate::test_support::terrain_scene();
        editor.attach(&scene);
        editor
            .edit_document(&scene, "adjacent marks", |doc| {
                doc.waypoint(42, [20, 20])?;
                doc.set_ini("CellTags", "19019", Some(b"CELL_TAG".to_vec()))?;
                Ok(())
            })
            .unwrap();
        let waypoint = editor
            .marker_geometry()
            .iter()
            .find(|m| m.label == "WP 42")
            .unwrap();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
        // The cell tag is 19.5 points above the waypoint, inside the usual badge.
        let camera = MapCamera {
            center: waypoint.origin,
            zoom: 0.65,
        };
        let tag = rect.center() - egui::vec2(0., 30. * camera.zoom);
        let mut overlay = MissionOverlay::default();
        let mut frame = |pointer| {
            let mut hit = None;
            let mut task = None;
            let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
                let mut labels = MarkerLabels::new(rect);
                let tasks = overlay.prepare(&editor, &mut labels, &camera);
                hit =
                    editor.draw_markers(ui.painter(), &scene, &mut labels, &camera, Some(pointer));
                task = tasks
                    .draw(ui.painter(), &mut labels, Some(pointer))
                    .map(Mark::target);
            });
            (hit, task, output)
        };
        let (hit, task, output) = frame(tag);
        assert_eq!(hit, None);
        assert_eq!(task, Some((Kind::CellTag, "19019".into())));
        let number = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == "42" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        let (hit, task, _) = frame(number);
        assert_eq!(hit, Some(waypoint.id));
        assert_eq!(task, None);
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn labels_follow_language_switches_without_map_edits() {
        use crate::i18n::{self, Language};

        let (mut editor, ctx, root) = crate::test_support::editor();
        let scene = crate::test_support::terrain_scene();
        editor.attach(&scene);
        let doc = editor.document_mut_for_test().unwrap();
        doc.set_ini("CellTags", "20020", Some(b"CELL_{tag}".to_vec()))
            .unwrap();
        for (index, (section, type_id, column)) in [
            ("Structures", "GAPOWR", 6),
            ("Units", "HTNK", 7),
            ("Infantry", "E1", 8),
            ("Aircraft", "ORCA", 7),
        ]
        .into_iter()
        .enumerate()
        {
            let id = doc
                .add_record(section, [22 + index as u16 * 2, 20], "Neutral", type_id)
                .unwrap();
            let record = doc.records()[&id]
                .patched(&[(column, "OBJECT_{tag}".into())])
                .unwrap();
            doc.set(Target::Record(id), Some(Value::Record(record)))
                .unwrap();
        }
        doc.commit("labels");
        editor.cache(&scene);
        let doc = editor.document().unwrap();
        let before = doc.snapshot().bytes().unwrap();
        let identity = (doc.id, doc.state_id, doc.saved_state);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
        let (x, y) = vera20k_core::map::terrain::iso_to_screen(20, 20, 0);
        let camera = MapCamera {
            center: egui::pos2(x + 30., y + 15.),
            zoom: 1.,
        };
        let mut overlay = MissionOverlay::default();
        // Reuse one document and overlay across both cached frames and switches.
        for language in [
            Language::Chinese,
            Language::Chinese,
            Language::English,
            Language::English,
            Language::Chinese,
            Language::English,
            Language::Chinese,
        ] {
            i18n::select(&ctx, language);
            let _language = i18n::enter(i18n::selected(&ctx));
            let mut hit = None;
            let output = crate::test_support::run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| {
                    let mut labels = MarkerLabels::new(rect);
                    hit = overlay
                        .prepare(&editor, &mut labels, &camera)
                        .draw(ui.painter(), &mut labels, Some(rect.center()))
                        .map(Mark::target);
                },
            );
            let badges: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Text(text) => Some(text.galley.text()),
                    _ => None,
                })
                .collect();
            assert_eq!(badges.iter().filter(|&&s| s == "OBJECT_{tag}").count(), 4);
            assert!(badges.contains(&"CELL_{tag}"));
            let mut labels: Vec<_> = overlay
                .marks
                .iter()
                .map(|m| m.description.as_str())
                .collect();
            let mut expected = match language {
                Language::Chinese => [
                    "格子标签 CELL_{tag}",
                    "建筑 0 · 标签 OBJECT_{tag}",
                    "车辆 0 · 标签 OBJECT_{tag}",
                    "步兵 0 · 标签 OBJECT_{tag}",
                    "飞机 0 · 标签 OBJECT_{tag}",
                ],
                Language::English => [
                    "Cell tag CELL_{tag}",
                    "Buildings 0 · Tag OBJECT_{tag}",
                    "Vehicles 0 · Tag OBJECT_{tag}",
                    "Infantry 0 · Tag OBJECT_{tag}",
                    "Aircraft 0 · Tag OBJECT_{tag}",
                ],
            };
            labels.sort_unstable();
            expected.sort_unstable();
            assert_eq!(labels, expected, "{language:?}");
            assert_eq!(hit, Some((Kind::CellTag, "20020".into())));
            assert_eq!((doc.id, doc.state_id, doc.saved_state), identity);
        }
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        assert_eq!(doc.undo_name(), Some("labels"));
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn marker_hits_follow_pan_zoom_layer_visibility_and_history() {
        let (mut editor, ctx, root) = crate::test_support::editor();
        let scene = crate::test_support::terrain_scene();
        editor.attach(&scene);
        let doc = editor.document_mut_for_test().unwrap();
        doc.set_ini("CellTags", "20020", Some(b"CELL_TAG".to_vec()))
            .unwrap();
        let object = doc
            .add_record("Units", [22, 20], "Neutral", "HTNK")
            .unwrap();
        let record = doc.records()[&object]
            .patched(&[(7, "OBJECT_TAG".into())])
            .unwrap();
        doc.set(Target::Record(object), Some(Value::Record(record)))
            .unwrap();
        doc.commit("labels");
        editor.cache(&scene);
        let rect = egui::Rect::from_min_size(egui::pos2(123., 75.), egui::vec2(800., 600.));
        let mut overlay = MissionOverlay::default();
        let mut draw = |editor: &mut Editor, at: Cell, zoom, objects| {
            editor.layers[1] = objects;
            let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], 0);
            let camera = MapCamera {
                center: egui::pos2(x + 30., y + 15.),
                zoom,
            };
            let mut hit = None;
            let _ = crate::test_support::run_ui(&ctx, egui::RawInput::default(), |ui| {
                let mut labels = MarkerLabels::new(rect);
                hit = overlay
                    .prepare(editor, &mut labels, &camera)
                    .draw(ui.painter(), &mut labels, Some(rect.center()))
                    .map(Mark::target);
            });
            hit
        };
        for zoom in [0.2, 0.75, 2.] {
            assert_eq!(
                draw(&mut editor, [20, 20], zoom, true),
                Some((Kind::CellTag, "20020".into()))
            );
            assert_eq!(
                draw(&mut editor, [22, 20], zoom, true),
                Some((Kind::Tag, "OBJECT_TAG".into()))
            );
            assert_eq!(draw(&mut editor, [22, 20], zoom, false), None);
        }
        editor.task_labels = false;
        assert_eq!(draw(&mut editor, [20, 20], 1., true), None);
        editor.task_labels = true;
        editor
            .edit_document(&scene, "remove label", |doc| {
                doc.set_ini("CellTags", "20020", None)?;
                Ok(())
            })
            .unwrap();
        // The neighboring unit's badge can now use the vacated space at 1:1.
        // Isolate the cell layer, then verify both layers at a wider separation.
        assert_eq!(draw(&mut editor, [20, 20], 1., false), None);
        assert_eq!(draw(&mut editor, [20, 20], 2., true), None);
        editor.history(false, &scene);
        assert_eq!(
            draw(&mut editor, [20, 20], 1., true),
            Some((Kind::CellTag, "20020".into()))
        );
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}
