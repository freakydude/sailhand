//! Steps of Actions › Setup that no other scene shows as they wait for a click: Home of the bed mesh, the paper test
//! before and while it runs, Level, the screw steps, Save config locked and pending, Apply offset outside a print and
//! the axis twist while its probe runs. Each only where the printer has the helper.

use crate::session::Session;
use sailhand::Actions;
use sailhand_core::Command;
use sailhand_core::sources::klipper::TestZ;
use slint::ComponentHandle;
use std::time::Duration;

pub(super) fn setup_steps(session: &mut Session) -> Result<(), String> {
    let klipper = session.presenter.snapshot().sources.klipper;
    if klipper.calibration.bed_mesh {
        session.open_setup("bed_mesh/home/");
        session.capture("setup-bed-home")?;
    }
    if klipper.z_reference().is_some() && klipper.eddy_probe.is_none() {
        session.open_setup("z_height/paper_test/");
        session.capture("setup-paper-test")?;
        session.service.send(Command::CalibrateZ);
        session.wait_until("manual probe", |snapshot| snapshot.status.calibration.mode.is_some())?;
        session.pump(Duration::from_millis(300));
        session.capture("setup-paper-test-running")?;
        session.service.send(Command::AbortCalibration);
        session.wait_until("manual probe left", |snapshot| snapshot.status.calibration.mode.is_none())?;
        session.open_setup("z_height/apply_offset/");
        session.capture("setup-apply-offset")?;
        if klipper.probe_beside_endstop() {
            both_paper_tests(session)?;
        }
    }
    if klipper.leveling.is_some() {
        session.open_setup("leveling/level/");
        session.capture("setup-level")?;
    }
    if klipper.calibration.screws_tilt {
        session.open_setup("leveling/measure_screws/");
        session.capture("setup-measure-screws")?;
    }
    if klipper.calibration.bed_screws {
        session.open_setup("leveling/adjust_screws/");
        session.capture("setup-adjust-screws")?;
    }
    if !klipper.calibration.axis_twist.is_empty() {
        axis_twist(session)?;
    }
    if klipper.calibration.bed_mesh {
        save_config(session)?;
    }
    Ok(())
}

/// A probe beside a Z endstop: each paper test, started by its button, leaves only its own value for `SAVE_CONFIG`.
fn both_paper_tests(session: &mut Session) -> Result<(), String> {
    let tests = [
        ("z_height/paper_test/", "stepper_z", "position_endstop", "setup-paper-test-endstop"),
        ("z_height/probe_paper_test/", "bltouch", "z_offset", "setup-paper-test-probe"),
    ];
    for (step, section, option, picture) in tests {
        session.open_setup(step);
        session.window.global::<Actions>().invoke_setup_action("paper_test".into());
        session.wait_until("manual probe", |snapshot| snapshot.status.calibration.mode.is_some())?;
        session.service.send(Command::TestZ { step: TestZ::By(-0.2) });
        session.service.send(Command::AcceptCalibration);
        session.wait_until("paper test accepted", |snapshot| {
            snapshot.status.calibration.mode.is_none() && snapshot.status.save_config_pending
        })?;
        session.pump(Duration::from_millis(500));
        let pending = session.presenter.snapshot().status.calibration.pending;
        let found: Vec<(&str, &str)> = pending
            .iter()
            .flat_map(|waiting| {
                waiting.options.iter().flatten().map(|(option, _)| (waiting.section.as_str(), option.as_str()))
            })
            .collect();
        if found != [(section, option)] {
            return Err(format!("{step} left {found:?} instead of {section} {option}"));
        }
        session.capture(picture)?;
        if section == "stepper_z" {
            session.open_setup("z_height/first_layer/");
            session.capture("setup-first-layer-unsaved")?;
        }
        session.service.send(Command::SaveConfig);
        session.wait_until("saved", |snapshot| !snapshot.status.save_config_pending)?;
        session.service.send(Command::Home { x: true, y: true, z: true });
        session.wait_until("homed", |snapshot| snapshot.status.motion.homed.all())?;
    }
    Ok(())
}

/// The step with its prerequisites, then the first twist probe waits for its paper test; aborted afterwards.
fn axis_twist(session: &mut Session) -> Result<(), String> {
    session.open_setup("bed_mesh/axis_twist/");
    session.capture("setup-axis-twist-step")?;
    session.window.global::<Actions>().invoke_setup_action("twist_x".into());
    session.wait_until("twist probe", |snapshot| snapshot.status.calibration.mode.is_some())?;
    session.pump(Duration::from_millis(300));
    session.capture("setup-axis-twist-running")?;
    session.service.send(Command::AbortCalibration);
    session.wait_until("twist probe left", |snapshot| snapshot.status.calibration.mode.is_none())
}

/// Nothing is waiting (locked), then a measured mesh waits for `SAVE_CONFIG`, which is sent to leave none behind.
fn save_config(session: &mut Session) -> Result<(), String> {
    // Scenes before this one (the extruder's rotation distance) may have left a value waiting.
    if session.presenter.snapshot().status.save_config_pending {
        session.service.send(Command::SaveConfig);
    }
    session.wait_until("nothing pending", |snapshot| !snapshot.status.save_config_pending)?;
    session.open_setup("bed_mesh/save_config/");
    session.capture("setup-save-config-locked")?;
    session.service.send(Command::CalibrateBedMesh);
    session.wait_until("pending save", |snapshot| snapshot.status.save_config_pending)?;
    session.pump(Duration::from_millis(300));
    session.capture("setup-save-config-pending")?;
    session.service.send(Command::SaveConfig);
    session.wait_until("saved", |snapshot| !snapshot.status.save_config_pending)
}
