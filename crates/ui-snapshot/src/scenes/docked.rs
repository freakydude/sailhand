//! Loading into a docked head (docs/multi-tool.md, D8): the dialog of a lane that hangs at a head which is not mounted.
//! On `toolchanger` (viesturz) the direct feed of T1 offers its nozzle temperature and Retract/Extrude, cold and hot;
//! on `afc-toolchanger` a lane of a docked head keeps Load enabled. Other profiles skip the scene.

use crate::session::Session;
use sailhand::{Actions, FilamentTab, MmuDialogs, Navigation, Page, Printer};
use sailhand_core::Command;
use slint::{ComponentHandle, Model};
use std::time::Duration;

/// The fake's spool temperature for PLA would do as well; any target above `min_extrude_temp` (170 °C) makes it hot.
const HEAT_TARGET: f64 = 210.0;

pub(super) fn docked(session: &mut Session) -> Result<(), String> {
    session.settle_replies(Duration::from_secs(1));
    let snapshot = session.presenter.snapshot();
    session.window.global::<Navigation>().set_filament_tab(FilamentTab::Gates);
    if snapshot.status.afc.is_some() {
        afc_lane_on_docked_head(session)
    } else if snapshot.status.toolchanger.is_some() && snapshot.status.mmu.is_none() {
        direct_feed(session)
    } else {
        Ok(())
    }
}

/// The row of the first tile that hangs at a docked head and offers (`extrude`) or lacks the extrusion block.
fn docked_row(session: &Session, extrude: bool) -> Result<i32, String> {
    let gates = session.window.global::<Printer>().get_mmu_gates();
    (0..gates.row_count())
        .find(|row| {
            gates.row_data(*row).is_some_and(|item| !item.docked_head.is_empty() && item.docked_extrude == extrude)
        })
        .map(|row| row as i32)
        .ok_or_else(|| format!("no tile of a docked head with docked-extrude = {extrude}"))
}

fn open_dialog(session: &mut Session, row: i32) {
    session.window.global::<Actions>().invoke_lane_tapped(row);
    session.window.global::<MmuDialogs>().set_gate_row(row);
    session.pump(Duration::from_millis(500));
}

/// The direct feed of the docked T1: cold (Extrude disabled, "Too cold to extrude"), then heated through the fake.
fn direct_feed(session: &mut Session) -> Result<(), String> {
    // The fake's changer starts uninitialised without a head; `T0` initialises it and mounts T0 (first use).
    session.service.send(Command::RunGcode { script: "T0".into() });
    session.wait_until("T0 mounted", |snapshot| {
        snapshot.status.toolchanger.as_ref().is_some_and(|changer| changer.heads.iter().any(|head| head.active))
    })?;
    session.settle_replies(Duration::from_secs(1));
    let row = docked_row(session, true)?;
    let extruder = session
        .window
        .global::<Printer>()
        .get_mmu_gates()
        .row_data(row as usize)
        .map(|item| item.docked_extruder.to_string())
        .unwrap_or_default();
    session.show_page(Page::Filament, "docked-lanes")?;
    open_dialog(session, row);
    session.capture("docked-direct-feed-cold")?;

    session.service.send(Command::SetHeaterTarget { heater: extruder.clone(), target: HEAT_TARGET });
    session.wait_until("the docked head hot", |snapshot| snapshot.status.extruder.limits_of(&extruder).can_extrude)?;
    session.pump(Duration::from_millis(500));
    session.capture("docked-direct-feed-hot")?;
    session.window.global::<MmuDialogs>().set_gate_row(-1);
    Ok(())
}

/// An AFC lane on a docked head: AFC fetches the head itself, so Load is enabled; the line "T1 is not mounted" stays.
fn afc_lane_on_docked_head(session: &mut Session) -> Result<(), String> {
    let row = docked_row(session, false)?;
    let item = session.window.global::<Printer>().get_mmu_gates().row_data(row as usize).ok_or("tile row vanished")?;
    if item.load_waits_for_head {
        return Err("an AFC lane on a docked head should not wait for the head".into());
    }
    session.show_page(Page::Filament, "docked-afc-lanes")?;
    open_dialog(session, row);
    session.capture("docked-afc-lane-dialog")?;
    session.window.global::<MmuDialogs>().set_gate_row(-1);
    Ok(())
}
