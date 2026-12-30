//! The helper Rotation distance of the Setup tab: an extruder, a gate of Happy Hare and a lane of AFC, all measured the
//! same way. The heater is switched off at the end.

use super::setup::{action, input, wait_for, wait_for_action, wait_for_result};
use super::setup_changer::{has_step, offers, unloaded_and_homed};
use crate::session::Session;
use sailhand::{Actions, Confirm, ConfirmAction, Printer};
use slint::{ComponentHandle, Model};
use std::time::Duration;

/// A nozzle temperature the fake's extruder takes (assumed, above Klipper's default `min_extrude_temp` of 170 °C).
const EXTRUDE_TEMPERATURE_C: f64 = 220.0;
/// Klipper's default `max_extrude_only_distance`.
const EXTRUDER_LENGTH_MM: f64 = 50.0;
const EXTRUDER_LEFT_MM: f64 = 21.5;
const LENGTH_MM: f64 = 450.0;
/// The mark is this much further than the length.
const MARK_BEYOND_MM: f64 = 20.0;
/// What is left to the mark in Frank's example, a little more or less each time.
const LEFT_MM: [f64; 2] = [41.5, 42.0];
/// Misread by a centimetre: the encoder tells.
const LEFT_MISREAD_MM: f64 = 51.0;
const HEAT_LIMIT: Duration = Duration::from_mins(2);
const FASTEST_MM_S: f64 = 10.0;
const GATE: &str = "0";

pub(super) fn rotation(session: &mut Session) -> Result<(), String> {
    let status = session.presenter.snapshot().status;
    if !session.presenter.snapshot().sources.klipper.extruders.is_empty() {
        // A tool changer may start with another head than the first.
        extruder(session, status.extruder.active_name())?;
    }
    if status.happy_hare().is_some() {
        gate(session)?;
    }
    if let Some(lane) = session.presenter.snapshot().sources.klipper.lane_drives.first().cloned() {
        self::lane(session, &lane.lane)?;
    }
    Ok(())
}

fn extruder(session: &mut Session, target: &str) -> Result<(), String> {
    session.open_setup(&path("measure", target));
    session.capture("setup-rotation-cold")?;
    if offers(session, "extrude_cold") {
        extrude_cold(session)?;
    }
    session.open_setup(&path("heat", target));
    input(session, "extrude_temperature", EXTRUDE_TEMPERATURE_C);
    session.capture("setup-rotation-heat")?;
    action(session, "heat");
    session.wait_until_for("nozzle hot", HEAT_LIMIT, |snapshot| snapshot.status.extruder.can_extrude)?;

    session.open_setup(&path("measure", target));
    enter_length(session, LENGTH_MM);
    session.capture("setup-rotation-too-long")?;
    enter_length(session, EXTRUDER_LENGTH_MM);
    session.capture("setup-rotation-start")?;
    measure(session, EXTRUDER_LEFT_MM)?;
    session.capture("setup-rotation-measured")?;
    action(session, "set_rotation");
    wait_for_result(session, "measure")?;
    session.capture("setup-rotation-set")?;

    session.open_setup(&path("heat", target));
    action(session, "heat_off");
    Ok(())
}

/// Without heat the button asks first. The row of the run is deleted again.
fn extrude_cold(session: &mut Session) -> Result<(), String> {
    let printer = session.window.global::<Printer>();
    let button = printer.get_setup_actions().iter().find(|action| action.key == "extrude_cold").ok_or("no button")?;
    let confirm = session.window.global::<Confirm>();
    confirm.invoke_ask(button.confirm_title, button.confirm_text, ConfirmAction::SetupAction, button.key, false);
    confirm.set_confirm_text(button.confirm_button);
    session.capture("setup-rotation-cold-question")?;
    let confirm = session.window.global::<Confirm>();
    confirm.invoke_execute();
    confirm.set_open(false);
    let rows = |session: &Session| session.window.global::<Printer>().get_setup_measurements();
    wait_for(session, "the row of the cold extrusion", |session| rows(session).row_count() == 1)?;
    let row = rows(session).row_data(0).ok_or("no row")?;
    session.window.global::<Actions>().invoke_setup_remove_measurement(row.id);
    wait_for(session, "the row to go", |session| rows(session).row_count() == 0)
}

fn gate(session: &mut Session) -> Result<(), String> {
    unloaded_and_homed(session)?;
    session.open_setup(&path("measure", GATE));
    if has_step(session, "heat") {
        return Err("a gate is not heated".into());
    }
    if offers(session, "select_gate") {
        session.capture("setup-rotation-gate-select")?;
        action(session, "select_gate");
        wait_for_action(session, "extrude")?;
    }
    enter_length(session, LENGTH_MM);
    measure(session, LEFT_MM[0])?;
    session.capture("setup-rotation-gate-one")?;
    measure(session, LEFT_MISREAD_MM)?;
    measure(session, LEFT_MM[1])?;
    session.capture("setup-rotation-gate-three")?;
    action(session, "save_rotation");
    wait_for_result(session, "measure")?;
    session.capture("setup-rotation-gate-saved")
}

fn lane(session: &mut Session, target: &str) -> Result<(), String> {
    session.open_setup(&path("measure", target));
    enter_length(session, LENGTH_MM);
    for left in LEFT_MM {
        measure(session, left)?;
    }
    session.capture("setup-rotation-lane")
}

fn path(step: &str, target: &str) -> String {
    format!("rotation_distance/{step}/{target}")
}

fn enter_length(session: &mut Session, length: f64) {
    input(session, "extrude_length", length);
    input(session, "mark_at", length + MARK_BEYOND_MM);
    input(session, "measure_speed", FASTEST_MM_S);
}

/// Extrudes, waits for the new row and enters what is left to the mark.
fn measure(session: &mut Session, left: f64) -> Result<(), String> {
    let rows = |session: &Session| session.window.global::<Printer>().get_setup_measurements();
    let before = rows(session).row_count();
    if !offers(session, "extrude") {
        return Err("Extrude is not offered".into());
    }
    action(session, "extrude");
    wait_for(session, "the row of the measurement", |session| rows(session).row_count() > before)?;
    let newest = rows(session).iter().last().ok_or("no row")?;
    input(session, &newest.left.key, left);
    Ok(())
}
