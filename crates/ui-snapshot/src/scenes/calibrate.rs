//! The Setup tab of the Routines page: the helpers for Z height, leveling and the bed mesh, the Eddy probe, and the
//! dialogs they open.

use crate::session::Session;
use sailhand::{Actions, MeshDialogs, MeshMeasureDialog, Navigation, RoutinesTab};
use sailhand_core::sources::klipper::{CalibrationMode, EddyTap, TestZ};
use sailhand_core::{Command, Snapshot};
use slint::ComponentHandle;
use std::time::Duration;

/// The Motion entry of the navigation over the full height, second of six (800x480, no fitting).
const NAV_MOVE: (f32, f32) = (38.0, 121.0);

/// Measures what the printer can measure, then shows each waiting mode in its dialog and leaves it; at the end the
/// changes are saved, so the scenes after it start without pending ones.
pub(super) fn calibrate(session: &mut Session) -> Result<(), String> {
    let offered = session.presenter.snapshot().sources.klipper.calibration;
    if offered.bed_mesh {
        session.open_setup("bed_mesh/measure_mesh/");
        session.service.send(Command::CalibrateBedMesh);
        session.wait_until("bed mesh", |snapshot| {
            snapshot.status.calibration.bed_mesh.as_ref().is_some_and(|mesh| !mesh.active.is_empty())
        })?;
        session.pump(Duration::from_millis(300));
        session.capture("setup-bed-mesh")?;
        // A printer whose `BED_MESH_CALIBRATE` is a macro (the voron profile) says so at the step.
        if !session.presenter.snapshot().sources.klipper.renamed_builtins.is_empty() {
            session.capture("setup-macro-hint")?;
        }
    }
    if offered.screws_tilt {
        session.open_setup("leveling/measure_screws/");
        session.service.send(Command::CalculateScrewsTilt);
        session.wait_until("screw results", |snapshot| !snapshot.status.calibration.screws.is_empty())?;
        session.pump(Duration::from_millis(300));
        session.capture("setup-leveling-results")?;
    }
    if offered.bed_mesh {
        session.open_setup("bed_mesh/measure_mesh/");
        session.window.global::<MeshMeasureDialog>().set_open(true);
        session.pump(Duration::from_millis(300));
        session.capture("setup-mesh-measure")?;
        session.window.global::<MeshMeasureDialog>().set_open(false);
        bed_mesh_dialogs(session)?;
        if !session.presenter.snapshot().sources.klipper.calibration.axis_twist.is_empty() {
            session.open_setup("bed_mesh/axis_twist/");
            session.capture("setup-axis-twist")?;
        }
    }

    // With an Eddy probe the paper test belongs to its helper.
    let eddy = session.presenter.snapshot().sources.klipper.eddy_probe.is_some();
    session.open_setup(if eddy { "eddy_probe/z_heights/" } else { "z_height/paper_test/" });
    session.service.send(Command::CalibrateZ);
    session.wait_until("manual probe", |snapshot| snapshot.status.calibration.mode.is_some())?;
    session.service.send(Command::TestZ { step: TestZ::By(-1.0) });
    session.service.send(Command::TestZ { step: TestZ::BisectUp });
    session.wait_until("heights tried", |snapshot| {
        matches!(snapshot.status.calibration.mode, Some(CalibrationMode::ManualProbe { lower: Some(_), .. }))
    })?;
    session.pump(Duration::from_millis(300));
    session.capture("calibrate-probe")?;
    session.service.send(Command::AcceptCalibration);
    session.wait_until("probe accepted", |snapshot| snapshot.status.calibration.mode.is_none())?;
    session.pump(Duration::from_millis(300));
    session.capture(if eddy { "setup-eddy" } else { "setup-z-height" })?;

    if session.presenter.snapshot().sources.klipper.eddy_probe.is_some() {
        eddy_steps(session)?;
    }

    if offered.bed_screws {
        session.open_setup("leveling/adjust_screws/");
        session.service.send(Command::AdjustBedScrews);
        session.wait_until("bed screws", |snapshot| snapshot.status.calibration.mode.is_some())?;
        session.service.send(Command::AcceptCalibration);
        session.wait_until("first screw accepted", |snapshot| {
            matches!(snapshot.status.calibration.mode, Some(CalibrationMode::BedScrews { accepted: 1, .. }))
        })?;
        session.pump(Duration::from_millis(300));
        session.capture("calibrate-screws")?;
        // Closing the dialog, here by a tap on the navigation, leaves the mode.
        if session.has_reference_layout() {
            let (x, y) = NAV_MOVE;
            session.tap(x, y);
        } else {
            session.service.send(Command::AbortCalibration);
        }
        session.wait_until("bed screws left", |snapshot| snapshot.status.calibration.mode.is_none())?;
    }
    session.service.send(Command::SaveConfig);
    session.wait_until("saved", |snapshot| !snapshot.status.save_config_pending)?;
    session.window.global::<Navigation>().set_routines_tab(RoutinesTab::Macros);
    Ok(())
}

/// A drift target the fake's coil (31 °C at the start) accepts: at least 5 °C above it.
const DRIFT_TARGET_C: f32 = 40.0;

/// The Eddy probe's steps that need no paper, each with its result: drive current, then the tap threshold.
fn eddy_steps(session: &mut Session) -> Result<(), String> {
    session.open_setup("eddy_probe/drive_current/");
    session.service.send(Command::CalibrateEddyDriveCurrent);
    session.wait_until("drive current pending", |snapshot| {
        snapshot.status.calibration.eddy.as_ref().is_some_and(|eddy| eddy.drive_current.pending.is_some())
    })?;
    session.pump(Duration::from_millis(300));
    session.capture("setup-eddy-drive-current")?;

    session.open_setup("eddy_probe/tap_threshold/");
    for step in [EddyTap::Guess, EddyTap::Refine, EddyTap::Verify] {
        session.service.send(Command::EddyTapCalibrate { step });
    }
    session.wait_until("tap threshold pending", |snapshot| {
        snapshot.status.calibration.eddy.as_ref().is_some_and(|eddy| eddy.tap_threshold.pending.is_some())
    })?;
    session.pump(Duration::from_millis(300));
    session.capture("setup-eddy-tap")?;
    if session.presenter.snapshot().sources.klipper.eddy_drift {
        eddy_drift(session)?;
    }
    Ok(())
}

/// The drift calibration: the target typed in, then the first sample waiting for its paper test, then aborted.
fn eddy_drift(session: &mut Session) -> Result<(), String> {
    session.open_setup("eddy_probe/drift/");
    session.window.global::<Actions>().invoke_setup_input("drift_target".into(), DRIFT_TARGET_C);
    session.pump(Duration::from_millis(300));
    session.capture("setup-eddy-drift")?;
    session.window.global::<Actions>().invoke_setup_action("drift_start".into());
    session.wait_until("drift sample", |snapshot| {
        snapshot.status.calibration.drift_running && snapshot.status.calibration.mode.is_some()
    })?;
    session.pump(Duration::from_millis(300));
    session.capture("setup-eddy-drift-running")?;
    session.window.global::<Actions>().invoke_setup_action("drift_abort".into());
    session.wait_until("drift aborted", |snapshot| !snapshot.status.calibration.drift_running)?;
    Ok(())
}

/// The map of the measured mesh with its faulty region, then the profiles: one saved under a new name and removed
/// again, so the scenes after it see the profiles they started with.
pub(super) fn bed_mesh_dialogs(session: &mut Session) -> Result<(), String> {
    session.window.global::<MeshDialogs>().set_map_open(true);
    session.pump(Duration::from_millis(300));
    session.capture("calibrate-mesh")?;
    session.window.global::<MeshDialogs>().set_map_open(false);

    session.window.global::<MeshDialogs>().set_profiles_open(true);
    session.window.global::<Actions>().invoke_save_bed_mesh("smooth-pei".into());
    session.wait_until("profile saved", |snapshot| has_mesh_profile(snapshot, "smooth-pei"))?;
    session.pump(Duration::from_millis(300));
    session.capture("calibrate-mesh-profiles")?;
    session.window.global::<Actions>().invoke_remove_bed_mesh("smooth-pei".into());
    session.wait_until("profile removed", |snapshot| !has_mesh_profile(snapshot, "smooth-pei"))?;
    session.window.global::<MeshDialogs>().set_profiles_open(false);
    Ok(())
}

pub(super) fn has_mesh_profile(snapshot: &Snapshot, name: &str) -> bool {
    snapshot
        .status
        .calibration
        .bed_mesh
        .as_ref()
        .is_some_and(|mesh| mesh.profiles.iter().any(|profile| profile == name))
}
