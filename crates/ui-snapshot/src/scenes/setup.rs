//! The Setup tab of the Routines page for the helpers without a bed: the extruder's rotation distance and the input
//! shaper, and the hardware check, probe, load cell, bed tilt and endstop phase helpers. Their results come from the console, so each scene waits for the step's result line in the list.

use super::setup_changer::changer;
use crate::session::Session;
use sailhand::{Actions, MacroRunState, Printer};
use sailhand_core::Command;
use sailhand_core::sources::klipper::{Axis, ProbeKind, Setup};
use slint::{ComponentHandle, Model};
use std::time::Duration;

/// A nozzle temperature the fake's extruder takes (assumed, above Klipper's default `min_extrude_temp` of 170 °C).
const EXTRUDE_TEMPERATURE_C: f64 = 220.0;
/// What is left to the mark after extruding: 3 mm short of the 100 mm asked for, so the step works out a new value.
const REST_TO_MARK_MM: f64 = 23.0;
/// How far the nozzle is moved off the probe's point before its position is read (mm).
const NOZZLE_SHIFT_MM: f64 = 20.0;
/// Homings before the endstop phase report: Klipper's guide asks for at least five.
const HOMINGS: usize = 5;
/// A known weight on the load cell (g), within Klipper's 50 to 25000 g (`load_cell.py` l.239).
const CALIBRATION_WEIGHT_G: f64 = 500.0;
/// The slow extrusion and a sweep of one axis take a while even sped up.
const RESULT_LIMIT: Duration = Duration::from_secs(120);

pub(super) fn setup(session: &mut Session) -> Result<(), String> {
    let klipper = session.presenter.snapshot().sources.klipper;
    if !klipper.extruders.is_empty() {
        extruder(session)?;
    }
    if klipper.resonance_tester && !klipper.accelerometers.is_empty() {
        resonances(session)?;
    }
    if !klipper.steppers.is_empty() || klipper.endstops || klipper.probe_kind.is_some() {
        hardware_check(session, &klipper)?;
    }
    if let Some(load_cell) = klipper.load_cells.first() {
        load_cell_helper(session, load_cell, klipper.probe_kind == Some(ProbeKind::LoadCell))?;
    }
    // A fresh load cell probe refuses probing until it is calibrated, which the fake cannot finish from here.
    if klipper.probe_kind.is_some_and(|kind| kind != ProbeKind::LoadCell) {
        probe(session, &klipper)?;
    }
    if klipper.calibration.bed_tilt {
        home(session)?;
        session.open_setup("leveling/bed_tilt/");
        action(session, "bed_tilt");
        wait_for_result(session, "bed_tilt")?;
        wait_for_run_end(session)?;
        session.capture("setup-bed-tilt")?;
    }
    if klipper.calibration.endstop_phase {
        endstop_phase(session)?;
    }
    changer(session)
}

fn home(session: &mut Session) -> Result<(), String> {
    session.service.send(Command::Home { x: true, y: true, z: true });
    session.wait_until("homed", |snapshot| snapshot.status.motion.homed.all())
}

/// Endstops queried, the first stepper buzzed, the probe queried (with the BLTouch's pin buttons).
fn hardware_check(session: &mut Session, klipper: &Setup) -> Result<(), String> {
    if klipper.endstops {
        session.open_setup("hardware_check/endstops/");
        action(session, "query_endstops");
        wait_for_result(session, "endstops")?;
        session.capture("setup-hardware-endstops")?;
    }
    if let Some(stepper) = klipper.steppers.first() {
        session.open_setup("hardware_check/steppers/");
        action(session, &format!("buzz:{stepper}"));
        session.pump(Duration::from_secs(3));
        session.capture("setup-hardware-steppers")?;
    }
    if klipper.probe_kind.is_some_and(ProbeKind::answers_query) {
        session.open_setup("hardware_check/probe_check/");
        action(session, "query_probe");
        wait_for_result(session, "probe_check")?;
        session.capture("setup-hardware-probe")?;
    }
    Ok(())
}

/// The accuracy test, then the X/Y offset by hand steps: centre, probe, lift, move a little, read the nozzle.
fn probe(session: &mut Session, klipper: &Setup) -> Result<(), String> {
    home(session)?;
    session.open_setup("probe/probe_accuracy/");
    action(session, "probe_accuracy");
    // The fake's Klipper has the `probe_accuracy` status, so the step takes its result from it.
    wait_for_value(session, "Range")?;
    session.capture("setup-probe-accuracy")?;

    if klipper.probe_kind.is_some_and(ProbeKind::has_xy_offset) {
        session.open_setup("probe/probe_offset/");
        action(session, "centre_nozzle");
        session.pump(Duration::from_secs(3));
        action(session, "probe_point");
        wait_for_result(session, "probe_offset")?;
        action(session, "lift_z");
        session.pump(Duration::from_secs(2));
        session.service.send(Command::Jog { axis: Axis::X, distance: NOZZLE_SHIFT_MM });
        session.service.send(Command::Jog { axis: Axis::Y, distance: NOZZLE_SHIFT_MM });
        session.pump(Duration::from_secs(2));
        action(session, "nozzle_here");
        wait_for_value(session, "x_offset")?;
        session.capture("setup-probe-offset")?;
    }
    Ok(())
}

/// Diagnose, the start of the calibration and, for a load cell probe, a test tap.
fn load_cell_helper(session: &mut Session, target: &str, probe: bool) -> Result<(), String> {
    let path = |step: &str| format!("load_cell/{step}/{target}");
    session.open_setup(&path("diagnose"));
    action(session, "load_cell_diagnose");
    wait_for_answer(session)?;
    session.capture("setup-load-cell-diagnose")?;

    session.open_setup(&path("calibrate"));
    action(session, "load_cell_calibrate");
    wait_for_action(session, "load_cell_tare")?;
    action(session, "load_cell_tare");
    wait_for_answer(session)?;
    input(session, "load_grams", CALIBRATION_WEIGHT_G);
    session.capture("setup-load-cell-calibrate")?;
    action(session, "load_cell_grams");
    action(session, "load_cell_accept");
    session.wait_until("load cell calibrated", |snapshot| snapshot.status.save_config_pending)?;
    session.pump(Duration::from_millis(300));
    session.capture("setup-load-cell-calibrated")?;

    if probe {
        session.open_setup(&path("test_tap"));
        action(session, "test_tap");
        wait_for_answer(session)?;
        session.capture("setup-load-cell-tap")?;
    }
    Ok(())
}

/// Home a few times, read the phases, then the page that keeps one.
fn endstop_phase(session: &mut Session) -> Result<(), String> {
    for _ in 0..HOMINGS {
        home(session)?;
    }
    session.open_setup("endstop_phase/phase_report/");
    action(session, "phase_report");
    wait_for_result(session, "phase_report")?;
    session.capture("setup-endstop-phase")?;
    session.open_setup("endstop_phase/phase_calibrate/");
    session.capture("setup-endstop-phase-keep")?;
    Ok(())
}

/// Heat, extrude 100 mm, enter the rest to the mark, set the new value; the heater is switched off at the end.
fn extruder(session: &mut Session) -> Result<(), String> {
    // A tool changer may start with another head than the first.
    let active = session.presenter.snapshot().status.extruder.active_name().to_owned();
    let path = |step: &str| format!("extruder/{step}/{active}");
    session.open_setup(&path("heat"));
    input(session, "extrude_temperature", EXTRUDE_TEMPERATURE_C);
    session.capture("setup-extruder-heat")?;
    action(session, "heat");
    session.wait_until_for("nozzle hot", RESULT_LIMIT, |snapshot| snapshot.status.extruder.can_extrude)?;

    session.open_setup(&path("extrude"));
    action(session, "extrude");
    wait_for_result(session, "extrude")?;
    session.capture("setup-extruder-extrude")?;

    session.open_setup(&path("rotation_distance"));
    input(session, "rest_to_mark", REST_TO_MARK_MM);
    session.capture("setup-extruder-rotation")?;
    action(session, "set_rotation");
    wait_for_result(session, "rotation_distance")?;
    session.capture("setup-extruder-set")?;

    session.open_setup(&path("heat"));
    action(session, "heat_off");
    Ok(())
}

/// The accelerometer's query and noise, then X measured from home.
fn resonances(session: &mut Session) -> Result<(), String> {
    session.open_setup("resonances/accelerometer/");
    action(session, "query_accelerometer");
    action(session, "axes_noise");
    wait_for_answer(session)?;
    session.capture("setup-resonance-noise")?;

    session.service.send(Command::Home { x: true, y: true, z: true });
    session.wait_until("homed", |snapshot| snapshot.status.motion.homed.all())?;
    session.open_setup("resonances/shaper/");
    action(session, "shaper_x");
    wait_for_result(session, "shaper")?;
    session.capture("setup-resonance-shaper")?;
    Ok(())
}

/// Pumps until the open step's last run has ended and Klipper's answer, which these steps show as it is, is there.
fn wait_for_answer(session: &mut Session) -> Result<(), String> {
    wait_for(session, "the answer of the run", |session| {
        let printer = session.window.global::<Printer>();
        let state = printer.get_setup_run().state;
        matches!(state, MacroRunState::Done | MacroRunState::Failed) && printer.get_setup_answer().row_count() > 0
    })
}

/// Pumps until the open step's last run has ended: only then do its values take the place of Klipper's answer.
fn wait_for_run_end(session: &mut Session) -> Result<(), String> {
    wait_for(session, "the end of the run", |session| {
        session.window.global::<Printer>().get_setup_run().state == MacroRunState::Done
    })
}

/// Pumps until the open step's value table has a row named `name`.
fn wait_for_value(session: &mut Session, name: &str) -> Result<(), String> {
    wait_for(session, name, |session| {
        session.window.global::<Printer>().get_setup_values().iter().any(|value| value.name == name)
    })
}

/// Pumps until the open step offers the button `key`.
pub(super) fn wait_for_action(session: &mut Session, key: &str) -> Result<(), String> {
    wait_for(session, key, |session| {
        session.window.global::<Printer>().get_setup_actions().iter().any(|action| action.key == key)
    })
}

pub(super) fn wait_for(session: &mut Session, what: &str, done: impl Fn(&Session) -> bool) -> Result<(), String> {
    session.wait_for(what, RESULT_LIMIT, done)
}

pub(super) fn input(session: &mut Session, key: &str, value: f64) {
    session.window.global::<Actions>().invoke_setup_input(key.into(), value as f32);
    session.pump(Duration::from_millis(300));
}

pub(super) fn action(session: &mut Session, key: &str) {
    session.window.global::<Actions>().invoke_setup_action(key.into());
    session.pump(Duration::from_millis(300));
}

/// Pumps until the step `key` of the open helper shows a result in the list.
pub(super) fn wait_for_result(session: &mut Session, key: &str) -> Result<(), String> {
    wait_for(session, &format!("the result of {key}"), |session| {
        session.window.global::<Printer>().get_setup_steps().iter().any(|step| step.key == key && !step.time.is_empty())
    })
}
