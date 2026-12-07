//! The Setup tab of the Routines page for the helpers without a bed: the extruder's rotation distance and the input
//! shaper. Their results come from the console, so each scene waits for the step's result line in the list.

use crate::session::Session;
use sailhand::{Actions, Printer};
use sailhand_core::Command;
use slint::{ComponentHandle, Model};
use std::time::{Duration, Instant};

/// A nozzle temperature the fake's extruder takes (assumed, above Klipper's default `min_extrude_temp` of 170 °C).
const EXTRUDE_TEMPERATURE_C: f64 = 220.0;
/// What is left to the mark after extruding: 3 mm short of the 100 mm asked for, so the step works out a new value.
const REST_TO_MARK_MM: f64 = 23.0;
/// The slow extrusion and a sweep of one axis take a while even sped up.
const RESULT_LIMIT: Duration = Duration::from_secs(120);

pub(super) fn setup(session: &mut Session) -> Result<(), String> {
    let klipper = session.presenter.snapshot().sources.klipper;
    if !klipper.extruders.is_empty() {
        extruder(session)?;
    }
    if klipper.resonance.is_some() {
        resonances(session)?;
    }
    Ok(())
}

/// Heat, extrude 100 mm, enter the rest to the mark, set the new value; the heater is switched off at the end.
fn extruder(session: &mut Session) -> Result<(), String> {
    session.open_setup("extruder/heat/");
    input(session, "extrude_temperature", EXTRUDE_TEMPERATURE_C);
    session.capture("setup-extruder-heat")?;
    action(session, "heat");
    session.wait_until_for("nozzle hot", RESULT_LIMIT, |snapshot| snapshot.status.extruder.can_extrude)?;

    session.open_setup("extruder/extrude/");
    action(session, "extrude");
    wait_for_result(session, "extrude")?;
    session.capture("setup-extruder-extrude")?;

    session.open_setup("extruder/rotation_distance/");
    input(session, "rest_to_mark", REST_TO_MARK_MM);
    session.capture("setup-extruder-rotation")?;
    action(session, "set_rotation");
    wait_for_result(session, "rotation_distance")?;
    session.capture("setup-extruder-set")?;

    session.open_setup("extruder/heat/");
    action(session, "heat_off");
    Ok(())
}

/// The accelerometer's query and noise, then X measured from home.
fn resonances(session: &mut Session) -> Result<(), String> {
    session.open_setup("resonances/accelerometer/");
    action(session, "query_accelerometer");
    action(session, "axes_noise");
    wait_for_result(session, "accelerometer")?;
    session.capture("setup-resonance-noise")?;

    session.service.send(Command::Home { x: true, y: true, z: true });
    session.wait_until("homed", |snapshot| snapshot.status.motion.homed.all())?;
    session.open_setup("resonances/shaper/");
    action(session, "shaper_x");
    wait_for_result(session, "shaper")?;
    session.capture("setup-resonance-shaper")?;
    Ok(())
}

fn input(session: &mut Session, key: &str, value: f64) {
    session.window.global::<Actions>().invoke_setup_input(key.into(), value as f32);
    session.pump(Duration::from_millis(300));
}

fn action(session: &mut Session, key: &str) {
    session.window.global::<Actions>().invoke_setup_action(key.into());
    session.pump(Duration::from_millis(300));
}

/// Pumps until the step `key` of the open helper shows a result in the list.
fn wait_for_result(session: &mut Session, key: &str) -> Result<(), String> {
    let deadline = Instant::now() + RESULT_LIMIT;
    loop {
        let steps = session.window.global::<Printer>().get_setup_steps();
        if steps.iter().any(|step| step.key == key && !step.result.is_empty()) {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(format!("timed out waiting for the result of {key}"));
        }
        session.pump(Duration::from_millis(100));
    }
}
