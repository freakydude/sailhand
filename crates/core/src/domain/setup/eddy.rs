//! The Eddy probe helper: its steps in the order in which each finds what it needs, and what they offer.
//!
//! Klipper reads the drive current and the Z heights only when it starts, so the steps build on what is saved
//! ([`prerequisite`]). A Z that was released counts as homed too (`force_move.py` l.118-137): no step may move to a
//! height without homing first.

use super::actions::{
    ActionId, InputId, InputKey, StepDetail, StepInput, StepInputs, StepNote, action, command_action,
};
use super::catalog::{Availability, Helper, HelperId, Prerequisite, Step, StepId, StepKind};
use crate::commands::{Command, SetupEffect};
use crate::sources::PrinterStatus;
use crate::sources::klipper::commands as klipper;
use crate::sources::klipper::{Axis, CentreOf, EddyTap, Leveling, Setup, centre_target, moves, tap_height_fits};

/// The height for the drive current and the start of the paper test (`docs/Eddy_Probe.md` l.380-384).
const WORKING_HEIGHT_MM: f64 = 20.0;
/// The height for the tap steps, within the 3 to 10 mm of the guide.
const TAP_START_HEIGHT_MM: f64 = 5.0;
/// The Z position given to a nozzle that stands about 20 mm above the bed (`docs/Eddy_Probe.md` l.397).
const ASSUMED_Z_MM: f64 = 25.0;
/// `TEMPERATURE_PROBE_CALIBRATE` refuses fewer than 3 samples: `int((TARGET - now) / STEP + .5)` with STEP 2 °C
/// (`temperature_probe.py` l.357-367), so the target lies at least this far above the probe's temperature.
const DRIFT_MIN_RISE_C: f64 = 5.0;

/// Position first, as drive current and paper test need it; then the order of Klipper's guide (`docs/Eddy_Probe.md`).
/// Tap and drift only where Klipper has the commands. Each step saves its own value.
pub(super) fn steps(setup: &Setup) -> Vec<(StepId, StepKind)> {
    let mut steps = vec![
        (StepId::Position, StepKind::Command),
        (StepId::DriveCurrent, StepKind::Command),
        (StepId::ZHeights, StepKind::Mode),
    ];
    if setup.knows_command(klipper::EDDY_TAP_CALIBRATE) {
        steps.push((StepId::TapThreshold, StepKind::Command));
    }
    if setup.eddy_drift && setup.knows_command(klipper::DRIFT_CALIBRATE) {
        steps.push((StepId::Drift, StepKind::Run));
    }
    steps
}

/// What `step` lacks from the steps before it; `None` for the steps of other helpers.
pub(super) fn prerequisite(step: StepId, status: &PrinterStatus) -> Option<Prerequisite> {
    let needs_table = matches!(step, StepId::TapThreshold | StepId::Drift);
    if !needs_table && step != StepId::ZHeights {
        return None;
    }
    let eddy = status.calibration.eddy.as_ref()?;
    if eddy.new_drive_current_waits() {
        Some(Prerequisite::SavedDriveCurrent)
    } else if needs_table && eddy.new_z_heights_wait() {
        Some(Prerequisite::SavedZHeights)
    } else if needs_table && eddy.calibration_points.current.is_none() {
        Some(Prerequisite::ZHeights)
    } else {
        None
    }
}

/// Whether `G28 Z` can work: on an endstop of its own, or on the probe with the Z heights Klipper has read
/// (`docs/Eddy_Probe.md` l.361-412).
fn z_can_home(setup: &Setup, status: &PrinterStatus) -> bool {
    let has_table = || status.calibration.eddy.as_ref().is_some_and(|eddy| eddy.calibration_points.current.is_some());
    !setup.z_homes_by_probe || has_table()
}

pub(super) fn eddy_detail(
    setup: &Setup,
    status: &PrinterStatus,
    helper: &Helper,
    step: &Step,
    inputs: &StepInputs,
    detail: &mut StepDetail,
) {
    let Some(chip) = setup.eddy_probe.as_deref() else { return };
    let send = |id, command| command_action(id, command, false, status);
    let centre = |id, over| send(id, Command::MoveToBedCentre { over });
    let tap = |id, step| send(id, Command::EddyTapCalibrate { step });
    match step.id {
        StepId::Position => position_detail(setup, status, detail),
        StepId::DriveCurrent => {
            detail.actions.push(centre(ActionId::CentreSensor, CentreOf::Sensor));
            detail.actions.push(send(ActionId::DriveCurrent, Command::CalibrateEddyDriveCurrent));
            detail.notes.push(StepNote::DriveCurrentHeight);
        }
        StepId::ZHeights => {
            detail.actions.push(centre(ActionId::CentreNozzle, CentreOf::Nozzle));
            detail.actions.push(centre(ActionId::CentreSensor, CentreOf::Sensor));
            // The Eddy command itself: `CalibrateZ` measures the Z endstop where there is one.
            let mut paper = send(ActionId::PaperTest, Command::EddyCalibrate { chip: chip.to_owned() });
            if !status.motion.homed.z && paper.availability == Availability::Ready {
                paper.availability = Availability::Blocked;
                detail.notes.push(StepNote::PositionFirst);
            }
            detail.actions.push(paper);
            // Tap needs a calibrated threshold; Klipper offers the method only for an Eddy probe (l.1058-1060).
            if status.calibration.eddy.as_ref().is_some_and(|eddy| eddy.tap_threshold.current.is_some()) {
                let script = format!("{} CHIP={chip} MANUAL_METHOD=tap", klipper::EDDY_CALIBRATE);
                detail.actions.push(action(ActionId::TapZHeights, script, SetupEffect::Moves, true, status));
                detail.notes.push(StepNote::TapRisk);
            }
        }
        StepId::TapThreshold => {
            if let Some(leveling) = setup.leveling {
                let script = format!("{}\n{}", klipper::HOME, leveling_command(leveling));
                detail.actions.push(action(ActionId::HomeAndLevel, script, SetupEffect::Moves, false, status));
            }
            push_home_to(ActionId::HomeToTapHeight, TAP_START_HEIGHT_MM, setup, status, detail);
            detail.actions.push(tap(ActionId::TapGuess, EddyTap::Guess));
            detail.actions.push(tap(ActionId::TapRefine, EddyTap::Refine));
            detail.actions.push(tap(ActionId::TapVerify, EddyTap::Verify));
            detail.notes.extend([StepNote::TapRisk, StepNote::TapOrder]);
            if !tap_height_fits(status.motion.live_position[2]) {
                detail.notes.push(StepNote::TapHeightOff);
            }
        }
        StepId::Drift => drift_detail(setup, status, chip, inputs, detail),
        _ => {}
    }
    if matches!(step.availability, Availability::Needs(_)) {
        for action in detail.actions.iter_mut().filter(|action| action.availability == Availability::Ready) {
            action.availability = Availability::Blocked;
        }
        // Why it cannot run says it all.
        detail.notes.clear();
    }
    if step.id != StepId::Position && helper.pending && !status.calibration.drift_running {
        detail.actions.push(command_action(ActionId::SaveConfig, Command::SaveConfig, true, status));
        if step.availability == Availability::Ready {
            detail.notes.push(StepNote::SaveToUse);
        }
    }
}

/// Bring the nozzle about 20 mm above the middle of the bed: by homing where Z can home, else by hand or by the Z
/// keys on a released axis.
fn position_detail(setup: &Setup, status: &PrinterStatus, detail: &mut StepDetail) {
    let can_home = z_can_home(setup, status);
    if can_home {
        push_home_to(ActionId::HomeToWorkingHeight, WORKING_HEIGHT_MM, setup, status, detail);
    }
    if !setup.z_homes_by_probe {
        return;
    }
    let home_xy = Command::Home { x: true, y: true, z: false };
    detail.actions.push(command_action(ActionId::HomeXy, home_xy, false, status));
    if !can_home {
        let centre = Command::MoveToBedCentre { over: CentreOf::Nozzle };
        detail.actions.push(command_action(ActionId::CentreNozzle, centre, false, status));
    }
    detail.notes.push(match (can_home, setup.force_move, status.motion.homed.z) {
        (true, true, _) => StepNote::ReleaseOnlyIfWrong,
        (_, false, _) => StepNote::ReleaseNeedsForceMove,
        (false, true, true) => StepNote::ZNotMeasured,
        (false, true, false) => StepNote::ZCannotHome,
    });
    if setup.force_move {
        let set_z = |id, z| action(id, klipper::set_z_position(z), SetupEffect::Moves, true, status);
        let top = status.motion.axis_maximum[2];
        if top > ASSUMED_Z_MM {
            detail.actions.push(set_z(ActionId::ReleaseZ, top));
        }
        detail.actions.push(set_z(ActionId::SetZ, ASSUMED_Z_MM));
    }
}

/// Homes, then goes up to a safe height, over the middle of the bed and to `height`. Always homes: a released Z counts
/// as homed as well, and its height would be wrong. Missing where Klipper reports no axis range.
fn push_home_to(id: ActionId, height: f64, setup: &Setup, status: &PrinterStatus, detail: &mut StepDetail) {
    let motion = &status.motion;
    let Some(centre) = centre_target(motion, [0.0; 2]) else { return };
    let limits = moves::move_limits(setup, motion);
    let to_height = |z| klipper::move_axes(&moves::move_to(motion, Axis::Z, z, &limits));
    let mut script = vec![
        klipper::HOME.to_owned(),
        to_height(WORKING_HEIGHT_MM),
        klipper::move_axes(&moves::move_xy(motion, centre, &limits)),
    ];
    if height != WORKING_HEIGHT_MM {
        script.push(to_height(height));
    }
    detail.actions.push(action(id, script.join("\n"), SetupEffect::Moves, false, status));
}

fn leveling_command(leveling: Leveling) -> &'static str {
    match leveling {
        Leveling::QuadGantry => klipper::QUAD_GANTRY_LEVEL,
        Leveling::ZTilt => klipper::Z_TILT_ADJUST,
    }
}

fn drift_detail(setup: &Setup, status: &PrinterStatus, chip: &str, inputs: &StepInputs, detail: &mut StepDetail) {
    detail.notes.push(StepNote::DriftSamples);
    if status.calibration.drift_running {
        // Between the paper tests the calibration waits; the commands exist only now (l.369-377).
        let next = klipper::DRIFT_NEXT.to_owned();
        detail.actions.push(action(ActionId::DriftNext, next, SetupEffect::Moves, false, status));
        let complete = klipper::DRIFT_COMPLETE.to_owned();
        detail.actions.push(action(ActionId::DriftComplete, complete, SetupEffect::Moves, false, status));
        detail.actions.push(action(ActionId::DriftAbort, klipper::ABORT.to_owned(), SetupEffect::Moves, false, status));
        return;
    }
    let key = InputKey { helper: HelperId::EddyProbe, step: StepId::Drift, target: None, input: InputId::DriftTarget };
    let input = StepInput {
        id: InputId::DriftTarget,
        value: inputs.0.get(&key).copied(),
        min: status.calibration.drift_temperature.map(|now| (now + DRIFT_MIN_RISE_C).ceil()),
        max: setup.drift_max_temp,
    };
    let script = format!("{} PROBE={chip} TARGET={}", klipper::DRIFT_CALIBRATE, input.value.unwrap_or_default());
    let mut start = action(ActionId::DriftStart, script, SetupEffect::Moves, false, status);
    if !input.is_valid() && start.availability == Availability::Ready {
        start.availability = Availability::NeedsInput;
    }
    detail.actions.push(start);
    detail.inputs.push(input);
}

#[cfg(test)]
mod tests {
    use super::super::actions::{StepAction, step_detail};
    use super::super::catalog::catalog;
    use super::super::results::SetupResults;
    use super::*;
    use crate::sources::klipper::{EddyProbe, KlippyState, PendingSection, PrintState};
    use std::assert_matches;

    fn detail_of(setup: &Setup, status: &PrinterStatus, step: StepId) -> StepDetail {
        let helpers = catalog(setup, status);
        let helper = helpers.iter().find(|helper| helper.id == HelperId::EddyProbe).unwrap();
        let step = helper.steps.iter().find(|candidate| candidate.id == step).unwrap();
        step_detail(setup, status, helper, step, "", &StepInputs::default(), &SetupResults::default())
    }

    fn eddy_setup(commands: &[&str]) -> Setup {
        Setup {
            probe: true,
            eddy_probe: Some("btt".into()),
            known_commands: commands.iter().map(|command| (*command).to_owned()).collect(),
            ..Setup::default()
        }
    }

    fn eddy_status(table: bool, threshold: bool) -> PrinterStatus {
        let mut eddy = EddyProbe { name: "btt".into(), ..EddyProbe::default() };
        eddy.calibration_points.current = table.then_some(12);
        eddy.tap_threshold.current = threshold.then(|| "0.582".to_owned());
        let mut status = PrinterStatus::default();
        status.calibration.eddy = Some(eddy);
        status
    }

    fn eddy_steps(setup: &Setup, status: &PrinterStatus) -> Vec<StepId> {
        let helpers = catalog(setup, status);
        let eddy = helpers.iter().find(|helper| helper.id == HelperId::EddyProbe).unwrap();
        eddy.steps.iter().map(|step| step.id).collect()
    }

    #[test]
    fn the_tap_step_hints_when_the_toolhead_is_outside_the_tap_heights() {
        let setup = eddy_setup(&[klipper::EDDY_TAP_CALIBRATE]);
        let mut status = eddy_status(true, false);
        status.motion.live_position[2] = 20.0;
        assert!(detail_of(&setup, &status, StepId::TapThreshold).notes.contains(&StepNote::TapHeightOff));
        status.motion.live_position[2] = 5.0;
        assert!(!detail_of(&setup, &status, StepId::TapThreshold).notes.contains(&StepNote::TapHeightOff));
    }

    fn keys(detail: &StepDetail) -> Vec<ActionId> {
        detail.actions.iter().map(|action| action.id).collect()
    }

    /// Frank's Voron: Z homes by the probe and the axis is 320 mm high.
    fn probe_homed(table: bool) -> (Setup, PrinterStatus) {
        let mut setup = eddy_setup(&[klipper::EDDY_TAP_CALIBRATE]);
        setup.z_homes_by_probe = true;
        setup.force_move = true;
        let mut status = eddy_status(table, false);
        status.motion.axis_maximum = [300.0, 310.0, 320.0, 0.0];
        (setup, status)
    }

    fn script(detail: &StepDetail, id: ActionId) -> String {
        let action = detail.actions.iter().find(|action| action.id == id).unwrap();
        let Command::SetupScript { script, .. } = &action.command else { panic!("{id:?} sends no script") };
        script.clone()
    }

    fn availability(setup: &Setup, status: &PrinterStatus, step: StepId) -> Availability {
        let helpers = catalog(setup, status);
        let eddy = helpers.iter().find(|helper| helper.id == HelperId::EddyProbe).unwrap();
        eddy.steps.iter().find(|candidate| candidate.id == step).unwrap().availability.clone()
    }

    fn wait_for_save(status: &mut PrinterStatus, option: &str, value: &str) {
        let eddy = status.calibration.eddy.as_mut().unwrap();
        match option {
            "reg_drive_current" => eddy.drive_current.pending = Some(value.to_owned()),
            _ => eddy.calibration_points.pending = Some(1),
        }
        let options = Some(vec![(option.to_owned(), value.to_owned())]);
        status.calibration.pending = vec![PendingSection { section: "probe_eddy_current btt".into(), options }];
    }

    #[test]
    fn position_comes_first_and_tap_and_drift_need_their_commands() {
        let status = eddy_status(true, false);
        let first = [StepId::Position, StepId::DriveCurrent, StepId::ZHeights];
        assert_eq!(eddy_steps(&eddy_setup(&[]), &status), first);
        let mut full = eddy_setup(&[klipper::EDDY_TAP_CALIBRATE, klipper::DRIFT_CALIBRATE]);
        full.eddy_drift = true;
        assert_eq!(eddy_steps(&full, &status), [&first[..], &[StepId::TapThreshold, StepId::Drift]].concat());
        full.eddy_drift = false;
        assert!(!eddy_steps(&full, &status).contains(&StepId::Drift), "no [temperature_probe btt]");
    }

    #[test]
    fn a_z_that_cannot_home_is_released_over_its_whole_way() {
        let (mut setup, mut status) = probe_homed(false);
        let detail = detail_of(&setup, &status, StepId::Position);
        assert_eq!(keys(&detail), [ActionId::HomeXy, ActionId::CentreNozzle, ActionId::ReleaseZ, ActionId::SetZ]);
        assert_eq!(detail.notes, [StepNote::ZCannotHome]);
        let enable = "SET_STEPPER_ENABLE STEPPER=stepper_z";
        assert_eq!(script(&detail, ActionId::ReleaseZ), format!("{enable}\nSET_KINEMATIC_POSITION Z=320 SET_HOMED=Z"));
        assert_eq!(script(&detail, ActionId::SetZ), format!("{enable}\nSET_KINEMATIC_POSITION Z=25 SET_HOMED=Z"));
        assert!(detail.actions[2..].iter().all(|action| action.confirm));
        status.motion.homed.z = true;
        assert_eq!(detail_of(&setup, &status, StepId::Position).notes, [StepNote::ZNotMeasured]);
        setup.force_move = false;
        let without = detail_of(&setup, &status, StepId::Position);
        assert_eq!(keys(&without), [ActionId::HomeXy, ActionId::CentreNozzle]);
        assert_eq!(without.notes, [StepNote::ReleaseNeedsForceMove]);
    }

    #[test]
    fn a_z_that_can_home_is_homed_before_any_move_to_a_height() {
        let (setup, mut status) = probe_homed(true);
        // Released: Klipper reports Z as homed, far from the truth.
        status.motion.homed.z = true;
        status.motion.position[2] = 236.0;
        let detail = detail_of(&setup, &status, StepId::Position);
        assert_eq!(
            keys(&detail),
            [ActionId::HomeToWorkingHeight, ActionId::HomeXy, ActionId::ReleaseZ, ActionId::SetZ]
        );
        let moves_of = |script: &str| -> Vec<String> {
            script.lines().filter(|line| line.starts_with('G') && *line != "G90").map(str::to_owned).collect()
        };
        let moves = moves_of(&script(&detail, ActionId::HomeToWorkingHeight));
        assert_eq!(moves[0], "G28");
        assert!(moves[1].starts_with("G1 Z20 "), "{moves:?}");
        assert!(moves[2].starts_with("G1 X150 Y155 "), "{moves:?}");
        assert_eq!(moves.len(), 3);
        let tap = detail_of(&setup, &status, StepId::TapThreshold);
        let moves = moves_of(&script(&tap, ActionId::HomeToTapHeight));
        assert_eq!(moves[0], "G28");
        assert!(moves[3].starts_with("G1 Z5 "), "{moves:?}");
    }

    #[test]
    fn with_a_z_endstop_z_homes_without_a_table_and_is_never_released() {
        let (mut setup, status) = probe_homed(false);
        setup.z_homes_by_probe = false;
        setup.calibration.z_endstop = true;
        let detail = detail_of(&setup, &status, StepId::Position);
        assert_eq!(keys(&detail), [ActionId::HomeToWorkingHeight]);
        assert!(detail.notes.is_empty());
    }

    #[test]
    fn the_paper_test_measures_the_eddy_probe_beside_a_z_endstop_too() {
        let (mut setup, mut status) = probe_homed(false);
        setup.z_homes_by_probe = false;
        setup.calibration.z_endstop = true;
        let paper = |status: &PrinterStatus| {
            let detail = detail_of(&setup, status, StepId::ZHeights);
            detail.actions.into_iter().find(|action| action.id == ActionId::PaperTest).unwrap()
        };
        assert_eq!(paper(&status).availability, Availability::Blocked, "Klipper refuses TESTZ");
        status.motion.homed.z = true;
        assert_eq!(paper(&status).availability, Availability::Ready);
        assert_eq!(paper(&status).command, Command::EddyCalibrate { chip: "btt".into() });
    }

    #[test]
    fn a_step_waits_until_what_it_builds_on_is_saved() {
        let (setup, mut status) = probe_homed(false);
        assert_eq!(availability(&setup, &status, StepId::ZHeights), Availability::Ready);
        assert_eq!(availability(&setup, &status, StepId::TapThreshold), Availability::Needs(Prerequisite::ZHeights));

        status.calibration.eddy.as_mut().unwrap().drive_current_in_use = Some(15.0);
        wait_for_save(&mut status, "reg_drive_current", "15");
        assert_eq!(availability(&setup, &status, StepId::ZHeights), Availability::Ready, "the one in use");
        wait_for_save(&mut status, "reg_drive_current", "16");
        for step in [StepId::ZHeights, StepId::TapThreshold] {
            assert_eq!(availability(&setup, &status, step), Availability::Needs(Prerequisite::SavedDriveCurrent));
        }
        let locked = detail_of(&setup, &status, StepId::ZHeights);
        assert_eq!(locked.actions.last().unwrap().id, ActionId::SaveConfig);
        let ready = |action: &&StepAction| action.availability == Availability::Ready;
        assert_eq!(locked.actions.iter().filter(ready).count(), 1, "only saving is left");
        assert!(detail_of(&setup, &status, StepId::DriveCurrent).notes.contains(&StepNote::SaveToUse));

        let (setup, mut status) = probe_homed(true);
        assert_eq!(availability(&setup, &status, StepId::TapThreshold), Availability::Ready);
        wait_for_save(&mut status, "calibrate", "0.5:3000000");
        assert_eq!(availability(&setup, &status, StepId::ZHeights), Availability::Ready);
        assert_eq!(
            availability(&setup, &status, StepId::TapThreshold),
            Availability::Needs(Prerequisite::SavedZHeights)
        );
        status.calibration.eddy.as_mut().unwrap().table_shift = Some(-0.05);
        assert_eq!(availability(&setup, &status, StepId::TapThreshold), Availability::Ready, "only a babystep");
    }

    #[test]
    fn a_print_locks_before_a_missing_step_does() {
        let (setup, mut status) = probe_homed(false);
        status.klippy_state = KlippyState::Ready;
        status.job.state = PrintState::Printing;
        assert_matches!(availability(&setup, &status, StepId::TapThreshold), Availability::Locked(_));
    }

    #[test]
    fn z_heights_offer_tap_only_with_a_threshold() {
        let setup = eddy_setup(&[]);
        let paper = detail_of(&setup, &eddy_status(true, false), StepId::ZHeights);
        assert_eq!(keys(&paper), [ActionId::CentreNozzle, ActionId::CentreSensor, ActionId::PaperTest]);
        let tap = detail_of(&setup, &eddy_status(true, true), StepId::ZHeights);
        let Command::SetupScript { script, .. } = &tap.actions[3].command else { panic!() };
        assert_eq!(script, "PROBE_EDDY_CURRENT_CALIBRATE CHIP=btt MANUAL_METHOD=tap");
        assert!(tap.notes.contains(&StepNote::TapRisk));
    }

    #[test]
    fn drift_starts_with_a_target_far_enough_above_the_probe_and_then_waits_for_next() {
        let mut setup = eddy_setup(&[klipper::DRIFT_CALIBRATE]);
        setup.eddy_drift = true;
        setup.drift_max_temp = Some(120.0);
        let mut status = eddy_status(true, false);
        status.calibration.drift_temperature = Some(30.2);
        let detail = detail_of(&setup, &status, StepId::Drift);
        assert_eq!(detail.inputs[0].min, Some(36.0), "3 samples at 2 °C steps");
        assert_eq!(detail.inputs[0].max, Some(120.0));
        assert_eq!(detail.actions[0].availability, Availability::NeedsInput);

        let mut inputs = StepInputs::default();
        let key =
            InputKey { helper: HelperId::EddyProbe, step: StepId::Drift, target: None, input: InputId::DriftTarget };
        inputs.0.insert(key, 70.0);
        let helpers = catalog(&setup, &status);
        let eddy = helpers.iter().find(|helper| helper.id == HelperId::EddyProbe).unwrap();
        let step = eddy.steps.iter().find(|step| step.id == StepId::Drift).unwrap();
        let detail = step_detail(&setup, &status, eddy, step, "", &inputs, &SetupResults::default());
        let Command::SetupScript { script, .. } = &detail.actions[0].command else { panic!() };
        assert_eq!(script, "TEMPERATURE_PROBE_CALIBRATE PROBE=btt TARGET=70");
        assert_eq!(detail.actions[0].availability, Availability::Ready);

        status.calibration.drift_running = true;
        let running = step_detail(&setup, &status, eddy, step, "", &inputs, &SetupResults::default());
        assert_eq!(keys(&running), [ActionId::DriftNext, ActionId::DriftComplete, ActionId::DriftAbort]);
        assert!(running.inputs.is_empty());
    }
}
