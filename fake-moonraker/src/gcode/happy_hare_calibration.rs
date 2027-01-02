//! Happy Hare's calibration commands (`extras/mmu/commands/mmu_calibration_commands.py`, `mmu_test_move.py`, `main` at
//! b7c0a35). The parameters stay text as written: Happy Hare reads them only after its refusals.

use super::*;

/// One calibration command with the line it came in, which parameter errors quote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MmuCalibration {
    pub line: String,
    pub kind: MmuCalibrationKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MmuCalibrationKind {
    TestMove { distance: Option<String>, speed: Option<String> },
    Gear { length: Option<String>, measured: Option<String>, reset: Option<String> },
    Encoder { length: Option<String> },
    Gate { length: Option<String>, all: Option<String>, gate: Option<String>, unit: Option<String> },
    Bowden { manual: Option<String>, collision: Option<String>, bowden_length: Option<String>, reset: Option<String> },
}

pub(super) fn parse(line: &str, name: &str, args: &[&str]) -> Option<Command> {
    let text = |name: &str| named_text(args, name);
    let kind = match name {
        "MMU_TEST_MOVE" => MmuCalibrationKind::TestMove { distance: text("MOVE"), speed: text("SPEED") },
        "MMU_CALIBRATE_GEAR" => {
            MmuCalibrationKind::Gear { length: text("LENGTH"), measured: text("MEASURED"), reset: text("RESET") }
        }
        "MMU_CALIBRATE_ENCODER" => MmuCalibrationKind::Encoder { length: text("LENGTH") },
        "MMU_CALIBRATE_GATE" => MmuCalibrationKind::Gate {
            length: text("LENGTH"),
            all: text("ALL"),
            gate: text("GATE"),
            unit: text("UNIT"),
        },
        "MMU_CALIBRATE_BOWDEN" => MmuCalibrationKind::Bowden {
            manual: text("MANUAL"),
            collision: text("COLLISION"),
            bowden_length: text("BOWDEN_LENGTH"),
            reset: text("RESET"),
        },
        _ => return None,
    };
    Some(Command::Mmu(MmuCommand::Calibration(MmuCalibration { line: line.to_owned(), kind })))
}
