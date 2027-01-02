use super::{Cell, LandType, ObjectCategory, Obstacle, Options, Profile, Reason, SpeedType, Unit};
use vera20k_core::{
    map::resolved_terrain::zone_class,
    rules::{
        locomotor_type::{LocomotorKind, MovementZone},
        object_type::ObjectType,
    },
    sim::pathfinding::passability::is_passable_for_zone,
};

#[derive(Clone, Copy)]
pub(super) struct Mover {
    zone: MovementZone,
    speed: SpeedType,
    infantry: bool,
    crusher: bool,
    land_only: Option<LandType>,
}

impl Mover {
    pub(super) fn from_object(obj: &ObjectType) -> Option<(Unit, Self)> {
        if !matches!(
            obj.category,
            ObjectCategory::Infantry | ObjectCategory::Vehicle
        ) || obj.is_train
            || obj.speed <= 0
            || !matches!(
                obj.locomotor,
                LocomotorKind::Drive
                    | LocomotorKind::Hover
                    | LocomotorKind::Walk
                    | LocomotorKind::Ship
            )
            || matches!(
                obj.movement_zone,
                MovementZone::Fly | MovementZone::Subterranean | MovementZone::Invalid
            )
        {
            return None;
        }
        let profile = match obj.speed_type {
            SpeedType::Foot => Profile::Infantry,
            SpeedType::Track => Profile::Track,
            SpeedType::Wheel => Profile::Wheel,
            SpeedType::Float | SpeedType::FloatBeach => Profile::Naval,
            SpeedType::Hover | SpeedType::Amphibious => Profile::Amphibious,
            SpeedType::Winged | SpeedType::Invalid => return None,
        };
        let unit = Unit {
            id: obj.id.clone(),
            profile,
        };
        let mover = Self {
            zone: obj.movement_zone,
            speed: obj.speed_type,
            infantry: obj.category == ObjectCategory::Infantry,
            crusher: obj.crusher || obj.omni_crusher,
            land_only: obj.movement_restricted_to,
        };
        Some((unit, mover))
    }

    pub(super) fn select<'a>(
        units: &'a [(Unit, Self)],
        options: &Options,
    ) -> (Option<&'a Unit>, Option<Self>) {
        if let Some(id) = &options.unit {
            return units
                .iter()
                .find(|(u, _)| u.id.eq_ignore_ascii_case(id))
                .map_or((None, None), |(u, m)| (Some(u), Some(*m)));
        }
        let (preferred, speed, zone) = match options.profile {
            Profile::Infantry => ("E1", SpeedType::Foot, MovementZone::Infantry),
            Profile::Track => ("MTNK", SpeedType::Track, MovementZone::Crusher),
            Profile::Wheel => ("FV", SpeedType::Wheel, MovementZone::Normal),
            Profile::Naval => ("DEST", SpeedType::Float, MovementZone::Water),
            Profile::Amphibious => ("LCRF", SpeedType::Hover, MovementZone::Amphibious),
        };
        if let Some((u, m)) = units
            .iter()
            .filter(|(u, _)| u.profile == options.profile)
            .min_by_key(|(u, _)| !u.id.eq_ignore_ascii_case(preferred))
        {
            return (Some(u), Some(*m));
        }
        (
            None,
            Some(Self {
                zone,
                speed,
                infantry: options.profile == Profile::Infantry,
                crusher: options.profile == Profile::Track,
                land_only: None,
            }),
        )
    }

    pub(super) fn obstacle(self, objects: &[(Obstacle, String)]) -> Option<(Reason, &str)> {
        // Multiple objects can occupy a cell. A later decoration cannot
        // open a wall, and the union of two trees may occupy every subcell.
        let mut occupied = 0;
        let mut uncertain = None;
        for (obstacle, name) in objects {
            let reason = match *obstacle {
                Obstacle::Fixed(reason) => reason,
                Obstacle::Tree(bits) => {
                    occupied |= bits;
                    if self.infantry && occupied != 7 {
                        continue;
                    }
                    Reason::Tree
                }
                Obstacle::Crushable => {
                    if self.crusher && is_passable_for_zone(zone_class::CRUSHABLE, self.zone) {
                        continue;
                    }
                    Reason::Overlay
                }
            };
            let hit = (reason, name.as_str());
            if !matches!(reason, Reason::Unknown | Reason::Conditional) {
                return Some(hit);
            }
            uncertain = Some(hit);
        }
        uncertain
    }

    // MovementRestrictedTo applies to vehicles. Its tunnel subtile test
    // and wooden bridge entry-height exception need extra entry state.
    fn restriction(self, cell: &Cell) -> Option<Reason> {
        let required = self.land_only?;
        if self.infantry {
            return None;
        }
        match cell.land {
            None | Some(LandType::Tunnel) => Some(Reason::Unknown),
            Some(land) if land == required => None,
            _ if cell.deck.is_some() => Some(Reason::Unknown),
            _ => Some(Reason::Terrain),
        }
    }

    pub(super) fn deck(self, cell: &Cell) -> Reason {
        if self.zone.can_use_bridges() {
            self.restriction(cell).unwrap_or(Reason::Open)
        } else {
            Reason::Bridge
        }
    }

    pub(super) fn ground(self, cell: &Cell) -> Reason {
        let Some(land) = cell.land else {
            return Reason::Unknown;
        };
        let bit = 1 << self.speed as u8;
        if cell.speeds.known & bit == 0 {
            return Reason::Unknown;
        }
        if let Some(reason) = self.restriction(cell) {
            return reason;
        }
        if is_passable_for_zone(cell.zone, self.zone) && cell.speeds.positive & bit != 0 {
            return Reason::Open;
        }
        match land {
            LandType::Water => Reason::Water,
            LandType::Wall => Reason::Wall,
            _ if matches!(self.zone, MovementZone::Water | MovementZone::WaterBeach) => {
                Reason::Land
            }
            _ => Reason::Terrain,
        }
    }
}

#[test]
fn restricted_vehicles_use_ground_rules_and_defer_special_cases() {
    let mut mover = Mover::select(&[], &Options::default()).1.unwrap();
    mover.land_only = Some(LandType::Railroad);
    let mut cell = Cell {
        at: [1, 1],
        level: 0,
        slope: 0,
        transition: false,
        deck: None,
        outside: false,
        land: Some(LandType::Clear),
        zone: zone_class::GROUND,
        speeds: super::Speeds {
            known: u8::MAX,
            positive: u8::MAX,
        },
    };
    assert_eq!(mover.ground(&cell), Reason::Terrain);
    cell.deck = Some(4);
    assert_eq!(mover.deck(&cell), Reason::Unknown);
    cell.deck = None;
    cell.land = Some(LandType::Railroad);
    assert_eq!(mover.ground(&cell), Reason::Open);
    cell.land = Some(LandType::Tunnel);
    assert_eq!(mover.ground(&cell), Reason::Unknown);
    mover.infantry = true;
    assert_eq!(mover.ground(&cell), Reason::Open);
}
