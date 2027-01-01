//! Floating controls. Editing a setting never edits the map.
use super::*;
use crate::ui_theme as theme;

pub(in crate::editing) fn show(editor: &mut Editor, ui: &mut egui::Ui, scene: &MapScene) {
    if editor.terrain_library_active() && ui.button(tr!(terrain.local_generator_open)).clicked() {
        editor.local_generator.open = true;
    }
    if !editor.local_generator.open {
        return;
    }
    editor.local_generator.sync_resources(scene);
    let mut open = true;
    egui::Window::new(tr!(terrain.local_generator))
        .id(egui::Id::unique("local-terrain-generator"))
        .enabled(ui.is_enabled())
        .default_size([474., 650.])
        .min_width(360.)
        .resizable(true)
        .open(&mut open)
        .vscroll(true)
        .show(ui.ctx(), |ui| contents(editor, ui, scene));
    if !open {
        editor.local_generator.open = false;
        editor.local_generator.clear();
    }
}

fn contents(editor: &mut Editor, ui: &mut egui::Ui, scene: &MapScene) {
    let Some(doc) = editor.session.document.as_ref() else {
        ui.label(tr!(common.no_editable_map));
        return;
    };
    let count = editor.gesture.region.cells.len();
    if count == 0 {
        ui.label(tr!(terrain.local_generator_select_region));
    } else {
        ui.strong(tr!(terrain.local_generator_scope_ready, cells = count));
    }
    ui.small(tr!(terrain.local_generator_selection_only));
    ui.separator();
    let state = &mut editor.local_generator;
    presets::controls(
        ui,
        state,
        scene,
        &editor.io.root,
        doc.base.overlay_type_limit(),
    );
    ui.separator();
    settings(
        ui,
        scene,
        state,
        &mut editor.ui_state,
        doc.base.overlay_type_limit(),
    );
    if state.preview.as_ref().is_some_and(|p| match p.plan.action {
        Action::Generate => false,
        Action::Clear(layer) => layer != state.picker.layer,
    }) {
        state.clear();
    }
    if state
        .current(doc, scene, &editor.gesture.region.cells, editor.auto_walls)
        .is_none()
    {
        state.invalidate();
    }
    ui.separator();
    let ready = ui.is_enabled() && !editor.gesture_active() && count > 0;
    let dirty_properties = editor.object_properties_dirty();
    let state = &mut editor.local_generator;
    let has_changes = state
        .preview
        .as_ref()
        .is_some_and(|p| !p.plan.cells.is_empty());
    let layer = state.picker.layer;
    let single = state
        .preview
        .as_ref()
        .is_some_and(|p| p.plan.action != Action::Generate);
    let restore = state
        .preview
        .as_ref()
        .is_some_and(|p| p.plan.can_restore(layer));
    let layer_ready = ready
        && match &state.preview {
            Some(p) => restore || p.plan.has_layer(layer),
            None => state.can_clear_existing(doc, scene, &editor.gesture.region.cells, layer),
        };
    ui.horizontal_wrapped(|ui| {
        let preview = ui
            .add_enabled(
                ready,
                egui::Button::new(tr!(terrain.local_generator_preview)),
            )
            .clicked();
        let layer_clicked = ui
            .add_enabled(
                layer_ready,
                egui::Button::new(if restore {
                    tr!(terrain.local_generator_restore)
                } else {
                    tr!(terrain.local_generator_clear)
                }),
            )
            .clicked();
        let apply = ui
            .add_enabled(
                ready && has_changes && !dirty_properties,
                egui::Button::new(if single {
                    tr!(terrain.local_generator_apply_layer)
                } else {
                    tr!(terrain.local_generator_apply)
                }),
            )
            .clicked();
        let cancel = ui
            .add_enabled(
                editor.local_generator.preview.is_some(),
                egui::Button::new(tr!(common.cancel)),
            )
            .clicked();
        let result = if preview {
            editor.generate_preview(scene)
        } else if layer_clicked {
            editor.toggle_preview_layer(scene, layer)
        } else if apply {
            editor.apply_generator(scene)
        } else {
            if cancel {
                editor.local_generator.clear();
            }
            Ok(())
        };
        if let Err(error) = result {
            editor.status = format!("{} {error:#}", tr!(terrain.local_generator_failed));
            editor.local_generator.notice = Some(editor.status.clone());
        }
    });
    if dirty_properties && has_changes {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            tr!(editing.finish_cancel_current_object_property_input),
        );
    }
    if let Some(message) = &editor.local_generator.notice {
        ui.colored_label(ui.visuals().warn_fg_color, message);
    } else if let Some(Preview { plan, .. }) = &editor.local_generator.preview {
        let warning = match plan.action {
            Action::Generate => None,
            Action::Clear(layer) => Some(tr!(
                terrain.local_generator_clear_warning,
                layer = layer_name(layer),
                count = plan.cleared.len()
            )),
        };
        if let Some(warning) = warning {
            ui.colored_label(ui.visuals().warn_fg_color, warning);
        }
        ui.small(tr!(
            terrain.local_generator_counts,
            cells = plan.eligible_ground,
            ground = plan.ground.len(),
            objects = plan.objects().len(),
            overlays = plan.overlays.len(),
            smudges = plan.smudges().len(),
            blocked = plan.blocked
        ));
        ui.small(if plan.cells.is_empty() {
            tr!(terrain.local_generator_no_changes)
        } else {
            tr!(terrain.local_generator_preview_hint)
        });
    }
}

fn layer_name(layer: Layer) -> &'static str {
    match layer {
        Layer::Ground => tr!(terrain.ground),
        Layer::Terrain => tr!(terrain.local_generator_terrain),
        Layer::Overlay => tr!(editing.overlay),
        Layer::Smudge => tr!(terrain.local_generator_smudge),
    }
}

#[derive(Default)]
pub(super) struct Picker {
    layer: Layer,
    index: usize,
    query: String,
    selected: bool,
}

impl Picker {
    pub(super) fn first(config: &Config) -> Self {
        let layer = if !config.ground.is_empty() {
            Layer::Ground
        } else if !config.terrain.is_empty() {
            Layer::Terrain
        } else if !config.overlays.is_empty() {
            Layer::Overlay
        } else if !config.smudges.is_empty() {
            Layer::Smudge
        } else {
            Layer::Ground
        };
        Self {
            layer,
            ..Default::default()
        }
    }
}

fn settings(
    ui: &mut egui::Ui,
    scene: &MapScene,
    state: &mut State,
    cache: &mut editing_ui::EditorUi,
    overlay_limit: usize,
) {
    let config = &mut state.config;
    let picker = &mut state.picker;
    ui.horizontal_wrapped(|ui| {
        for (layer, n) in [
            (Layer::Ground, config.ground.len()),
            (Layer::Terrain, config.terrain.len()),
            (Layer::Overlay, config.overlays.len()),
            (Layer::Smudge, config.smudges.len()),
        ] {
            let label = layer_name(layer);
            if ui
                .selectable_label(layer == picker.layer, format!("{label} ({n})"))
                .clicked()
                && picker.layer != layer
            {
                *picker = Picker {
                    layer,
                    ..Default::default()
                };
            }
        }
    });
    ui.small(tr!(terrain.local_generator_chance_hint));
    if picker.layer == Layer::Terrain {
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut config.clusters, tr!(terrain.local_generator_clusters));
            ui.label(tr!(terrain.local_generator_spacing));
            ui.add(egui::DragValue::new(&mut config.spacing).range(1..=32));
        });
    }
    if picker.layer == Layer::Overlay {
        ui.small(tr!(terrain.local_generator_overlay_warning));
    }
    ui.push_id(("group", picker.layer as u8), |ui| {
        let object_types = |name: &str| {
            scene
                .catalog
                .object_types
                .get(name)
                .map(Vec::as_slice)
                .unwrap_or_default()
        };
        match picker.layer {
            Layer::Ground => {
                let Some(group) = group_controls(
                    ui,
                    picker,
                    &mut config.ground,
                    Some(tr!(terrain.local_generator_indexes)),
                ) else {
                    return;
                };
                let entries = state
                    .groups
                    .iter()
                    .map(|(&id, name)| (id, format!("{} · #{id}", crate::labels::terrain(name))));
                materials(ui, picker, group, entries, |ctx, id| {
                    let brush = scene.brushes.iter().find(|b| {
                        b.key.variant == 0
                            && scene
                                .palette
                                .groups
                                .get(&b.key.tile_id)
                                .is_some_and(|g| g.id == *id)
                    })?;
                    terrain_ui::subtile_texture(cache, ctx, scene, brush.key)
                });
            }
            layer => {
                let (groups, section, ids, extra) = match layer {
                    Layer::Terrain => (
                        &mut config.terrain,
                        "Terrain",
                        object_types("Terrain"),
                        None,
                    ),
                    Layer::Smudge => (&mut config.smudges, "Smudge", object_types("Smudge"), None),
                    Layer::Overlay => (
                        &mut config.overlays,
                        "Overlay",
                        &scene.catalog.overlays[..scene.catalog.overlays.len().min(overlay_limit)],
                        Some(tr!(terrain.local_generator_data)),
                    ),
                    _ => unreachable!(),
                };
                let Some(group) = group_controls(ui, picker, groups, extra) else {
                    return;
                };
                let entries =
                    ids.iter()
                        .enumerate()
                        .filter(|(_, id)| !id.is_empty())
                        .map(|(i, id)| {
                            let mut label = asset_label(scene, id);
                            if layer == Layer::Overlay {
                                label.push_str(&format!(" · #{i}"));
                            }
                            (id.clone(), label)
                        });
                materials(ui, picker, group, entries, |ctx, id| {
                    if layer == Layer::Overlay {
                        editing_ui::sprite_texture_frame(
                            &mut cache.sprites,
                            ctx,
                            scene,
                            section,
                            id,
                            Some(0),
                        )
                    } else {
                        sprite_texture(&mut cache.sprites, ctx, scene, section, id)
                    }
                });
            }
        }
    });
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!(terrain.local_generator_patch_scale));
        ui.add(egui::DragValue::new(&mut config.scale).range(1..=255));
    });
}

fn group_controls<'a, T>(
    ui: &mut egui::Ui,
    picker: &mut Picker,
    groups: &'a mut Vec<Group<T>>,
    extra: Option<&str>,
) -> Option<&'a mut Group<T>> {
    ui.horizontal_wrapped(|ui| {
        if !groups.is_empty() {
            let label = |i: usize| {
                tr!(
                    terrain.local_generator_group,
                    n = i + 1,
                    count = groups[i].items.len()
                )
            };
            egui::ComboBox::from_id_salt("group-list")
                .selected_text(label(picker.index))
                .show_ui(ui, |ui| {
                    for (i, group) in groups.iter().enumerate() {
                        if ui
                            .selectable_value(
                                &mut picker.index,
                                i,
                                format!("{} · {}%", label(i), f64::from(group.chance) / 10000.),
                            )
                            .changed()
                        {
                            picker.query.clear();
                            picker.selected = false;
                        }
                    }
                });
        }
        if ui
            .add_enabled(
                groups.len() < MAX_GROUPS,
                egui::Button::new(tr!(terrain.local_generator_add_group)),
            )
            .clicked()
        {
            picker.index = groups.len();
            groups.push(Group::new(100_000, Vec::new()));
            picker.query.clear();
            picker.selected = false;
        }
        if ui
            .add_enabled(
                !groups.is_empty(),
                egui::Button::new(tr!(terrain.local_generator_remove_group)),
            )
            .clicked()
        {
            groups.remove(picker.index);
            picker.index = picker.index.saturating_sub(1);
            picker.selected = false;
            picker.query.clear();
        }
    });
    let Some(group) = groups.get_mut(picker.index) else {
        ui.small(tr!(terrain.local_generator_empty_layer));
        return None;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!(terrain.local_generator_chance));
        let mut percent = f64::from(group.chance) / 10000.;
        if ui
            .add(
                egui::DragValue::new(&mut percent)
                    .speed(0.1)
                    .range(0.0..=100.0)
                    .max_decimals(4)
                    .suffix("%"),
            )
            .changed()
        {
            group.chance = (percent * 10000.).round() as u32;
        }
        if let Some(label) = extra {
            ui.label(label);
            ui.add(
                egui::TextEdit::singleline(&mut group.options)
                    .desired_width(130.)
                    .hint_text(tr!(terrain.local_generator_numbers)),
            )
            .on_hover_text(tr!(terrain.local_generator_numbers));
        }
    });
    Some(group)
}

fn materials<T: Ord + Clone + std::fmt::Display>(
    ui: &mut egui::Ui,
    picker: &mut Picker,
    group: &mut Group<T>,
    entries: impl Iterator<Item = (T, String)>,
    mut texture: impl FnMut(&egui::Context, &T) -> Option<egui::TextureHandle>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut picker.query)
                .desired_width(200.)
                .hint_text(tr!(terrain.local_generator_search)),
        );
        ui.checkbox(&mut picker.selected, tr!(terrain.local_generator_selected));
    });
    let query = picker.query.trim().to_lowercase();
    let mut missing: BTreeSet<_> = group.items.iter().cloned().collect();
    let mut rows: Vec<_> = entries
        .filter(|(id, label)| {
            missing.remove(id);
            (!picker.selected || group.items.contains(id))
                && (query.is_empty()
                    || label.to_lowercase().contains(&query)
                    || id.to_string().to_lowercase().contains(&query))
        })
        .collect();
    for id in missing {
        rows.insert(
            0,
            (
                id.clone(),
                tr!(terrain.local_generator_missing_asset, id = id),
            ),
        );
    }
    egui::ScrollArea::vertical()
        .id_salt(("items", picker.index, &query, picker.selected))
        .max_height(178.)
        .auto_shrink([false, false])
        .show_rows(ui, 40., rows.len(), |ui, range| {
            for i in range {
                let (id, label) = &rows[i];
                ui.horizontal(|ui| {
                    let image = texture(ui.ctx(), id);
                    theme::thumbnail(ui, image.as_ref(), || label.clone());
                    let mut selected = group.items.contains(id);
                    if ui
                        .checkbox(&mut selected, label)
                        .on_hover_text(label)
                        .changed()
                    {
                        if selected {
                            group.items.push(id.clone());
                        } else {
                            group.items.retain(|v| v != id);
                        }
                    }
                });
            }
        });
}

pub(super) fn asset_label(scene: &MapScene, id: &str) -> String {
    if crate::i18n::selected_language() != crate::i18n::Language::Chinese {
        return scene.catalog.object_label(id).into_owned();
    }
    let name = scene.catalog.object_name_zh(id);
    let label = crate::labels::terrain(name);
    if label == id {
        id.to_owned()
    } else {
        format!("{label} · {id}")
    }
}
