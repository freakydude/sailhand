//! The hardware check: endstops, each stepper's buzz, the probe's pin and the accelerometers. It only looks; nothing
//! of it waits for `SAVE_CONFIG` (`docs/Config_checks.md` l.59-112, `docs/BLTouch.md` l.53-72).

use super::actions::{ActionId, StepDetail, StepNote, action, subject_action};
use super::catalog::{HelperId, StepId};
use super::results::{ResultKey, StepResult};
use crate::commands::SetupEffect;
use crate::sources::PrinterStatus;
use crate::sources::klipper::commands::{self as klipper, parameter_value};
use crate::sources::klipper::{ProbeKind, Setup, accelerometer_query};

/// How Klipper reports an endstop or the probe (`query_endstops.py` l.40-41, `probe.py` l.83).
const OPEN: &str = "open";
const TRIGGERED: &str = "TRIGGERED";
/// The answer of `QUERY_PROBE`, `probe: open` (`probe.py` l.83); also the name of its value.
const PROBE_ANSWER: &str = "probe: ";
pub const PROBE_VALUE: &str = "probe";
/// Extruders and extruder steppers; the others are the rails' steppers.
const EXTRUDER_PREFIX: &str = "extruder";
/// The `COMMAND=` of `BLTOUCH_DEBUG` the guide's test uses (`bltouch.py` l.18-23, `docs/BLTouch.md` l.53-72).
const BLTOUCH_PIN_COMMANDS: [(ActionId, &str); 3] =
    [(ActionId::PinDown, "pin_down"), (ActionId::PinUp, "pin_up"), (ActionId::TouchMode, "touch_mode")];

pub(super) fn hardware_detail(setup: &Setup, status: &PrinterStatus, step: StepId, detail: &mut StepDetail) {
    match step {
        StepId::Endstops => {
            let query = klipper::QUERY_ENDSTOPS.to_owned();
            detail.actions.push(action(ActionId::QueryEndstops, query, SetupEffect::Quiet, false, status));
            detail.notes.push(StepNote::EndstopsByHand);
            if setup.z_homes_by_probe && setup.probe_kind == Some(ProbeKind::LoadCell) {
                detail.notes.push(StepNote::EndstopsNotLoadCellProbe);
            }
        }
        StepId::Steppers => {
            // No answer line, no homing; it switches the motor on and back (`force_move.py` l.93-106).
            for stepper in &setup.steppers {
                let script = format!("{} STEPPER={}", klipper::STEPPER_BUZZ, parameter_value(stepper));
                detail.actions.push(subject_action(ActionId::Buzz, stepper, script, SetupEffect::Moves, status));
            }
            detail.notes.push(StepNote::BuzzMidway);
            if setup.steppers.iter().any(|stepper| stepper.starts_with(EXTRUDER_PREFIX)) {
                detail.notes.push(StepNote::BuzzNoFilament);
            }
        }
        StepId::ProbeCheck => probe_check_detail(setup.probe_kind, status, detail),
        StepId::Accelerometer => {
            for chip in &setup.accelerometers {
                let query = accelerometer_query(chip);
                detail.actions.push(subject_action(
                    ActionId::QueryAccelerometer,
                    chip,
                    query,
                    SetupEffect::Quiet,
                    status,
                ));
            }
        }
        _ => {}
    }
}

/// `QUERY_PROBE`, and with a BLTouch the pin commands of its test; they move the pin, so a print locks them.
fn probe_check_detail(kind: Option<ProbeKind>, status: &PrinterStatus, detail: &mut StepDetail) {
    let Some(kind) = kind.filter(|kind| kind.answers_query()) else { return };
    if kind == ProbeKind::BlTouch {
        for (id, command) in BLTOUCH_PIN_COMMANDS {
            let script = format!("{} COMMAND={command}", klipper::BLTOUCH_DEBUG);
            detail.actions.push(action(id, script, SetupEffect::Moves, false, status));
        }
        detail.notes.push(StepNote::BlTouchOrder);
    }
    let query = klipper::QUERY_PROBE.to_owned();
    detail.actions.push(action(ActionId::QueryProbe, query, SetupEffect::Quiet, false, status));
}

/// The raw line of `QUERY_ENDSTOPS`, without `// `: `stepper_x:open stepper_z:TRIGGERED` (`query_endstops.py`
/// l.34-42); each endstop by the name its rail registered (`stepper.py` l.338-339, l.434-441).
pub(super) fn endstops_result(lines: &[&str], now: i64) -> Option<(ResultKey, StepResult)> {
    let values = lines.iter().find_map(|line| endstop_states(line))?;
    let key = ResultKey { helper: HelperId::HardwareCheck, step: StepId::Endstops, target: None };
    Some((key, StepResult { at: now, section: None, values }))
}

fn endstop_states(line: &str) -> Option<Vec<(String, String)>> {
    let states: Option<Vec<(String, String)>> = line
        .split_whitespace()
        .map(|part| {
            let (name, state) = part.rsplit_once(':')?;
            [OPEN, TRIGGERED].contains(&state).then(|| (name.to_owned(), state.to_owned()))
        })
        .collect();
    states.filter(|states| !states.is_empty())
}

/// `probe: open` or `probe: TRIGGERED` (`probe.py` l.77-83).
pub(super) fn probe_query_result(lines: &[&str], now: i64) -> Option<(ResultKey, StepResult)> {
    let state = lines.iter().find_map(|line| line.strip_prefix(PROBE_ANSWER)).map(str::trim)?;
    [OPEN, TRIGGERED].contains(&state).then(|| {
        let key = ResultKey { helper: HelperId::HardwareCheck, step: StepId::ProbeCheck, target: None };
        let values = vec![(PROBE_VALUE.to_owned(), state.to_owned())];
        (key, StepResult { at: now, section: None, values })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{Command, CommandError};
    use crate::domain::setup::{Availability, action_key, find_action};
    use crate::sources::klipper::{KlippyState, PrintState};

    fn setup() -> Setup {
        Setup {
            endstops: true,
            steppers: vec!["stepper_x".into(), "extruder".into(), "extruder_stepper belt".into()],
            probe_kind: Some(ProbeKind::BlTouch),
            accelerometers: vec!["adxl345".into(), "lis2dw toolhead".into()],
            ..Setup::default()
        }
    }

    fn detail(setup: &Setup, status: &PrinterStatus, step: StepId) -> StepDetail {
        let mut detail = StepDetail::default();
        hardware_detail(setup, status, step, &mut detail);
        detail
    }

    fn script(detail: &StepDetail, key: &str) -> String {
        let Command::SetupScript { script, .. } = &find_action(detail, key).unwrap().command else { panic!() };
        script.clone()
    }

    #[test]
    fn z_on_a_load_cell_probe_is_noted_as_unreadable_by_the_endstop_query() {
        let notes = |setup: &Setup| detail(setup, &PrinterStatus::default(), StepId::Endstops).notes;
        let load_cell = Setup { probe_kind: Some(ProbeKind::LoadCell), z_homes_by_probe: true, ..setup() };
        assert_eq!(notes(&load_cell), [StepNote::EndstopsByHand, StepNote::EndstopsNotLoadCellProbe]);
        let bltouch = Setup { z_homes_by_probe: true, ..setup() };
        assert_eq!(notes(&bltouch), [StepNote::EndstopsByHand]);
    }

    #[test]
    fn each_stepper_buzzes_by_its_full_section_name() {
        let detail = detail(&setup(), &PrinterStatus::default(), StepId::Steppers);
        let keys: Vec<String> = detail.actions.iter().map(action_key).collect();
        assert_eq!(keys, ["buzz:stepper_x", "buzz:extruder", "buzz:extruder_stepper belt"]);
        assert_eq!(script(&detail, "buzz:extruder_stepper belt"), "STEPPER_BUZZ STEPPER=\"extruder_stepper belt\"");
        assert!(find_action(&detail, "buzz").is_none(), "a buzz needs its stepper");
        assert_eq!(detail.notes, [StepNote::BuzzMidway, StepNote::BuzzNoFilament]);
    }

    #[test]
    fn a_print_locks_the_buzz_and_the_pin_but_not_the_queries() {
        let mut status = PrinterStatus { klippy_state: KlippyState::Ready, ..PrinterStatus::default() };
        status.job.state = PrintState::Paused;
        let buzz = detail(&setup(), &status, StepId::Steppers);
        assert_eq!(
            find_action(&buzz, "buzz:stepper_x").unwrap().availability,
            Availability::Locked(CommandError::PrintNeedsPosition)
        );
        let probe = detail(&setup(), &status, StepId::ProbeCheck);
        let locked = |key| find_action(&probe, key).unwrap().availability != Availability::Ready;
        assert!(locked("pin_down") && locked("touch_mode"));
        assert!(!locked("query_probe"));
        let endstops = detail(&setup(), &status, StepId::Endstops);
        assert_eq!(endstops.actions[0].availability, Availability::Ready);
    }

    #[test]
    fn a_bltouch_gets_its_pin_commands_and_a_plain_probe_only_the_query() {
        let bltouch = detail(&setup(), &PrinterStatus::default(), StepId::ProbeCheck);
        assert_eq!(script(&bltouch, "touch_mode"), "BLTOUCH_DEBUG COMMAND=touch_mode");
        assert_eq!(bltouch.notes, [StepNote::BlTouchOrder]);
        let plain = Setup { probe_kind: Some(ProbeKind::Probe), ..setup() };
        let detail = detail(&plain, &PrinterStatus::default(), StepId::ProbeCheck);
        assert_eq!(detail.actions.iter().map(|action| action.id).collect::<Vec<_>>(), [ActionId::QueryProbe]);
    }

    #[test]
    fn each_accelerometer_is_queried_on_its_own() {
        let detail = detail(&setup(), &PrinterStatus::default(), StepId::Accelerometer);
        assert_eq!(script(&detail, "query_accelerometer:adxl345"), "ACCELEROMETER_QUERY");
        assert_eq!(script(&detail, "query_accelerometer:lis2dw toolhead"), "ACCELEROMETER_QUERY CHIP=toolhead");
    }

    #[test]
    fn the_raw_endstop_line_gives_each_endstop() {
        let (key, result) = endstops_result(&["stepper_x:open stepper_y:TRIGGERED stepper_z:open z1:open"], 7).unwrap();
        assert_eq!(key.step, StepId::Endstops);
        assert_eq!(result.values[1], ("stepper_y".to_owned(), "TRIGGERED".to_owned()));
        assert_eq!(result.values.len(), 4);
        assert!(endstops_result(&["Unknown command:\"QUERY_ENDSTOPS\""], 7).is_none());
    }

    #[test]
    fn the_probe_answers_open_or_triggered() {
        let (key, result) = probe_query_result(&["probe: TRIGGERED"], 3).unwrap();
        assert_eq!((key.step, result.values[0].1.as_str()), (StepId::ProbeCheck, "TRIGGERED"));
        assert!(probe_query_result(&["Probe does not support QUERY_PROBE"], 3).is_none());
    }
}
