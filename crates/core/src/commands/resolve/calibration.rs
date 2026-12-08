//! Levelling, Z height and the commands within a calibration mode.

use crate::commands::{Command, CommandError};
use crate::sources::PrinterStatus;
use crate::sources::klipper::{CalibrationMode, CentreOf, Leveling, Setup, ZReference, centre_target, moves};

pub(super) fn level(setup: &Setup) -> Result<Vec<Command>, CommandError> {
    match setup.leveling {
        Some(Leveling::QuadGantry) => Ok(vec![Command::QuadGantryLevel]),
        Some(Leveling::ZTilt) => Ok(vec![Command::ZTiltAdjust]),
        None => Err(CommandError::NoLeveling),
    }
}

/// The babystep goes where the Z zero comes from, the same value the paper test sets.
pub(super) fn apply_z_offset(setup: &Setup) -> Vec<Command> {
    vec![match setup.z_reference() {
        Some(ZReference::Probe | ZReference::Eddy) => Command::ApplyZOffsetToProbe,
        Some(ZReference::Endstop) | None => Command::ApplyZOffsetToEndstop,
    }]
}

pub(super) fn calibrate_z(setup: &Setup) -> Result<Vec<Command>, CommandError> {
    match (setup.z_reference(), &setup.eddy_probe) {
        (Some(ZReference::Endstop), _) => Ok(vec![Command::ZEndstopCalibrate]),
        (Some(ZReference::Probe), _) => Ok(vec![Command::ProbeCalibrate]),
        // An Eddy probe has no `PROBE_CALIBRATE` (`probe_eddy_current.py` l.1056, `can_set_z_offset=False`; `probe.py`
        // l.56-60): its own command measures the Z heights.
        (Some(ZReference::Eddy), Some(chip)) => Ok(vec![Command::EddyCalibrate { chip: chip.clone() }]),
        _ => Err(CommandError::NoZCalibration),
    }
}

/// A command within a waiting mode is dropped unless Klipper is waiting there, since it knows the command only then.
pub(super) fn within_mode(command: Command, mode: Option<&CalibrationMode>) -> Vec<Command> {
    let waiting = match command {
        Command::TestZ { .. } => matches!(mode, Some(CalibrationMode::ManualProbe { .. })),
        Command::ScrewAdjusted => matches!(mode, Some(CalibrationMode::BedScrews { .. })),
        _ => mode.is_some(),
    };
    if waiting { vec![command] } else { Vec::new() }
}

pub(super) fn eddy_drive_current(setup: &Setup) -> Result<Vec<Command>, CommandError> {
    let chip = setup.eddy_probe.clone().ok_or(CommandError::NoEddyProbe)?;
    Ok(vec![Command::EddyDriveCurrent { chip }])
}

pub(super) fn move_to_bed_centre(
    setup: &Setup,
    status: &PrinterStatus,
    over: CentreOf,
) -> Result<Vec<Command>, CommandError> {
    // Only the sensor needs the Eddy probe's offset; the nozzle goes over the centre on any printer.
    let offset = match over {
        CentreOf::Nozzle => [0.0; 2],
        CentreOf::Sensor => status.calibration.eddy.as_ref().ok_or(CommandError::NoEddyProbe)?.offset,
    };
    let centre = centre_target(&status.motion, offset).ok_or(CommandError::NoAxisRange)?;
    let limits = moves::move_limits(setup, &status.motion);
    Ok(vec![Command::Move { planned: moves::move_xy(&status.motion, centre, &limits) }])
}
