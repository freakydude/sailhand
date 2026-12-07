//! Motion, positioning, speed and extrusion settings.

use super::*;

/// Parses `name` if it belongs to this group.
pub(super) fn parse(name: &str, args: &[&str]) -> Result<Option<Command>, CommandError> {
    let command: Result<Command, CommandError> = match name {
        "G28" => Ok(Command::Home(parse_axes(args))),
        "G4" => Ok(Command::Dwell(std::time::Duration::from_millis(
            letter_value(args, 'P')?.unwrap_or(0.0).max(0.0) as u64
        ))),
        "M84" | "M18" => Ok(Command::DisableSteppers),
        "G90" => Ok(Command::AbsolutePositioning),
        "G91" => Ok(Command::RelativePositioning),
        "G0" | "G1" => Ok(Command::Move(parse_move(args)?)),
        "SAVE_GCODE_STATE" => Ok(Command::SaveGcodeState(state_name(args))),
        "RESTORE_GCODE_STATE" => Ok(Command::RestoreGcodeState(state_name(args))),
        "SET_GCODE_OFFSET" => {
            Ok(Command::SetGcodeOffset { z: named_value(args, "Z")?, z_adjust: named_value(args, "Z_ADJUST")? })
        }
        "M82" => Ok(Command::AbsoluteExtrusion),
        "M83" => Ok(Command::RelativeExtrusion),
        "M220" => Ok(Command::SetSpeedFactor(letter_value(args, 'S')?.unwrap_or(100.0) / 100.0)),
        "M221" => Ok(Command::SetExtrudeFactor(letter_value(args, 'S')?.unwrap_or(100.0) / 100.0)),
        "SET_PRESSURE_ADVANCE" => Ok(Command::SetPressureAdvance {
            advance: named_value(args, "ADVANCE")?,
            smooth_time: named_value(args, "SMOOTH_TIME")?,
        }),
        "SET_VELOCITY_LIMIT" => Ok(Command::SetVelocityLimit(VelocityLimit {
            velocity: named_value(args, "VELOCITY")?,
            accel: named_value(args, "ACCEL")?,
            square_corner_velocity: named_value(args, "SQUARE_CORNER_VELOCITY")?,
            minimum_cruise_ratio: named_value(args, "MINIMUM_CRUISE_RATIO")?,
        })),
        "SET_RETRACTION" => Ok(Command::SetRetraction(RetractionChange {
            retract_length: named_value(args, "RETRACT_LENGTH")?,
            retract_speed: named_value(args, "RETRACT_SPEED")?,
            unretract_extra_length: named_value(args, "UNRETRACT_EXTRA_LENGTH")?,
            unretract_speed: named_value(args, "UNRETRACT_SPEED")?,
        })),
        "QUAD_GANTRY_LEVEL" => Ok(Command::QuadGantryLevel),
        _ => return Ok(None),
    };
    command.map(Some)
}

fn parse_move(args: &[&str]) -> Result<Move, CommandError> {
    Ok(Move {
        x: letter_value(args, 'X')?,
        y: letter_value(args, 'Y')?,
        z: letter_value(args, 'Z')?,
        e: letter_value(args, 'E')?,
    })
}

fn parse_axes(args: &[&str]) -> Vec<Axis> {
    args.iter()
        .filter_map(|arg| match arg.to_ascii_uppercase().as_str() {
            "X" => Some(Axis::X),
            "Y" => Some(Axis::Y),
            "Z" => Some(Axis::Z),
            _ => None,
        })
        .collect()
}

fn state_name(args: &[&str]) -> String {
    named_text(args, "NAME").unwrap_or_else(|| "default".to_owned())
}

/// The steppers `SET_STEPPER_ENABLE` knows (a mux command with the key `STEPPER`, stepper_enable.py l.85-89): the
/// CoreXY with a quad gantry; assumed for every profile.
pub(crate) const STEPPERS: [&str; 6] =
    ["stepper_x", "stepper_y", "stepper_z", "stepper_z1", "stepper_z2", "stepper_z3"];

/// `SET_STEPPER_ENABLE` and `SET_KINEMATIC_POSITION`, whose errors quote the whole line (gcode.py l.65-90).
pub(super) fn parse_with_line(line: &str, name: &str, args: &[&str]) -> Result<Option<Command>, CommandError> {
    match name {
        "SET_STEPPER_ENABLE" => set_stepper_enable(line, args).map(Some),
        "SET_KINEMATIC_POSITION" => set_kinematic_position(line, args).map(Some),
        _ => Ok(None),
    }
}

/// The fake keeps no motor state, so a valid line is accepted and does nothing (assumption: Klipper's clearing of
/// the homed state when a motor is switched off is not simulated).
fn set_stepper_enable(line: &str, args: &[&str]) -> Result<Command, CommandError> {
    let stepper =
        named_text(args, "STEPPER").ok_or_else(|| CommandError::new(format!("Error on '{line}': missing STEPPER")))?;
    if !STEPPERS.contains(&stepper.as_str()) {
        // gcode.py l.317-335
        let options: Vec<String> = STEPPERS.iter().map(|name| format!("'{name}'")).collect();
        let guess = STEPPERS.iter().find(|name| !stepper.is_empty() && name.contains(stepper.as_str()));
        let hint =
            guess.map_or_else(|| format!(". Options: {}", options.join(", ")), |g| format!(". Did you mean '{g}'?"));
        return Err(CommandError::new(format!("The value '{stepper}' is not valid for STEPPER{hint}")));
    }
    if let Some(enable) = named_text(args, "ENABLE") {
        enable.parse::<i64>().map_err(|_| CommandError::new(format!("Error on '{line}': unable to parse {enable}")))?;
    }
    Ok(Command::Ignored)
}

/// `cmd_SET_KINEMATIC_POSITION` (force_move.py l.117-135): `SET_HOMED` defaults to `xyz`, `CLEAR_HOMED` (or its alias
/// `CLEAR`) to nothing.
fn set_kinematic_position(line: &str, args: &[&str]) -> Result<Command, CommandError> {
    let float = |name: &str| {
        named_text(args, name)
            .map(|text| {
                text.parse::<f64>().map_err(|_| CommandError::new(format!("Error on '{line}': unable to parse {text}")))
            })
            .transpose()
    };
    let axes = |text: String| {
        let text = text.to_ascii_lowercase();
        [Axis::X, Axis::Y, Axis::Z].into_iter().filter(|axis| text.contains(axis.letter())).collect()
    };
    Ok(Command::SetKinematicPosition {
        x: float("X")?,
        y: float("Y")?,
        z: float("Z")?,
        set_homed: axes(named_text(args, "SET_HOMED").unwrap_or_else(|| "xyz".to_owned())),
        clear_homed: axes(named_text(args, "CLEAR_HOMED").or_else(|| named_text(args, "CLEAR")).unwrap_or_default()),
    })
}
