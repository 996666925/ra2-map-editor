//! Read-only aircraft shadow placement using the pinned engine evaluator.
//!
//! These are static terrain queries, not runtime shadow admission: callers own
//! NoShadow/cloak/sinking gates and the provenance of locomotor/position inputs.
use crate::{map, sim, util};
use map::{cell_index::NativeCellIdentity, resolved_terrain::ResolvedTerrainGrid};
use vera20k_render::render::{aircraft_shadow as engine, foot_depth::DepthCell};

pub use engine::{AircraftShadowContext, AircraftShadowPose};

/// Evaluate the production Fly/Rocket ground anchor without a simulation World.
/// Missing cells retain the production fallback snapshot; no dummy is stamped.
pub fn static_aircraft_shadow(
    terrain: &ResolvedTerrainGrid,
    context: AircraftShadowContext,
) -> Option<AircraftShadowPose> {
    engine::pose(context, |coord| probe(terrain, coord))
}

/// Ground or bridge surface Z in world leptons for a real native cell.
/// `xy` is world leptons, with the same signed /256 conversion as aircraft pose.
/// Unlike shadow probing, missing cells do not offer the UI a fictitious floor.
pub fn static_aircraft_surface(
    terrain: &ResolvedTerrainGrid,
    xy: [i32; 2],
    on_bridge: bool,
) -> Option<i32> {
    let cell = probe(terrain, [(xy[0] / 256) as i16, (xy[1] / 256) as i16]);
    if cell.is_dummy {
        return None;
    }
    let floor =
        util::lepton::ground_height_leptons(cell.level as u8, cell.ramp, xy[0], xy[1]).ok()?;
    Some(if on_bridge { cell.deck_z(floor) } else { floor })
}

/// Frozen FootClass depth inputs for a Fly/Rocket Aircraft body or shadow.
/// The shadow uses its own temporary world Z, not the airborne body's Z.
#[derive(Clone, Copy, Debug)]
pub struct AircraftDepthContext {
    pub xyz: [i32; 3],
    pub on_bridge: bool,
    pub facing: u16,
}

pub use vera20k_render::render::foot_depth::{FootDepthCoefficients, FootDepthTerms};

/// Native world-Z terms for static Fly/Rocket Aircraft sprite composition.
/// This is separate from the mesh's private triangle depth. Aircraft never
/// take the ground Unit's special-refinery/factory adjustment or bridge split.
/// Fly/Rocket's locomotor Z adjustment is zero; a live Tunnel state is outside
/// this adapter. Call once for the body and again at the shadow's temporary Z.
///
/// The source supplies overlay presence/rock identity from the SAME published
/// map. The callback receives the resolved stored coordinate and whether this
/// is the shared dummy. `None` is no overlay, `Some(false)` is a present non-rock;
/// those are deliberately distinct in the native first-present probe order.
/// Dummy overlay identity can be obtained from `terrain.shared_cell_dummy()`.
/// No shared terrain/dummy state is written.
pub fn static_aircraft_depth_terms(
    terrain: &ResolvedTerrainGrid,
    context: AircraftDepthContext,
    coefficients: FootDepthCoefficients,
    mut overlay_rock: impl FnMut([i16; 2], bool) -> Option<bool>,
) -> FootDepthTerms {
    use vera20k_render::render::foot_depth::{FootDepthContext, foot_depth_terms};
    let [x, y, z] = context.xyz;
    foot_depth_terms(
        FootDepthContext {
            cell: [(x / 256) as i16, (y / 256) as i16],
            on_bridge: context.on_bridge,
            facing_u16: context.facing,
            world_z_leptons: z,
            locomotor_z: 0,
            bridge_set_base: terrain.concrete_bridge_set_base(),
            unit_special_adjustment: None,
        },
        coefficients,
        |coord| {
            let mut cell = probe(terrain, coord);
            cell.overlay_rock = overlay_rock(cell.coord, cell.is_dummy);
            cell
        },
    )
}

// Match client instances::foot_depth::depth_cell(terrain, None, None, coord).
// No overlay grid is supplied: real cells have no overlay result, whereas the
// dummy retains its overlay identity with the absent registry's false rock bit.
fn probe(terrain: &ResolvedTerrainGrid, coord: [i16; 2]) -> DepthCell {
    if let Some(index) = terrain.native_fixed_cell_index(coord[0], coord[1]) {
        let cell = &terrain.cells()[index];
        DepthCell {
            coord: [cell.rx as i16, cell.ry as i16],
            level: cell.level as i8,
            fixed_deck_z: sim::movement::ground_pose::corrected_deck_z(
                terrain,
                NativeCellIdentity::Real(index),
            ),
            ramp: cell.slope_type,
            flags: cell.bridge_facts.raw_flags,
            iso_tile_index: cell.final_tile_index,
            low_bridge: cell.land_type == crate::rules::terrain_rules::LandType::Tunnel.as_index()
                && terrain.tube_at_cell(cell.rx, cell.ry).is_some(),
            overlay_rock: None,
            tmp_height: terrain.native_tmp_draw_height(cell.final_tile_index, cell.final_sub_tile),
            is_dummy: false,
        }
    } else {
        let dummy = terrain.shared_cell_dummy();
        let snapshot = dummy.snapshot();
        DepthCell {
            coord,
            level: snapshot.level,
            ramp: snapshot.slope_type,
            flags: snapshot.bridge_flags_0x1180,
            overlay_rock: dummy.overlay_fields().0.map(|_| false),
            tmp_height: terrain.native_tmp_draw_height(0xffff, 0),
            is_dummy: true,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::locomotor_type::LocomotorKind;
    use map::{bridge_facts::BridgeCellFacts, resolved_terrain::ResolvedTerrainCell};

    // No test-support feature or runtime World needed; build real terrain cells.
    fn flat(rx: u16, ry: u16) -> ResolvedTerrainCell {
        ResolvedTerrainCell {
            legacy_ice_byte: 0,
            rx,
            ry,
            source_tile_index: 0,
            source_sub_tile: 0,
            final_tile_index: 0,
            final_sub_tile: 0,
            is_wood_bridge_repair_tile: false,
            level: 0,
            filled_clear: false,
            tileset_index: Some(0),
            land_type: 0,
            slope_type: 0,
            template_height: 0,
            render_offset_x: 0,
            render_offset_y: 0,
            speed_costs: Default::default(),
            height_in_pixels: 0,
            variant: 0,
            accepts_smudge: false,
            allows_tiberium: false,
            has_ramp: false,
            canonical_ramp: None,
            ground_walk_blocked: false,
            terrain_object_blocks: false,
            terrain_object_occupation: None,
            terrain_object_minimap_color: None,
            overlay_blocks: false,
            overlay_zone_type: None,
            outside_playfield: false,
            zone_type: 0,
            base_ground_walk_blocked: false,
            base_build_blocked: false,
            base_land_type: 0,
            base_speed_costs: Default::default(),
            has_bridge_deck: false,
            bridge_walkable: false,
            bridge_transition: false,
            bridge_deck_level: 0,
            bridge_layer: None,
            bridge_facts: BridgeCellFacts::default(),
            tube_index: None,
            radar_left: [0; 3],
            radar_right: [0; 3],
            has_damaged_data: false,
        }
    }

    fn grid(edit: impl Fn(&mut ResolvedTerrainCell)) -> ResolvedTerrainGrid {
        let cells = (0..4)
            .flat_map(|y| (0..4).map(move |x| flat(x, y)))
            .map(|mut cell| {
                edit(&mut cell);
                cell
            })
            .collect();
        ResolvedTerrainGrid::from_cells(4, 4, cells)
    }

    fn context(kind: LocomotorKind, on_bridge: bool) -> AircraftShadowContext {
        AircraftShadowContext {
            xyz: [384, 384, 1800],
            on_bridge,
            locomotor: kind,
            is_dropship: false,
            primary_facing: 0x2000,
            secondary_facing: 0x9000,
        }
    }

    fn assert_pose(actual: Option<AircraftShadowPose>, expected: Option<AircraftShadowPose>) {
        match (actual, expected) {
            (Some(a), Some(b)) => {
                assert_eq!(a.anchor.map(f32::to_bits), b.anchor.map(f32::to_bits));
                assert_eq!(
                    (a.world_z, a.facing, a.slope),
                    (b.world_z, b.facing, b.slope)
                );
            }
            (None, None) => {}
            other => panic!("pose mismatch: {other:?}"),
        }
    }

    // Reference inputs are authored independently, never obtained through probe.
    fn expected_cell(
        coord: [i16; 2],
        level: i8,
        ramp: u8,
        flags: u32,
        deck: Option<i32>,
    ) -> DepthCell {
        DepthCell {
            coord,
            level,
            ramp,
            flags,
            fixed_deck_z: deck,
            iso_tile_index: 0,
            tmp_height: 30,
            ..Default::default()
        }
    }

    #[test]
    fn flat_and_sloped_terrain_match_engine_and_surface() {
        for (level, ramp) in [(0, 0), (3, 1), (2, 7)] {
            let terrain = grid(|cell| {
                cell.level = level;
                cell.slope_type = ramp;
            });
            for kind in [LocomotorKind::Fly, LocomotorKind::Rocket] {
                assert_pose(
                    static_aircraft_shadow(&terrain, context(kind, false)),
                    engine::pose(context(kind, false), |coord| {
                        expected_cell(coord, level as i8, ramp, 0, None)
                    }),
                );
            }
            let floor = util::lepton::ground_height_leptons(level, ramp, 384, 384).unwrap();
            assert_eq!(
                static_aircraft_surface(&terrain, [384, 384], false),
                Some(floor)
            );
            assert_eq!(
                static_aircraft_surface(&terrain, [384, 384], true),
                Some(floor + util::lepton::BRIDGE_DECK_HEIGHT_LEPTONS)
            );
            let mut dropship = context(LocomotorKind::Fly, false);
            dropship.is_dropship = true;
            assert_eq!(static_aircraft_shadow(&terrain, dropship).unwrap().slope, 0);
        }
    }

    #[test]
    fn retained_high_bridge_deck_is_independent_of_floor() {
        let terrain = grid(|cell| {
            cell.level = 2;
            cell.slope_type = 1;
            cell.bridge_facts.raw_flags = 0x180;
            cell.bridge_facts.fixed_deck_level = Some(9);
        });
        let deck = 9 * util::lepton::GROUND_LEVEL_HEIGHT_LEPTONS;
        for kind in [LocomotorKind::Fly, LocomotorKind::Rocket] {
            for on_bridge in [false, true] {
                assert_pose(
                    static_aircraft_shadow(&terrain, context(kind, on_bridge)),
                    engine::pose(context(kind, on_bridge), |coord| {
                        expected_cell(coord, 2, 1, 0x180, Some(deck))
                    }),
                );
            }
        }
        assert_eq!(
            static_aircraft_surface(&terrain, [384, 384], true),
            Some(deck)
        );
        assert_eq!(probe(&terrain, [1, 1]).fixed_deck_z, Some(deck));
    }

    #[test]
    fn bridge_neighbor_and_stored_coordinates_drive_anchor() {
        for flags in [0x100, 0x900] {
            for neighbor_present in [false, true] {
                let neighbor = if flags & 0x800 != 0 { [1, 0] } else { [0, 1] };
                let terrain = grid(|cell| {
                    if [cell.rx, cell.ry] == [1, 1]
                        || neighbor_present && [cell.rx as i16, cell.ry as i16] == neighbor
                    {
                        cell.bridge_facts.raw_flags = flags;
                    }
                });
                for kind in [LocomotorKind::Fly, LocomotorKind::Rocket] {
                    assert_pose(
                        static_aircraft_shadow(&terrain, context(kind, false)),
                        engine::pose(context(kind, false), |coord| {
                            assert!(coord == [1, 1] || coord == neighbor);
                            let f = if coord == [1, 1] || neighbor_present {
                                flags
                            } else {
                                0
                            };
                            expected_cell(coord, 0, 0, f, None)
                        }),
                    );
                }
            }
        }
        let terrain = grid(|cell| {
            if [cell.rx, cell.ry] == [1, 1] {
                cell.rx = 2;
                cell.ry = 2;
                cell.bridge_facts.raw_flags = 0x900;
            } else if [cell.rx, cell.ry] == [2, 1] {
                cell.bridge_facts.raw_flags = 0x900;
            }
        });
        assert_eq!(probe(&terrain, [1, 1]).coord, [2, 2]);
        assert_pose(
            static_aircraft_shadow(&terrain, context(LocomotorKind::Fly, false)),
            engine::pose(context(LocomotorKind::Fly, false), |coord| match coord {
                [1, 1] => expected_cell([2, 2], 0, 0, 0x900, None),
                [2, 1] => expected_cell([2, 1], 0, 0, 0x900, None),
                _ => panic!("neighbor must follow the stored coordinate: {coord:?}"),
            }),
        );
    }

    #[test]
    fn unsupported_locomotor_has_no_aircraft_anchor() {
        let terrain = grid(|_| {});
        assert!(static_aircraft_shadow(&terrain, context(LocomotorKind::Drive, false)).is_none());
    }

    #[test]
    fn missing_surface_is_none_but_shadow_preserves_dummy_without_writing_it() {
        let terrain = grid(|_| {});
        let dummy = terrain.shared_cell_dummy();
        dummy.stamp_coord(123, -7);
        // Public production setters; do not require the engine test-support feature.
        dummy.set_level(3);
        dummy.write_raw_flags(0x100);
        dummy.set_overlay_fields(Some(9), 7);
        let before = dummy.snapshot();
        assert_eq!(before.slope_type, 0);
        let overlay_before = dummy.overlay_fields();
        let mut input = context(LocomotorKind::Fly, false);
        input.xyz = [100 * 256, 100 * 256, 1800];
        assert!(terrain.native_fixed_cell_index(100, 100).is_none());
        assert_eq!(
            static_aircraft_surface(&terrain, [input.xyz[0], input.xyz[1]], false),
            None
        );
        let expected = engine::pose(input, |coord| DepthCell {
            coord,
            level: 3,
            ramp: 0,
            flags: 0x100,
            overlay_rock: Some(false),
            tmp_height: 30,
            is_dummy: true,
            ..Default::default()
        });
        let mut input = context(LocomotorKind::Fly, false);
        input.xyz = [100 * 256, 100 * 256, 1800];
        assert_pose(static_aircraft_shadow(&terrain, input), expected);
        assert_eq!(probe(&terrain, [100, 100]).overlay_rock, Some(false));
        assert_eq!(dummy.snapshot(), before);
        assert_eq!(dummy.overlay_fields(), overlay_before);
    }

    #[test]
    fn aircraft_depth_retains_raw_slopes_height_and_native_terms() {
        use vera20k_render::render::foot_depth::{FootDepthContext, foot_depth_terms};
        for slope in [0, 1, 4, 16, 17, 20] {
            let terrain = grid(|cell| cell.slope_type = slope);
            for z in [0, 104, 416, 928] {
                for facing in [0, 0x2000, 0x9000, u16::MAX] {
                    let actual = static_aircraft_depth_terms(
                        &terrain,
                        AircraftDepthContext {
                            xyz: [384, 384, z],
                            on_bridge: false,
                            facing,
                        },
                        FootDepthCoefficients::default(),
                        |_, _| None,
                    );
                    let expected = foot_depth_terms(
                        FootDepthContext {
                            cell: [1, 1],
                            facing_u16: facing,
                            world_z_leptons: z,
                            bridge_set_base: terrain.concrete_bridge_set_base(),
                            ..Default::default()
                        },
                        FootDepthCoefficients::default(),
                        |coord| expected_cell(coord, 0, slope, 0, None),
                    );
                    assert_eq!(actual, expected, "slope={slope}, z={z}, facing={facing}");
                }
            }
        }
    }

    #[test]
    fn aircraft_depth_distinguishes_absent_overlay_from_first_present_nonrock() {
        let terrain = grid(|cell| cell.slope_type = 1);
        let context = AircraftDepthContext {
            xyz: [384, 384, 416],
            on_bridge: false,
            facing: 0,
        };
        let eval = |south| {
            static_aircraft_depth_terms(
                &terrain,
                context,
                FootDepthCoefficients::default(),
                |coord, dummy| {
                    assert!(!dummy);
                    match coord {
                        [1, 2] => south,
                        [2, 1] => Some(true),
                        _ => None,
                    }
                },
            )
        };
        let rock = eval(None);
        let blocked_by_nonrock = eval(Some(false));
        assert_eq!(rock.additional_z - blocked_by_nonrock.additional_z, 3);
        assert_eq!(rock.maximum_fudge, blocked_by_nonrock.maximum_fudge);
        assert_eq!(rock.z_adjust - blocked_by_nonrock.z_adjust, 3);
    }

    #[test]
    fn aircraft_depth_uses_stored_coordinate_and_does_not_stamp_dummy() {
        let terrain = grid(|cell| {
            if [cell.rx, cell.ry] == [1, 1] {
                cell.rx = 2;
                cell.ry = 2;
            }
        });
        let mut calls = Vec::new();
        static_aircraft_depth_terms(
            &terrain,
            AircraftDepthContext {
                xyz: [384, 384, 0],
                on_bridge: false,
                facing: 0,
            },
            FootDepthCoefficients::default(),
            |coord, dummy| {
                calls.push((coord, dummy));
                None
            },
        );
        assert!(calls.contains(&([2, 2], false)));
        assert!(!calls.contains(&([1, 1], false)));
        let dummy = terrain.shared_cell_dummy();
        dummy.stamp_coord(123, -7);
        dummy.set_level(3);
        dummy.write_raw_flags(0x100);
        dummy.set_overlay_fields(Some(9), 7);
        let before = dummy.snapshot();
        let overlay_before = dummy.overlay_fields();
        let mut dummy_seen = false;
        static_aircraft_depth_terms(
            &terrain,
            AircraftDepthContext {
                xyz: [100 * 256, 100 * 256, 416],
                on_bridge: true,
                facing: 0,
            },
            FootDepthCoefficients::default(),
            |coord, is_dummy| {
                assert!(is_dummy);
                assert_ne!(coord, [123, -7]);
                dummy_seen = true;
                Some(false)
            },
        );
        assert!(dummy_seen);
        assert_eq!(dummy.snapshot(), before);
        assert_eq!(dummy.overlay_fields(), overlay_before);
    }
}
