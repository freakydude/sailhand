//! The gears that push filament and have a rotation distance: Klipper's extruders, Happy Hare's gates, AFC's lanes.
//! They are measured the same way; what differs is the command that turns them and whether the value can be saved.

use crate::sources::PrinterStatus;
use crate::sources::afc;
use crate::sources::happy_hare::commands as mmu;
use crate::sources::klipper::commands::{self as klipper, ROTATION_DISTANCE, parameter_value};
use crate::sources::klipper::{ExtruderConfig, LaneDrive, Setup};

/// Happy Hare takes `LENGTH=` only above 50 mm (`mmu_calibration_commands.py` L81).
const MIN_GATE_LENGTH_MM: f64 = 51.0;
/// Shorter runs measure too coarsely to correct anything (assumed).
const MIN_LENGTH_MM: f64 = 10.0;
/// Longer runs only cost filament (assumed), where the printer sets no limit.
const MAX_LENGTH_MM: f64 = 500.0;
/// Klipper compares `max_extrude_only_distance` with the difference of two positions (`extruder.py` l.217), which can
/// come out a rounding error above the length asked for.
const LIMIT_MARGIN_MM: f64 = 0.01;
/// Slowly, so that a hot extruder does not slip: Klipper's guide uses F60 (`docs/Rotation_Distance.md` l.63-70).
const HOT_SPEED_MM_S: f64 = 1.0;
/// A gear that pushes filament into the open meets no resistance (assumed).
const FREE_SPEED_MM_S: f64 = 5.0;

/// A gear with what its source knows about it.
#[derive(Clone, Debug, PartialEq)]
pub enum Gear {
    Extruder(ExtruderConfig),
    /// A gate of Happy Hare with its saved rotation distance; `None` while it is not calibrated.
    Gate {
        gate: usize,
        used: Option<f64>,
    },
    /// A lane of AFC with a drive stepper of its own.
    Lane(LaneDrive),
}

/// Every gear of the printer with the target it is chosen by. Gates that share one value have one gear per unit.
pub fn gears(setup: &Setup, status: &PrinterStatus) -> Vec<(String, Gear)> {
    let extruders = setup.extruders.iter().map(|extruder| (extruder.name.clone(), Gear::Extruder(extruder.clone())));
    let units = status
        .happy_hare()
        .filter(|_| setup.knows_command(mmu::CALIBRATE_GEAR))
        .map_or_default(|mmu| mmu.calibration.as_slice());
    let gates = units.iter().flat_map(|unit| {
        let own = if unit.gear_per_gate { unit.num_gates } else { unit.num_gates.min(1) };
        (unit.first_gate..unit.first_gate + own)
            .map(|gate| (gate.to_string(), Gear::Gate { gate, used: unit.gear_of(gate) }))
    });
    let lanes = setup.lane_drives.iter().map(|drive| (drive.lane.clone(), Gear::Lane(drive.clone())));
    extruders.chain(gates).chain(lanes).collect()
}

/// How a gear is turned now.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Turn {
    /// `G1 E` through the hot nozzle.
    Toolhead,
    /// `FORCE_MOVE`, which checks neither temperature nor length (`force_move.py` l.108-117); `cold` for an extruder
    /// below its minimum temperature.
    Force {
        stepper: String,
        cold: bool,
    },
    /// Klipper refuses `G1 E` below `min_extrude_temp`, and there is no `FORCE_MOVE`.
    TooCold,
    TestMove,
    /// AFC's own move, at AFC's own speed (`AFC.py` L1198-1202).
    LaneMove,
}

impl Turn {
    pub(super) fn of(gear: &Gear, setup: &Setup, status: &PrinterStatus) -> Self {
        match gear {
            Gear::Extruder(_) if status.extruder.can_extrude => Self::Toolhead,
            Gear::Extruder(extruder) if setup.force_move => Self::Force { stepper: extruder.name.clone(), cold: true },
            Gear::Extruder(_) => Self::TooCold,
            Gear::Gate { .. } => Self::TestMove,
            Gear::Lane(drive) if setup.force_move => Self::Force { stepper: drive.section.clone(), cold: false },
            Gear::Lane(_) => Self::LaneMove,
        }
    }

    pub(super) fn asks_first(&self) -> bool {
        matches!(self, Self::Force { cold: true, .. })
    }

    /// The speed offered first; `None` where the command takes none.
    pub(super) fn first_speed(&self) -> Option<f64> {
        match self {
            Self::Toolhead | Self::TooCold => Some(HOT_SPEED_MM_S),
            Self::Force { .. } | Self::TestMove => Some(FREE_SPEED_MM_S),
            Self::LaneMove => None,
        }
    }

    /// The shortest and the longest measurement.
    pub(super) fn length_range(&self, gear: &Gear, status: &PrinterStatus) -> (f64, f64) {
        match (self, gear) {
            (Self::Toolhead | Self::TooCold, Gear::Extruder(extruder)) => {
                // Klipper checks the length after the flow factor (`gcode_move.py` l.143).
                let flow = status.motion.extrude_factor;
                let limit = extruder.max_extrude_only_mm;
                (MIN_LENGTH_MM, if flow > 1.0 { limit / flow - LIMIT_MARGIN_MM } else { limit }.floor())
            }
            (Self::TestMove, _) => (MIN_GATE_LENGTH_MM, MAX_LENGTH_MM),
            _ => (MIN_LENGTH_MM, MAX_LENGTH_MM),
        }
    }

    /// Turns the gear by `length`. Klipper reports the value in use only as an answer, so the script asks it first;
    /// Happy Hare's is in its status.
    pub(super) fn script(&self, gear: &Gear, length: f64, speed: f64) -> String {
        let name = match gear {
            Gear::Extruder(extruder) => parameter_value(&extruder.name),
            // The stepper of a lane registers with the last word of its section (`extruder.py` l.35-37).
            Gear::Lane(drive) => parameter_value(&drive.lane),
            // GRIP keeps the filament held for the measurement (`mmu_test_move.py` L46).
            Gear::Gate { .. } => return format!("{} MOVE={length:.0} SPEED={speed:.0} GRIP=1", mmu::TEST_MOVE),
        };
        let turn = match self {
            Self::Force { stepper, .. } => klipper::force_move(stepper, length, speed),
            Self::LaneMove => format!("{} LANE={name} DISTANCE={length:.0}", afc::LANE_MOVE),
            Self::Toolhead | Self::TooCold | Self::TestMove => {
                let limit = match gear {
                    Gear::Extruder(extruder) => extruder.max_extrude_only_mm - LIMIT_MARGIN_MM,
                    _ => length,
                };
                klipper::extrude_and_wait(length.min(limit), speed)
            }
        };
        format!("{ROTATION_DISTANCE} EXTRUDER={name}\n{turn}")
    }
}
