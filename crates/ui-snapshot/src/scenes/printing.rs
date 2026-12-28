//! A running print: layer pause, objects, errors and the status bar.

use super::STATUS_BAR_LIGHT;
use super::ask;
use super::temperature::{nozzle_history, temperature_leads_to_heaters};
use crate::session::Session;
use sailhand::{
    Actions, ChangerTab, Confirm, ConfirmAction, MmuDialogs, MotionTab, Navigation, Page, Printer, RoutinesTab,
};
use sailhand_core::Command;
use sailhand_core::domain::load_path;
use sailhand_core::sources::klipper::PrintState;
use slint::{ComponentHandle, Model};
use std::time::Duration;

/// The second and the third tile of the action bar while printing: Pause at layer and Objects, or Objects alone on a
/// printer without Mainsail's macros for the layer pause (800x480, no fitting).
const SECOND_ACTION: (f32, f32) = (740.0, 204.0);

const THIRD_ACTION: (f32, f32) = (740.0, 308.0);

/// The main button of the layer pause dialog.
const LAYER_PAUSE_BUTTON: (f32, f32) = (560.0, 350.0);

/// How far ahead the scene plans a pause first, so that it shows without pausing.
const PLANNED_LAYERS_AHEAD: i32 = 40;

/// In the Objects dialog: the fake's BENCHY_1 on the bed map (centre 200/160 mm on a 300 mm bed, map at 96/128 with
/// 268 px), the Exclude button and the close cross (800x480).
const MAP_BENCHY_1: (f32, f32) = (275.0, 253.0);

const EXCLUDE_BUTTON: (f32, f32) = (560.0, 432.0);

const CLOSE_OBJECTS_BUTTON: (f32, f32) = (752.0, 92.0);

/// A place the Exclude button covers while the dialog is open, where the print page behind it has nothing to tap: the
/// gap between the job and the action column.
const EXCLUDE_BUTTON_OVER_GAP: (f32, f32) = (684.0, 432.0);

/// With Happy Hare Changer > Tools compares the tools with the file being printed.
pub(super) fn tools_match_the_job(session: &mut Session) -> Result<(), String> {
    if session.presenter.snapshot().status.happy_hare().is_none() {
        return Ok(());
    }
    session.window.global::<Navigation>().set_changer_tab(ChangerTab::Tools);
    session.show_page(Page::Changer, "changer-mmu-tools-match")?;
    if session.window.global::<Printer>().get_mmu_match_file().is_empty() {
        return Err("the Tools tab does not compare with the file being printed".into());
    }
    tool_compare(session)?;
    Ok(())
}

/// T0 of the file mapped to the ABS of gate 3 for a moment: its dialog compares file and gate, then the map is reset.
fn tool_compare(session: &mut Session) -> Result<(), String> {
    let tool_0_gate = |snapshot: &sailhand_core::Snapshot| {
        snapshot.status.mmu.as_ref().and_then(|mmu| mmu.tool_to_gate.first().copied())
    };
    session.window.global::<Actions>().invoke_mmu_map_tool(0, 3);
    session.wait_until("T0 on gate 3", |snapshot| tool_0_gate(snapshot) == Some(3))?;
    session.window.global::<MmuDialogs>().set_tool(0);
    session.show_page(Page::Changer, "changer-mmu-tool-compare")?;
    session.window.global::<MmuDialogs>().set_tool(-1);
    session.window.global::<MmuDialogs>().set_tool_gate(0);
    session.show_page(Page::Changer, "changer-mmu-tool-gate-compare")?;
    session.window.global::<MmuDialogs>().set_tool_gate(-1);
    let tool = session.window.global::<Printer>().get_mmu_tools().row_data(0).unwrap_or_default();
    session.window.global::<Actions>().invoke_mmu_map_tool(0, 0);
    session.wait_until("T0 back on gate 0", |snapshot| tool_0_gate(snapshot) == Some(0))?;
    if !tool.material_differs {
        return Err("T0 on the ABS of gate 3 does not fit, but its dialog marks no material".into());
    }
    Ok(())
}

/// Happy Hare loads the tool when a print starts; the fake leaves that to its commands, so the scene loads the selected
/// gate first. A print with the filament still in the gate is a state no printer shows.
pub(super) fn load_selected_gate(session: &mut Session) -> Result<(), String> {
    let snapshot = session.presenter.snapshot();
    let Some(mmu) = snapshot.status.happy_hare() else {
        return Ok(());
    };
    if mmu.gate < 0 || mmu.filament_pos == load_path::LOADED {
        return Ok(());
    }
    session.service.send(Command::MmuLoad);
    session.wait_until("filament loaded to the nozzle", |snapshot| {
        snapshot.status.happy_hare().is_some_and(|mmu| mmu.filament_pos == load_path::LOADED)
    })
}

/// `M117` shows as the caption of the job thumbnail; an empty `M117` clears it again.
fn display_message(session: &mut Session) -> Result<(), String> {
    const MESSAGE: &str = "Part 2 of 3: lid with hinge. Check the first layer of the brim";
    session.window.global::<Navigation>().set_page(Page::Print);
    session.service.send(Command::RunGcode { script: format!("M117 {MESSAGE}") });
    session.wait_until("display message set", |snapshot| snapshot.status.job.display_message == MESSAGE)?;
    session.pump(Duration::from_millis(300));
    session.capture("print-message")?;
    session.service.send(Command::RunGcode { script: "M117".into() });
    session.wait_until("display message cleared", |snapshot| snapshot.status.job.display_message.is_empty())?;
    session.pump(Duration::from_millis(300));
    if !session.window.global::<Printer>().get_display_message().is_empty() {
        return Err("display-message still set after an empty M117".into());
    }
    Ok(())
}

/// A step of the Bed mesh helper during a print; a printer without a bed mesh shows the helper list.
fn open_locked_step(session: &mut Session, step: &str) {
    if session.presenter.snapshot().sources.klipper.calibration.bed_mesh {
        session.open_setup(&format!("bed_mesh/{step}/"));
    } else {
        session.open_setup("");
    }
}

pub(super) fn printing(session: &mut Session) -> Result<(), String> {
    load_selected_gate(session)?;
    let picture_before = session.print_picture();
    session.service.send(Command::StartPrint { filename: "benchy.gcode".into() });
    session.wait_until("print running", |snapshot| {
        snapshot.status.job.state == PrintState::Printing && snapshot.status.job.progress > 0.005
    })?;
    session.pump(Duration::from_secs(1));
    session.wait_for_new_picture(&picture_before)?;
    session.show_page(Page::Print, "print-printing")?;
    tools_match_the_job(session)?;
    temperature_leads_to_heaters(session)?;
    nozzle_history(session)?;
    flowguard_stress(session)?;
    session.show_page(Page::Temperature, "temperature-printing")?;
    session.show_page(Page::System, "system-printing")?;
    // The page opens on Tune, Axes only shows the values; the Setup tab stays open with its moving steps locked.
    session.show_page(Page::Motion, "motion-printing")?;
    session.window.global::<Navigation>().set_watch_axes(true);
    session.capture("motion-printing-axes")?;
    session.window.global::<Navigation>().set_motion_tab(MotionTab::Pads);
    session.capture("motion-printing-pads")?;
    session.window.global::<Navigation>().set_motion_tab(MotionTab::Axes);
    session.window.global::<Navigation>().set_watch_axes(false);
    open_locked_step(session, "home");
    session.capture("routines-printing")?;
    session.window.global::<Navigation>().set_routines_tab(RoutinesTab::Macros);

    display_message(session)?;
    pause_at_next_layer(session)?;
    session.capture("print-paused")?;
    // Jogging stays possible, homing, leveling and motors off do not (the paused print resumes from its position).
    if !session.window.global::<Printer>().get_position_locked() {
        return Err("position-locked off while the print is paused".into());
    }
    session.show_page(Page::Motion, "motion-paused")?;
    // The paused print keeps its position: Home is locked in the list, the profiles can still be looked at.
    open_locked_step(session, "mesh_profiles");
    session.capture("setup-locked")?;
    session.window.global::<Navigation>().set_routines_tab(RoutinesTab::Macros);
    // The pad stops at the height of the paused print.
    session.window.global::<Navigation>().set_motion_tab(MotionTab::Pads);
    session.capture("motion-paused-pads")?;
    session.window.global::<Navigation>().set_motion_tab(MotionTab::Axes);
    session.show_page(Page::Filament, "printing-paused-filament")?;
    session.window.global::<Navigation>().set_page(Page::Print);
    session.service.send(Command::ResumePrint);
    session.wait_until("print resumed", |snapshot| snapshot.status.job.state == PrintState::Printing)?;
    session.pump(Duration::from_millis(300));
    exclude_object(session)?;
    super::prompt::happy_hare_pause_notice(session)?;
    ask(session, "Cancel print", "The print stops and cannot be resumed.", ConfirmAction::CancelPrint, "");
    session.capture("confirm-cancel")?;
    session.window.global::<Confirm>().invoke_execute();
    session.wait_until("print cancelled", |snapshot| snapshot.status.job.state == PrintState::Cancelled)?;
    wait_for_end_time(session)?;
    // The height the job reached stays beside the object height, though the cancel macro lifts the head.
    if !session.window.global::<Printer>().get_print_heights().contains(" / ") {
        return Err("the cancelled job does not show the height it reached".into());
    }
    session.capture("print-cancelled")?;
    clear_print(session)?;
    print_error(session)
}

/// The Clear tile takes the ended print off the page: Klipper is in standby again and the recent files show.
fn clear_print(session: &mut Session) -> Result<(), String> {
    session.window.global::<Actions>().invoke_clear_print();
    session.wait_until("print cleared", |snapshot| snapshot.status.job.state == PrintState::Standby)?;
    session.pump(Duration::from_millis(300));
    if !session.window.global::<Printer>().get_filename().is_empty() {
        return Err("the print page still shows the cleared job".into());
    }
    session.show_page(Page::Print, "print-cleared")
}

/// A pause planned layers ahead shows at its tile in the action bar and in the dialog (the fake has Mainsail's macros and their
/// variables). The dialog's main button then plans a pause at the next layer, and the fake pauses there. Another
/// layout sends the command instead of tapping.
pub(super) fn pause_at_next_layer(session: &mut Session) -> Result<(), String> {
    let current = session.window.global::<Printer>().get_current_layer();
    let ahead = u32::try_from(current + PLANNED_LAYERS_AHEAD).unwrap_or_default();
    session.service.send(Command::PauseAtLayer { layer: ahead });
    session.wait_until("pause planned ahead", |snapshot| {
        snapshot.status.layer_pause_plan.is_some_and(|plan| plan.at_layer == Some(ahead))
    })?;
    session.pump(Duration::from_secs(1));
    session.capture("print-pause-planned")?;
    if session.has_reference_layout() {
        let (x, y) = SECOND_ACTION;
        session.tap(x, y);
        session.capture("layer-pause")?;
        let (x, y) = LAYER_PAUSE_BUTTON;
        session.tap(x, y);
    } else {
        // Not `PauseAtLayer` with the shown layer + 1: the print may have reached that layer meanwhile, and the core
        // refuses it. This is the macro the core picks for the next layer; it cannot miss a layer change.
        session.service.send(Command::RunGcode { script: "SET_PAUSE_NEXT_LAYER ENABLE=1".into() });
    }
    session.wait_until("paused at the next layer", |snapshot| snapshot.status.job.state == PrintState::Paused)?;
    session.pump(Duration::from_secs(1));
    Ok(())
}

/// The end of a job comes from the history, which the service reads once the job has ended.
pub(super) fn wait_for_end_time(session: &mut Session) -> Result<(), String> {
    for _ in 0..40 {
        if !session.window.global::<Printer>().get_ended().is_empty() {
            return Ok(());
        }
        session.pump(Duration::from_millis(100));
    }
    Err("the end of the job did not arrive from the history".into())
}

/// A print that Klipper stops with an error (the fake's `FAKE_PRINT_ERROR`).
pub(super) fn print_error(session: &mut Session) -> Result<(), String> {
    let picture_before = session.print_picture();
    session.service.send(Command::StartPrint { filename: "benchy.gcode".into() });
    session.wait_until("print running again", |snapshot| snapshot.status.job.state == PrintState::Printing)?;
    session.service.send(Command::RunGcode { script: "FAKE_PRINT_ERROR".into() });
    session.wait_until("print failed", |snapshot| snapshot.status.job.state == PrintState::Error)?;
    wait_for_end_time(session)?;
    session.wait_for_new_picture(&picture_before)?;
    session.capture("print-error")
}

/// Puts the fake's feedback under stress (`FAKE_MMU_TANGLE`) and takes it back after the picture: with a proportional
/// sensor until tangle prevention boosts the gear current (`print-tangle-boost`), with a switch buffer until its
/// switch is pressed, with an encoder until its headroom is half used (`print-flowguard-stress`). Skipped without
/// anything FlowGuard watches.
pub(super) fn flowguard_stress(session: &mut Session) -> Result<(), String> {
    let watched = |snapshot: &sailhand_core::Snapshot| {
        snapshot.status.mmu.as_ref().is_some_and(|mmu| mmu.flowguard.is_some() || mmu.encoder_headroom.is_some())
    };
    if !watched(&session.presenter.snapshot()) {
        return Ok(());
    }
    let proportional = session
        .presenter
        .snapshot()
        .status
        .mmu
        .as_ref()
        .and_then(|mmu| mmu.flowguard.as_ref())
        .is_some_and(|flowguard| flowguard.tangle_threshold.is_some());
    let stressed = |snapshot: &sailhand_core::Snapshot| {
        snapshot.status.mmu.as_ref().is_some_and(|mmu| {
            let flowguard = mmu.flowguard.as_ref();
            flowguard.is_some_and(|flowguard| flowguard.boosting || flowguard.level != 0.0)
                || mmu.encoder_headroom.is_some_and(|encoder| encoder.headroom < encoder.detection_length / 2.0)
        })
    };
    session.service.send(Command::RunGcode { script: "FAKE_MMU_TANGLE BOOST=1".into() });
    session.wait_until("feedback under stress", stressed)?;
    session.show_page(Page::Print, if proportional { "print-tangle-boost" } else { "print-flowguard-stress" })?;
    session.service.send(Command::RunGcode { script: "FAKE_MMU_TANGLE BOOST=0".into() });
    session.wait_until("stress released", |snapshot| !stressed(snapshot))
}

/// Excludes one object of the print and checks that the Objects dialog data follows. In the reference layout it opens
/// the dialog, selects the object on the bed map and taps Exclude; another layout sends the command. Skipped without
/// the module.
pub(super) fn exclude_object(session: &mut Session) -> Result<(), String> {
    if session.presenter.snapshot().status.print_objects.is_empty() {
        return Ok(());
    }
    if session.has_reference_layout() {
        let printer = session.window.global::<Printer>();
        let plans_pause = printer.get_layer_pause_next() || printer.get_layer_pause_at();
        let objects_button = if plans_pause { THIRD_ACTION } else { SECOND_ACTION };
        for (x, y) in [objects_button, MAP_BENCHY_1] {
            session.tap(x, y);
        }
        session.capture("print-objects-map")?;
        status_bar_cancels_the_dialog(session)?;
        for (x, y) in [objects_button, MAP_BENCHY_1, EXCLUDE_BUTTON] {
            session.tap(x, y);
        }
    } else {
        session.service.send(Command::ExcludeObject { name: "BENCHY_1".into() });
    }
    session.wait_until("object excluded", |snapshot| {
        snapshot.status.print_objects.iter().any(|object| object.name == "BENCHY_1" && object.excluded)
    })?;
    session.pump(Duration::from_secs(1));
    let items = session.window.global::<Printer>().get_print_objects();
    let excluded: Vec<String> = (0..items.row_count())
        .filter_map(|row| items.row_data(row))
        .filter(|item| item.excluded)
        .map(|item| item.name.to_string())
        .collect();
    if excluded != ["BENCHY_1"] {
        return Err(format!("Printer.print-objects shows excluded {excluded:?}, expected [\"BENCHY_1\"]"));
    }
    session.capture("print-objects-excluded")?;
    if session.has_reference_layout() {
        let (x, y) = CLOSE_OBJECTS_BUTTON;
        session.tap(x, y);
    }
    Ok(())
}

/// A tap on the status bar cancels the open Objects dialog with BENCHY_1 selected: the light panel opens, and a tap
/// where Exclude was reaches the print page instead.
pub(super) fn status_bar_cancels_the_dialog(session: &mut Session) -> Result<(), String> {
    let (x, y) = STATUS_BAR_LIGHT;
    session.tap(x, y);
    let navigation = session.window.global::<Navigation>();
    if !navigation.get_light_open() {
        return Err("a tap on the light symbol did not open the light panel".into());
    }
    navigation.set_light_open(false);
    let (x, y) = EXCLUDE_BUTTON_OVER_GAP;
    session.tap(x, y);
    session.pump(Duration::from_secs(1));
    if session.presenter.snapshot().status.print_objects.iter().any(|object| object.excluded) {
        return Err("the Objects dialog stayed open after a tap on the status bar".into());
    }
    Ok(())
}
