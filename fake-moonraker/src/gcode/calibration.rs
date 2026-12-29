//! Calibration and bed mesh commands.

use super::*;

/// Parses `name` if it belongs to this group.
pub(super) fn parse(name: &str, args: &[&str]) -> Result<Option<Command>, CommandError> {
    let command: Result<Command, CommandError> = match name {
        "PROBE_CALIBRATE" => Ok(Command::Calibration(CalibrationCommand::ProbeCalibrate)),
        "Z_ENDSTOP_CALIBRATE" => Ok(Command::Calibration(CalibrationCommand::ZEndstopCalibrate)),
        "Z_OFFSET_APPLY_ENDSTOP" => Ok(Command::Calibration(CalibrationCommand::ZOffsetApplyEndstop)),
        // The mux commands take the probe by `CHIP` (pe l.112; ldc l.43-74); the tap step takes `TAP` (pe l.340).
        "LDC_CALIBRATE_DRIVE_CURRENT" => {
            Ok(Command::Calibration(CalibrationCommand::EddyDriveCurrent { chip: required_text(args, "CHIP")? }))
        }
        "PROBE_EDDY_CURRENT_CALIBRATE" => {
            // `MANUAL_METHOD` picks the paper test (`manual`, the default) or a probe method (mp l.215).
            Ok(Command::Calibration(CalibrationCommand::EddyCalibrate {
                chip: required_text(args, "CHIP")?,
                method: named_text(args, "MANUAL_METHOD"),
            }))
        }
        "PROBE_EDDY_CURRENT_TAP_CALIBRATE" => {
            let step = named_text(args, "TAP").map_or(Ok(TapStep::Guess), |step| TapStep::parse(&step));
            step.map(|step| Command::Calibration(CalibrationCommand::EddyTap(step)))
        }
        // `METHOD=tap` (any case) picks the Eddy probe's `tap_z_offset`; the probe itself ignores `METHOD` (pe l.321).
        "Z_OFFSET_APPLY_PROBE" => Ok(Command::Calibration(CalibrationCommand::ZOffsetApplyProbe {
            tap: named_text(args, "METHOD").is_some_and(|method| method.eq_ignore_ascii_case("tap")),
        })),
        "TEMPERATURE_PROBE_NEXT" => Ok(Command::Calibration(CalibrationCommand::DriftNext)),
        "TEMPERATURE_PROBE_COMPLETE" => Ok(Command::Calibration(CalibrationCommand::DriftComplete)),
        "MANUAL_PROBE" => Ok(Command::Calibration(CalibrationCommand::ManualProbe)),
        "TESTZ" => Ok(Command::Calibration(CalibrationCommand::TestZ(TestZ::parse(&required_text(args, "Z")?)?))),
        "ACCEPT" => Ok(Command::Calibration(CalibrationCommand::Accept)),
        "ADJUSTED" => Ok(Command::Calibration(CalibrationCommand::Adjusted)),
        "ABORT" => Ok(Command::Calibration(CalibrationCommand::Abort)),
        "BED_SCREWS_ADJUST" => Ok(Command::Calibration(CalibrationCommand::BedScrewsAdjust)),
        "AXIS_TWIST_COMPENSATION_CALIBRATE" => axis_twist_calibrate(args).map(Command::Calibration),
        "SCREWS_TILT_CALCULATE" => Ok(Command::Calibration(CalibrationCommand::ScrewsTiltCalculate)),
        "BED_MESH_CALIBRATE" | "_BED_MESH_CALIBRATE" => bed_mesh_calibrate(args).map(Command::Calibration),
        // Klipper takes the first of `LOAD`, `SAVE` and `REMOVE` (`bed_mesh.py`).
        "BED_MESH_PROFILE" => Ok(bed_mesh_profile(args).map_or(Command::Ignored, Command::Calibration)),
        "BED_MESH_CLEAR" => Ok(Command::Calibration(CalibrationCommand::BedMeshClear)),
        _ => return Ok(None),
    };
    command.map(Some)
}

/// `TEMPERATURE_PROBE_CALIBRATE`: the checks come in Klipper's order, so the arguments stay text until then
/// (tp l.334-366); its errors quote the whole line.
pub(super) fn parse_with_line(line: &str, name: &str, args: &[&str]) -> Result<Option<Command>, CommandError> {
    if name != "TEMPERATURE_PROBE_CALIBRATE" {
        return Ok(None);
    }
    Ok(Some(Command::Calibration(CalibrationCommand::DriftCalibrate {
        line: line.to_owned(),
        probe: named_text(args, "PROBE"),
        target: named_text(args, "TARGET"),
        step: named_text(args, "STEP"),
    })))
}

/// `PROBE_COUNT=<x>,<y>` for rectangular beds, `ROUND_PROBE_COUNT` for round ones (`bed_mesh.py` `update_config`).
fn bed_mesh_calibrate(args: &[&str]) -> Result<CalibrationCommand, CommandError> {
    let probe_count = named_text(args, "PROBE_COUNT").map(|text| parse_count_pair(&text)).transpose()?;
    Ok(CalibrationCommand::BedMeshCalibrate {
        profile: named_text(args, "PROFILE"),
        probe_count,
        round_probe_count: named_index(args, "ROUND_PROBE_COUNT")?,
        adaptive: named_index(args, "ADAPTIVE")?.is_some_and(|adaptive| adaptive != 0),
    })
}

/// `AXIS` is case-sensitive and defaults to `X` (`axis_twist_compensation.py` l.161-162).
fn axis_twist_calibrate(args: &[&str]) -> Result<CalibrationCommand, CommandError> {
    let sample_count = match named_text(args, "SAMPLE_COUNT") {
        None => crate::axis_twist::DEFAULT_SAMPLE_COUNT,
        Some(text) => text.trim().parse().map_err(|_| {
            // gcode.py l.76
            CommandError::new(format!(
                "Error on 'AXIS_TWIST_COMPENSATION_CALIBRATE': unable to parse SAMPLE_COUNT={text}"
            ))
        })?,
    };
    Ok(CalibrationCommand::AxisTwistCalibrate {
        axis: named_text(args, "AXIS").unwrap_or_else(|| "X".to_owned()),
        sample_count,
    })
}

/// `30,40` or a single `30` for both axes (`parse_gcmd_pair`).
fn parse_count_pair(text: &str) -> Result<(usize, usize), CommandError> {
    let count = |part: &str| {
        part.trim().parse::<usize>().map_err(|_| CommandError::new(format!("Unable to parse PROBE_COUNT '{text}'")))
    };
    match text.split_once(',') {
        Some((x, y)) => Ok((count(x)?, count(y)?)),
        None => count(text).map(|both| (both, both)),
    }
}

fn bed_mesh_profile(args: &[&str]) -> Option<CalibrationCommand> {
    if let Some(profile) = named_text(args, "LOAD") {
        return Some(CalibrationCommand::BedMeshLoad { profile });
    }
    if let Some(profile) = named_text(args, "SAVE") {
        return Some(CalibrationCommand::BedMeshSave { profile });
    }
    named_text(args, "REMOVE").map(|profile| CalibrationCommand::BedMeshRemove { profile })
}
