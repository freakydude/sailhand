//! The print page's own picture of the print, drawn from the G-code: before the print, while it runs and after it, in
//! the colours of the filament, and the setting that switches it off.

use super::printing::{load_selected_gate, wait_for_end_time};
use crate::session::Session;
use sailhand::{Actions, Navigation, Page, Printer, UiSettings};
use sailhand_core::Command;
use sailhand_core::sources::klipper::PrintState;
use slint::{ComponentHandle, SharedString};
use std::time::Duration;

/// How far the pictured prints are, in percent of their time: enough for the part to have a shape.
const PICTURED_PERCENT: u32 = 40;
/// The fake's spools "Fake Red PLA" and "Fake Black ABS".
const RED_SPOOL: u32 = 1;
const BLACK_SPOOL: u32 = 4;
/// The gate of the fake's Happy Hare with black filament.
const BLACK_GATE: u8 = 3;

pub(super) fn print_picture(session: &mut Session) -> Result<(), String> {
    session.settle_replies(Duration::from_secs(2));
    let spool_before = session.window.global::<Printer>().get_spool_id();
    let takes_active_spool = takes_the_active_spool(session);
    if takes_active_spool {
        use_spool(session, RED_SPOOL)?;
    }
    load_first_gate(session)?;
    prepared(session)?;
    paused_and_live(session)?;
    cancelled(session)?;
    finished(session)?;
    if takes_active_spool {
        dark_filament(session)?;
        use_spool(session, spool_before.try_into().unwrap_or(BLACK_SPOOL))?;
    }
    live_colours(session)?;
    session.show_page(Page::Settings, "picture-settings-row")?;
    session.window.global::<Navigation>().set_page(Page::Print);
    Ok(())
}

/// Without lanes or heads the picture takes its colour from Moonraker's active spool.
fn takes_the_active_spool(session: &Session) -> bool {
    let snapshot = session.presenter.snapshot();
    let status = &snapshot.status;
    snapshot.sources.moonraker.spoolman && status.mmu.is_none() && status.afc.is_none() && status.toolchanger.is_none()
}

fn use_spool(session: &mut Session, id: u32) -> Result<(), String> {
    session.service.send(Command::SetActiveSpool { spool_id: Some(id) });
    session.wait_for("the active spool", Duration::from_secs(5), |session| {
        u32::try_from(session.window.global::<Printer>().get_spool_id()) == Ok(id)
    })
}

/// As a tap on the row "Live print picture" of the settings does it.
fn switch_picture(session: &Session, on: bool) {
    let settings = session.window.global::<UiSettings>();
    settings.set_live_print_picture(on);
    settings.invoke_live_print_picture_toggled(on);
}

/// Switches the picture on and waits for it. A Sailhand that has just started to draw shows one picture of the present
/// state, nothing older, so callers switch it off before they bring that state about.
fn draw_anew(session: &mut Session) -> Result<(), String> {
    switch_picture(session, true);
    let none = slint::Image::default();
    session.wait_for_new_picture(&none)
}

/// A file prepared from the list: the whole part.
fn prepared(session: &mut Session) -> Result<(), String> {
    switch_picture(session, false);
    session.presenter.request_files();
    session.settle_replies(Duration::from_secs(2));
    session.window.global::<Actions>().invoke_prepare_file("benchy.gcode".into());
    session.settle_replies(Duration::from_secs(2));
    draw_anew(session)?;
    session.show_page(Page::Print, "picture-prepared")?;
    session.window.global::<Actions>().invoke_prepare_file(SharedString::new());
    session.wait_for("no prepared file", Duration::from_secs(5), |session| {
        session.window.global::<Printer>().get_prepared_path().is_empty()
    })
}

/// A print of `filename` paused at [`PICTURED_PERCENT`], with its picture.
fn paused_print(session: &mut Session, filename: &str) -> Result<(), String> {
    switch_picture(session, false);
    session.service.send(Command::StartPrint { filename: filename.into() });
    session.wait_until("print running", |snapshot| snapshot.status.job.state == PrintState::Printing)?;
    session.service.send(Command::PausePrint);
    session.wait_until("print paused", |snapshot| snapshot.status.job.state == PrintState::Paused)?;
    session.service.send(Command::RunGcode { script: format!("FAKE_PRINT_PROGRESS PERCENT={PICTURED_PERCENT}") });
    session.wait_until("print further on", |snapshot| {
        snapshot.status.job.progress >= f64::from(PICTURED_PERCENT) / 100.0
    })?;
    session.window.global::<Navigation>().set_page(Page::Print);
    draw_anew(session)
}

/// The print goes on; the nozzle and the current layer show with the next picture.
fn resume(session: &mut Session) -> Result<(), String> {
    let picture_paused = session.print_picture();
    session.service.send(Command::ResumePrint);
    session.wait_until("print resumed", |snapshot| snapshot.status.job.state == PrintState::Printing)?;
    session.wait_until("the height of the layer and a hot nozzle", |snapshot| {
        let is_hot = snapshot.status.heater("extruder").is_some_and(|heater| heater.temperature + 1.0 > heater.target);
        is_hot && snapshot.status.job.height.is_some_and(|height| height > 1.0)
    })?;
    session.wait_for_new_picture(&picture_paused)
}

fn cancel(session: &mut Session) -> Result<(), String> {
    session.service.send(Command::CancelPrint);
    session.wait_until("print cancelled", |snapshot| snapshot.status.job.state == PrintState::Cancelled)?;
    wait_for_end_time(session)
}

fn paused_and_live(session: &mut Session) -> Result<(), String> {
    paused_print(session, "benchy.gcode")?;
    session.capture("picture-paused")?;
    resume(session)?;
    session.capture("picture-live")?;
    cancel(session)
}

/// Cancelled out of the pause, so that the print stopped at a known place.
fn cancelled(session: &mut Session) -> Result<(), String> {
    paused_print(session, "benchy.gcode")?;
    cancel(session)?;
    session.capture("picture-cancelled")
}

/// The print ends while Sailhand watches: what was printed replaces the live picture.
fn finished(session: &mut Session) -> Result<(), String> {
    paused_print(session, "benchy.gcode")?;
    let picture_paused = session.print_picture();
    session.service.send(Command::RunGcode { script: "FAKE_PRINT_PROGRESS PERCENT=100".into() });
    session.wait_until("print complete", |snapshot| snapshot.status.job.state == PrintState::Complete)?;
    session.wait_for_new_picture(&picture_paused)?;
    wait_for_end_time(session)?;
    session.capture("picture-finished")
}

/// Black on the dark grey bed: the picture lightens it and gives it a light edge.
fn dark_filament(session: &mut Session) -> Result<(), String> {
    use_spool(session, BLACK_SPOOL)?;
    paused_print(session, "benchy.gcode")?;
    resume(session)?;
    session.capture("picture-dark-filament")?;
    cancel(session)
}

/// With Happy Hare a print starts with filament in the toolhead; without it the fake pauses with a runout.
fn load_first_gate(session: &mut Session) -> Result<(), String> {
    if session.presenter.snapshot().status.happy_hare().is_none() {
        return Ok(());
    }
    session.service.send(Command::MmuHome);
    session.service.send(Command::MmuSelectGate { gate: 0 });
    session.wait_until("gate 0 selected", |snapshot| snapshot.status.happy_hare().is_some_and(|mmu| mmu.gate == 0))?;
    load_selected_gate(session)
}

/// Two tools in the colours of their gates: T1 is put on the black gate, as the gates 1 and 2 are red like gate 0.
/// Skipped without Happy Hare.
fn live_colours(session: &mut Session) -> Result<(), String> {
    if session.presenter.snapshot().status.happy_hare().is_none() {
        return Ok(());
    }
    map_tool_1(session, BLACK_GATE)?;
    paused_print(session, "long_job.gcode")?;
    resume(session)?;
    session.capture("picture-live-colours")?;
    cancel(session)?;
    map_tool_1(session, 1)
}

fn map_tool_1(session: &mut Session, gate: u8) -> Result<(), String> {
    session.window.global::<Actions>().invoke_mmu_map_tool(1, gate.into());
    session.wait_until("T1 on its gate", |snapshot| {
        let mapped = snapshot.status.happy_hare().and_then(|mmu| mmu.tool_to_gate.get(1).copied());
        mapped == Some(gate.into())
    })
}
