//! AFC's calibration (`extras/AFC_functions.py` at 790e74d): `CALIBRATE_AFC`, the commands of its prompts and the test
//! hook `FAKE_AFC_CALIBRATION_FAIL` (not in AFC), which makes the next `CALIBRATE_AFC` fail.

use super::*;

/// `CALIBRATE_AFC` with the line it came in, which parameter errors quote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfcCalibrationRequest {
    pub line: String,
    pub lane: Option<String>,
    pub unit: Option<String>,
    pub bowden: Option<String>,
    pub td1: Option<String>,
    pub distance: Option<String>,
}

pub(super) fn parse(line: &str, name: &str, args: &[&str]) -> Option<Command> {
    let text = |name: &str| named_text(args, name);
    let command = match name {
        "CALIBRATE_AFC" => AfcCommand::Calibrate(AfcCalibrationRequest {
            line: line.to_owned(),
            lane: text("LANE"),
            unit: text("UNIT"),
            bowden: text("BOWDEN"),
            td1: text("TD1"),
            distance: text("DISTANCE"),
        }),
        "AFC_HAPPY_P" => AfcCommand::HappyPrinting { step: quoted_value(line, "STEP=") },
        // The "Yes" of the completion prompt opens AFC's unit menu, which the fake does not simulate.
        "AFC_CALIBRATION" => AfcCommand::CalibrationMenu,
        "FAKE_AFC_CALIBRATION_FAIL" => AfcCommand::FakeCalibrationFail,
        _ => return None,
    };
    Some(Command::Afc(command))
}

/// `KEY='a b'` keeps its spaces (Klipper splits like a shell).
fn quoted_value(line: &str, key: &str) -> Option<String> {
    let start = line.to_ascii_uppercase().find(key)? + key.len();
    let rest = &line[start..];
    let value = match rest.strip_prefix(['\'', '"']) {
        Some(quoted) => quoted.split(['\'', '"']).next(),
        None => rest.split_whitespace().next(),
    };
    value.map(str::to_owned)
}
