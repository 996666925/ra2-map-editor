//! Native-size inspection of complete draw passes from the published map.
use super::*;
use ra2_map_assets::assets::AssetInfo;
use ra2_map_document::document::Baseline;
use ra2_map_scene::visual::{ViewOptions, VisualScene};

pub(super) struct AppliedScene {
    pub(super) source: PreviewSource,
    pub(super) visual: Arc<VisualScene>,
    pub(super) terrain: Option<Arc<ra2_map_voxel::map::resolved_terrain::ResolvedTerrainGrid>>,
    pub(super) baseline: Arc<Baseline>,
    activity_input: Arc<building_activity_executor::InputSnapshot>,
    entries: Vec<Entry>,
    sections: Vec<String>,
}

#[derive(Clone)]
struct Entry {
    owner: u64,
    section: String,
    key: String,
    kind: String,
    cell: Option<[u16; 2]>,
    activity_available: bool,
}

pub(super) struct PlacedView {
    query: String,
    section: Option<String>,
    filtered: Vec<usize>,
    filter_key: Option<(String, Option<String>)>,
    selected: Option<usize>,
    lighting: bool,
    remap: bool,
    house_blackout: bool,
    request: Option<u64>,
    displayed: Option<PlacedImage>,
    // Last committed dimensions only: never keep old pixels during a request.
    metadata: Option<PlacedMetadata>,
    requested_owner: Option<u64>,
    vehicle_return: Option<String>,
    timeline: building_timeline::Timeline,
    reference_bounds: Option<egui::Rect>,
    suspended: bool,
    resume_request: bool,
}

#[derive(Clone, Copy)]
struct PlacedMetadata {
    size: [u32; 2],
    bounds: egui::Rect,
    draw_count: usize,
}

struct PlacedImage {
    reference: egui::Rect,
    activity: Option<building_activity_executor::Frame>,
    texture: egui::TextureHandle,
    image: Arc<DecodedImage>,
    bounds: egui::Rect,
    draw_count: usize,
}

impl Default for PlacedView {
    fn default() -> Self {
        Self {
            query: String::new(),
            section: None,
            filtered: Vec::new(),
            filter_key: None,
            selected: None,
            lighting: true,
            remap: true,
            house_blackout: false,
            request: None,
            displayed: None,
            metadata: None,
            requested_owner: None,
            vehicle_return: None,
            timeline: Default::default(),
            reference_bounds: None,
            suspended: false,
            resume_request: false,
        }
    }
}

fn declared_activity(catalog: &ra2_map_assets::catalog::Catalog, id: &str) -> bool {
    let rules_image = catalog
        .rules
        .section_or_empty(id)
        .read_name("Image", 256)
        .unwrap_or(id);
    let image = catalog
        .alternate_theater_shp("Structures", id)
        .map_or(rules_image, |appearance| appearance.image.as_str());
    let image = catalog.art.resolve_effective_image_id(id, image);
    catalog
        .art
        .get(&image)
        .is_some_and(|art| !art.building_anims.is_empty())
}

impl Browser {
    pub(crate) fn set_applied_scene(
        &mut self,
        mapped: Option<(PreviewSource, &ra2_map_scene::map::MapScene, Arc<Baseline>)>,
    ) {
        let changed = match (&self.applied_scene, &mapped) {
            (None, None) => false,
            (Some(old), Some((source, map, baseline))) => {
                old.source != *source
                    || !Arc::ptr_eq(&old.visual, &map.visual)
                    || !Arc::ptr_eq(&old.baseline, baseline)
                    || !Arc::ptr_eq(&old.activity_input.map, &map.source.shared_bytes())
                    || old.activity_input.reads_ares != map.source.reads_ares
                    || match (&old.terrain, map.resolved_terrain()) {
                        (None, None) => false,
                        (Some(old), Some(new)) => !Arc::ptr_eq(old, new),
                        _ => true,
                    }
            }
            _ => true,
        };
        if !changed {
            return;
        }
        self.clear_placed();
        self.clear_native_context();
        self.clear_aircraft_placement();
        self.applied_scene = mapped.map(|(source, map, baseline)| {
            let visual = map.visual.clone();
            let entries: Vec<_> = baseline
                .records
                .iter()
                .filter(|(owner, _)| visual.owners.contains_key(owner))
                .map(|(&owner, record)| Entry {
                    owner,
                    section: record.section.clone(),
                    key: record.key.clone(),
                    kind: record.type_id(),
                    cell: record.cell(),
                    activity_available: record.section == "Structures"
                        && declared_activity(&map.catalog, &record.type_id()),
                })
                .collect();
            let sections = entries
                .iter()
                .map(|entry| entry.section.clone())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            AppliedScene {
                activity_input: Arc::new(building_activity_executor::InputSnapshot {
                    source: source.clone(),
                    map: map.source.shared_bytes(),
                    reads_ares: map.source.reads_ares,
                    mode: None,
                    extra_art: None,
                }),
                source,
                visual,
                terrain: map.resolved_terrain().cloned(),
                baseline,
                entries,
                sections,
            }
        });
    }

    pub(super) fn current_scene(&self) -> Option<&AppliedScene> {
        self.applied_scene.as_ref().filter(|scene| {
            self.preferences.map_source && self.source.as_ref() == Some(&scene.source)
        })
    }

    pub(super) fn vehicle_map_records(&self, kind: &str) -> Vec<(u64, String)> {
        self.current_scene().map_or_else(Vec::new, |scene| {
            scene
                .entries
                .iter()
                .filter(|entry| entry.section == "Units" && entry.kind.eq_ignore_ascii_case(kind))
                .map(|entry| {
                    (
                        entry.owner,
                        match entry.cell {
                            Some([x, y]) => format!("{} · {} [{x}, {y}]", entry.key, entry.kind),
                            None => format!("{} · {}", entry.key, entry.kind),
                        },
                    )
                })
                .collect()
        })
    }

    pub(super) fn open_vehicle_map_record(
        &mut self,
        ctx: &egui::Context,
        owner: u64,
    ) -> Result<()> {
        let id = self
            .vehicle_view
            .as_ref()
            .context(tr!(object_preview.vehicle_identity_missing))?
            .id
            .clone();
        let index = self
            .current_scene()
            .context(tr!(object_preview.published_scene_missing))?
            .entries
            .iter()
            .position(|entry| {
                entry.owner == owner
                    && entry.section == "Units"
                    && entry.kind.eq_ignore_ascii_case(&id)
            })
            .context(tr!(object_preview.vehicle_map_record_no_longer_matches))?;
        self.enter_placed_mode(ctx)?;
        let view = self
            .placed_view
            .as_mut()
            .context(tr!(object_preview.placed_mode_missing))?;
        view.selected = Some(index);
        view.section = Some("Units".into());
        view.query = id.clone();
        view.vehicle_return = Some(id);
        self.request_placed();
        Ok(())
    }

    pub(super) fn return_vehicle_model(&mut self) -> Result<()> {
        let id = self
            .placed_view
            .as_ref()
            .and_then(|view| view.vehicle_return.clone())
            .context(tr!(object_preview.no_vehicle_rules_identity_restore))?;
        ensure!(
            self.current_objects()
                .and_then(|o| o.catalog.vehicle_appearance(&id))
                .is_some(),
            tr!(object_preview.vehicle_rules_binding_no_longer_published)
        );
        self.select_vehicle(&id);
        Ok(())
    }

    pub(super) fn aircraft_map_records(&self, kind: &str) -> Vec<(u64, String)> {
        self.current_scene().map_or_else(Vec::new, |scene| {
            scene
                .baseline
                .records
                .iter()
                .filter(|(_, record)| {
                    record.section == "Aircraft"
                        && record.type_id().eq_ignore_ascii_case(kind)
                        && record.cell().is_some()
                })
                .map(|(&id, record)| {
                    let [x, y] = record.cell().expect("filtered cell");
                    (id, format!("{} [{}, {}]", record.key, x, y))
                })
                .collect()
        })
    }

    pub(super) fn aircraft_map_record(
        &self,
        owner: u64,
    ) -> Option<(
        &ra2_map_voxel::map::resolved_terrain::ResolvedTerrainGrid,
        &ra2_map_document::document::Record,
    )> {
        let scene = self.current_scene()?;
        Some((
            scene.terrain.as_deref()?,
            scene.baseline.records.get(&owner)?,
        ))
    }

    pub(super) fn suspend_placed(&mut self) {
        if let Some(view) = &mut self.placed_view
            && !view.suspended
        {
            view.suspended = true;
            view.timeline.stop();
            view.resume_request = view.request.take().is_some();
            if let Some(service) = &self.placed_service {
                service.cancel();
            }
        }
    }

    pub(super) fn clear_placed(&mut self) {
        if self.placed_view.take().is_some() {
            self.error = None;
            self.notice = None;
            self.export_status = None;
            self.canvas_rect = None;
        }
        if let Some(service) = &self.placed_service {
            service.cancel();
        }
    }

    pub(super) fn placed_mode_button(&mut self, ui: &mut egui::Ui) {
        let available = self.current_scene().is_some();
        let active = self.placed_view.is_some();
        if !theme::navigation_tab(ui, tr!(object_preview.map_objects), active, available)
            .on_disabled_hover_text(tr!(object_preview.available_after_opening_map_loading))
            .clicked()
            || active
        {
            return;
        }
        if let Err(error) = self.enter_placed_mode(ui.ctx()) {
            self.error = Some(format!("{error:#}"));
        }
    }

    fn enter_placed_mode(&mut self, ctx: &egui::Context) -> Result<()> {
        if self.placed_service.is_none() {
            self.placed_service = Some(super::placed_object_worker::Service::new(ctx.clone())?);
        }
        self.clear_video();
        self.clear_audio();
        self.cancel_primary();
        self.request_id = None;
        self.clear_aircraft();
        self.object_view = None;
        self.selection = None;
        self.selection3d = None;
        self.game_model_pending = false;
        self.displayed = None;
        self.view3d = None;
        self.native3d = Default::default();
        self.pending_export3d = None;
        self.export_draw3d = None;
        self.playing = false;
        self.error = None;
        self.notice = None;
        self.export_status = None;
        self.camera.reset_fit();
        if let Some(renderer) = &self.renderer3d {
            renderer.clear();
        }
        self.placed_view = Some(PlacedView::default());
        Ok(())
    }

    #[cfg(feature = "smoke-test")]
    pub(super) fn smoke_placed_start(&mut self, ctx: &egui::Context) -> Result<serde_json::Value> {
        let scene = self
            .current_scene()
            .context("Placed smoke needs the published map")?;
        let mut attempts = Vec::new();
        let mut selected = None;
        for kind in ["MTNK", "GAPOWR"] {
            for (index, entry) in scene
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.kind.eq_ignore_ascii_case(kind))
            {
                let preview = scene
                    .visual
                    .object_preview_controlled(entry.owner, &|| false)?;
                attempts.push(serde_json::json!({"type":kind,"section":entry.section,
                    "key":entry.key,"draw_count":preview.draws().len()}));
                if preview.draws().len() >= 2 {
                    selected = Some(index);
                    break;
                }
            }
            if selected.is_some() {
                break;
            }
        }
        let selected =
            selected.context("Neither MTNK nor GAPOWR has a published multilayer appearance")?;
        self.enter_placed_mode(ctx)?;
        self.placed_view
            .as_mut()
            .context("Placed mode was not entered")?
            .selected = Some(selected);
        self.request_placed();
        Ok(serde_json::json!({"sample_candidates":attempts,
            "selection_policy":"first published multilayer MTNK, then GAPOWR"}))
    }

    #[cfg(feature = "smoke-test")]
    pub(super) fn smoke_placed_options(&mut self, lighting: bool, remap: bool) -> Result<()> {
        let view = self
            .placed_view
            .as_mut()
            .context("Placed smoke lost selection")?;
        view.lighting = lighting;
        view.remap = remap;
        self.request_placed();
        Ok(())
    }

    #[cfg(feature = "smoke-test")]
    pub(super) fn smoke_placed_blackout(&mut self, house_blackout: bool) -> Result<()> {
        let scene = self
            .current_scene()
            .context("Placed smoke map was revoked")?;
        let entry = self
            .placed_view
            .as_ref()
            .and_then(|view| view.selected)
            .and_then(|index| scene.entries.get(index))
            .context("Placed smoke lost selection")?;
        ensure!(
            !house_blackout || scene.visual.has_house_blackout_pose(entry.owner),
            "Placed smoke record has no house blackout pose"
        );
        self.placed_view
            .as_mut()
            .context("Placed smoke mode was revoked")?
            .house_blackout = house_blackout;
        self.request_placed();
        Ok(())
    }

    #[cfg(feature = "smoke-test")]
    pub(super) fn smoke_placed_probe(
        &self,
    ) -> Result<Option<(serde_json::Value, Arc<DecodedImage>)>> {
        self.smoke_placed_probe_min_draws(2)
    }

    /// Single-layer Vehicles are valid; the multilayer object audit keeps its
    /// stricter two-pass requirement via smoke_placed_probe.
    #[cfg(feature = "smoke-test")]
    pub(super) fn smoke_placed_probe_min_draws(
        &self,
        minimum_draws: usize,
    ) -> Result<Option<(serde_json::Value, Arc<DecodedImage>)>> {
        ensure!(minimum_draws > 0, "Placed smoke must require visible draws");
        if let Some(error) = &self.error {
            anyhow::bail!("Placed smoke failed: {error}");
        }
        let scene = self
            .current_scene()
            .context("Placed smoke map was revoked")?;
        let view = self
            .placed_view
            .as_ref()
            .context("Placed smoke mode was revoked")?;
        if view.request.is_some() {
            return Ok(None);
        }
        let Some(displayed) = &view.displayed else {
            return Ok(None);
        };
        let entry = view
            .selected
            .and_then(|index| scene.entries.get(index))
            .context("Placed record disappeared")?;
        ensure!(
            displayed.draw_count >= minimum_draws,
            "Placed smoke needs at least {minimum_draws} production draw layers"
        );
        Ok(Some((
            serde_json::json!({"type":entry.kind,"section":entry.section,"key":entry.key,
            "owner":entry.owner,"cell":entry.cell,"draw_count":displayed.draw_count,
            "lighting":view.lighting,"remap":view.remap,"house_blackout":view.house_blackout,
            "bounds":[displayed.bounds.min.x,
                displayed.bounds.min.y,displayed.bounds.max.x,displayed.bounds.max.y],
            "actual_size":[displayed.image.info.width,displayed.image.info.height],
            "source":displayed.image.info.source,"published_revision":scene.source.revision,
            "production_worker":true,"same_published_visual":true}),
            displayed.image.clone(),
        )))
    }

    pub(super) fn placed_library(&mut self, ui: &mut egui::Ui) {
        let Some(scene) = self.applied_scene.as_ref() else {
            return;
        };
        let Some(view) = &mut self.placed_view else {
            return;
        };
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        theme::section(ui, tr!(object_preview.map_objects), "");
        ui.add(
            theme::search(&mut view.query, tr!(object_preview.search_types_records))
                .desired_width(ui.available_width()),
        )
        .accessible_name(tr!(object_preview.search_types_records));
        let label = ui.label(tr!(object_preview.object_category));
        egui::ComboBox::from_id_salt("placed-object-section")
            .width(ui.available_width())
            .selected_text(view.section.as_deref().unwrap_or(tr!(common.all)))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut view.section, None, tr!(common.all));
                for section in &scene.sections {
                    ui.selectable_value(&mut view.section, Some(section.clone()), section);
                }
            })
            .response
            .labelled_by(label.id);
        let key = (view.query.trim().to_ascii_uppercase(), view.section.clone());
        let changed = view.filter_key.as_ref() != Some(&key);
        if changed {
            view.filtered = scene
                .entries
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| {
                    let section = key
                        .1
                        .as_ref()
                        .is_none_or(|section| section == &entry.section);
                    let matches = key.0.is_empty()
                        || entry.kind.to_ascii_uppercase().contains(&key.0)
                        || entry.key.to_ascii_uppercase().contains(&key.0);
                    (section && matches).then_some(index)
                })
                .collect();
            view.filter_key = Some(key);
        }
        if view.filtered.is_empty() {
            ui.label(tr!(object_preview.no_matching_map_objects));
        }
        ui.separator();
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("placed-object-list")
            .max_height(ui.available_height())
            .auto_shrink([false, false]);
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let mut selected = false;
        let list = scroll.show_rows(ui, 28., view.filtered.len(), |ui, rows| {
            for row in rows {
                let index = view.filtered[row];
                let entry = &scene.entries[index];
                let text = format!("{} · {} [{}]", entry.kind, entry.section, entry.key);
                let response = ui
                    .add(
                        egui::Button::new(&text)
                            .selected(view.selected == Some(index))
                            .frame(false)
                            .truncate()
                            .min_size(egui::vec2(ui.available_width(), 26.)),
                    )
                    .on_hover_text(&text);
                if response.clicked() {
                    if view.selected != Some(index) {
                        view.house_blackout = false;
                    }
                    view.selected = Some(index);
                    selected = true;
                }
            }
        });
        self.list_rect = Some(list.inner_rect);
        if selected {
            self.request_placed();
        }
    }

    pub(super) fn request_placed(&mut self) {
        let Some(scene) = self.current_scene() else {
            return;
        };
        let visual = scene.visual.clone();
        let activity_input = Arc::clone(&scene.activity_input);
        let Some(view) = &mut self.placed_view else {
            return;
        };
        let Some(entry) = view
            .selected
            .and_then(|index| self.applied_scene.as_ref()?.entries.get(index))
        else {
            return;
        };
        let Some(service) = &self.placed_service else {
            return;
        };
        if view.requested_owner != Some(entry.owner) {
            view.requested_owner = Some(entry.owner);
            view.metadata = None;
            view.reference_bounds = None;
            view.timeline = Default::default();
            self.camera.reset_fit();
        }
        view.suspended = false;
        view.resume_request = false;
        view.displayed = None;
        view.request = None;
        self.error = None;
        self.export_status = None;
        let options = ViewOptions {
            lighting: view.lighting,
            remap: view.remap,
            ..Default::default()
        };
        let requested = if view.timeline.enabled {
            let record = self
                .applied_scene
                .as_ref()
                .and_then(|s| s.baseline.records.get(&entry.owner));
            let request = record
                .filter(|r| r.section == "Structures")
                .and_then(|record| {
                    record.fields().get(2).cloned().map(|health| {
                        building_activity_executor::Request {
                            input: activity_input,
                            id: record.type_id(),
                            authored_health: vera20k_core::rules::ini_value::crt_atoi(&health),
                            house_blackout: view.house_blackout,
                            tick: view.timeline.tick,
                        }
                    })
                });
            match request {
                Some(request) => service.request_activity(visual, entry.owner, options, request),
                None => Err(anyhow::anyhow!(tr!(
                    object_preview.published_building_health_unavailable
                ))),
            }
        } else if view.house_blackout {
            service.request_house_blackout(visual, entry.owner, options)
        } else {
            service.request(visual, entry.owner, options)
        };
        match requested {
            Ok(id) => view.request = Some(id),
            Err(error) => {
                // Includes UI-side request/texture validation failures: drop any
                // cached child session on the worker, never on the UI thread.
                service.cancel();
                view.timeline.stop();
                self.error = Some(format!("{error:#}"));
            }
        }
    }

    pub(super) fn poll_placed(&mut self, ctx: &egui::Context) {
        let Some(service) = &self.placed_service else {
            return;
        };
        let response = match service.try_recv() {
            Ok(Some(response)) => response,
            Ok(None) => return,
            Err(error) => {
                if let Some(view) = &mut self.placed_view
                    && view.request.take().is_some()
                {
                    view.timeline.stop();
                    self.error = Some(format!("{error:#}"));
                }
                match super::placed_object_worker::Service::new(ctx.clone()) {
                    Ok(service) => self.placed_service = Some(service),
                    Err(restart) => {
                        self.error = Some(tr!(
                            object_preview.error_failed_restart_worker_restart,
                            error = format!("{error:#}"),
                            restart = format!("{restart:#}")
                        ))
                    }
                }
                return;
            }
        };
        let Some(scene) = self.current_scene() else {
            return;
        };
        if !Arc::ptr_eq(&scene.visual, &response.scene) {
            return;
        }
        let Some(view) = &mut self.placed_view else {
            return;
        };
        if view.request != Some(response.id) {
            return;
        }
        let Some(entry) = view
            .selected
            .and_then(|index| self.applied_scene.as_ref()?.entries.get(index))
        else {
            return;
        };
        if entry.owner != response.owner {
            return;
        }
        view.request = None;
        let result = response.result.and_then(|rendered| {
            ensure!(
                rendered.activity.is_some() == view.timeline.enabled,
                tr!(object_preview.object_preview_response_different_activity)
            );
            if let Some(frame) = &rendered.activity {
                ensure!(
                    frame.tick == view.timeline.tick,
                    tr!(object_preview.object_preview_response_stale_logic_tick)
                );
            }
            let [width, height] = rendered.image.size;
            let max = ctx.input(|input| input.max_texture_side);
            ensure!(
                width > 0 && height > 0 && width as usize <= max && height as usize <= max,
                tr!(
                    object_preview.object_preview_exceeds_max_pixel_texture,
                    max = max
                )
            );
            ensure!(
                rendered.image.rgba.len() as u64 == u64::from(width) * u64::from(height) * 4,
                tr!(object_preview.invalid_object_preview_image)
            );
            let color = egui::ColorImage::from_rgba_unmultiplied(
                [width as usize, height as usize],
                &rendered.image.rgba,
            );
            let texture =
                ctx.load_texture("asset-preview-placed", color, egui::TextureOptions::NEAREST);
            let image = Arc::new(DecodedImage {
                model_remap_gain: None,
                info: AssetInfo {
                    name: entry.kind.clone(),
                    source: format!("{} [{}]", entry.section, entry.key),
                    palette: String::new(),
                    palette_source: String::new(),
                    index: rendered.activity.as_ref().map_or(0, |f| f.tick as usize),
                    count: 1,
                    offset: [0, 0],
                    width,
                    height,
                },
                indices: Vec::new(),
                rgba: rendered.image.rgba,
            });
            Ok(PlacedImage {
                reference: rendered.reference,
                activity: rendered.activity,
                texture,
                image,
                bounds: rendered.bounds,
                draw_count: rendered.draw_count,
            })
        });
        match result {
            Ok(image) => {
                view.reference_bounds.get_or_insert(image.reference);
                if let Some(frame) = &image.activity {
                    view.timeline
                        .accepted(ctx.input(|input| input.time), frame.finished());
                }
                view.metadata = Some(PlacedMetadata {
                    size: [image.image.info.width, image.image.info.height],
                    bounds: image.bounds,
                    draw_count: image.draw_count,
                });
                view.displayed = Some(image);
            }
            Err(error) => {
                // Includes UI-side request/texture validation failures: drop any
                // cached child session on the worker, never on the UI thread.
                service.cancel();
                view.timeline.stop();
                self.error = Some(format!("{error:#}"));
            }
        }
    }

    pub(super) fn preview_placed(&mut self, ui: &mut egui::Ui) {
        let resume = self.placed_view.as_mut().is_some_and(|view| {
            view.suspended = false;
            std::mem::take(&mut view.resume_request)
        });
        if resume {
            self.request_placed();
        }
        if self
            .placed_view
            .as_ref()
            .is_some_and(|view| view.vehicle_return.is_some())
            && ui
                .button(tr!(object_preview.return_vehicle_rules_model))
                .clicked()
        {
            if let Err(error) = self.return_vehicle_model() {
                self.error = Some(format!("{error:#}"));
            }
            return;
        }

        let now = ui.input(|input| input.time);
        let error_free = self.error.is_none();
        let advance = self.placed_view.as_mut().is_some_and(|view| {
            let ready = error_free && view.request.is_none() && view.displayed.is_some();
            if view.timeline.playing() && ready {
                ui.ctx().request_repaint_after(Duration::from_millis(16));
            }
            view.timeline.advance(now, ready)
        });
        if advance {
            self.request_placed();
        }
        let scene = self.applied_scene.as_ref();
        let Some(view) = &mut self.placed_view else {
            return;
        };
        let mut changed = false;
        let mut retry = false;
        let mut export = false;
        let mut panes = layout::preview_panes(ui, "placed-object", None);
        if let Some(settings) = panes.settings.as_mut() {
            egui::ScrollArea::vertical()
                .id_salt("placed-object-inspector")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .auto_shrink([false, false])
                .show(settings, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    if let Some(entry) = view
                        .selected
                        .and_then(|index| self.applied_scene.as_ref()?.entries.get(index))
                    {
                        ui.heading(&entry.kind);
                        ui.label(format!("{} [{}]", entry.section, entry.key));
                        if let Some([x, y]) = entry.cell {
                            ui.label(tr!(object_preview.map_cell_x_y, x = x, y = y));
                        }
                    }
                    if view.selected.is_some_and(|index| {
                        scene.is_some_and(|scene| {
                            scene.entries.get(index).is_some_and(|entry| {
                                scene.visual.has_house_blackout_pose(entry.owner)
                            })
                        })
                    }) {
                        changed |= crate::ui_theme::check(
                            ui,
                            &mut view.house_blackout,
                            tr!(object_preview.simulate_house_blackout_rules_art),
                        )
                        .changed();
                    }
                    if view.selected.is_some_and(|index| {
                        scene.is_some_and(|scene| {
                            scene.entries.get(index).is_some_and(|entry| {
                                entry.activity_available
                                    && scene.visual.has_building_activity_pose(entry.owner)
                            })
                        })
                    }) {
                        egui::CollapsingHeader::new(tr!(
                            object_preview.building_animation_logic_frames
                        ))
                        .id_salt("building-animation-frames")
                        .show(ui, |ui| {
                            changed |= view.timeline.controls(ui, error_free);
                            let frame_status = view
                                .displayed
                                .as_ref()
                                .and_then(|image| image.activity.as_ref())
                                .map(|frame| {
                                    tr!(
                                        object_preview.displayed_logic_frame_tick_body_frame,
                                        tick = frame.tick,
                                        body = frame.body_frame,
                                        count = frame.slots.len(),
                                        state = if frame.damaged {
                                            tr!(object_preview.damaged)
                                        } else {
                                            tr!(object_preview.normal)
                                        }
                                    )
                                })
                                .unwrap_or_else(|| {
                                    if view.timeline.enabled {
                                        tr!(
                                            object_preview.target_logic_frame_tick,
                                            tick = view.timeline.tick
                                        )
                                    } else {
                                        String::new()
                                    }
                                });
                            layout::status_line(ui, &frame_status);
                        });
                    }
                    layout::status_line(
                        ui,
                        if view.timeline.enabled {
                            tr!(object_preview.logic_frame_snapshots_completed_building)
                        } else if view.house_blackout {
                            tr!(object_preview.shows_attached_animations_during_blackout)
                        } else {
                            tr!(object_preview.shows_static_appearance_published_current)
                        },
                    );
                    layout::status_line(
                        ui,
                        tr!(object_preview.terrain_neighboring_objects_isolated_shadows),
                    );
                    ui.horizontal_wrapped(|ui| {
                        changed |= crate::ui_theme::check(
                            ui,
                            &mut view.lighting,
                            tr!(object_preview.map_lighting),
                        )
                        .changed();
                        changed |= crate::ui_theme::check(
                            ui,
                            &mut view.remap,
                            tr!(object_preview.house_colors),
                        )
                        .changed();
                    });
                    let status = self.error.as_deref().unwrap_or_else(|| {
                        if view.request.is_some() {
                            tr!(common.reading_assets)
                        } else {
                            ""
                        }
                    });
                    ui.scope(|ui| {
                        if self.error.is_some() {
                            ui.visuals_mut().override_text_color = Some(crate::ui_theme::ERROR);
                        }
                        layout::status_line(ui, status);
                    });
                    let (size, origin) = view
                        .metadata
                        .map(|metadata| {
                            (
                                tr!(
                                    object_preview.image_width_height_count_draw_passes,
                                    width = metadata.size[0],
                                    height = metadata.size[1],
                                    count = metadata.draw_count
                                ),
                                tr!(
                                    object_preview.map_pixel_origin_x_y,
                                    x = metadata.bounds.left(),
                                    y = metadata.bounds.top()
                                ),
                            )
                        })
                        .unwrap_or_default();
                    layout::status_line(ui, &size);
                    layout::status_line(ui, &origin);
                    let ready = view.displayed.is_some() && view.request.is_none();
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(ready, egui::Button::new(tr!(common.fit_view)))
                            .clicked()
                        {
                            view.reference_bounds = view.displayed.as_ref().map(|image| {
                                if image.activity.is_some() {
                                    // A completed animation may be a valid 1x1 empty
                                    // frame. Keep the published object's scale when
                                    // fitting it, while including larger live frames.
                                    image.reference.union(image.bounds)
                                } else {
                                    image.bounds
                                }
                            });
                            self.camera.reset_fit();
                        }
                        if ui.add_enabled(ready, egui::Button::new("1:1")).clicked() {
                            self.camera.one_to_one(ui.ctx().pixels_per_point());
                        }
                        export = ui
                            .add_enabled(
                                ready && !self.exporter.busy(),
                                egui::Button::new(tr!(common.export_png)),
                            )
                            .on_hover_text(
                                tr!(object_preview.export_includes_game_background_color),
                            )
                            .clicked();
                        retry = ui
                            .add_enabled(
                                view.selected.is_some()
                                    && view.request.is_none()
                                    && self.error.is_some(),
                                egui::Button::new(tr!(common.retry_selected_asset)),
                            )
                            .clicked();
                    });
                    layout::status_line(
                        ui,
                        if self.exporter.busy() {
                            tr!(common.exporting)
                        } else {
                            self.export_status.as_deref().unwrap_or("")
                        },
                    );
                });
        }
        let ui = &mut panes.canvas;
        if changed || retry {
            self.request_placed();
        }
        if export
            && let Some(displayed) = self
                .placed_view
                .as_ref()
                .and_then(|view| view.displayed.as_ref())
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("PNG", &["png"])
                .set_file_name(displayed.activity.as_ref().map_or_else(
                    || format!("{}-map.png", displayed.image.info.name),
                    |frame| format!("{}-tick-{}.png", displayed.image.info.name, frame.tick),
                ))
                .save_file()
        {
            let size = [displayed.image.info.width, displayed.image.info.height];
            self.export_status = None;
            if let Err(error) =
                self.exporter
                    .start(ui.ctx(), displayed.image.clone(), size, [0, 0], path)
            {
                self.export_status = Some(tr!(common.export_failed, error = format!("{error:#}")));
            }
        }
        if let Some(displayed) = self
            .placed_view
            .as_ref()
            .and_then(|view| view.displayed.as_ref())
        {
            let texture = displayed.texture.clone();
            let size = [displayed.image.info.width, displayed.image.info.height];
            let reference = self
                .placed_view
                .as_ref()
                .and_then(|view| view.reference_bounds)
                .unwrap_or(displayed.bounds);
            let offset = displayed.bounds.min - reference.min;
            self.project_image_canvas(
                ui,
                &texture,
                viewer::CanvasImage {
                    canvas: [reference.width() as u32, reference.height() as u32],
                    image: size,
                    offset: [offset.x.round() as i32, offset.y.round() as i32],
                    empty: false,
                    clip_to_canvas: false,
                },
            );
        } else {
            // Keep the pane geometry stable while its pixels are revoked.
            self.canvas_rect = Some(ui.available_rect_before_wrap());
            let message = if self.error.is_some() {
                tr!(common.loading_failed)
            } else if self
                .placed_view
                .as_ref()
                .is_some_and(|view| view.request.is_some())
            {
                tr!(common.reading_assets)
            } else {
                tr!(object_preview.select_map_object_list)
            };
            ui.centered_and_justified(|ui| {
                ui.label(message);
            });
        }
    }
}

#[path = "smoke_support/smoke_building.rs"]
#[cfg(feature = "smoke-test")]
mod smoke_building;

#[cfg(test)]
mod tests;
