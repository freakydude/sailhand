//! Z height in Routines › Setup while a print runs: the babystep of the first layer, then taken into the config
//! (allowed in a print, like Klipper allows it); with an Eddy probe set up for tap also into `tap_z_offset`.

use crate::session::Session;
use sailhand_core::Command;
use sailhand_core::domain::setup::offers_tap_offset;
use sailhand_core::sources::klipper::PrintState;
use std::time::Duration;

/// The babystep the scene dials in, in mm: two clicks of the default step.
const BABYSTEP_MM: f64 = -0.05;

pub(super) fn z_height(session: &mut Session) -> Result<(), String> {
    session.service.send(Command::StartPrint { filename: "benchy.gcode".into() });
    session.wait_until("print running", |snapshot| snapshot.status.job.state == PrintState::Printing)?;
    session.open_setup("z_height/first_layer/");
    session.service.send(Command::AdjustZOffset { delta: BABYSTEP_MM });
    session.wait_until("babystep", |snapshot| (snapshot.status.motion.homing_origin[2] - BABYSTEP_MM).abs() < 1e-6)?;
    session.pump(Duration::from_millis(300));
    session.capture("setup-z-first-layer")?;

    session.open_setup("z_height/apply_offset/");
    session.service.send(Command::ApplyZOffset);
    session.wait_until("offset applied", |snapshot| snapshot.status.save_config_pending)?;
    session.pump(Duration::from_millis(300));
    session.capture("setup-z-apply")?;
    let snapshot = session.presenter.snapshot();
    if offers_tap_offset(&snapshot.sources.klipper, &snapshot.status) {
        session.service.send(Command::ApplyZOffsetToTap);
        session.wait_until("tap offset applied", |snapshot| {
            snapshot
                .status
                .calibration
                .pending
                .iter()
                .flat_map(|pending| pending.options.iter().flatten())
                .any(|(option, _)| option == sailhand_core::domain::setup::TAP_Z_OFFSET)
        })?;
        session.pump(Duration::from_millis(300));
        session.capture("setup-z-apply-tap")?;
    }

    session.service.send(Command::CancelPrint);
    session.wait_until("print cancelled", |snapshot| snapshot.status.job.state == PrintState::Cancelled)?;
    session.service.send(Command::ResetZOffset);
    session.service.send(Command::SaveConfig);
    session.wait_until("saved", |snapshot| !snapshot.status.save_config_pending)?;
    Ok(())
}
