//! Every page in standby: the file list, the prepared job, the pages with their tabs and the MMU dialogs.

use super::accent::accent_choices;
use super::mmu::{mmu_bypass, mmu_gate, mmu_service, mmu_tools_and_groups};
use super::prompt::macro_prompt;
use super::sensors::{klipper_sensors, mmu_sensors};
use super::temperature::heat_tabs;
use crate::session::Session;
use sailhand::{
    Actions, ChangerTab, Confirm, ConfirmAction, FilamentTab, MmuDialogs, MotionTab, Navigation, Page, Printer,
    RoutinesTab, Severity, UpdateDialog,
};
use sailhand_core::sources::klipper::tuning::TuningKey;
use sailhand_core::{Command, Query};
use slint::{ComponentHandle, Model, SharedString};
use std::time::Duration;

/// The middle of the first filament tile on the print page and the step to the next one (800x480).
const FIRST_LANE: (f32, f32) = (597.0, 116.0);

const LANE_STEP: f32 = 58.0;

/// Tapping Klipper (commits behind, the last one tagged) and Crowsnest (modified checkout) opens what the update
/// brings. Releases are left out: their text comes from GitHub, which a snapshot run must not depend on.
fn update_dialogs(session: &mut Session) -> Result<(), String> {
    for (name, picture) in [("klipper", "updates-dialog-klipper"), ("crowsnest", "updates-dialog-crowsnest")] {
        session.window.global::<Actions>().invoke_show_update_details(name.into());
        session.pump(Duration::from_millis(300));
        session.capture(picture)?;
        session.window.global::<UpdateDialog>().set_open(false);
    }
    // The open dialog follows the update it started: no old versions and no second "Update".
    session.window.global::<Actions>().invoke_show_update_details("klipper".into());
    session.service.send(Command::Upgrade { name: "klipper".into() });
    // Moonraker reports the end of an update by itself (`notify_update_response`), the fake does not.
    session.pump(Duration::from_millis(300));
    session.service.query(Query::Updates);
    session.wait_for("the dialog to show the updated Klipper", Duration::from_secs(5), |session| {
        !session.window.global::<UpdateDialog>().get_has_update()
    })?;
    session.window.global::<UpdateDialog>().set_open(false);
    Ok(())
}

/// A file prepared from the list: the print page shows it with its facts and the comparison of its tools (the fake's
/// `long_job.gcode` asks for PLA and PETG). Dropped afterwards, so the other scenes see the printer's job.
pub(super) fn prepared_job(session: &mut Session) -> Result<(), String> {
    let actions = session.window.global::<Actions>();
    actions.invoke_toggle_file_mark("long_job.gcode".into());
    let marked = session.window.global::<Printer>().get_marked_file_path();
    if marked != "long_job.gcode" {
        return Err(format!("expected long_job.gcode as the single marked file, got \"{marked}\""));
    }
    actions.invoke_prepare_file(marked);
    actions.invoke_clear_file_marks();
    session.settle_replies(Duration::from_secs(2));
    let printer = session.window.global::<Printer>();
    if printer.get_prepared_path() != "long_job.gcode" || printer.get_print_lanes().row_count() == 0 {
        return Err("the prepared file or its tools are missing".into());
    }
    session.show_page(Page::Print, "print-prepared")?;
    if session.has_reference_layout() && session.presenter.snapshot().status.mmu.is_some() {
        tool_tile_opens_its_dialog(session)?;
    }
    session.window.global::<Actions>().invoke_prepare_file(SharedString::new());
    session.pump(Duration::from_millis(100));
    Ok(())
}

/// A tap on the tile of a tool of the file opens that tool's dialog over the print page.
/// Afterwards the dialog is closed again, as the later scenes expect.
fn tool_tile_opens_its_dialog(session: &mut Session) -> Result<(), String> {
    let lanes = session.window.global::<Printer>().get_print_lanes();
    let row = lanes.iter().position(|lane| lane.tool == "T1").ok_or("no tile for T1 of the prepared file")?;
    session.tap(FIRST_LANE.0, FIRST_LANE.1 + row as f32 * LANE_STEP);
    session.pump(Duration::from_millis(300));
    let page = session.window.global::<Navigation>().get_page();
    let tool = session.window.global::<MmuDialogs>().get_tool();
    if page != Page::Print || tool != 1 {
        return Err(format!("tap on the tile of T1: expected the dialog of T1 over the print page, got tool {tool}"));
    }
    session.capture("print-prepared-tool-dialog")?;
    session.window.global::<MmuDialogs>().set_tool(-1);
    session.pump(Duration::from_millis(100));
    Ok(())
}

pub(super) fn pages(session: &mut Session) -> Result<(), String> {
    session.show_page(Page::Print, "print-standby")?;
    session.presenter.request_files();
    session.window.global::<Navigation>().set_files_open(true);
    session.settle_replies(Duration::from_secs(2));
    session.capture("print-files")?;
    // Two marked files: the delete button is enabled and the prepare button waits for a single one.
    for row in 0..2 {
        let path = session.window.global::<Printer>().get_files().row_data(row).map_or_default(|file| file.path);
        session.window.global::<Actions>().invoke_toggle_file_mark(path);
    }
    session.capture("print-files-marked")?;
    // The question before deleting names the marked files, one row each.
    let names = session.window.global::<Printer>().get_marked_file_names();
    session.window.global::<Confirm>().invoke_ask_for_items(
        "Delete files".into(),
        SharedString::new(),
        names,
        ConfirmAction::DeleteFiles,
        SharedString::new(),
        true,
    );
    session.pump(Duration::from_millis(300));
    session.capture("print-files-delete")?;
    session.window.global::<Confirm>().set_open(false);
    session.window.global::<Actions>().invoke_clear_file_marks();
    session.window.global::<Navigation>().set_files_open(false);
    prepared_job(session)?;
    // The console comes first, with Klipper's help list: the live pad on Motion and the fan test on Thermal would fill
    // it with commands.
    for (page, name) in [
        (Page::Console, "console"),
        (Page::Motion, "motion"),
        (Page::Routines, "routines"),
        (Page::Temperature, "temperature"),
        (Page::Filament, "filament"),
        (Page::System, "system"),
        (Page::Updates, "updates"),
        (Page::Settings, "settings"),
    ] {
        session.show_page(page, name)?;
        if page == Page::Filament {
            changer_heads(session)?;
        }
        if page == Page::Temperature {
            heat_tabs(session)?;
        }
        if page == Page::Settings {
            accent_choices(session)?;
        }
        if page == Page::Updates {
            update_dialogs(session)?;
        }
        let has_tuning =
            session.presenter.snapshot().sources.klipper.tuning.get(TuningKey::MaxAccel, "extruder").is_some();
        if page == Page::Motion {
            session.window.global::<Navigation>().set_motion_tab(MotionTab::Tune);
            session.show_page(Page::Motion, "motion-tune")?;
            if has_tuning {
                session.window.global::<Navigation>().set_motion_tab(MotionTab::Expert);
                session.show_page(Page::Motion, "motion-expert")?;
            }
            session.window.global::<Navigation>().set_motion_tab(MotionTab::Axes);
            live_pad(session)?;
        }
        if page == Page::Routines {
            session.open_setup("");
            session.capture("setup-list")?;
            session.window.global::<Navigation>().set_routines_tab(RoutinesTab::Macros);
        }
        if page == Page::Filament && session.presenter.snapshot().status.mmu.is_some() {
            session.window.global::<Navigation>().set_filament_tab(FilamentTab::Gates);
            session.show_page(Page::Filament, "filament-mmu")?;
            unit_pages(session)?;
            mmu_service(session)?;
            mmu_gate(session)?;
            mmu_tools_and_groups(session)?;
            mmu_bypass(session)?;
            mmu_sensors(session)?;
            session.window.global::<Navigation>().set_filament_tab(FilamentTab::Extruder);
            session.show_page(Page::Filament, "filament-extruder")?;
            session.window.global::<Navigation>().set_filament_tab(FilamentTab::Gates);
        }
        if page == Page::Filament && session.presenter.snapshot().status.mmu.is_none() {
            klipper_sensors(session)?;
        }
    }
    changer_pages(session)?;
    messages(session)?;
    macro_prompt(session)?;
    command_running(session)
}

/// Changer › Heads lists the heads of a tool changer (`changer-heads`); without several heads the tab does not exist.
fn changer_heads(session: &mut Session) -> Result<(), String> {
    if session.window.global::<Printer>().get_heads().row_count() < 2 {
        return Ok(());
    }
    session.window.global::<Navigation>().set_changer_tab(ChangerTab::Heads);
    session.show_page(Page::Changer, "changer-heads")?;
    session.window.global::<Navigation>().set_changer_tab(ChangerTab::Tools);
    session.window.global::<Navigation>().set_page(Page::Filament);
    Ok(())
}

/// The tabs of the Changer page, each only where the printer has content for it; none on a printer without a changer
/// (the entry is not there either).
fn changer_pages(session: &mut Session) -> Result<(), String> {
    let (tools, service, sensors) = {
        let printer = session.window.global::<Printer>();
        (printer.get_has_changer_tools(), printer.get_has_changer_service(), printer.get_has_changer_sensors())
    };
    for (tab, present, name) in [
        (ChangerTab::Tools, tools, "changer-tools"),
        (ChangerTab::Service, service, "changer-service"),
        (ChangerTab::Sensors, sensors, "changer-sensors"),
    ] {
        if present {
            session.window.global::<Navigation>().set_changer_tab(tab);
            session.show_page(Page::Changer, name)?;
        }
    }
    session.window.global::<Navigation>().set_changer_tab(ChangerTab::Tools);
    Ok(())
}

/// A command that waits long for its answer: the status bar shows the turning wheel and the command until the answer
/// is there. The fake answers `G4` only after the dwell.
pub(super) fn command_running(session: &mut Session) -> Result<(), String> {
    session.service.send(Command::RunGcode { script: "G4 P2500".into() });
    session.pump(Duration::from_millis(1300));
    if session.window.global::<Printer>().get_running_command() != "G4 P2500" {
        return Err("the status bar does not show the running command".into());
    }
    session.show_page(Page::Print, "command-running")?;
    session.pump(Duration::from_millis(1500));
    if !session.window.global::<Printer>().get_running_command().is_empty() {
        return Err("the status bar still shows the command after its answer".into());
    }
    Ok(())
}

/// The counter leads to what it warns of: an error below newer informations comes into view (`messages-counter`).
fn messages_from_the_counter(session: &mut Session) -> Result<(), String> {
    session.service.send(Command::RunGcode { script: "SET_FAN_SPEED FAN=hidden SPEED=1".into() });
    session.pump(Duration::from_millis(500));
    for note in 1..=8 {
        session.service.send(Command::RunGcode { script: format!("RESPOND TYPE=command MSG=\"Note {note}\"") });
    }
    session.pump(Duration::from_secs(1));
    let printer = session.window.global::<Printer>();
    let target = printer.get_unread_message_id();
    let row = printer.get_messages().iter().position(|message| message.id == target);
    if printer.get_unread_severity() != Severity::Error || row.is_none_or(|row| row < 8) {
        return Err(format!("the counter does not stand for the error below the notes (row {row:?})"));
    }
    let navigation = session.window.global::<Navigation>();
    navigation.invoke_open_messages_at(target, true);
    session.pump(Duration::from_millis(200));
    // The rows are created while drawing.
    session.capture("messages-counter")?;
    if session.window.global::<Navigation>().get_message_target() != -1 {
        return Err("the list did not scroll to the message of the counter".into());
    }
    session.window.global::<Navigation>().invoke_close_messages();
    session.pump(Duration::from_millis(200));
    Ok(())
}

/// An error from a command the printer refuses: first an event in the field of the status bar with the counter, then
/// the flyout, which resets the counter, and after closing it nothing is unread.
pub(super) fn messages(session: &mut Session) -> Result<(), String> {
    session.service.send(Command::RunGcode { script: "SET_FAN_SPEED FAN=missing SPEED=1".into() });
    session.pump(Duration::from_secs(1));
    let printer = session.window.global::<Printer>();
    if printer.get_unread_count() < 1 || !printer.get_status_message_visible() {
        return Err("the status bar shows neither the error nor the counter".into());
    }
    session.capture("messages-event")?;
    let navigation = session.window.global::<Navigation>();
    navigation.invoke_open_messages();
    session.pump(Duration::from_millis(200));
    if session.window.global::<Printer>().get_unread_count() != 0 {
        return Err("the counter is not reset by opening the list".into());
    }
    session.capture("messages")?;
    session.window.global::<Navigation>().invoke_close_messages();
    session.pump(Duration::from_millis(200));
    if session.window.global::<Printer>().get_messages().row_data(0).is_some_and(|message| message.tinted) {
        return Err("the messages still ask for attention after closing the list".into());
    }
    messages_from_the_counter(session)?;
    // The scenes after it should not show this made-up error in the status bar.
    session.presenter.clear_messages();
    session.pump(Duration::from_millis(200));
    Ok(())
}

/// With several units the Gates tab has a page per unit: the tab opens on the unit of the loaded gate, a chevron
/// leads over the unit's boundary; `filament-units-<n>` is page n. Skipped for one unit and with heads (see the
/// scene `toolchanger`).
fn unit_pages(session: &mut Session) -> Result<(), String> {
    let printer = session.window.global::<Printer>();
    let ranges = printer.get_mmu_page_ranges();
    let pages = printer.get_mmu_pages();
    let Some(range) = ranges.row_data(0).filter(|_| ranges.row_count() == 1 && printer.get_heads().row_count() == 0)
    else {
        return Ok(());
    };
    let first = usize::try_from(range.first).unwrap_or_default();
    let unit_of = |page: i32| pages.row_data(first + page as usize).map(|page| page.unit.to_string());
    if (0..range.count).filter_map(unit_of).all(|unit| unit.is_empty()) {
        return Ok(());
    }
    for page in 0..range.count {
        session.window.global::<Navigation>().set_mmu_page(page);
        session.capture(&format!("filament-units-{page}"))?;
    }
    session.window.global::<Navigation>().set_mmu_page(-1);
    Ok(())
}

/// Middle of the XY pad in the 800x480 layout, and how far the finger drags to the right (logical pixels).
const XY_PAD_CENTRE: (f32, f32) = (285.0, 254.0);
const PAD_DRAG: f32 = 90.0;

/// Motion > Pads: the pads, then a drag to the right that must move the head in +X while held.
fn live_pad(session: &mut Session) -> Result<(), String> {
    session.window.global::<Navigation>().set_motion_tab(MotionTab::Pads);
    session.service.send(Command::Home { x: true, y: true, z: true });
    session.wait_until("homed for the pad", |snapshot| snapshot.status.motion.homed.all())?;
    session.capture("motion-pads")?;
    if session.has_reference_layout() {
        let start = session.presenter.snapshot().status.motion.position[0];
        let (x, y) = XY_PAD_CENTRE;
        session.press(x, y);
        session.pointer_move(x + PAD_DRAG, y);
        session.pump(Duration::from_millis(600));
        session.capture("motion-pads-drag")?;
        session.release(x + PAD_DRAG, y);
        session
            .wait_until("the pad moved the head in +X", |snapshot| snapshot.status.motion.position[0] > start + 5.0)?;
    }
    session.window.global::<Navigation>().set_motion_tab(MotionTab::Axes);
    Ok(())
}
