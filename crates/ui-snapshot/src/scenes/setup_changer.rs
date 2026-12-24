//! The filament changer helper of the Setup tab: the gates of Happy Hare or the lanes of AFC. AFC's own dialog after a
//! calibration must stay hidden, since the step shows the same.

use super::setup::{action, input, wait_for, wait_for_action, wait_for_result};
use crate::session::Session;
use sailhand::{MacroRunState, Printer, PromptDialog};
use sailhand_core::Command;
use sailhand_core::domain::machine_tree::LaneId;
use slint::{ComponentHandle, Model};

/// The gate shown, the reference of its unit.
const GATE: &str = "0";
/// What came out of the 100 mm asked for (mm).
const MEASURED_MM: f64 = 98.5;
/// Slightly less than the simulated bowden (mm), for a unit that measures by collision.
const BOWDEN_ESTIMATE_MM: f64 = 1500.0;
/// The fake's own command: the next `CALIBRATE_AFC` fails.
const FAIL_NEXT: &str = "FAKE_AFC_CALIBRATION_FAIL";
const BACK_TO_HUB: &str = "back_to_hub";

pub(super) fn changer(session: &mut Session) -> Result<(), String> {
    session.open_setup("filament_changer//");
    if session.window.global::<Printer>().get_setup_targets().row_count() == 0 {
        return Ok(());
    }
    if session.presenter.snapshot().status.happy_hare().is_some() { gates(session) } else { lanes(session) }
}

fn gates(session: &mut Session) -> Result<(), String> {
    if session.presenter.snapshot().status.happy_hare().is_some_and(|mmu| mmu.is_filament_loaded()) {
        session.service.send(Command::MmuUnload);
        session.wait_until("filament unloaded", |snapshot| {
            snapshot.status.happy_hare().is_some_and(|mmu| !mmu.is_filament_loaded())
        })?;
    }
    if session.presenter.snapshot().status.happy_hare().is_some_and(|mmu| mmu.gate < 0) {
        session.service.send(Command::MmuHome);
        session.wait_until("changer homed", |snapshot| snapshot.status.happy_hare().is_some_and(|mmu| mmu.homed))?;
    }
    let path = |step: &str| format!("filament_changer/{step}/{GATE}");
    session.open_setup(&path("filament_move"));
    session.capture("setup-changer-move")?;
    if offers(session, "select_gate") {
        action(session, "select_gate");
        wait_for_action(session, "move_filament")?;
    }
    action(session, "move_filament");
    wait_for_result(session, "filament_move")?;

    session.open_setup(&path("gear_distance"));
    input(session, "measured_length", MEASURED_MM);
    session.capture("setup-changer-gear")?;
    action(session, "set_gear");
    wait_for_result(session, "gear_distance")?;
    session.capture("setup-changer-gear-set")?;

    if has_step(session, "encoder_resolution") {
        session.open_setup(&path("encoder_resolution"));
        action(session, "measure_encoder");
        wait_for_result(session, "encoder_resolution")?;
        session.capture("setup-changer-encoder")?;
    }
    if has_step(session, "other_gates") {
        session.open_setup("filament_changer/other_gates/1");
        action(session, "measure_gate");
        wait_for_result(session, "other_gates")?;
        session.capture("setup-changer-other-gates")?;
    }
    if has_step(session, "bowden_length") {
        session.open_setup(&path("bowden_length"));
        // Happy Hare leaves the gate selected that it measured last.
        if offers(session, "select_gate") {
            action(session, "select_gate");
            wait_for_action(session, "bowden_by_hand")?;
        }
        if session.window.global::<Printer>().get_setup_inputs().row_count() > 0 {
            input(session, "bowden_estimate", BOWDEN_ESTIMATE_MM);
        }
        session.capture("setup-changer-bowden")?;
        if offers(session, "measure_bowden") {
            action(session, "measure_bowden");
            wait_for_result(session, "bowden_length")?;
            session.capture("setup-changer-bowden-set")?;
        }
    }
    Ok(())
}

fn lanes(session: &mut Session) -> Result<(), String> {
    let loaded = session.presenter.snapshot().status.afc.as_ref().and_then(|afc| afc.current_load.clone());
    if let Some(lane) = loaded {
        session.service.send(Command::UnloadLane { lane: LaneId::Afc(lane) });
        session.wait_until("lane unloaded", |snapshot| {
            snapshot.status.afc.as_ref().is_some_and(|afc| afc.current_load.is_none())
        })?;
    }
    for (step, button) in
        [("lane_length", "measure_lane"), ("bowden_length", "measure_bowden"), ("td1_length", "measure_td1")]
    {
        if !has_step(session, step) {
            continue;
        }
        session.open_setup(&format!("filament_changer/{step}/"));
        if !offers(session, button) {
            session.capture(&format!("setup-changer-afc-{step}"))?;
            continue;
        }
        action(session, button);
        wait_for_result(session, step)?;
        if session.window.global::<PromptDialog>().get_open() {
            return Err("AFC's dialog after a calibration from here should stay hidden".into());
        }
        session.capture(&format!("setup-changer-afc-{step}"))?;
    }
    failed_lane(session)
}

/// A failed calibration leaves the lane in the hub: the step shows AFC's reason and offers the way back.
fn failed_lane(session: &mut Session) -> Result<(), String> {
    if !has_step(session, "lane_length") {
        return Ok(());
    }
    session.service.send(Command::RunGcode { script: FAIL_NEXT.into() });
    session.open_setup("filament_changer/lane_length/");
    action(session, "measure_lane");
    wait_for(session, "the failed calibration", |session| {
        session.window.global::<Printer>().get_setup_run().state == MacroRunState::Failed
            && offers(session, BACK_TO_HUB)
    })?;
    if session.window.global::<PromptDialog>().get_open() {
        return Err("AFC's dialog after a failure from here should stay hidden".into());
    }
    session.capture("setup-changer-afc-failed")?;
    action(session, BACK_TO_HUB);
    wait_for(session, "the clear hub", |session| !offers(session, BACK_TO_HUB))
}

fn offers(session: &Session, key: &str) -> bool {
    session.window.global::<Printer>().get_setup_actions().iter().any(|action| action.key == key && action.enabled)
}

fn has_step(session: &Session, key: &str) -> bool {
    session.window.global::<Printer>().get_setup_steps().iter().any(|step| step.key == key)
}
