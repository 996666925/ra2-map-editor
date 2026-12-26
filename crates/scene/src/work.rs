//! Cooperative cancellation and conservative scene updates from snapshot changes.
use crate::map::MapScene;
use anyhow::{Result, ensure};
use ra2_map_assets::assets::Install;
use ra2_map_document::{
    document::{Snapshot, Target},
    lighting::Profile,
    source::SourceMap,
};
use ra2_map_i18n::source;
use serde::Serialize;
use std::sync::Arc;
use vera20k_core::rules::ini_parser::IniFile;

pub fn checkpoint(cancelled: &dyn Fn() -> bool) -> Result<()> {
    ensure!(!cancelled(), "operation cancelled");
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneUpdateKind {
    MissionOnly,
    RecordsOnly,
    TerrainDelta,
    #[default]
    FullReload,
}

/// Explain the chosen refresh path and expose the requested spatial scope.
/// Candidate bounds are diagnostic; only the complete engine projection is
/// authoritative for terrain-dependent invalidation.
#[derive(Clone, Debug, Serialize)]
pub struct SceneUpdatePlan {
    pub kind: SceneUpdateKind,
    pub target_count: usize,
    pub terrain_targets: usize,
    pub overlay_targets: usize,
    pub record_targets: usize,
    pub other_targets: usize,
    pub candidate_bounds: Option<[[u16; 2]; 2]>,
    pub changed_projection_cells: usize,
    pub fallback_reason: Option<&'static str>,
}

impl Default for SceneUpdatePlan {
    fn default() -> Self {
        Self {
            kind: SceneUpdateKind::FullReload,
            target_count: 0,
            terrain_targets: 0,
            overlay_targets: 0,
            record_targets: 0,
            other_targets: 0,
            candidate_bounds: None,
            changed_projection_cells: 0,
            fallback_reason: Some("no_reusable_scene"),
        }
    }
}

/// Result of trying an incremental scene update. A rejected mission-only
/// candidate may return already serialized bytes so the full-load fallback
/// does not serialize the same snapshot a second time.
pub struct PlannedSceneUpdate {
    pub plan: SceneUpdatePlan,
    pub scene: Option<MapScene>,
    pub serialized_bytes: Option<Vec<u8>>,
    pub snapshot_serialize_ms: f64,
}

fn rejected(plan: SceneUpdatePlan) -> PlannedSceneUpdate {
    PlannedSceneUpdate {
        plan,
        scene: None,
        serialized_bytes: None,
        snapshot_serialize_ms: 0.,
    }
}

/// Known mission fields retain the complete visual scene. Record edits retain
/// resolved terrain/materials. Terrain edits reuse installation materials;
/// unknown INI and mixed terrain/INI edits fall back to a full load.
pub fn update_records(
    old: &MapScene,
    before: &Snapshot,
    after: &Snapshot,
    install: &Install,
    profile: Profile,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<MapScene>> {
    Ok(update_records_planned(old, before, after, install, profile, cancelled)?.scene)
}

pub fn update_records_planned(
    old: &MapScene,
    before: &Snapshot,
    after: &Snapshot,
    install: &Install,
    profile: Profile,
    cancelled: &dyn Fn() -> bool,
) -> Result<PlannedSceneUpdate> {
    let _dialect = vera20k_core::rules::ares_switch::read_ares_way(after.base.reads_ares);
    let mut plan = SceneUpdatePlan::default();
    if !Arc::ptr_eq(&before.base, &after.base) {
        plan.fallback_reason = Some("snapshot_baseline_changed");
        return Ok(rejected(plan));
    }
    if old.revision != install.revision {
        plan.fallback_reason = Some("resource_revision_changed");
        return Ok(rejected(plan));
    }
    // A canceled load can still activate a different theater before it exits.
    if !old
        .source
        .header
        .theater
        .eq_ignore_ascii_case(&install.theater_name)
    {
        plan.fallback_reason = Some("theater_changed");
        return Ok(rejected(plan));
    }
    if old.source.bundled_ice != install.theater.uses_bundled_ice() {
        plan.fallback_reason = Some("ice_resource_mode_changed");
        return Ok(rejected(plan));
    }
    if old.resolved.is_none() {
        plan.fallback_reason = Some("resolved_terrain_unavailable");
        return Ok(rejected(plan));
    }
    if old.visual.profile != Some(profile) {
        plan.fallback_reason = Some("lighting_profile_changed");
        return Ok(rejected(plan));
    }
    let Some(targets) = after.changed_targets_since(before) else {
        plan.fallback_reason = Some("target_delta_unavailable");
        return Ok(rejected(plan));
    };
    let targets: Vec<_> = targets.collect();
    plan.target_count = targets.len();
    plan.terrain_targets = targets
        .iter()
        .filter(|target| matches!(target, Target::Terrain(_)))
        .count();
    plan.overlay_targets = targets
        .iter()
        .filter(|target| matches!(target, Target::Overlay(_)))
        .count();
    plan.record_targets = targets
        .iter()
        .filter(|target| matches!(target, Target::Record(_)))
        .count();
    plan.other_targets =
        targets.len() - plan.terrain_targets - plan.overlay_targets - plan.record_targets;
    let mut min = [u16::MAX; 2];
    let mut max = [u16::MIN; 2];
    let mut candidate_count = 0;
    for cell in targets.iter().filter_map(|target| match target {
        Target::Terrain(cell) | Target::Overlay(cell) => Some(*cell),
        _ => None,
    }) {
        candidate_count += 1;
        for axis in 0..2 {
            min[axis] = min[axis].min(cell[axis]);
            max[axis] = max[axis].max(cell[axis]);
        }
    }
    if candidate_count > 0 {
        plan.candidate_bounds = Some([min, max]);
    }
    let terrain_changed = targets
        .iter()
        .any(|key| matches!(key, Target::Terrain(_) | Target::Overlay(_)));
    if terrain_changed && plan.other_targets > 0 {
        plan.fallback_reason = Some("terrain_mixed_with_ini_or_unknown_target");
        return Ok(rejected(plan));
    }
    if terrain_changed {
        plan.kind = SceneUpdateKind::TerrainDelta;
    } else if plan.record_targets > 0 {
        plan.kind = SceneUpdateKind::RecordsOnly;
    } else if targets.is_empty() {
        checkpoint(cancelled)?;
        plan.fallback_reason = Some("empty_target_delta");
        return Ok(rejected(plan));
    }
    if plan.kind != SceneUpdateKind::FullReload {
        plan.fallback_reason = None;
    }
    checkpoint(cancelled)?;
    let started = std::time::Instant::now();
    let serializing = std::time::Instant::now();
    let bytes = after.bytes()?;
    let snapshot_serialize_ms = serializing.elapsed().as_secs_f64() * 1000.;
    if plan.other_targets > 0 {
        let previous_ini = IniFile::from_bytes(old.source.bytes())?;
        let next_ini = IniFile::from_bytes(&bytes)?;
        let fields = crate::scene_changes::MissionFields::new(
            &previous_ini,
            &next_ini,
            &old.catalog,
            &install.catalog,
        );
        if targets.iter().any(|target| {
            !matches!(target, Target::Record(_))
                && !after
                    .ini_target(target)
                    .is_some_and(|(section, key)| fields.contains(section, key))
        }) {
            plan.kind = SceneUpdateKind::FullReload;
            plan.fallback_reason = Some("unknown_or_unsafe_ini_target");
            return Ok(PlannedSceneUpdate {
                plan,
                scene: None,
                serialized_bytes: Some(bytes),
                snapshot_serialize_ms,
            });
        }
        if plan.record_targets == 0 {
            plan.kind = SceneUpdateKind::MissionOnly;
            plan.fallback_reason = None;
        }
    }
    let parsing = std::time::Instant::now();
    let (source, map) = SourceMap::parse_with_assets(
        old.source.name.clone(),
        source!(workspace.editing_snapshot).into(),
        bytes,
        after.base.reads_ares,
        &install.manager,
    )?;
    let source_parse_ms = parsing.elapsed().as_secs_f64() * 1000.;
    checkpoint(cancelled)?;
    let mut scene = old.clone();
    scene.source = source;
    let mut sprite_prepare_ms = 0.;
    let mut planned_object_types = 0;
    let mut planned_overlay_frames = 0;
    let sprite_plan = if plan.kind != SceneUpdateKind::MissionOnly {
        scene.included_entities = crate::map::included_entity_records(&scene.source, &map);
        Some(crate::map::sprite_plan(
            &scene.source,
            &map,
            &scene.catalog,
            &scene.included_entities,
        ))
    } else if !old.sprites.complete {
        // An edit can supersede background completion of the first map palette.
        // Extend it only if cargo actually needs an unprepared type.
        let cargo = crate::map::cargo_sprites(&map, &scene.catalog);
        cargo
            .objects
            .iter()
            .any(|key| !old.sprites.entries.contains_key(key))
            .then_some(cargo)
    } else {
        None
    };
    if let Some(sprite_plan) = sprite_plan {
        let sprite_started = std::time::Instant::now();
        scene.sprites = install.map_sprite_palette_seeded_controlled(
            &scene.catalog,
            &sprite_plan,
            Some(&old.sprites),
            cancelled,
        )?;
        sprite_prepare_ms = sprite_started.elapsed().as_secs_f64() * 1000.;
        planned_object_types = sprite_plan.objects.len();
        planned_overlay_frames = sprite_plan.overlay_frames.len();
    }
    scene.refresh_metrics = crate::map::SceneRefreshMetrics {
        snapshot_serialize_ms,
        source_parse_ms,
        scenario_catalog_reused: true,
        sprite_palette_complete: scene.sprites.complete,
        planned_object_types,
        planned_overlay_frames,
        sprite_prepare_ms,
        ..Default::default()
    };
    if plan.kind != SceneUpdateKind::TerrainDelta {
        scene.capture_shared_terrain_metrics();
    }
    if plan.kind == SceneUpdateKind::TerrainDelta {
        scene.rebuild_terrain(&map, install, profile, Some(old), cancelled)?;
        plan.changed_projection_cells = scene.refresh_metrics.changed_projection_cells;
    } else if plan.kind == SceneUpdateKind::RecordsOnly {
        let projecting = std::time::Instant::now();
        scene.visual = Arc::new(crate::visual::VisualScene::build_cached(
            &scene,
            install,
            old.resolved.as_ref().unwrap(),
            profile,
            Some(crate::visual::SceneReuse::Records(&old.visual)),
            cancelled,
        )?);
        scene.refresh_metrics.visual_projection_ms = projecting.elapsed().as_secs_f64() * 1000.;
    }
    scene.capture_visual_metrics(Some(old));
    scene.elapsed_ms = started.elapsed().as_millis();
    Ok(PlannedSceneUpdate {
        plan,
        scene: Some(scene),
        serialized_bytes: None,
        snapshot_serialize_ms,
    })
}

#[cfg(test)]
mod tests;
