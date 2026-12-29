//! Emergency stop, firmware restart and the idle timeout.

use super::ask;
use crate::session::Session;
use sailhand::{Confirm, ConfirmAction, Dialogs, Navigation, Page, Printer};
use sailhand_core::Command;
use sailhand_core::sources::klipper::{Activity, KlippyState, PrintState};
use slint::ComponentHandle;
use std::time::Duration;

/// The fake's idle timeout passes after about 30 s at time scale 20.
const IDLE_WAIT_LIMIT: Duration = Duration::from_mins(1);

/// The emergency stop in the top right corner (800x480, no fitting).
const STOP_BUTTON: (f32, f32) = (764.0, 22.0);

/// A confirmation that is open when Klipper shuts down closes like a cancel. The print it stops is gone from Klipper
/// after the restart; the print page shows it from the history as failed.
pub(super) fn shutdown(session: &mut Session) -> Result<(), String> {
    session.service.send(Command::StartPrint { filename: "benchy.gcode".into() });
    session.wait_until("print running", |snapshot| snapshot.status.job.state == PrintState::Printing)?;
    session.pump(Duration::from_secs(2));
    session.window.global::<Navigation>().set_page(Page::Print);
    stop_asks(session, "during a print")?;
    ask(session, "Cancel print", "The print stops and cannot be resumed.", ConfirmAction::CancelPrint, "");
    session.service.send(Command::EmergencyStop);
    session.wait_until("shutdown", |snapshot| snapshot.status.klippy_state == KlippyState::Shutdown)?;
    session.pump(Duration::from_secs(1));
    if session.window.global::<Confirm>().get_open() {
        return Err("the confirmation stayed open after Klipper shut down".into());
    }
    session.capture("klippy-shutdown")?;
    session.service.send(Command::FirmwareRestart);
    session.wait_until("ready again", |snapshot| snapshot.status.klippy_state == KlippyState::Ready)?;
    lost_job_shows(session)?;
    session.capture("print-lost")?;
    stop_asks(session, "at rest")?;
    stop_without_a_question(session)
}

/// A tap on the emergency stop opens its question and stops nothing.
fn stop_asks(session: &mut Session, when: &str) -> Result<(), String> {
    if !session.has_reference_layout() {
        return Ok(());
    }
    session.window.global::<Confirm>().set_action(ConfirmAction::None);
    let (x, y) = STOP_BUTTON;
    session.tap(x, y);
    session.pump(Duration::from_millis(300));
    let asked = session.window.global::<Confirm>().get_action() == ConfirmAction::EmergencyStop;
    if !asked || session.presenter.snapshot().status.klippy_state != KlippyState::Ready {
        return Err(format!("the emergency stop did not ask {when}"));
    }
    session.window.global::<Dialogs>().invoke_dismiss();
    Ok(())
}

/// While a command runs, the emergency stop acts at the first tap.
fn stop_without_a_question(session: &mut Session) -> Result<(), String> {
    if !session.has_reference_layout() {
        return Ok(());
    }
    // The fake homes faster than its status arrives; a dwell runs long enough.
    session.service.send(Command::RunGcode { script: "G4 P60000".into() });
    session.wait_for("a running command", Duration::from_secs(5), |session| {
        session.window.global::<Printer>().get_is_working()
    })?;
    let (x, y) = STOP_BUTTON;
    session.tap(x, y);
    session.wait_until("stopped at once", |snapshot| snapshot.status.klippy_state == KlippyState::Shutdown)?;
    session.service.send(Command::FirmwareRestart);
    session.wait_until("ready after the stop", |snapshot| snapshot.status.klippy_state == KlippyState::Ready)
}

/// After the restart Klipper shows no job; the page shows the lost one once the history has arrived.
fn lost_job_shows(session: &mut Session) -> Result<(), String> {
    for _ in 0..40 {
        let printer = session.window.global::<Printer>();
        // Where it stopped is unknown, so the own picture goes and the slicer's shows.
        let is_lost = printer.get_job_state() == "error" && printer.get_filename() == "benchy.gcode";
        if is_lost && !printer.get_has_print_picture() {
            return Ok(());
        }
        session.pump(Duration::from_millis(100));
    }
    Err("the job lost in the shutdown does not show on the print page".into())
}

pub(super) fn idle(session: &mut Session) -> Result<(), String> {
    session.wait_until_for("idle timeout", IDLE_WAIT_LIMIT, |snapshot| snapshot.status.activity == Activity::Idle)?;
    session.show_page(Page::Print, "print-idle")
}
