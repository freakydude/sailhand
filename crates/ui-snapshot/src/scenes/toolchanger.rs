//! A tool changer with three heads (fake profile `toolchanger`): the spool in use, the temperature hints, the picker for
//! a tool macro and the prepared file with its further tools; on every profile with a tool changer the head level
//! (`toolchanger-mmu`: heads with a unit of their own; `toolchanger-mixed`: one unit beside direct feeds).

use super::pages::prepared_job;
use crate::session::Session;
use sailhand::{ChangerTab, FilamentTab, HeatTab, MmuDialogs, Navigation, Page, Place, Printer, SpoolPicker};
use sailhand_core::Command;
use slint::ComponentHandle;
use slint::Model;
use std::time::Duration;

/// The button of the row of T2 on Changer › Heads, in the 800x480 layout.
const HEADS_BUTTON_T2: (f32, f32) = (724.0, 319.0);
/// The hint in the tab row: its Initialize button.
const NOTE_BUTTON: (f32, f32) = (550.0, 80.0);
/// The field of the status bar, in the 800x480 layout. When a fault begins, its message lies over the whole field and
/// over the fault chip for a while; field and chip both open the messages.
const STATUS_FIELD: (f32, f32) = (300.0, 20.0);

/// Without a tool changer or without Spoolman the scene is skipped.
pub(super) fn toolchanger(session: &mut Session) -> Result<(), String> {
    session.settle_replies(Duration::from_secs(2));
    let snapshot = session.presenter.snapshot();
    if snapshot.status.toolchanger.is_none() || !snapshot.sources.moonraker.spoolman {
        return Ok(());
    }
    start_state(session)?;
    if snapshot.status.mmu.is_some() {
        return head_level(session);
    }
    session.presenter.request_files();
    session.window.global::<Navigation>().set_files_open(true);
    session.settle_replies(Duration::from_secs(2));
    session.window.global::<Navigation>().set_files_open(false);
    // Off from what the spools recommend, so that both nozzles show the hint.
    for (heater, target) in [("extruder", 190.0), ("extruder1", 260.0)] {
        session.service.send(Command::SetHeaterTarget { heater: heater.into(), target });
    }
    session.pump(Duration::from_secs(1));
    if session.window.global::<Printer>().get_nozzle_head().is_empty() {
        return Err("the status bar should name the head of the nozzle it shows".into());
    }
    session.show_page(Page::Filament, "toolchanger-filament")?;
    session.show_page(Page::Temperature, "toolchanger-temperature")?;

    // Opens like a tap on the spool strip: the spool in use belongs to the tool macro of the mounted head.
    session.window.global::<Navigation>().set_page(Page::Filament);
    if session.window.global::<Printer>().get_spool_tool() < 0 {
        return Err("the spool in use should belong to the tool macro of the mounted head".into());
    }
    session.window.global::<SpoolPicker>().invoke_show_in_use();
    session.settle_replies(Duration::from_secs(2));
    session.capture("toolchanger-spool-picker")?;
    session.window.global::<SpoolPicker>().set_open(false);

    // A tap on T1 in the prepared file's rows: its own tool macro, with the spool it has now.
    session.window.global::<SpoolPicker>().invoke_show_tool(1, 3, "T1".into());
    session.settle_replies(Duration::from_secs(2));
    session.capture("toolchanger-tool-picker")?;
    session.window.global::<SpoolPicker>().set_open(false);

    head_fan(session)?;
    prepared_job(session)?;
    for heater in ["extruder", "extruder1"] {
        session.service.send(Command::SetHeaterTarget { heater: heater.into(), target: 0.0 });
    }
    session.pump(Duration::from_millis(500));
    head_level(session)
}

/// The part fan of the mounted head on Thermal › Fans: the fake gives each head a `fan_generic T<n>_partfan` and has
/// `M106` drive the fan of the active head (viesturz `tool.py` Z.126, `toolchanger.py` Z.837-838). T1 runs at 50 %
/// (`toolchanger-fans`); then the head and the fan go back as they were.
fn head_fan(session: &mut Session) -> Result<(), String> {
    session.service.send(Command::RunMacro { name: "T1".into() });
    session.wait_until("T1 selected", |snapshot| {
        snapshot.status.toolchanger.as_ref().is_some_and(|changer| changer.selected == Some(1))
    })?;
    session.service.send(Command::RunGcode { script: "M106 S127.5".into() });
    session.pump(Duration::from_secs(1));
    let first_fan = session.window.global::<Printer>().get_fans().row_data(0);
    if first_fan.is_none_or(|fan| fan.object != "fan_generic T1_partfan" || (fan.speed - 50.0).abs() > 0.5) {
        return Err("Thermal should list the fan of the mounted head first, at 50 %".into());
    }
    session.window.global::<Navigation>().set_heat_tab(HeatTab::Fans);
    session.show_page(Page::Temperature, "toolchanger-fans")?;
    session.window.global::<Navigation>().set_heat_tab(HeatTab::Heaters);
    session.service.send(Command::RunGcode { script: "M107".into() });
    session.service.send(Command::RunMacro { name: "T0".into() });
    session.wait_until("T0 selected again", |snapshot| {
        snapshot.status.toolchanger.as_ref().is_some_and(|changer| changer.selected == Some(0))
    })
}

/// The plugin is `uninitialized` after the connect and after any rejected command (viesturz `_handle_connect`,
/// `_handle_command_error`). The page names it only where a tool change would
/// fail (`initialize_on` other than `first-use`); then the scene initializes the changer, which the following scenes
/// assume (a head selected, the nozzle of the status bar named).
fn start_state(session: &mut Session) -> Result<(), String> {
    let first_use = session
        .presenter
        .snapshot()
        .status
        .toolchanger
        .as_ref()
        .is_some_and(sailhand_core::sources::toolchanger::ToolchangerStatus::initializes_on_first_use);
    // With `initialize_on: home` the homing of the session has initialized it already; the hook sets the state back.
    session.service.send(Command::RunMacro { name: "FAKE_TOOLCHANGER_STATE STATE=uninitialized".into() });
    session.wait_until("uninitialized", |snapshot| {
        snapshot.status.toolchanger.as_ref().is_some_and(|changer| changer.status == "uninitialized")
    })?;
    session.show_page(Page::Filament, "toolchanger-start")?;
    let noted = !session.window.global::<Printer>().get_changer_note().is_empty();
    if noted == first_use {
        return Err(format!(
            "the note 'not initialized' should show exactly where a change would fail (first use: {first_use})"
        ));
    }
    session.service.send(Command::InitializeToolchanger { recover: false });
    session.wait_until("initialized", |snapshot| {
        snapshot
            .status
            .toolchanger
            .as_ref()
            .is_some_and(sailhand_core::sources::toolchanger::ToolchangerStatus::is_ready)
    })
}

/// The head level: the first tab with a tile per lane of every head, the head tab of the mounted head, and Changer ›
/// Heads, where the heads are picked up and dropped; the deviations of the changer (error with its confirmation, not
/// initialized) and back to ready.
fn head_level(session: &mut Session) -> Result<(), String> {
    // A changer that requires a mounted tool has no `UNSELECT_TOOL`: the mounted head without "Drop".
    let has_drop = session.presenter.snapshot().sources.klipper.has_unselect_tool;
    session.show_page(Page::Filament, if has_drop { "toolchanger-filament-heads" } else { "toolchanger-no-drop" })?;
    if session.window.global::<Printer>().get_heads().row_count() < 2 {
        return Err("a tool changer should give the Filament page a row per head".into());
    }
    if !has_drop {
        return Ok(());
    }
    let reference = session.has_reference_layout();
    if session.presenter.snapshot().status.mmu.is_some() {
        return head_level_with_units(session);
    }

    // Changer › Heads: the head that is not mounted is picked up with the button of its row.
    session.window.global::<Navigation>().set_changer_tab(ChangerTab::Heads);
    session.show_page(Page::Changer, "toolchanger-heads")?;
    if reference {
        session.tap(HEADS_BUTTON_T2.0, HEADS_BUTTON_T2.1);
    } else {
        session.service.send(Command::RunMacro { name: "T2".into() });
    }
    session.wait_until("T2 selected", |snapshot| {
        snapshot.status.toolchanger.as_ref().is_some_and(|changer| changer.selected == Some(2))
    })?;
    session.window.global::<Navigation>().set_changer_tab(ChangerTab::Tools);
    session.show_page(Page::Filament, "toolchanger-filament-selected")?;
    docked_lane_dialog(session)?;

    // The deviations, set through the fake.
    for (state, name) in [("error", "toolchanger-error"), ("uninitialized", "toolchanger-uninitialized")] {
        session.service.send(Command::RunMacro { name: format!("FAKE_TOOLCHANGER_STATE STATE={state}") });
        session.wait_until(state, |snapshot| {
            snapshot.status.toolchanger.as_ref().is_some_and(|changer| changer.status == state)
        })?;
        session.capture(name)?;
        if state == "uninitialized" && session.window.global::<Printer>().get_changer_note().is_empty() {
            // `initialize_on: first-use`: nothing to tell, the next selection initializes by itself.
            break;
        }
        // The status bar opens the messages; the message of the fault leads to the Service tab, where Recover is, and that
        // place lights up for a moment.
        if state == "error" && reference {
            if !session.window.global::<Printer>().get_fault_visible() {
                return Err("the changer error should show as a chip in the status bar".into());
            }
            session.tap(STATUS_FIELD.0, STATUS_FIELD.1);
            session.pump(Duration::from_millis(300));
            if !session.window.global::<Navigation>().get_messages_open() {
                return Err("a tap on the status bar should open the messages".into());
            }
            session.capture("toolchanger-error-messages")?;
            session.jump_to_standing_fault(Place::ChangerService)?;
            // With the 200 ms of `capture` the picture falls on the peak of the second pulse (`Highlight`).
            session.pump(Duration::from_millis(600));
            session.capture("toolchanger-error-jump")?;
            let navigation = session.window.global::<Navigation>();
            if navigation.get_page() != Page::Changer || navigation.get_changer_tab() != ChangerTab::Service {
                return Err("the message of the error should lead to Changer > Service".into());
            }
            navigation.invoke_close_messages();
            navigation.set_page(Page::Filament);
        }
    }
    if reference && !session.window.global::<Printer>().get_changer_note().is_empty() {
        session.tap(NOTE_BUTTON.0, NOTE_BUTTON.1);
    } else {
        session.service.send(Command::InitializeToolchanger { recover: false });
    }
    session.wait_until("ready again", |snapshot| {
        snapshot
            .status
            .toolchanger
            .as_ref()
            .is_some_and(sailhand_core::sources::toolchanger::ToolchangerStatus::is_ready)
    })?;
    session.capture("toolchanger-ready-again")?;
    no_head_mounted(session)
}

/// Heads with a unit of their own: the first tab holds the gates of every unit, the head tab the mounted head; the
/// Changer page has Heads, Tools and Service.
fn head_level_with_units(session: &mut Session) -> Result<(), String> {
    session.window.global::<Navigation>().set_filament_tab(FilamentTab::Gates);
    session.capture("toolchanger-mmu-gates")?;
    // The last page: the second unit, or the direct feeds beside the one unit.
    let last_page = session.window.global::<Printer>().get_mmu_pages().row_count().saturating_sub(1);
    session.window.global::<Navigation>().set_mmu_page(last_page as i32);
    session.capture("toolchanger-mmu-gates-last")?;
    session.window.global::<Navigation>().set_mmu_page(0);
    error_with_unit(session)?;
    session.window.global::<Navigation>().set_filament_tab(FilamentTab::Extruder);
    session.capture("toolchanger-mmu-extruder")?;
    session.window.global::<Navigation>().set_filament_tab(FilamentTab::Gates);
    for (tab, name) in [
        (ChangerTab::Heads, "toolchanger-mmu-heads"),
        (ChangerTab::Tools, "toolchanger-mmu-tools"),
        (ChangerTab::Service, "toolchanger-mmu-service"),
    ] {
        session.window.global::<Navigation>().set_changer_tab(tab);
        session.show_page(Page::Changer, name)?;
    }
    session.window.global::<Navigation>().set_changer_tab(ChangerTab::Tools);
    Ok(())
}

/// A tap on the tile of a head that is not mounted opens its lane's dialog: loading waits, "Pick up T<n>" is offered.
fn docked_lane_dialog(session: &mut Session) -> Result<(), String> {
    session.window.global::<Navigation>().set_filament_tab(FilamentTab::Gates);
    let docked =
        session.window.global::<Printer>().get_mmu_gates().iter().position(|tile| !tile.docked_head.is_empty());
    let Some(row) = docked else {
        return Err("a tool changer alone should have a tile for a head that is not mounted".into());
    };
    session.window.global::<MmuDialogs>().set_gate_row(row as i32);
    session.capture("toolchanger-docked-lane-dialog")?;
    session.window.global::<MmuDialogs>().set_gate_row(-1);
    Ok(())
}

/// `UNSELECT_TOOL` drops the head: no head on the carriage, the Filament page with its empty head tab and the status bar
/// without a nozzle of a mounted head (`toolchanger-no-head`); then T2 is picked up again for the following scenes.
fn no_head_mounted(session: &mut Session) -> Result<(), String> {
    session.service.send(Command::RunGcode { script: "UNSELECT_TOOL".into() });
    session.wait_until("no head mounted", |snapshot| {
        snapshot.status.toolchanger.as_ref().is_some_and(|changer| changer.selected.is_none())
    })?;
    session.show_page(Page::Filament, "toolchanger-no-head")?;
    // With no head mounted every row offers "Select".
    session.window.global::<Navigation>().set_changer_tab(ChangerTab::Heads);
    session.show_page(Page::Changer, "toolchanger-no-head-heads")?;
    // Not initialized and no head: the Service tab of the Changer page with the warning dot on Sensors.
    session.service.send(Command::RunMacro { name: "FAKE_TOOLCHANGER_STATE STATE=uninitialized".into() });
    session.wait_until("uninitialized without head", |snapshot| {
        snapshot.status.toolchanger.as_ref().is_some_and(|changer| changer.status == "uninitialized")
    })?;
    session.window.global::<Navigation>().set_changer_tab(ChangerTab::Service);
    session.show_page(Page::Changer, "toolchanger-no-head-service")?;
    session.window.global::<Navigation>().set_changer_tab(ChangerTab::Tools);
    session.service.send(Command::InitializeToolchanger { recover: false });
    session.wait_until("ready without head", |snapshot| {
        snapshot
            .status
            .toolchanger
            .as_ref()
            .is_some_and(sailhand_core::sources::toolchanger::ToolchangerStatus::is_ready)
    })?;
    session.service.send(Command::RunMacro { name: "T2".into() });
    session.wait_until("T2 selected again", |snapshot| {
        snapshot.status.toolchanger.as_ref().is_some_and(|changer| changer.selected == Some(2))
    })
}

/// The line of the changer's error above the tabs of a head with a unit of its own, the fullest page of the head level
/// (`toolchanger-error-unit`); back to ready afterwards.
fn error_with_unit(session: &mut Session) -> Result<(), String> {
    session.service.send(Command::RunMacro { name: "FAKE_TOOLCHANGER_STATE STATE=error".into() });
    session.wait_until("error", |snapshot| {
        snapshot.status.toolchanger.as_ref().is_some_and(|changer| changer.status == "error")
    })?;
    session.capture("toolchanger-error-unit")?;
    session.service.send(Command::InitializeToolchanger { recover: false });
    session.wait_until("ready again", |snapshot| {
        snapshot
            .status
            .toolchanger
            .as_ref()
            .is_some_and(sailhand_core::sources::toolchanger::ToolchangerStatus::is_ready)
    })
}
