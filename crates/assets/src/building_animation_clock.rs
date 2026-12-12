//! Bounded offline sampling of fresh building-slot AnimClasses.
//!
//! Uses the pinned engine's public constructor and Main_Tick entry, never a
//! replacement modulo/loop implementation. This models a fresh, delay-zero
//! slot's animation clock, NOT a live building, its power state, slot replacement,
//! damage transition, garrison state, or map-dependent effects. The caller selects
//! the normal/damaged animation type and composes its pixels separately.
//!
//! Tick zero is the state immediately after construction. Tick N is the state
//! after N complete engine logic frames; the first-AI guard is intentionally not
//! skipped. Normalized rates use the synthetic session's engine-default speed,
//! reported in the metadata. UI frame rates and wall-clock time are not inputs.

use anyhow::{Context, Result, ensure};
use vera20k_core::{
    rules::{art_data::AnimTypeRuntimeConfig, ruleset::RuleSet},
    sim::{
        anim_class::{AnimId, AnimWorldCoord},
        components::AnimClassSpawnDescriptor,
        scenario_session::ScenarioDescriptor,
        world::{FrameEffects, Simulation, TickLane},
    },
    util::fixed_math::SIM_ZERO,
};

/// A hard ceiling, even if a caller supplies a larger per-request budget.
/// Each batch owns one small synthetic world and at most this many complete
/// engine logic frames, shared by all slots. No sleeps or unbounded replay.
pub const MAX_BUILDING_ANIMATION_TICKS: u32 = 4096;

/// Limits both input validation and the number of live engine animations.
pub const MAX_BUILDING_ANIMATION_SLOTS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildingAnimationMetadata {
    pub animation_type: String,
    pub start: i32,
    pub loop_start: i32,
    pub effective_end: i32,
    pub effective_loop_end: i32,
    pub loop_count: i32,
    /// Bound image frame count; the legacy engine field also holds Picture frames.
    pub raw_shp_frame_count: i32,
    /// ART Rate after its 900 / Rate conversion, before normalization.
    pub rate_logic_frames: u16,
    /// The actual delay selected by the engine constructor for this session.
    pub rate_reload: u16,
    pub normalized: bool,
    pub game_speed: i32,
    pub shadow: bool,
    pub reverse: bool,
    pub ping_pong: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildingAnimationSample {
    /// The actual native signed Start + current_frame. None only on completion.
    /// Out-of-range signed frames are retained here rather than clamped.
    pub frame: Option<i32>,
    /// A drawable bound-image index, or None on completion / an out-of-range native frame.
    pub drawable_frame: Option<usize>,
    pub requested_tick: u32,
    /// For a finite animation this stops at its completion tick, even if other
    /// slots keep the shared simulation running. Can be less than requested_tick.
    pub ticks_advanced: u32,
    pub binary_frame: u32,
    pub metadata: BuildingAnimationMetadata,
}

/// Convenient frame-only entry for the sprite sampler. Unknown/unbound types,
/// unsupported effects, cancellation and excessive ticks are errors, not a
/// silent fallback to frame zero. A valid but non-drawing frame returns None.
pub fn sample_frame(
    rules: &RuleSet,
    animation_type: &str,
    tick: u32,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<usize>> {
    Ok(sample_building_animation(
        rules,
        animation_type,
        tick,
        MAX_BUILDING_ANIMATION_TICKS,
        cancelled,
    )?
    .drawable_frame)
}

/// One shared simulation result. Slots retain input order, including duplicates.
/// Input order is also native Logic admission order, not just result ordering:
/// completing a slot can skip its next live neighbor for that engine frame.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildingAnimationBatch {
    pub samples: Vec<BuildingAnimationSample>,
    pub requested_tick: u32,
    /// Total engine frames, not the sum of per-slot work. Stops early only if
    /// every slot has completed; an empty batch advances zero frames.
    pub ticks_advanced: u32,
    pub binary_frame: u32,
}

/// Frame-only batch entry for a caller that already has a native-slot mapping.
/// Results have exactly the input length; an error rejects the entire batch.
/// Preserve the caller's native slot order: shared Logic visits can differ from
/// sampling each animation in isolation when an earlier slot completes.
pub fn sample_frames(
    rules: &RuleSet,
    animation_types: &[&str],
    tick: u32,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<Option<usize>>> {
    Ok(sample_building_animations(
        rules,
        animation_types,
        tick,
        MAX_BUILDING_ANIMATION_TICKS,
        cancelled,
    )?
    .samples
    .into_iter()
    .map(|sample| sample.drawable_frame)
    .collect())
}

/// Single-slot compatibility entry. Uses exactly the same shared-clock path as
/// a batch; it does not have a separate timing or loop implementation.
pub fn sample_building_animation(
    rules: &RuleSet,
    animation_type: &str,
    tick: u32,
    tick_budget: u32,
    cancelled: &dyn Fn() -> bool,
) -> Result<BuildingAnimationSample> {
    sample_building_animations(rules, &[animation_type], tick, tick_budget, cancelled)?
        .samples
        .pop()
        .context("single-slot animation sample missing")
}

struct SlotClock {
    id: AnimId,
    metadata: BuildingAnimationMetadata,
    completed_at: Option<(u32, u32)>,
}

fn validate_animation<'a>(
    rules: &'a RuleSet,
    animation_type: &str,
) -> Result<(&'a AnimTypeRuntimeConfig, i32)> {
    ensure!(
        !animation_type.is_empty() && animation_type.len() <= 256,
        "invalid building animation type ID"
    );
    let config = rules
        .art()
        .anim_runtime_config(animation_type)
        .with_context(|| format!("unknown building animation type {animation_type}"))?;
    ensure!(config.art_body_read, "animation ART body has not been read");
    let raw_shp_frame_count = config
        .raw_shp_frame_count
        .context("building animation has no bound SHP frame count")?;
    ensure!(raw_shp_frame_count > 0, "invalid animation SHP frame count");
    ensure!(
        rules.art().anim_presentation_only(animation_type),
        "building animation requires world effects or random timing"
    );
    ensure!(
        config.next.is_none()
            && config.trailer_anim.is_none()
            && config.expire_anim.is_none()
            && config.bounce_anim.is_none(),
        "building animation child/Next chains are not supported"
    );
    Ok((config, raw_shp_frame_count))
}

/// Replay up to 32 fresh standalone AnimClasses in one engine simulation.
/// Each uses the building-slot constructor's loop argument (1), draw flags
/// (0x1600), and delay (0). All are constructed at tick zero. No test-support
/// engine APIs, cloned Rules, renderer, GPU, or private engine fields are used.
/// Input order is the native Logic admission order. Native unregister compacts
/// that live vector without repairing its forward cursor, so a completing slot
/// can skip its successor for one frame. We intentionally do not compensate or
/// promise that a batch equals independently sampled clocks.
///
/// Only bound, deterministic, presentation-only types with no child/Next chains
/// are admitted. The engine's own classification rejects random-rate/delay,
/// damage, particles, terrain mutations and other world-dependent types. Chains
/// are rejected separately to bound allocations even for purely visual children.
/// A missing image binding is an error; this function never invents frame counts.
///
/// This is a fresh static-slot snapshot: it does not restore building history,
/// inherit the previous slot's stage, or simulate power/owner/health transitions.
/// The caller selects the type for each current health/power snapshot. Ordinary
/// engine rate, normalized rate, first-AI, reverse, ping-pong and loop behavior
/// run unchanged. No catch-up modulo or per-slot replay loop is used here.
///
/// Cancellation is checked before validation/construction of each slot, around
/// every complete engine frame, and before returning. One engine frame (at most
/// 32 admitted animations) itself is not interruptible. Excessive slot counts or
/// ticks reject the whole request before constructing a simulation.
pub fn sample_building_animations(
    rules: &RuleSet,
    animation_types: &[&str],
    tick: u32,
    tick_budget: u32,
    cancelled: &dyn Fn() -> bool,
) -> Result<BuildingAnimationBatch> {
    ensure!(!cancelled(), "building animation sampling cancelled");
    ensure!(
        animation_types.len() <= MAX_BUILDING_ANIMATION_SLOTS,
        "building animation slot count {} exceeds limit {MAX_BUILDING_ANIMATION_SLOTS}",
        animation_types.len()
    );
    ensure!(
        tick <= tick_budget && tick <= MAX_BUILDING_ANIMATION_TICKS,
        "building animation tick {tick} exceeds budget {}",
        tick_budget.min(MAX_BUILDING_ANIMATION_TICKS)
    );
    // Validate every slot before doing any construction or ticking. This is
    // bounded by MAX_BUILDING_ANIMATION_SLOTS, even for adversarial input.
    let mut configs = Vec::with_capacity(animation_types.len());
    for (slot, &animation_type) in animation_types.iter().enumerate() {
        ensure!(!cancelled(), "building animation sampling cancelled");
        configs.push(
            validate_animation(rules, animation_type)
                .with_context(|| format!("building animation slot {slot}"))?,
        );
    }
    if animation_types.is_empty() {
        ensure!(!cancelled(), "building animation sampling cancelled");
        return Ok(BuildingAnimationBatch {
            samples: Vec::new(),
            requested_tick: tick,
            ticks_advanced: 0,
            binary_frame: 0,
        });
    }

    let mut sim = Simulation::synthetic(
        0,
        &ScenarioDescriptor {
            map_width: 16,
            map_height: 16,
            ..Default::default()
        },
    );
    let mut slots = Vec::with_capacity(animation_types.len());
    for (&animation_type, &(config, raw_shp_frame_count)) in animation_types.iter().zip(&configs) {
        ensure!(!cancelled(), "building animation sampling cancelled");
        let type_name = sim.intern(&animation_type.to_ascii_uppercase());
        let mut descriptor = AnimClassSpawnDescriptor::new(type_name, 1, 1, SIM_ZERO, SIM_ZERO, 0);
        // Pinned building_art.rs:1850-1859, allocate_building_anim_slot.
        descriptor.loop_count = 1;
        descriptor.draw_flags = 0x1600;
        let id = sim
            .spawn_anim_at_world(
                rules,
                descriptor,
                AnimWorldCoord {
                    x: 256,
                    y: 256,
                    z: 0,
                },
            )
            .with_context(|| format!("construct offline building animation {animation_type}"))?;
        let initial = sim.anim(id).context("constructed animation disappeared")?;
        ensure!(
            initial.in_logic_vector(),
            "animation was not admitted to Logic"
        );
        let metadata = BuildingAnimationMetadata {
            animation_type: animation_type.to_ascii_uppercase(),
            start: config.start,
            loop_start: config.loop_start,
            effective_end: initial.effective_end(),
            effective_loop_end: initial.effective_loop_end(),
            loop_count: config.loop_count,
            raw_shp_frame_count,
            rate_logic_frames: config.rate_logic_frames,
            rate_reload: initial.runtime().rate_reload,
            normalized: config.normalized,
            game_speed: sim.session().game_options().game_speed,
            shadow: config.shadow,
            reverse: config.reverse,
            ping_pong: config.ping_pong,
        };
        slots.push(SlotClock {
            id,
            metadata,
            completed_at: None,
        });
    }
    let mut ticks_advanced = 0;
    while ticks_advanced < tick && slots.iter().any(|slot| slot.completed_at.is_none()) {
        ensure!(!cancelled(), "building animation sampling cancelled");
        let previous_frame = sim.session().binary_frame();
        // One shared production frame calls visit_anim in Logic order for all
        // admitted slots, handles deletion, and commits the clock exactly once.
        // Calling visit_anim separately would double-advance the animations.
        sim.advance_app_frame(
            &[],
            rules,
            16,
            TickLane::Ordinary,
            &mut FrameEffects::default(),
        )
        .context("advance offline building animations")?;
        ticks_advanced += 1;
        let binary_frame = sim.session().binary_frame();
        ensure!(
            binary_frame == previous_frame.wrapping_add(1),
            "offline animation frame did not commit"
        );
        for slot in &mut slots {
            if slot.completed_at.is_none() && sim.anim(slot.id).is_none_or(|anim| anim.completed())
            {
                slot.completed_at = Some((ticks_advanced, binary_frame));
            }
        }
        ensure!(!cancelled(), "building animation sampling cancelled");
    }
    let binary_frame = sim.session().binary_frame();
    let mut samples = Vec::with_capacity(slots.len());
    for slot in slots {
        ensure!(!cancelled(), "building animation sampling cancelled");
        let frame = sim
            .anim(slot.id)
            .filter(|anim| !anim.completed())
            // Matches the signed DrawIt calculation, including native wrapping.
            .map(|anim| {
                slot.metadata
                    .start
                    .wrapping_add(anim.runtime().current_frame)
            });
        let drawable_frame = frame
            .filter(|&frame| frame >= 0 && frame < slot.metadata.raw_shp_frame_count)
            .and_then(|frame| usize::try_from(frame).ok());
        let (slot_ticks, slot_binary_frame) =
            slot.completed_at.unwrap_or((ticks_advanced, binary_frame));
        samples.push(BuildingAnimationSample {
            frame,
            drawable_frame,
            requested_tick: tick,
            ticks_advanced: slot_ticks,
            binary_frame: slot_binary_frame,
            metadata: slot.metadata,
        });
    }
    ensure!(!cancelled(), "building animation sampling cancelled");
    Ok(BuildingAnimationBatch {
        samples,
        requested_tick: tick,
        ticks_advanced,
        binary_frame,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use vera20k_core::rules::{art_data::ArtRegistry, ini_parser::IniFile};

    fn rules(body: &str, frames: Option<i32>) -> RuleSet {
        fixture_rules(&[("CLOCK", body, frames)])
    }

    fn fixture_rules(entries: &[(&str, &str, Option<i32>)]) -> RuleSet {
        let mut names = String::new();
        let mut sections = String::new();
        for (index, &(name, body, _)) in entries.iter().enumerate() {
            names.push_str(&format!("{index}={name}\n"));
            sections.push_str(&format!("[{name}]\n{body}\n"));
        }
        let art_ini = IniFile::from_str(&sections);
        let mut rules = RuleSet::from_ini_with_fixed_art_for_test(
            &IniFile::from_str(&format!(
                "[General]\nDamageFireTypes=\n[Animations]\n{names}"
            )),
            &art_ini,
        )
        .unwrap();
        let mut art = ArtRegistry::from_ini(&art_ini);
        for &(name, _, frames) in entries {
            if let Some(frames) = frames {
                art.bind_anim_frame_count_for_test(name, frames);
            }
        }
        rules.install_art_fixture(art);
        rules
    }

    fn sample(rules: &RuleSet, tick: u32) -> BuildingAnimationSample {
        sample_building_animation(rules, "CLOCK", tick, MAX_BUILDING_ANIMATION_TICKS, &|| {
            false
        })
        .unwrap()
    }

    #[test]
    fn first_ai_is_not_skipped_and_zero_rate_stays_frozen() {
        let advancing = rules("Rate=900\nNormalized=no\nLoopCount=-1", Some(8));
        assert_eq!(sample(&advancing, 0).frame, Some(0));
        assert_eq!(sample(&advancing, 1).frame, Some(0));
        assert_eq!(sample(&advancing, 2).frame, Some(1));
        let frozen = rules("Rate=0\nNormalized=no\nStart=3\nLoopCount=-1", Some(16));
        let result = sample(&frozen, 100);
        assert_eq!(result.frame, Some(3));
        assert_eq!(result.metadata.rate_reload, 0);
        assert_eq!(result.binary_frame, 100);
    }

    #[test]
    fn explicit_end_does_not_replace_loader_default_loop_end() {
        let rules = rules("Rate=900\nNormalized=no\nEnd=4\nLoopCount=2", Some(12));
        let initial = sample(&rules, 0);
        assert_eq!(initial.metadata.effective_end, 4);
        assert_eq!(initial.metadata.effective_loop_end, 12);
        assert_eq!(sample(&rules, 12).frame, Some(11));
        assert_eq!(sample(&rules, 13).frame, Some(0));
        assert_eq!(sample(&rules, 16).frame, Some(3));
        let ended = sample(&rules, 80);
        assert_eq!(ended.frame, None);
        assert_eq!(ended.drawable_frame, None);
        assert_eq!(ended.ticks_advanced, 17);
    }

    #[test]
    fn nonzero_start_keeps_native_relative_stage_and_final_end_comparison() {
        let rules = rules(
            "Rate=900\nNormalized=no\nStart=3\nLoopStart=4\nLoopEnd=6\nEnd=8\nLoopCount=2",
            Some(16),
        );
        assert_eq!(sample(&rules, 0).frame, Some(3));
        assert_eq!(sample(&rules, 3).frame, Some(5));
        assert_eq!(sample(&rules, 4).frame, Some(4));
        // Pinned AI compares the final relative stage to End, not End-Start.
        // A convenient [Start, End) modulo would incorrectly drop these frames.
        assert_eq!(sample(&rules, 10).frame, Some(10));
        assert_eq!(sample(&rules, 11).frame, None);
    }

    #[test]
    fn shadow_uses_half_the_bound_shp_and_last_loop_boundary() {
        let rules = rules("Rate=900\nNormalized=no\nShadow=yes\nLoopCount=1", Some(12));
        let initial = sample(&rules, 0);
        assert_eq!(initial.metadata.effective_end, 6);
        assert_eq!(initial.metadata.effective_loop_end, 6);
        assert_eq!(
            sample_frame(&rules, "clock", 6, &|| false).unwrap(),
            Some(5)
        );
        assert_eq!(sample_frame(&rules, "CLOCK", 7, &|| false).unwrap(), None);
    }

    #[test]
    fn normalized_delay_comes_from_the_real_default_session() {
        let rules = rules("Rate=225\nNormalized=yes\nLoopCount=-1", Some(32));
        let initial = sample(&rules, 0);
        let options = vera20k_core::sim::game_options::GameOptions::default();
        assert_eq!(initial.metadata.game_speed, options.game_speed);
        assert_eq!(initial.metadata.rate_logic_frames, 4);
        assert_eq!(
            initial.metadata.rate_reload,
            options.normalized_anim_delay(4)
        );
        let delay = u32::from(initial.metadata.rate_reload);
        assert!(delay > 1);
        assert_eq!(sample(&rules, delay).frame, Some(0));
        assert_eq!(sample(&rules, delay + 1).frame, Some(1));
    }

    #[test]
    fn out_of_image_native_frames_are_not_clamped_or_mistaken_for_completion() {
        let rules = rules("Rate=900\nNormalized=no\nStart=10\nEnd=30", Some(4));
        let result = sample(&rules, 0);
        assert_eq!(result.frame, Some(10));
        assert_eq!(result.drawable_frame, None);
        assert_eq!(sample_frame(&rules, "CLOCK", 0, &|| false).unwrap(), None);
    }

    #[test]
    fn invalid_types_effects_and_chains_fail_instead_of_falling_back() {
        let bound = rules("Rate=900", Some(8));
        assert!(sample_frame(&bound, "MISSING", 0, &|| false).is_err());
        assert!(sample_frame(&bound, "", 0, &|| false).is_err());
        assert!(sample_frame(&rules("Rate=900", None), "CLOCK", 0, &|| false).is_err());
        assert!(sample_frame(&rules("Damage=1", Some(8)), "CLOCK", 0, &|| false).is_err());
        assert!(sample_frame(&rules("RandomRate=1,2", Some(8)), "CLOCK", 0, &|| false).is_err());
        // The Rules processor resolves this self-reference as a real AnimType.
        assert!(sample_frame(&rules("Next=CLOCK", Some(8)), "CLOCK", 0, &|| false).is_err());
    }

    #[test]
    fn tick_budget_and_cancellation_are_checked_before_and_during_replay() {
        let rules = rules("Rate=0\nLoopCount=-1", Some(8));
        assert!(sample_building_animation(&rules, "CLOCK", 2, 1, &|| false).is_err());
        assert!(
            sample_building_animation(
                &rules,
                "CLOCK",
                MAX_BUILDING_ANIMATION_TICKS + 1,
                u32::MAX,
                &|| false,
            )
            .is_err()
        );
        assert!(sample_frame(&rules, "CLOCK", 0, &|| true).is_err());
        let polls = Cell::new(0_u32);
        let error = sample_frame(&rules, "CLOCK", 100, &|| {
            polls.set(polls.get() + 1);
            polls.get() >= 7
        })
        .unwrap_err();
        assert!(error.to_string().contains("cancelled"));
        assert_eq!(polls.get(), 7);
    }

    #[test]
    fn mixed_slots_share_one_clock_and_match_independent_engine_samples() {
        let rules = fixture_rules(&[
            ("FAST", "Rate=900\nNormalized=no\nLoopCount=-1", Some(32)),
            ("SLOW", "Rate=225\nNormalized=yes\nLoopCount=-1", Some(32)),
            ("FROZEN", "Rate=0\nStart=3", Some(16)),
            (
                "FINITE",
                "Rate=900\nNormalized=no\nEnd=2\nLoopCount=1",
                Some(16),
            ),
        ]);
        let types = ["FAST", "FINITE", "SLOW", "FROZEN", "FAST"];
        let batch = sample_building_animations(&rules, &types, 20, 20, &|| false).unwrap();
        assert_eq!(batch.requested_tick, 20);
        assert_eq!(batch.ticks_advanced, 20, "not 20 ticks per slot");
        assert_eq!(batch.binary_frame, 20);
        assert_eq!(batch.samples.len(), types.len());
        for (&name, actual) in types.iter().zip(&batch.samples) {
            let expected = sample_building_animation(&rules, name, 20, 20, &|| false).unwrap();
            assert_eq!(*actual, expected, "independent timing changed for {name}");
        }
        assert_eq!(
            batch.samples[0], batch.samples[4],
            "duplicate types keep independent slots"
        );
        assert_eq!(batch.samples[1].frame, None);
        assert_eq!(batch.samples[1].ticks_advanced, 3);
        assert_eq!(batch.samples[3].frame, Some(3));
        assert_eq!(
            sample_frames(&rules, &types, 20, &|| false).unwrap(),
            batch
                .samples
                .iter()
                .map(|s| s.drawable_frame)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            sample_building_animations(&rules, &types, 20, 20, &|| false).unwrap(),
            batch,
            "each call must restart a fresh clock"
        );
    }

    #[test]
    fn batch_stops_only_after_all_finite_slots_complete() {
        let rules = fixture_rules(&[
            (
                "SHORT",
                "Rate=900\nNormalized=no\nEnd=2\nLoopCount=1",
                Some(16),
            ),
            (
                "LONG",
                "Rate=900\nNormalized=no\nEnd=4\nLoopCount=1",
                Some(16),
            ),
        ]);
        let types = ["SHORT", "LONG"];
        // Pinned sim_object_admission.rs:669-692: unregister compacts the
        // live Logic vector, but next_live_object's cursor still advances.
        // SHORT reaches its exclusive End on visit 3 and is destroyed by
        // anim_class/ai.rs:582-608. LONG shifts into its slot and misses that
        // visit. Its rate timer does not catch up (ai.rs:519-525), so its End
        // is reached on visit 6, not the isolated clock's visit 5.
        let trajectory = [
            (0, [Some(0), Some(0)]), // constructed, before first AI
            (1, [Some(0), Some(0)]), // first AI only clears its guard
            (2, [Some(1), Some(1)]),
            (3, [None, Some(1)]), // SHORT finishing visit; LONG skipped
            (4, [None, Some(2)]),
            (5, [None, Some(3)]), // LONG's last drawable frame
            (6, [None, None]),    // LONG finishing visit
            (7, [None, None]),    // no further world frames after completion
        ];
        for (tick, expected) in trajectory {
            let batch = sample_building_animations(&rules, &types, tick, tick, &|| false).unwrap();
            assert_eq!(
                batch.samples.iter().map(|s| s.frame).collect::<Vec<_>>(),
                expected,
                "native shared-slot trajectory at tick {tick}"
            );
            assert_eq!(
                batch
                    .samples
                    .iter()
                    .map(|s| s.drawable_frame)
                    .collect::<Vec<_>>(),
                expected.map(|frame| frame.map(|frame| frame as usize)),
                "drawable shared-slot trajectory at tick {tick}"
            );
            assert_eq!(batch.ticks_advanced, tick.min(6));
            assert_eq!(batch.binary_frame, tick.min(6));
            assert_eq!(batch.samples[0].ticks_advanced, tick.min(3));
            assert_eq!(batch.samples[0].binary_frame, tick.min(3));
            assert_eq!(batch.samples[1].ticks_advanced, tick.min(6));
            assert_eq!(batch.samples[1].binary_frame, tick.min(6));
        }
        let batch = sample_building_animations(&rules, &types, 100, 100, &|| false).unwrap();
        assert_eq!(batch.requested_tick, 100);
        assert_eq!(batch.ticks_advanced, 6);
        assert_eq!(batch.binary_frame, 6);
        assert_eq!(batch.samples[0].ticks_advanced, 3);
        assert_eq!(batch.samples[0].binary_frame, 3);
        assert_eq!(batch.samples[1].ticks_advanced, 6);
        assert_eq!(batch.samples[1].binary_frame, 6);
        assert!(batch.samples.iter().all(|s| s.frame.is_none()));

        // Reversing admission order lets LONG run before SHORT's destruction.
        // This distinguishes native live-vector behavior from an End off-by-one
        // and prevents a blanket +1 adjustment from satisfying the regression.
        let reversed_types = ["LONG", "SHORT"];
        let reversed = sample_frames(&rules, &reversed_types, 3, &|| false).unwrap();
        assert_eq!(reversed, [Some(2), None]);
        let reversed =
            sample_building_animations(&rules, &reversed_types, 100, 100, &|| false).unwrap();
        assert_eq!(reversed.ticks_advanced, 5);
        assert_eq!(reversed.binary_frame, 5);
        assert_eq!(reversed.samples[0].ticks_advanced, 5);
        assert_eq!(reversed.samples[1].ticks_advanced, 3);
        let isolated = sample_building_animation(&rules, "LONG", 100, 100, &|| false).unwrap();
        assert_eq!(isolated.ticks_advanced, 5);
        assert_eq!(isolated.binary_frame, 5);
        assert_eq!(isolated.frame, None);
    }

    #[test]
    fn thirty_two_slots_are_bounded_and_empty_input_needs_no_ticks() {
        let rules = rules("Rate=0\nStart=2\nLoopCount=-1", Some(8));
        let types = ["CLOCK"; MAX_BUILDING_ANIMATION_SLOTS];
        let batch = sample_building_animations(&rules, &types, 12, 12, &|| false).unwrap();
        assert_eq!(batch.samples.len(), MAX_BUILDING_ANIMATION_SLOTS);
        assert_eq!(batch.ticks_advanced, 12);
        assert_eq!(batch.binary_frame, 12);
        assert!(batch.samples.iter().all(|s| s.frame == Some(2)));
        let too_many = ["CLOCK"; MAX_BUILDING_ANIMATION_SLOTS + 1];
        assert!(sample_frames(&rules, &too_many, 0, &|| false).is_err());
        let empty = sample_building_animations(&rules, &[], 100, 100, &|| false).unwrap();
        assert!(empty.samples.is_empty());
        assert_eq!(empty.requested_tick, 100);
        assert_eq!(empty.ticks_advanced, 0);
        assert_eq!(empty.binary_frame, 0);
        assert!(sample_building_animations(&rules, &[], 2, 1, &|| false).is_err());
        assert!(sample_frames(&rules, &[], 0, &|| true).is_err());
    }

    #[test]
    fn invalid_slot_rejects_batch_and_cancellation_checks_slot_work() {
        let rules = rules("Rate=0\nLoopCount=-1", Some(8));
        let error = sample_frames(&rules, &["CLOCK", "MISSING"], 0, &|| false).unwrap_err();
        assert!(format!("{error:#}").contains("slot 1"));
        let types = ["CLOCK"; MAX_BUILDING_ANIMATION_SLOTS];
        let calls = Cell::new(0);
        let error = sample_frames(&rules, &types, 0, &|| {
            calls.set(calls.get() + 1);
            calls.get() == 5
        })
        .unwrap_err();
        assert!(error.to_string().contains("cancelled"));
        assert_eq!(
            calls.get(),
            5,
            "construction must not finish before checking cancellation"
        );
    }
}
