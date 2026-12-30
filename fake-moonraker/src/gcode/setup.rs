//! Commands of the setup helpers (extruder rotation distance, resonances, hardware check) and the parameter checks of
//! Klipper's `gcode.py` (`GCodeCommand.get*`, read at f7e0207, cited as "gc l.<n>").

use super::*;

/// Parses `name` if it belongs to this group; the parameters stay text (see [`SetupCommand`]).
pub(super) fn parse(line: &str, name: &str, args: &[&str]) -> Option<Command> {
    let text = |key: &str| named_text(args, key);
    let line = line.to_owned();
    let command = match name {
        "SET_EXTRUDER_ROTATION_DISTANCE" => {
            SetupCommand::ExtruderRotationDistance { line, extruder: text("EXTRUDER"), distance: text("DISTANCE") }
        }
        "FORCE_MOVE" => force_move(line),
        "ACCELEROMETER_QUERY" => SetupCommand::AccelerometerQuery { chip: text("CHIP") },
        "MEASURE_AXES_NOISE" => SetupCommand::MeasureAxesNoise { line, measurement_time: text("MEAS_TIME") },
        "SHAPER_CALIBRATE" => SetupCommand::ShaperCalibrate {
            line,
            axis: text("AXIS"),
            chips: text("CHIPS"),
            max_smoothing: text("MAX_SMOOTHING"),
            name: text("NAME"),
        },
        "STEPPER_BUZZ" => SetupCommand::StepperBuzz { line, stepper: text("STEPPER") },
        "QUERY_ENDSTOPS" | "M119" => SetupCommand::QueryEndstops,
        "QUERY_PROBE" => SetupCommand::QueryProbe,
        "PROBE_ACCURACY" => SetupCommand::ProbeAccuracy { line, samples: text("SAMPLES") },
        "PROBE" => SetupCommand::Probe,
        "GET_POSITION" => SetupCommand::GetPosition,
        "BLTOUCH_DEBUG" => SetupCommand::BltouchDebug { command: text("COMMAND") },
        "BLTOUCH_STORE" => SetupCommand::BltouchStore { mode: text("MODE") },
        "BED_TILT_CALIBRATE" => SetupCommand::BedTiltCalibrate,
        "ENDSTOP_PHASE_CALIBRATE" => SetupCommand::EndstopPhaseCalibrate { stepper: text("STEPPER") },
        "LOAD_CELL_TARE" => SetupCommand::LoadCellTare { load_cell: text("LOAD_CELL") },
        "LOAD_CELL_CALIBRATE" => SetupCommand::LoadCellCalibrate { load_cell: text("LOAD_CELL") },
        "LOAD_CELL_READ" => SetupCommand::LoadCellRead { load_cell: text("LOAD_CELL") },
        "LOAD_CELL_DIAGNOSTIC" => SetupCommand::LoadCellDiagnostic { load_cell: text("LOAD_CELL") },
        "LOAD_CELL_TEST_TAP" => SetupCommand::LoadCellTestTap { line, taps: text("TAPS"), timeout: text("TIMEOUT") },
        "TARE" => SetupCommand::GuidedTare,
        "CALIBRATE" => SetupCommand::GuidedCalibrate { line, grams: text("GRAMS") },
        _ => return None,
    };
    Some(Command::Setup(command))
}

/// The stepper is a full section name, which has a space for `AFC_stepper <lane>` and is quoted then: Klipper reads
/// the parameters of such a command shell-like (`gcode.py` l.266-281).
fn force_move(line: String) -> SetupCommand {
    let parameters = super::respond::parameters(line.split_once(char::is_whitespace).map_or("", |(_, rest)| rest));
    let text = |key: &str| parameters.iter().find(|(name, _)| name == key).map(|(_, value)| value.clone());
    let (stepper, distance, velocity, accel) = (text("STEPPER"), text("DISTANCE"), text("VELOCITY"), text("ACCEL"));
    SetupCommand::ForceMove { line, stepper, distance, velocity, accel }
}

/// The limit of a parameter (`minval`, `above` of `GCodeCommand.get_float`).
#[derive(Debug, Clone, Copy)]
pub enum Bound {
    None,
    Min(f64),
    Above(f64),
}

/// `get_float` (gc l.76-96): the errors quote the whole line; numbers print like Python (`0.0`, `0.05`).
pub fn float_param(line: &str, name: &str, text: &str, bound: Bound) -> Result<f64, CommandError> {
    let value =
        text.parse::<f64>().map_err(|_| CommandError::new(format!("Error on '{line}': unable to parse {text}")))?;
    match bound {
        Bound::Min(min) if value < min => {
            Err(CommandError::new(format!("Error on '{line}': {name} must have minimum of {min:?}")))
        }
        Bound::Above(above) if value <= above => {
            Err(CommandError::new(format!("Error on '{line}': {name} must be above {above:?}")))
        }
        _ => Ok(value),
    }
}

/// `get_int` with `minval` (gc l.76-84, 99).
pub fn int_param(line: &str, name: &str, text: &str, min: i64) -> Result<i64, CommandError> {
    let value =
        text.parse::<i64>().map_err(|_| CommandError::new(format!("Error on '{line}': unable to parse {text}")))?;
    if value < min {
        return Err(CommandError::new(format!("Error on '{line}': {name} must have minimum of {min}")));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::assert_matches;

    fn parsed(line: &str) -> Command {
        parse_line(line).unwrap()
    }

    #[test]
    fn the_commands_keep_their_parameters_as_text() {
        assert_eq!(
            parsed("SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE=-21.5"),
            Command::Setup(SetupCommand::ExtruderRotationDistance {
                line: "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE=-21.5".to_owned(),
                extruder: Some("extruder".to_owned()),
                distance: Some("-21.5".to_owned()),
            })
        );
        assert_eq!(parsed("M119"), Command::Setup(SetupCommand::QueryEndstops));
        assert_eq!(parsed("query_probe"), Command::Setup(SetupCommand::QueryProbe));
        assert_matches!(
            parsed("SHAPER_CALIBRATE AXIS=Y NAME=a1"),
            Command::Setup(SetupCommand::ShaperCalibrate { axis: Some(axis), name: Some(_), chips: None, .. }) if axis == "Y"
        );
    }

    #[test]
    fn numbers_are_checked_like_gcode_py() {
        assert_eq!(float_param("L", "X", "2.5", Bound::None).unwrap(), 2.5);
        assert_eq!(
            float_param("L", "MEAS_TIME", "0", Bound::Above(0.0)).unwrap_err().message(),
            "Error on 'L': MEAS_TIME must be above 0.0"
        );
        assert_eq!(
            float_param("L", "MAX_SMOOTHING", "0.01", Bound::Min(0.05)).unwrap_err().message(),
            "Error on 'L': MAX_SMOOTHING must have minimum of 0.05"
        );
        assert_eq!(
            float_param("L", "X", "abc", Bound::None).unwrap_err().message(),
            "Error on 'L': unable to parse abc"
        );
        assert_eq!(
            int_param("L", "SAMPLES", "0", 1).unwrap_err().message(),
            "Error on 'L': SAMPLES must have minimum of 1"
        );
    }
}
